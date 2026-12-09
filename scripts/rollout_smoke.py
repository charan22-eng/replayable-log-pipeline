"""Verify a live parser activation and rollback on a synthetic source."""
import argparse
import hashlib
import json
import pathlib
import uuid

from smoke import ROOT, Pipeline, environment

parser = argparse.ArgumentParser()
parser.add_argument("--url", default="http://127.0.0.1:8080")
parser.add_argument("--credentials-root", type=pathlib.Path, default=ROOT)
args = parser.parse_args()
api = Pipeline(args.url, environment(args.credentials_root))
api.wait(lambda: api.request("/healthz")["accepting"])
source = "release-switch-" + uuid.uuid4().hex[:10]
api.source(source, "waf")
baseline = api.request("/api/v1/packs")["active_release"]
event = b'{"remote_ip":"192.0.2.24","destination":{"ip":"198.51.100.6"},"action":"deny","http":{"method":"GET","status":403}}'
pack = (ROOT / "fixtures" / "waf-v2.yaml").read_text(encoding="utf-8")
candidate = api.request("/api/v1/packs", {"yaml": pack, "sample": event.decode(), "expect_status": "normalized"})["release_id"]
assert candidate != baseline, "the demo baseline must use WAF v1"


def lookup(identifier):
    return next((entry for entry in api.events(source=source)["events"] if entry["event_id"] == identifier), None)


try:
    api.request(f"/api/v1/releases/{candidate}/activate", {}, expect=204)
    changed = api.ingest(source, event)
    worked = api.wait(lambda: lookup(changed))
    assert worked["status"] == "normalized" and worked["release_id"] == candidate
finally:
    api.request(f"/api/v1/releases/{baseline}/activate", {}, expect=204)
rolled_back = api.ingest(source, event)
original_behavior = api.wait(lambda: lookup(rolled_back))
assert original_behavior["status"] == "quarantined" and original_behavior["release_id"] == baseline
assert api.original(changed) == api.original(rolled_back) == event
assert lookup(changed)["release_id"] == candidate
print(json.dumps({"activation": True, "rollback": True, "history_kept": True,
                  "common_raw_sha256": hashlib.sha256(event).hexdigest()}, indent=2))
