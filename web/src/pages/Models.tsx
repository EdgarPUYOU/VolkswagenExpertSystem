import { IconPencil, IconPlus, IconSearch, IconTrash } from '@tabler/icons-react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import type { ColumnDef } from '@tanstack/react-table'
import { useMemo, useState } from 'react'
import { DataTable } from '@/components/data-table'
import { Field, Loading, PageHeader } from '@/components/ui-bits'
import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Select } from '@/components/ui/select'
import { api, eur, fmt, num, shortName, type ModelDoc, type ModelOption, type ModelOptions, type Row } from '@/lib/api'

type Draft = {
  id: string
  label: string
  brand: string
  powertrain: string
  vehicle_type: string
  engine: string
  seat_model: string
  seats: string
  co2: string
  price_segment: string
  rating: string
  price: string
  planned: string
  produced: string
  overhead: string
  markets: string[]
  components: string[]
  competitors: string[]
  interests: string[]
  uses: string[]
}

const blank: Draft = {
  id: '',
  label: '',
  brand: '',
  powertrain: '',
  vehicle_type: '',
  engine: '',
  seat_model: '',
  seats: '',
  co2: '',
  price_segment: '',
  rating: '',
  price: '',
  planned: '',
  produced: '',
  overhead: '',
  markets: [],
  components: [],
  competitors: [],
  interests: [],
  uses: [],
}

const text = (v: string | number | null) => (v === null ? '' : String(v))

const toDraft = (m: ModelDoc): Draft => ({
  id: m.id,
  label: m.label,
  brand: m.brand,
  powertrain: m.powertrain,
  vehicle_type: text(m.vehicle_type),
  engine: text(m.engine),
  seat_model: text(m.seat_model),
  seats: text(m.seats),
  co2: text(m.co2),
  price_segment: text(m.price_segment),
  rating: text(m.rating),
  price: text(m.price),
  planned: text(m.planned),
  produced: text(m.produced),
  overhead: text(m.overhead),
  markets: m.markets,
  components: m.components,
  competitors: m.competitors,
  interests: m.interests,
  uses: m.uses,
})

const optional = (v: string) => (v.trim() === '' ? null : v.trim())
const optionalNumber = (v: string) => (v.trim() === '' ? null : Number(v))

const toDoc = (d: Draft): Partial<ModelDoc> => ({
  id: d.id.trim(),
  label: d.label,
  brand: d.brand,
  powertrain: d.powertrain,
  vehicle_type: optional(d.vehicle_type),
  engine: optional(d.engine),
  seat_model: optional(d.seat_model),
  seats: optionalNumber(d.seats),
  co2: optionalNumber(d.co2),
  price_segment: optional(d.price_segment),
  rating: optionalNumber(d.rating),
  price: Number(d.price),
  planned: Number(d.planned),
  produced: Number(d.produced),
  overhead: optionalNumber(d.overhead),
  markets: d.markets,
  components: d.components,
  competitors: d.competitors,
  interests: d.interests,
  uses: d.uses,
})

function Pick({ label, value, options, onChange, required }: { label: string; value: string; options: ModelOption[]; onChange: (v: string) => void; required?: boolean }) {
  return (
    <Field label={required ? `${label} *` : label}>
      <Select aria-label={label} value={value} onChange={(e) => onChange(e.target.value)} required={required}>
        <option value="">{required ? 'Choose…' : 'None'}</option>
        {options.map((o) => (
          <option key={o.iri} value={o.iri}>
            {o.label}
          </option>
        ))}
      </Select>
    </Field>
  )
}

function NumberField({ label, value, onChange, required, step, hint }: { label: string; value: string; onChange: (v: string) => void; required?: boolean; step?: string; hint?: string }) {
  return (
    <Field label={required ? `${label} *` : label}>
      <Input aria-label={label} type="number" min="0" step={step ?? 'any'} value={value} required={required} placeholder={hint} onChange={(e) => onChange(e.target.value)} />
    </Field>
  )
}

function Checks({ label, options, value, onChange, required }: { label: string; options: ModelOption[]; value: string[]; onChange: (v: string[]) => void; required?: boolean }) {
  const toggle = (iri: string) => onChange(value.includes(iri) ? value.filter((x) => x !== iri) : [...value, iri])
  return (
    <fieldset className="space-y-1">
      <legend className="text-muted-foreground mb-1 text-xs">
        {required ? `${label} *` : label} <span className="tabular-nums">({value.length} chosen)</span>
      </legend>
      <div className="border-input max-h-40 space-y-0.5 overflow-y-auto rounded-lg border p-2">
        {options.map((o) => (
          <label key={o.iri} className="flex cursor-pointer items-center gap-2 text-sm">
            <input type="checkbox" aria-label={`${label}: ${o.label}`} checked={value.includes(o.iri)} onChange={() => toggle(o.iri)} />
            {o.label}
          </label>
        ))}
      </div>
    </fieldset>
  )
}

