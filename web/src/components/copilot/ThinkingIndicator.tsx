import { useEffect, useState } from 'react'

/** Shown while the model has not finished. The verbs change every couple of seconds so a slow answer still looks alive. */
const VERBS = ['Thinking', 'Finagling', 'Pondering', 'Cogitating', 'Weighing it up', 'Connecting the dots', 'Crunching', 'Untangling', 'Simmering', 'Mulling it over', 'Consulting the graph', 'Reticulating splines']

/** What a running tool is doing, in plain words. Anything else shows its own name. */
const TOOL_LABELS: Record<string, string> = {
  run_scenario: 'Running the scenario',
  combined_scenario: 'Running the combined scenario',
  rank_options: 'Ranking the options',
  explain_path: 'Tracing the graph',
  list_entities: 'Looking things up',
  margin_trace: 'Tracing the margin',
  dashboard: 'Reading the dashboard',
  open_decision_wizard: 'Opening the decision wizard',
  update_wizard: 'Updating the wizard',
  dss_knowledge: 'Reading the decision guide',
  get_decision: 'Reading the decision',
  get_runs: 'Comparing runs',
  review_decision: 'Reviewing the decision',
  propose_criteria: 'Drafting criteria',
  propose_decision: 'Drafting the decision',
  create_decision: 'Saving the decision',
  set_judgments: 'Recording judgments',
  run_decision: 'Running the decision',
  mark_final_run: 'Marking the final run',
  list_decisions: 'Listing decisions',
}

const toolLabel = (tool: string) => TOOL_LABELS[tool] ?? `Running ${tool.replace(/_/g, ' ')}`

/** `label` replaces the rotating verbs and the tool name, for example while a request is being retried. */
export function ThinkingIndicator({ tool, label: fixed }: { tool?: string; label?: string }) {
  const [seconds, setSeconds] = useState(0)
  const [verb, setVerb] = useState(() => Math.floor(Math.random() * VERBS.length))
  useEffect(() => {
    const clock = setInterval(() => setSeconds((s) => s + 1), 1000)
    const words = setInterval(() => setVerb((v) => (v + 1) % VERBS.length), 2200)
    return () => {
      clearInterval(clock)
      clearInterval(words)
    }
  }, [])
  const label = fixed ?? (tool ? toolLabel(tool) : VERBS[verb])
  return (
    <div role="status" aria-live="polite" className="text-muted-foreground flex items-center gap-2 px-1 text-sm">
      <span aria-hidden className="border-foreground/20 border-t-foreground/60 size-3.5 animate-spin rounded-full border-2 motion-reduce:animate-none" />
      <span>{label}…</span>
      {seconds >= 3 && <span className="text-xs tabular-nums opacity-70">{seconds}s</span>}
    </div>
  )
}
