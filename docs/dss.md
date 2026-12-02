# Decision Support System builder

A stakeholder builds a decision, picks the weights and judgments, and gets a ranking with every
calculation shown. Scenarios, judgments and runs are saved in SQLite (`007_dss.sql`). The engine
(`app/src/services/dss/engine.rs`) is pure: spec and judgments in, result and trace out. The UI draws the
trace and never recomputes it. AI only proposes; it never calculates.

## Model

- **Alternatives**: rows of one resource kind (`suppliers`, `models`, `sites`) or typed in by hand.
- **Criteria**: *measured* (a metric of the resource, values copied into the spec so a saved decision keeps
  the numbers it was made with) or *judged* (alternatives compared pairwise). Each has a direction, benefit or cost.
- **Judgments**: `a_ij` on the Saaty scale, 1 to 9, reciprocals 1/2 to 1/9. Scope `criteria` compares criteria;
  a criterion id compares alternatives under it. Stored as the upper triangle in spec order, so editing one cell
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

Result traces are tagged with `kind` (`weighting.kind`, `ranking_trace.kind`), not `method`, because the AHP trace has its own `method` field.

## AI assist

`suggest` proposes metrics from the goal, `judge` proposes pairwise judgments with a reason each (drafts, saved only when the user
accepts them, marked `source: ai`), `explain` writes a stakeholder summary. The model gets only the metric catalogue, the measured values of
the scope and the result summary. Its output is validated: unknown keys and ids are dropped, values snap to the Saaty scale.
Without a key, or when a call fails, each falls back to data (`via: "metrics"`): keyword-matched metrics, ratios of measured values, a template
summary. Judging a judged criterion or the criteria needs the model and says so.

## Chat

The `rank_options` tool ranks suppliers, models or sites by TOPSIS on measures and weights named in the question, and links to this page for the full decision.
