import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { payload } from './reference-payload.mjs'
import { compilePayload, due, telemetry } from './injector.mjs'

test('preserve exact bytes across fixtures and sequence widths', () => {
  const fixtures = JSON.parse(readFileSync(new URL('../fixtures/corpus.json', import.meta.url)))
  const rows = fixtures.filter(r => r.status === 'normalized' && r.raw &&
    ['fortigate','waf','cef','cisco-asa','suricata'].includes(r.source.pack))
  assert.equal(new Set(rows.map(r => r.source.pack)).size, 5)
  rows.push({source:{pack:'waf'},raw:JSON.stringify({bench:'old',note:'é'.repeat(600)})})
  for (const row of rows) {
    const make = compilePayload(row)
    for (const n of [0, 9, 10, 1799999]) assert.deepEqual(make(n), payload(row,n))
  }
})

test('slot zero and last slot are both due within the window', () => {
  assert.equal(due(0, 1, 1), 1)
  assert.equal(due(0.49, 2000, 2000), 1)
  assert.equal(due(999.5, 2000, 2000), 2000)
  assert.equal(due(1001, 2000, 2000), 2000)
})

test('missing measurements stay null and latency is converted to ms', () => {
  assert.equal(telemetry().finish().admissionMs.p95, null)
  const m = telemetry()
  m.received(2)
  m.dispatched(3)
  m.dispatched(1)
  const stats = m.finish()
  assert.equal(stats.peakInFlight, 3)
  assert.equal(stats.admissionMs.p95, 2)
})
