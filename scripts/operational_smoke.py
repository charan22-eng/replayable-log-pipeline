"""Verify byte conservation, sink consistency, and admission recovery on a demo stack."""
import argparse
import base64
import hashlib
import json
import os
import pathlib
import subprocess
import tempfile
import uuid

import duckdb

from smoke import ROOT, Pipeline, environment


def archive_corpus(api, prefix):
    corpus = json.loads((ROOT / "fixtures/corpus.json").read_text(encoding="utf-8"))
    profiles = {item["source"]["id"]: item["source"] for item in corpus}
    sources = {name: f"{prefix}{name}" for name in profiles}
    for name, profile in profiles.items():
        api.request("/api/v1/sources", dict(profile, id=sources[name]), expect=201)

    captured = {}
    for item in corpus:
        raw = item["raw"].encode() if "raw" in item else base64.b64decode(item["base64"], validate=True)
        event_id = api.ingest(sources[item["source"]["id"]], raw)
        assert event_id not in captured, "capture ID was reused"
        captured[event_id] = (item, raw)

    def full_projection():
        rows = [row for source in sources.values() for row in api.events(source=source, size=200)["events"]]
        indexed = {row["event_id"]: row for row in rows}
        return indexed if indexed.keys() == captured.keys() else None

    projections = api.wait(full_projection)
    for event_id, (item, raw) in captured.items():
        event = projections[event_id]
        assert api.original(event_id) == raw, event_id
        assert event["raw_ref"]["sha256"] == hashlib.sha256(raw).hexdigest(), event_id
        assert (event["status"], event["class_uid"]) == (item["status"], item["class_uid"]), event_id

    blocked = {(row["event_id"], row["vendor"]) for source in sources.values()
               for row in api.events(source=source, ip="192.0.2.24", disposition="blocked", size=200)["events"]}
    assert {"Cisco", "Fortinet", "Palo Alto Networks"} <= {vendor for _, vendor in blocked}
    return projections, blocked


def query_lake(api, prefix):
    files = api.request("/api/v1/datasets/live/manifest", role="VIEWER")["files"]
    with tempfile.TemporaryDirectory() as directory, duckdb.connect() as connection:
        connection.execute("SET TimeZone='UTC'")
        paths = []
        for index, entry in enumerate(files):
            if entry["rows"]:
                path = pathlib.Path(directory) / f"{index}.parquet"
                path.write_bytes(api.request(entry["href"], role="VIEWER", binary=True))
                paths.append(str(path))
        connection.read_parquet(paths).create_view("all_events")
        connection.sql("SELECT * FROM all_events WHERE starts_with(source_id, $1)",
                       params=[prefix]).create_view("perimeter_events")
        references = connection.sql("""SELECT event_id, raw_segment_id, raw_sha256 FROM all_events
                                       ORDER BY event_id""").fetchall()
        blocked = connection.sql("""SELECT event_id, vendor FROM perimeter_events
            WHERE disposition='blocked' AND '192.0.2.24' IN (source_ip, destination_ip)""").fetchall()
        features = connection.sql((ROOT / "analytics/features.sql").read_text(encoding="utf-8")).fetchall()
    return references, set(blocked), features


def admission_recovery(api, run, source):
    api.source(source, "custom")
    payload = b"EDGE! 192.0.2.24 -> 198.51.100.6 deny"
    first = api.ingest(source, payload)
    api.wait(lambda: api.original(first))
    run("stop", "kafka")
    try:
        api.wait(lambda: not api.request("/healthz")["accepting"])
        api.request(f"/api/v1/ingest/{source}", payload, role="INGEST", expect=503)
    finally:
        run("start", "kafka")
    api.wait(lambda: api.request("/healthz")["accepting"])
    second = api.ingest(source, payload)
    assert api.wait(lambda: api.original(second)) == payload
    assert api.original(first) == payload and first != second

    pressure = dict(os.environ, ULPF_DISK_RESERVE_BYTES=str(2 ** 64 - 1))
    recreate = ("up", "-d", "--no-build", "--pull", "never", "--no-deps", "api")
    try:
        run(*recreate, env=pressure)
        api.wait(lambda: not api.request("/healthz")["accepting"])
        api.request(f"/api/v1/ingest/{source}", payload, role="INGEST", expect=503)
    finally:
        run(*recreate)
    api.wait(lambda: api.request("/healthz")["accepting"])
    third = api.ingest(source, payload)
    assert api.wait(lambda: api.original(third)) == payload
    assert api.wait(lambda: api.events(source=source)["total"] == 3)


