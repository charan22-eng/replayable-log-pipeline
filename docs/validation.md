# Verification record

The evaluation build ran the synthetic fixture corpus through the same capture, archive and normalization path used by the demo.

| Check | Result |
|---|---|
| Rust tests | Seven tests passed. The fixture test validates the declared source coverage against the bundled OCSF projection contract. |
| API and recovery | The smoke test recovered exact binary and file bytes, verified a signed evidence export, enforced role restrictions, and read a corrected replay in OpenSearch, OCSF NDJSON and DuckDB. |
| Corpus and lake compaction | All 22 captures in the acceptance corpus matched their original bytes, expected projection statuses and hashes. OpenSearch and DuckDB returned the same six blocked captures across four vendors. Compaction preserved the data lake's IDs, raw references and feature query results. |
| Syslog | UDP, newline-delimited TCP, octet-counted TCP and mutual TLS all delivered the test message byte for byte. |
| Shared object storage | The SeaweedFS profile passed the complete smoke test. Recovery passed after the archive worker stopped between object creation and checkpoint commit and during a separate search outage. |
| Admission and replay recovery | HTTP returned 503 while Kafka was down and when the archive disk reserve was raised. Ingestion resumed after Kafka returned and the normal reserve was restored. A replay with pending delivery resumed after its workers restarted. |
| Air-gapped run | The signed bundle verified 25 files and four loaded image IDs. A fresh Compose project started in 56.6 seconds with pulls and builds disabled. The external TCP probe failed as expected. The API ran as UID 10001 with no effective capabilities. |
| Console | The offline browser run exercised cross-vendor filters, field lineage, evidence download, parser validation, replay publication and export. It loaded zero third-party resources and passed a 428-pixel viewport overflow check. |
| Backup and restore | A snapshot of the archive, Kafka volume, and PostgreSQL manifests restored to a fresh project. The original SHA-256 matched and OpenSearch rebuilt the selected projection. |
| Parser activation | A WAF candidate recovered new captures after activation. Rollback restored the prior behavior for new captures while the earlier projection and raw evidence remained available. |

The 15-minute run admitted 1,730,929 events and reconciled the total in the archive and OpenSearch. It recorded a peak sampled archive lag of 3,775 captures and a peak of seven pending projection batches. The report includes host resources and the measured latency distribution. [Sustained benchmark](https://github.com/charan22-eng/replayable-log-pipeline/releases/download/v0.1.0/benchmark-15min.json)

An additional 18 qualification trials exercised one, two and four workers with balanced traffic and a hot source. All reconciled after drain. Each trial used three seconds of warm-up and ten seconds of measurement at 1,000 offered events/s. The short duration and low probe counts qualify the test matrix and its recovery accounting. [Qualification matrix](https://github.com/charan22-eng/replayable-log-pipeline/releases/download/v0.1.0/benchmark-matrix.json)

The machine-readable verification record includes the fresh offline workflow, transport, object storage, recovery and lake checks. [Verification results](https://github.com/charan22-eng/replayable-log-pipeline/releases/download/v0.1.0/verification.json)
