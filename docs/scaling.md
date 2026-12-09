# Capacity and operations

## Reference load model

The design point is 3 billion events per day at an average of 1 KiB. The average is 34,722 events/s and 35.56 MB/s raw. At a 3× peak, the input is 104,167 events/s and 106.67 MB/s. Thirty days generate 92.16 TB of raw bytes before compression, protection copies, and derived data.

| Quantity | Calculation |
|---|---|
| Kafka outage buffer | Peak bytes/s × outage window × broker replicas, plus metadata and headroom |
| Archive storage | Raw bytes/day × measured compressed fraction × retention days × required copies |
| Lake storage | Measured Parquet bytes/event × daily events × lake retention days |
| Search storage | Measured indexed bytes/event × searchable events × shard replicas, plus merge headroom |
| Workers by stage | Peak events/s ÷ measured per-worker throughput at 70% utilization, rounded up |
| Partitions | Validate against hottest source, broker bandwidth and archive worker assignments |

Use measured stage throughput to refine the model. Validate a cluster under peak load, partition skew and replica degradation before making a production capacity claim. The reference deployment uses replicated Kafka, archive workers with explicit disjoint partition assignments, independent projection workers, a shared object store, protected PostgreSQL, and independently sized search nodes.

For a one-hour outage at the reference peak with three Kafka replicas, budget 1.152 TB of raw broker buffering before overhead. The single-host sustained sample reached about 1,917 events/s at both archive and search near the window end. Use that measurement as a baseline for future isolated stage tests. Measure each stage's saturation rate and the hottest source partition separately before assigning node counts. [Sustained benchmark](https://github.com/charan22-eng/replayable-log-pipeline/releases/download/v0.1.0/benchmark-15min.json)

## Persistence and recovery

- Kafka automatic size and age expiry are disabled for the raw topic. Retain a backup or equivalent protected copy of verified archives before pruning Kafka history.
- The local snapshot tool copies PostgreSQL, Kafka and object storage while the data plane is quiescent. Restore into a fresh project with the engine image that wrote the projections. Rebuild OpenSearch from existing job manifests.
- Storage pressure engages collector backpressure. Monitor archive lag, oldest outstanding batch, disk headroom and sink retry state. Record the broker’s durability domain separately from the archive retention policy.
- Retain previous engine images for historical projections. Release activity records each engine fingerprint. PostgreSQL migration files are ordered and immutable after deployment.
- Lake compaction publishes new manifest membership after verifying IDs and hashes. Keep older referenced objects until readers finish using those manifests.
- The local filesystem demo has one failure domain. For a multi-host deployment, set Kafka TLS and SASL parameters, replicated storage, access separation, secrets injection, and an appropriate recovery point and recovery time budget.

## Supported source provenance

The corpus consists of original synthetic messages derived from published layouts. The schema contract is generated from the OCSF 1.9.0 tag and validates the subset of fields the pipeline emits.

- [OCSF 1.9.0 release](https://github.com/ocsf/ocsf-schema/releases/tag/1.9.0)
- [Syslog RFC 5424](https://datatracker.ietf.org/doc/html/rfc5424)
- [Cisco ASA messages](https://www.cisco.com/c/en/us/td/docs/security/asa/syslog/asa-syslog/syslog-messages-101001-to-199021.html)
- [PAN-OS Traffic fields](https://docs.paloaltonetworks.com/ngfw/administration/monitoring/use-syslog-for-monitoring/syslog-field-descriptions/traffic-log-fields)
- [FortiOS 7.2.5 log fields](https://docs.fortinet.com/document/fortigate/7.2.5/fortios-log-message-reference/357866/log-message-fields)
- [Suricata 8.0.3 EVE](https://docs.suricata.io/en/suricata-8.0.3/output/eve/eve-json-format.html)
- [ArcSight CEF standard](https://www.microfocus.com/documentation/arcsight/arcsight-smartconnectors-24.1/pdfdoc/cef-implementation-standard/cef-implementation-standard.pdf)
- [IBM LEEF guide](https://www.ibm.com/docs/SS42VS_DSM/pdf/b_Leef_format_guide.pdf)
