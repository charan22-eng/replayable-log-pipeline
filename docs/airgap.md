# Air-gapped deployment

Use a Linux AMD64 Docker Engine or Docker Desktop in Linux-container mode on Windows. Install the host runtime before disconnecting. Start with 8 GiB allocated to Docker and 12 GiB free for the demo.

## Verify and load

Copy the complete bundle directory. Obtain the verification-key fingerprint from the release through a trusted channel. Pre-stage Python 3.11 or newer and cryptography for signature verification. Run these commands from the bundle directory.

~~~sh
python scripts/offline.py verify . --key-sha256 FINGERPRINT_FROM_RELEASE
docker load -i images.tar
python scripts/offline.py verify . --key-sha256 FINGERPRINT_FROM_RELEASE --images
python scripts/setup.py
docker compose -f compose.yaml -f deploy/airgap.yaml up -d --pull never --no-build --scale worker=2
~~~

The generated Compose file references local tags. The signed manifest binds each tag to its image ID and hashes every packaged file. Kafka, PostgreSQL and OpenSearch communicate over Docker’s internal network. The console and Syslog listeners use host loopback ports. The air-gap overlay limits new outbound connections from the two ingress containers to their attached networks and drops firewall privileges before the application starts.

## Rehearse the workflow

~~~sh
docker compose exec -T api ulpf demo --repeat 10
python scripts/setup.py --demo-token
~~~

Open the [console](http://127.0.0.1:8080). In **Event explorer**, filter on 192.0.2.24 and inspect the raw evidence. Load the WAF example in **Parser workbench**, save a candidate, and compare on the archived Edge WAF feed. Publish the resulting dataset after review. The **Datasets** page exports it to OCSF NDJSON and Parquet.

~~~sh
python scripts/smoke.py --skip-duckdb
~~~

Omit the flag with DuckDB pre-staged to validate a Parquet read. The smoke test verifies bytes, capture identities, evidence signatures, authorization, replay, and the published outputs.

## Create the signed bundle

On the connected build machine, run *docker compose build api*. Pull the runtime images specified in the Compose file. Run *python scripts/offline.py create output/airgap*. Keep the signing key under *.local* on the signing host. Use *docker compose down* for a routine shutdown that keeps persisted data.
