# Sustained throughput and visibility

See also the [capacity trials](#capacity-under-extra-offered-load) with a larger request budget.

## Original schedule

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

## Capacity under extra offered load

The [second experiment](https://github.com/charan22-eng/replayable-log-pipeline/actions/runs/50682496429) kept the four workers, seeds, warmup, 15-minute window and five-second visibility limit. Each injector offered 2,050 requests/s and allowed up to 1,024 outstanding requests. The service objective was fixed at 2,000 completions/s before dispatch. Each Linux runner had four logical CPUs.

All three trials met the service objective. Archive and search deltas reconciled **5,534,958** admissions, with no failed requests and no missing visibility probes. The highest sampled outstanding request counts were 881, 987 and 554. No slots were skipped at the concurrency cap. The injector missed 42 slots at cutoff, and 87 requests completed late, so none achieved exact schedule fidelity.

| Metric / seed | 26157 | 26158 | 26159 |
| --- | ---: | ---: | ---: |
| Scheduled | 1845000 | 1845000 | 1845000 |
| Skipped at concurrency cap | 0 | 0 | 0 |
| Missed at cutoff | 39 | 2 | 1 |
| Failed requests | 0 | 0 | 0 |
| Admitted including late arrivals | 1844961 | 1844998 | 1844999 |
| Completed after cutoff | 42 | 30 | 15 |
| In-window admissions/s | 2049.91 | 2049.96 | 2049.98 |
| Archive delta | 1844961 | 1844998 | 1844999 |
| Search delta | 1844961 | 1844998 | 1844999 |
| Peak sampled archive lag | 2261 | 1748 | 1877 |
| Admission p95 (ms) | 39.97 | 39.65 | 21.58 |
| Injector event loop p95 (ms) | 14.27 | 14.62 | 11.71 |
| Injector process CPU (s) | 524.0 | 530.6 | 423.2 |
| Observed visibility probes | 360 | 357 | 295 |
| Missing visibility probes | 0 | 0 | 0 |
| Probe admission failures | 0 | 0 | 0 |
| Observed visibility p95 (ms) | 2546.1 | 2536.6 | 2514.2 |
| Reconciliation | pass | pass | pass |
| Full offered rate (2,050/s) | fail | fail | fail |
| Visibility target | pass | pass | pass |
| Strict schedule gates | not met | not met | not met |
| Service objective (2,000/s and p95 ≤ 5 s) | pass | pass | pass |

The original schedule and capacity experiments used different runner hardware, concurrency limits and offered rates. This establishes observed service capacity on these runners. It does not isolate the effect of changing concurrency, estimate the maximum rate or establish a production SLA.

## Reproduce

Run **Sustained pipeline measurements** with the `original` workload. The [workflow](../.github/workflows/sustained.yml) keeps the individual reports even on a failed gate. It also compares all three trials after the runs finish. Select `capacity` to repeat the second experiment. The [fixed service check](../scripts/capacity.mjs) and [strict audit](../scripts/audit.mjs) use the same counters and distinct throughput targets. Display the [original](trials.json) and [capacity](capacity.json) records locally with Node 24.

```sh
node scripts/compare-runs.mjs docs/trials.json
node scripts/compare-runs.mjs docs/capacity.json
node --test scripts/audit.test.mjs scripts/injector.test.mjs
```

The summary recomputes checks from each trial, excludes container identifiers and keeps a peak from the sampled lag history. It does not pool percentiles. The earlier [single-run audit](benchmark-audit.md) used different hardware and a different injector, so a direct attribution of the rate difference to the encoder change would require another controlled experiment.
