import { IconArrowLeft, IconCornerDownRight, IconPlus, IconSparkles, IconTrash } from '@tabler/icons-react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useCallback, useEffect, useMemo, useState } from 'react'
import { Link, useParams } from 'react-router'
import { Loading, PageHeader } from '@/components/ui-bits'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Select } from '@/components/ui/select'
import { Textarea } from '@/components/ui/textarea'
import {
  CRITERIA_SCOPE,
  childrenOf,
  criteriaTraceFor,
  descendantIds,
  dss,
  isGroup,
  isMeasured,
  judgmentScopes,
  missingPerScope,
  slug,
  treeOrder,
  usesAhpWeights,
  type AhpTrace,
  type Catalogue,
  type CriteriaChange,
  type Criterion,
  type DssResult,
  type DssSpec,
  type Judgment,
  type Scenario,
} from '@/lib/dss'
import { cn } from '@/lib/utils'
import { ProposedCriteria } from '@/components/copilot/pane/ProposedCriteria'
import { MethodStep, syncWeighting } from './Method'
import { PairwiseEditor } from './Pairwise'
import { ResultsStep } from './Results'

const STEPS = ['Goal', 'Alternatives', 'Criteria', 'Judgments', 'Method', 'Results'] as const
type Step = (typeof STEPS)[number]
/** The step names the Copilot and the wizard pane use (lower case) to the builder's. */
const STEP_BY_KEY: Record<string, Step> = Object.fromEntries(STEPS.map((s) => [s.toLowerCase(), s]))

/** The criteria a list of proposals adds to a spec: each under its parent (which becomes a group), skipping names that exist and parents that are gone. */
function applyCriteriaChanges(spec: DssSpec, changes: CriteriaChange[]): DssSpec {
  let cs = spec.criteria
  for (const ch of changes) {
    const parent = ch.parent_id ? cs.find((c) => c.id === ch.parent_id) : ch.parent ? cs.find((c) => c.label.toLowerCase() === ch.parent!.toLowerCase()) : undefined
    if ((ch.parent || ch.parent_id) && !parent) continue
    if (cs.some((c) => c.label.toLowerCase() === ch.label.toLowerCase())) continue
    const id = uniqueId(ch.label, cs.map((c) => c.id))
    cs = [...(parent ? asGroup(cs, parent.id) : cs), { id, label: ch.label, direction: ch.direction, values: {}, parent: parent?.id ?? null }]
  }
  return { ...spec, criteria: cs }
}

/** Wiring for the builder when it sits in the Copilot wizard pane instead of its own page. */
export interface BuilderPane {
  /** Step asked for by the Copilot; `rev` changes every time it asks, so the same step can be asked twice. */
  step?: string
  rev: number
  /** The Copilot's recommended pairwise values (drafts) and a counter that changes when new ones arrive. */
  suggestions: Judgment[]
  suggestionsRev: number
  onSuggestions: (next: Judgment[]) => void
  /** Criteria and sub-criteria the Copilot proposes (drafts) and a way to change that list. */
  criteriaChanges: CriteriaChange[]
  onCriteriaChanges: (next: CriteriaChange[]) => void
  /** What the user sees right now, for the Copilot to explain. */
  onContext: (ctx: Record<string, unknown>) => void
  /** Send a question to the Copilot chat. */
  onAsk: (text: string) => void
}

