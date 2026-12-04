import { IconSparkles } from '@tabler/icons-react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Select } from '@/components/ui/select'
import { Textarea } from '@/components/ui/textarea'
import { dss, slug, type Alternative, type CriteriaChange, type DssSpec, type Judgment } from '@/lib/dss'
import { cn } from '@/lib/utils'
import { OptionCards } from '@/pages/dss/OptionCards'
import { OwnCriteria, parentsFirst, type OwnCriterion } from '@/pages/dss/OwnCriteria'
import { ScenarioBuilder, type BuilderPane } from '@/pages/dss/DssBuilder'
import { ProposedCriteria } from './ProposedCriteria'

const MANUAL = 'custom'

/** The steps before the decision exists. After it is created the builder's own steps take over. */
const DRAFT_STEPS = [
  { key: 'goal', label: 'Goal' },
  { key: 'alternatives', label: 'Options' },
  { key: 'criteria', label: 'Criteria' },
] as const
type DraftStep = (typeof DRAFT_STEPS)[number]['key']
const LATER = ['Judgments', 'Method', 'Results']

interface Draft {
  name: string
  goal: string
  kind: string
  items: string[]
  manualAlts: string
  metrics: string[]
  own: OwnCriterion[]
}

const EMPTY: Draft = { name: '', goal: '', kind: 'suppliers', items: [], manualAlts: '', metrics: [], own: [] }

const lines = (s: string) => s.split('\n').map((l) => l.trim()).filter(Boolean)
const strings = (v: unknown): string[] | undefined => (Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : undefined)

/** What the Copilot said it wants to change, merged into the draft. A new kind clears the picks that belonged to the old one. */
function merge(d: Draft, p: Record<string, unknown>): Draft {
  const next = { ...d }
  if (typeof p.name === 'string') next.name = p.name
  if (typeof p.goal === 'string') next.goal = p.goal
  if (typeof p.kind === 'string' && p.kind !== d.kind) Object.assign(next, { kind: p.kind, items: [], metrics: [] })
  const items = strings(p.items)
  // the user's own options (for example strategies the Copilot just wrote) are typed lines, rows of the data are ids
  if (items) {
    if (next.kind === MANUAL) next.manualAlts = items.join('\n')
    else next.items = items
  }
  const metrics = strings(p.metrics)
  if (metrics) next.metrics = metrics
  if (Array.isArray(p.criteria)) {
    next.own = p.criteria
      .filter((c): c is { label: string; direction?: string; parent?: unknown } => !!c && typeof (c as { label?: unknown }).label === 'string')
      .map((c) => ({ label: c.label, direction: c.direction === 'cost' ? ('cost' as const) : ('benefit' as const), parent: typeof c.parent === 'string' && c.parent ? c.parent : null }))
  }
  return next
}

export interface WizardHost {
  /** The Copilot's latest pane block: what to fill in, which step to show, which values to suggest. */
  props: Record<string, unknown>
  rev: number
  scenarioId?: number
  /** The chat this decision belongs to: its draft lives on the server under this id, so the Copilot can look it up. */
  conversationId?: string
  onScenario: (id: number) => void
  onContext: (ctx: Record<string, unknown> | null) => void
  onAsk: (text: string) => void
}

