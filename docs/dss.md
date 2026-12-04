# Decision Support System builder

A stakeholder builds a decision, picks the weights and judgments, and gets a ranking with every
calculation shown. Scenarios, judgments and runs are saved in SQLite (`007_dss.sql`). The engine
(`app/src/services/dss/engine.rs`) is pure: spec and judgments in, result and trace out. The UI draws the
trace and never recomputes it. AI only proposes; it never calculates.

## Model

- **Alternatives**: rows of one resource kind (`suppliers`, `models`, `sites`) or typed in by hand.
- **Criteria**: *measured* (a metric of the resource, values copied into the spec so a saved decision keeps
  the numbers it was made with) or *judged* (alternatives compared pairwise). Each has a direction, benefit or cost.
- **Sub-criteria**: a criterion can have a `parent`, to any depth. A criterion with children is a *group*: it holds no values
  and is not compared on the alternatives itself. Only leaves score the alternatives. Each group of siblings is weighted on its own
  (its own AHP matrix and consistency check) and a leaf's overall weight is the product of the local weights down its path.
  At most 15 siblings per group; no parent loops. A flat list is a tree with one level.
- **Judgments**: `a_ij` on the Saaty scale, 1 to 9, reciprocals 1/2 to 1/9. Scope `criteria` compares the top-level criteria;
  `sub:<group id>` compares the children of a group; a leaf's id compares the alternatives under it. Stored as the upper triangle in spec order, so editing one cell
  is one row. A judgment on a measured criterion overrides that derived cell and is marked.
- **Runs**: every run keeps the spec, judgments, result and trace it used. One run per scenario can be marked final.

## Calculations (all in the trace)