/** The state the Copilot is told about: step, options, criteria and every pairwise group with its consistency. */
function wizardContext(a: { id: number; name: string; goal: string; kind: string; step: string; spec: DssSpec; judgments: Judgment[]; preview?: DssResult }) {
  const { spec, judgments, preview } = a
  const missing = missingPerScope(spec, judgments)
  const groups = judgmentScopes(spec).map((s) => {
    const t: AhpTrace | undefined = s.kind === 'leaf' ? preview?.local.find((l) => l.criterion === s.id)?.ahp : criteriaTraceFor(preview?.weighting, s.id)
    const n = s.items.length
    const crit = s.kind === 'leaf' ? spec.criteria.find((c) => c.id === s.id) : undefined
    const title = s.id === CRITERIA_SCOPE ? 'Main criteria' : s.kind === 'group' ? `Sub-criteria of ${s.label}` : `Options under ${s.label}`
    return {
      scope: s.id,
      title,
      items: s.items.map((i) => i.label),
      judged: judgments.filter((j) => j.scope === s.id).length,
      total: (n * (n - 1)) / 2,
      missing: missing[s.id] ?? 0,
      measured: !!crit && isMeasured(crit),
      cr: t ? Number(t.cr.toFixed(3)) : null,
      consistent: t ? t.consistent : null,
      worst: t?.worst && !t.consistent ? `${s.items[t.worst.i]?.label} vs ${s.items[t.worst.j]?.label}: judged ${t.worst.given.toFixed(2)}, the other answers imply about ${t.worst.suggested.toFixed(2)}` : null,
    }
  })
  return {
    pane: 'dss_wizard',
    phase: 'saved',
    scenario_id: a.id,
    step: a.step.toLowerCase(),
    name: a.name,
    goal: a.goal,
    kind: a.kind,
    alternatives: spec.alternatives.map((x) => x.label),
    criteria: spec.criteria.map((c) => ({ label: c.label, direction: c.direction, how: isGroup(spec.criteria, c.id) ? 'group' : isMeasured(c) ? 'measured' : 'judged', parent: spec.criteria.find((p) => p.id === c.parent)?.label ?? null })),
    weighting: spec.weighting.method,
    groups,
    pairs_still_open: Object.values(missing).reduce((x, y) => x + y, 0),
  }
}

function useDebounced<T>(value: T, ms: number): T {
  const [v, setV] = useState(value)
  useEffect(() => {
    const t = setTimeout(() => setV(value), ms)
    return () => clearTimeout(t)
  }, [value, ms])
  return v
}

function uniqueId(base: string, taken: string[]): string {
  const root = slug(base) || 'item'
  let id = root === CRITERIA_SCOPE ? 'criteria_1' : root
  for (let k = 2; taken.includes(id); k++) id = `${root}_${k}`
  return id
}

const mean = (xs: number[]) => (xs.length ? xs.reduce((a, b) => a + b, 0) / xs.length : 0)

type Saved = 'saved' | 'saving' | 'error'

export default function DssBuilder() {
  return <ScenarioBuilder id={Number(useParams().id)} />
}

/** The builder for one saved decision: its own page, or (with `pane`) the Copilot wizard pane. */
export function ScenarioBuilder({ id, pane }: { id: number; pane?: BuilderPane }) {
  const scenario = useQuery({ queryKey: ['dss', 'scenario', id], queryFn: () => dss.get(id), staleTime: Infinity })
  if (scenario.isLoading || scenario.error || !scenario.data) return <Loading query={scenario} />
  return <Builder key={id} initial={scenario.data} pane={pane} />
}

