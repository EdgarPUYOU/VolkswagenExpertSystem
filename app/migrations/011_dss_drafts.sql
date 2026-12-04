-- A decision being set up in the Copilot wizard, before it is a saved scenario. The chat looks it up by
-- conversation, so the Copilot knows the draft (and later the scenario it became) without the pane being open.
-- `data_json` is the wizard's own draft (name, goal, kind, items, manualAlts, metrics, own criteria).
CREATE TABLE dss_drafts (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    conversation_id TEXT REFERENCES chat_conversations(id) ON DELETE CASCADE,
    data_json       TEXT NOT NULL DEFAULT '{}',
    scenario_id     INTEGER REFERENCES dss_scenarios(id) ON DELETE SET NULL,
    created_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);
CREATE INDEX idx_dss_drafts_conversation ON dss_drafts (conversation_id, updated_at DESC, id DESC);

-- The running summary after an assistant answer: everything said before, compacted, plus that exchange.
ALTER TABLE chat_messages ADD COLUMN summary TEXT;