export function DssWizard({ props, rev, scenarioId, conversationId, onScenario, onContext, onAsk }: WizardHost) {
  const [draft, setDraft] = useState<Draft>(EMPTY)
  const [draftId, setDraftId] = useState<number | undefined>(undefined)
  const [loaded, setLoaded] = useState(false)
  const [step, setStep] = useState<DraftStep>('goal')
  const [builderStep, setBuilderStep] = useState<{ step?: string; rev: number }>({ rev: 0 })
  const [suggestions, setSuggestions] = useState<Judgment[]>([])
  const [suggestionsRev, setSuggestionsRev] = useState(0)
  const [changes, setChanges] = useState<CriteriaChange[]>([])
  const saved = useRef('')

  // the draft lives on the server, tied to this conversation: reload it, or start one
  useEffect(() => {
    let cancelled = false
    void (async () => {
      try {
        if (conversationId) {
          const found = await dss.draftFind(conversationId)
          if (cancelled) return
          if (found) {
            const d = { ...EMPTY, ...(found.data as Partial<Draft>) }
            saved.current = JSON.stringify(d)
            setDraft(d)
            setDraftId(found.id)
            if (found.scenario_id) onScenario(found.scenario_id)
          } else {
            const made = await dss.draftCreate(conversationId, EMPTY as unknown as Record<string, unknown>)
            // a pane opened on a saved decision (from the URL) in a chat that has no draft: tie the chat to that decision
            if (scenarioId) await dss.draftPut(made.id, { scenario_id: scenarioId })
            if (!cancelled) {
              saved.current = JSON.stringify(EMPTY)
              setDraftId(made.id)
            }
          }
        }
      } catch {
        /* without a stored draft the wizard still works, the Copilot just cannot look it up */
      } finally {
        if (!cancelled) setLoaded(true)
      }
    })()
    return () => {
      cancelled = true
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [conversationId])

  // keep the stored draft up to date while it is being edited
  useEffect(() => {
    if (!loaded || !draftId || scenarioId) return
    const body = JSON.stringify(draft)
    if (body === saved.current) return
    const t = setTimeout(() => {
      dss.draftPut(draftId, { data: draft as unknown as Record<string, unknown> }).then(() => (saved.current = body)).catch(() => undefined)
    }, 600)
    return () => clearTimeout(t)
  }, [draft, draftId, loaded, scenarioId])

  // the Copilot's changes (after the stored draft is loaded, so they land on it)
  const seen = useRef(-1)
  useEffect(() => {
    if (!loaded || seen.current === rev) return
    seen.current = rev
    const want = typeof props.step === 'string' ? props.step : undefined
    if (want) setBuilderStep((b) => ({ step: want, rev: b.rev + 1 }))
    if (want && DRAFT_STEPS.some((s) => s.key === want)) setStep(want as DraftStep)
    if (!scenarioId) setDraft((d) => merge(d, props))
    if (Array.isArray(props.suggestions)) {
      const js: Judgment[] = (props.suggestions as { scope: string; i: string; j: string; value: number; reason?: string }[]).map((s) => ({
        scope: s.scope,
        i: s.i,
        j: s.j,
        value: s.value,
        source: 'ai',
        note: s.reason || null,
      }))
      setSuggestions(js)
      setSuggestionsRev((r) => r + 1)
    }
    if (Array.isArray(props.criteria_changes)) setChanges(props.criteria_changes as CriteriaChange[])
  }, [rev, props, scenarioId, loaded])

  const onCreated = (id: number) => {
    if (draftId) dss.draftPut(draftId, { data: draft as unknown as Record<string, unknown>, scenario_id: id }).catch(() => undefined)
    setDraft(EMPTY)
    setChanges([])
    setBuilderStep((b) => ({ step: 'judgments', rev: b.rev + 1 }))
    onScenario(id)
  }

  // everything the pane reports to the Copilot carries the draft id
  const report = useCallback((ctx: Record<string, unknown> | null) => onContext(ctx ? { ...ctx, draft_id: draftId ?? null } : ctx), [onContext, draftId])

  if (!loaded) return <p className="text-muted-foreground text-sm">Loading the wizard…</p>

  if (scenarioId) {
    const pane: BuilderPane = {
      step: builderStep.step,
      rev: builderStep.rev,
      suggestions,
      suggestionsRev,
      onSuggestions: setSuggestions,
      criteriaChanges: changes,
      onCriteriaChanges: setChanges,
      onContext: report,
      onAsk,
    }
    // the decision is saved: from here the builder's own steps (it also holds goal, options and criteria) run in the pane
    return <ScenarioBuilder id={scenarioId} pane={pane} />
  }

  return <DraftSteps draft={draft} setDraft={setDraft} step={step} setStep={setStep} changes={changes} setChanges={setChanges} onCreated={onCreated} onContext={report} onAsk={onAsk} />
}

// ---------------------------------------------------------------- before the decision exists

function DraftSteps({
  draft,
  setDraft,
  step,
  setStep,
  changes,
  setChanges,
  onCreated,
  onContext,
  onAsk,
}: {
  draft: Draft
  setDraft: (fn: (d: Draft) => Draft) => void
  step: DraftStep
  setStep: (s: DraftStep) => void
  changes: CriteriaChange[]
  setChanges: (c: CriteriaChange[]) => void
  onCreated: (id: number) => void
  onContext: (ctx: Record<string, unknown> | null) => void
  onAsk: (text: string) => void
}) {
  const qc = useQueryClient()
  const manual = draft.kind === MANUAL
  const kinds = useQuery({ queryKey: ['dss', 'kinds'], queryFn: dss.kinds })
  const cat = useQuery({ queryKey: ['dss', 'catalogue', draft.kind], queryFn: () => dss.catalogue(draft.kind), enabled: !manual })
  const ai = useQuery({ queryKey: ['dss', 'ai-status'], queryFn: dss.aiStatus, retry: false, staleTime: Infinity })
  const [note, setNote] = useState<string | null>(null)

  const ownNamed = parentsFirst(draft.own)
  const set = (p: Partial<Draft>) => setDraft((d) => ({ ...d, ...p }))
  const toggle = (key: 'items' | 'metrics', id: string) => setDraft((d) => ({ ...d, [key]: d[key].includes(id) ? d[key].filter((x) => x !== id) : [...d[key], id] }))

  const missing = useMemo(() => {
    const m: string[] = []
    if (!draft.name.trim()) m.push('a name')
    if (manual ? lines(draft.manualAlts).length < 2 : draft.items.length < 2) m.push('at least two options')
    if (manual ? ownNamed.length < 1 : draft.metrics.length + ownNamed.length < 1) m.push('at least one criterion')
    return m
  }, [draft, manual, ownNamed.length])

  // tell the Copilot what the user is looking at; options and measures are named by label so it can reason about them
  const labelOf = (list: { id: string; label: string }[] | undefined, id: string) => list?.find((x) => x.id === id)?.label ?? id
  const context = useMemo(
    () =>
      JSON.stringify({
        pane: 'dss_wizard',
        phase: 'draft',
        step,
        name: draft.name,
        goal: draft.goal,
        kind: draft.kind,
        options: manual ? lines(draft.manualAlts) : draft.items.map((i) => labelOf(cat.data?.items, i)),
        measured_criteria: draft.metrics.map((m) => cat.data?.metrics.find((x) => x.key === m)?.label ?? m),
        own_criteria: ownNamed,
        criteria_proposed_by_copilot_waiting_for_the_user: changes.map((c) => ({ label: c.label, parent: c.parent ?? null })),
        available_options: manual ? [] : (cat.data?.items.map((i) => i.label) ?? []),
        available_measures: manual ? [] : (cat.data?.metrics.map((m) => ({ key: m.key, label: m.label, direction: m.direction })) ?? []),
        still_needed: missing,
      }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [step, draft, manual, cat.data, missing, changes],
  )
  useEffect(() => {
    onContext(JSON.parse(context) as Record<string, unknown>)
  }, [context, onContext])

  const suggest = useMutation({
    mutationFn: () => dss.aiSuggest(draft.goal, draft.kind),
    onSuccess: (r) => {
      const valid = new Set(cat.data?.metrics.map((m) => m.key))
      set({ metrics: r.criteria.map((c) => c.key).filter((k) => valid.has(k)) })
      setNote(`${r.via === 'model' ? 'AI' : 'Rule-based'} suggestion: ${r.rationale}`)
    },
  })

  const create = useMutation({
    mutationFn: () => {
      const name = draft.name.trim()
      if (manual) {
        const alternatives: Alternative[] = lines(draft.manualAlts).map((l) => ({ id: slug(l), label: l }))
        const spec: DssSpec = { alternatives, criteria: [], weighting: { method: 'ahp' }, ranking: 'ahp_synthesis', priority: 'eigenvector' }
        return dss.create({ name, goal: draft.goal, resource_kind: MANUAL, spec, criteria: ownNamed })
      }
      return dss.create({ name, goal: draft.goal, resource_kind: draft.kind, items: draft.items, metrics: draft.metrics, criteria: ownNamed })
    },
    onSuccess: (s) => {
      qc.setQueryData(['dss', 'scenario', s.id], s)
      void qc.invalidateQueries({ queryKey: ['dss', 'list'] })
      onCreated(s.id)
    },
  })

  const idx = DRAFT_STEPS.findIndex((s) => s.key === step)
  return (
    <div className="space-y-4">
      <nav className="flex flex-wrap items-center gap-1" aria-label="Wizard steps">
        {DRAFT_STEPS.map((s, i) => (
          <Button key={s.key} size="sm" variant={s.key === step ? 'default' : 'outline'} onClick={() => setStep(s.key)}>
            {i + 1}. {s.label}
          </Button>
        ))}
        {LATER.map((l, i) => (
          <Button key={l} size="sm" variant="outline" disabled title="Available after the decision is created">
            {DRAFT_STEPS.length + i + 1}. {l}
          </Button>
        ))}
        <Button size="sm" variant="ghost" className="ml-auto" onClick={() => onAsk(`I am on the "${DRAFT_STEPS[idx].label}" step of a new decision. Explain what it is for and what I should do here.`)}>
          <IconSparkles /> Ask Copilot
        </Button>
      </nav>

      {step === 'goal' && (
        <section className="space-y-3">
          <p className="text-muted-foreground text-sm">What is being decided, and for whom. Tell the Copilot in the chat and it can fill this in.</p>
          <label className="flex flex-col gap-1 text-xs">
            <span className="text-muted-foreground">Name</span>
            <Input value={draft.name} onChange={(e) => set({ name: e.target.value })} placeholder="Which supplier to expand?" />
          </label>
          <label className="flex flex-col gap-1 text-xs">
            <span className="text-muted-foreground">Goal</span>
            <Textarea rows={3} value={draft.goal} onChange={(e) => set({ goal: e.target.value })} placeholder="What should the decision achieve? Who decides?" />
          </label>
          <label className="flex flex-col gap-1 text-xs">
            <span className="text-muted-foreground">What are you choosing between?</span>
            <Select value={draft.kind} onChange={(e) => set({ kind: e.target.value, items: [], metrics: [] })}>
              {kinds.data?.map((k) => (
                <option key={k.kind} value={k.kind}>
                  {k.label}
                </option>
              ))}
              <option value={MANUAL}>My own options</option>
            </Select>
          </label>
        </section>
      )}

      {step === 'alternatives' && (
        <section className="space-y-3">
          <p className="text-muted-foreground text-sm">The options being compared. At least two.</p>
          {manual ? (
            <OptionCards value={draft.manualAlts} onChange={(manualAlts) => set({ manualAlts })} />
          ) : (
            <>
              {cat.isLoading && <p className="text-muted-foreground text-sm">Loading options…</p>}
              {cat.error && <p className="text-destructive text-sm">{cat.error.message}</p>}
              {cat.data && (
                <fieldset className="space-y-1">
                  <legend className="mb-1 flex items-center gap-2 text-sm font-medium">
                    Options
                    <button type="button" className="text-primary text-xs underline" onClick={() => set({ items: draft.items.length === cat.data.items.length ? [] : cat.data.items.map((i) => i.id) })}>
                      {draft.items.length === cat.data.items.length ? 'none' : 'all'}
                    </button>
                  </legend>
                  <div className="max-h-96 space-y-2 overflow-y-auto">
                    {cat.data.items.map((i) => (
                      <label key={i.id} className={cn('flex cursor-pointer items-center gap-3 rounded-xl border p-3 text-sm', draft.items.includes(i.id) ? 'border-primary bg-primary/5' : 'bg-card hover:bg-muted/50')}>
                        <input type="checkbox" checked={draft.items.includes(i.id)} onChange={() => toggle('items', i.id)} />
                        {i.label}
                      </label>
                    ))}
                  </div>
                </fieldset>
              )}
            </>
          )}
        </section>
      )}

      {step === 'criteria' && (
        <section className="space-y-4">
          <p className="text-muted-foreground text-sm">
            What the options are judged on. Measured criteria come from the data; your own criteria are compared pair by pair in the next step.
          </p>
          {!manual && cat.data && (
            <fieldset className="space-y-1">
              <legend className="mb-1 flex items-center gap-2 text-sm font-medium">
                Measured from the data
                {ai.data?.enabled && (
                  <Button size="xs" variant="outline" disabled={suggest.isPending || !draft.goal.trim()} onClick={() => suggest.mutate()}>
                    <IconSparkles /> {suggest.isPending ? 'Thinking…' : 'AI suggest'}
                  </Button>
                )}
                <Button size="xs" variant="outline" onClick={() => onAsk('Which criteria fit my goal? Fill in the ones you recommend.')}>
                  <IconSparkles /> Ask Copilot
                </Button>
              </legend>
              {cat.data.metrics.map((m) => (
                <label key={m.key} className="flex items-start gap-2 text-sm">
                  <input className="mt-1" type="checkbox" checked={draft.metrics.includes(m.key)} onChange={() => toggle('metrics', m.key)} />
                  <span>
                    {m.label}{' '}
                    <span className="text-muted-foreground text-xs">
                      ({m.direction}, {m.unit})
                    </span>
                    <span className="text-muted-foreground block text-xs">{m.description}</span>
                  </span>
                </label>
              ))}
              {suggest.error && <p className="text-destructive text-xs">{suggest.error.message}</p>}
              {note && <p className="text-muted-foreground text-xs">{note}</p>}
            </fieldset>
          )}
          <ProposedCriteria
            changes={changes}
            onAccept={() => {
              set({
                own: [
                  ...draft.own,
                  ...changes.filter((c) => !draft.own.some((o) => o.label.trim().toLowerCase() === c.label.toLowerCase())).map((c) => ({ label: c.label, direction: c.direction, parent: c.parent ?? null })),
                ],
              })
              setChanges([])
            }}
            onReject={() => setChanges([])}
            onRejectOne={(i) => setChanges(changes.filter((_, k) => k !== i))}
          />
          <OwnCriteria rows={draft.own} onChange={(own) => set({ own })} />
        </section>
      )}

      {create.error && <p className="text-destructive text-sm">{create.error.message}</p>}
      <div className="flex items-center justify-between gap-2 border-t pt-3">
        <Button variant="outline" disabled={idx === 0} onClick={() => setStep(DRAFT_STEPS[idx - 1].key)}>
          Back
        </Button>
        {idx < DRAFT_STEPS.length - 1 ? (
          <Button variant="outline" onClick={() => setStep(DRAFT_STEPS[idx + 1].key)}>
            Next
          </Button>
        ) : (
          <div className="flex items-center gap-3">
            {missing.length > 0 && <span className={cn('text-muted-foreground text-xs')}>Still needed: {missing.join(', ')}</span>}
            <Button disabled={missing.length > 0 || create.isPending} onClick={() => create.mutate()}>
              {create.isPending ? 'Creating…' : 'Create decision'}
            </Button>
          </div>
        )}
      </div>
    </div>
  )
}
