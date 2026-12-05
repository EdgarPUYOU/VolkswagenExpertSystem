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
  /** Id of the group this is a sub-criterion of. A criterion with children is a group and holds no values. */
  parent?: string | null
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
/** Judgment scope for the children of one group: `sub:<group id>`. */
export const SUB_PREFIX = 'sub:'
export const subScope = (groupId: string) => `${SUB_PREFIX}${groupId}`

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

/** The weighting of one group of sibling criteria (the top level when parent is null). */
export interface LevelTrace {
  parent: string | null
  scope: string
  ids: string[]
  labels: string[]
  local_weights: number[]
  ahp: AhpTrace | null
  judged_pairs: number
  total_pairs: number
}
/** A leaf's global weight: the local weight at each step of its path, multiplied. */
export interface LeafWeight {
  id: string
  path: string[]
  factors: number[]
  weight: number
}
export interface NodeOut {
  id: string
  label: string
  parent: string | null
  depth: number
  is_leaf: boolean
  direction: Direction
  local_weight: number
  global_weight: number
}

export type WeightingTrace =
  | ({ kind: 'ahp' } & AhpTrace)
  | ({ kind: 'direct' } & DirectTrace)
  | ({ kind: 'rank' } & RankTrace)
  | ({ kind: 'entropy' } & EntropyTrace)
  | ({ kind: 'critic' } & CriticTrace)
  | { kind: 'hybrid'; subjective: WeightingTrace; objective: WeightingTrace; blend: BlendTrace }
  | { kind: 'tree'; method: 'ahp' | 'direct' | 'rank'; levels: LevelTrace[]; leaves: LeafWeight[] }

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
  /** Leaf criteria only (they score the alternatives) with their overall weight. */
  criteria: { id: string; label: string; direction: Direction; weight: number }[]
  /** Every criterion in tree order, parents before children. */
  hierarchy: NodeOut[]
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
  criteria?: { label: string; direction: 'benefit' | 'cost'; parent?: string | null }[]
  spec?: DssSpec
}

/** A decision being set up in the Copilot wizard. `data` is the wizard's own draft. */
export interface Draft {
  id: number
  conversation_id: string | null
  data: Record<string, unknown>
  /** Set once the draft became a saved decision. */
  scenario_id: number | null
  updated_at: string
}

