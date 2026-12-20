# Changelog

## v0.3.0 · Pipeline monitoring and load testing

- The [Grafana dashboard](https://github.com/charan22-eng/replayable-log-pipeline/blob/v0.3.0/docs/monitoring.md) tracks archive lag, dropped messages and failed jobs using authenticated Prometheus scrapes.
- The injector precompiles payload templates and records skipped slots and request latency. Median encoding time fell 31.1% in a separate microbenchmark.
- The [benchmark audit](https://github.com/charan22-eng/replayable-log-pipeline/blob/v0.3.0/docs/benchmark-audit.md) separates reconciliation from performance. Archive and search counts matched 1,730,929 admissions after drain. The original run missed both the 2,000 events/s target and the 5-second p95 visibility target.

**Source release.** Follow the [setup guide](https://github.com/charan22-eng/replayable-log-pipeline/tree/v0.3.0#readme) to build this version. The [v0.2.0 offline bundle, video and slides](https://github.com/charan22-eng/replayable-log-pipeline/releases/tag/v0.2.0) remain available for that version.