function Builder({ initial, pane }: { initial: Scenario; pane?: BuilderPane }) {
  const qc = useQueryClient()
  const id = initial.id
  const scenarioKey = useMemo(() => ['dss', 'scenario', id], [id])
  // the server copy only supplies judgments; spec, name and goal are edited locally and autosaved
  const live = useQuery({ queryKey: scenarioKey, queryFn: () => dss.get(id), initialData: initial, staleTime: Infinity }).data
  const [name, setName] = useState(initial.name)
  const [goal, setGoal] = useState(initial.goal)
  const [spec, setSpec] = useState<DssSpec>(initial.spec)
  const [step, setStep] = useState<Step>((pane?.step && STEP_BY_KEY[pane.step]) || 'Goal')
  const [saved, setSaved] = useState<Saved>('saved')
  const [saveError, setSaveError] = useState('')
  const [last, setLast] = useState(JSON.stringify({ name: initial.name, goal: initial.goal, spec: initial.spec }))
  const body = JSON.stringify({ name, goal, spec })
  const dirty = body !== last

  const ai = useQuery({ queryKey: ['dss', 'ai-status'], queryFn: dss.aiStatus, retry: false, staleTime: Infinity })
  const aiEnabled = ai.data?.enabled ?? false

  const persist = useCallback(
    async (payload: string) => {
      setSaved('saving')
      try {
        const p = JSON.parse(payload) as { name: string; goal: string; spec: DssSpec }
        const fresh = await dss.update(id, p)
        setLast(payload)
        qc.setQueryData<Scenario>(scenarioKey, (old) => (old ? { ...old, judgments: fresh.judgments } : fresh))
        qc.invalidateQueries({ queryKey: ['dss', 'list'] })
        setSaveError('')
        setSaved(JSON.stringify({ name, goal, spec }) === payload ? 'saved' : 'saving')
      } catch (e) {
        setSaved('error')
        setSaveError(e instanceof Error ? e.message : String(e))
      }
    },
    [id, qc, scenarioKey, name, goal, spec],
  )
  const pending = useDebounced(body, 700)
  useEffect(() => {
    if (pending !== last && pending === body && name.trim()) void persist(pending)
  }, [pending, last, body, name, persist])
  const flush = useCallback(async () => {
    if (body !== last && name.trim()) await persist(body)
  }, [body, last, name, persist])

  const update = (fn: (s: DssSpec) => DssSpec) =>
    setSpec((s) => {
      const next = fn(s)
      return { ...next, weighting: syncWeighting(next.weighting, next.criteria) }
    })

  const cat = useQuery({
    queryKey: ['dss', 'catalogue', initial.resource_kind],
    queryFn: () => dss.catalogue(initial.resource_kind),
    enabled: initial.resource_kind !== 'custom',
    retry: false,
  })

  // live evaluation for the judgment editor and its consistency badges
  const specForPreview = useDebounced(JSON.stringify(spec), 500)
  const canPreview = spec.alternatives.length >= 2 && spec.criteria.length >= 1
  const preview = useQuery({
    queryKey: ['dss', 'preview', specForPreview, live.judgments],
    queryFn: () => dss.preview(JSON.parse(specForPreview) as DssSpec, live.judgments),
    enabled: canPreview,
    retry: false,
    staleTime: Infinity,
    placeholderData: (p) => p,
  })

  // the Copilot asks for a step
  useEffect(() => {
    const want = pane?.step && STEP_BY_KEY[pane.step]
    if (want) setStep(want)
  }, [pane?.step, pane?.rev])

  // tell the Copilot what the user is looking at
  const context = useMemo(() => (pane ? JSON.stringify(wizardContext({ id, name, goal, kind: initial.resource_kind, step, spec, judgments: live.judgments, preview: preview.data })) : ''), [pane, id, name, goal, initial.resource_kind, step, spec, live.judgments, preview.data])
  const onContext = pane?.onContext
  useEffect(() => {
    if (context && onContext) onContext(JSON.parse(context) as Record<string, unknown>)
  }, [context, onContext])

  const idx = STEPS.indexOf(step)
  const status = (
    <span className={cn('text-xs', saved === 'error' ? 'text-destructive' : 'text-muted-foreground')} role="status">
      {saved === 'saving' || dirty ? 'Saving…' : saved === 'error' ? `Not saved: ${saveError}` : 'All changes saved'}
    </span>
  )
  return (
    <div className="space-y-4">
      {pane ? (
        <div className="flex flex-wrap items-center gap-2">
          <h2 className="min-w-0 flex-1 truncate text-base font-semibold">{name || 'Untitled decision'}</h2>
          <Badge variant="outline">{initial.resource_kind}</Badge>
          {status}
        </div>
      ) : (
        <>
          <Link to="/dss" className="text-muted-foreground inline-flex items-center gap-1 text-sm hover:underline">
            <IconArrowLeft size={14} /> All decisions
          </Link>
          <PageHeader title={name || 'Untitled decision'} subtitle={goal || undefined}>
            <div className="flex items-center gap-2 text-xs">
              <Badge variant="outline">{initial.resource_kind}</Badge>
              {status}
            </div>
          </PageHeader>
        </>
      )}

      <nav className="flex flex-wrap gap-1" aria-label="Steps">
        {STEPS.map((s, i) => (
          <Button key={s} size="sm" variant={s === step ? 'default' : 'outline'} onClick={() => setStep(s)}>
            {i + 1}. {s}
          </Button>
        ))}
        {pane && (
          <Button size="sm" variant="ghost" className="ml-auto" onClick={() => pane.onAsk(`I am on the "${step}" step of my decision. Explain what it is for and what I should do here.`)}>
            <IconSparkles /> Ask Copilot
          </Button>
        )}
      </nav>

      {step === 'Goal' && (
        <Card>
          <CardHeader>
            <CardTitle>Goal</CardTitle>
            <CardDescription>What is being decided, and for whom.</CardDescription>
          </CardHeader>
          <CardContent className="space-y-3">
            <label className="flex flex-col gap-1 text-xs">
              <span className="text-muted-foreground">Name</span>
              <Input value={name} onChange={(e) => setName(e.target.value)} />
            </label>
            <label className="flex flex-col gap-1 text-xs">
              <span className="text-muted-foreground">Goal</span>
              <Textarea rows={4} value={goal} onChange={(e) => setGoal(e.target.value)} />
            </label>
            <p className="text-muted-foreground text-sm">
              Resource: <b>{initial.resource_kind}</b>. {spec.alternatives.length} alternatives, {spec.criteria.length} criteria.
            </p>
          </CardContent>
        </Card>
      )}

      {step === 'Alternatives' && <AlternativesStep spec={spec} update={update} cat={cat.data} />}
      {step === 'Criteria' && pane && (
        <ProposedCriteria
          changes={pane.criteriaChanges}
          warning={proposalWarning(spec, live.judgments, pane.criteriaChanges)}
          onAccept={() => {
            const w = proposalWarning(spec, live.judgments, pane.criteriaChanges)
            if (w && !window.confirm(w)) return
            update((s) => applyCriteriaChanges(s, pane.criteriaChanges))
            pane.onCriteriaChanges([])
          }}
          onReject={() => pane.onCriteriaChanges([])}
          onRejectOne={(i) => pane.onCriteriaChanges(pane.criteriaChanges.filter((_, k) => k !== i))}
        />
      )}
      {step === 'Criteria' && <CriteriaStep spec={spec} update={update} cat={cat.data} judgments={live.judgments} />}
      {step === 'Judgments' && <JudgmentsStep scenario={{ ...live, spec }} preview={preview.data} error={preview.error?.message} aiEnabled={aiEnabled} pane={pane} />}
      {step === 'Method' && <MethodStep spec={spec} onChange={(s) => update(() => s)} />}
      {step === 'Results' && <ResultsStep criteria={spec.criteria} labels={Object.fromEntries(spec.alternatives.map((a) => [a.id, a.label]))} scenarioId={id} aiEnabled={aiEnabled} beforeRun={flush} dirty={dirty} />}

      <div className="flex justify-between">
        <Button variant="outline" disabled={idx === 0} onClick={() => setStep(STEPS[idx - 1])}>
          Back
        </Button>
        <Button variant="outline" disabled={idx === STEPS.length - 1} onClick={() => setStep(STEPS[idx + 1])}>
          Next
        </Button>
      </div>
    </div>
  )
}

