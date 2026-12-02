import { IconPlus, IconSparkles, IconTrash, IconX } from '@tabler/icons-react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { Link, useNavigate } from 'react-router'
import { Loading, PageHeader } from '@/components/ui-bits'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Select } from '@/components/ui/select'
import { Textarea } from '@/components/ui/textarea'
import { dss, slug, type Alternative, type DssSpec } from '@/lib/dss'

const MANUAL = 'custom'

type OwnCriterion = { label: string; direction: 'benefit' | 'cost' }

/** Criteria the user defines: name and direction per row, add and remove. Judged by pairwise comparison later. */
function OwnCriteria({ rows, onChange }: { rows: OwnCriterion[]; onChange: (r: OwnCriterion[]) => void }) {
  const set = (i: number, patch: Partial<OwnCriterion>) => onChange(rows.map((r, k) => (k === i ? { ...r, ...patch } : r)))
  const add = () => onChange([...rows, { label: '', direction: 'benefit' }])
  return (
    <fieldset className="space-y-2">
      <legend className="mb-1 text-sm font-medium">
        Your own criteria <span className="text-muted-foreground text-xs font-normal">(judged by pairwise comparison)</span>
      </legend>
      {rows.length === 0 && <p className="text-muted-foreground text-xs">None yet. Add criteria that are not in the data, such as vendor trust or strategic fit.</p>}
      {rows.map((r, i) => (
        <div key={i} className="flex items-center gap-2">
          <Input
            aria-label={`Criterion ${i + 1} name`}
            value={r.label}
            placeholder="Criterion name"
            onChange={(e) => set(i, { label: e.target.value })}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && i === rows.length - 1 && r.label.trim()) {
                e.preventDefault()
                add()
              }
            }}
          />
          <Select aria-label={`Criterion ${i + 1} direction`} className="w-44 shrink-0" value={r.direction} onChange={(e) => set(i, { direction: e.target.value as OwnCriterion['direction'] })}>
            <option value="benefit">Benefit (higher is better)</option>
            <option value="cost">Cost (lower is better)</option>
          </Select>
          <Button type="button" variant="ghost" size="sm" aria-label={`Remove criterion ${i + 1}`} onClick={() => onChange(rows.filter((_, k) => k !== i))}>
            <IconX />
          </Button>
        </div>
      ))}
      <Button type="button" variant="outline" size="sm" onClick={add}>
        <IconPlus /> Add criterion
      </Button>
    </fieldset>
  )
}

export default function DssList() {
  const qc = useQueryClient()
  const list = useQuery({ queryKey: ['dss', 'list'], queryFn: dss.list })
  const remove = useMutation({
    mutationFn: dss.remove,
    onSuccess: () => qc.invalidateQueries({ queryKey: ['dss', 'list'] }),
  })

  return (
    <div className="space-y-4">
      <PageHeader title="Decision support builder" subtitle="Compare alternatives on weighted criteria. AHP is the main method, every calculation can be inspected." />
      <NewDecision />
      <Loading query={list} />
      {list.data && list.data.length === 0 && <p className="text-muted-foreground text-sm">No decisions yet. Create the first one above.</p>}
      <div className="grid gap-3 md:grid-cols-2 xl:grid-cols-3">
        {list.data?.map((s) => (
          <Card key={s.id}>
            <CardHeader>
              <CardTitle>
                <Link to={`/dss/${s.id}`} className="hover:underline">
                  {s.name}
                </Link>
              </CardTitle>
              <CardDescription>{s.goal || 'No goal written'}</CardDescription>
            </CardHeader>
            <CardContent className="space-y-3">
              <div className="flex flex-wrap gap-1.5 text-xs">
                <Badge variant="outline">{s.resource_kind}</Badge>
                <Badge variant="secondary">{s.alternatives} alternatives</Badge>
                <Badge variant="secondary">{s.criteria} criteria</Badge>
                <Badge variant="secondary">{s.runs} runs</Badge>
              </div>
              {s.winner ? (
                <div className="flex items-center gap-2 text-sm">
                  <span className="text-muted-foreground">{s.has_final ? 'Final choice' : 'Latest winner'}</span>
                  <Badge variant={s.has_final ? 'default' : 'outline'}>{s.winner_label ?? s.winner}</Badge>
                </div>
              ) : (
                <p className="text-muted-foreground text-sm">Not run yet</p>
              )}
              <div className="flex items-center justify-between">
                <Link to={`/dss/${s.id}`} className="text-primary text-sm underline-offset-2 hover:underline">
                  Open builder
                </Link>
                <Button
                  variant="ghost"
                  size="sm"
                  aria-label={`Delete ${s.name}`}
                  disabled={remove.isPending}
                  onClick={() => window.confirm(`Delete "${s.name}" with its judgments and ${s.runs} runs?`) && remove.mutate(s.id)}
                >
                  <IconTrash /> Delete
                </Button>
              </div>
            </CardContent>
          </Card>
        ))}
      </div>
    </div>
  )
}

