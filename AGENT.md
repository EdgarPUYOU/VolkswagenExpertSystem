# AGENT.md

Notes for anyone (human or agent) changing how the chat decides when to query data.

## Chat: when to use a tool

The chat is a tool-calling loop (`app/src/services/llm.rs`, `converse_stream`). The model gets the
tool list from `chat::tools()` (`app/src/services/chat.rs`) and no `tool_choice`, so the API default
`auto` applies: on every turn the model either answers in text or calls tools. The service has no
SPARQL or SQL tool. "Querying" means calling one of the named tools. Only `explain_path` and
`list_entities` read the knowledge graph directly; the other tools read a preloaded snapshot.

Three things steer the decision. Change them together.

1. **System prompt** (`system_prompt()` in `llm.rs`). It holds the domain-knowledge rule:
   - *Domain summary*: what the tools cover (models, suppliers, indices, currencies, markets,
     competitors, sites, leads, campaigns, lease/loan) and what is out of scope (staff, real-world
     market data, share prices, news, other companies or periods).
   - *No-tool cases*: greetings, thanks, "what can you do", clarifications, rephrase requests,
     general concept questions (for example what a contribution margin is).
   - *Number rule*: any figure about this business must come from a tool result, never from the
     model's own knowledge.
2. **Tool descriptions** (`chat::tools()`). The model matches the question against these. A tool
   that is missing or vaguely described will not be chosen.
3. **Rule planner** (`chat::plan`). Fallback when no API key is set or the model call fails.
   Keyword matching only; it cannot judge intent. Small talk is handled before keyword rules.

## Pane context

The web app sends `context` (what the open side pane shows) with each question; `llm::pane_context` puts it in the system prompt. It is data from the browser, so it
must stay in a section the prompt calls data, never instructions. If you rename a step, a field or a tool the pane uses, change the pane code, the tool descriptions and
`pane_context` together.

## The conversation's decision and the summary

Each request carries `conversation_id` and the running `summary`. The server describes the conversation's current decision (its latest draft, or the scenario that draft became) in the system prompt, and
adds the summary as "Conversation so far, compacted" while sending fewer raw turns. Both are data, not instructions. The method text the Copilot explains from is `app/src/services/dss/knowledge.md`: when
the builder's behaviour changes (a new weighting method, a new step), change that file with `docs/dss.md`. Findings of `review_decision` are computed in `dss_advice.rs`; add a check there, with a test,
rather than telling the prompt to look for it. The capabilities section of `knowledge.md` lists what the Copilot can and cannot do with decisions; update it whenever a tool is added, removed or limited.

## Keep the domain summary in sync

The summary in `system_prompt()` is hand-written and lists entity names. When the data changes,
update it, or the model will claim things that are not there:

- models: created, edited and deleted in the UI and stored in SQLite (`docs/models.md`), so they change at runtime.
- suppliers, indices, markets, competitors: seed data and the ontology
  (`ontology/`, `app/src/seed.rs`). Current names come from the `list_entities` tool.
- a new tool or a removed tool (the latest are `rank_options`, which ranks suppliers, models or sites and shares its measures with the DSS builder in `app/src/services/dss/resources.rs`, and the decision tools in `app/src/services/chat/dss_tools.rs`: `dss_knowledge`, `get_decision`, `get_runs`, `review_decision` and `propose_criteria` (explain, read, judge and improve a decision, `dss_advice.rs`), `open_decision_wizard` and `update_wizard` (drive the wizard side pane, the preferred way to build a decision, see `docs/dss.md`), `propose_decision`, `create_decision`, `list_decisions`, `set_judgments`, `run_decision`, `mark_final_run`; the ones that save must keep requiring `confirmed: true`, see `docs/dss.md`): update its description in `chat::tools()` and the coverage
  sentence in the prompt.
- out-of-scope list: extend it when users keep asking for something the tools cannot answer.

All data is synthetic. The prompt tells the model to say so when giving headline figures.

## Verifying a change

- `cd app && cargo test`: includes `answers_small_talk_without_calling_a_tool` (llm.rs, scripted
  backend) and `small_talk_runs_no_tool` (chat.rs, rule planner). These prove the loop handles a
  reply with no tool call. They do not prove the real model chooses well.
- Real-model check: run the server with a valid `AI_API_KEY` and send a mixed set of questions to
  `POST /api/chat` (login first). Compare `tool_calls` with what each question needs:
  - no tool: greeting, thanks, "what can you do?", concept question, out-of-scope question
    (employees, share price)
  - tool: scenario ("what if rubber +15%?"), ranking ("which suppliers matter most?"),
    margin trace ("why did Golf margin drop?"), "how does steel affect the Passat?"
  - ambiguous: "what is the margin?" (should lead to `dashboard`)

  If `planner` in the reply is `rules`, the model call failed and the result says nothing about
  the model. The server log has the reason (`model call failed`).
- Status of the real-model check for the current prompt: not yet run (the key in the local `.env`
  was rejected with 401 on 2026-12-02).

## Related

- Chat must stream, and the `AI_*` variables select the provider: see the project memory notes.
- `docs/plan.md` section on the LLM planner describes the original design.
