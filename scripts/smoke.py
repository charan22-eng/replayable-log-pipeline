"""Verify persisted evidence, parser replay, and both sinks through the public API."""
import argparse
import hashlib
import json
import pathlib
import subprocess
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid

ROOT = pathlib.Path(__file__).resolve().parent.parent


def environment(root=ROOT):
    return dict(line.split("=", 1) for line in (root / ".env").read_text(encoding="utf-8").splitlines()
                if line and not line.startswith("#") and "=" in line)


class Pipeline:
    def __init__(self, url, credentials=None):
        self.url = url.rstrip("/")
        self.credentials = credentials or environment()

    def request(self, path, data=None, role="ADMIN", expect=None, binary=False):
        token = self.credentials[f"ULPF_{role}_TOKEN"]
        headers = {"Authorization": f"Bearer {token}"}
        if isinstance(data, bytes):
            headers["Content-Type"] = "application/octet-stream"
        elif data is not None:
            data = json.dumps(data).encode()
            headers["Content-Type"] = "application/json"
        request = urllib.request.Request(self.url + path, data=data, headers=headers)
        try:
            with urllib.request.urlopen(request, timeout=45) as response:
                content = response.read()
                if expect is not None:
                    assert response.status == expect, (path, response.status, expect)
                return content if binary else json.loads(content) if content else None
        except urllib.error.HTTPError as error:
            if expect == error.code:
                return None
            raise RuntimeError(f"{path}: HTTP {error.code} {error.read().decode(errors='replace')}") from error

    def wait(self, check, seconds=90):
        deadline = time.monotonic() + seconds
        latest = None
        while time.monotonic() < deadline:
            try:
                latest = check()
                if latest:
                    return latest
            except (RuntimeError, OSError) as error:
                latest = str(error)
            time.sleep(.4)
        raise TimeoutError(f"condition did not settle: {latest}")

    def events(self, **filters):
        return self.request("/api/v1/events?" + urllib.parse.urlencode(filters))

    def source(self, ident, pack=None, **extra):
        self.request("/api/v1/sources", {"id": ident, "label": ident, "vendor": "Synthetic",
                    "pack": pack, "timezone": "UTC", **extra}, expect=201)

    def ingest(self, source, raw):
        receipt = self.request(f"/api/v1/ingest/{source}", raw, role="INGEST", expect=202)
        assert receipt["sha256"] == hashlib.sha256(raw).hexdigest()
        return receipt["event_id"]

    def original(self, event):
        return self.request(f"/api/v1/events/{event}/raw", role="INVESTIGATOR", binary=True)


