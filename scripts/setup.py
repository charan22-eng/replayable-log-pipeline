"""Create isolated local demo credentials without replacing an existing configuration."""
import argparse
import pathlib
import secrets

parser = argparse.ArgumentParser()
parser.add_argument("--demo-token", action="store_true", help="print the local admin token for console sign-in")
args = parser.parse_args()
root = pathlib.Path(__file__).resolve().parent.parent
config = root / ".env"
names = (
    "ULPF_DB_PASSWORD", "ULPF_ADMIN_TOKEN", "ULPF_VIEWER_TOKEN", "ULPF_INVESTIGATOR_TOKEN",
    "ULPF_OPERATOR_TOKEN", "ULPF_INGEST_TOKEN", "ULPF_SIGNING_KEY_HEX",
    "ULPF_S3_ACCESS_KEY", "ULPF_S3_SECRET_KEY",
)
if not config.exists():
    with config.open("x", encoding="utf-8") as file:
        for name in names:
            print(f"{name}={secrets.token_hex(32)}", file=file)
    print("Created local workspace credentials in .env.")
if args.demo_token:
    for line in config.read_text(encoding="utf-8").splitlines():
        if line.startswith("ULPF_ADMIN_TOKEN="):
            print(line.split("=", 1)[1])
            break
