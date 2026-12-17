import { randomUUID, createHash } from 'node:crypto'
import { readFile, writeFile, mkdir } from 'node:fs/promises'
import { execFile, execFileSync } from 'node:child_process'
import { parseArgs, promisify } from 'node:util'
import { setTimeout as sleep } from 'node:timers/promises'
import os from 'node:os'
import path from 'node:path'

const { values } = parseArgs({ options: {
  url: { type:'string', default:'http://127.0.0.1:8080' },
  rate: { type:'string', default:'2000' },
  seconds: { type:'string', default:'900' },
  warmup: { type:'string', default:'30' },
  concurrency: { type:'string', default:'256' },
  workers: { type:'string', default:'2' },
  project: { type:'string', default:'ulpf' },
  hot: { type:'boolean', default:false },
  seed: { type:'string', default:'26156' },
  out: { type:'string', default:'output/benchmark.json' },
}})
const positive = (key, zero = false) => {
  const value = Number(values[key])
  if (!Number.isInteger(value) || value < (zero ? 0 : 1)) throw new Error('Invalid ' + key)
  return value
}
const rate = positive('rate')
const seconds = positive('seconds')
const warmup = positive('warmup', true)
const concurrency = positive('concurrency')
const seed = positive('seed')
const workerCount = positive('workers')
const root = new URL('../', import.meta.url)
const config = Object.fromEntries((await readFile(new URL('.env', root), 'utf-8')).split(/\r?\n/).filter(row => /^[A-Z_]+=/.test(row))
  .map(row => [row.slice(0,row.indexOf('=')),row.slice(row.indexOf('=')+1)]))
const corpus = JSON.parse(await readFile(new URL('fixtures/corpus.json', root), 'utf-8'))
  .filter(item => item.status === 'normalized' && item.raw && ['fortigate','waf','cef','cisco-asa','suricata'].includes(item.source.pack))
const run = randomUUID().slice(0,8)
const sources = Array.from({length:16}, (_,i) => ({ ...corpus[i % corpus.length].source, id:'bench-' + run + '-' + i, label:'Benchmark ' + run + ' / ' + i }))
const probe = { ...sources[0], id:'probe-' + run, label:'Latency probe ' + run }

async function fetchApi(endpoint, { method='GET', body, role='ADMIN' } = {}) {
  const response = await fetch(values.url + endpoint, { method,
    headers:{ Authorization:'Bearer ' + config['ULPF_' + role + '_TOKEN'], ...(body && {'Content-Type': typeof body === 'string' ? 'application/json' : 'application/octet-stream'}) },
    body, signal:AbortSignal.timeout(30000) })
  if (!response.ok) throw new Error(endpoint + ' HTTP ' + response.status)
  return response
}
async function api(endpoint, options) { return (await fetchApi(endpoint,options)).json() }
async function waitFor(callback, timeout=120000) {
  const deadline = performance.now() + timeout
  while (performance.now() < deadline) {
    try { const result = await callback(); if (result) return result } catch {}
    await sleep(350)
  }
  throw new Error('Timed out waiting for the pipeline')
}
const overview = () => api('/api/v1/overview')
await waitFor(async () => (await api('/healthz')).accepting)
for (const source of [...sources, probe]) await api('/api/v1/sources', {method:'POST',body:JSON.stringify(source)})

function payload(sample, sequence) {
  const marker = ' seq=' + sequence + ' '
  const raw = sample.raw
  if (sample.source.pack === 'suricata' || sample.source.pack === 'waf') {
    const event = JSON.parse(raw)
    const base = JSON.stringify({...event, bench:marker})
    return Buffer.from(JSON.stringify({...event, bench:marker + 'x'.repeat(Math.max(0,1024-Buffer.byteLength(base)))}))
  }
  if (sample.source.pack === 'cef') return Buffer.from(raw + ' bench=' + String(sequence).padEnd(Math.max(12,1017-raw.length),'x'))
  if (sample.source.pack === 'fortigate') return Buffer.from(raw + ' bench=' + String(sequence).padEnd(Math.max(12,1017-raw.length),'x'))
  return Buffer.from(raw + marker + 'x'.repeat(Math.max(0,1024-Buffer.byteLength(raw+marker))))
}