/** What accepting the proposals would remove: an existing criterion that gets sub-criteria turns into a group and loses its values and its judgments on the alternatives. */
function proposalWarning(spec: DssSpec, judgments: Judgment[], changes: CriteriaChange[]): string | undefined {
  const turning = [...new Set(changes.map((c) => c.parent_id).filter((id): id is string => !!id))]
    .map((id) => spec.criteria.find((c) => c.id === id))
    .filter((c): c is Criterion => !!c && !isGroup(spec.criteria, c.id))
    .filter((c) => isMeasured(c) || judgments.some((j) => j.scope === c.id))
  if (turning.length === 0) return undefined
  return `Adding these makes ${turning.map((c) => `"${c.label}"`).join(', ')} a group. A group is not compared on the alternatives itself, so its measured values and its judgments on the alternatives are removed. Continue?`
}

// ---------------------------------------------------------------- alternatives

function AlternativesStep({ spec, update, cat }: { spec: DssSpec; update: (fn: (s: DssSpec) => DssSpec) => void; cat?: Catalogue }) {
  const [text, setText] = useState('')
  const taken = spec.alternatives.map((a) => a.id)

  const add = (label: string, itemId?: string) => {
    const item = cat?.items.find((i) => i.id === itemId)
    const newId = item ? item.id : uniqueId(label, taken)
    update((s) => ({
      ...s,
      alternatives: [...s.alternatives, { id: newId, label: item?.label ?? label, iri: item?.iri ?? null }],
      criteria: s.criteria.map((c) =>
        Object.keys(c.values).length === 0
          ? c
          : { ...c, values: { ...c.values, [newId]: (c.metric ? item?.values[c.metric] : undefined) ?? mean(Object.values(c.values)) } },
      ),
    }))
  }
  const remove = (aid: string) =>
    update((s) => ({
      ...s,
      alternatives: s.alternatives.filter((a) => a.id !== aid),
      criteria: s.criteria.map((c) => ({ ...c, values: Object.fromEntries(Object.entries(c.values).filter(([k]) => k !== aid)) })),
    }))

  const spare = cat?.items.filter((i) => !taken.includes(i.id)) ?? []
  return (
    <Card>
      <CardHeader>
        <CardTitle>Alternatives</CardTitle>
        <CardDescription>The options being compared. At least two.</CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        {spec.alternatives.map((a) => (
          <div key={a.id} className="flex items-center gap-2">
            <Input
              aria-label={`Name of ${a.id}`}
              value={a.label}
              onChange={(e) => update((s) => ({ ...s, alternatives: s.alternatives.map((x) => (x.id === a.id ? { ...x, label: e.target.value } : x)) }))}
            />
            <Button variant="ghost" size="icon" aria-label={`Remove ${a.label}`} onClick={() => remove(a.id)}>
              <IconTrash />
            </Button>
          </div>
        ))}
        {spec.alternatives.length < 2 && <p className="text-destructive text-sm">Add at least two alternatives.</p>}
        <form
          className="flex gap-2"
          onSubmit={(e) => {
            e.preventDefault()
            if (text.trim()) {
              add(text.trim())
              setText('')
            }
          }}
        >
          <Input placeholder="New alternative" value={text} onChange={(e) => setText(e.target.value)} />
          <Button type="submit" variant="outline">
            <IconPlus /> Add
          </Button>
        </form>
        {spare.length > 0 && (
          <div className="space-y-1">
            <div className="text-muted-foreground text-xs">Add from the data</div>
            <div className="flex flex-wrap gap-1.5">
              {spare.map((i) => (
                <Button key={i.id} size="xs" variant="outline" onClick={() => add(i.label, i.id)}>
                  <IconPlus /> {i.label}
                </Button>
              ))}
            </div>
          </div>
        )}
        {spec.criteria.some((c) => Object.keys(c.values).length > 0 && !c.metric) && (
          <p className="text-muted-foreground text-xs">New alternatives start at the average of each typed-in criterion. Adjust the numbers in the Criteria step.</p>
        )}
      </CardContent>
    </Card>
  )
}

