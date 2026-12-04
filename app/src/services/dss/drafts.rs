//! A decision being set up in the Copilot wizard, before it is a saved scenario.
//!
//! The wizard keeps its draft here (not only in the browser) so the chat can look it up by conversation: the
//! Copilot then knows the draft, and the scenario it became, even when the pane is closed. The draft body is
//! the wizard's own JSON; the server only reads it to describe it to the model.

use crate::services::finance::bad;
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Largest draft body accepted, in bytes.
const MAX_BYTES: usize = 64 * 1024;

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Draft {
    pub id: i64,
    pub conversation_id: Option<String>,
    pub data: Value,
    /// Set once the draft was turned into a saved decision.
    pub scenario_id: Option<i64>,
    pub updated_at: String,
}

/// What the wizard keeps in a draft. Every field is optional; unknown fields are ignored.
#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct DraftData {
    pub name: String,
    pub goal: String,
    pub kind: String,
    /// Ids of rows of the data (suppliers, models, sites).
    pub items: Vec<String>,
    /// The user's own options, one per line (kind "custom").
    pub manual_alts: String,
    /// Keys of measured criteria.
    pub metrics: Vec<String>,
    /// The user's own criteria, judged pairwise. `parent` is the label of another own criterion.
    pub own: Vec<DraftCriterion>,
}

#[derive(Deserialize, Serialize, Default, Debug, Clone)]
#[serde(default)]
pub struct DraftCriterion {
    pub label: String,
    pub direction: String,
    pub parent: Option<String>,
}

impl DraftData {
    /// Lenient: a body that does not fit reads as an empty draft.
    pub fn from_value(v: &Value) -> DraftData {
        serde_json::from_value(v.clone()).unwrap_or_default()
    }
    pub fn custom_options(&self) -> Vec<String> {
        self.manual_alts.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()
    }
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<Draft> {
    let data: String = r.get(2)?;
    Ok(Draft { id: r.get(0)?, conversation_id: r.get(1)?, data: serde_json::from_str(&data).unwrap_or_else(|_| json!({})), scenario_id: r.get(3)?, updated_at: r.get(4)? })
}

const COLS: &str = "id, conversation_id, data_json, scenario_id, updated_at";

fn check(data: &Value) -> Result<String> {
    if !data.is_object() {
        return bad("a draft is a JSON object");
    }
    let s = data.to_string();
    if s.len() > MAX_BYTES {
        return bad("the draft is too large");
    }
    Ok(s)
}

pub fn create(conn: &Connection, conversation_id: Option<&str>, data: &Value) -> Result<Draft> {
    let body = check(data)?;
    if let Some(c) = conversation_id {
        let known: Option<i64> = conn.query_row("SELECT 1 FROM chat_conversations WHERE id = ?1", [c], |r| r.get(0)).optional()?;
        if known.is_none() {
            return bad(format!("no conversation {c}"));
        }
    }
    conn.execute("INSERT INTO dss_drafts (conversation_id, data_json) VALUES (?1, ?2)", params![conversation_id, body])?;
    Ok(get(conn, conn.last_insert_rowid())?.expect("a draft that was just inserted"))
}

pub fn get(conn: &Connection, id: i64) -> Result<Option<Draft>> {
    Ok(conn.query_row(&format!("SELECT {COLS} FROM dss_drafts WHERE id = ?1"), [id], row).optional()?)
}

/// Replace the body and, when given, link the decision the draft became. `None` when there is no such draft.
pub fn put(conn: &Connection, id: i64, data: Option<&Value>, scenario_id: Option<i64>) -> Result<Option<Draft>> {
    if get(conn, id)?.is_none() {
        return Ok(None);
    }
    if let Some(d) = data {
        conn.execute("UPDATE dss_drafts SET data_json = ?2, updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') WHERE id = ?1", params![id, check(d)?])?;
    }
    if let Some(s) = scenario_id {
        conn.execute("UPDATE dss_drafts SET scenario_id = ?2, updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') WHERE id = ?1", params![id, s])?;
    }
    get(conn, id)
}

/// The draft this conversation is working on: the one touched last.
pub fn for_conversation(conn: &Connection, conversation_id: &str) -> Result<Option<Draft>> {
    Ok(conn
        .query_row(&format!("SELECT {COLS} FROM dss_drafts WHERE conversation_id = ?1 ORDER BY updated_at DESC, id DESC LIMIT 1"), [conversation_id], row)
        .optional()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> Connection {
        let mut c = Connection::open_in_memory().unwrap();
        c.pragma_update(None, "foreign_keys", "ON").unwrap();
        crate::db::migrate(&mut c).unwrap();
        c
    }

    #[test]
    fn a_draft_belongs_to_its_conversation_and_is_found_by_it() {
        let c = conn();
        let conv = crate::chat_history::create(&c, None).unwrap();
        assert!(for_conversation(&c, &conv.id).unwrap().is_none());
        let d = create(&c, Some(&conv.id), &json!({ "name": "Pick", "kind": "suppliers" })).unwrap();
        assert_eq!(for_conversation(&c, &conv.id).unwrap().unwrap().id, d.id);
        let put_back = put(&c, d.id, Some(&json!({ "name": "Pick again", "own": [{ "label": "Risk", "direction": "cost" }] })), None).unwrap().unwrap();
        assert_eq!(DraftData::from_value(&put_back.data).name, "Pick again");
        assert_eq!(DraftData::from_value(&put_back.data).own[0].label, "Risk");
        // the newest draft of a conversation wins
        let newer = create(&c, Some(&conv.id), &json!({})).unwrap();
        assert_eq!(for_conversation(&c, &conv.id).unwrap().unwrap().id, newer.id);
    }

    #[test]
    fn a_draft_can_be_linked_to_the_decision_it_became_and_goes_with_its_conversation() {
        let c = conn();
        let conv = crate::chat_history::create(&c, None).unwrap();
        let d = create(&c, Some(&conv.id), &json!({})).unwrap();
        c.execute("INSERT INTO dss_scenarios (id, name, goal, resource_kind, spec_json) VALUES (7, 'x', '', 'custom', '{}')", []).unwrap();
        assert_eq!(put(&c, d.id, None, Some(7)).unwrap().unwrap().scenario_id, Some(7));
        assert!(put(&c, 999, None, None).unwrap().is_none());
        crate::chat_history::delete(&c, &conv.id).unwrap();
        assert!(get(&c, d.id).unwrap().is_none(), "deleting the conversation deletes its drafts");
    }

    #[test]
    fn bad_drafts_and_unknown_conversations_are_refused() {
        let c = conn();
        assert!(create(&c, Some("nope"), &json!({})).is_err());
        assert!(create(&c, None, &json!([1])).is_err());
        assert!(create(&c, None, &json!({ "x": "y".repeat(MAX_BYTES) })).is_err());
        assert!(DraftData::from_value(&json!("junk")).name.is_empty());
    }

    #[test]
    fn custom_options_are_read_one_per_line() {
        let d = DraftData::from_value(&json!({ "manualAlts": "A\n\n  B  \n" }));
        assert_eq!(d.custom_options(), vec!["A", "B"]);
    }
}