def replay_recovery(api, run, waf):
    target = next(row for row in waf if row["status"] == "quarantined")
    sample = api.original(target["event_id"]).decode()
    yaml = (ROOT / "fixtures/waf-v2.yaml").read_text(encoding="utf-8")
    candidate = api.request("/api/v1/packs", {"yaml": yaml, "sample": sample,
                            "expect_status": "normalized"}, role="OPERATOR")["release_id"]
    run("stop", "search")
    try:
        replay = api.request("/api/v1/replays", {"candidate_release": candidate, "selection": {
            "sources": [target["source_id"]], "from": min(row["received"] for row in waf)
        }}, role="OPERATOR", expect=202)
        path = f"/api/v1/replays/{replay['id']}"
        api.wait(lambda: api.request(path, role="OPERATOR")["run"]["errors"] > 0)
        run("stop", "worker")
    finally:
        try:
            run("start", "search")
        finally:
            run("start", "worker")
    comparison = api.wait(lambda: api.request(path, role="OPERATOR")["comparison"], seconds=150)
    assert comparison["events"] == len(waf) and comparison["recovered"] == 1
    assert any(row["event_id"] == target["event_id"] and row["sha256"] == target["raw_ref"]["sha256"]
               for row in comparison["examples"])


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--project", required=True, help="dedicated ulpf-* synthetic test project")
    cli.add_argument("--url", default="http://127.0.0.1:8080")
    cli.add_argument("--credentials-root", type=pathlib.Path, default=ROOT)
    cli.add_argument("--compose-file", action="append", type=pathlib.Path, default=[])
    args = cli.parse_args()
    if not args.project.startswith("ulpf-"):
        cli.error("Use a dedicated ulpf-* Compose project with the original WAF pack active.")
    env_file = args.credentials_root.resolve() / ".env"
    command = ["docker", "compose", "-p", args.project, "--env-file", str(env_file)]
    for file in args.compose_file:
        command += ["-f", str(file.resolve())]

    def run(*words, **options):
        return subprocess.run([*command, *words], check=True, cwd=ROOT, **options)

    api = Pipeline(args.url, environment(env_file.parent))
    api.wait(lambda: api.request("/healthz")["accepting"])
    run_id = uuid.uuid4().hex[:8]
    prefix = f"corpus-{run_id}-"
    indexed, blocked = archive_corpus(api, prefix)
    api.wait(lambda: api.request("/api/v1/overview")["pending_jobs"] == 0)
    references, lake_blocked, features = query_lake(api, prefix)
    expected = {(event_id, row["raw_ref"]["segment_id"], row["raw_ref"]["sha256"])
                for event_id, row in indexed.items()}
    assert expected == {reference for reference in references if reference[0] in indexed}
    assert len(references) == len({identity for identity, _, _ in references})
    assert blocked == lake_blocked
    assert sum(window[3] for window in features) == len(indexed)

    compact = json.loads(run("exec", "-T", "worker", "ulpf", "lake", "compact", "--dataset", "live",
                             "--rows", "25000", capture_output=True, text=True).stdout)
    assert compact["compacted"], compact
    assert query_lake(api, prefix) == (references, lake_blocked, features)
    admission_recovery(api, run, f"admission-{run_id}")
    replay_recovery(api, run, [row for row in indexed.values() if row["source_id"] == prefix + "edge-waf"])
    print(json.dumps({"byte_identical_corpus_captures": len(indexed),
                      "identical_blocked_search_and_lake_ids": len(blocked),
                      "matching_vendors": sorted({vendor for _, vendor in blocked}),
                      "feature_windows": len(features), "compaction": compact,
                      "broker_restart": True, "disk_reserve_backpressure": True,
                      "replay_resumed_after_worker_restart": True}, indent=2))


if __name__ == "__main__":
    main()