// ---------------------------------------------------------------- criteria

/** Make `id` a group: a group holds no values of its own, so any numbers it had are dropped. */
function asGroup(cs: Criterion[], id: string): Criterion[] {
  return cs.map((c) => (c.id === id ? { ...c, values: {}, metric: null, unit: null } : c))
}

function CriteriaStep({ spec, update, cat, judgments }: { spec: DssSpec; update: (fn: (s: DssSpec) => DssSpec) => void; cat?: Catalogue; judgments: Judgment[] }) {
  const [text, setText] = useState('')
  const [adding, setAdding] = useState<string | null>(null)
  const taken = spec.criteria.map((c) => c.id)
  const patch = (cid: string, p: Partial<Criterion>) => update((s) => ({ ...s, criteria: s.criteria.map((c) => (c.id === cid ? { ...c, ...p } : c)) }))

  /** Ask before a leaf turns into a group and loses its numbers and its judgments on the alternatives. */
  const confirmGroup = (id: string): boolean => {
    const target = spec.criteria.find((c) => c.id === id)
    if (!target || isGroup(spec.criteria, id)) return true
    const n = judgments.filter((j) => j.scope === id).length
    if (!isMeasured(target) && n === 0) return true
    const lost = [isMeasured(target) ? (target.metric ? `its measured values (${target.metric})` : 'its typed-in numbers') : '', n > 0 ? `${n} judgment${n === 1 ? '' : 's'} on the alternatives` : ''].filter(Boolean).join(' and ')
    return window.confirm(`"${target.label}" will become a group of sub-criteria. A group is not compared on the alternatives itself, so ${lost} will be removed. Continue?`)
  }

  const addJudged = (label: string, parent: string | null, direction: Criterion['direction'] = 'benefit') => {
    if (parent && !confirmGroup(parent)) return
    update((s) => ({
      ...s,
      criteria: [...(parent ? asGroup(s.criteria, parent) : s.criteria), { id: uniqueId(label, s.criteria.map((c) => c.id)), label, direction, values: {}, parent }],
    }))
  }
  const addMetric = (key: string) => {
    const m = cat?.metrics.find((x) => x.key === key)
    if (!m || !cat) return
    update((s) => ({
      ...s,
      criteria: [
        ...s.criteria,
        {
          id: uniqueId(m.key, taken),
          label: m.label,
          direction: m.direction,
          unit: m.unit,
          metric: m.key,
          values: Object.fromEntries(s.alternatives.map((a) => [a.id, cat.items.find((i) => i.id === a.id)?.values[m.key] ?? 0])),
          parent: null,
        },
      ],
    }))
  }
  const remove = (c: Criterion) => {
    const below = descendantIds(spec.criteria, c.id)
    if (below.length > 0 && !window.confirm(`Remove "${c.label}" and its ${below.length} sub-criteri${below.length === 1 ? 'on' : 'a'}? Their judgments are removed too.`)) return
    const gone = new Set([c.id, ...below])
    update((s) => ({ ...s, criteria: s.criteria.filter((x) => !gone.has(x.id)) }))
  }
  const move = (c: Criterion, to: string | null) => {
    if (to && !confirmGroup(to)) return
    update((s) => ({ ...s, criteria: (to ? asGroup(s.criteria, to) : s.criteria).map((x) => (x.id === c.id ? { ...x, parent: to } : x)) }))
  }
  const spareMetrics = cat?.metrics.filter((m) => !spec.criteria.some((c) => c.metric === m.key)) ?? []
  const rows = treeOrder(spec.criteria)

  return (
    <div className="space-y-3">
      <p className="text-muted-foreground text-sm">
        Criteria form a tree. Give a criterion sub-criteria to split it into parts, as deep as you need. Only the criteria at the bottom are measured or judged on the alternatives.
      </p>
      {spec.criteria.length === 0 && <p className="text-destructive text-sm">Add at least one criterion.</p>}
      {rows.map(({ c, depth }) => {
        const group = isGroup(spec.criteria, c.id)
        const measured = isMeasured(c)
        const kids = childrenOf(spec.criteria, c.id).length
        const blocked = new Set([c.id, ...descendantIds(spec.criteria, c.id)])
        return (
          <div key={c.id} style={{ marginLeft: depth * 20 }} className={depth > 0 ? 'border-l-2 pl-3' : ''}>
            <Card size="sm">
              <CardContent className="space-y-3">
                <div className="grid gap-2 md:grid-cols-[1fr_9rem_7rem_auto]">
                  <Input aria-label="Criterion name" value={c.label} onChange={(e) => patch(c.id, { label: e.target.value })} />
                  <Select aria-label="Direction" value={c.direction} disabled={group} title={group ? 'Set on its sub-criteria' : undefined} onChange={(e) => patch(c.id, { direction: e.target.value as Criterion['direction'] })}>
                    <option value="benefit">Higher is better</option>
                    <option value="cost">Lower is better</option>
                  </Select>
                  <Input aria-label="Unit" placeholder="unit" disabled={group} value={c.unit ?? ''} onChange={(e) => patch(c.id, { unit: e.target.value })} />
                  <Button variant="ghost" size="icon" aria-label={`Remove ${c.label}`} onClick={() => remove(c)}>
                    <IconTrash />
                  </Button>
                </div>
                <div className="flex flex-wrap items-center gap-2 text-sm">
                  {group ? (
                    <Badge variant="default">
                      group of {kids} sub-criteri{kids === 1 ? 'on' : 'a'}
                    </Badge>
                  ) : (
                    <Badge variant={measured ? 'secondary' : 'outline'}>{measured ? (c.metric ? `measured: ${c.metric}` : 'typed-in numbers') : 'judged by pairwise comparison'}</Badge>
                  )}
                  {group && kids === 1 && <span className="text-xs text-amber-600">only one sub-criterion: it passes the whole weight down, add another or merge</span>}
                  {!group && !c.metric && (
                    <Button size="xs" variant="outline" onClick={() => patch(c.id, { values: measured ? {} : Object.fromEntries(spec.alternatives.map((a) => [a.id, 0])) })}>
                      {measured ? 'Switch to judged' : 'Switch to typed-in numbers'}
                    </Button>
                  )}
                  <Button size="xs" variant="outline" onClick={() => setAdding(adding === c.id ? null : c.id)}>
                    <IconCornerDownRight /> Add sub-criterion
                  </Button>
                  <label className="text-muted-foreground ml-auto flex items-center gap-1 text-xs">
                    Move under
                    <Select aria-label={`Move ${c.label} under`} className="w-44" value={c.parent ?? ''} onChange={(e) => move(c, e.target.value || null)}>
                      <option value="">Top level</option>
                      {spec.criteria
                        .filter((x) => !blocked.has(x.id))
                        .map((x) => (
                          <option key={x.id} value={x.id}>
                            {x.label}
                          </option>
                        ))}
                    </Select>
                  </label>
                </div>
                {adding === c.id && (
                  <SubForm
                    parentLabel={c.label}
                    onAdd={(label, direction) => {
                      addJudged(label, c.id, direction)
                      setAdding(null)
                    }}
                    onCancel={() => setAdding(null)}
                  />
                )}
                {measured && !group && (
                  <div className="grid gap-2 sm:grid-cols-2 lg:grid-cols-3">
                    {spec.alternatives.map((a) => (
                      <label key={a.id} className="flex items-center gap-2 text-xs">
                        <span className="min-w-0 flex-1 truncate">{a.label}</span>
                        <Input
                          type="number"
                          step="any"
                          className="w-28"
                          aria-label={`${c.label} for ${a.label}`}
                          value={c.values[a.id] ?? 0}
                          onChange={(e) => patch(c.id, { values: { ...c.values, [a.id]: Number(e.target.value) } })}
                        />
                      </label>
                    ))}
                  </div>
                )}
              </CardContent>
            </Card>
          </div>
        )
      })}
      <Card size="sm">
        <CardContent className="space-y-3">
          <form
            className="flex gap-2"
            onSubmit={(e) => {
              e.preventDefault()
              if (text.trim()) {
                addJudged(text.trim(), null)
                setText('')
              }
            }}
          >
            <Input placeholder="New top-level criterion, judged by pairwise comparison" value={text} onChange={(e) => setText(e.target.value)} />
            <Button type="submit" variant="outline">
              <IconPlus /> Add
            </Button>
          </form>
          {spareMetrics.length > 0 && (
            <div className="space-y-1">
              <div className="text-muted-foreground text-xs">Add a measured criterion from the data</div>
              <div className="flex flex-wrap gap-1.5">
                {spareMetrics.map((m) => (
                  <Button key={m.key} size="xs" variant="outline" title={m.description} onClick={() => addMetric(m.key)}>
                    <IconPlus /> {m.label}
                  </Button>
                ))}
              </div>
            </div>
          )}
        </CardContent>
      </Card>
    </div>
  )
}

