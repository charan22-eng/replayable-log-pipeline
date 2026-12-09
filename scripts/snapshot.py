"""Snapshot a drained single-host deployment and restore an empty Compose project."""
import argparse
import hashlib
import json
import pathlib
import subprocess

from smoke import ROOT

cli = argparse.ArgumentParser()
cli.add_argument("action", choices=["save", "restore"])
cli.add_argument("--project", required=True)
cli.add_argument("--directory", required=True, type=pathlib.Path)
cli.add_argument("--image", default="ulpf:local")
cli.add_argument("--compose-file", action="append", default=[])
cli.add_argument("--env-file", type=pathlib.Path)
args = cli.parse_args()
if not (args.project == "ulpf" or args.project.startswith("ulpf-")):
    raise SystemExit("Use a named ulpf Compose project.")
path = args.directory.resolve()
compose = ["docker", "compose", "-p", args.project]
if args.env_file:
    compose += ["--env-file", str(args.env_file.resolve())]
for file in args.compose_file:
    compose += ["-f", str(pathlib.Path(file).resolve())]
volumes = {"objects": "archive.tar", "kafka": "broker.tar"}


def run(words, **options):
    return subprocess.run(words, cwd=ROOT, check=True, **options)


def service(*words, **options):
    return run([*compose, *words], **options)


def checksum(file):
    with file.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def image_id():
    return run(["docker", "image", "inspect", args.image, "--format", "{{.Id}}"],
               capture_output=True, text=True).stdout.strip()


def transfer_volume(volume, file, restore=False):
    if restore:
        run(["docker", "volume", "create", volume], stdout=subprocess.DEVNULL)
    bind = f"{volume}:/snapshot" + ("" if restore else ":ro")
    command = ["docker", "run", "--rm", "-i", "--network", "none", "--user", "0:0", "-v", bind,
               "--entrypoint", "tar", args.image, "-C", "/snapshot",
               "-xpf" if restore else "-cf", "-"]
    if not restore:
        command.append(".")
    with file.open("rb" if restore else "xb") as stream:
        run(command, **({"stdin": stream} if restore else {"stdout": stream}))


if args.action == "save":
    query = "SELECT COUNT(*) FROM jobs WHERE NOT search_done OR lake_key IS NULL"
    pending = service("exec", "-T", "postgres", "psql", "-U", "ulpf", "-d", "ulpf", "-At", "-c", query,
                      capture_output=True, text=True)
    if pending.stdout.strip() != "0":
        raise SystemExit("Drain projection work before taking a snapshot.")
    path.mkdir(parents=True, exist_ok=True)
    if any(path.iterdir()):
        raise SystemExit("Use an empty snapshot directory.")
    service("stop", "api", "collector", "archive", "worker", "kafka")
    try:
        snapshot_range = json.loads(service("exec", "-T", "postgres", "psql", "-U", "ulpf", "-d", "ulpf", "-At", "-c",
            "SELECT json_build_object('stream',stream_id,'checkpoints',(SELECT coalesce(json_object_agg(partition_id,next_offset),'{}'::json) FROM checkpoints)) FROM pipeline",
            capture_output=True, text=True).stdout)
        with (path / "manifest-db.dump").open("xb") as file:
            service("exec", "-T", "postgres", "pg_dump", "-U", "ulpf", "-d", "ulpf", "-Fc", stdout=file)
        for volume, name in volumes.items():
            transfer_volume(f"{args.project}_{volume}", path / name)
    finally:
        service("up", "-d", "--no-build", "--scale", "worker=2")
    manifest = {"image_id": image_id(), **snapshot_range,
                "files": {file.name: checksum(file) for file in path.iterdir()}}
    (path / "snapshot.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
else:
    manifest = json.loads((path / "snapshot.json").read_text(encoding="utf-8"))
    if manifest["image_id"] != image_id():
        raise SystemExit("Restore with the original image ID.")
    for name in set(volumes.values()) | {"manifest-db.dump"}:
        if checksum(path / name) != manifest["files"][name]:
            raise SystemExit(f"Snapshot integrity check failed for {name}.")
    existing = run(["docker", "volume", "ls", "--format", "{{.Name}}"], capture_output=True, text=True).stdout.splitlines()
    if any(name.startswith(args.project + "_") for name in existing):
        raise SystemExit("Restore requires a fresh Compose project without volumes.")
    for volume, name in volumes.items():
        transfer_volume(f"{args.project}_{volume}", path / name, restore=True)
    service("up", "-d", "--wait", "postgres")
    with (path / "manifest-db.dump").open("rb") as file:
        service("exec", "-T", "postgres", "pg_restore", "-U", "ulpf", "-d", "ulpf", "--exit-on-error", stdin=file)
    service("exec", "-T", "postgres", "psql", "-U", "ulpf", "-d", "ulpf", "-c",
            "UPDATE jobs SET search_done=false, lease_token=NULL, lease_until=NULL, retry_at=now()")
    service("up", "-d", "--no-build", "--scale", "worker=2")
print(json.dumps({"status": args.action, "project": args.project, "directory": str(path)}, indent=2))
