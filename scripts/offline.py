"""Build or verify the signed Linux AMD64 deployment bundle."""
import argparse
import hashlib
import json
import os
import pathlib
import shutil
import subprocess

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

ROOT = pathlib.Path(__file__).resolve().parent.parent
IMAGE_SOURCES = {
    "ULPF_APP_IMAGE": "ulpf:local",
    "ULPF_POSTGRES_IMAGE": "postgres:18@sha256:64c8b0d31e4ab6ea665e8426ea406a94bf52de3c05b3a4a8bf713704eefa9328",
    "ULPF_KAFKA_IMAGE": "apache/kafka:4.4.0@sha256:833b867a9585a141da455dc2b57431c65cbccb27f11c91f694444cca9f777e0f",
    "ULPF_SEARCH_IMAGE": "opensearchproject/opensearch:3.6.0@sha256:b5dd1512af2a99748c942cfbbd7f32162623336b210667d0fc6333c6321f171d",
}


def hash_file(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def docker(*args, capture=False):
    return subprocess.run(["docker", *args], check=True, capture_output=capture, text=capture).stdout


def create(destination):
    if destination.exists() and any(destination.iterdir()):
        raise SystemExit("Choose an empty deployment bundle directory.")
    destination.mkdir(parents=True, exist_ok=True)
    images = []
    compose = (ROOT / "compose.yaml").read_text(encoding="utf-8")
    for key, pin in IMAGE_SOURCES.items():
        source = os.environ.get(key, pin)
        record = json.loads(docker("image", "inspect", source, capture=True))[0]
        if (record["Os"], record["Architecture"]) != ("linux", "amd64"):
            raise RuntimeError(f"{source} must be a Linux AMD64 image")
        name = key.removeprefix("ULPF_").removesuffix("_IMAGE").lower()
        alias = f"ulpf-offline/{name}:{record['Id'][7:23]}"
        docker("tag", record["Id"], alias)
        images.append({"variable": key, "source": source, "local": alias, "id": record["Id"]})
        begin = compose.index("$" + "{" + key + ":-")
        end = compose.index("}", begin)
        compose = compose[:begin] + alias + compose[end+1:]
    docker("save", "--output", str(destination / "images.tar"), *(image["local"] for image in images))
    (destination / "compose.yaml").write_text(compose, encoding="utf-8")
    for file in ("scripts/setup.py", "scripts/offline.py", "scripts/smoke.py", "scripts/lake_query.py", "scripts/ripe_live.py",
                 "analytics/features.sql", "analytics/investigate.sql", "docs/airgap.md", "deploy/airgap.yaml",
                 "deploy/ripe-ris-live.yaml", "Cargo.lock", "web/package-lock.json", "LICENSE"):
        path = destination / file
        path.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(ROOT / file, path)
    for folder in ("schemas", "fixtures", "migrations", "packs", "contracts"):
        shutil.copytree(ROOT / folder, destination / folder)
    signing_path = ROOT / ".local" / "bundle-signing-key"
    signing_path.parent.mkdir(exist_ok=True)
    if not signing_path.exists():
        with signing_path.open("xb") as file:
            file.write(Ed25519PrivateKey.generate().private_bytes_raw())
    signer = Ed25519PrivateKey.from_private_bytes(signing_path.read_bytes())
    public = signer.public_key().public_bytes(serialization.Encoding.PEM, serialization.PublicFormat.SubjectPublicKeyInfo)
    (destination / "verification-key.pem").write_bytes(public)
    files = [{"name": path.relative_to(destination).as_posix(), "bytes": path.stat().st_size,
              "sha256": hash_file(path)} for path in sorted(destination.rglob("*")) if path.is_file()]
    manifest = json.dumps({"format": 1, "platform": "linux/amd64", "images": images, "files": files},
                          indent=2, sort_keys=True).encode() + b"\n"
    (destination / "bundle.json").write_bytes(manifest)
    (destination / "bundle.json.sig").write_bytes(signer.sign(manifest))
    print(json.dumps({"bundle": str(destination), "images": len(images), "files": len(files),
                      "bytes": sum(item["bytes"] for item in files),
                      "verification_key_sha256": hashlib.sha256(public).hexdigest()}, indent=2))


def verify(directory, expected, verify_images):
    public = (directory / "verification-key.pem").read_bytes()
    if hashlib.sha256(public).hexdigest() != expected.lower():
        raise SystemExit("The bundle verification key differs from the published fingerprint.")
    manifest = (directory / "bundle.json").read_bytes()
    serialization.load_pem_public_key(public).verify((directory / "bundle.json.sig").read_bytes(), manifest)
    config = json.loads(manifest)
    for item in config["files"]:
        path = (directory / item["name"]).resolve()
        if not path.is_relative_to(directory.resolve()):
            raise RuntimeError("Manifest path escapes the bundle root")
        if path.stat().st_size != item["bytes"] or hash_file(path) != item["sha256"]:
            raise RuntimeError(f"Checksum mismatch for {item['name']}")
    if verify_images:
        for image in config["images"]:
            identity = docker("image", "inspect", "--format", "{{.Id}}", image["local"], capture=True).strip()
            if identity != image["id"]:
                raise RuntimeError(f"Loaded image ID differs for {image['local']}")
    print(json.dumps({"verified": True, "files": len(config["files"]), "checked_image_ids": verify_images}, indent=2))


parser = argparse.ArgumentParser()
commands = parser.add_subparsers(dest="command", required=True)
build = commands.add_parser("create")
build.add_argument("directory", type=pathlib.Path)
check = commands.add_parser("verify")
check.add_argument("directory", type=pathlib.Path)
check.add_argument("--key-sha256", required=True)
check.add_argument("--images", action="store_true")
cli = parser.parse_args()
if cli.command == "create":
    create(cli.directory.resolve())
else:
    verify(cli.directory.resolve(), cli.key_sha256, cli.images)
