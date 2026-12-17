import { readFileSync } from 'node:fs'
import { payload } from './reference-payload.mjs'
import { compilePayload } from './injector.mjs'

const rows = JSON.parse(readFileSync(new URL('../fixtures/corpus.json', import.meta.url)))
  .filter(r => r.status === 'normalized' && r.raw &&
    ['fortigate','waf','cef','cisco-asa','suricata'].includes(r.source.pack))
const compiled = rows.map(compilePayload)
const modes = [(j,i) => payload(rows[j], i), (j,i) => compiled[j](i)]
function run(make, size) {
  let bytes = 0
  const start = performance.now()
  for (let i=0; i<size; i++) bytes += make(i % rows.length, i).length
  return { ms: performance.now()-start, bytes }
}
for (const mode of modes) run(mode, 10000)
const times = [[], []]
for (let k=0; k<8; k++) {
  let bytes
  for (const j of [k%2, 1-k%2]) {
    const result = run(modes[j], 100000)
    if (bytes !== undefined && result.bytes !== bytes) throw Error('Payload size changed')
    bytes = result.bytes
    times[j].push(+result.ms.toFixed(2))
  }
}
const medians = times.map(t => {
  const sorted = [...t].sort((a,b)=>a-b)
  return (sorted[3]+sorted[4])/2
})
console.log(JSON.stringify({ node:process.version, platform:process.platform, fixtures:rows.length,
  originalMs:times[0], compiledMs:times[1], medians, speedup:medians[0]/medians[1] }))
