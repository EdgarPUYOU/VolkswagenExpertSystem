//! SQLite persistence for DSS scenarios, judgments and runs.
use super::engine::{self, DssResult};
use super::{DssSpec, Judgment, JudgmentSource};
use crate::services::finance::bad;
use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Debug)]
pub struct NewScenario {
    pub name: String,
    #[serde(default)]
    pub goal: String,
    #[serde(default = "custom")]
    pub resource_kind: String,
    pub spec: DssSpec,
}

fn custom() -> String {
    "custom".into()
}

#[derive(Deserialize, Debug, Default)]
pub struct ScenarioPatch {
    pub name: Option<String>,
    pub goal: Option<String>,
    pub spec: Option<DssSpec>,
}

#[derive(Serialize, Debug)]
pub struct Scenario {
    pub id: i64,
    pub name: String,
    pub goal: String,
    pub resource_kind: String,
    pub spec: DssSpec,
    pub judgments: Vec<Judgment>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Serialize, Debug)]
pub struct Summary {
    pub id: i64,
    pub name: String,
    pub goal: String,
    pub resource_kind: String,
    pub alternatives: usize,
    pub criteria: usize,
    pub runs: i64,
    /// Winner of the run marked final, else of the latest run.
    pub winner: Option<String>,
    /// Label of that winner as it was named when the run was made.
    pub winner_label: Option<String>,
    pub has_final: bool,
    pub updated_at: String,
}

#[derive(Serialize, Debug)]
pub struct RunSummary {
    pub id: i64,
    pub created_at: String,
    pub is_final: bool,
    pub label: Option<String>,
    pub winner: String,
}

#[derive(Serialize, Debug)]
pub struct Run {
    #[serde(flatten)]
    pub summary: RunSummary,
    pub scenario_id: i64,
    pub spec: DssSpec,
    pub judgments: Vec<Judgment>,
    pub result: DssResult,
}

fn json<T: Serialize>(v: &T) -> Result<String> {
    Ok(serde_json::to_string(v)?)
}

fn named(name: &str) -> Result<String> {
    let n = name.trim();
    if n.is_empty() {
        return bad("a scenario needs a name");
    }
    Ok(n.to_string())
}

pub fn create(conn: &Connection, n: &NewScenario) -> Result<i64> {
    let name = named(&n.name)?;
    conn.execute(
        "INSERT INTO dss_scenarios (name, goal, resource_kind, spec_json) VALUES (?1, ?2, ?3, ?4)",
        params![name, n.goal.trim(), n.resource_kind, json(&n.spec)?],
    )?;
    Ok(conn.last_insert_rowid())
}