function SubForm({ parentLabel, onAdd, onCancel }: { parentLabel: string; onAdd: (label: string, direction: Criterion['direction']) => void; onCancel: () => void }) {
  const [label, setLabel] = useState('')
  const [direction, setDirection] = useState<Criterion['direction']>('benefit')
  return (
    <form
      className="bg-muted/40 flex flex-wrap items-center gap-2 rounded-lg p-2"
      onSubmit={(e) => {
        e.preventDefault()
        if (label.trim()) onAdd(label.trim(), direction)
      }}
    >
      <Input autoFocus aria-label={`New sub-criterion of ${parentLabel}`} className="min-w-48 flex-1" placeholder={`Sub-criterion of ${parentLabel}`} value={label} onChange={(e) => setLabel(e.target.value)} />
      <Select aria-label="Direction of the new sub-criterion" className="w-40" value={direction} onChange={(e) => setDirection(e.target.value as Criterion['direction'])}>
        <option value="benefit">Higher is better</option>
        <option value="cost">Lower is better</option>
      </Select>
      <Button type="submit" size="sm">
        <IconPlus /> Add
      </Button>
      <Button type="button" size="sm" variant="ghost" onClick={onCancel}>
        Cancel
      </Button>
    </form>
  )
}

// ---------------------------------------------------------------- judgments