function NewDecision() {
  const nav = useNavigate()
  const qc = useQueryClient()
  const [open, setOpen] = useState(false)
  const [name, setName] = useState('')
  const [goal, setGoal] = useState('')
  const [kind, setKind] = useState('suppliers')
  const [items, setItems] = useState<string[]>([])
  const [metrics, setMetrics] = useState<string[]>([])
  const [manualAlts, setManualAlts] = useState('')
  const [own, setOwn] = useState<OwnCriterion[]>([])
  const [note, setNote] = useState<string | null>(null)

  const kinds = useQuery({ queryKey: ['dss', 'kinds'], queryFn: dss.kinds })
  const manual = kind === MANUAL
  const cat = useQuery({ queryKey: ['dss', 'catalogue', kind], queryFn: () => dss.catalogue(kind), enabled: open && !manual })
  const ai = useQuery({ queryKey: ['dss', 'ai-status'], queryFn: dss.aiStatus, retry: false, staleTime: Infinity })

  const suggest = useMutation({
    mutationFn: () => dss.aiSuggest(goal, kind),
    onSuccess: (r) => {
      const valid = new Set(cat.data?.metrics.map((m) => m.key))
      setMetrics(r.criteria.map((c) => c.key).filter((k) => valid.has(k)))
      setNote(`${r.via === 'model' ? 'AI' : 'Rule-based'} suggestion: ${r.rationale}`)
    },
  })

  const ownNamed = own.map((c) => ({ ...c, label: c.label.trim() })).filter((c) => c.label)

  const create = useMutation({
    mutationFn: () => {
      if (manual) {
        const alternatives: Alternative[] = lines(manualAlts).map((l) => ({ id: slug(l), label: l }))
        const spec: DssSpec = { alternatives, criteria: [], weighting: { method: 'ahp' }, ranking: 'ahp_synthesis', priority: 'eigenvector' }
        return dss.create({ name, goal, resource_kind: MANUAL, spec, criteria: ownNamed })
      }
      return dss.create({ name, goal, resource_kind: kind, items, metrics, criteria: ownNamed })
    },
    onSuccess: (s) => {
      qc.invalidateQueries({ queryKey: ['dss', 'list'] })
      nav(`/dss/${s.id}`)
    },
  })

  const toggle = (list: string[], set: (v: string[]) => void, id: string) => set(list.includes(id) ? list.filter((x) => x !== id) : [...list, id])
  const ready = name.trim() && (manual ? lines(manualAlts).length >= 2 && ownNamed.length >= 1 : items.length >= 2 && metrics.length + ownNamed.length >= 1)

  if (!open) {
    return (
      <div>
        <Button onClick={() => setOpen(true)}>New decision</Button>
      </div>
    )
  }
  return (
    <Card>
      <CardHeader>
        <CardTitle>New decision</CardTitle>
        <CardDescription>Pick resources and measured criteria from the data, add criteria of your own, or define everything by hand.</CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        <div className="grid gap-3 md:grid-cols-2">
          <label className="flex flex-col gap-1 text-xs">
            <span className="text-muted-foreground">Name</span>
            <Input value={name} onChange={(e) => setName(e.target.value)} placeholder="Which supplier to expand?" />
          </label>
          <label className="flex flex-col gap-1 text-xs">
            <span className="text-muted-foreground">Resource</span>
            <Select
              value={kind}
              onChange={(e) => {
                setKind(e.target.value)
                setItems([])
                setMetrics([])
              }}
            >
              {kinds.data?.map((k) => (
                <option key={k.kind} value={k.kind}>
                  {k.label}
                </option>
              ))}
              <option value={MANUAL}>Manual (my own alternatives)</option>
            </Select>
          </label>
          <label className="flex flex-col gap-1 text-xs md:col-span-2">
            <span className="text-muted-foreground">Goal</span>
            <Textarea value={goal} onChange={(e) => setGoal(e.target.value)} placeholder="What should the decision achieve? Who decides?" />
          </label>
        </div>

        {manual ? (
          <label className="flex flex-col gap-1 text-xs">
            <span className="text-muted-foreground">Alternatives, one per line (at least 2)</span>
            <Textarea rows={5} value={manualAlts} onChange={(e) => setManualAlts(e.target.value)} />
          </label>
        ) : (
          <>
            {cat.isLoading && <p className="text-muted-foreground text-sm">Loading resources…</p>}
            {cat.error && <p className="text-destructive text-sm">{cat.error.message}</p>}
            {cat.data && (
              <div className="grid gap-4 md:grid-cols-2">
                <fieldset className="space-y-1">
                  <legend className="mb-1 flex items-center gap-2 text-sm font-medium">
                    Alternatives
                    <button type="button" className="text-primary text-xs underline" onClick={() => setItems(items.length === cat.data.items.length ? [] : cat.data.items.map((i) => i.id))}>
                      {items.length === cat.data.items.length ? 'none' : 'all'}
                    </button>
                  </legend>
                  <div className="max-h-64 space-y-1 overflow-y-auto">
                    {cat.data.items.map((i) => (
                      <label key={i.id} className="flex items-center gap-2 text-sm">
                        <input type="checkbox" checked={items.includes(i.id)} onChange={() => toggle(items, setItems, i.id)} />
                        {i.label}
                      </label>
                    ))}
                  </div>
                </fieldset>
                <fieldset className="space-y-1">
                  <legend className="mb-1 flex items-center gap-2 text-sm font-medium">
                    Criteria (measured from the data)
                    {ai.data?.enabled && (
                      <Button size="xs" variant="outline" disabled={suggest.isPending || !goal.trim()} onClick={() => suggest.mutate()}>
                        <IconSparkles /> {suggest.isPending ? 'Thinking…' : 'AI suggest'}
                      </Button>
                    )}
                  </legend>
                  {cat.data.metrics.map((m) => (
                    <label key={m.key} className="flex items-start gap-2 text-sm">
                      <input className="mt-1" type="checkbox" checked={metrics.includes(m.key)} onChange={() => toggle(metrics, setMetrics, m.key)} />
                      <span>
                        {m.label} <span className="text-muted-foreground text-xs">({m.direction}, {m.unit})</span>
                        <span className="text-muted-foreground block text-xs">{m.description}</span>
                      </span>
                    </label>
                  ))}
                  {suggest.error && <p className="text-destructive text-xs">{suggest.error.message}</p>}
                  {note && <p className="text-muted-foreground text-xs">{note}</p>}
                </fieldset>
              </div>
            )}
          </>
        )}

        <OwnCriteria rows={own} onChange={setOwn} />

        {create.error && <p className="text-destructive text-sm">{create.error.message}</p>}
        <div className="flex gap-2">
          <Button disabled={!ready || create.isPending} onClick={() => create.mutate()}>
            {create.isPending ? 'Creating…' : 'Create and open'}
          </Button>
          <Button variant="ghost" onClick={() => setOpen(false)}>
            Cancel
          </Button>
        </div>
      </CardContent>
    </Card>
  )
}

const lines = (s: string) => s.split('\n').map((l) => l.trim()).filter(Boolean)
