import { IconPlayerPlay, IconSparkles, IconStar, IconStarFilled } from '@tabler/icons-react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { Bar, BarChart, CartesianGrid, XAxis, YAxis } from 'recharts'
import { Markdown } from '@/components/chat/Markdown'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { ChartContainer, ChartLegend, ChartLegendContent, ChartTooltip, ChartTooltipContent, type ChartConfig } from '@/components/ui/chart'
import { Input } from '@/components/ui/input'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { descendantIds, dss, isGroup, leaves, treeOrder, type Criterion, type Run } from '@/lib/dss'
import { Num } from './ui'
import { Working } from './Working'

export function ResultsStep({ scenarioId, aiEnabled, beforeRun, dirty, labels, criteria }: { scenarioId: number; aiEnabled: boolean; labels: Record<string, string>; criteria: Criterion[]; beforeRun: () => Promise<void>; dirty: boolean }) {
  const qc = useQueryClient()
  const runs = useQuery({ queryKey: ['dss', 'runs', scenarioId], queryFn: () => dss.runs(scenarioId) })
  const [selected, setSelected] = useState<number | null>(null)
  const [label, setLabel] = useState('')
  // leaf ids the user unticked; criteria added later start ticked
  const leafIds = leaves(criteria).map((c) => c.id)
  const [off, setOff] = useState<string[]>([])
  const chosen = leafIds.filter((id) => !off.includes(id))
  const current = selected ?? runs.data?.[0]?.id ?? null
  const run = useQuery({ queryKey: ['dss', 'run', current], queryFn: () => dss.getRun(current!), enabled: current !== null })

  const start = useMutation({
    mutationFn: async () => {
      await beforeRun()
      return dss.run(scenarioId, label.trim(), chosen.length === leafIds.length ? undefined : chosen)
    },
    onSuccess: (r) => {
      setLabel('')
      setSelected(r.id)
      qc.setQueryData(['dss', 'run', r.id], r)
      qc.invalidateQueries({ queryKey: ['dss', 'runs', scenarioId] })
      qc.invalidateQueries({ queryKey: ['dss', 'list'] })
    },
  })
  const final = useMutation({
    mutationFn: ({ id, is_final }: { id: number; is_final: boolean }) => dss.markFinal(id, is_final),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ['dss', 'runs', scenarioId] })
      qc.invalidateQueries({ queryKey: ['dss', 'run'] })
      qc.invalidateQueries({ queryKey: ['dss', 'list'] })
    },
  })

  return (
    <div className="space-y-4">
      <Card>
        <CardHeader>
          <CardTitle>Run the decision</CardTitle>
          <CardDescription>Each run is kept with the data values and judgments it used, so an old decision can always be explained.</CardDescription>
        </CardHeader>
        <CardContent className="space-y-3">
          <div className="flex flex-wrap items-center gap-2">
            <Input className="max-w-xs" placeholder="Label (optional), e.g. after workshop" value={label} onChange={(e) => setLabel(e.target.value)} />
            <Button disabled={start.isPending || chosen.length === 0} onClick={() => start.mutate()}>
              <IconPlayerPlay /> {start.isPending ? 'Running…' : 'Run'}
            </Button>
            {dirty && <span className="text-muted-foreground text-xs">Saving your last edit first…</span>}
          </div>
          <CriteriaPicker criteria={criteria} off={off} setOff={setOff} />
          {start.error && <p className="text-destructive text-sm">{start.error.message}</p>}
          {runs.data && runs.data.length > 0 && (
            <div className="overflow-x-auto">
              <Table className="text-sm">
                <TableHeader>
                  <TableRow>
                    <TableHead>Run</TableHead>
                    <TableHead>When</TableHead>
                    <TableHead>Label</TableHead>
                    <TableHead>Winner</TableHead>
                    <TableHead />
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {runs.data.map((r) => (
                    <TableRow key={r.id} data-state={r.id === current ? 'selected' : undefined} className={r.id === current ? 'bg-muted/60' : ''}>
                      <TableCell>
                        <button type="button" className="text-primary underline-offset-2 hover:underline" onClick={() => setSelected(r.id)}>
                          #{r.id}
                        </button>
                      </TableCell>
                      <TableCell>{r.created_at}</TableCell>
                      <TableCell>{r.label ?? ''}</TableCell>
                      <TableCell>
                        {labels[r.winner] ?? r.winner} {r.is_final && <Badge>final</Badge>}
                      </TableCell>
                      <TableCell>
                        <Button size="xs" variant="ghost" disabled={final.isPending} onClick={() => final.mutate({ id: r.id, is_final: !r.is_final })}>
                          {r.is_final ? <IconStarFilled /> : <IconStar />} {r.is_final ? 'Unmark final' : 'Mark final'}
                        </Button>
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </div>
          )}
        </CardContent>
      </Card>

      {run.isLoading && <p className="text-muted-foreground text-sm">Loading run…</p>}
      {run.error && <p className="text-destructive text-sm">{run.error.message}</p>}
      {run.data && <RunView key={run.data.id} run={run.data} aiEnabled={aiEnabled} />}
    </div>
  )
}

function RunView({ run, aiEnabled }: { run: Run; aiEnabled: boolean }) {
  const { result, spec } = run
  const [text, setText] = useState<string | null>(null)
  const explain = useMutation({ mutationFn: () => dss.aiExplain(run.id), onSuccess: (r) => setText(r.text) })
  const winner = result.ranking[0]
  const second = result.ranking[1]
  return (
    <div className="space-y-4">
      <Card>
        <CardHeader>
          <CardTitle>
            Run #{run.id}: {winner.label} ranks first
          </CardTitle>
          <CardDescription>
            {result.ranking_method} ranking, {result.weighting.kind === 'tree' ? `${result.weighting.method} weights down a criteria tree` : `${result.weighting.kind} weights`}.
            {second && <> Lead over {second.label}: <Num v={winner.score - second.score} /> score points.</>}{' '}
            {result.sensitivity.stable ? 'The winner holds when any weight moves by 20%.' : 'The winner changes if a weight moves by 20%, see Sensitivity.'}
          </CardDescription>
        </CardHeader>
        <CardContent className="space-y-4">
          <RankChart run={run} />
          <div className="overflow-x-auto">
            <Table className="text-sm">
              <TableHeader>
                <TableRow>
                  <TableHead>Rank</TableHead>
                  <TableHead>Alternative</TableHead>
                  <TableHead className="text-right">Score</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {result.ranking.map((r) => (
                  <TableRow key={r.id}>
                    <TableCell>{r.rank}</TableCell>
                    <TableCell className="font-medium">{r.label}</TableCell>
                    <TableCell className="text-right">
                      <Num v={r.score} />
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </div>
          {result.warnings.length > 0 && (
            <ul className="list-disc space-y-1 pl-5 text-sm text-amber-700 dark:text-amber-400">
              {result.warnings.map((w, i) => (
                <li key={i}>{w}</li>
              ))}
            </ul>
          )}
          {aiEnabled && (
            <div className="space-y-2">
              <Button size="sm" variant="outline" disabled={explain.isPending} onClick={() => explain.mutate()}>
                <IconSparkles /> {explain.isPending ? 'Writing…' : 'Explain this result'}
              </Button>
              {explain.error && <p className="text-destructive text-sm">{explain.error.message}</p>}
              {text && (
                <div className="bg-muted/40 rounded-lg p-3 text-sm">
                  <Markdown>{text}</Markdown>
                </div>
              )}
            </div>
          )}
        </CardContent>
      </Card>
      <Working result={result} spec={spec} />
    </div>
  )
}

function RankChart({ run }: { run: Run }) {
  const { result } = run
  const hasParts = result.ranking.some((r) => Object.keys(r.contributions).length > 0)
  // contributions are keyed by the leaf criteria that score the alternatives; the legend shows their names
  const keys = hasParts ? result.criteria.map((c) => c.id) : ['score']
  const config: ChartConfig = hasParts
    ? Object.fromEntries(result.criteria.map((c, i) => [c.id, { label: c.label, color: `var(--chart-${(i % 5) + 1})` }]))
    : { score: { label: 'Closeness', color: 'var(--chart-1)' } }
  const data = result.ranking.map((r) => ({ label: r.label, score: r.score, ...r.contributions }))
  return (
    <ChartContainer config={config} className="w-full" style={{ height: Math.max(160, 44 * data.length + 60) }}>
      <BarChart data={data} layout="vertical" margin={{ left: 8 }}>
        <CartesianGrid horizontal={false} />
        <YAxis dataKey="label" type="category" tickLine={false} axisLine={false} width={110} />
        <XAxis type="number" tickLine={false} axisLine={false} />
        <ChartTooltip content={<ChartTooltipContent />} />
        {hasParts && <ChartLegend content={<ChartLegendContent />} />}
        {keys.map((k, i) => (
          <Bar key={k} dataKey={k} stackId="s" fill={`var(--color-${k})`} radius={i === keys.length - 1 ? 4 : 0} />
        ))}
      </BarChart>
    </ChartContainer>
  )
}

/** Checkboxes for the criteria a run calculates on. A group is ticked when every leaf below it is. */
function CriteriaPicker({ criteria, off, setOff }: { criteria: Criterion[]; off: string[]; setOff: (v: string[]) => void }) {
  if (criteria.length < 2) return null
  const below = (c: Criterion) => (isGroup(criteria, c.id) ? descendantIds(criteria, c.id).filter((id) => !isGroup(criteria, id)) : [c.id])
  const toggle = (c: Criterion, on: boolean) => {
    const ids = below(c)
    setOff(on ? off.filter((id) => !ids.includes(id)) : [...new Set([...off, ...ids])])
  }
  const total = leaves(criteria).length
  const left = leaves(criteria).filter((c) => !off.includes(c.id)).length
  return (
    <fieldset className="space-y-1">
      <legend className="text-sm font-medium">
        Criteria to calculate <span className="text-muted-foreground font-normal">({left} of {total})</span>
      </legend>
      <div className="flex flex-wrap gap-x-4 text-xs">
        <button type="button" className="text-primary hover:underline" onClick={() => setOff([])}>Select all</button>
        <button type="button" className="text-primary hover:underline" onClick={() => setOff(leaves(criteria).map((c) => c.id))}>Clear</button>
      </div>
      <div className="space-y-1">
        {treeOrder(criteria).map(({ c, depth }) => {
          const ids = below(c)
          const on = ids.filter((id) => !off.includes(id))
          return (
            <label key={c.id} className="flex items-center gap-2 text-sm" style={{ paddingLeft: depth * 20 }}>
              <input
                type="checkbox"
                checked={on.length === ids.length}
                ref={(el) => {
                  if (el) el.indeterminate = on.length > 0 && on.length < ids.length
                }}
                onChange={(e) => toggle(c, e.target.checked)}
              />
              {c.label}
            </label>
          )
        })}
      </div>
      {left === 0 && <p className="text-destructive text-xs">Select at least one criterion.</p>}
    </fieldset>
  )
}
