import { IconCheck, IconSparkles, IconX } from '@tabler/icons-react'
import { Button } from '@/components/ui/button'
import type { CriteriaChange } from '@/lib/dss'

/** The criteria and sub-criteria the Copilot proposes. Nothing changes until the user accepts. */
export function ProposedCriteria({
  changes,
  onAccept,
  onReject,
  onRejectOne,
  warning,
}: {
  changes: CriteriaChange[]
  onAccept: () => void
  onReject: () => void
  onRejectOne?: (i: number) => void
  /** What accepting costs, for example criteria that turn into groups and lose their values. */
  warning?: string
}) {
  if (changes.length === 0) return null
  return (
    <div className="space-y-2 rounded-lg border border-dashed p-3" role="region" aria-label="Criteria proposed by the Copilot">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h4 className="flex items-center gap-1.5 text-sm font-semibold">
          <IconSparkles size={14} aria-hidden /> Copilot proposes {changes.length} criteri{changes.length === 1 ? 'on' : 'a'} (not added yet)
        </h4>
        <div className="flex gap-1">
          <Button size="xs" onClick={onAccept}>
            <IconCheck /> Add all
          </Button>
          <Button size="xs" variant="ghost" onClick={onReject}>
            Discard
          </Button>
        </div>
      </div>
      <ul className="space-y-1.5 text-sm">
        {changes.map((c, i) => (
          <li key={`${c.label}-${i}`} className="flex items-start gap-2">
            <div className="min-w-0 flex-1">
              <span className="font-medium">{c.label}</span>{' '}
              <span className="text-muted-foreground text-xs">
                {c.parent ? `under ${c.parent}` : 'top level'}, {c.direction === 'cost' ? 'lower is better' : 'higher is better'}
              </span>
              {c.reason && <div className="text-muted-foreground text-xs">{c.reason}</div>}
            </div>
            {onRejectOne && (
              <Button size="icon-xs" variant="ghost" aria-label={`Reject ${c.label}`} onClick={() => onRejectOne(i)}>
                <IconX />
              </Button>
            )}
          </li>
        ))}
      </ul>
      {warning && <p className="text-xs text-amber-600">{warning}</p>}
    </div>
  )
}
