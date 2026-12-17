## Benchmark audit

| Check | Observation | Target | Result |
| --- | ---: | ---: | --- |
| Event accounting | 1,730,929 admissions | Exact counts | pass |
| Failed requests | 0 | 0 | pass |
| In-window admissions/s | 1,923.21 | ≥ 2,000 | fail |
| Search visibility p95 | 5,182 ms | ≤ 5,000 ms | fail |

The injector skipped **69,071** of 1,800,000 scheduled requests. Another 42 admissions completed after the window.

Search probes observed **209**. Missing observations **unknown**. Probe admission errors **unknown**.

### Peak archive lag over time

Each bar covers up to 14 consecutive health samples in capture order. The peak was **3,775** events.

~~~mermaid
xychart-beta
  x-axis "Sample group" 1 --> 24
  y-axis "Events behind" 0 --> 3775
  bar [2632, 3011, 3659, 3775, 3042, 2421, 2659, 3036, 2695, 3051, 2834, 3427, 3464, 3025, 2489, 3484, 3045, 3025, 3218, 2621, 3663, 3422, 3025, 2692]
~~~

[Download the original 15-minute report](https://github.com/charan22-eng/replayable-log-pipeline/releases/download/v0.1.0/benchmark-15min.json) and run `node scripts/audit.mjs benchmark-15min.json` from the repository root. Add `--strict` to require the offered rate, zero failed requests, complete probe accounting and p95 at or below five seconds. Without that flag the exit code checks event accounting alone. This historical report fails strict mode. Its latency measurements cover successful probes only.

The audit checks counters and sampled digests. It cannot prove individual event contents without the original archive.
