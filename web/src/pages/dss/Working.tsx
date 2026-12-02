// "Show the working": renders the traces returned by the engine. Nothing is recomputed here;
// the only arithmetic is writing the engine's numbers into the formulas.
import { Badge } from '@/components/ui/badge'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { f4, type AhpTrace, type DssResult, type DssSpec, type RankingTrace, type WeightingTrace } from '@/lib/dss'
import { cn } from '@/lib/utils'
import { Formula, MatrixTable, Num, Section, VectorTable } from './ui'

const METHOD_NAME = { eigenvector: 'principal eigenvector (power iteration)', normalized_mean: 'row average of the normalised matrix', geometric: 'geometric mean of rows' }

export function AhpWorking({ t, what }: { t: AhpTrace; what: string }) {
  const n = t.labels.length
  const marks: Record<string, 'warn'> = {}
  if (t.worst && !t.consistent) {
    marks[`${t.worst.i},${t.worst.j}`] = 'warn'
    marks[`${t.worst.j},${t.worst.i}`] = 'warn'
  }
  return (
    <div className="space-y-4">
      <Section title={`1. Judgment matrix A for ${what}`} hint="A[i][j] says how much more important row i is than column j. The lower triangle is the reciprocal of the upper one.">
        <MatrixTable rows={t.labels} cols={t.labels} data={t.matrix} marks={marks} />
      </Section>
      <Section title="2. Column sums" hint="Each column of A is added up.">
        <VectorTable heads={t.labels} rows={[{ label: 'Sum', values: t.col_sums }]} />
      </Section>
      <Section title="3. Normalised matrix" hint="Every cell is divided by its column sum, so each column adds to 1. The row average is the first estimate of the priority.">
        <MatrixTable rows={t.labels} cols={t.labels} data={t.normalized} extra={[{ head: 'Row average', values: t.priority_normalized_mean }]} />
      </Section>
      <Section title="4. Priority vector" hint={`Used below: ${METHOD_NAME[t.method]}.`}>
        <VectorTable
          heads={t.labels}
          rows={[
            { label: `Eigenvector (${t.power_iterations} iterations)`, values: t.priority_eigenvector, bold: t.method === 'eigenvector' },
            { label: 'Row average', values: t.priority_normalized_mean, bold: t.method === 'normalized_mean' },
            { label: 'Geometric mean', values: t.priority_geometric, bold: t.method === 'geometric' },
          ]}
        />
      </Section>
      <Section title="5. Consistency check" hint="If A were perfectly consistent, A x w would equal lambda x w. The gap measures how much the judgments contradict each other.">
        <VectorTable
          heads={t.labels}
          rows={[
            { label: 'w', values: t.weights },
            { label: 'A x w', values: t.aw },
            { label: '(A x w) / w', values: t.ratios },
          ]}
        />
        <div className="mt-2 space-y-1.5">
          <Formula>
            lambda_max = average of (A x w) / w = <Num v={t.lambda_max} />
          </Formula>
          <Formula>
            CI = (lambda_max - n) / (n - 1) = ({f4(t.lambda_max)} - {n}) / ({n} - 1) = <Num v={t.ci} />
          </Formula>
          <Formula>
            RI (random index for n = {n}) = {t.ri}
          </Formula>
          <Formula>
            CR = CI / RI = {n > 2 ? `${f4(t.ci)} / ${t.ri} = ` : 'n is 2 or less, always consistent: '}
            <Num v={t.cr} /> {t.consistent ? '<= 0.10: acceptable' : '> 0.10: too inconsistent'}
          </Formula>
          <Badge variant={t.consistent ? 'secondary' : 'destructive'}>{t.consistent ? 'Consistent' : 'Inconsistent'}</Badge>
          {t.worst && !t.consistent && (
            <p className="text-sm">
              Most inconsistent pair: <b>{t.labels[t.worst.i]}</b> vs <b>{t.labels[t.worst.j]}</b>. Given <Num v={t.worst.given} />, the other judgments imply about{' '}
              <Num v={t.worst.suggested} />.
            </p>
          )}
        </div>
      </Section>
    </div>
  )
}