| Step | Formula |
| --- | --- |
| AHP priorities | eigenvector by power iteration, or row means of the normalised matrix, or row geometric means |
| Consistency | `Aw`, `Aw/w`, `λmax`, `CI = (λmax - n)/(n - 1)`, `CR = CI/RI` (Saaty's RI), consistent when `CR <= 0.10`; names the worst pair and the value that would fit |
| Measured criterion as a matrix | `a_ij = v_i / v_j` (cost: inverted), clamped to 1/9..9; if a value is not positive, values are rescaled to 1..9 first |
| AHP synthesis | `score_i = sum_j w_j * local_ij` |
| TOPSIS | vector normalisation, weighted matrix, ideal and anti-ideal points, `C = d- / (d+ + d-)` |
| Weighted sum | benefit `x / max`, cost `min / x` |
| Tree weights | local weights per sibling group (AHP, direct or rank), `w_leaf = product of local weights along its path`; entropy and CRITIC weight the leaves directly and groups add up their leaves |
| Sensitivity | each weight moved by ±20% (others rescaled to sum 1); also the smallest change, up to 100%, that flips the winner |

## Weighting methods

`ahp` (pairwise criteria), `direct` (typed weights), `rank` (ROC, rank sum or rank reciprocal), `entropy` and
`critic` (from the data), `hybrid` (`α * subjective + (1 - α) * objective`, subjective = ahp, direct or rank,
objective = entropy or critic). The result also shows the other weightings and all three ranking methods side by side.

## API

All under `/api/dss`, behind login.

| Route | Purpose |
| --- | --- |
| `GET /resources`, `GET /resources/{kind}` | kinds; alternatives and metrics of one kind |
| `POST /preview` | evaluate `{spec, judgments}` without saving |
| `GET/POST /scenarios`, `GET/PATCH/DELETE /scenarios/{id}` | scenarios. POST takes a resource pick (`resource_kind`, `items`, `metrics`) or a full `spec`, plus optional own `criteria` (`[{label, direction}]`, judged pairwise) |
| `PUT /scenarios/{id}/judgments`, `DELETE ...?scope&i&j` | upsert or remove judgments |
| `POST /scenarios/{id}/run`, `GET /scenarios/{id}/runs`, `GET /runs/{id}`, `POST /runs/{id}/final` | runs |
| `GET /ai/status`, `POST /ai/suggest`, `/ai/judge`, `/ai/explain` | AI assist |

Result traces are tagged with `kind` (`weighting.kind`, `ranking_trace.kind`), not `method`, because the AHP trace has its own `method` field. A criteria tree gives `weighting.kind = "tree"` (one `levels[]` entry per sibling group, plus `leaves[]` with the path and factors of each leaf) and `hierarchy[]` lists every node with its local and global weight; `criteria[]` stays the leaves.

## AI assist

`suggest` proposes metrics from the goal, `judge` proposes pairwise judgments with a reason each (drafts, saved only when the user
accepts them, marked `source: ai`), `explain` writes a stakeholder summary. The model gets only the metric catalogue, the measured values of
the scope and the result summary. Its output is validated: unknown keys and ids are dropped, values snap to the Saaty scale.
Without a key, or when a call fails, each falls back to data (`via: "metrics"`): keyword-matched metrics, ratios of measured values, a template
summary. Judging a judged criterion or the criteria needs the model and says so.

## Chat

The `rank_options` tool ranks suppliers, models or sites by TOPSIS on measures and weights named in the question, and links to this page for the full decision.

### Building a decision in chat

Six more tools (`app/src/services/chat/dss_tools.rs`) let a stakeholder set up, judge and run a decision by talking. The flow keeps the
chat streaming: every step is a normal turn, there is no blocking dialog.

| Step | Tool | Saves? |
|---|---|---|
| 1. Draft | `propose_decision` (name, goal, kind, items, metrics, own criteria) | No. Shows options, criteria and an equal-weights preview |
| 2. Create | `create_decision` with `confirmed: true` | Yes, only after the user says yes in a later message |
| 3. Judge | `list_decisions` (what is open), `set_judgments` (one group at a time) | Records exactly what the user said |
| 4. Run | `run_decision` | Keeps a run, never final; says which groups were unjudged (counted as equal) |
| 5. Finalise | `mark_final_run` with `confirmed: true` | Yes, a separate step; replaces the earlier final run |

After each `set_judgments` the reply gives the pairs judged, the CR of the group and, when CR is above 0.10, the worst pair with the value the
other answers imply, then names the pairs still open. Scopes and items can be given by name ("criteria", "Support quality", "Lead time").

Safeguards: `create_decision` and `mark_final_run` refuse without `confirmed: true`, and the chat layer also refuses them in the same turn as
`propose_decision`, so the user always gets a message in between. The system prompt tells the model to record only what the user said.
The tools get the database through `chat::call_tool_with`; `call_tool` without one returns a clear error for the database tools.
Not in chat: the AI judge (`/api/dss/ai/judge`). The model proposes values from the user's words, and the AI buttons stay on the builder page.

### Decision wizard pane

Asking the Copilot to make a decision (choose, compare, rank, pick) opens a pane to the right of the chat (full screen on a phone). The model calls
`open_decision_wizard` once, with whatever the user already said (name, goal, kind, items, metrics, own criteria), and the web app turns the resulting
`pane` block into the pane. The pane URL is `/copilot/:id?pane=dss&scenario=N`, so a reload brings it back.

| Phase | What shows | Saved? |
|---|---|---|
| Draft (steps Goal, Options, Criteria) | Small forms, kept in `sessionStorage` | No. The **Create decision** button is the user's confirmation |
| Saved (steps Goal to Results) | `ScenarioBuilder` (the `/dss/:id` page's builder) inside the pane, autosaved | Yes, as on the builder page |

The pane and the chat talk both ways:

- **Pane to chat.** Every question carries `context`: the step, the draft or the saved decision (options, criteria, each pairwise group with its judged count, CR and
  worst pair). `llm::pane_context` adds it to the system prompt as data, so "what does 5 mean here?" or "why is my CR high?" is answered about the pair on screen.
  **Ask Copilot** buttons send a prefilled question for the current step or group.
- **Chat to pane.** `update_wizard` fills the draft, moves to a step, or sends `suggestions` for a group (needs `scenario_id`; names are resolved to ids, values must be on 1/9 to 9 and are snapped to the nearest Saaty scale value).
  Tools return a `pane` block with `action` `open` or `update`; the pane has to merge each one (`rev` changes every time).

Options need not come from the data. After a scenario answer and a few strategies in the chat, "create a DSS for these" makes the model open the wizard with
`kind: "custom"`, the strategies as `items` and its own criteria (for example cost, risk, speed); the pane shows them as typed options and the user judges them pair by pair.

Without a language model the keyword planner answers the **Ask Copilot** step questions from fixed text (`wizard_help` in `chat.rs`) and says that drafting values needs a model.

Pairwise values come either way and the user keeps control. A Copilot suggestion is a draft with its reason: accept (saved as `source: ai`, reason as the note), change the value
first (then `manual`), or reject. Typing a value in the matrix is always possible, and the existing "AI suggest judgments" button still works. When the user states a value in words,
the model records it with `set_judgments`; the web app reloads the decision after any decision tool ran.

The chat-only flow (`propose_decision` to `mark_final_run`) stays for API clients and for users who ask to do it all in chat; the prompt prefers the pane. While a pane is open the prompt
tells the model not to call `propose_decision` or `create_decision`.

To add another pane: a `Block::Pane` with a new `pane` name from a tool, one entry in `PANES` in `web/src/pages/Copilot.tsx`, and a component that takes `props`, `rev` and `onContext`.

### The Copilot knows the whole decision

Five more chat tools (`app/src/services/chat/dss_advice.rs`) let the Copilot explain the method, read a decision, judge it and improve it. None of them calculates anything the engine does not.

| Tool | Does | Saves? |
|---|---|---|
| `dss_knowledge` | Looks up the method: BM25 keyword search over `app/src/services/dss/knowledge.md` (AHP, Saaty scale, CR and how to fix it, criteria and sub-criteria design, weighting and ranking methods, sensitivity, improvement checklist, common mistakes, how the builder works). The model answers from the passages and names the section | No |
| `get_decision` | The whole decision as JSON: goal, options, criteria tree with local and overall weights, every pairwise group (judged, CR, worst pair), ranking, winner gap, weights that flip the winner, warnings. Takes `scenario_id` or `draft_id` | No |
| `get_runs` | Lists the runs of a decision (newest first, which is final), or compares up to four side by side: winner, ranking with scores, criteria weights, judgments used. A decision can be run any number of times (`run_decision` keeps every run) | No |
| `review_decision` | Findings computed from the spec, judgments and the live result, most serious first, each with a suggestion: too few or too many criteria, one-child groups, deep trees, look-alike criteria, suspect directions, CR above 0.10, missing judgments, extreme values, no reasons, a dominant or negligible weight, a close or fragile winner, no run yet. For a draft it checks the structure only | No |
| `propose_criteria` | A criteria tree of any depth (a `parent` is the label of an existing criterion or one earlier in the list). It arrives in the pane as a "Copilot proposes N criteria" card; the user adds all, rejects one or discards | Only when the user accepts |

Why not a vector store: the knowledge is a few dozen kilobytes of curated text, so keyword retrieval is exact enough and needs no embedding service or extra index. If the corpus grows to hundreds of pages, swap `knowledge::search` for embeddings; the tool stays the same.

**The conversation's decision.** A draft is stored on the server (`011_dss_drafts.sql`, `app/src/services/dss/drafts.rs`, `GET/POST /api/dss/drafts`, `GET/PUT /api/dss/drafts/{id}`) and linked to the conversation; creating the decision links the scenario to the draft. The chat request carries `conversation_id`, and the server puts the conversation's current decision (the draft, or the scenario it became) in the system prompt. So "what do you think of my criteria?" is answered about the right decision with the pane closed, after a reload, and many turns later. The pane also sends its live state (`context`), which carries `draft_id`.

**Own criteria with sub-criteria.** `NewCriterion.parent` (label or id, earlier in the list) makes a sub-criterion when creating a decision; the parent becomes a group. A measured criterion cannot be a parent. In the draft and in `DssList` the own criteria rows have an "Under" select.

**What it tells users it can do.** The section "What the Copilot can do with decisions" in `knowledge.md` is the single list of capabilities and limits (can on its own, can when asked, needs its own yes, cannot). The system prompt tells the model to answer "what can you do" from it through `dss_knowledge`, and to say plainly when a request is outside it (change the method, edit or delete criteria, alternatives or a decision, delete runs). Keep that section in step with the tools: a new tool or a new limit means a new line there.

### Running summary of the conversation

After each answer the server returns `summary` (in the `done` reply): the earlier summary compacted together with the last exchange. A model writes it (at most about 160 words, one extra call); without a model, or when the call fails, `llm::rule_summary` appends one line per exchange and drops the oldest first (at most 1800 characters). The client keeps it and sends it with the next question; with a summary only the last 4 turns are sent as they were said (8 without). It is stored on the assistant message (`chat_messages.summary`) so a reloaded chat carries on from it. It is for the model only and is not shown in the chat.