function ModelForm({ id, options, onDone }: { id: string | null; options: ModelOptions; onDone: () => void }) {
  const qc = useQueryClient()
  const existing = useQuery({ queryKey: ['model', id], queryFn: () => api.model(id!), enabled: id !== null })
  if (id !== null && existing.data === undefined) return <Loading query={existing} />
  return <FormBody key={id ?? 'new'} id={id} initial={existing.data ? toDraft(existing.data) : blank} options={options} onDone={onDone} onSaved={() => qc.invalidateQueries()} />
}

function FormBody({ id, initial, options, onDone, onSaved }: { id: string | null; initial: Draft; options: ModelOptions; onDone: () => void; onSaved: () => void }) {
  const [d, setD] = useState<Draft>(initial)
  const set = <K extends keyof Draft>(k: K, v: Draft[K]) => setD((p) => ({ ...p, [k]: v }))
  const save = useMutation({
    mutationFn: () => (id === null ? api.createModel(toDoc(d)) : api.updateModel(id, toDoc(d))),
    onSuccess: () => {
      onSaved()
      onDone()
    },
  })
  const price = Number(d.price)
  return (
    <Dialog
      open
      onClose={onDone}
      className="max-w-5xl"
      title={id === null ? 'New model' : `Edit ${initial.label}`}
      description="Saving rebuilds the knowledge graph, so every page and the chat use the change. Fields marked * are required."
    >
        <form
          className="space-y-4"
          onSubmit={(e) => {
            e.preventDefault()
            save.mutate()
          }}
        >
          <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
            <Field label="Name *">
              <Input aria-label="Name" value={d.label} required maxLength={60} onChange={(e) => set('label', e.target.value)} />
            </Field>
            {id === null && (
              <Field label="Id (optional, fixed once saved)">
                <Input aria-label="Id" value={d.id} placeholder="from the name" onChange={(e) => set('id', e.target.value)} />
              </Field>
            )}
            <Pick label="Brand" required value={d.brand} options={options.brands} onChange={(v) => set('brand', v)} />
            <Pick label="Powertrain" required value={d.powertrain} options={options.powertrains} onChange={(v) => set('powertrain', v)} />
            <Pick label="Vehicle type" value={d.vehicle_type} options={options.vehicle_types} onChange={(v) => set('vehicle_type', v)} />
            <Pick label="Engine" value={d.engine} options={options.engines} onChange={(v) => set('engine', v)} />
            <Pick label="Seat model" value={d.seat_model} options={options.seat_models} onChange={(v) => set('seat_model', v)} />
            <Field label="Price segment">
              <Input aria-label="Price segment" value={d.price_segment} placeholder="Compact, Midsize…" onChange={(e) => set('price_segment', e.target.value)} />
            </Field>
          </div>
          <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
            <NumberField label="Price (EUR)" required value={d.price} onChange={(v) => set('price', v)} />
            <NumberField label="Planned units per year" required value={d.planned} onChange={(v) => set('planned', v)} />
            <NumberField label="Produced last year" required value={d.produced} onChange={(v) => set('produced', v)} />
            <NumberField
              label="Non-material cost per vehicle (EUR)"
              value={d.overhead}
              hint={id === null && price > 0 ? `default ${Math.round(price * 0.25)}` : undefined}
              onChange={(v) => set('overhead', v)}
            />
            <NumberField label="Seats" step="1" value={d.seats} onChange={(v) => set('seats', v)} />
            <NumberField label="CO2 (g/km)" step="1" value={d.co2} onChange={(v) => set('co2', v)} />
            <NumberField label="Customer rating (0 to 5)" value={d.rating} onChange={(v) => set('rating', v)} />
          </div>
          <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
            <Checks label="Markets" required options={options.markets} value={d.markets} onChange={(v) => set('markets', v)} />
            <Checks label="Components" required options={options.components} value={d.components} onChange={(v) => set('components', v)} />
            <Checks label="Competitors" options={options.competitors} value={d.competitors} onChange={(v) => set('competitors', v)} />
            <Checks label="Customer interests" options={options.interests} value={d.interests} onChange={(v) => set('interests', v)} />
            <Checks label="Vehicle uses" options={options.uses} value={d.uses} onChange={(v) => set('uses', v)} />
          </div>
          {save.error && (
            <p role="alert" className="text-destructive text-sm">
              {save.error.message}
            </p>
          )}
          <div className="flex gap-2">
            <Button type="submit" disabled={save.isPending}>
              {save.isPending ? 'Saving…' : id === null ? 'Create model' : 'Save changes'}
            </Button>
            <Button type="button" variant="outline" onClick={onDone}>
              Cancel
            </Button>
          </div>
        </form>
    </Dialog>
  )
}

