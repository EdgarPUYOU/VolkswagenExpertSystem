import { IconPencil, IconPlus, IconSearch, IconTrash } from '@tabler/icons-react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useEffect, useState } from 'react'
import { Link } from 'react-router'
import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { api, type Conversation } from '@/lib/api'
import { cn } from '@/lib/utils'

const GROUPS = ['Today', 'Yesterday', 'Previous 7 days', 'Older'] as const

function groupOf(iso: string): (typeof GROUPS)[number] {
  const d = new Date(iso)
  const start = new Date()
  start.setHours(0, 0, 0, 0)
  const days = Math.floor((start.getTime() - d.getTime()) / 86_400_000) + (d >= start ? 0 : 1)
  if (d >= start) return 'Today'
  if (days <= 1) return 'Yesterday'
  if (days <= 7) return 'Previous 7 days'
  return 'Older'
}

export function ConversationSidebar({
  activeId,
  onNew,
  onPick,
  onDeleted,
}: {
  activeId?: string
  onNew: () => void
  onPick: () => void
  onDeleted: (id: string) => void
}) {
  const qc = useQueryClient()
  const [search, setSearch] = useState('')
  const [debounced, setDebounced] = useState('')
  const [renaming, setRenaming] = useState<Conversation | null>(null)
  const [title, setTitle] = useState('')
  const [deleting, setDeleting] = useState<Conversation | null>(null)

  useEffect(() => {
    const t = setTimeout(() => setDebounced(search.trim()), 250)
    return () => clearTimeout(t)
  }, [search])

  const list = useQuery({ queryKey: ['conversations', debounced], queryFn: () => api.conversations(debounced) })
  const refresh = () => qc.invalidateQueries({ queryKey: ['conversations'] })

  const rename = useMutation({
    mutationFn: ({ id, title }: { id: string; title: string }) => api.renameConversation(id, title),
    onSuccess: () => {
      setRenaming(null)
      void refresh()
    },
  })
  const remove = useMutation({
    mutationFn: (id: string) => api.deleteConversation(id),
    onSuccess: (_r, id) => {
      setDeleting(null)
      void refresh()
      onDeleted(id)
    },
  })

  const grouped = GROUPS.map((g) => [g, (list.data ?? []).filter((c) => groupOf(c.updated_at) === g)] as const).filter(([, c]) => c.length > 0)

  return (
    <div className="flex h-full min-h-0 flex-col gap-2 p-3">
      <Button variant="outline" className="w-full justify-start" onClick={onNew}>
        <IconPlus size={16} aria-hidden /> New chat
      </Button>
      <div className="relative">
        <IconSearch size={14} aria-hidden className="text-muted-foreground absolute top-1/2 left-2.5 -translate-y-1/2" />
        <input
          className="border-input bg-background focus-visible:ring-ring/50 h-8 w-full rounded-lg border pr-2 pl-8 text-sm outline-none focus-visible:ring-3"
          placeholder="Search chats"
          aria-label="Search chats"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
      </div>
      <div className="min-h-0 flex-1 space-y-3 overflow-y-auto pt-1">
        {list.isError && <p className="text-destructive px-1 text-xs">Could not load chats.</p>}
        {list.data?.length === 0 && (
          <p className="text-muted-foreground px-1 text-xs">{debounced ? 'No chats match.' : 'No chats yet. Ask a question to start one.'}</p>
        )}
        {grouped.map(([g, items]) => (
          <div key={g}>
            <div className="text-muted-foreground px-2 pb-1 text-xs font-medium">{g}</div>
            {items.map((c) => (
              <div
                key={c.id}
                className={cn('group flex items-center rounded-md', c.id === activeId ? 'bg-secondary' : 'hover:bg-sidebar-accent/60')}
              >
                <Link to={`/copilot/${c.id}`} onClick={onPick} title={c.title} className="min-w-0 flex-1 truncate px-2 py-1.5 text-sm">
                  {c.title}
                </Link>
                <button
                  type="button"
                  aria-label={`Rename ${c.title}`}
                  className="text-muted-foreground hover:text-foreground p-1 opacity-100 md:opacity-0 md:group-focus-within:opacity-100 md:group-hover:opacity-100"
                  onClick={() => {
                    setRenaming(c)
                    setTitle(c.title)
                  }}
                >
                  <IconPencil size={14} aria-hidden />
                </button>
                <button
                  type="button"
                  aria-label={`Delete ${c.title}`}
                  className="text-muted-foreground hover:text-destructive mr-1 p-1 opacity-100 md:opacity-0 md:group-focus-within:opacity-100 md:group-hover:opacity-100"
                  onClick={() => setDeleting(c)}
                >
                  <IconTrash size={14} aria-hidden />
                </button>
              </div>
            ))}
          </div>
        ))}
      </div>

      <Dialog open={renaming !== null} onClose={() => setRenaming(null)} title="Rename chat">
        <form
          className="space-y-3"
          onSubmit={(e) => {
            e.preventDefault()
            if (renaming && title.trim()) rename.mutate({ id: renaming.id, title })
          }}
        >
          <input
            className="border-input bg-background focus-visible:ring-ring/50 h-9 w-full rounded-lg border px-3 text-sm outline-none focus-visible:ring-3"
            aria-label="Chat title"
            value={title}
            maxLength={120}
            autoFocus
            onChange={(e) => setTitle(e.target.value)}
          />
          {rename.isError && <p className="text-destructive text-xs">Could not rename.</p>}
          <div className="flex justify-end gap-2">
            <Button type="button" variant="ghost" onClick={() => setRenaming(null)}>Cancel</Button>
            <Button type="submit" disabled={!title.trim() || rename.isPending}>Save</Button>
          </div>
        </form>
      </Dialog>

      <Dialog open={deleting !== null} onClose={() => setDeleting(null)} title="Delete chat?" description={deleting ? `“${deleting.title}” and its messages will be removed.` : undefined}>
        {remove.isError && <p className="text-destructive text-xs">Could not delete.</p>}
        <div className="flex justify-end gap-2">
          <Button variant="ghost" onClick={() => setDeleting(null)}>Cancel</Button>
          <Button variant="destructive" disabled={remove.isPending} onClick={() => deleting && remove.mutate(deleting.id)}>Delete</Button>
        </div>
      </Dialog>
    </div>
  )
}