function quantile(sorted, q) {
  return sorted.length ? Math.round(sorted[Math.min(sorted.length-1,Math.ceil(q*sorted.length)-1)]*10)/10 : null
}
const execute = promisify(execFile)
async function stats() {
  try {
    const listing = await execute('docker',['compose','-p',values.project,'ps','-q'], {encoding:'utf8',timeout:6000})
    const ids = listing.stdout.trim().split(/\s+/).filter(Boolean)
    if (!ids.length) return []
    const details = await execute('docker',['stats','--no-stream','--format','{{json .}}',...ids],{encoding:'utf8',timeout:10000})
    return details.stdout.trim().split(/\r?\n/).map(row => JSON.parse(row))
  } catch { return [] }
}

async function drive(duration, measure) {
  const started = performance.now()
  const deadline = started + duration*1000
  const offered = rate*duration
  const inflight = new Set()
  const receipts = new Set()
  let generated=0, admitted=0, failed=0, injectorOverload=0, sentBytes=0, digestMismatch=0, duplicateIds=0
  const sampleError = []
  let completedInWindow=0
  while (performance.now() < deadline) {
    const schedule = Math.min(offered,Math.floor((performance.now()-started)*rate/1000))
    while (generated < schedule) {
      const i = generated++
      if (inflight.size >= concurrency) { injectorOverload++; continue }
      const random = Math.imul((i + seed) ^ ((i + seed) >>> 11), 2654435761) >>> 0
      const index = values.hot && random % 10 < 8 ? 0 : (random >>> 8) % sources.length
      const bytes = payload(corpus[index % corpus.length], i)
      sentBytes += bytes.length
      const sent = api('/api/v1/ingest/' + sources[index].id, {method:'POST',body:bytes,role:'INGEST'}).then(receipt => {
        admitted++
        if (performance.now() < deadline) completedInWindow++
        if (measure) {
          if (receipts.has(receipt.event_id)) duplicateIds++
          receipts.add(receipt.event_id)
          if (i % 997 === 0 && receipt.sha256 !== createHash('sha256').update(bytes).digest('hex')) digestMismatch++
        }
      }).catch(error => { failed++;if(sampleError.length < 5)sampleError.push(error.message) })
      inflight.add(sent)
      void sent.finally(() => inflight.delete(sent))
    }
    await sleep(2)
  }
  await Promise.all(inflight)
  injectorOverload += offered - generated
  return { offered, generated, admitted, completedInWindow, failed, injectorOverload, uniqueCaptureIds:receipts.size,
    duplicateIds, digestMismatch, sentBytes, elapsedSeconds:(performance.now()-started)/1000, sampleError }
}

