import { IconLayoutSidebar, IconX } from '@tabler/icons-react'
import { useCallback, useEffect, useRef, useState } from 'react'
import { useNavigate, useParams, useSearchParams } from 'react-router'
import { ChatPane } from '@/components/copilot/ChatPane'
import { ConversationSidebar } from '@/components/copilot/ConversationSidebar'
import { DssWizard } from '@/components/copilot/pane/DssWizard'
import type { ChatBlock } from '@/lib/api'

/** The side pane the Copilot opens next to the chat. Only the decision wizard exists; a new kind is one more entry here. */
const PANES = {
  dss_wizard: { title: 'Decision wizard', param: 'dss' },
} as const
type PaneKind = keyof typeof PANES

interface OpenPane {
  kind: PaneKind
  /** The Copilot's latest block for this pane; `rev` changes with every one so the pane reacts to each. */
  props: Record<string, unknown>
  rev: number
}

type PaneBlock = Extract<ChatBlock, { type: 'pane' }>

export default function Copilot() {
  const { id } = useParams()
  const navigate = useNavigate()
  const [params, setParams] = useSearchParams()
  const [drawer, setDrawer] = useState(false)
  // on /copilot already the route does not change, so a new key gives "New chat" a fresh pane;
  // from /copilot/:id the pane resets itself when the id goes away (no remount, no fetch of a stale id)
  const [paneKey, setPaneKey] = useState(0)

  // the side pane: its place in the URL (?pane=dss&scenario=12) brings it back after a reload
  const [pane, setPane] = useState<OpenPane | null>(() => (params.get('pane') === PANES.dss_wizard.param ? { kind: 'dss_wizard', props: {}, rev: 0 } : null))
  const [scenarioId, setScenarioId] = useState<number | undefined>(() => Number(params.get('scenario')) || undefined)
  const [context, setContext] = useState<Record<string, unknown> | null>(null)
  const askRef = useRef<((text: string) => void) | null>(null)
  const createdRef = useRef<string | undefined>(undefined)
  // the chat this page created for the first message; the route only catches up a moment later
  const [createdId, setCreatedId] = useState<string | undefined>(undefined)

  // the pane reports its state on every render; only a real change may re-render this page
  const onContext = useCallback((c: Record<string, unknown> | null) => setContext((prev) => (JSON.stringify(prev) === JSON.stringify(c) ? prev : c)), [])
  const closePane = useCallback(() => {
    setPane(null)
    setScenarioId(undefined)
    setContext(null)
  }, [])

  const openPane = useCallback((b: PaneBlock) => {
    if (!(b.pane in PANES)) return
    const sid = typeof b.props.scenario_id === 'number' ? b.props.scenario_id : undefined
    if (sid) setScenarioId(sid)
    setPane((p) => ({ kind: b.pane as PaneKind, props: b.props, rev: (p?.rev ?? 0) + 1 }))
  }, [])

  // keep the URL in step with the pane
  useEffect(() => {
    const want = pane ? PANES[pane.kind].param : null
    const have = params.get('pane')
    const wantScenario = pane && scenarioId ? String(scenarioId) : null
    if (want === have && wantScenario === params.get('scenario')) return
    const next = new URLSearchParams(params)
    if (want) next.set('pane', want)
    else next.delete('pane')
    if (wantScenario) next.set('scenario', wantScenario)
    else next.delete('scenario')
    setParams(next, { replace: true })
  }, [pane, scenarioId, params, setParams])

  // another chat is another conversation: the pane (and what it knew) belongs to the old one
  const lastId = useRef(id)
  useEffect(() => {
    if (lastId.current === id) return
    lastId.current = id
    if (id !== createdRef.current) closePane()
  }, [id, closePane])

  const newChat = () => {
    setDrawer(false)
    closePane()
    if (!id) setPaneKey((k) => k + 1)
    navigate('/copilot')
  }

  const isWizard = pane?.kind === 'dss_wizard'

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
        <ChatPane
          key={paneKey}
          conversationId={id}
          onCreated={(cid) => {
            createdRef.current = cid
            setCreatedId(cid)
            navigate(`/copilot/${cid}${params.toString() ? `?${params}` : ''}`, { replace: true })
          }}
          onPane={openPane}
          context={context}
          askRef={askRef}
        />
      </section>
      {pane && (
        <aside aria-label={PANES[pane.kind].title} className="bg-background border-foreground/25 z-40 flex min-h-0 flex-col border-l max-md:fixed max-md:inset-x-0 max-md:top-[53px] max-md:bottom-0 md:w-[48%] md:max-w-3xl md:min-w-[26rem]">
          <div className="bg-card flex items-center gap-2 border-b px-4 py-2">
            <h2 className="flex-1 text-sm font-semibold">{PANES[pane.kind].title}</h2>
            <button type="button" aria-label="Close the pane" onClick={closePane} className="hover:bg-secondary rounded-md p-1.5">
              <IconX size={16} aria-hidden />
            </button>
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto p-4">
            {isWizard && (
              <DssWizard
                props={pane.props}
                rev={pane.rev}
                scenarioId={scenarioId}
                conversationId={id ?? createdId}
                onScenario={setScenarioId}
                onContext={onContext}
                onAsk={(text) => askRef.current?.(text)}
              />
            )}
          </div>
        </aside>
      )}
    </div>
  )
}
