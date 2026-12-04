# Models: create, edit, delete

Vehicle models are managed in the web UI (Portfolio page) and stored in SQLite. Everything else
(finance, market, sales, DSS, chat, graph explain) reads them from the knowledge graph as before.

## Where a model lives

| Data | Table |
|---|---|
| Existence | `models` |
| Brand, powertrain, markets, components, competitors, interests, uses, seats, CO2, segment, rating | `model_triples` (one asserted triple per row) |
| Price, planned and produced units | `model_facts` |
| Non-material cost per vehicle | `model_cost` |
| Capacity, planned units per market | `model_capacity`, `sales_plan` |
| Seed inputs: target margin, capacity factor | `model_facts.target_margin`, `model_facts.capacity_factor` (migration `009`; empty means the default) |
| Profit-center budget and actuals | `budget`, `actuals`, recomputed from the models after every write |

On the first start after migration `008_models`, `models::import_once` copies every model out of the
Turtle files. From then on the tables win: `models::sync` (called by `Kg::load`) removes the Turtle
triples of those models and writes the table contents into the graph `graph/models`. Models deleted
in the UI stay listed in `model_seed`, so their Turtle triples stay hidden after a restart.

## API

`GET /api/models/options`, `GET /api/models/{id}`, `POST /api/models`, `PUT /api/models/{id}`,
`DELETE /api/models/{id}`. `{id}` is the local name (`Golf`). A write validates, changes the tables in
one transaction, then `Kg::rebuild` rebuilds the graph and swaps it in (about 0.25 s). Mistakes return 400.

A model needs a brand with a profit centre, a powertrain, at least one market and one component, and a
price above zero. A model that a saved DSS decision still lists cannot be deleted.

## Limits

- The id never changes after create. To rename, change the label.
- Budget and actuals are recomputed in full after every write (`seed::refresh_budget_actuals`), so they follow the portfolio. Actuals keep their small seeded wobble.
- A finance reseed keeps the non-material cost of models that have no target margin (the ones created in the UI).
- Rule `rules/05_model_contracts.ru` links contracts to a new model through its components.

## Chat

The chat prompt no longer lists model names or a model count. The model must call `list_entities`
(kind `models`) for the current models. `the_prompt_does_not_freeze_the_model_list` guards this.
Checked against a real model: it listed 16 models after one was added and traced the new model's margin.
