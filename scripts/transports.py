"""Test the four Syslog listener modes with the bundled local test configuration."""
import argparse
import datetime as dt
import hashlib
import json
import socket
import ssl
import subprocess
import uuid

from cryptography import x509
from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.x509.oid import ExtendedKeyUsageOID, NameOID

from smoke import ROOT, Pipeline

parser = argparse.ArgumentParser()
parser.add_argument("--project", required=True)
parser.add_argument("--url", default="http://127.0.0.1:8080")
parser.add_argument("--airgap", action="store_true")
args = parser.parse_args()
if not args.project.startswith("ulpf-"):
    raise SystemExit("Use a dedicated ulpf-* test project.")
pipeline = Pipeline(args.url)
base_compose = ["docker", "compose", "-p", args.project]
tls_compose = [*base_compose, "-f", "compose.yaml", "-f", "deploy/tls.yaml"]
if args.airgap:
    tls_compose += ["-f", "deploy/airgap.yaml"]
tls = ROOT / ".local" / "tls"
server = tls / "server"
server.mkdir(parents=True, exist_ok=True)
now = dt.datetime.now(dt.timezone.utc)


def name(value):
    return x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, value)])


def builder(subject, issuer, key):
    return (x509.CertificateBuilder().subject_name(name(subject)).issuer_name(name(issuer))
            .public_key(key.public_key()).serial_number(x509.random_serial_number())
            .not_valid_before(now - dt.timedelta(minutes=5)).not_valid_after(now + dt.timedelta(days=5)))


def key_file(path, key):
    path.write_bytes(key.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8,
                                       serialization.NoEncryption()))


issuer = Ed25519PrivateKey.generate()
ca = (builder("ULPF isolated test CA", "ULPF isolated test CA", issuer)
      .add_extension(x509.BasicConstraints(ca=True, path_length=0), critical=True).sign(issuer, None))
server_key = Ed25519PrivateKey.generate()
server_cert = (builder("localhost", "ULPF isolated test CA", server_key)
               .add_extension(x509.SubjectAlternativeName([x509.DNSName("localhost")]), critical=False)
               .add_extension(x509.ExtendedKeyUsage([ExtendedKeyUsageOID.SERVER_AUTH]), critical=False)
               .sign(issuer, None))
client_key = Ed25519PrivateKey.generate()
client = (builder("registered-syslog-fixture", "ULPF isolated test CA", client_key)
          .add_extension(x509.ExtendedKeyUsage([ExtendedKeyUsageOID.CLIENT_AUTH]), critical=False).sign(issuer, None))
(server / "ca.pem").write_bytes(ca.public_bytes(serialization.Encoding.PEM))
(server / "server.pem").write_bytes(server_cert.public_bytes(serialization.Encoding.PEM))
(tls / "client.pem").write_bytes(client.public_bytes(serialization.Encoding.PEM))
key_file(server / "server.key", server_key)
key_file(tls / "client.key", client_key)

suffix = uuid.uuid4().hex[:8]
legacy = pipeline.request("/api/v1/sources")
legacy_source = next((item["id"] for item in legacy if item["peer_ip"] == "127.0.0.1"), "syslog-fixture")
baseline = pipeline.events(source=legacy_source)["total"]
pipeline.source(legacy_source, "cef", peer_ip="127.0.0.1")
secure_source = "tls-fixture-" + suffix
fingerprint = hashlib.sha256(client.public_bytes(serialization.Encoding.DER)).hexdigest()
pipeline.source(secure_source, "cef", certificate_sha256=fingerprint)
subprocess.run([*tls_compose, "up", "-d", "--no-build", "collector"], cwd=ROOT, check=True)
message = "<134>1 - relay test - - - CEF:0|Synthetic|Edge|1|42|Capture check|4|src=192.0.2.24 dst=198.51.100.6 act=deny marker=" + suffix
for expression in [
    'printf "%s" "$1" >/dev/udp/127.0.0.1/1514',
    'printf "%s\\n" "$1" >/dev/tcp/127.0.0.1/1514',
    'printf "%s %s" "$2" "$1" >/dev/tcp/127.0.0.1/1601',
]:
    subprocess.run([*base_compose, "exec", "-T", "collector", "bash", "-ec", expression,
                    "transport-test", message, str(len(message.encode()))], cwd=ROOT, check=True)
context = ssl.create_default_context(cafile=str(server / "ca.pem"))
context.load_cert_chain(str(tls / "client.pem"), str(tls / "client.key"))
with socket.create_connection(("127.0.0.1", 6514), timeout=5) as stream:
    with context.wrap_socket(stream, server_hostname="localhost") as secured:
        content = message.encode()
        secured.sendall(str(len(content)).encode() + b" " + content)
        pipeline.wait(lambda: pipeline.events(source=secure_source)["total"] == 1)
assert pipeline.wait(lambda: pipeline.events(source=legacy_source)["total"] == baseline + 3)
rows = pipeline.events(source=legacy_source, size=3)["events"] + pipeline.events(source=secure_source)["events"]
for event in rows:
    assert event["status"] == "normalized"
    assert pipeline.original(event["event_id"]) == message.encode()
print(json.dumps({"udp": True, "newline_tcp": True, "octet_tcp": True, "mutual_tls": True, "capture_bytes_match": True}, indent=2))
