"""Run the full benchmark matrix in explicitly named disposable Compose projects."""
import argparse
import json
import os
import pathlib
import shutil
import subprocess

from smoke import ROOT

parser = argparse.ArgumentParser()
parser.add_argument("--rate", default=2000, type=int)
parser.add_argument("--seconds", default=900, type=int)
parser.add_argument("--warmup", default=30, type=int)
parser.add_argument("--repetitions", default=3, type=int)
parser.add_argument("--port", default=18081, type=int)
parser.add_argument("--output", default="output/matrix", type=pathlib.Path)
parser.add_argument("--reuse-project", help="Keep a dedicated synthetic stack between qualification runs")
options = parser.parse_args()
if shutil.disk_usage(ROOT).free < 12 * 1024**3:
    raise SystemExit("Benchmark matrix needs at least 12 GiB of free disk space.")
options.output.mkdir(parents=True, exist_ok=True)
if options.reuse_project and not options.reuse_project.startswith("ulpf-bench-"):
    raise SystemExit("The reused project must be a dedicated ulpf-bench-* stack.")
results = []
env = dict(os.environ, ULPF_HTTP_PORT=str(options.port), ULPF_SYSLOG_PORT="11514", ULPF_OCTET_PORT="11601")
for workers in (1, 2, 4):
    for skew in ("balanced", "hot"):
        for trial in range(1, options.repetitions + 1):
            project = f"ulpf-bench-{workers}-{skew}-{trial}"
            case = options.output / f"{project}.json"
            seed = 26156 + trial
            if not case.exists():
                target = options.reuse_project or project
                compose = ["docker", "compose", "-p", target]
                try:
                    subprocess.run([*compose, "up", "-d", "--no-build", "--scale", f"worker={workers}"], env=env, check=True)
                    command = ["node", "scripts/benchmark.mjs", "--url", f"http://127.0.0.1:{options.port}",
                               "--workers", str(workers), "--project", target, "--seconds", str(options.seconds),
                               "--warmup", str(options.warmup), "--rate", str(options.rate),
                               "--seed", str(seed), "--out", str(case)]
                    if skew == "hot":
                        command.append("--hot")
                    subprocess.run(command, env=env, check=False)
                    if not case.exists():
                        raise RuntimeError(f"benchmark exited before recording {project}")
                finally:
                    # The dedicated project owns these disposable synthetic-data volumes.
                    if not options.reuse_project:
                        subprocess.run([*compose, "down", "--volumes"], env=env, check=True)
            result = json.loads(case.read_text(encoding="utf-8"))
            expected = {"workers": workers, "hotSource": skew == "hot", "sourceSeed": seed,
                        "offeredRate": options.rate, "durationSeconds": options.seconds,
                        "warmupSeconds": options.warmup}
            if any(result.get(key) != value for key, value in expected.items()):
                raise SystemExit(f"{case} was recorded with different settings. Choose another output directory.")
            results.append(result)
            summary = [{k: result[k] for k in ("run", "workers", "hotSource", "eventsPerSecond",
                       "archiveDelta", "searchDelta", "reconciled", "latencyMs")} for result in results]
            (options.output / "summary.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")

if not all(result["reconciled"] for result in results):
    raise SystemExit("One or more benchmark cases failed reconciliation. Check the recorded reports.")
