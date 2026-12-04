//! Copilot conversation history in SQLite: conversations and their messages.

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const TITLE_MAX: usize = 60;

#[derive(Serialize, Debug, PartialEq)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct Message {
    #[serde(default)]
    pub id: i64,
    pub role: String,
    pub text: String,
    #[serde(default)]
    pub blocks: Option<Value>,
    #[serde(default)]
    pub tool_calls: Option<Value>,
    #[serde(default)]
    pub error: bool,
    /// After an assistant answer: the conversation so far, compacted, including this exchange.
    #[serde(default)]
    pub summary: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct ConversationDoc {
    #[serde(flatten)]
    pub conversation: Conversation,
    pub messages: Vec<Message>,
}

fn row_conversation(r: &rusqlite::Row) -> rusqlite::Result<Conversation> {
    Ok(Conversation { id: r.get(0)?, title: r.get(1)?, created_at: r.get(2)?, updated_at: r.get(3)? })
}

fn new_id() -> String {
    format!("{:032x}", rand::random::<u128>())
}

/// First line of the user's message, cut to `TITLE_MAX` characters.
fn title_from(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or("").trim();
    let mut t: String = line.chars().take(TITLE_MAX).collect();
    if line.chars().count() > TITLE_MAX {
        t.push('…');
    }
    if t.is_empty() { "New chat".into() } else { t }
}

