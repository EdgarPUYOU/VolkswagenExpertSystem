import { IconPlus, IconTrash } from '@tabler/icons-react'
import { Button } from '@/components/ui/button'
import { Textarea } from '@/components/ui/textarea'

/** At least this many cards are shown, so the user sees that a decision compares two or more options. */
const MIN_CARDS = 2

/**
 * The options of a decision typed in by the user, one card each: a numbered field that can be edited or removed,
 * and a button to add another. `value` keeps the options as lines (the draft's format), blank lines are empty cards
 * that are ignored when the decision is created.
 */
export function OptionCards({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const stored = value === '' ? [] : value.split('\n')
  const cards = stored.length >= MIN_CARDS ? stored : [...stored, ...Array<string>(MIN_CARDS - stored.length).fill('')]
  const commit = (next: string[]) => onChange(next.join('\n'))
  const filled = cards.filter((c) => c.trim()).length

  return (
    <div className="space-y-2">
      {cards.map((text, i) => (
        <div key={i} className="bg-card flex items-start gap-3 rounded-xl border p-3 shadow-xs">
          <span aria-hidden className="bg-secondary text-secondary-foreground mt-1 flex size-6 shrink-0 items-center justify-center rounded-full text-xs font-semibold">
            {i + 1}
          </span>
          <Textarea
            aria-label={`Option ${i + 1}`}
            rows={2}
            className="min-h-14 flex-1 resize-none"
            placeholder={i === 0 ? 'Name the option, for example "Hedge rubber forward"' : 'Another option'}
            value={text}
            onChange={(e) => commit(cards.map((c, k) => (k === i ? e.target.value.replace(/\n/g, ' ') : c)))}
            onKeyDown={(e) => {
              // Enter starts the next card instead of a new line inside this one
              if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault()
                if (i === cards.length - 1 && text.trim()) commit([...cards, ''])
              }
            }}
          />
          <Button type="button" variant="ghost" size="icon" aria-label={`Remove option ${i + 1}`} disabled={cards.length <= MIN_CARDS && !text} onClick={() => commit(cards.filter((_, k) => k !== i))}>
            <IconTrash />
          </Button>
        </div>
      ))}
      <div className="flex items-center justify-between gap-2">
        <Button type="button" variant="outline" size="sm" onClick={() => commit([...cards, ''])}>
          <IconPlus /> Add option
        </Button>
        <span className={filled < 2 ? 'text-destructive text-xs' : 'text-muted-foreground text-xs'}>{filled < 2 ? `${filled} of at least 2 options filled in` : `${filled} options`}</span>
      </div>
    </div>
  )
}
