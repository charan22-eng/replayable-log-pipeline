# Replayable Log Pipeline

An offline Universal Log Pre-processing Framework for SIH 2026 problem statement 26156. Rust collectors preserve perimeter log payloads. Versioned parser packs normalize supported records to OCSF 1.9.0. The React console lets analysts inspect original evidence, compare parser releases against an archive, and publish corrected datasets.

![Redesigned operator console showing live RIPE routing updates and perimeter sources](docs/images/console.png)

[Watch the 1:55 live RIPE demo](https://github.com/charan22-eng/replayable-log-pipeline/releases/download/v0.2.0/demo.mp4) · [Technical presentation](https://github.com/charan22-eng/replayable-log-pipeline/releases/download/v0.2.0/technical-presentation.pptx) · [Screenshot gallery](https://github.com/charan22-eng/replayable-log-pipeline/releases/download/v0.2.0/screenshots.zip)

## From capture to replay

~~~mermaid
flowchart LR
    A[Rust collectors] --> B[Kafka]
    B --> C[Archive worker]
    C --> D[(Raw segments)]
    C --> E[(PostgreSQL checkpoints)]
    D --> F[Versioned parsers]
    E --> F
    F --> G[OpenSearch]
    F --> H[Parquet]
    D --> I[Compare parser versions]
    I --> F
~~~

**Why preserve the original bytes?** A normalized record can discard the very field an analyst later needs. Keeping the original costs storage, but it lets an analyst replay a parser fix without asking the source to resend a single event.

Across [three 15-minute capacity trials](docs/sustained.md#capacity-under-extra-offered-load), four workers sustained **2,049.91 to 2,049.98 admissions/s** with **2.51 to 2.55 seconds** p95 search visibility. Archive and search counts each matched all **5,534,958** admissions after drain. The service met the 2,000/s objective in every trial. The generator missed 42 scheduled slots in total, and 87 requests finished after cutoff. [Read the recovery tests](docs/validation.md).

## Run the demo

Use Docker with Linux AMD64 containers, Python 3.11 or later, and about 8 GiB assigned to Docker. Keep 12 GiB free for the images and demo. For Linux hosts where OpenSearch fails its virtual memory check, set the Linux engine's vm.max_map_count to at least 262144. Start Docker Desktop before running these commands on Windows.

~~~sh
python scripts/setup.py
docker compose build api
docker compose up -d --no-build --scale worker=2
docker compose exec -T api ulpf demo --repeat 10
python scripts/setup.py --demo-token
~~~

Open the [operator console](http://127.0.0.1:8080). Sign in with the generated local token. Keep that token private.

1. Open **Event explorer**, enter endpoint IP *192.0.2.24*, select *blocked*, and apply the filters. Open a capture to inspect its rule lineage and download the original bytes or signed evidence.
2. Open **Parser workbench**, load the WAF example, and validate it. The original WAF pack expects *client_ip*. The candidate also accepts *remote_ip*.
3. Save the candidate and choose **Compare on archive**. Start the replay for Edge WAF. Review the quarantined and corrected projections, then publish the candidate as a named dataset.
4. Open **Datasets** to download the reviewed OCSF NDJSON and Parquet objects.

[Air-gapped installation](docs/airgap.md) · [API contract](contracts/openapi.yaml) · [Capacity and operations](docs/scaling.md) · [Original evaluation record](docs/validation.md) · [Latest source release](https://github.com/charan22-eng/replayable-log-pipeline/releases/latest) · [Offline bundle and demo (v0.2.0)](https://github.com/charan22-eng/replayable-log-pipeline/releases/tag/v0.2.0)

## What the pipeline guarantees

| Stage | Behavior |
|---|---|
| **Capture** | HTTP admissions return only after Kafka acknowledges a complete frame. The stream UUID, partition, and offset identify each capture. The same bytes can occur under multiple capture IDs. |
| **Archive** | Compressed segments preserve input bytes. The archive verifies the payload and segment hashes. PostgreSQL commits the checkpoint and projection job together. Imported originals are archived with per-record byte ranges. |
| **Transform** | The worker pins the engine, OCSF schema and parser pack. It emits normalized, partial, or quarantined records with diagnostics and mapping lineage. |
| **Deliver** | OpenSearch uses deterministic document IDs per dataset. Parquet files become readable through committed manifests. Workers can retry either delivery stage. |
| **Replay** | A run freezes the verified archive selection and pins two releases. The comparison reconciles IDs and input hashes before reporting differences. Publishing creates a named historical dataset. Live activation applies to future archived batches. |

UDP is best-effort. Syslog framing failures and collector drops are measured separately from broker admissions. On a single host, the broker and volumes share a failure domain. Raw retention and recovery procedures are in the operations guide.

## Connect a source

Register the source via **POST /api/v1/sources** with the admin credential. The request accepts an ID, label, vendor, pack ID, IANA time zone, and an optional peer IP or client certificate fingerprint. Each legacy peer IP and TLS client fingerprint maps to one registered source. Sender claims in the payload are kept separate from this registry identity.

| Listener | Default bind on the host | Frame |
|---|---|---|
| HTTP | 127.0.0.1:8080 | Single binary request body at /api/v1/ingest/{source} |
| UDP Syslog | 127.0.0.1:1514 | Datagram |
| TCP Syslog | 127.0.0.1:1514 | LF or CRLF terminated message |
| Octet-counted Syslog | 127.0.0.1:1601 | Byte count, space, message |
| Mutual TLS Syslog | 127.0.0.1:6514 with *deploy/tls.yaml* | Octet-counted message and registered client certificate |

Use the ingest credential for binary HTTP capture. For a file, the CLI streams the original to the archive. Choose *line*, *csv*, or *whole* framing. Use *whole* for a single XML document or opaque binary record.

~~~sh
ulpf ingest file ./gateway.csv --source csv-gateway --framing csv
ulpf pack test ./fixtures/waf-v2.yaml
ulpf evidence verify ./ulpf-evidence.json --trusted-key INVESTIGATOR_PUBLIC_KEY_HEX
~~~

Use the CLI from a built Linux binary, or run it inside the application container and mount the input as read-only. The command-line evidence verifier checks the signature and exact payload hash. Give it the public key obtained through your organization’s evidence process to verify signer identity.

### Test with live RIPE routing data

On a host with internet access, start the RIPE RIS Live connector while the local stack is running. It requires Python and `curl`. For the extracted air-gap demo, add `--credentials-root output/airgap-linux-amd64` to use that deployment’s `.env`.

~~~sh
python scripts/ripe_live.py
~~~

The connector registers **RIPE RIS Live**, installs its parser pack into the active release, and forwards up to one BGP update every three seconds from the `rrc00` collector. The archive keeps the JSON payload as sent by RIPE. The projection uses the pipeline receive time and maps the BGP peer IP. The original payload also contains the collector timestamp, AS path, and announced and withdrawn prefixes. Open **RIPE RIS Live** from the Overview source register and leave **Follow live** on in Event Explorer. The default test runs for one hour. Press Ctrl+C to stop a foreground run. [RIPE RIS Live manual](https://ris-live.ripe.net/manual/)

Open a capture and select **Routing update** to inspect prefixes and the AS path. Read **Field lineage** to trace the peer IP into the OCSF record and **Original bytes** to view the archived JSON. The release video shows a replay of 20 real RIPE updates that the original active release had quarantined.

[Routing update screenshot](docs/images/ripe-routing.png) · [Replay comparison screenshot](docs/images/ripe-replay.png)

## Parser coverage

The starter corpus uses documented public layouts and synthetic addresses. It covers legacy and RFC 5424 Syslog, selected Cisco ASA messages, the documented 130-column PAN-OS Traffic snapshot, FortiGate forward traffic, Suricata 8 EVE flow, DNS v3, HTTP and alerts, CEF, LEEF 1.0 and 2.0, CSV, XML, and a synthetic proprietary format. Unsupported records keep their original bytes and enter quarantine with a reason. A new source that shares a wire format can use a YAML mapping without rebuilding the application.

Test a new pack against representative fixtures, install a candidate, and compare it with the active release. Operator actions and evidence reads enter the audit log. The default roles are viewer, investigator, operator, administrator, and ingest. The investigator and administrator can retrieve original evidence.

## Query and export

The console uses OpenSearch for cross-vendor filters. Data lake consumers read the Parquet manifest through the API. The signed replay evidence and original captures live under separate permissions.

~~~sh
python -m pip install duckdb
python scripts/lake_query.py --query analytics/investigate.sql
python scripts/lake_query.py --query analytics/features.sql --csv output/features.csv
docker compose exec -T worker ulpf lake compact --dataset live --rows 25000
~~~

The feature query produces one-minute windows by source and projection release. Coverage columns record whether byte totals were present. The compactor validates event IDs and raw hashes before replacing manifest membership.

## Verification and benchmark

[Open the Prometheus and Grafana setup guide](docs/monitoring.md) for live admission rates, archive lag, worker errors and collector drops.

[Six runner trials and both performance criteria](docs/sustained.md) · [Earlier run, lag chart and acceptance criteria](docs/benchmark-audit.md).

### Diagnosing generator pressure

Run `node scripts/encoder-bench.mjs` to compare the original encoder with templates compiled once per fixture. On Windows with Node 24.11.1 the median for 100,000 payloads fell from **763.50 ms to 526.03 ms** (31.1% less time). The comparison cycles through 12 normalized fixtures, warms each encoder with 10,000 iterations and alternates execution order over eight rounds. CI checks byte equality across all five formats. This measures encoding alone. The end-to-end results below predate this change.

New runs schedule the first request at zero. Run `node scripts/audit.mjs output/benchmark-15min.json` after the benchmark to see the injector diagnostics.

| Signal | How to investigate |
| --- | --- |
| Skips at the concurrency cap | Compare peak outstanding requests and admission p95 with the configured cap before changing concurrency. |
| Missed cutoff slots | Check process CPU and event loop delay. The delay monitor samples every 10 ms, so compare against an idle run. |
| High search p95 with fast admissions | Check archive lag, pending jobs and container samples to locate downstream pressure. |

Admission latency covers successful API calls through JSON decoding, including late completions. Process CPU includes concurrent probes and waiting for outstanding requests. The two skip categories sum to `injectorOverload`. Missing observations remain unknown.

### Full pipeline verification

~~~sh
cargo test --locked
npm ci --prefix web
npm run build --prefix web
python scripts/smoke.py
docker compose up -d --no-build --scale worker=4
node scripts/benchmark.mjs --rate 2000 --seconds 900 --warmup 30 --workers 4 --seed 26156 --out output/benchmark-15min.json
python scripts/benchmark_matrix.py
~~~

The smoke test verifies exact raw and file bytes, distinct IDs for repeated payloads, evidence signatures, access restrictions, a replayed parser change, and OCSF plus DuckDB output. Use a dedicated Compose test project for *scripts/transports.py*, *scripts/recovery.py*, and *scripts/operational_smoke.py*. Stop other workloads before a benchmark. The matrix runner creates disposable synthetic-data projects for one, two, and four workers, balanced and skewed traffic, and repeated trials.

The recorded v0.1.0 measurements use a Windows i5-13420H host with 12 logical CPUs and 7.58 GiB allocated to Docker. The generator uses mixed synthetic records averaging 1 KiB.

| Duration | Workers | Offered events/s | Broker admissions/s | p95 search visibility | Admitted and reconciled |
|---:|---:|---:|---:|---:|---:|
| 35 seconds | 2 | 2,000 | 1,999.4 | 7.24 s | 69,994 |
| 15 minutes | 4 | 2,000 | 1,923.2 | 5.18 s | 1,730,929 |

The earlier single 15-minute run recorded zero failed admission requests and 69,071 generator slots that never sent a request. Archive and OpenSearch totals matched after drain. A sample of 209 successful probes measured search visibility. The run fell short of the 2,000 admissions/s and five-second p95 targets. The larger 3-billion-events/day figure is a reference sizing model. [Sustained benchmark data](https://github.com/charan22-eng/replayable-log-pipeline/releases/download/v0.1.0/benchmark-15min.json) · [Worker and source-skew qualification](https://github.com/charan22-eng/replayable-log-pipeline/releases/download/v0.1.0/benchmark-matrix.json)

## Troubleshooting

- **Console unavailable**. Confirm the Docker Linux engine is running and *docker compose ps* lists the API. Its default host port is 8080.
- **Windows reports a forbidden port bind**. Pick an available host port. For octet-counted TCP, set `ULPF_OCTET_PORT=16001` in the local `.env` and use that port on the sender.
- **Ingest returns 503**. Check the archive heartbeat, disk reserve, and broker lag in **Pipeline health**. Check *docker compose logs archive kafka worker*.
- **Source events are quarantined**. Inspect the selected pack, variant and field lineage. Confirm the fixture matches the declared vendor layout.
- **Sinks fall behind**. Inspect the backlog and retries before increasing workers. A hot source can still saturate its archive partition. The reference object-store profile is *deploy/seaweed.yaml*.
- **Recover the deployment**. Snapshot a drained single-host project with *scripts/snapshot.py save*. Restore to an empty project with a matching image and free host ports.

## License

Original code is Apache-2.0. Upstream OCSF schema material and notices are under [schemas](schemas). [Format documentation and fixture provenance](docs/scaling.md#supported-source-provenance) identifies the source of each mapping.
