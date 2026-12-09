export type Role = 'admin' | 'viewer' | 'investigator' | 'operator'
export type Status = 'normalized' | 'partial' | 'quarantined'
export interface Trace { rule: string; input: string; target: string; transform: string; state: string }
export interface Event {
  event_id: string; source_id: string; vendor: string; received: string; event_time: string | null
  time_basis: string; status: Status; release_id: string; parser: string | null
  class_uid: number | null; severity_id: number | null; disposition: string | null
  source_ip: string | null; destination_ip: string | null; diagnostics: string[]
  raw_ref: { segment_id: string; sha256: string; bytes: number }
  ocsf: Record<string, unknown> | null; lineage: Trace[]
}
export interface SourceStatus { id: string; label: string; vendor: string; pack: string | null; events: number; quarantined: number; drift: boolean }
interface Bucket { key: string; doc_count: number }
export interface Overview {
  stream_id: string; active_release: string; engine: string; accepting: boolean
  archive_healthy: boolean; archive_lag: number; archived: number; pending_jobs: number
  failing_jobs: number; search_online: boolean; sources: SourceStatus[]
  search: { total: number | null; aggregations: {
    statuses: { buckets: Bucket[] }
    timeline: { buckets: { key: number; doc_count: number; quarantine: {doc_count: number} }[] }
    reasons: { buckets: Bucket[] }
  } | null }
}
export interface EventList { events: Event[]; total: number; cursor: string | null }
export interface Pack { id: string; version: string; vendor: string; product: string; decoder: string; variants: { name: string; class: string }[] }
export interface Packs { active_release: string; packs: Record<string, Pack>; releases: { id: string; engine: string }[] }
export interface Replay {
  id: string; baseline_release: string; candidate_release: string; created_at: string
  selection: { sources: string[]; from: string | null; until: string | null }
  jobs: number; completed: number; errors: number; published_name: string | null
}
export interface Comparison {
  events: number; changed: number; recovered: number; before: Record<string, number>; after: Record<string, number>
  coverage_before: Record<string, number>; coverage_after: Record<string, number>
  examples: { event_id: string; source: string; sha256: string; before: { status: Status; ocsf: unknown }; after: { status: Status; ocsf: unknown } }[]
}
export interface ReplayDetail { run: Replay; comparison: Comparison | null }
export interface LakeManifest { dataset: string; schema_version: number; files: { storage_key: string; rows: number; href: string }[] }

export const apiRoot = '/api/v1'
export async function request<T>(token: string, path: string, init: RequestInit = {}): Promise<T> {
  const response = await rawRequest(token, apiRoot + path, init)
  if (response.status === 204) return undefined as T
  return await response.json() as T
}
export async function rawRequest(token: string, path: string, init: RequestInit = {}): Promise<Response> {
  const headers = new Headers(init.headers)
  headers.set('Authorization', 'Bearer ' + token)
  if (init.body && typeof init.body === 'string') headers.set('Content-Type', 'application/json')
  const response = await fetch(path, { ...init, headers, cache: 'no-store' })
  if (!response.ok) {
    const object = await response.json().catch(() => null) as {error?: string} | null
    throw new Error(object?.error ?? 'The request failed (' + response.status + ').')
  }
  return response
}
export function post(body: unknown): RequestInit { return { method: 'POST', body: JSON.stringify(body) } }
export async function download(token: string, path: string, name: string) {
  const result = await rawRequest(token, apiRoot + path)
  const href = URL.createObjectURL(await result.blob())
  const anchor = document.createElement('a')
  anchor.href = href
  anchor.download = name
  anchor.click()
  setTimeout(() => URL.revokeObjectURL(href), 1000)
}
