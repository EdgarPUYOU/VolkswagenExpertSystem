import { IconCheck, IconSparkles, IconX } from '@tabler/icons-react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Select } from '@/components/ui/select'
import {
  dss,
  findJudgment,
  fromStep,
  toStep,
  valueOf,
  type AhpTrace,
  type Judgment,
  type Scenario,
} from '@/lib/dss'
import { cn } from '@/lib/utils'
import { MatrixTable, Num } from './ui'

const SHORT: Record<number, string> = { 1: 'equal', 2: 'weak', 3: 'moderate', 4: 'moderate+', 5: 'strong', 6: 'strong+', 7: 'very strong', 8: 'very strong+', 9: 'extreme' }
const WORD: Record<number, string> = {
  1: 'equally important as',
  2: 'weakly more important than',
  3: 'moderately more important than',
  4: 'moderately to strongly more important than',
  5: 'strongly more important than',
  6: 'strongly to very strongly more important than',
  7: 'very strongly more important than',
  8: 'very strongly to extremely more important than',
  9: 'extremely more important than',
}

export function sentence(a: string, b: string, value: number): string {
  const step = toStep(value)
  if (step === 1 || step === -1) return `${a} is equally important as ${b}`
  return step > 0 ? `${a} is ${WORD[step]} ${b}` : `${b} is ${WORD[-step]} ${a}`
}

/** A judgment waiting for the user's yes. `ext` marks a suggestion that lives in the parent (the Copilot's). */
type Draft = Judgment & { ext?: boolean }
const plain = ({ ext: _ext, ...j }: Draft): Judgment => j

const UNSET = 'unset'
const CUSTOM = 'custom'

/** Saaty scale control for one pair: A over B on one side, B over A on the other. */
function StepSelect({
  a,
  b,
  value,
  unsetLabel,
  onPick,
  disabled,
}: {
  a: string
  b: string
  value: number | undefined
  unsetLabel: string
  onPick: (value: number | undefined) => void
  disabled?: boolean
}) {
  const step = value === undefined ? undefined : toStep(value)
  const exact = value !== undefined && step !== undefined && Math.abs(fromStep(step) - value) < 1e-6
  const current = value === undefined ? UNSET : exact ? String(step) : CUSTOM
  const steps = [9, 8, 7, 6, 5, 4, 3, 2, 1, -2, -3, -4, -5, -6, -7, -8, -9]
  return (
    <Select
      aria-label={`${a} versus ${b}`}
      disabled={disabled}
      value={current}
      onChange={(e) => {
        const v = e.target.value
        if (v === UNSET) onPick(undefined)
        else if (v !== CUSTOM) onPick(fromStep(Number(v)))
      }}
    >
      <option value={UNSET}>{unsetLabel}</option>
      {current === CUSTOM && value !== undefined && <option value={CUSTOM}>custom {value.toFixed(2)}</option>}
      {steps.map((s) => (
        <option key={s} value={s}>
          {s === 1 ? 'Equal (1)' : s > 0 ? `${a} over ${b}: ${s} (${SHORT[s]})` : `${b} over ${a}: ${-s} (${SHORT[-s]})`}
        </option>
      ))}
    </Select>
  )
}