def verify(pipeline, compose_args, verify_lake):
    pipeline.wait(lambda: pipeline.request("/healthz")["accepting"])
    run = uuid.uuid4().hex[:10]
    source = "smoke-waf-" + run
    opaque = "smoke-opaque-" + run
    pipeline.source(source, "waf")
    pipeline.source(opaque)
    original = b"\xff\x00\r\nopaque|data\r\n"
    first = pipeline.ingest(opaque, original)
    second = pipeline.ingest(opaque, original)
    assert first != second
    assert pipeline.wait(lambda: pipeline.original(first)) == original
    assert pipeline.wait(lambda: pipeline.original(second)) == original
    pipeline.request(f"/api/v1/events/{first}/raw", role="VIEWER", expect=403)
    evidence = pipeline.request(f"/api/v1/events/{first}/evidence", role="INVESTIGATOR")
    assert evidence["manifest"]["sha256"] == hashlib.sha256(original).hexdigest()
    command = ["docker", "compose", *compose_args, "exec", "-T", "api", "ulpf", "evidence", "verify",
               "/dev/stdin", "--trusted-key", evidence["public_key_hex"]]
    result = subprocess.run(command, input=json.dumps(evidence), capture_output=True, text=True, check=True)
    assert json.loads(result.stdout)["verified"]

    text = b"\xef\xbb\xbfalpha\r\nbeta\n\xff\r\n"
    imported = pipeline.request(f"/api/v1/imports/{opaque}?framing=line", text, role="INGEST", expect=202)
    assert imported["admitted"] == 3
    original_file = pipeline.request(f"/api/v1/imports/{imported['import_id']}/original", role="INVESTIGATOR", binary=True)
    assert original_file == text

    drift = b'{"remote_ip":"192.0.2.24","destination":{"ip":"198.51.100.6"},"action":"deny","http":{"method":"GET","status":403}}'
    target = pipeline.ingest(source, drift)
    baseline = pipeline.wait(lambda: next((row for row in pipeline.events(source=source)["events"]
                                         if row["event_id"] == target), None))
    if baseline["status"] != "quarantined":
        raise AssertionError("smoke test requires WAF v1 to be the active live pack")
    yaml = (ROOT / "fixtures" / "waf-v2.yaml").read_text(encoding="utf-8")
    candidate = pipeline.request("/api/v1/packs", {"yaml": yaml, "sample": drift.decode(),
                                 "expect_status": "normalized", "expect_source_ip": "192.0.2.24"}, role="OPERATOR")
    replay = pipeline.request("/api/v1/replays", {"candidate_release": candidate["release_id"],
                              "selection": {"sources": [source]}}, role="OPERATOR", expect=202)
    run_path = "/api/v1/replays/" + replay["id"]
    details = pipeline.wait(lambda: (lambda response:
        response if response["comparison"] is not None else None)(pipeline.request(run_path, role="OPERATOR")))
    assert details["comparison"]["events"] == 1
    assert details["comparison"]["recovered"] == 1
    assert details["comparison"]["examples"][0]["sha256"] == hashlib.sha256(drift).hexdigest()
    dataset = "smoke-" + run
    pipeline.request(run_path + "/publish", {"name": dataset}, role="OPERATOR", expect=204)
    corrected = pipeline.events(dataset=dataset)["events"]
    assert len(corrected) == 1 and corrected[0]["event_id"] == target
    assert corrected[0]["source_ip"] == "192.0.2.24"
    assert pipeline.original(target) == drift

    ocsf = pipeline.request(f"/api/v1/datasets/{dataset}/ocsf", binary=True)
    assert json.loads(ocsf)["metadata"]["uid"] == target
    manifest = pipeline.request(f"/api/v1/datasets/{dataset}/manifest")
    nonempty = [item for item in manifest["files"] if item["rows"]]
    assert sum(item["rows"] for item in nonempty) == 1
    if verify_lake:
        import duckdb
        with tempfile.TemporaryDirectory() as staging:
            path = pathlib.Path(staging) / "records.parquet"
            path.write_bytes(pipeline.request(nonempty[0]["href"], binary=True))
            row = duckdb.sql("SELECT event_id,source_ip,raw_sha256 FROM read_parquet(?)",
                            params=[str(path)]).fetchall()[0]
            assert row == (target, "192.0.2.24", hashlib.sha256(drift).hexdigest())
    result = {"raw_round_trip": True, "file_round_trip": True, "distinct_duplicate_capture_ids": True,
              "role_isolation": True, "signed_evidence_verified": True, "recovered_by_replay": 1,
              "opensearch_and_ocsf": True, "parquet_with_duckdb": verify_lake, "dataset": dataset}
    return result


if __name__ == "__main__":
    cli = argparse.ArgumentParser()
    cli.add_argument("--url", default="http://127.0.0.1:8080")
    cli.add_argument("--project")
    cli.add_argument("--compose-file", action="append", default=[])
    cli.add_argument("--skip-duckdb", action="store_true")
    options = cli.parse_args()
    args = ["-p", options.project] if options.project else []
    for file in options.compose_file:
        args += ["-f", file]
    print(json.dumps(verify(Pipeline(options.url), args, not options.skip_duckdb), indent=2))