/** Criteria as a tree: the weighting of each group of siblings on its own, then each leaf's weight as the product along its path. */
function TreeWorking({ t, spec }: { t: Extract<WeightingTrace, { kind: 'tree' }>; spec: DssSpec }) {
  const label = (id: string) => spec.criteria.find((c) => c.id === id)?.label ?? id
  const how = { ahp: 'pairwise judgments (AHP)', direct: 'typed-in weights, normalised within the group', rank: 'ranks within the group' }[t.method]
  return (
    <div className="space-y-6">
      <p className="text-muted-foreground text-sm">
        Every group of sibling criteria is weighted on its own by {how}. A leaf criterion&apos;s overall weight is the product of the local weights along its path from the top.
      </p>
      {t.levels.map((l, k) => {
        const name = l.parent === null ? 'Top-level criteria' : `Sub-criteria of ${label(l.parent)}`
        return (
          <section key={l.scope} className="space-y-3 rounded-lg border p-3">
            <div className="flex flex-wrap items-center gap-2">
              <h3 className="font-semibold">
                Level {k + 1}: {name}
              </h3>
              {l.ahp ? (
                <Badge variant={l.ahp.consistent ? 'secondary' : 'destructive'}>
                  CR <Num v={l.ahp.cr} /> {l.ahp.consistent ? 'consistent' : 'inconsistent'}
                </Badge>
              ) : (
                <Badge variant="outline">{t.method}</Badge>
              )}
              {l.ahp && (
                <span className="text-muted-foreground text-xs">
                  {l.judged_pairs} of {l.total_pairs} pairs judged
                </span>
              )}
            </div>
            {l.ahp ? (
              <AhpWorking t={l.ahp} what={name.toLowerCase()} />
            ) : (
              <VectorTable heads={l.labels} rows={[{ label: 'Local weight (within the group)', values: l.local_weights, bold: true }]} />
            )}
            {l.ids.length === 1 && <p className="text-xs text-amber-600">Only one sub-criterion here, so it carries the whole weight of its parent.</p>}
          </section>
        )
      })}
      <Section title="Overall weight of each leaf criterion" hint="overall weight = product of the local weights on the path from the top to the leaf. The leaves add up to 1.">
        <Table className="text-xs">
          <TableHeader>
            <TableRow>
              <TableHead>Leaf criterion</TableHead>
              <TableHead>Path</TableHead>
              <TableHead>Calculation</TableHead>
              <TableHead className="text-right">Overall weight</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {t.leaves.map((leaf) => (
              <TableRow key={leaf.id}>
                <TableCell className="font-medium">{label(leaf.id)}</TableCell>
                <TableCell>{leaf.path.map(label).join(' > ')}</TableCell>
                <TableCell className="font-mono">
                  {leaf.factors.map(f4).join(' x ')} = {f4(leaf.weight)}
                </TableCell>
                <TableCell className="text-right font-semibold">
                  <Num v={leaf.weight} />
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </Section>
    </div>
  )
}

function WeightingWorking({ t, spec, names }: { t: WeightingTrace; spec: DssSpec; names: string[] }) {
  switch (t.kind) {
    case 'ahp':
      return <AhpWorking t={t} what="the criteria" />
    case 'tree':
      return <TreeWorking t={t} spec={spec} />
    case 'direct':
      return (
        <Section title="Direct weights" hint="Typed-in numbers divided by their total.">
          <VectorTable heads={names} rows={[{ label: 'Typed in', values: t.raw }, { label: `Weight (raw / ${f4(t.total)})`, values: t.weights, bold: true }]} />
        </Section>
      )
    case 'rank':
      return (
        <Section
          title={`Rank-based weights (${t.scheme})`}
          hint={{ roc: 'Rank order centroid: w_k = (1/n) x sum of 1/i for i = k..n.', sum: 'Rank sum: w_k = (n + 1 - k) / total.', reciprocal: 'Rank reciprocal: w_k = (1/k) / total.' }[t.scheme]}
        >
          <VectorTable heads={names} rows={[{ label: 'Rank (1 = most important)', values: t.ranks }, { label: 'Raw', values: t.raw }, { label: `Weight (raw / ${f4(t.total)})`, values: t.weights, bold: true }]} />
        </Section>
      )
    case 'entropy':
      return (
        <div className="space-y-4">
          {t.degenerate && <p className="text-sm text-amber-600">No criterion varies, so equal weights were used.</p>}
          <Section title="1. Proportions" hint="p_ij = x_ij / sum of the column. Negative columns are shifted up first.">
            <MatrixTable rows={spec.alternatives.map((a) => a.label)} cols={names} data={t.proportions} />
          </Section>
          <Section title="2. Entropy, divergence, weight" hint="e_j = -(1/ln m) x sum p ln p. A criterion that varies a lot has low entropy, so d_j = 1 - e_j is high and it gets more weight.">
            <VectorTable
              heads={names}
              rows={[{ label: 'Shift', values: t.shift }, { label: 'e_j', values: t.entropy }, { label: 'd_j = 1 - e_j', values: t.divergence }, { label: 'w_j = d_j / sum d', values: t.weights, bold: true }]}
            />
          </Section>
        </div>
      )
    case 'critic':
      return (
        <div className="space-y-4">
          {t.degenerate && <p className="text-sm text-amber-600">No criterion varies, so equal weights were used.</p>}
          <Section title="1. Min-max normalised data" hint="Oriented so that higher is always better.">
            <MatrixTable rows={spec.alternatives.map((a) => a.label)} cols={names} data={t.normalized} />
          </Section>
          <Section title="2. Correlation between criteria">
            <MatrixTable rows={names} cols={names} data={t.correlation} />
          </Section>
          <Section title="3. Information and weight" hint="Conflict = sum of (1 - correlation). Information C_j = std_j x conflict_j. Spread and independence both raise the weight.">
            <VectorTable heads={names} rows={[{ label: 'std dev', values: t.std_dev }, { label: 'conflict', values: t.conflict }, { label: 'C_j', values: t.information }, { label: 'w_j', values: t.weights, bold: true }]} />
          </Section>
        </div>
      )
    case 'hybrid':
      return (
        <div className="space-y-4">
          <Section title="Blend" hint={`w = alpha x subjective + (1 - alpha) x objective, alpha = ${f4(t.blend.alpha)}`}>
            <VectorTable
              heads={names}
              rows={[{ label: 'Subjective', values: t.blend.subjective }, { label: 'Objective', values: t.blend.objective }, { label: 'Blended weight', values: t.blend.weights, bold: true }]}
            />
          </Section>
          <h3 className="text-sm font-semibold">Subjective part</h3>
          <WeightingWorking t={t.subjective} spec={spec} names={names} />
          <h3 className="text-sm font-semibold">Objective part</h3>
          <WeightingWorking t={t.objective} spec={spec} names={names} />
        </div>
      )
  }
}

function RankingWorking({ t, spec, weights, crits }: { t: RankingTrace; spec: DssSpec; weights: number[]; crits: string[] }) {
  const alts = spec.alternatives.map((a) => a.label)
  const wRow = { label: 'Weight', values: weights, bold: true }
  switch (t.kind) {
    case 'ahp_synthesis':
      return (
        <div className="space-y-4">
          <Section title="Local priorities" hint="How each alternative scores under each criterion (the priority vectors of the per-criterion matrices).">
            <MatrixTable rows={alts} cols={crits} data={t.local} />
          </Section>
          <Section title="Weighted contributions" hint="contribution = criterion weight x local priority. The score is the row sum.">
            <VectorTable heads={crits} rows={[wRow]} />
            <MatrixTable rows={alts} cols={crits} data={t.contributions} extra={[{ head: 'Score', values: t.scores }]} />
          </Section>
        </div>
      )
    case 'saw':
      return (
        <div className="space-y-4">
          <Section title="Normalised values" hint="Benefit: x / max. Cost: min / x.">
            <MatrixTable rows={alts} cols={crits} data={t.normalized} />
          </Section>
          <Section title="Weighted contributions" hint="contribution = weight x normalised value. The score is the row sum.">
            <VectorTable heads={crits} rows={[wRow]} />
            <MatrixTable rows={alts} cols={crits} data={t.contributions} extra={[{ head: 'Score', values: t.scores }]} />
          </Section>
        </div>
      )
    case 'topsis':
      return (
        <div className="space-y-4">
          <Section title="1. Vector normalisation" hint="r_ij = x_ij / sqrt(sum of x_ij squared in the column).">
            <VectorTable heads={crits} rows={[{ label: 'Column norm', values: t.norms }]} />
            <MatrixTable rows={alts} cols={crits} data={t.normalized} />
          </Section>
          <Section title="2. Weighted matrix" hint="v_ij = weight x r_ij.">
            <VectorTable heads={crits} rows={[wRow]} />
            <MatrixTable rows={alts} cols={crits} data={t.weighted} />
          </Section>
          <Section title="3. Ideal and anti-ideal point" hint="Best and worst weighted value per criterion, with cost criteria reversed.">
            <VectorTable heads={crits} rows={[{ label: 'Ideal', values: t.ideal }, { label: 'Anti-ideal', values: t.anti_ideal }]} />
          </Section>
          <Section title="4. Distances and closeness" hint="closeness = d- / (d+ + d-). Higher is better.">
            <VectorTable heads={alts} rows={[{ label: 'd+ (to ideal)', values: t.dist_ideal }, { label: 'd- (to anti-ideal)', values: t.dist_anti }, { label: 'Closeness', values: t.closeness, bold: true }]} />
          </Section>
        </div>
      )
  }
}

const BASIS = {
  ratio: 'Derived from the measured values: a_ij = value_i / value_j (inverted for cost criteria), limited to 1/9..9.',
  rescaled: 'Derived from the measured values after rescaling them to 1..9 (some values are zero or negative, so plain ratios are not possible).',
  judgments: 'Built only from stakeholder judgments. Pairs that were not judged count as equal (1).',
}

export function Working({ result, spec }: { result: DssResult; spec: DssSpec }) {
  const alts = spec.alternatives.map((a) => a.label)
  const label = (id: string) => spec.alternatives.find((a) => a.id === id)?.label ?? id
  const crit = (id: string) => spec.criteria.find((c) => c.id === id)?.label ?? id
  // the criteria that score the alternatives; the columns of every weight and ranking table
  const leafNames = result.criteria.map((c) => c.label)
  const nested = result.hierarchy.some((n) => n.depth > 0 || !n.is_leaf)
  return (
    <Card>
      <CardHeader>
        <CardTitle>Show the working</CardTitle>
        <CardDescription>Every number the engine used. Numbers show 4 decimals; hover for the full value.</CardDescription>
      </CardHeader>
      <CardContent>
        <Tabs defaultValue="weights">
          <TabsList className="h-auto flex-wrap">
            <TabsTrigger value="weights">Weights</TabsTrigger>
            <TabsTrigger value="local">Alternatives per criterion</TabsTrigger>
            <TabsTrigger value="ranking">Ranking</TabsTrigger>
            <TabsTrigger value="sensitivity">Sensitivity</TabsTrigger>
            <TabsTrigger value="compare">Compare methods</TabsTrigger>
            <TabsTrigger value="warnings">Warnings ({result.warnings.length})</TabsTrigger>
          </TabsList>

          <TabsContent value="weights" className="space-y-3 pt-3">
            {nested ? (
              <div className="space-y-2">
                <p className="text-sm">
                  Weighting method: <b>{result.weighting.kind === 'tree' ? `${result.weighting.method} down a criteria tree` : result.weighting.kind}</b>. Weight among siblings and overall weight of every criterion:
                </p>
                <div className="overflow-x-auto">
                  <Table className="text-xs">
                    <TableHeader>
                      <TableRow>
                        <TableHead>Criterion</TableHead>
                        <TableHead className="text-right">Among its siblings</TableHead>
                        <TableHead className="text-right">Overall</TableHead>
                      </TableRow>
                    </TableHeader>
                    <TableBody>
                      {result.hierarchy.map((n) => (
                        <TableRow key={n.id}>
                          <TableCell className={cn(n.is_leaf ? '' : 'font-semibold')} style={{ paddingLeft: 8 + n.depth * 20 }}>
                            {n.depth > 0 && <span aria-hidden className="text-muted-foreground">{'↳ '}</span>}
                            {n.label}
                            {!n.is_leaf && <span className="text-muted-foreground font-normal"> (group)</span>}
                          </TableCell>
                          <TableCell className="text-right">
                            <Num v={n.local_weight} /> <span className="text-muted-foreground">({(n.local_weight * 100).toFixed(1)}%)</span>
                          </TableCell>
                          <TableCell className={cn('text-right', n.is_leaf && 'font-semibold')}>
                            <Num v={n.global_weight} /> <span className="text-muted-foreground">({(n.global_weight * 100).toFixed(1)}%)</span>
                          </TableCell>
                        </TableRow>
                      ))}
                    </TableBody>
                  </Table>
                </div>
              </div>
            ) : (
              <p className="text-sm">
                Weighting method: <b>{result.weighting.kind}</b>. Final weights:{' '}
                {result.criteria.map((c) => (
                  <span key={c.id} className="mr-3 whitespace-nowrap">
                    {c.label} <Num v={c.weight} />
                  </span>
                ))}
              </p>
            )}
            <WeightingWorking t={result.weighting} spec={spec} names={leafNames} />
          </TabsContent>

          <TabsContent value="local" className="space-y-6 pt-3">
            {result.local.map((l) => (
              <div key={l.criterion} className="space-y-2 rounded-lg border p-3">
                <div className="flex flex-wrap items-center gap-2">
                  <h3 className="font-semibold">{crit(l.criterion)}</h3>
                  <Badge variant="outline">{l.basis}</Badge>
                  <span className="text-muted-foreground text-xs">
                    {l.judged_pairs} of {l.total_pairs} pairs judged
                    {l.overridden.length > 0 && `, ${l.overridden.length} derived cell(s) overridden (blue)`}
                  </span>
                </div>
                <p className="text-muted-foreground text-xs">{BASIS[l.basis]}</p>
                <AhpOverridden l={l} />
              </div>
            ))}
          </TabsContent>

          <TabsContent value="ranking" className="space-y-3 pt-3">
            <p className="text-sm">
              Ranking method: <b>{result.ranking_method}</b>
            </p>
            <RankingWorking t={result.ranking_trace} spec={spec} weights={result.criteria.map((c) => c.weight)} crits={result.criteria.map((c) => c.label)} />
          </TabsContent>

          <TabsContent value="sensitivity" className="space-y-3 pt-3">
            <p className="text-sm">
              Each weight is moved by {Math.round(result.sensitivity.delta * 100)}% down and up while the others are rescaled to keep the total at 1. Gap between first and second place: <Num v={result.sensitivity.margin} />.{' '}
              <Badge variant={result.sensitivity.stable ? 'secondary' : 'destructive'}>{result.sensitivity.stable ? 'Winner is stable' : 'Winner can change'}</Badge>
            </p>
            <div className="overflow-x-auto">
              <Table className="text-xs">
                <TableHeader>
                  <TableRow>
                    <TableHead>Criterion</TableHead>
                    <TableHead>Weight down: winner</TableHead>
                    <TableHead>Weight up: winner</TableHead>
                    <TableHead>Smallest change that flips the winner</TableHead>
                    {alts.map((a) => (
                      <TableHead key={a} className="text-right">
                        Rank of {a} (down / up)
                      </TableHead>
                    ))}
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {result.sensitivity.rows.map((r) => (
                    <TableRow key={r.criterion}>
                      <TableCell className="font-medium">{crit(r.criterion)}</TableCell>
                      <TableCell className={cn(r.low.winner !== result.ranking[0].id && 'text-destructive')}>
                        {label(r.low.winner)} (w=<Num v={r.low.weight} />)
                      </TableCell>
                      <TableCell className={cn(r.high.winner !== result.ranking[0].id && 'text-destructive')}>
                        {label(r.high.winner)} (w=<Num v={r.high.weight} />)
                      </TableCell>
                      <TableCell>{r.flip_at_pct === null ? 'none within 100%' : `${r.flip_at_pct}% ${r.flip_direction}`}</TableCell>
                      {alts.map((a, i) => (
                        <TableCell key={a} className="text-right tabular-nums">
                          {r.low.ranks[i]} / {r.high.ranks[i]}
                        </TableCell>
                      ))}
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </div>
          </TabsContent>

          <TabsContent value="compare" className="space-y-4 pt-3">
            <Section title="Weights by method" hint="'chosen' is what this run used. Entropy and CRITIC read only the data; equal gives every criterion the same weight.">
              <Table className="text-xs">
                <TableHeader>
                  <TableRow>
                    <TableHead>Method</TableHead>
                    {result.criteria.map((c) => (
                      <TableHead key={c.id} className="text-right">
                        {c.label}
                      </TableHead>
                    ))}
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {result.comparison.weights.map((w) => (
                    <TableRow key={w.method}>
                      <TableCell className={cn('font-medium', w.method === 'chosen' && 'text-primary')}>{w.method}</TableCell>
                      {w.weights ? (
                        w.weights.map((v, i) => (
                          <TableCell key={i} className="text-right">
                            <Num v={v} />
                          </TableCell>
                        ))
                      ) : (
                        <TableCell colSpan={result.criteria.length} className="text-muted-foreground">
                          {w.error}
                        </TableCell>
                      )}
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </Section>
            <Section title="Rank of each alternative by ranking method" hint="Same weights, different ranking method. Agreement between methods makes the result more trustworthy.">
              <Table className="text-xs">
                <TableHeader>
                  <TableRow>
                    <TableHead>Method</TableHead>
                    {alts.map((a) => (
                      <TableHead key={a} className="text-right">
                        {a}
                      </TableHead>
                    ))}
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {result.comparison.ranking.map((r) => (
                    <TableRow key={r.method}>
                      <TableCell className={cn('font-medium', r.method === result.ranking_method && 'text-primary')}>{r.method}</TableCell>
                      {r.ranks && r.scores ? (
                        r.ranks.map((k, i) => (
                          <TableCell key={i} className="text-right">
                            <b>{k}</b> <span className="text-muted-foreground">(<Num v={r.scores![i]} />)</span>
                          </TableCell>
                        ))
                      ) : (
                        <TableCell colSpan={alts.length} className="text-muted-foreground">
                          {r.error}
                        </TableCell>
                      )}
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </Section>
          </TabsContent>

          <TabsContent value="warnings" className="pt-3">
            {result.warnings.length === 0 ? (
              <p className="text-muted-foreground text-sm">No warnings.</p>
            ) : (
              <ul className="list-disc space-y-1 pl-5 text-sm">
                {result.warnings.map((w, i) => (
                  <li key={i}>{w}</li>
                ))}
              </ul>
            )}
          </TabsContent>
        </Tabs>
      </CardContent>
    </Card>
  )
}

function AhpOverridden({ l }: { l: DssResult['local'][number] }) {
  const t = l.ahp
  const marks: Record<string, 'warn' | 'info'> = {}
  for (const [i, j] of l.overridden) {
    marks[`${i},${j}`] = 'info'
    marks[`${j},${i}`] = 'info'
  }
  if (t.worst && !t.consistent) {
    marks[`${t.worst.i},${t.worst.j}`] = 'warn'
    marks[`${t.worst.j},${t.worst.i}`] = 'warn'
  }
  return (
    <div className="space-y-3">
      <MatrixTable rows={t.labels} cols={t.labels} data={t.matrix} marks={marks} extra={[{ head: 'Priority', values: t.weights }]} />
      <p className="text-xs">
        lambda_max <Num v={t.lambda_max} /> / CI <Num v={t.ci} /> / CR <Num v={t.cr} /> {t.consistent ? '(consistent)' : '(inconsistent)'}
      </p>
      <details className="text-sm">
        <summary className="text-primary cursor-pointer text-xs">Full AHP working for this matrix</summary>
        <div className="pt-2">
          <AhpWorking t={t} what="these alternatives" />
        </div>
      </details>
    </div>
  )
}
