import { IconPlus, IconX } from '@tabler/icons-react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Select } from '@/components/ui/select'

/** `parent` is the label of another own criterion: this one is then a sub-criterion of it. */
export type OwnCriterion = { label: string; direction: 'benefit' | 'cost'; parent?: string | null }

const same = (a: string, b: string) => a.trim().toLowerCase() === b.trim().toLowerCase()

/** Labels of the rows below `label` (children, their children, and so on). */
function below(rows: OwnCriterion[], label: string): string[] {
  const out: string[] = []
  const walk = (l: string) => {
    for (const r of rows) {
      if (r.parent && same(r.parent, l) && !out.some((o) => same(o, r.label))) {
        out.push(r.label)
        walk(r.label)
      }
    }
  }
  walk(label)
  return out
}

/**
 * The rows with every parent before its children, as the server needs them, and a parent that is not a row (or is
 * the row itself) dropped. Rows without a name are left out.
 */
export function parentsFirst(rows: OwnCriterion[]): OwnCriterion[] {
  const named = rows.map((r) => ({ ...r, label: r.label.trim() })).filter((r) => r.label)
  const valid = (r: OwnCriterion) => (r.parent && !same(r.parent, r.label) && named.some((o) => same(o.label, r.parent!)) ? r.parent.trim() : null)
  const out: OwnCriterion[] = []
  const placed = new Set<string>()
  let rest = named.map((r) => ({ ...r, parent: valid(r) }))
  for (let guard = 0; rest.length > 0 && guard <= named.length; guard++) {
    const ready = rest.filter((r) => !r.parent || placed.has(r.parent.toLowerCase()))
    if (ready.length === 0) {
      // a loop of parents: break it by making the first one top level
      rest = rest.map((r, i) => (i === 0 ? { ...r, parent: null } : r))
      continue
    }
    for (const r of ready) {
      out.push(r)
      placed.add(r.label.toLowerCase())
    }
    rest = rest.filter((r) => !ready.includes(r))
  }
  return out
}

/** Criteria the user defines: name, direction and an optional parent per row, add and remove. Judged by pairwise comparison later. */
export function OwnCriteria({ rows, onChange }: { rows: OwnCriterion[]; onChange: (r: OwnCriterion[]) => void }) {
  const set = (i: number, patch: Partial<OwnCriterion>) =>
    onChange(
      rows.map((r, k) => {
        if (k === i) return { ...r, ...patch }
        // renaming a row keeps its children attached
        if (patch.label !== undefined && r.parent && same(r.parent, rows[i].label)) return { ...r, parent: patch.label }
        return r
      }),
    )
  const add = () => onChange([...rows, { label: '', direction: 'benefit' }])
  const remove = (i: number) => {
    const gone = rows[i].label
    // the children of a removed row move up to its own parent
    onChange(rows.filter((_, k) => k !== i).map((r) => (r.parent && same(r.parent, gone) ? { ...r, parent: rows[i].parent ?? null } : r)))
  }
  return (
    <fieldset className="space-y-2">
      <legend className="mb-1 text-sm font-medium">
        Your own criteria <span className="text-muted-foreground text-xs font-normal">(judged by pairwise comparison; put one under another for sub-criteria)</span>
      </legend>
      {rows.length === 0 && <p className="text-muted-foreground text-xs">None yet. Add criteria that are not in the data, such as vendor trust or strategic fit.</p>}
      {rows.map((r, i) => {
        const blocked = [r.label, ...below(rows, r.label)]
        const parents = rows.filter((o, k) => k !== i && o.label.trim() && !blocked.some((b) => same(b, o.label)))
        const depth = (() => {
          let d = 0
          let cur = r.parent
          while (cur && d < 10) {
            d++
            cur = rows.find((o) => same(o.label, cur!))?.parent
          }
          return d
        })()
        return (
          <div key={i} className="flex flex-wrap items-center gap-2" style={{ marginLeft: depth * 16 }}>
            <Input
              aria-label={`Criterion ${i + 1} name`}
              className="min-w-40 flex-1"
              value={r.label}
              placeholder={r.parent ? `Sub-criterion of ${r.parent}` : 'Criterion name'}
              onChange={(e) => set(i, { label: e.target.value })}
              onKeyDown={(e) => {
                if (e.key === 'Enter' && i === rows.length - 1 && r.label.trim()) {
                  e.preventDefault()
                  add()
                }
              }}
            />
            <Select aria-label={`Criterion ${i + 1} direction`} className="w-52 shrink-0" value={r.direction} onChange={(e) => set(i, { direction: e.target.value as OwnCriterion['direction'] })}>
              <option value="benefit">Benefit (higher is better)</option>
              <option value="cost">Cost (lower is better)</option>
            </Select>
            {rows.length > 1 && (
              <Select aria-label={`Criterion ${i + 1} is under`} className="w-40 shrink-0" value={r.parent ?? ''} onChange={(e) => set(i, { parent: e.target.value || null })}>
                <option value="">Top level</option>
                {parents.map((p) => (
                  <option key={p.label} value={p.label}>
                    Under {p.label}
                  </option>
                ))}
              </Select>
            )}
            <Button type="button" variant="ghost" size="sm" aria-label={`Remove criterion ${i + 1}`} onClick={() => remove(i)}>
              <IconX />
            </Button>
          </div>
        )
      })}
      <Button type="button" variant="outline" size="sm" onClick={add}>
        <IconPlus /> Add criterion
      </Button>
    </fieldset>
  )
}
