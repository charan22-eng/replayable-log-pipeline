"""Exercise interrupted archive publication and an independent search outage."""
import argparse
import json
import subprocess
import uuid

from smoke import Pipeline, ROOT

cli = argparse.ArgumentParser()
cli.add_argument("--project", required=True)
cli.add_argument("--url", default="http://127.0.0.1:8080")
cli.add_argument("--compose-file", action="append", default=[])
args = cli.parse_args()
if not args.project.startswith("ulpf-"):
    raise SystemExit("Use a dedicated ulpf-* test project.")
compose = ["docker", "compose", "-p", args.project]
for file in args.compose_file:
    compose += ["-f", file]


def run(*command, **kwargs):
    return subprocess.run([*compose, *command], cwd=ROOT, check=True, **kwargs)


def count(sql):
    return int(run("exec", "-T", "postgres", "psql", "-U", "ulpf", "-d", "ulpf", "-At", "-c", sql,
                   capture_output=True, text=True).stdout.strip())


pipeline = Pipeline(args.url)
source = "recovery-" + uuid.uuid4().hex[:10]
pipeline.source(source, "custom")
payload = b"EDGE! 192.0.2.24 -> 198.51.100.6 deny"
run("stop", "archive")
try:
    with subprocess.Popen([*compose, "run", "--rm", "--no-deps", "-T", "-e",
                           "ULPF_TEST_FAIL_AFTER_ARCHIVE_WRITE=1", "archive"],
                          cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True) as temporary:
        pipeline.wait(lambda: pipeline.request("/healthz")["accepting"])
        capture = pipeline.ingest(source, payload)
        output, _ = temporary.communicate(timeout=35)
        assert temporary.returncode and "test interruption before archive checkpoint commit" in output, output
    assert count("SELECT count(*) FROM segments WHERE NOT verified") >= 1
finally:
    run("start", "archive")
assert pipeline.wait(lambda: pipeline.original(capture)) == payload
assert pipeline.wait(lambda: pipeline.events(source=source)["total"] == 1)
run("stop", "search")
try:
    another = pipeline.ingest(source, payload)
    assert pipeline.wait(lambda: pipeline.original(another)) == payload
    assert pipeline.wait(lambda: count("SELECT count(*) FROM jobs WHERE lake_key IS NOT NULL AND NOT search_done") > 0)
finally:
    run("start", "search")
assert pipeline.wait(lambda: pipeline.events(source=source)["total"] == 2)
print(json.dumps({"archive_write_interruption": "passed", "search_outage": "passed", "reconciled_events": 2}, indent=2))