/** A criterion the Copilot proposes, for the user to accept or reject. */
export interface CriteriaChange {
  label: string
  direction: 'benefit' | 'cost'
  /** Label of the criterion it goes under (an existing one, or one earlier in the same list). */
  parent?: string | null
  /** Id of that parent when it is a criterion of a saved decision. */
  parent_id?: string | null
  reason?: string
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
  /** `criteria` are the ids to calculate on; left out, every criterion is used. */
  run: (id: number, label?: string, criteria?: string[]) => call<Run>(`/api/dss/scenarios/${id}/run`, send('POST', { label: label || null, criteria })),
  runs: (id: number) => call<RunSummary[]>(`/api/dss/scenarios/${id}/runs`),
  getRun: (id: number) => call<Run>(`/api/dss/runs/${id}`),
  markFinal: (id: number, is_final: boolean) => call<{ id: number; is_final: boolean }>(`/api/dss/runs/${id}/final`, send('POST', { is_final })),
  draftFind: (conversationId: string) => call<Draft | null>(`/api/dss/drafts?${new URLSearchParams({ conversation_id: conversationId })}`),
  draftCreate: (conversation_id: string | null, data: Record<string, unknown>) => call<Draft>('/api/dss/drafts', send('POST', { conversation_id, data })),
  draftPut: (id: number, patch: { data?: Record<string, unknown>; scenario_id?: number }) => call<Draft>(`/api/dss/drafts/${id}`, send('PUT', patch)),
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

// ---- criteria tree

export const parentOf = (c: Criterion): string | null => c.parent ?? null

export function childrenOf(cs: Criterion[], parent: string | null): Criterion[] {
  return cs.filter((c) => parentOf(c) === parent)
}
export const isGroup = (cs: Criterion[], id: string): boolean => cs.some((c) => c.parent === id)
export const isTree = (cs: Criterion[]): boolean => cs.some((c) => c.parent)

/** Criteria in tree order (parents before their children, siblings in list order) with their depth. */
export function treeOrder(cs: Criterion[]): { c: Criterion; depth: number }[] {
  const out: { c: Criterion; depth: number }[] = []
  const seen = new Set<string>()
  const walk = (parent: string | null, depth: number) => {
    for (const c of childrenOf(cs, parent)) {
      if (seen.has(c.id)) continue
      seen.add(c.id)
      out.push({ c, depth })
      walk(c.id, depth + 1)
    }
  }
  walk(null, 0)
  return out
}

/** Ids below `id` at any depth, not including `id` itself. */
export function descendantIds(cs: Criterion[], id: string): string[] {
  const out: string[] = []
  const walk = (p: string) => {
    for (const c of childrenOf(cs, p)) {
      if (out.includes(c.id)) continue
      out.push(c.id)
      walk(c.id)
    }
  }
  walk(id)
  return out
}

export const leaves = (cs: Criterion[]): Criterion[] => cs.filter((c) => !isGroup(cs, c.id))
export const isMeasured = (c: Criterion): boolean => Object.keys(c.values).length > 0

/** Sibling sets in tree order: the top level first, then the children of each group. */
export function siblingSets(cs: Criterion[]): { parent: Criterion | null; items: Criterion[] }[] {
  const sets: { parent: Criterion | null; items: Criterion[] }[] = [{ parent: null, items: childrenOf(cs, null) }]
  for (const { c } of treeOrder(cs)) if (isGroup(cs, c.id)) sets.push({ parent: c, items: childrenOf(cs, c.id) })
  return sets
}

export type ScopeInfo = { id: string; label: string; depth: number; kind: 'top' | 'group' | 'leaf'; items: { id: string; label: string }[] }

/** Every place judgments can be made: the top level, each group's children, each leaf's alternatives. */
export function judgmentScopes(spec: DssSpec): ScopeInfo[] {
  const cs = spec.criteria
  const alts = spec.alternatives.map((a) => ({ id: a.id, label: a.label }))
  const out: ScopeInfo[] = [{ id: CRITERIA_SCOPE, label: 'Criteria', depth: 0, kind: 'top', items: childrenOf(cs, null).map((c) => ({ id: c.id, label: c.label })) }]
  const order = treeOrder(cs)
  for (const { c, depth } of order) {
    if (isGroup(cs, c.id)) out.push({ id: subScope(c.id), label: c.label, depth: depth + 1, kind: 'group', items: childrenOf(cs, c.id).map((k) => ({ id: k.id, label: k.label })) })
  }
  for (const { c, depth } of order) {
    if (!isGroup(cs, c.id)) out.push({ id: c.id, label: c.label, depth, kind: 'leaf', items: alts })
  }
  return out
}

/** The trace of the criteria weighting, whether plain AHP, a tree of AHP levels, or the subjective part of a hybrid. */
export function subjectiveTrace(w: WeightingTrace | undefined): WeightingTrace | undefined {
  if (!w) return undefined
  return w.kind === 'hybrid' ? w.subjective : w
}

/** The AHP working for a judgment scope among criteria (top level or a group), if the engine produced one. */
export function criteriaTraceFor(w: WeightingTrace | undefined, scope: string): AhpTrace | undefined {
  const t = subjectiveTrace(w)
  if (!t) return undefined
  if (t.kind === 'ahp') return scope === CRITERIA_SCOPE ? t : undefined
  if (t.kind === 'tree') return t.levels.find((l) => l.scope === scope)?.ahp ?? undefined
  return undefined
}

export const usesAhpWeights = (w: WeightingSpec): boolean => w.method === 'ahp' || (w.method === 'hybrid' && w.subjective.method === 'ahp')

/** Pairs that still count as "equal" because nobody judged them, per scope. Measured leaves derive from data, so they are never missing. */
export function missingPerScope(spec: DssSpec, judgments: Judgment[]): Record<string, number> {
  const out: Record<string, number> = {}
  const ahp = usesAhpWeights(spec.weighting)
  for (const s of judgmentScopes(spec)) {
    const n = s.items.length
    const total = (n * (n - 1)) / 2
    const judged = judgments.filter((j) => j.scope === s.id).length
    const leaf = s.kind === 'leaf'
    const crit = leaf ? spec.criteria.find((c) => c.id === s.id) : undefined
    const counts = leaf ? !!crit && !isMeasured(crit) : ahp
    out[s.id] = counts ? Math.max(0, total - judged) : 0
  }
  return out
}
