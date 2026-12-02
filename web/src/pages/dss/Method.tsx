import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Select } from '@/components/ui/select'
import { isTree, siblingSets, type Criterion, type DssSpec, type PriorityMethod, type RankScheme, type RankingMethod, type WeightingSpec } from '@/lib/dss'

const WEIGHTING: { value: WeightingSpec['method']; label: string; help: string }[] = [
  { value: 'ahp', label: 'AHP pairwise comparison', help: 'You compare the criteria two at a time. The engine turns the comparisons into weights and checks they do not contradict each other.' },
  { value: 'direct', label: 'Direct weights', help: 'You type a weight per criterion. Any scale works, they are normalised to 100%.' },
  { value: 'rank', label: 'Rank-based', help: 'You only order the criteria by importance. A formula (ROC, rank sum, rank reciprocal) turns the order into weights.' },
  { value: 'entropy', label: 'Entropy (from the data)', help: 'Objective. A criterion whose values differ more between alternatives carries more information, so it gets more weight.' },
  { value: 'critic', label: 'CRITIC (from the data)', help: 'Objective. Weight rises with the spread of a criterion and falls when it is correlated with the others.' },
  { value: 'hybrid', label: 'Hybrid (judgment + data)', help: 'Blend a subjective method with an objective one: weight = alpha x subjective + (1 - alpha) x objective.' },
]

const RANKING: { value: RankingMethod; label: string; help: string }[] = [
  { value: 'ahp_synthesis', label: 'AHP synthesis', help: 'Score = sum of criterion weight x local priority of the alternative. Local priorities come from pairwise matrices (derived from the data or judged).' },
  { value: 'topsis', label: 'TOPSIS', help: 'Prefers the alternative closest to the ideal solution and farthest from the worst one.' },
  { value: 'saw', label: 'Weighted sum (SAW)', help: 'Normalises each value to 0..1 and adds them up with the weights.' },
]

const PRIORITY: { value: PriorityMethod; label: string }[] = [
  { value: 'eigenvector', label: 'Principal eigenvector (Saaty)' },
  { value: 'normalized_mean', label: 'Row average of normalised matrix (hand method)' },
  { value: 'geometric', label: 'Geometric mean of rows' },
]

const SCHEMES: { value: RankScheme; label: string }[] = [
  { value: 'roc', label: 'Rank order centroid (ROC)' },
  { value: 'sum', label: 'Rank sum' },
  { value: 'reciprocal', label: 'Rank reciprocal' },
]

export function defaultWeighting(method: WeightingSpec['method'], criteria: Criterion[]): WeightingSpec {
  switch (method) {
    case 'direct':
      return { method, weights: Object.fromEntries(criteria.map((c) => [c.id, 1])) }
    case 'rank':
      // ranks restart inside every group of siblings
      return { method, scheme: 'roc', ranks: Object.fromEntries(siblingSets(criteria).flatMap((g) => g.items.map((c, i) => [c.id, i + 1]))) }
    case 'hybrid':
      return { method, subjective: { method: 'ahp' }, objective: { method: 'entropy' }, alpha: 0.5 }
    default:
      return { method } as WeightingSpec
  }
}