function JudgmentsStep({ scenario, preview, error, aiEnabled, pane }: { scenario: Scenario; preview?: DssResult; error?: string; aiEnabled: boolean; pane?: BuilderPane }) {
  const { spec } = scenario
  const [scope, setScope] = useState(CRITERIA_SCOPE)
  // new Copilot suggestions: show the group they are for
  const firstSuggested = pane?.suggestions[0]?.scope
  useEffect(() => {
    if (firstSuggested) setScope(firstSuggested)
  }, [firstSuggested, pane?.suggestionsRev])
  const scopes = judgmentScopes(spec)
  const info = scopes.find((s) => s.id === scope) ?? scopes[0]
  const current = info.id

  const traceFor = (s: { id: string; kind: string }): AhpTrace | undefined => (s.kind === 'leaf' ? preview?.local.find((l) => l.criterion === s.id)?.ahp : criteriaTraceFor(preview?.weighting, s.id))
  const usesAhp = usesAhpWeights(spec.weighting)
  const missing = missingPerScope(spec, scenario.judgments)
  const missingTotal = Object.values(missing).reduce((a, b) => a + b, 0)
  const crit = info.kind === 'leaf' ? spec.criteria.find((c) => c.id === current) : undefined
  const measured = !!crit && isMeasured(crit)
  const group = info.kind === 'group' ? spec.criteria.find((c) => `sub:${c.id}` === current) : undefined

  const tab = (s: (typeof scopes)[number]) => {
    const t = traceFor(s)
    const n = scenario.judgments.filter((j) => j.scope === s.id).length
    const miss = missing[s.id] ?? 0
    const name = s.kind === 'group' ? `Sub: ${s.label}` : s.label
    return (
      <Button key={s.id} size="sm" variant={s.id === current ? 'default' : 'outline'} onClick={() => setScope(s.id)} title={miss > 0 ? `${miss} pair${miss === 1 ? '' : 's'} not judged yet` : undefined}>
        {s.kind === 'group' && s.depth > 1 && <span aria-hidden>{'↳ '.repeat(s.depth - 1)}</span>}
        {name}
        <span className="text-xs opacity-70">
          {n > 0 && ` ${n}`}
          {t && n > 0 && ` · CR ${t.cr.toFixed(3)}`}
          {t && n > 0 && !t.consistent && ' !'}
          {miss > 0 && ` · ${miss} missing`}
        </span>
      </Button>
    )
  }
  const weightScopes = scopes.filter((s) => s.kind !== 'leaf')
  const leafScopes = scopes.filter((s) => s.kind === 'leaf')

  let note: string
  if (info.kind === 'leaf') {
    note = measured ? 'Alternatives are compared from the measured data. Override a pair only when the numbers do not tell the whole story.' : `Which alternative is better on "${crit?.label}"?`
  } else if (!usesAhp) {
    note = `These judgments are not used: criteria are weighted by "${spec.weighting.method}". Switch to AHP in the Method step to use them.`
  } else if (info.kind === 'group') {
    note = info.items.length === 1 ? `"${group?.label}" has only one sub-criterion, so there is nothing to compare: it passes its whole weight down. Add another sub-criterion or merge them.` : `Which parts of "${group?.label}" matter more? Weights are relative within this group.`
  } else {
    note = 'Which criteria matter more for this decision?'
  }

  return (
    <Card>
      <CardHeader>
        <CardTitle>Pairwise judgments</CardTitle>
        <CardDescription>
          Compare two things at a time on the Saaty scale (1 equal, 3 moderate, 5 strong, 7 very strong, 9 extreme). Changes save immediately. The consistency ratio (CR) of every comparison must stay under 0.10.
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        <div className="flex flex-wrap items-center gap-2 text-sm">
          <Badge variant={missingTotal > 0 ? 'outline' : 'secondary'}>{missingTotal > 0 ? `${missingTotal} judgment${missingTotal === 1 ? '' : 's'} still missing in the whole tree` : 'No judgments missing'}</Badge>
          {missingTotal > 0 && <span className="text-muted-foreground text-xs">Unjudged pairs count as equal until you fill them in.</span>}
        </div>
        <div className="space-y-2">
          <div className="space-y-1">
            <div className="text-muted-foreground text-xs">Weights between criteria{weightScopes.length > 1 ? ', one comparison per group' : ''}</div>
            <div className="flex flex-wrap gap-1">{weightScopes.map(tab)}</div>
          </div>
          <div className="space-y-1">
            <div className="text-muted-foreground text-xs">Alternatives under each criterion</div>
            <div className="flex flex-wrap gap-1">{leafScopes.map(tab)}</div>
          </div>
        </div>
        {error && <p className="text-destructive text-sm">Cannot evaluate yet: {error}</p>}
        <PairwiseEditor key={current} scenario={scenario} scope={current} scopeLabel={info.id === CRITERIA_SCOPE ? 'the main criteria' : info.label} items={info.items} trace={traceFor(info)} measured={measured} aiEnabled={aiEnabled} note={note} suggestions={pane?.suggestions} onSuggestions={pane?.onSuggestions} onAsk={pane?.onAsk} />
      </CardContent>
    </Card>
  )
}
