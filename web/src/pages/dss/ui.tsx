import type { ReactNode } from 'react'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { f4 } from '@/lib/dss'
import { cn } from '@/lib/utils'

/** A number to 4 decimals, full value on hover. */
export function Num({ v, className }: { v: number | null | undefined; className?: string }) {
  if (v === null || v === undefined) return <span className="text-muted-foreground">-</span>
  return (
    <span title={String(v)} className={cn('tabular-nums', className)}>
      {f4(v)}
    </span>
  )
}

export function Section({ title, children, hint }: { title: string; children: ReactNode; hint?: ReactNode }) {
  return (
    <section className="space-y-1.5">
      <h4 className="text-sm font-semibold">{title}</h4>
      {hint && <p className="text-muted-foreground text-xs">{hint}</p>}
      <div className="overflow-x-auto">{children}</div>
    </section>
  )
}

/** Plain formula line with the numbers already substituted by the caller. */
export function Formula({ children }: { children: ReactNode }) {
  return <div className="bg-muted/50 rounded-md px-3 py-1.5 font-mono text-xs break-words">{children}</div>
}

/**
 * Numbers in a labelled grid. `marks` colours single cells (row, col) and `extra` appends columns,
 * for example the row average next to a normalised matrix.
 */
export function MatrixTable({
  rows,
  cols,
  data,
  marks,
  extra,
  corner,
}: {
  rows: string[]
  cols: string[]
  data: number[][]
  marks?: Record<string, 'warn' | 'info'>
  extra?: { head: string; values: number[] }[]
  corner?: string
}) {
  return (
    <Table className="text-xs">
      <TableHeader>
        <TableRow>
          <TableHead>{corner}</TableHead>
          {cols.map((c, i) => (
            <TableHead key={i} className="text-right">
              {c}
            </TableHead>
          ))}
          {extra?.map((e) => (
            <TableHead key={e.head} className="text-right">
              {e.head}
            </TableHead>
          ))}
        </TableRow>
      </TableHeader>
      <TableBody>
        {data.map((r, i) => (
          <TableRow key={i}>
            <TableCell className="font-medium">{rows[i]}</TableCell>
            {r.map((v, j) => {
              const m = marks?.[`${i},${j}`]
              return (
                <TableCell key={j} className={cn('text-right', m === 'warn' && 'bg-amber-500/25', m === 'info' && 'bg-sky-500/20')}>
                  <Num v={v} />
                </TableCell>
              )
            })}
            {extra?.map((e) => (
              <TableCell key={e.head} className="text-right font-medium">
                <Num v={e.values[i]} />
              </TableCell>
            ))}
          </TableRow>
        ))}
      </TableBody>
    </Table>
  )
}

/** One row of numbers under a header row, e.g. column sums. */
export function VectorTable({ heads, rows }: { heads: string[]; rows: { label: string; values: number[]; bold?: boolean }[] }) {
  return (
    <Table className="text-xs">
      <TableHeader>
        <TableRow>
          <TableHead />
          {heads.map((h, i) => (
            <TableHead key={i} className="text-right">
              {h}
            </TableHead>
          ))}
        </TableRow>
      </TableHeader>
      <TableBody>
        {rows.map((r) => (
          <TableRow key={r.label}>
            <TableCell className={cn('font-medium', r.bold && 'text-foreground')}>{r.label}</TableCell>
            {r.values.map((v, i) => (
              <TableCell key={i} className={cn('text-right', r.bold && 'font-semibold')}>
                <Num v={v} />
              </TableCell>
            ))}
          </TableRow>
        ))}
      </TableBody>
    </Table>
  )
}