/// Newest first. A non-empty `q` keeps conversations whose title or any message contains it (case-insensitive).
pub fn list(conn: &Connection, q: &str) -> Result<Vec<Conversation>> {
    let q = q.trim();
    let mut out = Vec::new();
    if q.is_empty() {
        let mut st = conn.prepare("SELECT id, title, created_at, updated_at FROM chat_conversations ORDER BY updated_at DESC, rowid DESC")?;
        for r in st.query_map([], row_conversation)? {
            out.push(r?);
        }
    } else {
        let like = format!("%{}%", q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        let mut st = conn.prepare(
            "SELECT id, title, created_at, updated_at FROM chat_conversations c
             WHERE title LIKE ?1 ESCAPE '\\'
                OR EXISTS (SELECT 1 FROM chat_messages m WHERE m.conversation_id = c.id AND m.text LIKE ?1 ESCAPE '\\')
             ORDER BY updated_at DESC, rowid DESC",
        )?;
        for r in st.query_map([like], row_conversation)? {
            out.push(r?);
        }
    }
    Ok(out)
}

pub fn create(conn: &Connection, title: Option<&str>) -> Result<Conversation> {
    let id = new_id();
    let title = title.map(str::trim).filter(|t| !t.is_empty()).unwrap_or("New chat");
    conn.execute("INSERT INTO chat_conversations (id, title) VALUES (?1, ?2)", params![id, title])?;
    Ok(get_conversation(conn, &id)?.expect("just inserted"))
}

fn get_conversation(conn: &Connection, id: &str) -> Result<Option<Conversation>> {
    Ok(conn
        .query_row("SELECT id, title, created_at, updated_at FROM chat_conversations WHERE id = ?1", [id], row_conversation)
        .optional()?)
}

pub fn get(conn: &Connection, id: &str) -> Result<Option<ConversationDoc>> {
    let Some(conversation) = get_conversation(conn, id)? else { return Ok(None) };
    let mut st = conn.prepare("SELECT id, role, text, blocks_json, tool_calls_json, error, summary FROM chat_messages WHERE conversation_id = ?1 ORDER BY id")?;
    let parse = |s: Option<String>| s.and_then(|s| serde_json::from_str::<Value>(&s).ok());
    let messages = st
        .query_map([id], |r| {
            Ok(Message {
                id: r.get(0)?,
                role: r.get(1)?,
                text: r.get(2)?,
                blocks: parse(r.get(3)?),
                tool_calls: parse(r.get(4)?),
                error: r.get::<_, i64>(5)? != 0,
                summary: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Some(ConversationDoc { conversation, messages }))
}

pub fn rename(conn: &Connection, id: &str, title: &str) -> Result<Option<Conversation>> {
    let title = title.trim();
    if title.is_empty() {
        return Err(crate::services::finance::BadRequest("title is empty".into()).into());
    }
    let n = conn.execute("UPDATE chat_conversations SET title = ?2 WHERE id = ?1", params![id, title])?;
    if n == 0 { Ok(None) } else { get_conversation(conn, id) }
}

pub fn delete(conn: &Connection, id: &str) -> Result<bool> {
    Ok(conn.execute("DELETE FROM chat_conversations WHERE id = ?1", [id])? > 0)
}

/// Add a message. The first user message of a still untitled conversation becomes its title.
/// Returns `None` when the conversation does not exist.
pub fn append(conn: &mut Connection, id: &str, m: &Message) -> Result<Option<Message>> {
    if m.role != "user" && m.role != "assistant" {
        return Err(crate::services::finance::BadRequest(format!("unknown role {}", m.role)).into());
    }
    let tx = conn.transaction()?;
    let Some(conv) = get_conversation(&tx, id)? else { return Ok(None) };
    let json = |v: &Option<Value>| v.as_ref().map(|v| v.to_string());
    tx.execute(
        "INSERT INTO chat_messages (conversation_id, role, text, blocks_json, tool_calls_json, error, summary) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![id, m.role, m.text, json(&m.blocks), json(&m.tool_calls), m.error as i64, m.summary],
    )?;
    let msg_id = tx.last_insert_rowid();
    if m.role == "user" && conv.title == "New chat" {
        tx.execute("UPDATE chat_conversations SET title = ?2 WHERE id = ?1", params![id, title_from(&m.text)])?;
    }
    tx.execute("UPDATE chat_conversations SET updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') WHERE id = ?1", [id])?;
    tx.commit()?;
    Ok(Some(Message { id: msg_id, role: m.role.clone(), text: m.text.clone(), blocks: m.blocks.clone(), tool_calls: m.tool_calls.clone(), error: m.error, summary: m.summary.clone() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn conn() -> Connection {
        let mut c = Connection::open_in_memory().unwrap();
        c.pragma_update(None, "foreign_keys", "ON").unwrap();
        crate::db::migrate(&mut c).unwrap();
        c
    }

    fn msg(role: &str, text: &str) -> Message {
        Message { id: 0, role: role.into(), text: text.into(), blocks: None, tool_calls: None, error: false, summary: None }
    }

    #[test]
    fn first_user_message_titles_the_chat_and_messages_keep_order() {
        let mut c = conn();
        let conv = create(&c, None).unwrap();
        assert_eq!(conv.title, "New chat");
        let mut m = msg("user", "What if rubber goes up 15%?");
        m.blocks = Some(json!([{ "type": "link", "label": "x", "to": "/" }]));
        append(&mut c, &conv.id, &m).unwrap().unwrap();
        append(&mut c, &conv.id, &msg("assistant", "Margin falls.")).unwrap().unwrap();
        append(&mut c, &conv.id, &msg("user", "And aluminium?")).unwrap().unwrap();
        let doc = get(&c, &conv.id).unwrap().unwrap();
        assert_eq!(doc.conversation.title, "What if rubber goes up 15%?");
        let texts: Vec<_> = doc.messages.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(texts, ["What if rubber goes up 15%?", "Margin falls.", "And aluminium?"]);
        assert!(doc.messages[0].blocks.is_some());
    }

    #[test]
    fn long_titles_are_cut() {
        assert_eq!(title_from(&"a".repeat(80)).chars().count(), TITLE_MAX + 1);
        assert_eq!(title_from("  \n"), "New chat");
    }

    #[test]
    fn rename_delete_and_cascade() {
        let mut c = conn();
        let conv = create(&c, Some("Hello")).unwrap();
        append(&mut c, &conv.id, &msg("user", "hi")).unwrap();
        assert_eq!(rename(&c, &conv.id, " Renamed ").unwrap().unwrap().title, "Renamed");
        assert!(rename(&c, &conv.id, "  ").is_err());
        assert!(rename(&c, "nope", "x").unwrap().is_none());
        assert!(delete(&c, &conv.id).unwrap());
        assert!(!delete(&c, &conv.id).unwrap());
        let left: i64 = c.query_row("SELECT COUNT(*) FROM chat_messages", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0, "messages go with the conversation");
        assert!(append(&mut c, &conv.id, &msg("user", "x")).unwrap().is_none());
    }

    #[test]
    fn search_matches_title_and_message_text_and_escapes_wildcards() {
        let mut c = conn();
        let a = create(&c, Some("Rubber shock")).unwrap();
        let b = create(&c, Some("Other")).unwrap();
        append(&mut c, &b.id, &msg("user", "100% sure about aluminium")).unwrap();
        let ids = |q: &str| list(&c, q).unwrap().into_iter().map(|x| x.id).collect::<Vec<_>>();
        assert_eq!(ids("rubber"), [a.id.clone()]);
        assert_eq!(ids("ALUMINIUM"), [b.id.clone()]);
        assert_eq!(ids("%").len(), 1, "% is literal, not a wildcard");
        assert_eq!(ids("").len(), 2);
    }
}
