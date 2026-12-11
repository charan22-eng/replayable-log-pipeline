"""Forward a sampled RIPE RIS Live feed into a local Replayable Log Pipeline."""
import argparse
import json
import shutil
import subprocess
import time
from pathlib import Path

from smoke import ROOT, Pipeline, environment


SOURCE = "ripe-ris-live"
FEED = "https://ris-live.ripe.net/v1/stream/?format=json&client=replayable-log-pipeline"
SAMPLE_INTERVAL = 3
MAX_FRAME = 256 * 1024


def setup(pipeline, sample):
    packs = pipeline.request("/api/v1/packs")
    if SOURCE not in packs["packs"]:
        yaml = (ROOT / "deploy" / f"{SOURCE}.yaml").read_text(encoding="utf-8")
        fixture = {"yaml": yaml, "sample": sample.decode("utf-8"), "expect_status": "normalized"}
        candidate = pipeline.request("/api/v1/packs", fixture, expect=201)
        pipeline.request(f"/api/v1/releases/{candidate['release_id']}/activate", {}, expect=204)
    pipeline.source(SOURCE, SOURCE, label="RIPE RIS Live", vendor="RIPE NCC")


def stream(pipeline, curl, seconds, count):
    deadline = time.monotonic() + seconds
    sent = 0
    next_sample = 0.0
    ready = False
    subscription = json.dumps({"host": "rrc00", "type": "UPDATE", "socketOptions": {"includeRaw": False}})
    while time.monotonic() < deadline:
        timeout = max(1, round(deadline - time.monotonic()))
        with subprocess.Popen([curl, "--silent", "--show-error", "--fail", "--no-buffer",
                               "--connect-timeout", "10", "--speed-limit", "1", "--speed-time", "20",
                               "--max-time", str(timeout), "--header", f"X-RIS-Subscribe: {subscription}", FEED],
                              stdout=subprocess.PIPE) as feed:
            try:
                assert feed.stdout is not None
                for line in iter(lambda: feed.stdout.readline(MAX_FRAME + 3), b""):
                    if not line.endswith(b"\n"):
                        while line and not line.endswith(b"\n"):
                            line = feed.stdout.readline(MAX_FRAME + 3)
                        continue
                    now = time.monotonic()
                    if now >= deadline:
                        return sent
                    if now < next_sample:
                        continue
                    raw = line.removesuffix(b"\n").removesuffix(b"\r")
                    if len(raw) > MAX_FRAME:
                        continue
                    try:
                        event = json.loads(raw)
                    except (ValueError, UnicodeError):
                        continue
                    if not isinstance(event, dict) or event.get("type") != "ris_message":
                        continue
                    data = event.get("data")
                    if (not isinstance(data, dict) or data.get("type") != "UPDATE"
                            or data.get("host") not in ("rrc00", "rrc00.ripe.net")):
                        continue
                    if not ready:
                        setup(pipeline, raw)
                        ready = True
                    next_sample = time.monotonic() + SAMPLE_INTERVAL
                    try:
                        capture_id = pipeline.ingest(SOURCE, raw)
                    except (RuntimeError, OSError) as error:
                        print(f"Ingest failed for a sampled update: {error}", flush=True)
                        continue
                    sent += 1
                    if sent == 1 or sent % 10 == 0:
                        print(f"Forwarded {sent} live updates. Latest capture: {capture_id}", flush=True)
                    if count and sent >= count:
                        return sent
            finally:
                if feed.poll() is None:
                    feed.terminate()
        remaining = deadline - time.monotonic()
        if remaining > 0:
            time.sleep(min(3, remaining))
    return sent


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--credentials-root", type=Path, default=ROOT)
    cli.add_argument("--seconds", type=int, default=3600, help="run duration in seconds (default: 3600)")
    cli.add_argument("--count", type=int, help="stop after forwarding this many updates")
    args = cli.parse_args()
    if args.seconds < 1 or (args.count is not None and args.count < 1):
        cli.error("seconds and count must be positive")
    curl = shutil.which("curl")
    if curl is None:
        cli.error("curl is required")
    pipeline = Pipeline("http://127.0.0.1:8080", environment(args.credentials_root))
    pipeline.wait(lambda: pipeline.request("/healthz")["accepting"], seconds=20)
    try:
        sent = stream(pipeline, curl, args.seconds, args.count)
    except KeyboardInterrupt:
        print("RIPE RIS Live stopped.")
        return
    print(f"RIPE RIS Live finished. Forwarded {sent} updates.")
    if not sent or (args.count and sent < args.count):
        raise SystemExit(1)


if __name__ == "__main__":
    main()
