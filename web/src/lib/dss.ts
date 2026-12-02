// Types and client for the decision support builder (/api/dss/*). Shapes mirror app/src/services/dss.

export type Direction = 'benefit' | 'cost'
export type PriorityMethod = 'eigenvector' | 'normalized_mean' | 'geometric'
export type RankingMethod = 'ahp_synthesis' | 'topsis' | 'saw'
export type RankScheme = 'roc' | 'sum' | 'reciprocal'
export type JudgmentSource = 'manual' | 'ai'

export interface Alternative {
  id: string
  label: string
  iri?: string | null
}

export interface Criterion {
  id: string
  label: string
  direction: Direction
  unit?: string | null
  metric?: string | null
  values: Record<string, number>
}

export type WeightingSpec =
  | { method: 'ahp' }
  | { method: 'direct'; weights: Record<string, number> }
  | { method: 'rank'; scheme: RankScheme; ranks: Record<string, number> }
  | { method: 'entropy' }
  | { method: 'critic' }
  | { method: 'hybrid'; subjective: WeightingSpec; objective: WeightingSpec; alpha: number }

export interface DssSpec {
  alternatives: Alternative[]
  criteria: Criterion[]
  weighting: WeightingSpec
  ranking: RankingMethod
  priority: PriorityMethod
}

export interface Judgment {
  scope: string
  i: string
  j: string
  value: number
  source: JudgmentSource
  note?: string | null
}

export const CRITERIA_SCOPE = 'criteria'

export interface Scenario {
  id: number
  name: string
  goal: string
  resource_kind: string
  spec: DssSpec
  judgments: Judgment[]
  created_at: string
  updated_at: string
}

export interface Summary {
  id: number
  name: string
  goal: string
  resource_kind: string
  alternatives: number
  criteria: number
  runs: number
  winner: string | null
  winner_label: string | null
  has_final: boolean
  updated_at: string
}

export interface KindInfo {
  kind: string
  label: string
  description: string
}

export interface Metric {
  key: string
  label: string
  unit: string
  direction: Direction
  description: string
}

export interface Item {
  id: string
  label: string
  iri: string | null
  values: Record<string, number>
}

export interface Catalogue {
  kind: string
  metrics: Metric[]
  items: Item[]
}

// ---- traces

export interface Inconsistency {
  i: number
  j: number
  given: number
  suggested: number
}

export interface AhpTrace {
  labels: string[]
  matrix: number[][]
  col_sums: number[]
  normalized: number[][]
  method: PriorityMethod
  priority_normalized_mean: number[]
  priority_geometric: number[]
  priority_eigenvector: number[]
  power_iterations: number
  weights: number[]
  aw: number[]
  ratios: number[]
  lambda_max: number
  ci: number
  ri: number
  cr: number
  consistent: boolean
  worst: Inconsistency | null
}

export interface DirectTrace {
  raw: number[]
  total: number
  weights: number[]
}
export interface RankTrace {
  scheme: RankScheme
  ranks: number[]
  raw: number[]
  total: number
  weights: number[]
}
export interface EntropyTrace {
  shift: number[]
  proportions: number[][]
  entropy: number[]
  divergence: number[]
  weights: number[]
  degenerate: boolean
}
export interface CriticTrace {
  normalized: number[][]
  std_dev: number[]
  correlation: number[][]
  conflict: number[]
  information: number[]
  weights: number[]
  degenerate: boolean
}
export interface BlendTrace {
  alpha: number
  subjective: number[]
  objective: number[]
  weights: number[]
}

export type WeightingTrace =
  | ({ kind: 'ahp' } & AhpTrace)
  | ({ kind: 'direct' } & DirectTrace)
  | ({ kind: 'rank' } & RankTrace)
  | ({ kind: 'entropy' } & EntropyTrace)
  | ({ kind: 'critic' } & CriticTrace)
  | { kind: 'hybrid'; subjective: WeightingTrace; objective: WeightingTrace; blend: BlendTrace }

export interface SynthesisTrace {
  local: number[][]
  contributions: number[][]
  scores: number[]
}
export interface SawTrace {
  normalized: number[][]
  contributions: number[][]
  scores: number[]
}
export interface TopsisTrace {
  norms: number[]
  normalized: number[][]
  weighted: number[][]
  ideal: number[]
  anti_ideal: number[]
  dist_ideal: number[]
  dist_anti: number[]
  closeness: number[]
}
export type RankingTrace =
  | ({ kind: 'ahp_synthesis' } & SynthesisTrace)
  | ({ kind: 'saw' } & SawTrace)
  | ({ kind: 'topsis' } & TopsisTrace)

export interface LocalTrace {
  criterion: string
  basis: 'ratio' | 'rescaled' | 'judgments'
  ahp: AhpTrace
  overridden: [number, number][]
  judged_pairs: number
  total_pairs: number
}

export interface RankRow {
  id: string
  label: string
  score: number
  rank: number
  contributions: Record<string, number>
}

export interface SensScenario {
  factor: number
  weight: number
  ranks: number[]
  winner: string
}
export interface SensitivityRow {
  criterion: string
  low: SensScenario
  high: SensScenario
  winner_changes: boolean
  flip_at_pct: number | null
  flip_direction: string | null
}

export interface DssResult {
  criteria: { id: string; label: string; direction: Direction; weight: number }[]
  weighting: WeightingTrace
  local: LocalTrace[]
  ranking_method: RankingMethod
  ranking: RankRow[]
  ranking_trace: RankingTrace
  sensitivity: { delta: number; margin: number; stable: boolean; rows: SensitivityRow[] }
  comparison: {
    weights: { method: string; weights: number[] | null; error: string | null }[]
    ranking: { method: RankingMethod; scores: number[] | null; ranks: number[] | null; error: string | null }[]
  }
  warnings: string[]
}

