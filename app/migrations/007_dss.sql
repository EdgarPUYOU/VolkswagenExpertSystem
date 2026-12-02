-- Decision Support System builder.
-- A scenario holds the decision definition (alternatives, criteria, methods) as JSON.
-- Pairwise judgments are rows so a single cell can be edited and diffed.
-- Every run is kept with the spec and judgments it used, so a past decision can be explained later.
CREATE TABLE dss_scenarios (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    name          TEXT NOT NULL,
    goal          TEXT NOT NULL DEFAULT '',
    resource_kind TEXT NOT NULL DEFAULT 'custom',
    spec_json     TEXT NOT NULL,
    created_at    TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at    TEXT NOT NULL DEFAULT (datetime('now'))
);

-- scope is 'criteria' or a criterion id; item_a < item_b, value = a_ab on the Saaty scale
CREATE TABLE dss_judgments (
    scenario_id INTEGER NOT NULL REFERENCES dss_scenarios(id) ON DELETE CASCADE,
    scope       TEXT NOT NULL,
    item_a      TEXT NOT NULL,
    item_b      TEXT NOT NULL,
    value       REAL NOT NULL,
    source      TEXT NOT NULL DEFAULT 'manual',
    note        TEXT,
    updated_at  TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (scenario_id, scope, item_a, item_b)
);

CREATE TABLE dss_runs (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    scenario_id    INTEGER NOT NULL REFERENCES dss_scenarios(id) ON DELETE CASCADE,
    created_at     TEXT NOT NULL DEFAULT (datetime('now')),
    is_final       INTEGER NOT NULL DEFAULT 0,
    label          TEXT,
    spec_json      TEXT NOT NULL,
    judgments_json TEXT NOT NULL,
    result_json    TEXT NOT NULL,
    winner         TEXT NOT NULL
);
CREATE INDEX dss_runs_by_scenario ON dss_runs (scenario_id, id DESC);