fn judgments_of(conn: &Connection, id: i64) -> Result<Vec<Judgment>> {
    let mut st = conn.prepare("SELECT scope, item_a, item_b, value, source, note FROM dss_judgments WHERE scenario_id = ?1 ORDER BY scope, item_a, item_b")?;
    let rows = st.query_map([id], |r| {
        let source: String = r.get(4)?;
        Ok(Judgment {
            scope: r.get(0)?,
            i: r.get(1)?,
            j: r.get(2)?,
            value: r.get(3)?,
            source: if source == "ai" { JudgmentSource::Ai } else { JudgmentSource::Manual },
            note: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

pub fn get(conn: &Connection, id: i64) -> Result<Option<Scenario>> {
    let row = conn
        .query_row("SELECT name, goal, resource_kind, spec_json, created_at, updated_at FROM dss_scenarios WHERE id = ?1", [id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?))
        })
        .optional()?;
    let Some((name, goal, resource_kind, spec_json, created_at, updated_at)) = row else {
        return Ok(None);
    };
    Ok(Some(Scenario {
        id,
        name,
        goal,
        resource_kind,
        spec: serde_json::from_str(&spec_json).context("stored spec")?,
        judgments: judgments_of(conn, id)?,
        created_at,
        updated_at,
    }))
}

pub fn list(conn: &Connection) -> Result<Vec<Summary>> {
    let mut st = conn.prepare(
        "SELECT s.id, s.name, s.goal, s.resource_kind, s.spec_json, s.updated_at,
                (SELECT COUNT(*) FROM dss_runs r WHERE r.scenario_id = s.id),
                (SELECT winner FROM dss_runs r WHERE r.scenario_id = s.id ORDER BY is_final DESC, id DESC LIMIT 1),
                EXISTS (SELECT 1 FROM dss_runs r WHERE r.scenario_id = s.id AND r.is_final = 1),
                (SELECT spec_json FROM dss_runs r WHERE r.scenario_id = s.id ORDER BY is_final DESC, id DESC LIMIT 1)
         FROM dss_scenarios s ORDER BY s.id DESC",
    )?;
    let rows = st.query_map([], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?, r.get::<_, i64>(6)?, r.get::<_, Option<String>>(7)?, r.get::<_, bool>(8)?, r.get::<_, Option<String>>(9)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, name, goal, resource_kind, spec_json, updated_at, runs, winner, has_final, run_spec) = row?;
        let spec: DssSpec = serde_json::from_str(&spec_json).context("stored spec")?;
        let winner_label = match (&winner, run_spec) {
            (Some(w), Some(rs)) => serde_json::from_str::<DssSpec>(&rs).ok().and_then(|s| s.alternatives.into_iter().find(|a| &a.id == w)).map(|a| a.label),
            _ => None,
        };
        out.push(Summary { id, name, goal, resource_kind, alternatives: spec.alternatives.len(), criteria: spec.criteria.len(), runs, winner, winner_label, has_final, updated_at });
    }
    Ok(out)
}

/// Judgments are stored in the order the items appear in their scope (the upper triangle of the matrix).
fn canonical(spec: &DssSpec, j: &Judgment) -> (String, String, f64) {
    let items = spec.scope_items(&j.scope).unwrap_or_default();
    let pos = |id: &str| items.iter().position(|(i, _)| *i == id).unwrap_or(usize::MAX);
    if pos(&j.i) <= pos(&j.j) { (j.i.clone(), j.j.clone(), j.value) } else { (j.j.clone(), j.i.clone(), 1.0 / j.value) }
}

fn applies(spec: &DssSpec, j: &Judgment) -> bool {
    engine::check_judgment(spec, j).is_ok()
}

pub fn update(conn: &Connection, id: i64, patch: &ScenarioPatch) -> Result<bool> {
    let Some(cur) = get(conn, id)? else {
        return Ok(false);
    };
    let name = match &patch.name {
        Some(n) => named(n)?,
        None => cur.name,
    };
    let goal = patch.goal.as_deref().map_or(cur.goal, |g| g.trim().to_string());
    let spec = patch.spec.clone().unwrap_or(cur.spec);
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "UPDATE dss_scenarios SET name = ?1, goal = ?2, spec_json = ?3, updated_at = datetime('now') WHERE id = ?4",
        params![name, goal, json(&spec)?, id],
    )?;
    if patch.spec.is_some() {
        for j in judgments_of(&tx, id)? {
            if !applies(&spec, &j) {
                tx.execute("DELETE FROM dss_judgments WHERE scenario_id = ?1 AND scope = ?2 AND item_a = ?3 AND item_b = ?4", params![id, j.scope, j.i, j.j])?;
            }
        }
    }
    tx.commit()?;
    Ok(true)
}

pub fn delete(conn: &Connection, id: i64) -> Result<bool> {
    Ok(conn.execute("DELETE FROM dss_scenarios WHERE id = ?1", [id])? > 0)
}

pub fn put_judgments(conn: &Connection, id: i64, js: &[Judgment]) -> Result<()> {
    let Some(sc) = get(conn, id)? else {
        return bad("scenario not found");
    };
    for j in js {
        engine::check_judgment(&sc.spec, j)?;
    }
    let tx = conn.unchecked_transaction()?;
    for j in js {
        let (a, b, v) = canonical(&sc.spec, j);
        tx.execute(
            "INSERT INTO dss_judgments (scenario_id, scope, item_a, item_b, value, source, note, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, datetime('now'))
             ON CONFLICT (scenario_id, scope, item_a, item_b)
             DO UPDATE SET value = ?5, source = ?6, note = ?7, updated_at = datetime('now')",
            params![id, j.scope, a, b, v, if j.source == JudgmentSource::Ai { "ai" } else { "manual" }, j.note],
        )?;
    }
    tx.execute("UPDATE dss_scenarios SET updated_at = datetime('now') WHERE id = ?1", [id])?;
    tx.commit()?;
    Ok(())
}

pub fn delete_judgment(conn: &Connection, id: i64, scope: &str, i: &str, j: &str) -> Result<bool> {
    let n = conn.execute(
        "DELETE FROM dss_judgments WHERE scenario_id = ?1 AND scope = ?2 AND ((item_a = ?3 AND item_b = ?4) OR (item_a = ?4 AND item_b = ?3))",
        params![id, scope, i, j],
    )?;
    Ok(n > 0)
}

/// Run a scenario. `criteria` (ids) limits the calculation to those criteria; None uses all of them.
/// The run keeps the spec and judgments it actually used, so it explains itself later.
pub fn run(conn: &Connection, id: i64, label: Option<&str>, criteria: Option<&[String]>) -> Result<Run> {
    let Some(sc) = get(conn, id)? else {
        return bad("scenario not found");
    };
    let (spec, judgments) = match criteria {
        Some(sel) => sc.spec.restrict(sel, &sc.judgments)?,
        None => (sc.spec, sc.judgments),
    };
    let result = engine::evaluate(&spec, &judgments)?;
    let winner = result.ranking[0].id.clone();
    conn.execute(
        "INSERT INTO dss_runs (scenario_id, label, spec_json, judgments_json, result_json, winner) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![id, label, json(&spec)?, json(&judgments)?, json(&result)?, winner],
    )?;
    let run_id = conn.last_insert_rowid();
    Ok(get_run(conn, run_id)?.context("run vanished after insert")?)
}

fn summary_of(r: &rusqlite::Row) -> rusqlite::Result<RunSummary> {
    Ok(RunSummary { id: r.get(0)?, created_at: r.get(1)?, is_final: r.get(2)?, label: r.get(3)?, winner: r.get(4)? })
}

pub fn runs(conn: &Connection, id: i64) -> Result<Vec<RunSummary>> {
    let mut st = conn.prepare("SELECT id, created_at, is_final, label, winner FROM dss_runs WHERE scenario_id = ?1 ORDER BY id DESC")?;
    let rows = st.query_map([id], summary_of)?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

pub fn get_run(conn: &Connection, run_id: i64) -> Result<Option<Run>> {
    let row = conn
        .query_row(
            "SELECT id, created_at, is_final, label, winner, scenario_id, spec_json, judgments_json, result_json FROM dss_runs WHERE id = ?1",
            [run_id],
            |r| Ok((summary_of(r)?, r.get::<_, i64>(5)?, r.get::<_, String>(6)?, r.get::<_, String>(7)?, r.get::<_, String>(8)?)),
        )
        .optional()?;
    let Some((summary, scenario_id, spec, judgments, result)) = row else {
        return Ok(None);
    };
    Ok(Some(Run {
        summary,
        scenario_id,
        spec: serde_json::from_str(&spec).context("stored spec")?,
        judgments: serde_json::from_str(&judgments).context("stored judgments")?,
        result: serde_json::from_str(&result).context("stored result")?,
    }))
}

pub fn mark_final(conn: &Connection, run_id: i64, is_final: bool) -> Result<bool> {
    let scenario: Option<i64> = conn.query_row("SELECT scenario_id FROM dss_runs WHERE id = ?1", [run_id], |r| r.get(0)).optional()?;
    let Some(sid) = scenario else {
        return Ok(false);
    };
    let tx = conn.unchecked_transaction()?;
    if is_final {
        tx.execute("UPDATE dss_runs SET is_final = 0 WHERE scenario_id = ?1", [sid])?;
    }
    tx.execute("UPDATE dss_runs SET is_final = ?2 WHERE id = ?1", params![run_id, is_final])?;
    tx.commit()?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::dss::{ahp::PriorityMethod, rank::RankingMethod, Alternative, Criterion, Direction, WeightingSpec};
    use std::collections::BTreeMap;

    fn db() -> Connection {
        let mut c = Connection::open_in_memory().unwrap();
        c.pragma_update(None, "foreign_keys", "ON").unwrap();
        crate::db::migrate(&mut c).unwrap();
        c
    }
    fn spec() -> DssSpec {
        let vals = |a: f64, b: f64| BTreeMap::from([("x".to_string(), a), ("y".to_string(), b)]);
        DssSpec {
            alternatives: vec![Alternative { id: "x".into(), label: "X".into(), iri: None }, Alternative { id: "y".into(), label: "Y".into(), iri: None }],
            criteria: vec![
                Criterion { id: "price".into(), label: "Price".into(), direction: Direction::Cost, unit: None, metric: None, parent: None, values: vals(100.0, 50.0) },
                Criterion { id: "fit".into(), label: "Fit".into(), direction: Direction::Benefit, unit: None, metric: None, parent: None, values: BTreeMap::new() },
            ],
            weighting: WeightingSpec::Ahp,
            ranking: RankingMethod::AhpSynthesis,
            priority: PriorityMethod::Eigenvector,
        }
    }
    fn new(name: &str) -> NewScenario {
        NewScenario { name: name.into(), goal: "pick one".into(), resource_kind: "suppliers".into(), spec: spec() }
    }
    fn j(scope: &str, a: &str, b: &str, v: f64) -> Judgment {
        Judgment { scope: scope.into(), i: a.into(), j: b.into(), value: v, source: JudgmentSource::Manual, note: None }
    }

    #[test]
    fn a_scenario_round_trips() {
        let c = db();
        let id = create(&c, &new("Pick a supplier")).unwrap();
        let s = get(&c, id).unwrap().unwrap();
        assert_eq!(s.name, "Pick a supplier");
        assert_eq!(s.goal, "pick one");
        assert_eq!(s.resource_kind, "suppliers");
        assert_eq!(s.spec, spec());
        assert!(s.judgments.is_empty());
        assert!(get(&c, id + 99).unwrap().is_none());
    }

    #[test]
    fn create_rejects_a_blank_name() {
        assert!(create(&db(), &new("   ")).is_err());
    }

    #[test]
    fn list_summarises_scenarios_newest_first_with_counts() {
        let c = db();
        let a = create(&c, &new("A")).unwrap();
        let b = create(&c, &new("B")).unwrap();
        let l = list(&c).unwrap();
        assert_eq!(l.iter().map(|s| s.id).collect::<Vec<_>>(), vec![b, a]);
        assert_eq!((l[0].alternatives, l[0].criteria, l[0].runs), (2, 2, 0));
        assert!(l[0].winner.is_none() && !l[0].has_final);
    }

    #[test]
    fn update_changes_fields_and_reports_missing_ids() {
        let c = db();
        let id = create(&c, &new("A")).unwrap();
        assert!(update(&c, id, &ScenarioPatch { name: Some("Renamed".into()), goal: Some("new goal".into()), spec: None }).unwrap());
        let s = get(&c, id).unwrap().unwrap();
        assert_eq!((s.name.as_str(), s.goal.as_str()), ("Renamed", "new goal"));
        assert_eq!(s.spec, spec(), "untouched fields stay");
        assert!(!update(&c, 999, &ScenarioPatch::default()).unwrap());
        assert!(update(&c, id, &ScenarioPatch { name: Some(" ".into()), ..Default::default() }).is_err());
    }

    #[test]
    fn judgments_upsert_and_persist() {
        let c = db();
        let id = create(&c, &new("A")).unwrap();
        put_judgments(&c, id, &[j("criteria", "price", "fit", 3.0), j("fit", "x", "y", 5.0)]).unwrap();
        assert_eq!(get(&c, id).unwrap().unwrap().judgments.len(), 2);
        put_judgments(&c, id, &[j("criteria", "price", "fit", 7.0)]).unwrap();
        let s = get(&c, id).unwrap().unwrap();
        assert_eq!(s.judgments.len(), 2, "same pair replaced, not duplicated");
        assert_eq!(s.judgments.iter().find(|x| x.scope == "criteria").unwrap().value, 7.0);
    }

    #[test]
    fn a_reversed_pair_is_stored_as_its_reciprocal_in_spec_order() {
        let c = db();
        let id = create(&c, &new("A")).unwrap();
        put_judgments(&c, id, &[j("criteria", "price", "fit", 3.0)]).unwrap();
        put_judgments(&c, id, &[j("criteria", "fit", "price", 0.5)]).unwrap();
        let s = get(&c, id).unwrap().unwrap();
        assert_eq!(s.judgments.len(), 1);
        let x = &s.judgments[0];
        assert_eq!((x.i.as_str(), x.j.as_str()), ("price", "fit"), "stored in spec order");
        assert!((x.value - 2.0).abs() < 1e-12);
    }

    #[test]
    fn judgments_keep_their_source_and_note() {
        let c = db();
        let id = create(&c, &new("A")).unwrap();
        let mut a = j("fit", "x", "y", 5.0);
        a.source = JudgmentSource::Ai;
        a.note = Some("lead time is half".into());
        put_judgments(&c, id, &[a]).unwrap();
        let got = &get(&c, id).unwrap().unwrap().judgments[0];
        assert_eq!(got.source, JudgmentSource::Ai);
        assert_eq!(got.note.as_deref(), Some("lead time is half"));
    }

    #[test]
    fn bad_judgments_are_rejected_and_nothing_is_written() {
        let c = db();
        let id = create(&c, &new("A")).unwrap();
        assert!(put_judgments(&c, id, &[j("criteria", "price", "fit", 3.0), j("criteria", "price", "ghost", 2.0)]).is_err(), "unknown item");
        assert!(put_judgments(&c, id, &[j("nope", "x", "y", 2.0)]).is_err(), "unknown scope");
        assert!(put_judgments(&c, id, &[j("fit", "x", "y", 11.0)]).is_err(), "off the scale");
        assert!(put_judgments(&c, id, &[j("fit", "x", "x", 1.0)]).is_err(), "self pair");
        assert!(put_judgments(&c, 999, &[j("fit", "x", "y", 2.0)]).is_err(), "missing scenario");
        assert!(get(&c, id).unwrap().unwrap().judgments.is_empty(), "the failed batch left no partial rows");
    }

    #[test]
    fn delete_judgment_removes_one_cell_in_either_order() {
        let c = db();
        let id = create(&c, &new("A")).unwrap();
        put_judgments(&c, id, &[j("fit", "x", "y", 5.0)]).unwrap();
        assert!(delete_judgment(&c, id, "fit", "y", "x").unwrap());
        assert!(!delete_judgment(&c, id, "fit", "y", "x").unwrap());
        assert!(get(&c, id).unwrap().unwrap().judgments.is_empty());
    }

    #[test]
    fn changing_the_spec_prunes_judgments_that_no_longer_apply() {
        let c = db();
        let id = create(&c, &new("A")).unwrap();
        put_judgments(&c, id, &[j("criteria", "price", "fit", 3.0), j("fit", "x", "y", 5.0)]).unwrap();
        let mut s = spec();
        s.criteria.retain(|c| c.id != "fit");
        update(&c, id, &ScenarioPatch { spec: Some(s), ..Default::default() }).unwrap();
        assert!(get(&c, id).unwrap().unwrap().judgments.is_empty(), "both mentioned the removed criterion");

        put_judgments(&c, id, &[j("price", "x", "y", 2.0)]).unwrap();
        let mut s = spec();
        s.criteria.retain(|c| c.id != "fit");
        s.alternatives.retain(|a| a.id != "y");
        s.alternatives.push(Alternative { id: "z".into(), label: "Z".into(), iri: None });
        s.criteria[0].values = BTreeMap::from([("x".to_string(), 1.0), ("z".to_string(), 2.0)]);
        update(&c, id, &ScenarioPatch { spec: Some(s), ..Default::default() }).unwrap();
        assert!(get(&c, id).unwrap().unwrap().judgments.is_empty(), "y is gone");
    }

    #[test]
    fn deleting_a_scenario_removes_its_judgments_and_runs() {
        let c = db();
        let id = create(&c, &new("A")).unwrap();
        put_judgments(&c, id, &[j("criteria", "price", "fit", 3.0)]).unwrap();
        run(&c, id, None, None).unwrap();
        assert!(delete(&c, id).unwrap());
        assert!(!delete(&c, id).unwrap());
        for t in ["dss_judgments", "dss_runs"] {
            let n: i64 = c.query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0)).unwrap();
            assert_eq!(n, 0, "{t}");
        }
    }

    #[test]
    fn a_run_uses_the_stored_judgments_and_keeps_its_inputs() {
        let c = db();
        let id = create(&c, &new("A")).unwrap();
        put_judgments(&c, id, &[j("criteria", "price", "fit", 3.0), j("fit", "x", "y", 5.0)]).unwrap();
        let r = run(&c, id, Some("first pass"), None).unwrap();
        assert_eq!(r.scenario_id, id);
        assert_eq!(r.summary.label.as_deref(), Some("first pass"));
        assert!(!r.summary.is_final);
        assert_eq!(r.judgments.len(), 2);
        assert!((r.result.criteria[0].weight - 0.75).abs() < 1e-9);
        assert_eq!(r.summary.winner, r.result.ranking[0].id);
        let back = get_run(&c, r.summary.id).unwrap().unwrap();
        assert_eq!(back.spec, spec());
        assert_eq!(back.result.ranking[0].id, r.result.ranking[0].id);
        assert!(get_run(&c, 999).unwrap().is_none());
    }

    #[test]
    fn a_stored_run_does_not_change_when_the_scenario_is_edited_later() {
        let c = db();
        let id = create(&c, &new("A")).unwrap();
        put_judgments(&c, id, &[j("criteria", "price", "fit", 3.0)]).unwrap();
        let first = run(&c, id, None, None).unwrap();
        put_judgments(&c, id, &[j("criteria", "price", "fit", 1.0 / 3.0)]).unwrap();
        let second = run(&c, id, None, None).unwrap();
        assert!((first.result.criteria[0].weight - 0.75).abs() < 1e-9);
        assert!((second.result.criteria[0].weight - 0.25).abs() < 1e-9);
        let again = get_run(&c, first.summary.id).unwrap().unwrap();
        assert!((again.result.criteria[0].weight - 0.75).abs() < 1e-9);
        assert!((again.judgments[0].value - 3.0).abs() < 1e-9);
    }

    #[test]
    fn every_run_is_kept_newest_first() {
        let c = db();
        let id = create(&c, &new("A")).unwrap();
        let a = run(&c, id, None, None).unwrap().summary.id;
        let b = run(&c, id, None, None).unwrap().summary.id;
        assert_eq!(runs(&c, id).unwrap().iter().map(|r| r.id).collect::<Vec<_>>(), vec![b, a]);
        assert_eq!(list(&c).unwrap()[0].runs, 2);
    }

    /// price and upkeep sit under the group "cost"; "fit" stays at the top.
    fn tree_spec() -> DssSpec {
        let mut s = spec();
        let vals = |a: f64, b: f64| BTreeMap::from([("x".to_string(), a), ("y".to_string(), b)]);
        s.criteria = vec![
            Criterion { id: "cost".into(), label: "Cost".into(), direction: Direction::Cost, unit: None, metric: None, parent: None, values: BTreeMap::new() },
            Criterion { id: "price".into(), label: "Price".into(), direction: Direction::Cost, unit: None, metric: None, parent: Some("cost".into()), values: vals(100.0, 50.0) },
            Criterion { id: "upkeep".into(), label: "Upkeep".into(), direction: Direction::Cost, unit: None, metric: None, parent: Some("cost".into()), values: vals(5.0, 9.0) },
            Criterion { id: "fit".into(), label: "Fit".into(), direction: Direction::Benefit, unit: None, metric: None, parent: None, values: BTreeMap::new() },
        ];
        s
    }

    #[test]
    fn sub_criteria_judgments_are_stored_in_the_order_of_the_children() {
        let c = db();
        let mut n = new("T");
        n.spec = tree_spec();
        let id = create(&c, &n).unwrap();
        put_judgments(&c, id, &[j("sub:cost", "upkeep", "price", 0.5), j("criteria", "fit", "cost", 3.0)]).unwrap();
        let got = get(&c, id).unwrap().unwrap().judgments;
        let sub = got.iter().find(|x| x.scope == "sub:cost").unwrap();
        assert_eq!((sub.i.as_str(), sub.j.as_str()), ("price", "upkeep"), "children order, so the reciprocal is stored");
        assert!((sub.value - 2.0).abs() < 1e-12);
        let top = got.iter().find(|x| x.scope == "criteria").unwrap();
        assert_eq!((top.i.as_str(), top.j.as_str()), ("cost", "fit"));
        assert!((top.value - 1.0 / 3.0).abs() < 1e-12);
        assert!(delete_judgment(&c, id, "sub:cost", "upkeep", "price").unwrap());
    }

    #[test]
    fn judgments_of_a_scope_that_stops_existing_are_pruned() {
        let c = db();
        let mut n = new("T");
        n.spec = tree_spec();
        let id = create(&c, &n).unwrap();
        put_judgments(&c, id, &[j("sub:cost", "price", "upkeep", 3.0), j("criteria", "cost", "fit", 2.0), j("price", "x", "y", 2.0)]).unwrap();
        // flatten: price and upkeep come out of the group
        let mut flat = tree_spec();
        for cr in &mut flat.criteria {
            cr.parent = None;
        }
        update(&c, id, &ScenarioPatch { spec: Some(flat), ..Default::default() }).unwrap();
        let left: Vec<String> = get(&c, id).unwrap().unwrap().judgments.into_iter().map(|x| x.scope).collect();
        assert_eq!(left.len(), 2, "sub:cost is gone, the other two stay: {left:?}");
        assert!(!left.contains(&"sub:cost".to_string()));
        // a leaf turned into a group loses its judgments on the alternatives
        let mut grown = tree_spec();
        grown.criteria.push(Criterion { id: "fit_a".into(), label: "A".into(), direction: Direction::Benefit, unit: None, metric: None, parent: Some("fit".into()), values: BTreeMap::new() });
        let mut n2 = new("T2");
        n2.spec = tree_spec();
        let id2 = create(&c, &n2).unwrap();
        put_judgments(&c, id2, &[j("fit", "x", "y", 4.0)]).unwrap();
        update(&c, id2, &ScenarioPatch { spec: Some(grown), ..Default::default() }).unwrap();
        assert!(get(&c, id2).unwrap().unwrap().judgments.is_empty());
    }

    #[test]
    fn a_tree_decision_runs_and_keeps_its_hierarchy() {
        let c = db();
        let mut n = new("T");
        n.spec = tree_spec();
        n.spec.weighting = WeightingSpec::Ahp;
        let id = create(&c, &n).unwrap();
        put_judgments(&c, id, &[j("criteria", "cost", "fit", 3.0), j("sub:cost", "price", "upkeep", 2.0), j("fit", "x", "y", 3.0)]).unwrap();
        let r = run(&c, id, None, None).unwrap();
        assert_eq!(r.result.hierarchy.len(), 4);
        let back = get_run(&c, r.summary.id).unwrap().unwrap();
        assert_eq!(back.result.hierarchy.iter().find(|n| n.id == "price").unwrap().depth, 1);
        assert_eq!(back.spec.criteria[1].parent.as_deref(), Some("cost"));
    }

    #[test]
    fn a_run_can_calculate_on_chosen_criteria_only() {
        let c = db();
        let id = create(&c, &new("A")).unwrap();
        put_judgments(&c, id, &[j("criteria", "price", "fit", 3.0), j("fit", "x", "y", 5.0)]).unwrap();
        let all = run(&c, id, None, None).unwrap();
        assert_eq!(all.spec.criteria.len(), 2);
        let only = run(&c, id, None, Some(&["fit".to_string()])).unwrap();
        assert_eq!(only.spec.criteria.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), vec!["fit"]);
        assert_eq!(only.result.criteria.len(), 1);
        assert!((only.result.criteria[0].weight - 1.0).abs() < 1e-9);
        assert!(only.judgments.iter().all(|x| x.scope != "criteria"), "the comparison with price is dropped");
        assert_eq!(only.result.ranking[0].id, "x", "fit alone favours x");
        assert_eq!(get(&c, id).unwrap().unwrap().spec.criteria.len(), 2, "the scenario keeps all its criteria");
        assert!(run(&c, id, None, Some(&[])).is_err(), "nothing selected");
        assert!(run(&c, id, None, Some(&["ghost".to_string()])).is_err());
        assert_eq!(runs(&c, id).unwrap().len(), 2, "failed runs are not stored");
    }

    #[test]
    fn a_group_stays_only_while_a_leaf_below_it_is_selected() {
        let c = db();
        let mut n = new("T");
        n.spec = tree_spec();
        let id = create(&c, &n).unwrap();
        put_judgments(&c, id, &[j("criteria", "cost", "fit", 3.0), j("sub:cost", "price", "upkeep", 2.0), j("fit", "x", "y", 3.0)]).unwrap();
        let one_leaf = run(&c, id, None, Some(&["price".to_string(), "fit".to_string()])).unwrap();
        let ids: Vec<&str> = one_leaf.spec.criteria.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids, vec!["cost", "price", "fit"]);
        assert!(one_leaf.judgments.iter().all(|x| x.scope != "sub:cost"), "price alone has nothing to be compared with");
        // choosing a group takes every leaf below it
        let group = run(&c, id, None, Some(&["cost".to_string()])).unwrap();
        assert_eq!(group.spec.criteria.len(), 3);
        assert!(group.spec.criteria.iter().all(|x| x.id != "fit"));
    }

    #[test]
    fn the_list_names_the_winner_by_label_from_the_run_that_chose_it() {
        let c = db();
        let id = create(&c, &new("A")).unwrap();
        assert!(list(&c).unwrap()[0].winner_label.is_none());
        let r = run(&c, id, None, None).unwrap();
        let want = r.result.ranking[0].label.clone();
        assert_ne!(want, r.summary.winner, "label differs from id in this fixture");
        assert_eq!(list(&c).unwrap()[0].winner_label.as_deref(), Some(want.as_str()));
        // renaming the alternative later does not rewrite the past decision
        let mut s = spec();
        for a in &mut s.alternatives {
            a.label = format!("{} renamed", a.label);
        }
        update(&c, id, &ScenarioPatch { spec: Some(s), ..Default::default() }).unwrap();
        assert_eq!(list(&c).unwrap()[0].winner_label.as_deref(), Some(want.as_str()));
    }

    #[test]
    fn running_an_incomplete_scenario_fails_with_a_reason() {
        let c = db();
        let mut n = new("A");
        n.spec.alternatives.truncate(1);
        let id = create(&c, &n).unwrap();
        assert!(run(&c, id, None, None).is_err());
        assert!(run(&c, 999, None, None).is_err());
        assert!(runs(&c, id).unwrap().is_empty(), "failed runs are not stored");
    }

    #[test]
    fn only_one_run_per_scenario_can_be_final() {
        let c = db();
        let id = create(&c, &new("A")).unwrap();
        let a = run(&c, id, None, None).unwrap().summary.id;
        let b = run(&c, id, None, None).unwrap().summary.id;
        assert!(mark_final(&c, a, true).unwrap());
        assert!(mark_final(&c, b, true).unwrap());
        let rs = runs(&c, id).unwrap();
        assert!(rs.iter().find(|r| r.id == b).unwrap().is_final);
        assert!(!rs.iter().find(|r| r.id == a).unwrap().is_final);
        let sum = &list(&c).unwrap()[0];
        assert!(sum.has_final);
        assert_eq!(sum.winner.as_deref(), Some(rs.iter().find(|r| r.id == b).unwrap().winner.as_str()));
        assert!(mark_final(&c, b, false).unwrap());
        assert!(!list(&c).unwrap()[0].has_final);
        assert!(!mark_final(&c, 999, true).unwrap());
    }
}