function WeightingEditor({
  value,
  onChange,
  criteria,
  allowed,
}: {
  value: WeightingSpec
  onChange: (v: WeightingSpec) => void
  criteria: Criterion[]
  allowed: WeightingSpec['method'][]
}) {
  const options = WEIGHTING.filter((w) => allowed.includes(w.value))
  const tree = isTree(criteria)
  const groups = siblingSets(criteria)
  return (
    <div className="space-y-3">
      <Select value={value.method} onChange={(e) => onChange(defaultWeighting(e.target.value as WeightingSpec['method'], criteria))}>
        {options.map((o) => (
          <option key={o.value} value={o.value}>
            {o.label}
          </option>
        ))}
      </Select>
      <p className="text-muted-foreground text-xs">{WEIGHTING.find((w) => w.value === value.method)?.help}</p>

      {value.method === 'ahp' && (
        <p className="text-sm">
          Enter the comparisons in the <b>Judgments</b> step, under "Criteria"{isTree(criteria) && ' and under each "Sub:" tab (every group of sub-criteria is weighted on its own and has its own consistency check)'}.
        </p>
      )}

      {value.method === 'direct' && (
        <div className="space-y-3">
          {tree && <p className="text-muted-foreground text-xs">Weights are relative within each group: they are normalised among siblings, then multiplied down the tree.</p>}
          {groups.map((g) => (
            <fieldset key={g.parent?.id ?? 'top'} className="space-y-2">
              {tree && <legend className="text-xs font-medium">{g.parent ? `Within ${g.parent.label}` : 'Top level'}</legend>}
              <div className="grid gap-2 sm:grid-cols-2">
                {g.items.map((c) => (
                  <label key={c.id} className="flex items-center gap-2 text-sm">
                    <span className="min-w-0 flex-1 truncate">{c.label}</span>
                    <Input
                      type="number"
                      min={0}
                      step="any"
                      className="w-24"
                      value={value.weights[c.id] ?? 1}
                      onChange={(e) => onChange({ ...value, weights: { ...value.weights, [c.id]: Number(e.target.value) } })}
                    />
                  </label>
                ))}
              </div>
            </fieldset>
          ))}
        </div>
      )}

      {value.method === 'rank' && (
        <div className="space-y-3">
          <Select value={value.scheme} onChange={(e) => onChange({ ...value, scheme: e.target.value as RankScheme })}>
            {SCHEMES.map((s) => (
              <option key={s.value} value={s.value}>
                {s.label}
              </option>
            ))}
          </Select>
          {groups.map((g) => (
            <fieldset key={g.parent?.id ?? 'top'} className="space-y-2">
              {tree && <legend className="text-xs font-medium">{g.parent ? `Within ${g.parent.label}` : 'Top level'}</legend>}
              <div className="grid gap-2 sm:grid-cols-2">
                {g.items.map((c) => (
                  <label key={c.id} className="flex items-center gap-2 text-sm">
                    <span className="min-w-0 flex-1 truncate">{c.label}</span>
                    <Input
                      type="number"
                      min={1}
                      max={g.items.length}
                      step={1}
                      className="w-20"
                      value={value.ranks[c.id] ?? 1}
                      onChange={(e) => onChange({ ...value, ranks: { ...value.ranks, [c.id]: Math.max(1, Math.round(Number(e.target.value))) } })}
                    />
                  </label>
                ))}
              </div>
            </fieldset>
          ))}
          <p className="text-muted-foreground text-xs">1 = most important{tree ? ' within its group; ranks restart in every group' : ''}. Equal ranks share weight.</p>
        </div>
      )}

      {value.method === 'hybrid' && (
        <div className="space-y-3 border-l-2 pl-3">
          <div>
            <div className="mb-1 text-xs font-medium">Subjective part</div>
            <WeightingEditor value={value.subjective} onChange={(s) => onChange({ ...value, subjective: s })} criteria={criteria} allowed={['ahp', 'direct', 'rank']} />
          </div>
          <div>
            <div className="mb-1 text-xs font-medium">Objective part</div>
            <WeightingEditor value={value.objective} onChange={(s) => onChange({ ...value, objective: s })} criteria={criteria} allowed={['entropy', 'critic']} />
          </div>
          <label className="block text-sm">
            Share of the subjective part (alpha): <b>{Math.round(value.alpha * 100)}%</b>
            <input
              type="range"
              min={0}
              max={1}
              step={0.05}
              value={value.alpha}
              onChange={(e) => onChange({ ...value, alpha: Number(e.target.value) })}
              className="mt-1 block w-full"
              aria-label="Alpha"
            />
          </label>
        </div>
      )}
    </div>
  )
}

export function MethodStep({ spec, onChange }: { spec: DssSpec; onChange: (s: DssSpec) => void }) {
  return (
    <div className="grid gap-4 lg:grid-cols-2">
      <Card>
        <CardHeader>
          <CardTitle>How are criteria weighted?</CardTitle>
          <CardDescription>Decides how much each criterion counts.</CardDescription>
        </CardHeader>
        <CardContent>
          <WeightingEditor
            value={spec.weighting}
            onChange={(w) => onChange({ ...spec, weighting: w })}
            criteria={spec.criteria}
            allowed={['ahp', 'direct', 'rank', 'entropy', 'critic', 'hybrid']}
          />
        </CardContent>
      </Card>
      <div className="space-y-4">
        <Card>
          <CardHeader>
            <CardTitle>How are alternatives ranked?</CardTitle>
          </CardHeader>
          <CardContent className="space-y-2">
            <Select value={spec.ranking} onChange={(e) => onChange({ ...spec, ranking: e.target.value as RankingMethod })}>
              {RANKING.map((r) => (
                <option key={r.value} value={r.value}>
                  {r.label}
                </option>
              ))}
            </Select>
            <p className="text-muted-foreground text-xs">{RANKING.find((r) => r.value === spec.ranking)?.help}</p>
          </CardContent>
        </Card>
        <Card>
          <CardHeader>
            <CardTitle>AHP priority calculation</CardTitle>
            <CardDescription>How a judgment matrix becomes weights. The results are usually very close.</CardDescription>
          </CardHeader>
          <CardContent>
            <Select value={spec.priority} onChange={(e) => onChange({ ...spec, priority: e.target.value as PriorityMethod })}>
              {PRIORITY.map((p) => (
                <option key={p.value} value={p.value}>
                  {p.label}
                </option>
              ))}
            </Select>
          </CardContent>
        </Card>
      </div>
    </div>
  )
}

/** Keep the per-criterion maps of a weighting valid after criteria were added, removed, moved or reordered.
 *  Weights and ranks exist for every node (groups included) and are relative within each group of siblings. */
export function syncWeighting(w: WeightingSpec, criteria: Criterion[]): WeightingSpec {
  if (w.method === 'direct') {
    return { ...w, weights: Object.fromEntries(criteria.map((c) => [c.id, w.weights[c.id] ?? 1])) }
  }
  if (w.method === 'rank') {
    const ranks: Record<string, number> = {}
    for (const g of siblingSets(criteria)) {
      const order = g.items.map((c, i) => ({ id: c.id, rank: w.ranks[c.id] ?? g.items.length, i })).sort((a, b) => a.rank - b.rank || a.i - b.i)
      // dense ranks 1..n keeping the user's order, ties stay tied
      let next = 0
      let last = -1
      order.forEach((o, k) => {
        if (o.rank !== last) next = k + 1
        last = o.rank
        ranks[o.id] = next
      })
    }
    return { ...w, ranks }
  }
  if (w.method === 'hybrid') return { ...w, subjective: syncWeighting(w.subjective, criteria) }
  return w
}
