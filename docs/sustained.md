# Sustained throughput and visibility

The [original three-run experiment](https://github.com/charan22-eng/replayable-log-pipeline/actions/runs/50680081314) used three disposable Linux runners with four logical CPUs each. Each runner hosted the generator, four workers and the full Docker Compose stack. After a 30-second warmup, the injector scheduled 2,000 requests per second for 900 seconds with a limit of 256 outstanding requests. Dedicated visibility probes are excluded from the event counts.

**All three runs reconciled after drain. All three missed the throughput gate.** Archive and search totals each matched 5,364,532 admissions across the runs. None of the dispatched requests failed. Among 35,468 skipped slots, 35,454 hit the concurrency limit and 14 missed the cutoff. Another 153 admissions completed after the measurement window. Observed search visibility p95 stayed below five seconds in each run. All 1,131 admitted probes were observed.

| Metric / seed | 26157 | 26158 | 26159 |
| --- | ---: | ---: | ---: |
| Scheduled | 1800000 | 1800000 | 1800000 |
| Skipped at concurrency cap | 4247 | 30385 | 822 |
| Missed at cutoff | 12 | 1 | 1 |
| Failed requests | 0 | 0 | 0 |
| Admitted including late arrivals | 1795741 | 1769614 | 1799177 |
| Completed after cutoff | 132 | 11 | 10 |
| In-window admissions/s | 1995.12 | 1966.23 | 1999.07 |
| Archive delta | 1795741 | 1769614 | 1799177 |
| Search delta | 1795741 | 1769614 | 1799177 |
| Peak sampled archive lag | 2022 | 2023 | 1824 |
| Admission p95 (ms) | 21.66 | 86.21 | 16.86 |
| Injector event loop p95 (ms) | 11.63 | 29.36 | 11.32 |
| Injector process CPU (s) | 522.6 | 680.1 | 478.9 |
| Observed visibility probes | 376 | 367 | 388 |
| Missing visibility probes | 0 | 0 | 0 |
| Probe admission failures | 0 | 0 | 0 |
| Observed visibility p95 (ms) | 2276.3 | 2558.2 | 2182.2 |
| Reconciliation | pass | pass | pass |
| Throughput target | fail | fail | fail |
| Visibility target | pass | pass | pass |
| All gates | not met | not met | not met |

## Why the distinction matters

The 15-minute window contains exactly 1,800,000 scheduled slots. A single late admission makes 2,000 in-window completions per second impossible at that offered rate. A failed throughput gate here is meaningful for schedule fidelity, but does not establish a maximum service rate. Reconciliation checks unique receipt counts, sampled digests and archive and search counts. It does not independently verify every stored byte.

Concurrency saturation was most visible on seed 26158. Its admission p95 reached 86.21 ms, versus 16.86 and 21.66 ms in the other trials. The runners had different CPU models. Neither hardware nor scheduling was controlled closely enough to attribute the difference to seed alone. A skipped slot tells us that the injector could not dispatch on schedule. It cannot by itself identify the bottleneck inside the stack.

## Reproduce

Run **Sustained pipeline measurements** with the `original` workload. The [workflow](../.github/workflows/sustained.yml) keeps the individual reports even on a failed gate. It also compares all three trials after the runs finish. Display the [compact counters](trials.json) locally with Node 24.

```sh
node scripts/compare-runs.mjs docs/trials.json
node --test scripts/audit.test.mjs scripts/injector.test.mjs
```

The summary recomputes checks from each trial, excludes container identifiers and keeps a peak from the sampled lag history. It does not pool percentiles. The earlier [single-run audit](benchmark-audit.md) used different hardware and a different injector, so a direct attribution of the rate difference to the encoder change would require another controlled experiment.