export interface RunSummary {
  id: number
  created_at: string
  is_final: boolean
  label: string | null
  winner: string
}
export interface Run extends RunSummary {
  scenario_id: number
  spec: DssSpec
  judgments: Judgment[]
  result: DssResult
}

export interface CreateRequest {
  name: string
  goal: string
  resource_kind?: string
  items?: string[]
  metrics?: string[]
  /** Criteria of the user's own, judged by pairwise comparison, added next to the measured ones. */
  criteria?: { label: string; direction: 'benefit' | 'cost' }[]
  spec?: DssSpec
}

export interface AiSuggest {
  rationale: string
  criteria: { key: string; reason: string }[]
  weighting: string
  ranking: string
  via: 'model' | 'metrics'
}

// ---- client

async function call<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(path, init)
  if (res.status === 401) window.dispatchEvent(new Event('vw:signed-out'))
  if (!res.ok) throw new Error((await res.text()) || `${path}: ${res.status}`)
  return res.json() as Promise<T>
}

const send = (method: string, body?: unknown): RequestInit => ({
  method,
  headers: { 'content-type': 'application/json' },
  body: body === undefined ? undefined : JSON.stringify(body),
})

export const dss = {
  kinds: () => call<KindInfo[]>('/api/dss/resources'),
  catalogue: (kind: string) => call<Catalogue>(`/api/dss/resources/${kind}`),
  list: () => call<Summary[]>('/api/dss/scenarios'),
  get: (id: number) => call<Scenario>(`/api/dss/scenarios/${id}`),
  create: (req: CreateRequest) => call<Scenario>('/api/dss/scenarios', send('POST', req)),
  update: (id: number, patch: { name?: string; goal?: string; spec?: DssSpec }) =>
    call<Scenario>(`/api/dss/scenarios/${id}`, send('PATCH', patch)),
  remove: (id: number) => call<{ deleted: number }>(`/api/dss/scenarios/${id}`, send('DELETE')),
  putJudgments: (id: number, judgments: Judgment[]) =>
    call<Judgment[]>(`/api/dss/scenarios/${id}/judgments`, send('PUT', { judgments })),
  deleteJudgment: (id: number, scope: string, i: string, j: string) =>
    call<{ deleted: boolean }>(`/api/dss/scenarios/${id}/judgments?${new URLSearchParams({ scope, i, j })}`, send('DELETE')),
  preview: (spec: DssSpec, judgments: Judgment[]) => call<DssResult>('/api/dss/preview', send('POST', { spec, judgments })),
  run: (id: number, label?: string) => call<Run>(`/api/dss/scenarios/${id}/run`, send('POST', { label: label || null })),
  runs: (id: number) => call<RunSummary[]>(`/api/dss/scenarios/${id}/runs`),
  getRun: (id: number) => call<Run>(`/api/dss/runs/${id}`),
  markFinal: (id: number, is_final: boolean) => call<{ id: number; is_final: boolean }>(`/api/dss/runs/${id}/final`, send('POST', { is_final })),
  aiStatus: () => call<{ enabled: boolean }>('/api/dss/ai/status'),
  aiSuggest: (goal: string, resource_kind: string) => call<AiSuggest>('/api/dss/ai/suggest', send('POST', { goal, resource_kind })),
  aiJudge: (scenario_id: number, scope: string) =>
    call<{ judgments: Judgment[]; via: 'model' | 'metrics' }>('/api/dss/ai/judge', send('POST', { scenario_id, scope })),
  aiExplain: (run_id: number) => call<{ text: string; via: string }>('/api/dss/ai/explain', send('POST', { run_id })),
}

// ---- helpers

/** 4 decimals; the full value is shown in the tooltip by `Num`. */
export const f4 = (v: number) => (Number.isFinite(v) ? v.toFixed(4) : String(v))

export const SAATY: { value: number; word: string }[] = [
  { value: 1, word: 'equally important as' },
  { value: 2, word: 'between equally and moderately more important than' },
  { value: 3, word: 'moderately more important than' },
  { value: 4, word: 'between moderately and strongly more important than' },
  { value: 5, word: 'strongly more important than' },
  { value: 6, word: 'between strongly and very strongly more important than' },
  { value: 7, word: 'very strongly more important than' },
  { value: 8, word: 'between very strongly and extremely more important than' },
  { value: 9, word: 'extremely more important than' },
]

/** Signed step for a stored a_ij: +3 means i is 3 times j, -3 means j is 3 times i (1 when equal). */
export function toStep(value: number): number {
  const v = value >= 1 ? value : 1 / value
  return Math.round(Math.min(9, Math.max(1, v))) * (value >= 1 ? 1 : -1)
}
export function fromStep(step: number): number {
  return step >= 1 ? step : 1 / Math.abs(step)
}

/** The first judgment on the unordered pair, if any, with its value read as a_ij for (i, j). */
export function findJudgment(js: Judgment[], scope: string, i: string, j: string): Judgment | undefined {
  return js.find((x) => x.scope === scope && ((x.i === i && x.j === j) || (x.i === j && x.j === i)))
}
export function valueOf(js: Judgment[], scope: string, i: string, j: string): number | undefined {
  const x = findJudgment(js, scope, i, j)
  if (!x) return undefined
  return x.i === i ? x.value : 1 / x.value
}

export function slug(s: string): string {
  return s.toLowerCase().replace(/[^a-z0-9]+/g, '_').replace(/^_+|_+$/g, '')
}
