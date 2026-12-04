-- Copilot conversation history. One row per conversation, one per message; deleting a conversation
-- removes its messages. Blocks and tool calls are stored as the JSON the chat API returned.

CREATE TABLE chat_conversations (
    id         TEXT NOT NULL PRIMARY KEY,
    title      TEXT NOT NULL DEFAULT 'New chat',
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE TABLE chat_messages (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    conversation_id TEXT NOT NULL REFERENCES chat_conversations(id) ON DELETE CASCADE,
    role            TEXT NOT NULL CHECK (role IN ('user', 'assistant')),
    text            TEXT NOT NULL,
    blocks_json     TEXT,
    tool_calls_json TEXT,
    error           INTEGER NOT NULL DEFAULT 0,
    created_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE INDEX idx_chat_messages_conversation ON chat_messages (conversation_id, id);
CREATE INDEX idx_chat_conversations_updated ON chat_conversations (updated_at DESC);
