import { IconArrowUp, IconPlayerStopFilled, IconRefresh } from '@tabler/icons-react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent } from 'react'
import { BlockView } from '@/components/chat/BlockView'
import { Markdown } from '@/components/chat/Markdown'
import { ThinkingIndicator } from './ThinkingIndicator'
import { Button } from '@/components/ui/button'
import { api, streamChat, type ChatBlock, type ChatStreamEvent, type StoredMessage } from '@/lib/api'

interface Streaming {
  text: string
  blocks: ChatBlock[]
  tool?: string
  /** The connection dropped before anything arrived and the question is being sent again. */
  retrying?: boolean
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms))

const GREETING = 'Ask me about cost, margin, contracts or suppliers. I run the same analyses as the pages and show the numbers here.'

type PaneBlock = Extract<ChatBlock, { type: 'pane' }>

/** Tools that change a saved decision: the open wizard pane must reload it afterwards. */
const DSS_TOOLS = ['create_decision', 'set_judgments', 'run_decision', 'mark_final_run']

export function ChatPane({
  conversationId,
  onCreated,
  onPane,
  context,
  askRef,
}: {
  conversationId?: string
  onCreated: (id: string) => void
  /** A tool asked for a side pane (or the user pressed the chip that reopens it). */
  onPane?: (block: PaneBlock) => void
  /** What the open pane shows, sent with each question so the model can explain it. */
  context?: Record<string, unknown> | null
  /** Lets the pane send a question as if the user typed it. */
  askRef?: { current: ((text: string) => void) | null }
}) {
  const qc = useQueryClient()
  const [messages, setMessages] = useState<StoredMessage[]>([])
  const [loading, setLoading] = useState(!!conversationId)
  const [loadError, setLoadError] = useState(false)
  const [input, setInput] = useState('')
  const [busy, setBusy] = useState(false)
  const [stream, setStream] = useState<Streaming | null>(null)
  const abortRef = useRef<AbortController | null>(null)
  // the running summary of this conversation: what the last answer came back with
  const summaryRef = useRef('')
  // saving the last answer; it waits for the summary, which arrives after the answer is already on screen
  const settleRef = useRef<Promise<void>>(Promise.resolve())
  const contextRef = useRef(context)
  useEffect(() => {
    contextRef.current = context
  }, [context])
  // the conversation this pane just created: its route change must not reload (and wipe) the live stream
  const ownedRef = useRef<string | undefined>(undefined)
  const endRef = useRef<HTMLDivElement>(null)
  const status = useQuery({ queryKey: ['chat-status'], queryFn: api.chatStatus })

  useEffect(() => {
    if (conversationId && conversationId === ownedRef.current) return
    abortRef.current?.abort()
    abortRef.current = null
    setBusy(false)
    setStream(null)
    setLoadError(false)
    summaryRef.current = ''
    if (!conversationId) {
      setMessages([])
      setLoading(false)
      return
    }
    let cancelled = false
    setLoading(true)
    api
      .conversation(conversationId)
      .then((d) => {
        if (cancelled) return
        setMessages(d.messages)
        summaryRef.current = [...d.messages].reverse().find((m) => m.summary)?.summary ?? ''
      })
      .catch(() => !cancelled && (setMessages([]), setLoadError(true)))
      .finally(() => !cancelled && setLoading(false))
    return () => {
      cancelled = true
    }
  }, [conversationId])

  useEffect(() => () => abortRef.current?.abort(), [])

  useEffect(() => {
    endRef.current?.scrollIntoView({ block: 'end' })
  }, [messages, stream, loading])

  // Charts and tables grow after they are added, so scrolling once per update leaves the status line below the fold.
  // While a reply is coming the chat stays at the bottom, unless the user scrolled up to read something.
  const scrollRef = useRef<HTMLDivElement>(null)
  const contentRef = useRef<HTMLDivElement>(null)
  const pinned = useRef(true)
  const onScroll = () => {
    const el = scrollRef.current
    if (el) pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 160
  }
  useEffect(() => {
    const content = contentRef.current
    if (!busy || !content || typeof ResizeObserver === 'undefined') return
    pinned.current = true
    const watch = new ResizeObserver(() => {
      const el = scrollRef.current
      if (el && pinned.current) el.scrollTo({ top: el.scrollHeight })
    })
    watch.observe(content)
    return () => watch.disconnect()
  }, [busy])

  const persist = async (id: string, m: StoredMessage) => {
    try {
      await api.saveMessage(id, m)
    } catch {
      /* the answer is still on screen; only the history copy is lost */
    }
  }

  /**
   * Ask a question. With `retryAt` (the index of a failed or degraded answer) the same question is asked again:
   * that answer is dropped, the question stays where it was and is not stored twice.
   */
  async function send(text: string, retryAt?: number) {
    const message = text.trim()
    if (!message || busy || loading) return
    await settleRef.current
    const retrying = retryAt !== undefined
    if (!retrying) setInput('')
    const userMsg: StoredMessage = { role: 'user', text: message }
    // earlier turns for the model; failed answers and keyword fallbacks are left out
    const before = retrying ? messages.slice(0, retryAt - 1) : messages
    const history = before.filter((m) => !m.error && !m.degraded).slice(-8).map((m) => ({ role: m.role, content: m.text }))
    setMessages((m) => (retrying ? m.slice(0, retryAt) : [...m, userMsg]))
    setBusy(true)
    setStream({ text: '', blocks: [] })
    const ctrl = new AbortController()
    abortRef.current = ctrl

    let id = conversationId
    if (!id) {
      try {
        id = (await api.createConversation()).id
        ownedRef.current = id
        onCreated(id)
      } catch {
        /* chat works without history */
      }
    }
    if (id && !retrying) await persist(id, userMsg)
    void qc.invalidateQueries({ queryKey: ['conversations'] })

    const acc: { text: string; blocks: ChatBlock[]; final: StoredMessage | null; paned: boolean; summary?: string } = { text: '', blocks: [], final: null, paned: false }
    let release!: () => void
    const released = new Promise<void>((r) => (release = r))
    const onEvent = (ev: ChatStreamEvent) => {
      if (ctrl.signal.aborted) return
      switch (ev.type) {
        case 'text':
          acc.text += ev.delta
          setStream((s) => ({ text: (s?.text ?? '') + ev.delta, blocks: s?.blocks ?? [] }))
          break
        case 'tool':
          setStream((s) => ({ text: s?.text ?? '', blocks: s?.blocks ?? [], tool: ev.name }))
          break
        case 'blocks':
          acc.blocks = [...acc.blocks, ...ev.blocks]
          for (const b of ev.blocks) {
            if (b.type !== 'pane') continue
            acc.paned = true
            onPane?.(b)
          }
          setStream((s) => ({ text: s?.text ?? '', blocks: [...(s?.blocks ?? []), ...ev.blocks] }))
          break
        case 'reset':
          acc.text = ''
          acc.blocks = []
          setStream({ text: '', blocks: [] })
          break
        case 'done':
          acc.final = { role: 'assistant', text: ev.reply.text, blocks: ev.reply.blocks, tool_calls: ev.reply.tool_calls, summary: ev.reply.summary ?? null, degraded: ev.reply.degraded }
          // the rule planner (and a model failure that falls back to it) sends its blocks only here, not as events
          if (!acc.paned) for (const b of ev.reply.blocks) if (b.type === 'pane') onPane?.(b)
          release()
          break
        case 'summary':
          acc.summary = ev.summary
          break
        case 'error':
          acc.final = { role: 'assistant', text: ev.message, error: true }
          release()
          break
      }
    }
    let reply: StoredMessage | null = null
    let failure: unknown = null
    const run = () => streamChat(message, history, onEvent, ctrl.signal, { context: contextRef.current, conversationId: id, summary: summaryRef.current || undefined })
    const nothingYet = () => !acc.final && !acc.text && acc.blocks.length === 0
    // the stream goes on after `done` (the summary follows); the chat only waits for the answer itself
    const streaming = (async () => {
      try {
        try {
          await run()
          if (nothingYet()) throw new Error('The answer stream ended without a reply.')
        } catch (e) {
          // a dropped connection before anything arrived: one more try on its own, before bothering the user
          if (ctrl.signal.aborted || !nothingYet()) throw e
          setStream({ text: '', blocks: [], retrying: true })
          await sleep(1200)
          if (ctrl.signal.aborted) throw e
          setStream({ text: '', blocks: [] })
          await run()
        }
      } catch (e) {
        failure = e
      } finally {
        release()
      }
    })()
    await released
    try {
      if (failure) throw failure
      reply =
        acc.final ??
        (acc.text || acc.blocks.length > 0
          ? { role: 'assistant', text: acc.text, blocks: acc.blocks }
          : { role: 'assistant', text: 'The answer stream ended without a reply.', error: true })
    } catch (e) {
      // Stop keeps what was already written; a real failure becomes an error message
      if (ctrl.signal.aborted) {
        if (acc.text || acc.blocks.length > 0) reply = { role: 'assistant', text: acc.text, blocks: acc.blocks }
      } else {
        reply = { role: 'assistant', text: e instanceof Error ? e.message : 'Something went wrong.', error: true }
      }
    }
    if (abortRef.current === ctrl) {
      if (reply) {
        const r = reply
        if (r.summary) summaryRef.current = r.summary
        if (r.tool_calls?.some((c) => DSS_TOOLS.includes(c.name))) void qc.invalidateQueries({ queryKey: ['dss'] })
        setMessages((m) => [...m, r])
        settleRef.current = (async () => {
          await streaming
          const full = acc.summary ? { ...r, summary: acc.summary } : r
          if (full.summary) summaryRef.current = full.summary
          if (id && !r.error) await persist(id, full)
          void qc.invalidateQueries({ queryKey: ['conversations'] })
        })()
      }
      abortRef.current = null
      setStream(null)
      setBusy(false)
    }
  }

  useEffect(() => {
    if (askRef) askRef.current = (text) => void send(text)
  })

  const stop = () => abortRef.current?.abort()

  const onSubmit = (e: FormEvent) => {
    e.preventDefault()
    void send(input)
  }
  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault()
      void send(input)
    }
  }

  const empty = !loading && messages.length === 0 && !busy

  return (
    <div className="bg-foreground/10 flex h-full min-h-0 flex-1 flex-col">
      <div ref={scrollRef} onScroll={onScroll} className="flex-1 overflow-y-auto">
        <div ref={contentRef} className="mx-auto flex min-h-full w-full max-w-3xl flex-col gap-4 px-4 py-6">
          {loading && <p className="text-muted-foreground text-sm">Loading chat…</p>}
          {loadError && <p className="text-destructive text-sm">Could not load this chat. It may have been deleted.</p>}
          {empty && !loadError && (
            <div className="my-auto space-y-5 py-10 text-center">
              <h1 className="text-2xl font-semibold">Copilot</h1>
              <p className="text-muted-foreground mx-auto max-w-md text-sm">{GREETING}</p>
              {status.data && (
                <div className="flex flex-wrap justify-center gap-2">
                  {status.data.suggestions.map((s) => (
                    <Button key={s} variant="outline" size="sm" className="h-auto max-w-xs py-1.5 text-left text-xs whitespace-normal" onClick={() => void send(s)}>
                      {s}
                    </Button>
                  ))}
                </div>
              )}
            </div>
          )}
          {messages.map((m, i) =>
            m.role === 'user' ? (
              <div key={i} className="flex justify-end">
                <div className="bg-primary text-primary-foreground max-w-[85%] rounded-2xl px-4 py-2.5 text-sm whitespace-pre-wrap shadow-sm">{m.text}</div>
              </div>
            ) : (
              <div key={i} className="bg-card space-y-2 rounded-2xl border border-foreground/25 px-4 py-3 text-sm shadow-sm">
                {m.error ? <p className="text-destructive whitespace-pre-wrap">{m.text}</p> : <Markdown>{m.text}</Markdown>}
                {(m.error || m.degraded) && i === messages.length - 1 && messages[i - 1]?.role === 'user' && (
                  <div className="flex flex-wrap items-center gap-2">
                    <Button size="sm" variant="outline" disabled={busy} onClick={() => void send(messages[i - 1].text, i)}>
                      <IconRefresh /> {m.error ? 'Retry' : 'Try again with the AI'}
                    </Button>
                    <span className="text-muted-foreground text-xs">{m.error ? 'Asks the same question again.' : 'This answer came from keyword matching because the AI could not be reached.'}</span>
                  </div>
                )}
                {m.blocks?.map((b, j) => <BlockView key={j} block={b} onPane={onPane} />)}
                {m.tool_calls && m.tool_calls.length > 0 && (
                  <details className="text-muted-foreground text-xs">
                    <summary className="cursor-pointer">How this was answered</summary>
                    {m.tool_calls.map((c, k) => (
                      <pre key={k} className="mt-1 overflow-x-auto rounded border p-1.5 text-[11px]">{c.name}({JSON.stringify(c.args)})</pre>
                    ))}
                  </details>
                )}
              </div>
            ),
          )}
          {busy && stream && (stream.text || stream.blocks.length > 0) && (
            <div className="bg-card space-y-2 rounded-2xl border border-foreground/25 px-4 py-3 text-sm shadow-sm">
              {stream.text && (
                <>
                  <Markdown>{stream.text}</Markdown>
                  <span aria-hidden className="bg-foreground/50 inline-block h-3.5 w-1.5 animate-pulse align-text-bottom" />
                </>
              )}
              {stream.blocks.map((b, j) => <BlockView key={j} block={b} onPane={onPane} />)}
            </div>
          )}
          {/* the status of the reply in the flow of the chat: from the question to the last word, also after charts arrive and the text is still being written */}
          {busy && (
            <div className="px-1">
              <ThinkingIndicator tool={stream?.tool} label={stream?.retrying ? 'Connection lost, trying again' : undefined} />
            </div>
          )}
          <div ref={endRef} />
        </div>
      </div>
      <div className="px-4 pt-2 pb-8">
        <form onSubmit={onSubmit} className="bg-card border-foreground/30 focus-within:ring-ring/50 focus-within:border-foreground/50 mx-auto flex w-full max-w-3xl items-end gap-2 rounded-2xl border-2 p-3 shadow-lg focus-within:ring-2">
          <textarea
            className="max-h-56 min-h-14 flex-1 resize-none bg-transparent px-2 py-1.5 text-sm outline-none"
            placeholder="Ask about margin, contracts, suppliers… (Shift+Enter for a new line)"
            aria-label="Your question"
            name="question"
            rows={2}
            value={input}
            onChange={(e) => setInput(e.target.value)}
            onKeyDown={onKeyDown}
            autoFocus
          />
          {busy ? (
            <Button type="button" size="icon" aria-label="Stop" onClick={stop}>
              <IconPlayerStopFilled size={16} aria-hidden />
            </Button>
          ) : (
            <Button type="submit" size="icon" aria-label="Send" disabled={input.trim() === '' || loading}>
              <IconArrowUp size={16} aria-hidden />
            </Button>
          )}
        </form>
        <p className="text-muted-foreground mx-auto mt-1.5 max-w-3xl text-center text-xs">
          {status.data ? (status.data.llm ? 'Language model with tools' : 'Keyword matching, no language model connected') : ' '}
        </p>
      </div>
    </div>
  )
}
