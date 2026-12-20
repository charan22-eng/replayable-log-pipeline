// Roll up independent trials without pooling percentiles or discarding failed runs.
import { readFile } from 'node:fs/promises'
import { pathToFileURL } from 'node:url'
import { capacity } from './capacity.mjs'
import { audit } from './audit.mjs'

const counters = [
  'run', 'started', 'sourceSeed', 'workers', 'offeredRate', 'durationSeconds', 'warmupSeconds',
  'hotSource', 'host', 'offered', 'admitted', 'completedInWindow', 'injectorOverload',
  'failed', 'uniqueCaptureIds', 'duplicateIds', 'digestMismatch', 'archiveDelta',
  'searchDelta', 'drained', 'drainSeconds', 'healthSampleFailures', 'injector', 'latencyMs'
]

export function compact(report) {
  const lag = (report.healthSamples ?? []).map(s => s.lag).filter(Number.isFinite)
  return {
    ...Object.fromEntries(counters.map(k => [k, report[k]])),
    lagSamples: lag.length, peakObservedLag: lag.length ? Math.max(...lag) : null,
  }
}

const fmt = (x, places = 0) => Number.isFinite(x) ? x.toFixed(places) : 'unknown'

export function compare(trials) {
  if (!Array.isArray(trials) || trials.length < 2) throw Error('Supply at least two trials')
  for (const key of ['sourceSeed', 'run']) {
    const keys = new Set(trials.map(r => r[key]))
    if (keys.has(undefined) || keys.has(null) || keys.size !== trials.length) throw Error('Missing or duplicate ' + key)
  }
  const first = trials[0]
  for (const key of ['offeredRate', 'durationSeconds', 'workers', 'hotSource', 'warmupSeconds']) {
    if (first[key] == null || trials.some(r => r[key] !== first[key])) throw Error('Incompatible ' + key)
  }
  const rows = [...trials].sort((a,b) => a.sourceSeed-b.sourceSeed)
  const header = label => '| ' + label + ' | ' + rows.map(r => r.sourceSeed).join(' | ') + ' |'
  const lines = [header('Metric / seed'), '| --- |' + ' ---: |'.repeat(rows.length)]
  const audited = rows.map(r => audit(r))
  const add = (label, f) => lines.push('| ' + label + ' | ' +
    rows.map((r, i) => f(r, audited[i])).join(' | ') + ' |')
  add('Scheduled', r => fmt(r.offered))
  add('Skipped at concurrency cap', r => fmt(r.injector?.saturated))
  add('Missed at cutoff', r => fmt(r.injector?.missedDeadline))
  add('Failed requests', r => fmt(r.failed))
  add('Admitted including late arrivals', r => fmt(r.admitted))
  add('Completed after cutoff', r => fmt(r.admitted-r.completedInWindow))
  add('In-window admissions/s', (_, a) => fmt(a.rate,2))
  add('Archive delta', r => fmt(r.archiveDelta))
  add('Search delta', r => fmt(r.searchDelta))
  add('Peak sampled archive lag', r => fmt(r.peakObservedLag))
  add('Admission p95 (ms)', r => fmt(r.injector?.admissionMs?.p95,2))
  add('Injector event loop p95 (ms)', r => fmt(r.injector?.eventLoopDelayMs?.p95,2))
  add('Injector process CPU (s)', r => fmt(r.injector?.cpuMs/1000,1))
  add('Observed visibility probes', r => fmt(r.latencyMs?.probes))
  add('Missing visibility probes', r => fmt(r.latencyMs?.missingObservations))
  add('Probe admission failures', r => fmt(r.latencyMs?.admissionFailures))
  add('Observed visibility p95 (ms)', r => fmt(r.latencyMs?.p95,1))
  add('Reconciliation', (_, a) => a.integrity)
  const isCapacity = first.offeredRate === 2050 && first.injector?.concurrency === 1024 &&
    first.workers === 4 && first.durationSeconds === 900 && first.warmupSeconds === 30 && !first.hotSource
  if (rows.some(r => r.injector?.concurrency !== first.injector?.concurrency)) {
    throw Error('Incompatible injector concurrency')
  }
  add(isCapacity ? 'Full offered rate (2,050/s)' : 'Throughput target', (_, a) => a.throughput)
  add('Visibility target', (_, a) => a.visibility)
  add(isCapacity ? 'Strict schedule gates' : 'All gates', (_, a) => a.accepted ? 'pass' : 'not met')
  if (isCapacity) {
    add('Service objective (2,000/s and p95 ≤ 5 s)', r => capacity(r).accepted ? 'pass' : 'not met')
  }
  return lines.join('\n')
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const args = process.argv.slice(2)
  const reduce = args[0] === '--compact'
  if (reduce) args.shift()
  const inputs = await Promise.all(args.map(async path => JSON.parse(await readFile(path, 'utf8'))))
  const trials = inputs.flat().map(r => Array.isArray(r.healthSamples) ? compact(r) : r)
  const table = compare(trials)
  console.log(reduce ? JSON.stringify(trials,null,2) : table)
}
