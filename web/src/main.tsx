import { StrictMode, useCallback, useEffect, useState } from 'react'
import type { FormEvent, ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import {
  Activity, Archive, ArrowDownToLine, ArrowLeft, ArrowRight, Bell, Braces, Check, ChevronRight,
  CircleAlert, Clock3, Database, FileCode2, Filter, Fingerprint, GitCompareArrows, Layers3,
  LayoutDashboard, LockKeyhole, LogOut, RefreshCw, Search, Server, Shield, Terminal, X,
} from 'lucide-react'
import type { Comparison, Event, EventList, LakeManifest, Overview, Packs, Replay, ReplayDetail, Role, Status } from './api'
import { apiRoot, download, post, rawRequest, request } from './api'
import './styles.css'

type Page = 'overview' | 'events' | 'packs' | 'replays' | 'exports'
const fmt = new Intl.NumberFormat('en')
const short = (value: string) => value.slice(0, 10)
const fullTime = (value: string) => new Date(value).toLocaleString(undefined, { hour12: false })
const clock = (value: number | string) => new Date(value).toLocaleTimeString(undefined, { hour12: false, hour: '2-digit', minute: '2-digit', second: '2-digit' })
const handleError = (error: unknown) => error instanceof Error ? error.message : String(error)
const statuses: Status[] = ['normalized', 'partial', 'quarantined']
const classes: Record<number, string> = { 4001: 'Network activity', 4002: 'HTTP activity', 4003: 'DNS activity', 3002: 'Authentication', 2004: 'Detection finding' }
const navigation = [
  { id: 'overview', label: 'Overview', icon: LayoutDashboard },
  { id: 'events', label: 'Event explorer', icon: Search },
  { id: 'packs', label: 'Parser workbench', icon: Braces },
  { id: 'replays', label: 'Replay runs', icon: GitCompareArrows },
  { id: 'exports', label: 'Datasets', icon: Database },
] as const
const sampleWaf = '{"remote_ip":"192.0.2.24","destination":{"ip":"198.51.100.6"},"action":"deny","http":{"method":"GET","status":403}}'
const candidateWaf = [
  'id: waf', 'version: 2.0.0', 'vendor: Synthetic', 'product: Edge WAF', 'decoder: json', 'variants:',
  '  - name: waf-access', '    class: http', '    activity: 0', '    time: [timestamp]', '    fields:',
  '      - {from: [client_ip, remote_ip], to: src_endpoint.ip, transform: ip, required: true}',
  '      - {from: [destination.ip], to: dst_endpoint.ip, transform: ip, required: true}',
  '      - {from: [action], to: disposition_id, transform: disposition, required: true}',
  '      - {from: [http.method], to: http_request.http_method}',
  '      - {from: [http.status], to: http_response.code, transform: http_code}', '',
].join('\n')

function useResource<T>(load: () => Promise<T>, interval = 0) {
  const [data, setData] = useState<T>()
  const [error, setError] = useState('')
  const [revision, setRevision] = useState(0)
  useEffect(() => {
    let active = true
    let busy = false
    async function refresh() {
      if (busy) return
      busy = true
      try {
        const next = await load()
        if (active) { setData(next); setError('') }
      } catch (cause) {
        if (active) setError(handleError(cause))
      } finally { busy = false }
    }
    void refresh()
    const timer = interval ? setInterval(refresh, interval) : undefined
    return () => { active = false; clearInterval(timer) }
  }, [load, interval, revision])
  return { data, error, refresh: () => setRevision(value => value + 1) }
}

function Pill({ children, kind = 'neutral' }: { children: ReactNode; kind?: string }) {
  return <span className={'pill ' + kind}><i />{children}</span>
}
function Warning({ text }: { text: string }) {
  return text ? <div className="notice error" role="alert"><CircleAlert size={16} />{text}</div> : null
}
function Heading({ title, description, actions }: {title: string; description: string; actions?: ReactNode}) {
  return <header className="page-heading"><div><h1>{title}</h1><p>{description}</p></div>{actions && <div className="heading-actions">{actions}</div>}</header>
}
function Empty({ title, detail }: { title: string; detail?: string }) {
  return <div className="empty"><Layers3 size={26} /><b>{title}</b>{detail && <p>{detail}</p>}</div>
}
function Metric({ label, value, sub, icon, tone = '' }: { label: string; value: ReactNode; sub: string; icon: ReactNode; tone?: string }) {
  return <div className={'metric panel ' + tone}><div><span>{label}</span><span className="metric-icon">{icon}</span></div><strong>{value}</strong><small>{sub}</small></div>
}
function Code({ value }: { value: unknown }) { return <pre className="code">{JSON.stringify(value, null, 2)}</pre> }

function Login({ connect, initialError }: {connect: (credential: string, role: Role) => void; initialError: string}) {
  const [credential, setCredential] = useState('')
  const [error, setError] = useState(initialError)
  const [busy, setBusy] = useState(false)
  async function submit(event: FormEvent) {
    event.preventDefault()
    setBusy(true)
    try {
      const response = await request<{role:Role}>(credential.trim(), '/session')
      connect(credential.trim(), response.role)
    } catch (cause) { setError(handleError(cause)) } finally { setBusy(false) }
  }
  return <main className="login-page">
    <div className="login-grid">
      <div className="login-visual"><div className="brand-icon"><Shield size={26} /></div>
        <h1>Replayable Log Pipeline</h1><p>Perimeter event capture, normalization, and forensic replay.</p>
        <div className="login-flow"><span><Archive size={18} />Capture</span><ChevronRight/><span><Layers3 size={18} />Normalize</span><ChevronRight/><span><GitCompareArrows size={18} />Replay</span></div>
      </div>
      <form className="panel login-form" onSubmit={submit}>
        <LockKeyhole className="teal" size={22} /><h2>Connect to the workspace</h2>
        <label htmlFor="workspace-token">Workspace token</label>
        <input id="workspace-token" type="password" autoComplete="off" value={credential} onChange={event => setCredential(event.target.value)} placeholder="Enter your workspace token" required />
        <Warning text={error}/><button className="primary" disabled={busy}>{busy ? 'Connecting…' : 'Connect'}<ArrowRight size={17}/></button>
      </form>
    </div>
  </main>
}

function Timeline({ overview }: {overview: Overview | undefined}) {
  const entries = overview?.search.aggregations?.timeline.buckets.slice(-29) ?? []
  const max = Math.max(1, ...entries.map(entry => entry.doc_count))
  const bands = [max, Math.round(max * .75), Math.round(max * .5), Math.round(max * .25), 0]
  return <section className="panel chart-panel">
    <div className="panel-head"><div><h2>Event volume</h2><p>Searchable captures by receive minute</p></div>
      <div className="legend"><span><i className="legend-teal"/>Processed</span><span><i className="legend-amber"/>Quarantine</span></div>
    </div>
    {entries.length ? <>
      <div className="chart">
        <div className="chart-scale">{bands.map((label, index) => <span key={index}>{fmt.format(label)}</span>)}</div>
        <div className="chart-plot">
          <div className="chart-lines">{bands.map((_, index) => <i key={index} />)}</div>
          <div className="chart-columns">
            {entries.map(entry => <div className="column-slot" key={entry.key}>
              <div className="column" style={{height: 100 * entry.doc_count / max + '%'}} title={fullTime(new Date(entry.key).toISOString()) + ' · ' + entry.doc_count + ' captures'}>
                <span style={{height: 100 * entry.quarantine.doc_count / entry.doc_count + '%'}} />
              </div>
            </div>)}
          </div>
        </div>
      </div>
      <div className="chart-labels">{entries.filter((_, idx) => idx === entries.length - 1 || (idx % Math.max(1, Math.ceil(entries.length / 5)) === 0)).map(row => <time key={row.key}>{clock(row.key).slice(0, 5)}</time>)}</div>
    </> : <Empty title="Waiting for searchable captures" detail="Load the fixture corpus or connect a source." />}
  </section>
}

function Pipeline({ overview }: {overview: Overview | undefined}) {
  const steps = [
    { icon: Terminal, label: 'Collectors', detail: overview?.accepting ? 'Accepting event frames' : 'Admission paused', ok: overview?.accepting },
    { icon: Archive, label: 'Raw archive', detail: overview ? fmt.format(overview.archive_lag) + ' queued captures' : 'Checking the broker', ok: overview?.archive_healthy },
    { icon: Layers3, label: 'Normalization workers', detail: overview ? fmt.format(overview.pending_jobs) + ' pending batches' : 'Checking worker state', ok: overview?.failing_jobs === 0 },
    { icon: Database, label: 'Search and lake', detail: overview?.search_online ? 'Search index reachable' : 'Checking search', ok: overview?.search_online },
  ]
  return <section className="panel pipeline">
    <div className="panel-head"><div><h2>Pipeline health</h2><p>Capture through delivery</p></div><Activity size={18} className="teal" /></div>
    {steps.map(({icon: Icon, label, detail, ok}) => <div className="step" key={label}><div className="step-icon"><Icon size={17}/></div>
      <div><b>{label}</b><small>{detail}</small></div><i className={'step-status ' + (ok ? 'good' : 'pending')}/></div>)}
  </section>
}

function OverviewPage({ information, error, refresh, inspect }: { information: Overview | undefined; error: string; refresh: () => void; inspect: (source: string) => void }) {
  const quarantine = information?.search.aggregations?.statuses.buckets.find(row => row.key === 'quarantined')?.doc_count ?? 0
  const drift = information?.sources.filter(source => source.drift).length ?? 0
  return <>
    <Heading title="Pipeline overview" description="Capture health and normalization coverage across perimeter sources." actions={<button className="button" onClick={refresh}><RefreshCw size={15}/>Refresh</button>} />
    <Warning text={error} />
    <div className="metrics">
      <Metric label="Archived captures" value={information ? fmt.format(information.archived) : '—'} sub="Verified raw records" icon={<Archive size={18}/>} tone="accent"/>
      <Metric label="Searchable events" value={information?.search.total != null ? fmt.format(information.search.total) : '—'} sub="Across all processing states" icon={<Search size={18}/>}/>
      <Metric label="Quarantined" value={information ? fmt.format(quarantine) : '—'} sub={drift + ' sources showing drift'} icon={<CircleAlert size={18}/>} tone="caution"/>
      <Metric label="Delivery backlog" value={information ? fmt.format(information.pending_jobs) : '—'} sub="Batches awaiting a sink" icon={<Layers3 size={18}/>}/>
    </div>
    <div className="overview-layout"><Timeline overview={information}/><Pipeline overview={information}/></div>
    <section className="panel table-panel">
      <div className="panel-head"><div><h2>Source health</h2><p>{information?.sources.length ?? 0} registered perimeter feeds</p></div><Server className="muted" size={18}/></div>
      {information?.sources.length ? <div className="table-wrap"><table>
        <thead><tr><th>Source</th><th>Vendor</th><th>Parser</th><th className="numeric">Events</th><th className="numeric">Quarantined</th><th>Health</th><th aria-label="Open source"/></tr></thead>
        <tbody>{[...information.sources].sort((a,b) => Number(b.drift) - Number(a.drift) || b.events - a.events).map(source => <tr key={source.id}>
          <td><div className="table-source"><span className="source-avatar"><Server size={15}/></span><div><b>{source.label || source.id}</b><small>{source.id}</small></div></div></td>
          <td>{source.vendor || '—'}</td><td><code>{source.pack ?? 'Auto'}</code></td>
          <td className="numeric">{fmt.format(source.events)}</td><td className="numeric">{fmt.format(source.quarantined)}</td>
          <td><Pill kind={source.drift ? 'quarantined' : source.events ? 'normalized' : 'neutral'}>{source.drift ? 'Parser drift' : source.events ? 'Receiving' : 'Awaiting events'}</Pill></td>
          <td><button className="icon-button" onClick={() => inspect(source.id)} aria-label={'View ' + source.id + ' events'}><ChevronRight size={17}/></button></td>
        </tr>)}</tbody>
      </table></div> : <Empty title="No sources registered" detail="Run the demo seed to register the synthetic perimeter feeds."/>}
    </section>
  </>
}

function EventDrawer({ event, role, token, dataset, close }: {event:Event; role:Role; token:string; dataset:string; close:()=>void}) {
  const [raw, setRaw] = useState('')
  const [tab, setTab] = useState<'lineage' | 'ocsf' | 'raw'>('lineage')
  const [error, setError] = useState('')
  const canReadRaw = role === 'admin' || role === 'investigator'
  const id = encodeURIComponent(event.event_id)
  useEffect(() => {
    function escape(e: KeyboardEvent) { if (e.key === 'Escape') close() }
    window.addEventListener('keydown', escape)
    return () => window.removeEventListener('keydown', escape)
  }, [close])
  async function showRaw() {
    setTab('raw')
    if (raw) return
    try {
      const response = await rawRequest(token, apiRoot + '/events/' + id + '/raw')
      const buffer = new Uint8Array(await response.arrayBuffer())
      let text: string
      try { text = new TextDecoder('utf-8', { fatal: true }).decode(buffer) }
      catch { text = Array.from(buffer, value => value.toString(16).padStart(2, '0')).join(' ') }
      setRaw(text || '(empty frame)')
    } catch (cause) { setError(handleError(cause)) }
  }
  return <div className="drawer-backdrop" onMouseDown={close}>
    <section className="drawer" role="dialog" aria-modal="true" aria-label="Event detail" onMouseDown={event => event.stopPropagation()}>
      <div className="drawer-top"><div><span className="muted">{dataset} · {event.source_id}</span><h2>{event.class_uid ? classes[event.class_uid] ?? 'OCSF event' : 'Quarantined capture'}</h2></div><button className="icon-button" onClick={close} aria-label="Close event"><X size={20}/></button></div>
      <div className="evt-summary">
        <Pill kind={event.status}>{event.status}</Pill><span>{fullTime(event.received)}</span><code title={event.event_id}>{event.event_id}</code>
      </div>
      <div className="hash-block"><Fingerprint size={20}/><div><b>Original SHA-256</b><code>{event.raw_ref.sha256}</code></div><span>{fmt.format(event.raw_ref.bytes)} B</span></div>
      <Warning text={error}/>
      {!!event.diagnostics.length && <div className="notice"><CircleAlert size={16}/><span>{event.diagnostics.join(' · ')}</span></div>}
      <div className="tabs">
        <button className={tab === 'lineage' ? 'selected' : ''} onClick={() => setTab('lineage')}>Field lineage</button>
        <button className={tab === 'ocsf' ? 'selected' : ''} onClick={() => setTab('ocsf')}>OCSF JSON</button>
        {canReadRaw && <button className={tab === 'raw' ? 'selected' : ''} onClick={showRaw}>Original bytes</button>}
      </div>
      {tab === 'lineage' && (event.lineage.length ? <div className="table-wrap"><table><thead><tr><th>Input</th><th>Target</th><th>Transform</th><th>State</th></tr></thead><tbody>
        {event.lineage.map(field => <tr key={field.rule}><td><code>{field.input}</code></td><td><code>{field.target}</code></td><td>{field.transform}</td><td><Pill kind={field.state === 'mapped' ? 'normalized' : 'neutral'}>{field.state}</Pill></td></tr>)}
      </tbody></table></div> : <Empty title="No mapping rules ran" detail="This capture can be reviewed after a matching parser pack is installed."/>)}
      {tab === 'ocsf' && (event.ocsf ? <Code value={event.ocsf}/> : <Empty title="No validated OCSF event" />)}
      {tab === 'raw' && <pre className="code">{raw || 'Loading archive…'}</pre>}
      {canReadRaw && <div className="form-actions drawer-actions">
        <button className="button" onClick={() => download(token, '/events/' + id + '/raw', 'raw-event.bin').catch(cause => setError(handleError(cause)))}><ArrowDownToLine size={16}/>Original file</button>
        <button className="primary" onClick={() => download(token, '/events/' + id + '/evidence', 'ulpf-evidence.json').catch(cause => setError(handleError(cause)))}><Fingerprint size={16}/>Signed evidence</button>
      </div>}
    </section>
  </div>
}

function EventPage({ token, role, overview, initialSource, datasets }: {token:string; role:Role; overview:Overview|undefined; initialSource:string; datasets:Replay[]}) {
  const [source, setSource] = useState(initialSource)
  const [status, setStatus] = useState('')
  const [disposition, setDisposition] = useState('')
  const [ip, setIp] = useState('')
  const [dataset, setDataset] = useState('live')
  const [filter, setFilter] = useState('')
  const [history, setHistory] = useState<string[]>([])
  const [selected, setSelected] = useState<Event|null>(null)
  const cursor = history.at(-1)
  const load = useCallback(() => request<EventList>(token, '/events?' + filter + (cursor ? '&cursor=' + encodeURIComponent(cursor) : '')), [filter, cursor, token])
  const {data, error, refresh} = useResource(load)
  function apply(event?: FormEvent, explicitSource = source) {
    event?.preventDefault()
    const query = new URLSearchParams({dataset, size:'30'})
    for (const [key, value] of [['source', explicitSource], ['status', status], ['disposition', disposition], ['ip', ip.trim()]]) if (value) query.set(key, value)
    setHistory([])
    setFilter(query.toString())
  }
  useEffect(() => {
    setFilter(new URLSearchParams({dataset:'live', size:'30', ...(initialSource && {source:initialSource})}).toString())
  }, [initialSource])
  return <>
    <Heading title="Event explorer" description="Inspect normalized events, parser decisions, and their original capture." actions={<button className="button" onClick={refresh}><RefreshCw size={15}/>Refresh</button>}/>
    <Warning text={error}/>
    <form className="panel filters" onSubmit={apply}>
      <label>Dataset<select value={dataset} onChange={event => setDataset(event.target.value)}><option value="live">Live events</option>{datasets.map(run => <option key={run.id} value={run.published_name!}>{run.published_name}</option>)}</select></label>
      <label>Source<select value={source} onChange={event => setSource(event.target.value)}><option value="">All sources</option>{overview?.sources.map(row => <option key={row.id} value={row.id}>{row.label || row.id}</option>)}</select></label>
      <label>Status<select value={status} onChange={event => setStatus(event.target.value)}><option value="">All states</option>{statuses.map(row => <option key={row}>{row}</option>)}</select></label>
      <label>Disposition<select value={disposition} onChange={event => setDisposition(event.target.value)}><option value="">All outcomes</option><option>allowed</option><option>blocked</option><option>dropped</option><option>reset</option></select></label>
      <label>Endpoint IP<input value={ip} onChange={event => setIp(event.target.value)} placeholder="IPv4 or IPv6" /></label>
      <button className="primary"><Filter size={15}/>Apply</button>
    </form>
    <section className="panel table-panel">
      <div className="panel-head"><div><h2>Captures</h2><p>{data ? fmt.format(data.total) + ' events in this query' : 'Loading events'}</p></div><Pill>{new URLSearchParams(filter).get('dataset') ?? 'live'}</Pill></div>
      {data?.events.length ? <div className="table-wrap"><table>
        <thead><tr><th>Received</th><th>Source</th><th>OCSF class</th><th>Endpoints</th><th>Status</th><th>Disposition</th><th aria-label="Inspect"/></tr></thead>
        <tbody>{data.events.map(row => <tr key={row.event_id}>
          <td><code title={fullTime(row.received)}>{clock(row.received)}</code></td><td><b>{row.source_id}</b><small>{row.vendor}</small></td>
          <td>{row.class_uid ? classes[row.class_uid] ?? row.class_uid : '—'}</td>
          <td className="endpoints"><code>{row.source_ip ?? '—'}</code><ArrowRight size={12}/><code>{row.destination_ip ?? '—'}</code></td>
          <td><Pill kind={row.status}>{row.status}</Pill></td><td>{row.disposition ?? '—'}</td>
          <td><button className="icon-button" onClick={() => setSelected(row)} aria-label={'Inspect event ' + row.event_id}><ChevronRight size={17}/></button></td>
        </tr>)}</tbody>
      </table></div> : <Empty title={data ? 'No events match this query' : 'Loading events'} detail={data ? 'Try a different source or processing state.' : undefined}/>}
      <div className="table-footer"><span>Page {history.length + 1}</span><div>
        <button className="button" disabled={!history.length} onClick={() => setHistory(value => value.slice(0,-1))}><ArrowLeft size={14}/>Previous</button>
        <button className="button" disabled={!data?.cursor} onClick={() => data?.cursor && setHistory(value => [...value, data.cursor!])}>Next<ArrowRight size={14}/></button>
      </div></div>
    </section>
    {selected && <EventDrawer event={selected} role={role} token={token} dataset={new URLSearchParams(filter).get('dataset') ?? 'live'} close={() => setSelected(null)}/>}
  </>
}

function Workbench({ token, replay }: {token:string; replay:(release:string)=>void}) {
  const load = useCallback(() => request<Packs>(token, '/packs'), [token])
  const {data, error, refresh} = useResource(load)
  const [yaml, setYaml] = useState('')
  const [sample, setSample] = useState('')
  const [output, setOutput] = useState<unknown>()
  const [status, setStatus] = useState('')
  const [failure, setFailure] = useState('')
  const [release, setRelease] = useState('')
  const [busy, setBusy] = useState(false)
  async function action(path: string) {
    setBusy(true); setFailure(''); setStatus('')
    try {
      const result = await request<Record<string,unknown>>(token, path, post({yaml:yaml || undefined, sample:sample || undefined, ...(path === '/packs' && sample && {expect_status:'normalized'})}))
      setOutput(result)
      if (typeof result.release_id === 'string') { setRelease(result.release_id); setStatus('Candidate release saved. Review it with a replay.'); refresh() }
      else setStatus(path.endsWith('sample') ? 'Observed fields and suggested mappings are ready.' : 'Pack validation complete.')
    } catch (cause) { setFailure(handleError(cause)) } finally { setBusy(false) }
  }
  async function activate(id: string) {
    if (!id) return
    setBusy(true); setFailure('')
    try {
      await request(token, '/releases/' + id + '/activate', post({}))
      setStatus('Live release activated at the archive boundary.')
      refresh()
    } catch (cause) { setFailure(handleError(cause)) } finally { setBusy(false) }
  }
  return <>
    <Heading title="Parser workbench" description="Test mapping changes against samples before replaying archived events." actions={<button className="button" onClick={() => {setYaml(candidateWaf);setSample(sampleWaf);setOutput(undefined);setRelease('');setStatus('');setFailure('')}}><FileCode2 size={16}/>Load WAF example</button>}/>
    <Warning text={error || failure}/>
    {status && <div className="notice success" role="status"><Check size={16}/>{status}</div>}
    <div className="workbench-grid">
      <section className="panel editor-panel"><div className="panel-head"><div><h2>Pack YAML</h2><p>Versioned decoder and field mappings</p></div><Braces size={19} className="teal"/></div>
        <textarea aria-label="Parser pack YAML" spellCheck={false} value={yaml} onChange={event => setYaml(event.target.value)} placeholder="Paste a pack definition or load the WAF example." rows={17}/>
        <div className="form-actions"><button className="button" disabled={busy || !yaml} onClick={() => action('/packs/validate')}>Validate</button><button className="primary" disabled={busy || !yaml} onClick={() => action('/packs')}>Save candidate<ArrowRight size={16}/></button></div>
      </section>
      <section className="panel editor-panel"><div className="panel-head"><div><h2>Sample event</h2><p>Inspect input fields and validation results</p></div><Terminal size={19} className="teal"/></div>
        <textarea aria-label="Sample log event" spellCheck={false} value={sample} onChange={event => setSample(event.target.value)} placeholder="Paste one source event." rows={6}/>
        <div className="form-actions"><button className="button" disabled={busy || !sample} onClick={() => action('/packs/sample')}><Search size={15}/>Analyze fields</button></div>
        {output !== undefined && <Code value={output}/>}
        {release && <div className="form-actions"><button className="primary" onClick={() => replay(release)}>Compare on archive<ArrowRight size={15}/></button></div>}
      </section>
    </div>
    <section className="panel table-panel"><div className="panel-head"><div><h2>Active parser packs</h2><p>Release <code>{data ? short(data.active_release) : '—'}</code></p></div>
      <select value="" aria-label="Activate a release" onChange={event => activate(event.target.value)} disabled={busy}>
        <option value="">Activate a release…</option>{data?.releases.filter(item => item.id !== data.active_release).map(item => <option key={item.id} value={item.id}>{short(item.id)} · {item.engine}</option>)}
      </select>
    </div>
    {data && <div className="pack-grid">{Object.values(data.packs).map(pack => <div key={pack.id} className="pack"><FileCode2 size={18}/><div><b>{pack.product}</b><small>{pack.id} · {pack.decoder} · v{pack.version}</small></div></div>)}</div>}
    </section>
  </>
}

function ComparisonView({ comparison }: {comparison:Comparison}) {
  const [selected, setSelected] = useState(0)
  const sample = comparison.examples[selected]
  return <>
    <div className="metrics replay-metrics">
      <Metric label="Compared" value={fmt.format(comparison.events)} sub="Same capture IDs in both runs" icon={<Layers3 size={18}/>}/>
      <Metric label="Changed" value={fmt.format(comparison.changed)} sub="Different projected outputs" icon={<GitCompareArrows size={18}/>}/>
      <Metric label="Recovered" value={fmt.format(comparison.recovered)} sub="Previously quarantined" icon={<Check size={18}/>} tone="accent"/>
    </div>
    {sample && <section className="panel compare-panel">
      <div className="panel-head"><div><h2>Compare an event</h2><p>Original SHA-256 <code title={sample.sha256}>{short(sample.sha256)}…</code></p></div>
        <select value={selected} aria-label="Select changed event" onChange={event => setSelected(Number(event.target.value))}>{comparison.examples.map((item,index) =>
          <option key={item.event_id} value={index}>{item.source} · {item.event_id.split('_').at(-1)}</option>)}</select>
      </div><div className="compare-grid">
        <div><h3>Baseline <Pill kind={sample.before.status}>{sample.before.status}</Pill></h3><Code value={sample.before.ocsf ?? sample.before}/></div>
        <div><h3>Candidate <Pill kind={sample.after.status}>{sample.after.status}</Pill></h3><Code value={sample.after.ocsf ?? sample.after}/></div>
      </div>
    </section>}
  </>
}

function ReplaysPage({ token, overview, chosen }: {token:string; overview:Overview|undefined; chosen:string}) {
  const [candidate, setCandidate] = useState(chosen)
  const [source, setSource] = useState(chosen ? 'edge-waf' : '')
  const [from, setFrom] = useState('')
  const [until, setUntil] = useState('')
  const [name, setName] = useState('waf-corrected')
  const [selected, setSelected] = useState('')
  const [failure, setFailure] = useState('')
  const [busy, setBusy] = useState(false)
  const loadRuns = useCallback(() => request<Replay[]>(token, '/replays'), [token])
  const {data:runs, error, refresh} = useResource(loadRuns, 2500)
  const loadDetail = useCallback(() => selected ? request<ReplayDetail>(token, '/replays/' + selected) : Promise.resolve(undefined), [token, selected])
  const {data:detail, error:detailError, refresh:refreshDetail} = useResource(loadDetail, 2500)
  async function start(event:FormEvent) {
    event.preventDefault(); setBusy(true); setFailure('')
    try {
      const run = await request<Replay>(token, '/replays', post({candidate_release:candidate.trim(),selection:{sources:source ? [source] : [],
        from:from ? new Date(from).toISOString() : null,until:until ? new Date(until).toISOString() : null}}))
      setSelected(run.id); refresh()
    } catch (cause) { setFailure(handleError(cause)) } finally { setBusy(false) }
  }
  async function publish(event:FormEvent) {
    event.preventDefault(); setBusy(true); setFailure('')
    try {
      await request(token, '/replays/' + selected + '/publish', post({name}))
      refreshDetail(); refresh()
    } catch (cause) { setFailure(handleError(cause)) } finally { setBusy(false) }
  }
  return <>
    <Heading title="Replay runs" description="Compare two releases against the same verified archive selection."/>
    <Warning text={failure || error || detailError}/>
    <form className="panel replay-form" onSubmit={start}>
      <div className="panel-head"><div><h2>New comparison</h2><p>Baseline is the active live release.</p></div><GitCompareArrows size={20} className="teal"/></div>
      <div className="filters"><label>Candidate release<input value={candidate} onChange={event => setCandidate(event.target.value)} placeholder="Candidate release ID" required/></label>
        <label>Source<select value={source} onChange={event => setSource(event.target.value)}><option value="">All archived sources</option>{overview?.sources.map(row => <option key={row.id} value={row.id}>{row.label}</option>)}</select></label>
        <label>From<input type="datetime-local" value={from} onChange={event => setFrom(event.target.value)}/></label>
        <label>Until<input type="datetime-local" value={until} onChange={event => setUntil(event.target.value)}/></label>
        <button className="primary" disabled={busy}>Start replay<ArrowRight size={16}/></button>
      </div>
    </form>
    <section className="panel table-panel"><div className="panel-head"><div><h2>Archive comparisons</h2><p>Resume a review or inspect progress</p></div></div>
      {runs?.length ? <div className="table-wrap"><table><thead><tr><th>Created</th><th>Candidate</th><th>Selection</th><th>Progress</th><th>Dataset</th><th aria-label="Review"/></tr></thead><tbody>
        {runs.map(run => <tr key={run.id} className={selected === run.id ? 'row-selected' : ''}>
          <td>{fullTime(run.created_at)}</td><td><code>{short(run.candidate_release)}</code></td><td>{run.selection.sources.join(', ') || 'All sources'}</td>
          <td><Pill kind={run.completed === run.jobs ? 'normalized' : run.errors ? 'quarantined' : 'neutral'}>{run.completed} / {run.jobs} batches</Pill></td>
          <td>{run.published_name ?? '—'}</td><td><button className="icon-button" aria-label="Review replay run" onClick={() => setSelected(run.id)}><ChevronRight size={17}/></button></td>
        </tr>)}</tbody></table></div> : <Empty title="No replays have been run"/>}
    </section>
    {detail?.run.id === selected && (detail.comparison ? <>
      <ComparisonView key={detail.run.id} comparison={detail.comparison}/>
      {detail.run.published_name ? <div className="notice success"><Check size={16}/>Published as {detail.run.published_name}</div> :
        <form className="panel publish-form" onSubmit={publish}><label>Dataset name<input value={name} onChange={event => setName(event.target.value)} required pattern="[a-z0-9][a-z0-9_-]{0,63}"/></label>
          <button className="primary" disabled={busy}>Publish reviewed dataset<Check size={16}/></button></form>}
    </> : <div className="notice"><Clock3 size={16}/>Reprocessing {detail.run.completed} of {detail.run.jobs} archived batches.</div>)}
  </>
}

function DatasetsPage({ token, datasets }: {token:string;datasets:Replay[]}) {
  const [dataset, setDataset] = useState('live')
  const [failure, setFailure] = useState('')
  const path = '/datasets/' + encodeURIComponent(dataset)
  const load = useCallback(() => request<LakeManifest>(token, path + '/manifest'), [path, token])
  const {data, error, refresh} = useResource(load)
  const rows = data?.files.reduce((sum,file) => sum + file.rows,0) ?? 0
  return <>
    <Heading title="Datasets" description="Export validated OCSF or query the committed Parquet snapshot." actions={<button className="button" onClick={refresh}><RefreshCw size={15}/>Refresh</button>}/>
    <Warning text={failure || error}/>
    <section className="panel exports-panel"><div className="panel-head"><div><h2>Export snapshot</h2><p>{fmt.format(rows)} rows across {data?.files.length ?? 0} committed files</p></div><Database size={20} className="teal"/></div>
      <div className="filters"><label>Dataset<select value={dataset} onChange={event => setDataset(event.target.value)}><option value="live">Live events</option>{datasets.map(run => <option key={run.id}>{run.published_name}</option>)}</select></label>
        <button className="button" onClick={() => download(token,path + '/manifest','ulpf-manifest.json').catch(cause => setFailure(handleError(cause)))}><ArrowDownToLine size={16}/>Parquet manifest</button>
        <button className="primary" onClick={() => download(token,path + '/ocsf','ulpf-ocsf.ndjson').catch(cause => setFailure(handleError(cause)))}><ArrowDownToLine size={16}/>OCSF NDJSON</button>
      </div>
    </section>
    <section className="panel table-panel"><div className="panel-head"><div><h2>Lake objects</h2><p>Manifest version {data?.schema_version ?? '—'}</p></div></div>
      {data?.files.length ? <div className="table-wrap"><table><thead><tr><th>Storage key</th><th className="numeric">Rows</th><th aria-label="Download"/></tr></thead><tbody>
        {data.files.slice(0,100).map(file => <tr key={file.storage_key}><td><code>{file.storage_key}</code></td><td className="numeric">{fmt.format(file.rows)}</td>
          <td><button className="icon-button" aria-label="Download Parquet file" onClick={() => download(token,file.href.slice(apiRoot.length),file.href.split('/').at(-1)!).catch(cause => setFailure(handleError(cause)))}><ArrowDownToLine size={16}/></button></td></tr>)}
      </tbody></table></div> : <Empty title="No committed lake files"/>}
    </section>
  </>
}

function Workspace({ token, role, signOut }: {token:string;role:Role;signOut:()=>void}) {
  const [page, setPage] = useState<Page>('overview')
  const [source, setSource] = useState('')
  const [candidate, setCandidate] = useState('')
  const loadOverview = useCallback(() => request<Overview>(token, '/overview'), [token])
  const loadReplays = useCallback(() => request<Replay[]>(token, '/replays'), [token])
  const overview = useResource(loadOverview, 4500)
  const replays = useResource(loadReplays, 7000)
  const operate = role === 'admin' || role === 'operator'
  const published = replays.data?.filter(run => run.published_name) ?? []
  const drift = overview.data?.sources.filter(item => item.drift).length ?? 0
  return <div className="shell">
    <aside className="sidebar">
      <button className="brand" aria-label="Log Pipeline home" onClick={() => setPage('overview')}><span className="brand-icon"><Shield size={20}/></span><span><b>Log Pipeline</b><small>Operator console</small></span></button>
      <nav aria-label="Workspace navigation">
        {navigation.filter(item => operate || (item.id !== 'packs' && item.id !== 'replays')).map(({id,label,icon:Icon}) =>
          <button key={id} className={page === id ? 'active' : ''} aria-label={label} aria-current={page === id ? 'page' : undefined} onClick={() => { if (id === 'events') setSource(''); setPage(id) }}><Icon size={17}/><span>{label}</span></button>)}
      </nav>
      <div className="sidebar-bottom"><div className="deployment"><i/><div><b>Local deployment</b><small>{overview.data?.engine || 'Connecting'}</small></div></div>
        <button className="signout" aria-label="Sign out" onClick={signOut}><LogOut size={16}/><span>Sign out</span></button></div>
    </aside>
    <div className="workspace">
      <div className="topbar"><div className="breadcrumb"><span>Workspace</span><ChevronRight size={14}/><b>{navigation.find(item => item.id === page)?.label}</b></div>
        <div className="top-actions"><Pill kind={overview.data?.accepting ? 'normalized' : 'neutral'}>{overview.data?.accepting ? 'Accepting' : 'Standby'}</Pill>
          {drift > 0 && <button className="icon-button alarm" aria-label="Show source drift" onClick={() => {setPage('overview');document.querySelector('.table-panel')?.scrollIntoView({behavior:'smooth'})}}><Bell size={17}/><i/></button>}
          <span className="role-avatar" title={role}>{role[0].toUpperCase()}</span>
        </div>
      </div>
      <main className="content">
        {page === 'overview' && <OverviewPage information={overview.data} error={overview.error} refresh={overview.refresh} inspect={id => {setSource(id);setPage('events')}}/>}
        {page === 'events' && <EventPage key={source} token={token} role={role} overview={overview.data} initialSource={source} datasets={published}/>}
        {page === 'packs' && <Workbench token={token} replay={release => {setCandidate(release);setPage('replays')}}/>}
        {page === 'replays' && <ReplaysPage token={token} overview={overview.data} chosen={candidate}/>}
        {page === 'exports' && <DatasetsPage token={token} datasets={published}/>}
      </main>
    </div>
  </div>
}

function App() {
  const [secret,setSecret] = useState(() => sessionStorage.getItem('ulpf-session') ?? '')
  const [role,setRole] = useState<Role>()
  const [error,setError] = useState('')
  useEffect(() => {
    if (!secret || role) return
    let active = true
    request<{role:Role}>(secret,'/session').then(result => { if(active) setRole(result.role) })
      .catch(cause => { if(active) {setError(handleError(cause));sessionStorage.removeItem('ulpf-session');setSecret('')} })
    return () => { active = false }
  },[secret,role])
  if (!role) return <Login initialError={error} connect={(credential, permission) => {sessionStorage.setItem('ulpf-session',credential);setSecret(credential);setRole(permission)}}/>
  return <Workspace token={secret} role={role} signOut={() => {sessionStorage.removeItem('ulpf-session');setRole(undefined);setSecret('')}}/>
}

createRoot(document.getElementById('root')!).render(<StrictMode><App /></StrictMode>)
