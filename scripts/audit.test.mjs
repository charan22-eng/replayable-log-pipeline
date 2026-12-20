import test from 'node:test'
import assert from 'node:assert/strict'
import { audit, markdown } from './audit.mjs'

const report = {
  offeredRate: 100, durationSeconds: 10, offered: 1000, admitted: 1000,
  completedInWindow: 1000, failed: 0, injectorOverload: 0, uniqueCaptureIds: 1000,
  duplicateIds: 0, digestMismatch: 0, archiveDelta: 1000, searchDelta: 1000, drained: true,
  latencyMs: { probes: 20, admittedProbes: 20, missingObservations: 0, admissionFailures: 0,
    p50: 40, p95: 5000, p99: 5100 },
}
test('accepts exact limits', () => assert.equal(audit(report).accepted, true))
test('late admissions reconcile but miss throughput', () => {
  const result = audit({...report, completedInWindow: 995})
  assert.equal(result.integrity, 'pass')
  assert.equal(result.throughput, 'fail')
  assert.equal(result.accepted, false)
})
for (const [key,value] of Object.entries({ archiveDelta: 999, searchDelta: 998, drained: false,
  digestMismatch: 1, duplicateIds: 1, uniqueCaptureIds: 900, failed: 1, admitted: null })) {
  test('recomputes ' + key, () => {
    assert.equal(audit({...report, reconciled: true, [key]: value}).integrity, 'fail')
  })
}
test('missing observations cannot pass', () => {
  for (const patch of [{ probes: 0 }, { missingObservations: 1 }, { admissionFailures: 1 },
    { admissionFailures: undefined }, { p50: 5050 }]) {
    assert.equal(audit({...report, latencyMs: {...report.latencyMs,...patch}}).visibility, 'unknown')
  }
})
test('legacy report preserves observed breach without inventing probe counts', () => {
  const r = {...report, latencyMs: {probes: 209, p50:3292, p95:5182, p99:6048}}
  assert.equal(audit(r).visibility, 'fail')
  assert.match(markdown(r,audit(r)), /Missing observations \*\*unknown/)
})

import { compare, compact } from './compare-runs.mjs'

const trial = {...report, run:'a', sourceSeed:1, workers:4, hotSource:false, warmupSeconds:30,
  healthSamples:[{lag:21},{lag:4}]}
const second = {...trial, run:'b', sourceSeed:2, completedInWindow:995, healthSamples:[]}

test('rollup keeps late admissions and distinguishes absent lag samples from zero', () => {
  const output = compare([second, trial].map(compact))
  assert.ok(output.includes('| Peak sampled archive lag | 21 | unknown |'))
  assert.ok(output.includes('| Completed after cutoff | 0 | 5 |'))
  assert.ok(output.includes('| All gates | pass | not met |'))
  assert.equal(compact(trial).healthSamples, undefined)
})

test('do not combine repeated trials or different schedules', () => {
  for (const patch of [{workers:2},{sourceSeed:1},{run:'a'},{durationSeconds:20},
                       {warmupSeconds:1},{offeredRate:999},{hotSource:true}]) {
    assert.throws(() => compare([trial, {...second, ...patch}]))
  }
})

test('reject inconsistent generator diagnostics', () => {
  const injector = { saturated:0, missedDeadline:0, admissionMs:{ samples:1000 } }
  assert.equal(audit({...report,injector}).integrity, 'pass')
  for (const patch of [{saturated:2}, {missedDeadline:-1}, {admissionMs:{samples:999}}]) {
    assert.equal(audit({...report,injector:{...injector,...patch}}).integrity, 'fail')
  }
})

import { capacity } from './capacity.mjs'

test('capacity objective remains separate from exact offered load', () => {
  const sample = {...report, durationSeconds:900, workers:4, warmupSeconds:30, hotSource:false,
    offeredRate:2050, offered:1845000, admitted:1845000, completedInWindow:1800000,
    uniqueCaptureIds:1845000, archiveDelta:1845000, searchDelta:1845000,
    injector:{concurrency:1024, saturated:0, missedDeadline:0, admissionMs:{samples:1845000}}}
  assert.equal(audit(sample).accepted, false)
  assert.equal(capacity(sample).accepted, true)
  assert.equal(capacity({...sample,completedInWindow:1799999}).accepted, false)
  assert.equal(capacity({...sample,latencyMs:{...sample.latencyMs,p95:5100}}).accepted, false)
  assert.equal(capacity({...sample,archiveDelta:1844999}).accepted, false)
  assert.throws(() => capacity({...sample,workers:2}))
})

test('published baseline keeps all three failed throughput gates and matching counts', async () => {
  const {readFile} = await import('node:fs/promises')
  const load = path => readFile(new URL(path, import.meta.url), 'utf8')
  const rows = JSON.parse(await load('../docs/trials.json'))
  assert.deepEqual(rows.map(r => r.sourceSeed), [26157,26158,26159])
  assert.equal(rows.reduce((total,r) => total+r.admitted,0),5364532)
  assert.ok((await load('../docs/sustained.md')).replaceAll('\r','').includes(compare(rows)))
  for (const row of rows) {
    const result = audit(row)
    assert.equal(result.integrity, 'pass')
    assert.equal(result.throughput, 'fail')
    assert.equal(result.visibility, 'pass')
  }
})

test('published capacity meets service objective without claiming exact schedule fidelity', async () => {
  const {readFile} = await import('node:fs/promises')
  const load = path => readFile(new URL(path, import.meta.url), 'utf8')
  const rows = JSON.parse(await load('../docs/capacity.json'))
  assert.deepEqual(rows.map(r => r.sourceSeed), [26157,26158,26159])
  const sum = key => rows.reduce((total, row) => total + row[key], 0)
  assert.equal(sum('admitted'), 5534958)
  assert.equal(sum('admitted') - sum('completedInWindow'), 87)
  assert.equal(sum('injectorOverload'), 42)
  assert.ok(rows.every(r => capacity(r).accepted && !audit(r).accepted))
  assert.ok((await load('../docs/sustained.md')).replaceAll('\r','').includes(compare(rows)))
  const altered = {...rows[1], injector:{...rows[1].injector, concurrency:256}}
  assert.throws(() => compare([rows[0], altered]), /concurrency/)
})