export default function Models() {
  const qc = useQueryClient()
  const models = useQuery({ queryKey: ['models'], queryFn: api.models })
  const options = useQuery({ queryKey: ['model-options'], queryFn: api.modelOptions })
  // `null` = closed, `'new'` = create form, anything else = the id being edited
  const [editing, setEditing] = useState<string | null>(null)
  const [search, setSearch] = useState('')
  const shown = useMemo(() => {
    const terms = search.toLowerCase().split(/\s+/).filter(Boolean)
    return (models.data ?? []).filter((r) => {
      const hay = `${r.brand} ${r.label ?? ''} ${shortName(r.model)}`.toLowerCase()
      return terms.every((t) => hay.includes(t))
    })
  }, [models.data, search])
  const [pendingDelete, setPendingDelete] = useState<{ id: string; name: string } | null>(null)
  const remove = useMutation({
    mutationFn: (id: string) => api.deleteModel(id),
    onSuccess: () => {
      setPendingDelete(null)
      qc.invalidateQueries()
    },
  })
  const closeDelete = () => {
    setPendingDelete(null)
    remove.reset()
  }

  const columns: ColumnDef<Row>[] = [
    { accessorKey: 'brand', header: 'Brand' },
    { accessorKey: 'label', header: 'Model' },
    { accessorFn: (r) => num(r.price), id: 'price', header: 'Price', cell: (c) => eur.format(c.getValue<number>()) },
    { accessorFn: (r) => num(r.planned), id: 'planned', header: 'Planned / year', cell: (c) => fmt.format(c.getValue<number>()) },
    {
      id: 'actions',
      header: '',
      enableSorting: false,
      cell: ({ row }) => {
        const id = shortName(row.original.model)
        const name = row.original.label ?? id
        return (
          <div className="flex justify-end gap-1">
            <Button type="button" variant="ghost" size="sm" aria-label={`Edit ${name}`} onClick={() => setEditing(id)}>
              <IconPencil />
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              aria-label={`Delete ${name}`}
              onClick={() => setPendingDelete({ id, name })}
            >
              <IconTrash />
            </Button>
          </div>
        )
      },
    },
  ]

  return (
    <div className="space-y-4">
      <PageHeader title="Portfolio and models" subtitle="Create, edit and delete the vehicle models the reports and the chat work from.">
        {editing === null && (
          <Button type="button" onClick={() => setEditing('new')}>
            <IconPlus /> New model
          </Button>
        )}
      </PageHeader>
      <Dialog
        open={pendingDelete !== null}
        onClose={closeDelete}
        title={`Delete ${pendingDelete?.name ?? 'model'}?`}
        description="Its sales plan, costs and links are removed too. This cannot be undone."
      >
        {remove.error && (
          <p role="alert" className="text-destructive text-sm">
            {remove.error.message}
          </p>
        )}
        <div className="flex justify-end gap-2">
          <Button type="button" variant="outline" onClick={closeDelete}>
            Cancel
          </Button>
          <Button type="button" variant="destructive" disabled={remove.isPending} onClick={() => pendingDelete && remove.mutate(pendingDelete.id)}>
            {remove.isPending ? 'Deleting…' : 'Delete'}
          </Button>
        </div>
      </Dialog>
      {editing !== null && options.data && <ModelForm key={editing} id={editing === 'new' ? null : editing} options={options.data} onDone={() => setEditing(null)} />}
      <Loading query={models} />
      {models.data && (
        <>
          <div className="flex flex-wrap items-center gap-3">
            <div className="relative w-full max-w-sm">
              <IconSearch className="text-muted-foreground pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2" />
              <Input aria-label="Search models" type="search" className="pl-8" placeholder="Search by brand or model" value={search} onChange={(e) => setSearch(e.target.value)} />
            </div>
            <span className="text-muted-foreground text-sm tabular-nums">
              {shown.length === models.data.length ? `${shown.length} models` : `${shown.length} of ${models.data.length} models`}
            </span>
          </div>
          {shown.length === 0 ? <p className="text-muted-foreground text-sm">No model matches "{search}".</p> : <DataTable columns={columns} data={shown} />}
        </>
      )}
    </div>
  )
}
