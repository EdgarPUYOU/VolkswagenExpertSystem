import { IconArrowLeft, IconPlus, IconTrash } from '@tabler/icons-react'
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
import { CRITERIA_SCOPE, dss, slug, type AhpTrace, type Catalogue, type Criterion, type DssResult, type DssSpec, type Scenario } from '@/lib/dss'
import { cn } from '@/lib/utils'
import { MethodStep, syncWeighting } from './Method'
import { PairwiseEditor } from './Pairwise'
import { ResultsStep } from './Results'

const STEPS = ['Goal', 'Alternatives', 'Criteria', 'Judgments', 'Method', 'Results'] as const
type Step = (typeof STEPS)[number]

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
  const id = Number(useParams().id)
  const scenario = useQuery({ queryKey: ['dss', 'scenario', id], queryFn: () => dss.get(id), staleTime: Infinity })
  if (scenario.isLoading || scenario.error || !scenario.data) return <Loading query={scenario} />
  return <Builder key={id} initial={scenario.data} />
}

function Builder({ initial }: { initial: Scenario }) {
  const qc = useQueryClient()
  const id = initial.id
  const scenarioKey = useMemo(() => ['dss', 'scenario', id], [id])
  // the server copy only supplies judgments; spec, name and goal are edited locally and autosaved
  const live = useQuery({ queryKey: scenarioKey, queryFn: () => dss.get(id), initialData: initial, staleTime: Infinity }).data
  const [name, setName] = useState(initial.name)
  const [goal, setGoal] = useState(initial.goal)
  const [spec, setSpec] = useState<DssSpec>(initial.spec)
  const [step, setStep] = useState<Step>('Goal')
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

  const idx = STEPS.indexOf(step)
  return (
    <div className="space-y-4">
      <Link to="/dss" className="text-muted-foreground inline-flex items-center gap-1 text-sm hover:underline">
        <IconArrowLeft size={14} /> All decisions
      </Link>
      <PageHeader title={name || 'Untitled decision'} subtitle={goal || undefined}>
        <div className="flex items-center gap-2 text-xs">
          <Badge variant="outline">{initial.resource_kind}</Badge>
          <span className={cn(saved === 'error' ? 'text-destructive' : 'text-muted-foreground')} role="status">
            {saved === 'saving' || dirty ? 'Saving…' : saved === 'error' ? `Not saved: ${saveError}` : 'All changes saved'}
          </span>
        </div>
      </PageHeader>

      <nav className="flex flex-wrap gap-1" aria-label="Steps">
        {STEPS.map((s, i) => (
          <Button key={s} size="sm" variant={s === step ? 'default' : 'outline'} onClick={() => setStep(s)}>
            {i + 1}. {s}
          </Button>
        ))}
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
      {step === 'Criteria' && <CriteriaStep spec={spec} update={update} cat={cat.data} />}
      {step === 'Judgments' && <JudgmentsStep scenario={{ ...live, spec }} preview={preview.data} error={preview.error?.message} aiEnabled={aiEnabled} />}
      {step === 'Method' && <MethodStep spec={spec} onChange={(s) => update(() => s)} />}
      {step === 'Results' && <ResultsStep labels={Object.fromEntries(spec.alternatives.map((a) => [a.id, a.label]))} scenarioId={id} aiEnabled={aiEnabled} beforeRun={flush} dirty={dirty} />}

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

function CriteriaStep({ spec, update, cat }: { spec: DssSpec; update: (fn: (s: DssSpec) => DssSpec) => void; cat?: Catalogue }) {
  const [text, setText] = useState('')
  const taken = spec.criteria.map((c) => c.id)
  const patch = (cid: string, p: Partial<Criterion>) => update((s) => ({ ...s, criteria: s.criteria.map((c) => (c.id === cid ? { ...c, ...p } : c)) }))
  const addJudged = (label: string) =>
    update((s) => ({ ...s, criteria: [...s.criteria, { id: uniqueId(label, taken), label, direction: 'benefit', values: {} }] }))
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
        },
      ],
    }))
  }
  const remove = (cid: string) => update((s) => ({ ...s, criteria: s.criteria.filter((c) => c.id !== cid) }))
  const spareMetrics = cat?.metrics.filter((m) => !spec.criteria.some((c) => c.metric === m.key)) ?? []

  return (
    <div className="space-y-3">
      {spec.criteria.length === 0 && <p className="text-destructive text-sm">Add at least one criterion.</p>}
      {spec.criteria.map((c) => {
        const measured = Object.keys(c.values).length > 0
        return (
          <Card key={c.id} size="sm">
            <CardContent className="space-y-3">
              <div className="grid gap-2 md:grid-cols-[1fr_9rem_7rem_auto]">
                <Input aria-label="Criterion name" value={c.label} onChange={(e) => patch(c.id, { label: e.target.value })} />
                <Select aria-label="Direction" value={c.direction} onChange={(e) => patch(c.id, { direction: e.target.value as Criterion['direction'] })}>
                  <option value="benefit">Higher is better</option>
                  <option value="cost">Lower is better</option>
                </Select>
                <Input aria-label="Unit" placeholder="unit" value={c.unit ?? ''} onChange={(e) => patch(c.id, { unit: e.target.value })} />
                <Button variant="ghost" size="icon" aria-label={`Remove ${c.label}`} onClick={() => remove(c.id)}>
                  <IconTrash />
                </Button>
              </div>
              <div className="flex flex-wrap items-center gap-2 text-sm">
                <Badge variant={measured ? 'secondary' : 'outline'}>{measured ? (c.metric ? `measured: ${c.metric}` : 'typed-in numbers') : 'judged by pairwise comparison'}</Badge>
                {!c.metric && (
                  <Button
                    size="xs"
                    variant="outline"
                    onClick={() => patch(c.id, { values: measured ? {} : Object.fromEntries(spec.alternatives.map((a) => [a.id, 0])) })}
                  >
                    {measured ? 'Switch to judged' : 'Switch to typed-in numbers'}
                  </Button>
                )}
              </div>
              {measured && (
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
        )
      })}
      <Card size="sm">
        <CardContent className="space-y-3">
          <form
            className="flex gap-2"
            onSubmit={(e) => {
              e.preventDefault()
              if (text.trim()) {
                addJudged(text.trim())
                setText('')
              }
            }}
          >
            <Input placeholder="New criterion, judged by pairwise comparison" value={text} onChange={(e) => setText(e.target.value)} />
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

// ---------------------------------------------------------------- judgments

function JudgmentsStep({ scenario, preview, error, aiEnabled }: { scenario: Scenario; preview?: DssResult; error?: string; aiEnabled: boolean }) {
  const { spec } = scenario
  const [scope, setScope] = useState(CRITERIA_SCOPE)
  const current = scope === CRITERIA_SCOPE || spec.criteria.some((c) => c.id === scope) ? scope : CRITERIA_SCOPE

  const criteriaTrace = (): AhpTrace | undefined => {
    const w = preview?.weighting
    if (!w) return undefined
    if (w.kind === 'ahp') return w
    if (w.kind === 'hybrid' && w.subjective.kind === 'ahp') return w.subjective
    return undefined
  }
  const traceFor = (s: string): AhpTrace | undefined => (s === CRITERIA_SCOPE ? criteriaTrace() : preview?.local.find((l) => l.criterion === s)?.ahp)
  const usesAhp = spec.weighting.method === 'ahp' || (spec.weighting.method === 'hybrid' && spec.weighting.subjective.method === 'ahp')
  const crit = spec.criteria.find((c) => c.id === current)
  const measured = !!crit && Object.keys(crit.values).length > 0

  const scopes = [{ id: CRITERIA_SCOPE, label: 'Criteria' }, ...spec.criteria.map((c) => ({ id: c.id, label: c.label }))]
  return (
    <Card>
      <CardHeader>
        <CardTitle>Pairwise judgments</CardTitle>
        <CardDescription>
          Compare two things at a time on the Saaty scale (1 equal, 3 moderate, 5 strong, 7 very strong, 9 extreme). Changes save immediately. The consistency ratio (CR) must stay under 0.10.
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        <div className="flex flex-wrap gap-1">
          {scopes.map((s) => {
            const t = traceFor(s.id)
            const n = scenario.judgments.filter((j) => j.scope === s.id).length
            return (
              <Button key={s.id} size="sm" variant={s.id === current ? 'default' : 'outline'} onClick={() => setScope(s.id)}>
                {s.label}
                <span className="text-xs opacity-70">
                  {n > 0 && ` ${n}`}
                  {t && n > 0 && ` · CR ${t.cr.toFixed(2)}`}
                  {t && n > 0 && !t.consistent && ' !'}
                </span>
              </Button>
            )
          })}
        </div>
        {error && <p className="text-destructive text-sm">Cannot evaluate yet: {error}</p>}
        <PairwiseEditor
          key={current}
          scenario={scenario}
          scope={current}
          items={current === CRITERIA_SCOPE ? spec.criteria.map((c) => ({ id: c.id, label: c.label })) : spec.alternatives.map((a) => ({ id: a.id, label: a.label }))}
          trace={traceFor(current)}
          measured={measured}
          aiEnabled={aiEnabled}
          note={
            current === CRITERIA_SCOPE
              ? usesAhp
                ? 'Which criteria matter more for this decision?'
                : `These judgments are not used: criteria are weighted by "${spec.weighting.method}". Switch to AHP in the Method step to use them.`
              : measured
                ? `Alternatives are compared from the measured data. Override a pair only when the numbers do not tell the whole story.`
                : `Which alternative is better on "${crit?.label}"?`
          }
        />
      </CardContent>
    </Card>
  )
}
