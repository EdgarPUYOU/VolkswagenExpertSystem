import { IconLayoutSidebar } from '@tabler/icons-react'
import { useState } from 'react'
import { useNavigate, useParams } from 'react-router'
import { ChatPane } from '@/components/copilot/ChatPane'
import { ConversationSidebar } from '@/components/copilot/ConversationSidebar'

export default function Copilot() {
  const { id } = useParams()
  const navigate = useNavigate()
  const [drawer, setDrawer] = useState(false)
  // on /copilot already the route does not change, so a new key gives "New chat" a fresh pane;
  // from /copilot/:id the pane resets itself when the id goes away (no remount, no fetch of a stale id)
  const [paneKey, setPaneKey] = useState(0)

  const newChat = () => {
    setDrawer(false)
    if (!id) setPaneKey((k) => k + 1)
    navigate('/copilot')
  }

  return (
    <div className="flex h-[calc(100dvh-53px)] md:h-dvh">
      {drawer && <div className="fixed inset-0 z-20 bg-black/40 md:hidden" onClick={() => setDrawer(false)} aria-hidden />}
      <aside
        aria-label="Chat history"
        className={`bg-sidebar text-sidebar-foreground z-30 w-64 shrink-0 border-r border-foreground/25 max-md:fixed max-md:inset-y-0 max-md:left-0 max-md:top-[53px] ${drawer ? '' : 'max-md:hidden'}`}
      >
        <ConversationSidebar
          activeId={id}
          onNew={newChat}
          onPick={() => setDrawer(false)}
          onDeleted={(deleted) => deleted === id && newChat()}
        />
      </aside>
      <section className="flex min-w-0 flex-1 flex-col">
        <div className="bg-card flex items-center gap-2 border-b px-3 py-2 md:hidden">
          <button type="button" aria-label="Chat history" aria-expanded={drawer} onClick={() => setDrawer((d) => !d)} className="hover:bg-secondary rounded-md p-1.5">
            <IconLayoutSidebar size={18} aria-hidden />
          </button>
          <span className="text-sm font-medium">Copilot</span>
        </div>
        <ChatPane key={paneKey} conversationId={id} onCreated={(cid) => navigate(`/copilot/${cid}`, { replace: true })} />
      </section>
    </div>
  )
}
