"""Show or apply a Kafka prune plan bounded by verified archive checkpoints."""
import argparse
import json
import pathlib
import subprocess
import tempfile
import uuid

from smoke import ROOT

cli = argparse.ArgumentParser()
cli.add_argument("--project", default="ulpf")
cli.add_argument("--keep", type=int, default=50000, help="Broker records to retain per partition after the checkpoint")
cli.add_argument("--apply", action="store_true")
cli.add_argument("--backup-manifest", type=pathlib.Path)
args = cli.parse_args()
if args.keep < 0:
    raise SystemExit("--keep must be nonnegative")
compose = ["docker", "compose", "-p", args.project]
result = subprocess.run([*compose, "exec", "-T", "postgres", "psql", "-U", "ulpf", "-d", "ulpf", "-At", "-c",
    """SELECT json_agg(json_build_object('topic','ulpf-raw-v1','partition',c.partition_id,
       'offset',greatest(c.next_offset - %d,0)))
       FROM checkpoints c WHERE c.next_offset > 0 AND c.next_offset =
       (SELECT max(s.end_offset) FROM segments s WHERE s.partition_id=c.partition_id AND s.verified)""" % args.keep],
    cwd=ROOT, check=True, capture_output=True, text=True)
rows = json.loads(result.stdout.strip() or "null") or []
plan = {"partitions": rows, "version": 1}
print(json.dumps(plan, indent=2))
if args.apply and rows:
    if not args.backup_manifest or not args.backup_manifest.is_file():
        raise SystemExit("Pass the verified snapshot manifest before applying the prune plan.")
    remote = "/tmp/ulpf-prune-" + uuid.uuid4().hex + ".json"
    with tempfile.TemporaryDirectory() as stage:
        local = pathlib.Path(stage) / "plan.json"
        local.write_text(json.dumps(plan), encoding="utf-8")
        subprocess.run([*compose, "cp", str(local), "kafka:" + remote], cwd=ROOT, check=True)
        try:
            subprocess.run([*compose, "exec", "-T", "kafka", "/opt/kafka/bin/kafka-delete-records.sh",
                            "--bootstrap-server", "kafka:9092", "--offset-json-file", remote], cwd=ROOT, check=True)
        finally:
            subprocess.run([*compose, "exec", "-T", "kafka", "rm", "-f", remote], cwd=ROOT, check=True)
