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