export function PairwiseEditor({
  scenario,
  scope,
  items,
  trace,
  measured,
  aiEnabled,
  note,
  scopeLabel = 'these pairs',
  suggestions,
  onSuggestions,
  onAsk,
}: {
  scenario: Scenario
  scope: string
  items: { id: string; label: string }[]
  trace?: AhpTrace
  /** Measured criterion: cells start from the data and a judgment overrides one. */
  measured?: boolean
  aiEnabled: boolean
  note?: string
  /** Name of this group, used when asking the Copilot. */
  scopeLabel?: string
  /** Values the Copilot recommends, for any scope. Drafts until the user accepts, edits or rejects each. */
  suggestions?: Judgment[]
  onSuggestions?: (next: Judgment[]) => void
  /** Ask the Copilot (in the chat next to the wizard) to recommend values for this group. */
  onAsk?: (text: string) => void
}) {
  const qc = useQueryClient()
  const key = ['dss', 'scenario', scenario.id]
  const setJs = (js: Judgment[]) => qc.setQueryData<Scenario>(key, (old) => (old ? { ...old, judgments: js } : old))
  const save = useMutation({ mutationFn: (js: Judgment[]) => dss.putJudgments(scenario.id, js), onSuccess: setJs })
  const reset = useMutation({
    mutationFn: ({ i, j }: { i: string; j: string }) => dss.deleteJudgment(scenario.id, scope, i, j),
    onSuccess: (_r, { i, j }) =>
      setJs(scenario.judgments.filter((x) => !(x.scope === scope && ((x.i === i && x.j === j) || (x.i === j && x.j === i))))),
  })
  const [local, setLocal] = useState<Draft[]>([])
  const draw = useMutation({
    mutationFn: () => dss.aiJudge(scenario.id, scope),
    onSuccess: (r) => setLocal(r.judgments),
  })
  // drafts are the Copilot's suggestions for this group followed by the AI button's; the first ones live with the parent
  const drafts: Draft[] = [...(suggestions ?? []).filter((x) => x.scope === scope).map((x) => ({ ...x, ext: true })), ...local]
  const setDrafts = (next: Draft[]) => {
    setLocal(next.filter((d) => !d.ext))
    onSuggestions?.([...(suggestions ?? []).filter((x) => x.scope !== scope), ...next.filter((d) => d.ext).map(plain)])
  }

  const js = scenario.judgments
  const n = items.length
  const pairs: [number, number][] = []
  for (let i = 0; i < n; i++) for (let j = i + 1; j < n; j++) pairs.push([i, j])
  const judged = pairs.filter(([i, j]) => findJudgment(js, scope, items[i].id, items[j].id)).length

  const matrix: number[][] = trace && trace.matrix.length === n ? trace.matrix : items.map((a, i) => items.map((b, j) => (i === j ? 1 : (valueOf(js, scope, a.id, b.id) ?? 1))))
  const marks: Record<string, 'warn' | 'info'> = {}
  if (measured || trace) {
    for (const [i, j] of pairs) {
      if (findJudgment(js, scope, items[i].id, items[j].id)) {
        marks[`${i},${j}`] = 'info'
        marks[`${j},${i}`] = 'info'
      }
    }
  }
  if (trace?.worst && !trace.consistent) {
    marks[`${trace.worst.i},${trace.worst.j}`] = 'warn'
    marks[`${trace.worst.j},${trace.worst.i}`] = 'warn'
  }

  const put = (i: number, j: number, value: number, noteText?: string | null) =>
    save.mutate([{ scope, i: items[i].id, j: items[j].id, value, source: 'manual', note: noteText ?? findJudgment(js, scope, items[i].id, items[j].id)?.note ?? null }])

  const worst = trace?.worst
  const applyWorst = () => {
    if (!worst) return
    const s = worst.suggested
    const v = s >= 1 ? Math.round(s) : 1 / Math.round(1 / s)
    put(worst.i, worst.j, Math.min(9, Math.max(1 / 9, v)))
  }

  if (n < 2) return <p className="text-muted-foreground text-sm">Needs at least two items to compare.</p>

  return (
    <div className="@container space-y-4">
      {note && <p className="text-muted-foreground text-sm">{note}</p>}
      <div className="flex flex-wrap items-center gap-2 text-sm">
        <Badge variant="outline">
          {judged} of {pairs.length} pairs judged
        </Badge>
        {trace && (
          <Badge variant={trace.consistent ? 'secondary' : 'destructive'} title={`lambda_max ${trace.lambda_max}, CI ${trace.ci}, RI ${trace.ri}`}>
            CR {trace.cr.toFixed(3)} {trace.consistent ? 'consistent' : 'inconsistent (limit 0.100)'}
          </Badge>
        )}
        {!trace && <span className="text-muted-foreground text-xs">Consistency appears once the decision can be evaluated.</span>}
        {aiEnabled && (
          <Button size="xs" variant="outline" disabled={draw.isPending} onClick={() => draw.mutate()}>
            <IconSparkles /> {draw.isPending ? 'Thinking…' : 'AI suggest judgments'}
          </Button>
        )}
        {onAsk && (
          <Button size="xs" variant="outline" onClick={() => onAsk(`Recommend pairwise values for "${scopeLabel}" and tell me why. I will accept or change them.`)}>
            <IconSparkles /> Ask Copilot to recommend
          </Button>
        )}
        {(save.error || reset.error || draw.error) && <span className="text-destructive text-xs">{(save.error ?? reset.error ?? draw.error)?.message}</span>}
      </div>

      {worst && trace && !trace.consistent && (
        <div className="rounded-lg border border-amber-500/50 bg-amber-500/10 p-3 text-sm">
          The least consistent pair is <b>{items[worst.i].label}</b> vs <b>{items[worst.j].label}</b>: you said <Num v={worst.given} />, the rest of your judgments imply about <Num v={worst.suggested} />.{' '}
          <Button size="xs" variant="outline" disabled={save.isPending} onClick={applyWorst}>
            Apply nearest scale value
          </Button>
        </div>
      )}

      {drafts.length > 0 && (
        <div className="space-y-2 rounded-lg border border-dashed p-3">
          <div className="flex items-center justify-between gap-2">
            <h4 className="text-sm font-semibold">Suggested judgments (not saved)</h4>
            <div className="flex gap-1">
              <Button
                size="xs"
                onClick={() => {
                  save.mutate(drafts.map(plain))
                  setDrafts([])
                }}
              >
                <IconCheck /> Accept all
              </Button>
              <Button size="xs" variant="ghost" onClick={() => setDrafts([])}>
                Discard
              </Button>
            </div>
          </div>
          {drafts.map((d, k) => {
            const a = items.find((x) => x.id === d.i)?.label ?? d.i
            const b = items.find((x) => x.id === d.j)?.label ?? d.j
            return (
              <div key={`${d.i}-${d.j}-${k}`} className="grid items-center gap-2 text-sm @xl:grid-cols-[1fr_1fr_auto]">
                <div>
                  <div className="font-medium">
                    {a} vs {b}
                  </div>
                  {d.note && <div className="text-muted-foreground text-xs">{d.note}</div>}
                </div>
                <StepSelect a={a} b={b} value={d.value} unsetLabel="-" onPick={(v) => v !== undefined && setDrafts(drafts.map((x, y) => (y === k ? { ...x, value: v, source: 'manual' as const } : x)))} />
                <div className="flex gap-1">
                  <Button
                    size="icon-sm"
                    variant="outline"
                    aria-label="Accept"
                    onClick={() => {
                      save.mutate([plain(d)])
                      setDrafts(drafts.filter((_, y) => y !== k))
                    }}
                  >
                    <IconCheck />
                  </Button>
                  <Button size="icon-sm" variant="ghost" aria-label="Reject" onClick={() => setDrafts(drafts.filter((_, y) => y !== k))}>
                    <IconX />
                  </Button>
                </div>
              </div>
            )
          })}
        </div>
      )}

      <div className="space-y-2">
        {pairs.map(([i, j]) => {
          const a = items[i]
          const b = items[j]
          const cur = findJudgment(js, scope, a.id, b.id)
          const value = valueOf(js, scope, a.id, b.id)
          const derived = measured ? matrix[i][j] : undefined
          return (
            <div key={`${a.id}-${b.id}`} className={cn('grid items-start gap-2 rounded-lg border p-2 @2xl:grid-cols-[minmax(0,1fr)_minmax(0,1.2fr)_minmax(0,1fr)_auto]', marks[`${i},${j}`] === 'warn' && 'border-amber-500')}>
              <div className="text-sm">
                <div className="font-medium">
                  {a.label} <span className="text-muted-foreground">vs</span> {b.label}
                </div>
                <div className="text-muted-foreground text-xs">
                  {value !== undefined ? sentence(a.label, b.label, value) : measured ? `derived from the data (${derived?.toFixed(2)})` : 'not judged, counts as equal'}
                </div>
              </div>
              <StepSelect
                a={a.label}
                b={b.label}
                value={value}
                unsetLabel={measured ? `Derived from data (${derived?.toFixed(2)})` : 'Not judged (equal)'}
                disabled={save.isPending || reset.isPending}
                onPick={(v) => (v === undefined ? reset.mutate({ i: a.id, j: b.id }) : put(i, j, v))}
              />
              {cur ? (
                <Input
                  aria-label={`Note for ${a.label} versus ${b.label}`}
                  placeholder="Why? (optional)"
                  defaultValue={cur.note ?? ''}
                  key={`${cur.note ?? ''}-${cur.value}`}
                  onBlur={(e) => e.target.value !== (cur.note ?? '') && put(i, j, value ?? 1, e.target.value)}
                />
              ) : (
                <span />
              )}
              <div className="flex items-center gap-1">
                {cur && <Badge variant={cur.source === 'ai' ? 'default' : 'secondary'}>{cur.source}</Badge>}
                {cur && (
                  <Button size="xs" variant="ghost" onClick={() => reset.mutate({ i: a.id, j: b.id })}>
                    {measured ? 'Reset to data' : 'Clear'}
                  </Button>
                )}
              </div>
            </div>
          )
        })}
      </div>

      <details>
        <summary className="text-primary cursor-pointer text-sm">Matrix view</summary>
        <div className="pt-2">
          <MatrixTable rows={items.map((x) => x.label)} cols={items.map((x) => x.label)} data={matrix} marks={marks} extra={trace ? [{ head: 'Priority', values: trace.weights }] : undefined} />
          <p className="text-muted-foreground pt-1 text-xs">Blue: a stakeholder judgment. Amber: the least consistent pair.</p>
        </div>
      </details>
    </div>
  )
}
