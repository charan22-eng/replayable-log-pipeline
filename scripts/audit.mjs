// Recompute from raw counters. A balanced archive does not establish service capacity.
import { readFile } from 'node:fs/promises'
import { pathToFileURL } from 'node:url'

const count = n => Number.isSafeInteger(n) && n >= 0
const valid = n => Number.isFinite(n) && n >= 0
const outcome = pass => pass ? 'pass' : 'fail'

export function audit(r, { minRate = r.offeredRate, maxP95 = 5000 } = {}) {
  if (!valid(minRate) || !minRate || !valid(maxP95)) throw Error('Invalid thresholds')
  const errors = []
  const require = (ok, reason) => { if (!ok) errors.push(reason) }
  for (const key of ['offeredRate', 'durationSeconds', 'offered', 'admitted', 'failed',
    'injectorOverload', 'completedInWindow', 'uniqueCaptureIds', 'duplicateIds',
    'digestMismatch', 'archiveDelta', 'searchDelta']) {
    require(count(r[key]), 'Invalid counter ' + key)
  }
  require(r.durationSeconds > 0 && r.offered === r.offeredRate * r.durationSeconds, 'Invalid load schedule')
  require(r.offered === r.admitted + r.failed + r.injectorOverload, 'Unaccounted schedule slots')
  require(r.completedInWindow <= r.admitted, 'Window count exceeds admissions')
  require(r.admitted > 0, 'No admitted events')
  require(r.drained === true, 'Queue did not drain')
  require(r.uniqueCaptureIds === r.admitted && r.duplicateIds === 0, 'Capture IDs do not reconcile')
  require(r.digestMismatch === 0, 'Sampled digest mismatch')
  require(r.archiveDelta === r.admitted, 'Archive count mismatch')
  require(r.searchDelta === r.admitted, 'Search count mismatch')
  if (r.injector != null) {
    const {saturated, missedDeadline, admissionMs} = r.injector
    require(count(saturated) && count(missedDeadline) && saturated + missedDeadline === r.injectorOverload,
      'Skipped slot counters disagree')
    require(admissionMs?.samples === r.admitted, 'Admission sample count mismatch')
  }
  const latency = r.latencyMs ?? {}
  const { probes, admittedProbes, missingObservations, admissionFailures, p50, p95, p99 } = latency
  const percentiles = count(probes) && probes > 0 && [p50,p95,p99].every(valid) && p50 <= p95 && p95 <= p99
  const complete = percentiles && count(missingObservations) && count(admittedProbes)
    && admittedProbes === probes + missingObservations && missingObservations === 0 && admissionFailures === 0
  const rate = r.completedInWindow / r.durationSeconds
  const throughput = valid(rate) ? outcome(rate >= minRate) : 'unknown'
  const visibility = !percentiles ? 'unknown' : p95 > maxP95 ? 'fail' : complete ? 'pass' : 'unknown'
  const integrity = outcome(!errors.length)
  const admissions = outcome(r.failed === 0)
  return { integrity, errors, throughput, visibility, admissions, rate, minRate, maxP95,
    accepted: [integrity, admissions, throughput, visibility].every(x => x === 'pass') }
}

export function markdown(r, result) {
  const latency = r.latencyMs ?? {}
  const samples = (r.healthSamples ?? []).map(s => s.lag).filter(valid)
  const fmt = n => valid(n) ? n.toLocaleString('en-US', { maximumFractionDigits: 2 }) : 'unknown'
  const lines = ['## Benchmark audit', '',
    '| Check | Observation | Target | Result |', '| --- | ---: | ---: | --- |',
    '| Event accounting | ' + fmt(r.admitted) + ' admissions | Exact counts | ' + result.integrity + ' |',
    '| Failed requests | ' + fmt(r.failed) + ' | 0 | ' + result.admissions + ' |',
    '| In-window admissions/s | ' + fmt(result.rate) + ' | ≥ ' + fmt(result.minRate) + ' | ' + result.throughput + ' |',
    '| Search visibility p95 | ' + fmt(latency.p95) + ' ms | ≤ ' + fmt(result.maxP95) + ' ms | ' + result.visibility + ' |',
    '', 'The injector skipped **' + fmt(r.injectorOverload) + '** of ' + fmt(r.offered) +
    ' scheduled requests. Another ' + fmt(r.admitted - r.completedInWindow) + ' admissions completed after the window.',
    '', 'Search probes observed **' + fmt(latency.probes) + '**. Missing observations **' +
    fmt(latency.missingObservations) + '**. Probe admission errors **' + fmt(latency.admissionFailures) + '**.']
  if (r.injector) {
    const m = r.injector
    lines.push('', '### Injector diagnostics', '',
      '| Signal | Measurement |', '| --- | ---: |',
      '| Peak outstanding requests | ' + fmt(m.peakInFlight) + ' / ' + fmt(m.concurrency) + ' |',
      '| Skipped at concurrency cap | ' + fmt(m.saturated) + ' |',
      '| Slots missed at cutoff | ' + fmt(m.missedDeadline) + ' |',
      '| Admission p95 (ms) | ' + fmt(m.admissionMs?.p95) + ' |',
      '| Event loop delay p95 (ms) | ' + fmt(m.eventLoopDelayMs?.p95) + ' |',
      '| Process CPU (ms) | ' + fmt(m.cpuMs) + ' |',
      '| Failed health samples | ' + fmt(r.healthSampleFailures) + ' |')
  }
  if (result.errors.length) lines.push('', ...result.errors.map(x => '- ' + x))
  if (samples.length) {
    const step = Math.ceil(samples.length / 24)
    const peaks = []
    for (let i=0; i<samples.length; i+=step) peaks.push(Math.max(...samples.slice(i,i+step)))
    lines.push('', '### Peak archive lag over time', '',
      'Each bar covers up to ' + step + ' consecutive health samples in capture order. The peak was **' +
      fmt(Math.max(...peaks)) + '** events.', '', '~~~mermaid', 'xychart-beta',
      '  x-axis "Sample group" 1 --> ' + peaks.length,
      '  y-axis "Events behind" 0 --> ' + Math.max(1,...peaks),
      '  bar [' + peaks.join(', ') + ']', '~~~')
  }
  return lines.join('\n')
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const [file, ...args] = process.argv.slice(2)
  if (!file || args.some(x => x !== '--strict')) throw Error('Usage: node scripts/audit.mjs report.json [--strict]')
  const r = JSON.parse(await readFile(file, 'utf8'))
  const result = audit(r)
  console.log(markdown(r, result))
  if (result.integrity !== 'pass' || (args.includes('--strict') && !result.accepted)) process.exitCode = 1
}