if (warmup > 0) {
  console.error('Warming up for ' + warmup + ' seconds')
  const initial = await overview()
  const warmed = await drive(warmup,false)
  await waitFor(async () => {
    const result = await overview()
    return result.pending_jobs === 0 && result.archive_lag === 0 &&
      result.search.total === initial.search.total + warmed.admitted &&
      result.archived === initial.archived + warmed.admitted
  })
}
const before = await overview()
const healthSamples=[]
const latencies=[]
let probeCount=0
let admissionFailures=0
let healthSampleFailures=0
let sampling=true
const performanceSamples=[]
async function measureLag() {
  while(sampling) {
    try {
      const info=await overview()
      healthSamples.push({at:new Date().toISOString(),archived:info.archived,searchable:info.search.total,pending:info.pending_jobs,lag:info.archive_lag})
    } catch { healthSampleFailures++ }
    await sleep(2500)
  }
}
async function measureLatency() {
  while(sampling) {
    let admitted=false
    try {
      const start=performance.now()
      const sample=payload(corpus[0],probeCount)
      const result=await api('/api/v1/ingest/'+probe.id,{method:'POST',body:sample,role:'INGEST'})
      admitted=true
      probeCount++
      await waitFor(async () => (await api('/api/v1/events?size=5&source='+probe.id)).events.some(event=>event.event_id===result.event_id),12000)
      latencies.push(performance.now()-start)
    } catch { if (!admitted) admissionFailures++ }
    await sleep(900)
  }
}
const samplingTasks=[measureLag(),measureLatency()]
const started=new Date().toISOString()
const samplesInFlight=[]
const meter=setInterval(() => {
  const latest=healthSamples.at(-1)
  if (latest) console.error('Archive lag ' + latest.lag + '; pending batches ' + latest.pending)
  samplesInFlight.push(stats().then(containers => performanceSamples.push({at:new Date().toISOString(),containers})))
},30000)
console.error('Offering ' + rate + ' events/s for ' + seconds + ' seconds, workers=' + workerCount + ', hot=' + values.hot)
const offered=await drive(seconds,true)
sampling=false
clearInterval(meter)
await Promise.all(samplingTasks)
let drained=true
const drainStart=performance.now()
try { await waitFor(async () => {
  const result=await overview()
  return result.pending_jobs === 0 && result.archive_lag === 0 &&
    result.search.total >= (before.search.total ?? 0) + offered.admitted + probeCount
},120000) } catch { drained=false }
const after=await overview()
const searchDelta=(after.search.total ?? 0)-(before.search.total ?? 0)-probeCount
const archiveDelta=after.archived-before.archived-probeCount
const lastArchive=healthSamples.at(-1)
const lastSearch=healthSamples.findLast(sample=>Number.isFinite(sample.searchable))
const rateSinceStart=(sample,key,initial)=>sample ? (sample[key]-initial)/Math.max(.001,(Date.parse(sample.at)-Date.parse(started))/1000) : null
const samples=latencies.sort((a,b)=>a-b)
await Promise.all(samplesInFlight)
if (!performanceSamples.length) performanceSamples.push({at:new Date().toISOString(),containers:await stats()})
const engine=execFileSync('docker',['info','--format','{{.NCPU}},{{.MemTotal}}'],{encoding:'utf8',timeout:5000}).trim()
const [dockerCpu,dockerMemoryBytes]=engine.split(',').map(Number)
const report={
  run,started,sourceSeed:seed,workers:workerCount,offeredRate:rate,hotSource:values.hot,durationSeconds:seconds,warmupSeconds:warmup,
  host:{platform:os.platform(),cpu:os.cpus()[0]?.model,logicalCpus:os.cpus().length,ramBytes:os.totalmem(),dockerCpu,dockerMemoryBytes},
  ...offered,eventsPerSecond:offered.completedInWindow/seconds,archivedPerSecond:rateSinceStart(lastArchive,'archived',before.archived),
  searchablePerSecond:rateSinceStart(lastSearch,'searchable',before.search.total),
  archiveDelta,searchDelta,drained,reconciled:drained && archiveDelta===offered.admitted && searchDelta===offered.admitted &&
    offered.uniqueCaptureIds===offered.admitted && offered.digestMismatch===0,
  drainSeconds:(performance.now()-drainStart)/1000,latencyMs:{admissionFailures,probes:samples.length,admittedProbes:probeCount,
    missingObservations:probeCount-samples.length,p50:quantile(samples,.5),p95:quantile(samples,.95),p99:quantile(samples,.99)},
  healthSampleFailures,healthSamples,performanceSamples,
}
await mkdir(path.dirname(values.out),{recursive:true})
await writeFile(values.out,JSON.stringify(report,null,2)+'\n')
console.log(JSON.stringify({...report,healthSamples:healthSamples.length,performanceSamples:performanceSamples.length},null,2))
if (!report.reconciled) process.exitCode=1
