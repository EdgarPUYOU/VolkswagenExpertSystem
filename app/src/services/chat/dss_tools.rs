//! Chat tools that draft, save, judge and run a decision (the DSS builder), so a stakeholder can
//! build one in conversation.
//!
//! Nothing is saved by surprise. `propose_decision` only previews. `create_decision` and
//! `mark_final_run` refuse unless the call says `confirmed: true`, and the chat layer also refuses
//! them in the same turn as the proposal, so the user always gets a message in between to say yes.
//! `set_judgments` and `run_decision` only record what the user said and compute from it; every run
//! is kept and can be reviewed on the DSS pages.

use super::{bad, link, parse, plain, Block, Tool, ToolOutput};
use crate::services::dss::engine::{self, DssResult, WeightingTrace};
use crate::services::dss::service::{self, CreateRequest, NewCriterion};
use crate::services::dss::{self, ahp::AhpTrace, store, DssSpec, Judgment, JudgmentSource, CRITERIA_SCOPE, SUB_PREFIX};
use crate::services::finance::Snapshot;
use crate::services::market::MarketData;
use anyhow::Result;
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{json, Value};

/// Tools that save something. The chat layer will not run one in the turn that proposed it.
pub const WRITES: [&str; 2] = ["create_decision", "mark_final_run"];
/// Tools that drive the decision wizard in the Copilot side pane. They save nothing: the pane (and the
/// user's own clicks) does the saving, so they are not in `WRITES`.
pub const WIZARD: [&str; 2] = ["open_decision_wizard", "update_wizard"];
/// Tools that read or write the decision database.
pub const NEEDS_DB: [&str; 5] = ["create_decision", "set_judgments", "run_decision", "mark_final_run", "list_decisions"];

pub fn tools() -> Vec<Tool> {
    let draft = json!({
        "name": { "type": "string", "description": "Short name of the decision." },
        "goal": { "type": "string", "description": "What the decision is for, in one sentence." },
        "kind": { "type": "string", "enum": ["suppliers", "models", "sites"], "description": "The resource the options come from." },
        "items": { "type": "array", "items": { "type": "string" }, "description": "The options to compare (names or ids, at least two). Use list_entities to find names." },
        "metrics": { "type": "array", "items": { "type": "string" }, "description": "Measured criteria, by key (for example annual_spend). Leave out to use every measure unless own criteria are given." },
        "criteria": {
            "type": "array",
            "description": "The user's own criteria, judged by pairwise comparison (for example 'Support quality').",
            "items": { "type": "object", "properties": { "label": { "type": "string" }, "direction": { "type": "string", "enum": ["benefit", "cost"] }, "parent": { "type": "string", "description": "Label of an earlier criterion this one is a sub-criterion of." } }, "required": ["label"] }
        }
    });
    let mut create_props = draft.clone();
    create_props["confirmed"] = json!({ "type": "boolean", "description": "true only after the user has said yes to the proposal in a message of their own." });
    let mut wizard_props = json!({
        "name": { "type": "string", "description": "Short name of the decision." },
        "goal": { "type": "string", "description": "What the decision is for, in one sentence." },
        "kind": { "type": "string", "enum": ["suppliers", "models", "sites", "custom"], "description": "The resource the options come from. Use 'custom' when the options are not rows of the data, for example strategies or actions discussed in the conversation." },
        "items": { "type": "array", "items": { "type": "string" }, "description": "Options to compare. For suppliers, models and sites: names or ids (use list_entities to find names). For 'custom': the option names as written, for example the strategies you just proposed." },
        "metrics": { "type": "array", "items": { "type": "string" }, "description": "Measured criteria, by key. Not for 'custom'." },
        "criteria": {
            "type": "array",
            "description": "The user's own criteria, judged by pairwise comparison.",
            "items": { "type": "object", "properties": { "label": { "type": "string" }, "direction": { "type": "string", "enum": ["benefit", "cost"] }, "parent": { "type": "string", "description": "Label of an earlier criterion this one is a sub-criterion of." } }, "required": ["label"] }
        }
    });
    let open_props = wizard_props.clone();
    wizard_props["scenario_id"] = json!({ "type": "integer", "description": "The saved decision the wizard is on, needed for suggestions." });
    wizard_props["step"] = json!({ "type": "string", "enum": ["goal", "alternatives", "criteria", "judgments", "method", "results"], "description": "Move the wizard to this step." });
    wizard_props["suggestions"] = json!({
        "type": "array",
        "description": "Recommended pairwise values for the user to accept or change. Needs scenario_id. They are drafts; nothing is recorded until the user accepts.",
        "items": {
            "type": "object",
            "properties": {
                "scope": { "type": "string", "description": "'criteria' (default), a group name, or a criterion name for the options under it." },
                "i": { "type": "string" },
                "j": { "type": "string" },
                "value": { "type": "number", "description": "1/9 to 9; above 1 means i beats j." },
                "reason": { "type": "string", "description": "One short reason the user can read." }
            },
            "required": ["i", "j", "value"]
        }
    });
    vec![
        Tool {
            name: "open_decision_wizard",
            description: "Open the decision wizard in a side pane next to the chat. Call it whenever the user wants to make a decision: choose, compare, rank or pick between options (suppliers, models, sites or their own). The user then goes through goal, options, criteria, pairwise judgments, method and results in the pane while you explain and advise. Pass whatever the user already said (name, goal, kind, items, metrics, criteria); everything is optional. Call it once, do not ask a list of setup questions first.",
            input_schema: json!({ "type": "object", "properties": open_props }),
        },
        Tool {
            name: "update_wizard",
            description: "Change what the open decision wizard shows: fill in the draft (name, goal, kind, items, metrics, criteria), move to a step, or offer recommended pairwise values (suggestions, with scenario_id). The user sees the change in the pane and keeps control: suggestions are only drafts they accept or edit. Use it when the user asks you to fill something in or to recommend judgments.",
            input_schema: json!({ "type": "object", "properties": wizard_props }),
        },
        Tool {
            name: "propose_decision",
            description: "Draft a decision (options, criteria, method) and show it WITHOUT saving anything. Always call this first when the user wants to set up a decision, show the summary, then ask whether to create it. Method is AHP: criteria weights come from pairwise judgments the user gives afterwards.",
            input_schema: json!({ "type": "object", "properties": draft, "required": ["name", "kind", "items"] }),
        },
        Tool {
            name: "create_decision",
            description: "Save the decision that was proposed. Call only after the user has agreed to the proposal in their own message, with the same arguments plus confirmed=true. Never call it in the same turn as propose_decision.",
            input_schema: json!({ "type": "object", "properties": create_props, "required": ["name", "kind", "items", "confirmed"] }),
        },
        Tool {
            name: "list_decisions",
            description: "List the saved decisions, or with scenario_id show one: its pairwise groups, how many pairs are judged, the consistency ratio (CR) of each and which pairs are still open. Use it to find the scenario_id and to see what to ask next.",
            input_schema: json!({ "type": "object", "properties": { "scenario_id": { "type": "integer" } } }),
        },
        Tool {
            name: "set_judgments",
            description: "Record the user's pairwise answers for a decision, one group at a time (scope 'criteria' for the main criteria, a criterion name for the options under it). value is on the Saaty scale from the point of view of i over j: 1 equal, 3 moderately more important or better, 5 strongly, 7 very strongly, 9 extremely; 1/3, 1/5, 1/7, 1/9 when j wins. Record only what the user said. Reports the consistency ratio (CR must be 0.10 or less) and the worst pair, then say which pairs are open.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "scenario_id": { "type": "integer" },
                    "judgments": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "scope": { "type": "string", "description": "'criteria' (default), a group name for its sub-criteria, or a criterion name for the options under it." },
                                "i": { "type": "string", "description": "First item, name or id." },
                                "j": { "type": "string", "description": "Second item, name or id." },
                                "value": { "type": "number", "description": "1/9 to 9; above 1 means i beats j." },
                                "note": { "type": "string", "description": "The user's reason, if they gave one." }
                            },
                            "required": ["i", "j", "value"]
                        }
                    }
                },
                "required": ["scenario_id", "judgments"]
            }),
        },
        Tool {
            name: "run_decision",
            description: "Calculate a saved decision and keep the run. It can be called again any time (after new judgments or criteria) and every run is kept, so give each a short label. Returns the ranking, criteria weights, how stable the winner is and a link to the full working. Unjudged pairs count as equal, and the result says so. A run is not final until the user confirms it.",
            input_schema: json!({ "type": "object", "properties": { "scenario_id": { "type": "integer" }, "label": { "type": "string", "description": "Optional name for the run." }, "criteria": { "type": "array", "items": { "type": "string" }, "description": "Optional: names of the criteria to calculate on. Naming a group takes every sub-criterion below it. Left out, every criterion is used. Criteria not named are left out of this run only; the decision keeps them." } }, "required": ["scenario_id"] }),
        },
        Tool {
            name: "mark_final_run",
            description: "Mark one run as the final decision of its scenario (replacing an earlier final run). Call only after the user has asked for it in their own message, with confirmed=true.",
            input_schema: json!({ "type": "object", "properties": { "run_id": { "type": "integer" }, "confirmed": { "type": "boolean" } }, "required": ["run_id", "confirmed"] }),
        },
    ]
}

/// True for every tool this module runs.
pub fn handles(name: &str) -> bool {
    name == "propose_decision" || WIZARD.contains(&name) || NEEDS_DB.contains(&name)
}

pub fn call(db: Option<&Connection>, snap: &Snapshot, md: &MarketData, name: &str, args: &Value) -> Result<ToolOutput> {
    if name == "propose_decision" {
        return propose(snap, md, args);
    }
    if name == "open_decision_wizard" || name == "update_wizard" {
        return wizard(db, snap, md, name, args);
    }
    let Some(conn) = db else {
        return bad("the decision database is not available here");
    };
    match name {
        "create_decision" => create(conn, snap, md, args),
        "list_decisions" => list(conn, args),
        "set_judgments" => set_judgments(conn, args),
        "run_decision" => run(conn, args),
        "mark_final_run" => mark_final(conn, args),
        other => bad(format!("unknown tool '{other}'")),
    }
}

// ---------------------------------------------------------------- drafting

#[derive(Deserialize)]
struct Draft {
    name: String,
    #[serde(default)]
    goal: String,
    kind: String,
    #[serde(default)]
    items: Vec<String>,
    #[serde(default)]
    metrics: Vec<String>,
    #[serde(default)]
    criteria: Vec<NewCriterion>,
    #[serde(default)]
    confirmed: bool,
}

fn known(names: impl Iterator<Item = String>) -> String {
    let all: Vec<String> = names.collect();
    let shown = all.iter().take(15).cloned().collect::<Vec<_>>().join(", ");
    if all.len() > 15 { format!("{shown}, and {} more", all.len() - 15) } else { shown }
}

/// Turn the names the user used into the ids the builder stores.
fn request(snap: &Snapshot, md: &MarketData, d: &Draft) -> Result<CreateRequest> {
    if d.name.trim().is_empty() {
        return bad("a decision needs a name");
    }
    let cat = dss::resources::catalogue(&d.kind, snap, md)?;
    let mut items = Vec::new();
    for w in &d.items {
        let hit = cat.items.iter().find(|i| i.id == *w || i.label.eq_ignore_ascii_case(w.trim()));
        match hit {
            Some(i) => items.push(i.id.clone()),
            None => return bad(format!("no {} called '{w}'. Known: {}", d.kind, known(cat.items.iter().map(|i| i.label.clone())))),
        }
    }
    if items.len() < 2 {
        return bad("a decision compares at least two options");
    }
    let mut metrics = Vec::new();
    for w in &d.metrics {
        let hit = cat.metrics.iter().find(|m| m.key == *w || m.label.eq_ignore_ascii_case(w.trim()));
        match hit {
            Some(m) => metrics.push(m.key.clone()),
            None => return bad(format!("no measure '{w}' for {}. Known: {}", d.kind, cat.metrics.iter().map(|m| m.key.as_str()).collect::<Vec<_>>().join(", "))),
        }
    }
    if metrics.is_empty() && d.criteria.is_empty() {
        metrics = cat.metrics.iter().map(|m| m.key.clone()).collect();
    }
    Ok(CreateRequest { name: d.name.trim().to_string(), goal: d.goal.trim().to_string(), resource_kind: Some(d.kind.clone()), items, metrics, criteria: d.criteria.clone(), spec: None })
}

fn dir_word(d: dss::Direction) -> &'static str {
    if d == dss::Direction::Cost { "lower is better" } else { "higher is better" }
}

fn criteria_table(spec: &DssSpec) -> Block {
    let rows = spec
        .criteria
        .iter()
        .map(|c| {
            let how = if c.values.is_empty() { "judged by pairwise comparison".to_string() } else { format!("measured{}", c.unit.as_deref().map_or(String::new(), |u| format!(" ({u})"))) };
            vec![c.label.clone(), dir_word(c.direction).to_string(), how]
        })
        .collect();
    Block::Table { title: "Criteria".into(), columns: vec!["Criterion".into(), "Direction".into(), "Scored by".into()], rows }
}

fn ranking_table(title: &str, r: &DssResult, limit: usize) -> Block {
    let rows = r.ranking.iter().take(limit).map(|x| vec![x.rank.to_string(), x.label.clone(), format!("{:.3}", x.score)]).collect();
    Block::Table { title: title.into(), columns: vec!["Rank".into(), "Option".into(), "Score".into()], rows }
}

fn propose(snap: &Snapshot, md: &MarketData, args: &Value) -> Result<ToolOutput> {
    let d: Draft = parse(args)?;
    let req = request(snap, md, &d)?;
    let (_, spec) = service::build_spec(snap, md, &req)?;
    let r = engine::evaluate(&spec, &[])?;
    let own = spec.criteria.iter().filter(|c| c.values.is_empty()).count();
    let summary = format!(
        "Draft only, nothing is saved. \"{}\" compares {} {} on {} criteria ({} measured, {} of your own) with AHP weighting. Weights come from pairwise judgments still to be given, so the preview below counts every criterion as equal. {} Ask the user whether to create it; to save it call create_decision with the same arguments and confirmed=true, only after they say yes.",
        req.name,
        spec.alternatives.len(),
        d.kind,
        spec.criteria.len(),
        spec.criteria.len() - own,
        own,
        if own > 0 { "The own criteria have no measured values, so the options under each are judged pairwise too." } else { "Measured criteria compare the options by their values." },
    );
    let blocks = vec![
        Block::Table {
            title: "Options".into(),
            columns: std::iter::once("Option".to_string()).chain(spec.criteria.iter().filter(|c| !c.values.is_empty()).map(|c| c.label.clone())).collect(),
            rows: spec
                .alternatives
                .iter()
                .map(|a| std::iter::once(a.label.clone()).chain(spec.criteria.iter().filter(|c| !c.values.is_empty()).map(|c| plain(c.values[&a.id]))).collect())
                .collect(),
        },
        criteria_table(&spec),
        ranking_table("Preview with equal weights", &r, 8),
    ];
    Ok(ToolOutput { summary, blocks, data: json!({ "saved": false, "create_with": args, "preview_winner": r.ranking[0].label }) })
}

fn create(conn: &Connection, snap: &Snapshot, md: &MarketData, args: &Value) -> Result<ToolOutput> {
    let d: Draft = parse(args)?;
    if !d.confirmed {
        return bad("the user has not confirmed. Show propose_decision first, wait for their yes, then call again with confirmed=true");
    }
    let req = request(snap, md, &d)?;
    let id = service::create(conn, snap, md, req)?;
    let sc = store::get(conn, id)?.ok_or_else(|| anyhow::anyhow!("scenario vanished after saving"))?;
    let r = engine::evaluate(&sc.spec, &sc.judgments)?;
    let open = groups(&sc.spec, &sc.judgments, &r);
    let summary = format!(
        "Saved as decision #{id} \"{}\". {}",
        sc.name,
        if open.iter().any(|g| g.judged < g.total) { format!("Pairwise judgments are still open: {}. Work one group at a time, starting with '{}'.", open.iter().filter(|g| g.judged < g.total).map(|g| g.title.as_str()).collect::<Vec<_>>().join("; "), open.iter().find(|g| g.judged < g.total).map_or("", |g| g.title.as_str())) } else { "Nothing needs judging, it can be run now.".into() },
    );
    let blocks = vec![groups_table(&open), link("Open this decision", &format!("/dss/{id}"))];
    Ok(ToolOutput { summary, blocks, data: json!({ "scenario_id": id, "groups": group_data(&open) }) })
}

// ---------------------------------------------------------------- the wizard pane

#[derive(Deserialize, Default)]
struct WizardArgs {
    scenario_id: Option<i64>,
    step: Option<String>,
    name: Option<String>,
    goal: Option<String>,
    kind: Option<String>,
    items: Option<Vec<String>>,
    metrics: Option<Vec<String>>,
    criteria: Option<Vec<NewCriterion>>,
    #[serde(default)]
    suggestions: Vec<Suggestion>,
}

#[derive(Deserialize)]
struct Suggestion {
    scope: Option<String>,
    i: String,
    j: String,
    value: f64,
    reason: Option<String>,
}

/// The nearest value on the Saaty scale: a whole number from 1 to 9, or its reciprocal. A model may answer 0.33 or 4.4;
/// the pairwise editor only offers scale values.
pub fn saaty_snap(v: f64) -> f64 {
    if v >= 1.0 {
        v.round().clamp(1.0, 9.0)
    } else {
        1.0 / (1.0 / v).round().clamp(1.0, 9.0)
    }
}

const STEPS: [&str; 6] = ["goal", "alternatives", "criteria", "judgments", "method", "results"];

/// Open the wizard pane, or change what it shows. The result is a `pane` block the web app turns into the
/// side pane; nothing is saved here.
fn wizard(db: Option<&Connection>, snap: &Snapshot, md: &MarketData, name: &str, args: &Value) -> Result<ToolOutput> {
    let a: WizardArgs = parse(args)?;
    let mut props = serde_json::Map::new();
    if let Some(step) = &a.step {
        if !STEPS.contains(&step.as_str()) {
            return bad(format!("unknown step '{step}'. Steps: {}", STEPS.join(", ")));
        }
        props.insert("step".into(), json!(step));
    }
    if let Some(n) = a.name.as_deref().filter(|n| !n.trim().is_empty()) {
        props.insert("name".into(), json!(n.trim()));
    }
    if let Some(g) = a.goal.as_deref().filter(|g| !g.trim().is_empty()) {
        props.insert("goal".into(), json!(g.trim()));
    }
    let kind = a.kind.as_deref().map(str::trim).filter(|k| !k.is_empty());
    let wants_resolving = a.items.as_ref().is_some_and(|v| !v.is_empty()) || a.metrics.as_ref().is_some_and(|v| !v.is_empty());
    if kind == Some("custom") {
        // the user's own options (for example strategies from the conversation): nothing to look up
        props.insert("kind".into(), json!("custom"));
        if a.metrics.as_ref().is_some_and(|m| !m.is_empty()) {
            return bad("custom options have no measured criteria; give criteria with a label and a direction instead, the user judges them pair by pair");
        }
        if let Some(items) = a.items.as_ref().filter(|v| !v.is_empty()) {
            let labels: Vec<&str> = items.iter().map(|i| i.trim()).filter(|i| !i.is_empty()).collect();
            props.insert("items".into(), json!(labels));
        }
    } else if let Some(kind) = kind {
        let cat = dss::resources::catalogue(kind, snap, md)?;
        props.insert("kind".into(), json!(kind));
        if let Some(items) = a.items.as_ref().filter(|v| !v.is_empty()) {
            let mut ids = Vec::new();
            for w in items {
                match cat.items.iter().find(|i| i.id == *w || i.label.eq_ignore_ascii_case(w.trim())) {
                    Some(i) => ids.push(i.id.clone()),
                    None => return bad(format!("no {kind} called '{w}'. Known: {}", known(cat.items.iter().map(|i| i.label.clone())))),
                }
            }
            props.insert("items".into(), json!(ids));
        }
        if let Some(ms) = a.metrics.as_ref().filter(|v| !v.is_empty()) {
            let mut keys = Vec::new();
            for w in ms {
                match cat.metrics.iter().find(|m| m.key == *w || m.label.eq_ignore_ascii_case(w.trim())) {
                    Some(m) => keys.push(m.key.clone()),
                    None => return bad(format!("no measure '{w}' for {kind}. Known: {}", cat.metrics.iter().map(|m| m.key.as_str()).collect::<Vec<_>>().join(", "))),
                }
            }
            props.insert("metrics".into(), json!(keys));
        }
    } else if wants_resolving {
        return bad("items and metrics need a kind: suppliers, models or sites for rows of the data, or custom for options of the user's own");
    }
    if let Some(c) = a.criteria.as_ref().filter(|c| !c.is_empty()) {
        props.insert("criteria".into(), json!(c));
    }
    let mut suggested = 0;
    if !a.suggestions.is_empty() {
        let (Some(id), Some(conn)) = (a.scenario_id, db) else {
            return bad("suggestions need scenario_id of a saved decision: it is in the wizard state (phase saved) or in the conversation's current decision in the system prompt");
        };
        let Some(sc) = store::get(conn, id)? else {
            return bad(format!("no decision #{id}; use list_decisions to see the saved ones"));
        };
        let mut out = Vec::new();
        for s in &a.suggestions {
            if !s.value.is_finite() || !(1.0 / 9.0 - 1e-9..=9.0 + 1e-9).contains(&s.value) {
                return bad(format!("a judgment is on the scale 1/9 to 9, not {}", s.value));
            }
            let scope = scope_of(&sc.spec, s.scope.as_deref().unwrap_or(CRITERIA_SCOPE))?;
            let (i, j) = (item_of(&sc.spec, &scope, &s.i)?, item_of(&sc.spec, &scope, &s.j)?);
            if i == j {
                return bad("a pair needs two different items");
            }
            out.push(json!({ "scope": scope, "i": i, "j": j, "value": saaty_snap(s.value), "reason": s.reason.clone().unwrap_or_default() }));
        }
        suggested = out.len();
        props.insert("suggestions".into(), json!(out));
    }
    if let Some(id) = a.scenario_id {
        props.insert("scenario_id".into(), json!(id));
    }
    let opening = name == "open_decision_wizard";
    let summary = if opening {
        "The decision wizard is open in the side pane. The user goes through goal, options, criteria, pairwise judgments, method and results there; \
         say in a sentence or two what it does and that you can explain any step, then stop. Do not repeat its questions in chat, and do not call propose_decision or create_decision: the user creates the decision with the pane's button."
            .to_string()
    } else if suggested > 0 {
        format!("{suggested} suggested value{} shown in the pane as drafts. The user accepts or edits each; nothing is recorded until they do. Briefly say why you suggest them.", if suggested == 1 { " is" } else { "s are" })
    } else {
        "The pane is updated. Tell the user what changed in one sentence.".to_string()
    };
    let block = Block::Pane { pane: "dss_wizard".into(), action: if opening { "open" } else { "update" }.into(), props: Value::Object(props.clone()) };
    Ok(ToolOutput { summary, blocks: vec![block], data: Value::Object(props) })
}

// ---------------------------------------------------------------- groups of pairwise judgments

pub struct Group {
    pub scope: String,
    pub title: String,
    pub judged: usize,
    pub total: usize,
    pub cr: f64,
    pub worst: Option<String>,
}

fn judgment_text(v: f64) -> String {
    if v >= 1.0 { format!("{v:.0}") } else { format!("1/{:.0}", 1.0 / v) }
}

fn ahp_traces(t: &WeightingTrace, out: &mut Vec<(String, AhpTrace)>) {
    match t {
        WeightingTrace::Ahp(a) => out.push((CRITERIA_SCOPE.into(), a.clone())),
        WeightingTrace::Tree { levels, .. } => out.extend(levels.iter().filter_map(|l| l.ahp.clone().map(|a| (l.scope.clone(), a)))),
        WeightingTrace::Hybrid { subjective, .. } => ahp_traces(subjective, out),
        _ => {}
    }
}

/// Every group that is compared pairwise in this result, with how far along it is.
pub fn groups(spec: &DssSpec, judgments: &[Judgment], r: &DssResult) -> Vec<Group> {
    let mut found: Vec<(String, AhpTrace)> = Vec::new();
    ahp_traces(&r.weighting, &mut found);
    found.extend(r.local.iter().filter(|l| l.basis == "judgments").map(|l| (l.criterion.clone(), l.ahp.clone())));
    found
        .into_iter()
        .map(|(scope, t)| {
            let n = t.labels.len();
            let label_of = |id: &str| spec.criteria.iter().find(|c| c.id == id).map_or(id.to_string(), |c| c.label.clone());
            let title = if scope == CRITERIA_SCOPE {
                "Main criteria".to_string()
            } else if let Some(g) = scope.strip_prefix(SUB_PREFIX) {
                format!("Sub-criteria of {}", label_of(g))
            } else {
                format!("Options under {}", label_of(&scope))
            };
            let worst = t.worst.as_ref().filter(|_| t.cr > engine_cr_limit()).map(|w| format!("{} vs {}: judged {}, the other answers suggest about {}", t.labels[w.i], t.labels[w.j], judgment_text(w.given), judgment_text(w.suggested)));
            Group { judged: judgments.iter().filter(|j| j.scope == scope).count(), total: n * n.saturating_sub(1) / 2, cr: t.cr, worst, scope, title }
        })
        .collect()
}

fn engine_cr_limit() -> f64 {
    dss::ahp::CR_LIMIT
}

fn status(g: &Group) -> String {
    if g.judged == 0 {
        "not judged yet".into()
    } else if g.cr > engine_cr_limit() {
        format!("inconsistent, re-check {}", g.worst.as_deref().unwrap_or("the pairs"))
    } else if g.judged < g.total {
        "consistent so far".into()
    } else {
        "consistent".into()
    }
}

fn groups_table(gs: &[Group]) -> Block {
    Block::Table {
        title: "Pairwise groups".into(),
        columns: vec!["Group".into(), "Judged".into(), "CR".into(), "Status".into()],
        rows: gs.iter().map(|g| vec![g.title.clone(), format!("{} of {}", g.judged, g.total), format!("{:.3}", g.cr), status(g)]).collect(),
    }
}

pub fn group_data(gs: &[Group]) -> Value {
    json!(gs.iter().map(|g| json!({ "scope": g.scope, "title": g.title, "judged": g.judged, "total": g.total, "cr": g.cr, "consistent": g.cr <= engine_cr_limit(), "worst": g.worst })).collect::<Vec<_>>())
}

/// The pairs of a scope nobody has judged yet, as labels.
fn open_pairs(spec: &DssSpec, judgments: &[Judgment], scope: &str) -> Vec<(String, String)> {
    let Some(items) = spec.scope_items(scope) else { return vec![] };
    let mut out = Vec::new();
    for (a, (ia, la)) in items.iter().enumerate() {
        for (ib, lb) in items.iter().skip(a + 1) {
            let done = judgments.iter().any(|j| j.scope == scope && ((j.i == *ia && j.j == *ib) || (j.i == *ib && j.j == *ia)));
            if !done {
                out.push((la.to_string(), lb.to_string()));
            }
        }
    }
    out
}

fn state(conn: &Connection, id: i64) -> Result<(store::Scenario, DssResult)> {
    let Some(sc) = store::get(conn, id)? else {
        return bad(format!("no decision #{id}; use list_decisions to see the saved ones"));
    };
    let r = engine::evaluate(&sc.spec, &sc.judgments)?;
    Ok((sc, r))
}

// ---------------------------------------------------------------- list, judge, run, finalise

#[derive(Deserialize, Default)]
struct IdArgs {
    scenario_id: Option<i64>,
}

fn list(conn: &Connection, args: &Value) -> Result<ToolOutput> {
    let a: IdArgs = parse(args)?;
    let Some(id) = a.scenario_id else {
        let all = store::list(conn)?;
        let rows: Vec<Vec<String>> = all
            .iter()
            .map(|s| vec![s.id.to_string(), s.name.clone(), s.resource_kind.clone(), format!("{} options, {} criteria", s.alternatives, s.criteria), s.winner_label.clone().map_or("no run yet".into(), |w| format!("{w}{}", if s.has_final { " (final)" } else { "" }))])
            .collect();
        let summary = if all.is_empty() { "No decisions are saved yet.".to_string() } else { format!("{} decisions are saved.", all.len()) };
        let blocks = vec![Block::Table { title: "Decisions".into(), columns: vec!["#".into(), "Name".into(), "Kind".into(), "Size".into(), "Winner".into()], rows }, link("Open the DSS builder", "/dss")];
        return Ok(ToolOutput { summary, blocks, data: json!(all) });
    };
    let (sc, r) = state(conn, id)?;
    let gs = groups(&sc.spec, &sc.judgments, &r);
    let next = gs.iter().find(|g| g.judged < g.total);
    let (summary, pairs) = match next {
        Some(g) => {
            let pairs = open_pairs(&sc.spec, &sc.judgments, &g.scope);
            (format!("Decision #{id} \"{}\": {} of {} groups are fully judged. Next group: {}, {} pairs open: {}.", sc.name, gs.iter().filter(|g| g.judged >= g.total).count(), gs.len(), g.title, pairs.len(), pairs.iter().take(6).map(|(a, b)| format!("{a} vs {b}")).collect::<Vec<_>>().join("; ")), pairs)
        }
        None => (format!("Decision #{id} \"{}\": every pairwise group is judged, it can be run.", sc.name), vec![]),
    };
    let blocks = vec![groups_table(&gs), link("Open this decision", &format!("/dss/{id}"))];
    Ok(ToolOutput { summary, blocks, data: json!({ "scenario_id": id, "groups": group_data(&gs), "next_open_pairs": pairs }) })
}

#[derive(Deserialize)]
struct JudgeArgs {
    scenario_id: i64,
    judgments: Vec<JudgeItem>,
}
#[derive(Deserialize)]
struct JudgeItem {
    scope: Option<String>,
    i: String,
    j: String,
    value: f64,
    note: Option<String>,
}

/// A scope given as an id, a criterion name (the options under it, or the sub-criteria of a group).
fn scope_of(spec: &DssSpec, given: &str) -> Result<String> {
    let g = given.trim();
    if g.is_empty() || g.eq_ignore_ascii_case(CRITERIA_SCOPE) || g.eq_ignore_ascii_case("main criteria") {
        return Ok(CRITERIA_SCOPE.into());
    }
    if spec.scope_items(g).is_some() {
        return Ok(g.to_string());
    }
    if let Some(c) = spec.criteria.iter().find(|c| c.label.eq_ignore_ascii_case(g)) {
        return Ok(if spec.is_group(&c.id) { format!("{SUB_PREFIX}{}", c.id) } else { c.id.clone() });
    }
    bad(format!("'{given}' is not a group of this decision. Use 'criteria' or the name of a criterion"))
}

fn item_of(spec: &DssSpec, scope: &str, given: &str) -> Result<String> {
    let items = spec.scope_items(scope).unwrap_or_default();
    items
        .iter()
        .find(|(id, label)| *id == given || label.eq_ignore_ascii_case(given.trim()))
        .map(|(id, _)| id.to_string())
        .ok_or_else(|| crate::services::finance::BadRequest(format!("'{given}' is not in this group. It holds: {}", items.iter().map(|(_, l)| *l).collect::<Vec<_>>().join(", "))).into())
}

fn set_judgments(conn: &Connection, args: &Value) -> Result<ToolOutput> {
    let a: JudgeArgs = parse(args)?;
    if a.judgments.is_empty() {
        return bad("send at least one judgment");
    }
    let Some(sc) = store::get(conn, a.scenario_id)? else {
        return bad(format!("no decision #{}; use list_decisions to see the saved ones", a.scenario_id));
    };
    let mut js = Vec::new();
    for x in &a.judgments {
        let scope = scope_of(&sc.spec, x.scope.as_deref().unwrap_or(CRITERIA_SCOPE))?;
        let (i, j) = (item_of(&sc.spec, &scope, &x.i)?, item_of(&sc.spec, &scope, &x.j)?);
        js.push(Judgment { scope, i, j, value: x.value, source: JudgmentSource::Manual, note: x.note.clone() });
    }
    store::put_judgments(conn, a.scenario_id, &js)?;
    let (sc, r) = state(conn, a.scenario_id)?;
    let gs = groups(&sc.spec, &sc.judgments, &r);
    let touched: Vec<&Group> = gs.iter().filter(|g| js.iter().any(|j| j.scope == g.scope)).collect();
    let mut summary = format!("Saved {} judgment{} on decision #{}.", js.len(), if js.len() == 1 { "" } else { "s" }, a.scenario_id);
    for g in &touched {
        summary.push_str(&format!(" {}: {} of {} pairs, CR {:.3}, {}.", g.title, g.judged, g.total, g.cr, status(g)));
    }
    let target = touched.iter().find(|g| g.judged < g.total).copied().or_else(|| gs.iter().find(|g| g.judged < g.total));
    let pairs = target.map(|g| open_pairs(&sc.spec, &sc.judgments, &g.scope)).unwrap_or_default();
    match target {
        Some(g) => summary.push_str(&format!(" Still open in '{}': {}.", g.title, pairs.iter().take(6).map(|(x, y)| format!("{x} vs {y}")).collect::<Vec<_>>().join("; "))),
        None => summary.push_str(" Every group is judged; it can be run."),
    }
    let blocks = vec![groups_table(&gs), link("Edit the matrices", &format!("/dss/{}", a.scenario_id))];
    Ok(ToolOutput { summary, blocks, data: json!({ "scenario_id": a.scenario_id, "groups": group_data(&gs), "next_open_pairs": pairs }) })
}

#[derive(Deserialize)]
struct RunArgs {
    scenario_id: i64,
    label: Option<String>,
    criteria: Option<Vec<String>>,
}

fn run(conn: &Connection, args: &Value) -> Result<ToolOutput> {
    let a: RunArgs = parse(args)?;
    let (sc, before) = state(conn, a.scenario_id)?;
    let unjudged: Vec<String> = groups(&sc.spec, &sc.judgments, &before).into_iter().filter(|g| g.judged < g.total).map(|g| format!("{} ({} of {})", g.title, g.judged, g.total)).collect();
    // the model names criteria by label; the engine wants ids
    let picked = match &a.criteria {
        None => None,
        Some(names) => Some(
            names
                .iter()
                .map(|n| match sc.spec.criteria.iter().find(|c| c.id == *n || c.label.eq_ignore_ascii_case(n.trim())) {
                    Some(c) => Ok(c.id.clone()),
                    None => bad(format!("no criterion called '{n}'. Known: {}", known(sc.spec.criteria.iter().map(|c| c.label.clone())))),
                })
                .collect::<Result<Vec<String>>>()?,
        ),
    };
    let saved = store::run(conn, a.scenario_id, a.label.as_deref(), picked.as_deref())?;
    let r = &saved.result;
    let first = &r.ranking[0];
    let weights: Vec<String> = r.criteria.iter().map(|c| format!("{} {:.0}%", c.label, c.weight * 100.0)).collect();
    let flips: Vec<String> = r.sensitivity.rows.iter().filter(|x| x.winner_changes).map(|x| format!("{}{}", x.criterion, x.flip_at_pct.map_or(String::new(), |p| format!(" (at {p:.0}% change)")))).collect();
    let mut summary = format!(
        "Run #{} saved (not final). {} ranks first of {} with {:.3}{}. Weights: {}. {}",
        saved.summary.id,
        first.label,
        r.ranking.len(),
        first.score,
        r.ranking.get(1).map_or(String::new(), |s| format!(", ahead of {} at {:.3}", s.label, s.score)),
        weights.join(", "),
        if flips.is_empty() { format!("The winner holds when any weight moves by {:.0}%.", r.sensitivity.delta * 100.0) } else { format!("The winner changes if these weights move by {:.0}% or more: {}.", r.sensitivity.delta * 100.0, flips.join(", ")) },
    );
    if !unjudged.is_empty() {
        summary.push_str(&format!(" Not fully judged, so unjudged pairs counted as equal: {}.", unjudged.join("; ")));
    }
    if !r.warnings.is_empty() {
        summary.push_str(&format!(" Warnings: {}.", r.warnings.join(" ")));
    }
    summary.push_str(" Offer to mark it final; that is a separate step the user must ask for.");
    let blocks = vec![ranking_table("Ranking", r, 10), link("Show the working", &format!("/dss/{}", a.scenario_id))];
    Ok(ToolOutput { summary, blocks, data: json!({ "scenario_id": a.scenario_id, "run_id": saved.summary.id, "winner": first.label, "ranking": r.ranking.iter().map(|x| json!({ "label": x.label, "score": x.score, "rank": x.rank })).collect::<Vec<_>>(), "weights": r.criteria, "stable": r.sensitivity.stable, "unjudged_groups": unjudged }) })
}

#[derive(Deserialize)]
struct FinalArgs {
    run_id: i64,
    #[serde(default)]
    confirmed: bool,
}

fn mark_final(conn: &Connection, args: &Value) -> Result<ToolOutput> {
    let a: FinalArgs = parse(args)?;
    if !a.confirmed {
        return bad("the user has not confirmed. Ask whether to mark this run final and wait for their yes");
    }
    let Some(run) = store::get_run(conn, a.run_id)? else {
        return bad(format!("no run #{}", a.run_id));
    };
    store::mark_final(conn, a.run_id, true)?;
    let winner = run.result.ranking[0].label.clone();
    let summary = format!("Run #{} is now the final decision of scenario #{}: {winner} wins. Earlier runs are kept.", a.run_id, run.scenario_id);
    let blocks = vec![link("Show the working", &format!("/dss/{}", run.scenario_id))];
    Ok(ToolOutput { summary, blocks, data: json!({ "run_id": a.run_id, "scenario_id": run.scenario_id, "winner": winner, "final": true }) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::dss::resources;

    fn world() -> (Connection, Snapshot, MarketData) {
        let (kg, mut conn) = crate::kg::load_for_test();
        crate::seed::seed(&kg, &mut conn).unwrap();
        let snap = Snapshot::load(&kg, &conn).unwrap();
        let md = MarketData::load(&kg, &conn).unwrap();
        (conn, snap, md)
    }

    fn labels(snap: &Snapshot, md: &MarketData, n: usize) -> Vec<String> {
        resources::catalogue("suppliers", snap, md).unwrap().items.iter().take(n).map(|i| i.label.clone()).collect()
    }

    fn draft(snap: &Snapshot, md: &MarketData) -> Value {
        json!({
            "name": "Pick a supplier",
            "goal": "Expand with one supplier",
            "kind": "suppliers",
            "items": labels(snap, md, 3),
            "metrics": ["annual_spend", "lead_time_days"],
            "criteria": [{ "label": "Support quality", "direction": "benefit" }]
        })
    }

    fn count(conn: &Connection) -> i64 {
        conn.query_row("SELECT COUNT(*) FROM dss_scenarios", [], |r| r.get(0)).unwrap()
    }

    fn make(conn: &Connection, snap: &Snapshot, md: &MarketData) -> i64 {
        let mut args = draft(snap, md);
        args["confirmed"] = json!(true);
        call(Some(conn), snap, md, "create_decision", &args).unwrap().data["scenario_id"].as_i64().unwrap()
    }

    #[test]
    fn a_proposal_previews_and_saves_nothing() {
        let (conn, snap, md) = world();
        let out = call(Some(&conn), &snap, &md, "propose_decision", &draft(&snap, &md)).unwrap();
        assert_eq!(count(&conn), 0);
        assert_eq!(out.data["saved"], false);
        assert!(out.summary.contains("nothing is saved") && out.summary.contains("Pick a supplier"), "{}", out.summary);
        assert!(out.blocks.len() >= 3, "options, criteria and a preview");
        // it needs no database at all
        assert!(call(None, &snap, &md, "propose_decision", &draft(&snap, &md)).is_ok());
    }

    #[test]
    fn a_proposal_names_what_it_could_not_resolve() {
        let (_, snap, md) = world();
        let mut bad_item = draft(&snap, &md);
        bad_item["items"] = json!(["Nobody Ltd", labels(&snap, &md, 1)[0]]);
        let e = call(None, &snap, &md, "propose_decision", &bad_item).unwrap_err().to_string();
        assert!(e.contains("Nobody Ltd") && e.contains("Known:"), "{e}");
        let mut one = draft(&snap, &md);
        one["items"] = json!(labels(&snap, &md, 1));
        assert!(call(None, &snap, &md, "propose_decision", &one).is_err(), "needs two options");
        let mut metric = draft(&snap, &md);
        metric["metrics"] = json!(["nope"]);
        assert!(call(None, &snap, &md, "propose_decision", &metric).unwrap_err().to_string().contains("annual_spend"));
    }

    #[test]
    fn names_and_ids_are_both_accepted_and_no_metrics_means_all() {
        let (_, snap, md) = world();
        let cat = resources::catalogue("suppliers", &snap, &md).unwrap();
        let args = json!({ "name": "All measures", "kind": "suppliers", "items": [cat.items[0].id.clone(), cat.items[1].label.to_uppercase()] });
        let out = call(None, &snap, &md, "propose_decision", &args).unwrap();
        assert!(out.summary.contains(&format!("{} criteria", cat.metrics.len())), "{}", out.summary);
    }

    #[test]
    fn creating_needs_the_users_yes() {
        let (conn, snap, md) = world();
        let args = draft(&snap, &md);
        let e = call(Some(&conn), &snap, &md, "create_decision", &args).unwrap_err().to_string();
        assert!(e.contains("not confirmed"), "{e}");
        assert_eq!(count(&conn), 0, "refused, so nothing saved");
        let id = make(&conn, &snap, &md);
        assert_eq!(count(&conn), 1);
        let sc = store::get(&conn, id).unwrap().unwrap();
        assert_eq!(sc.name, "Pick a supplier");
        assert_eq!(sc.spec.criteria.len(), 3);
    }

    #[test]
    fn creating_lists_the_groups_still_to_judge() {
        let (conn, snap, md) = world();
        let mut args = draft(&snap, &md);
        args["confirmed"] = json!(true);
        let out = call(Some(&conn), &snap, &md, "create_decision", &args).unwrap();
        let groups = out.data["groups"].as_array().unwrap();
        let titles: Vec<&str> = groups.iter().map(|g| g["title"].as_str().unwrap()).collect();
        assert_eq!(titles, vec!["Main criteria", "Options under Support quality"]);
        assert_eq!(groups[0]["total"], 3, "three criteria make three pairs");
        assert_eq!(groups[1]["total"], 3, "three options make three pairs");
        assert!(out.summary.contains("Main criteria"), "{}", out.summary);
        assert!(matches!(out.blocks.last(), Some(Block::Link { to, .. }) if to.starts_with("/dss/")));
    }

    #[test]
    fn judgments_are_recorded_by_name_with_the_cr_and_what_is_left() {
        let (conn, snap, md) = world();
        let id = make(&conn, &snap, &md);
        let out = call(Some(&conn), &snap, &md, "set_judgments", &json!({
            "scenario_id": id,
            "judgments": [
                { "i": "Annual spend", "j": "Lead time", "value": 3 },
                { "scope": "criteria", "i": "Annual spend", "j": "Support quality", "value": 5, "note": "budget is tight" },
            ]
        }))
        .unwrap();
        assert!(out.summary.contains("Saved 2 judgments") && out.summary.contains("2 of 3 pairs"), "{}", out.summary);
        assert!(out.summary.contains("Lead time vs Support quality"), "names the pair still open: {}", out.summary);
        let sc = store::get(&conn, id).unwrap().unwrap();
        assert_eq!(sc.judgments.len(), 2);
        assert!(sc.judgments.iter().all(|j| j.source == JudgmentSource::Manual));
        assert_eq!(sc.judgments.iter().find(|j| j.value == 5.0).unwrap().note.as_deref(), Some("budget is tight"));
        let g = &out.data["groups"][0];
        assert!(g["cr"].as_f64().unwrap() >= 0.0 && g["judged"] == 2);
    }

    #[test]
    fn options_under_an_own_criterion_are_judged_by_the_criterion_name() {
        let (conn, snap, md) = world();
        let id = make(&conn, &snap, &md);
        let names = labels(&snap, &md, 3);
        let out = call(Some(&conn), &snap, &md, "set_judgments", &json!({
            "scenario_id": id,
            "judgments": [{ "scope": "Support quality", "i": names[0], "j": names[1], "value": "7".parse::<f64>().unwrap() }]
        }))
        .unwrap();
        assert_eq!(out.data["groups"][1]["judged"], 1);
        assert_eq!(store::get(&conn, id).unwrap().unwrap().judgments[0].scope, "support_quality");
    }

    #[test]
    fn an_inconsistent_group_is_flagged_with_its_worst_pair() {
        let (conn, snap, md) = world();
        let id = make(&conn, &snap, &md);
        // A beats B 9x, B beats C 9x, but C beats A 9x: a cycle
        let out = call(Some(&conn), &snap, &md, "set_judgments", &json!({
            "scenario_id": id,
            "judgments": [
                { "i": "Annual spend", "j": "Lead time", "value": 9 },
                { "i": "Lead time", "j": "Support quality", "value": 9 },
                { "i": "Support quality", "j": "Annual spend", "value": 9 },
            ]
        }))
        .unwrap();
        assert!(out.summary.contains("inconsistent"), "{}", out.summary);
        assert!(out.data["groups"][0]["consistent"] == false);
        assert!(out.data["groups"][0]["worst"].as_str().unwrap().contains(" vs "));
    }

    #[test]
    fn bad_judgments_are_refused_and_nothing_is_stored() {
        let (conn, snap, md) = world();
        let id = make(&conn, &snap, &md);
        let run = |j: Value| call(Some(&conn), &snap, &md, "set_judgments", &json!({ "scenario_id": id, "judgments": [j] }));
        assert!(run(json!({ "i": "Annual spend", "j": "Moon", "value": 3 })).unwrap_err().to_string().contains("It holds:"));
        assert!(run(json!({ "scope": "Weather", "i": "a", "j": "b", "value": 3 })).is_err());
        assert!(run(json!({ "i": "Annual spend", "j": "Lead time", "value": 12 })).is_err(), "off the scale");
        assert!(run(json!({ "i": "Annual spend", "j": "Annual spend", "value": 3 })).is_err(), "same item");
        assert!(call(Some(&conn), &snap, &md, "set_judgments", &json!({ "scenario_id": 999, "judgments": [{ "i": "a", "j": "b", "value": 3 }] })).is_err());
        assert!(call(Some(&conn), &snap, &md, "set_judgments", &json!({ "scenario_id": id, "judgments": [] })).is_err());
        assert!(store::get(&conn, id).unwrap().unwrap().judgments.is_empty());
    }

    #[test]
    fn a_run_can_name_the_criteria_to_calculate() {
        let (conn, snap, md) = world();
        let id = make(&conn, &snap, &md);
        let out = call(Some(&conn), &snap, &md, "run_decision", &json!({ "scenario_id": id, "criteria": ["annual spend"] })).unwrap();
        let run = store::get_run(&conn, out.data["run_id"].as_i64().unwrap()).unwrap().unwrap();
        assert_eq!(run.spec.criteria.len(), 1);
        assert_eq!(run.spec.criteria[0].label, "Annual spend");
        let err = call(Some(&conn), &snap, &md, "run_decision", &json!({ "scenario_id": id, "criteria": ["Moon"] })).unwrap_err().to_string();
        assert!(err.contains("no criterion called 'Moon'"), "{err}");
        assert_eq!(store::runs(&conn, id).unwrap().len(), 1, "the refused run is not stored");
    }

    #[test]
    fn running_keeps_a_run_that_is_not_final_and_says_what_was_unjudged() {
        let (conn, snap, md) = world();
        let id = make(&conn, &snap, &md);
        let out = call(Some(&conn), &snap, &md, "run_decision", &json!({ "scenario_id": id, "label": "first pass" })).unwrap();
        let runs = store::runs(&conn, id).unwrap();
        assert_eq!(runs.len(), 1);
        assert!(!runs[0].is_final);
        assert_eq!(runs[0].label.as_deref(), Some("first pass"));
        assert!(out.summary.contains("not final") && out.summary.contains("counted as equal") && out.summary.contains("Main criteria (0 of 3)"), "{}", out.summary);
        assert_eq!(out.data["run_id"], runs[0].id);
        assert!(out.blocks.iter().any(|b| matches!(b, Block::Link { label, to, .. } if label == "Show the working" && *to == format!("/dss/{id}"))));
        // every run is kept
        call(Some(&conn), &snap, &md, "run_decision", &json!({ "scenario_id": id })).unwrap();
        assert_eq!(store::runs(&conn, id).unwrap().len(), 2);
    }

    #[test]
    fn a_fully_judged_decision_runs_without_the_unjudged_note() {
        let (conn, snap, md) = world();
        let id = make(&conn, &snap, &md);
        let names = labels(&snap, &md, 3);
        call(Some(&conn), &snap, &md, "set_judgments", &json!({ "scenario_id": id, "judgments": [
            { "i": "Annual spend", "j": "Lead time", "value": 3 },
            { "i": "Annual spend", "j": "Support quality", "value": 3 },
            { "i": "Lead time", "j": "Support quality", "value": 1 },
            { "scope": "Support quality", "i": names[0], "j": names[1], "value": 3 },
            { "scope": "Support quality", "i": names[0], "j": names[2], "value": 5 },
            { "scope": "Support quality", "i": names[1], "j": names[2], "value": 2 },
        ] }))
        .unwrap();
        let out = call(Some(&conn), &snap, &md, "run_decision", &json!({ "scenario_id": id })).unwrap();
        assert!(!out.summary.contains("counted as equal"), "{}", out.summary);
        assert_eq!(out.data["unjudged_groups"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn marking_final_needs_the_users_yes_and_replaces_the_earlier_final() {
        let (conn, snap, md) = world();
        let id = make(&conn, &snap, &md);
        let r1 = call(Some(&conn), &snap, &md, "run_decision", &json!({ "scenario_id": id })).unwrap().data["run_id"].as_i64().unwrap();
        let r2 = call(Some(&conn), &snap, &md, "run_decision", &json!({ "scenario_id": id })).unwrap().data["run_id"].as_i64().unwrap();
        assert!(call(Some(&conn), &snap, &md, "mark_final_run", &json!({ "run_id": r1 })).unwrap_err().to_string().contains("not confirmed"));
        assert!(store::runs(&conn, id).unwrap().iter().all(|r| !r.is_final));
        call(Some(&conn), &snap, &md, "mark_final_run", &json!({ "run_id": r1, "confirmed": true })).unwrap();
        call(Some(&conn), &snap, &md, "mark_final_run", &json!({ "run_id": r2, "confirmed": true })).unwrap();
        let finals: Vec<i64> = store::runs(&conn, id).unwrap().iter().filter(|r| r.is_final).map(|r| r.id).collect();
        assert_eq!(finals, vec![r2], "one final run per scenario");
        assert!(call(Some(&conn), &snap, &md, "mark_final_run", &json!({ "run_id": 999, "confirmed": true })).is_err());
    }

    #[test]
    fn listing_shows_decisions_and_the_next_open_pairs() {
        let (conn, snap, md) = world();
        let none = call(Some(&conn), &snap, &md, "list_decisions", &json!({})).unwrap();
        assert!(none.summary.contains("No decisions"));
        let id = make(&conn, &snap, &md);
        let all = call(Some(&conn), &snap, &md, "list_decisions", &json!({})).unwrap();
        assert!(all.summary.contains("1 decisions"), "{}", all.summary);
        let one = call(Some(&conn), &snap, &md, "list_decisions", &json!({ "scenario_id": id })).unwrap();
        assert!(one.summary.contains("Next group: Main criteria") && one.summary.contains("3 pairs open"), "{}", one.summary);
        assert_eq!(one.data["next_open_pairs"].as_array().unwrap().len(), 3);
        assert!(call(Some(&conn), &snap, &md, "list_decisions", &json!({ "scenario_id": 42 })).is_err());
    }

    fn pane_of(out: &ToolOutput) -> (&str, &str, &Value) {
        match &out.blocks[..] {
            [Block::Pane { pane, action, props }] => (pane, action, props),
            other => panic!("one pane block expected, got {other:?}"),
        }
    }

    #[test]
    fn the_wizard_opens_with_what_the_user_said_and_saves_nothing() {
        let (conn, snap, md) = world();
        let names = labels(&snap, &md, 3);
        let out = call(Some(&conn), &snap, &md, "open_decision_wizard", &json!({ "goal": "Pick a supplier", "kind": "suppliers", "items": [names[0], names[1].to_uppercase()], "metrics": ["annual_spend"], "criteria": [{ "label": "Support quality" }] })).unwrap();
        let (pane, action, props) = pane_of(&out);
        assert_eq!((pane, action), ("dss_wizard", "open"));
        let cat = resources::catalogue("suppliers", &snap, &md).unwrap();
        assert_eq!(props["items"], json!([cat.items[0].id, cat.items[1].id]), "names become ids");
        assert_eq!(props["metrics"], json!(["annual_spend"]));
        assert_eq!(props["criteria"][0]["label"], "Support quality");
        assert_eq!(count(&conn), 0);
        assert!(out.summary.contains("side pane") && out.summary.contains("do not call propose_decision"), "{}", out.summary);
        // it needs no database and no arguments
        let bare = call(None, &snap, &md, "open_decision_wizard", &json!({})).unwrap();
        assert_eq!(pane_of(&bare).2, &json!({}));
    }

    #[test]
    fn custom_options_pass_through_for_strategies_from_the_conversation() {
        let (_, snap, md) = world();
        let out = call(None, &snap, &md, "open_decision_wizard", &json!({
            "name": "Rubber +15% response", "kind": "custom",
            "items": ["Hedge rubber forward", " Renegotiate tyre contract ", "Pass cost into price"],
            "criteria": [{ "label": "Cost", "direction": "cost" }, { "label": "Risk", "direction": "cost" }]
        }))
        .unwrap();
        let (_, _, props) = pane_of(&out);
        assert_eq!(props["kind"], "custom");
        assert_eq!(props["items"], json!(["Hedge rubber forward", "Renegotiate tyre contract", "Pass cost into price"]));
        assert_eq!(props["criteria"].as_array().unwrap().len(), 2);
        let e = call(None, &snap, &md, "open_decision_wizard", &json!({ "kind": "custom", "metrics": ["annual_spend"] })).unwrap_err().to_string();
        assert!(e.contains("custom"), "{e}");
    }

    #[test]
    fn the_wizard_names_what_it_could_not_resolve() {
        let (_, snap, md) = world();
        let e = call(None, &snap, &md, "open_decision_wizard", &json!({ "kind": "suppliers", "items": ["Nobody Ltd"] })).unwrap_err().to_string();
        assert!(e.contains("Nobody Ltd") && e.contains("Known:"), "{e}");
        assert!(call(None, &snap, &md, "open_decision_wizard", &json!({ "items": ["x"] })).unwrap_err().to_string().contains("kind"));
        assert!(call(None, &snap, &md, "update_wizard", &json!({ "step": "nowhere" })).unwrap_err().to_string().contains("Steps:"));
    }

    #[test]
    fn suggested_values_snap_to_the_saaty_scale() {
        assert_eq!(saaty_snap(3.0), 3.0);
        assert_eq!(saaty_snap(4.4), 4.0);
        assert_eq!(saaty_snap(8.6), 9.0);
        assert_eq!(saaty_snap(1.2), 1.0);
        assert!((saaty_snap(0.33) - 1.0 / 3.0).abs() < 1e-12);
        assert!((saaty_snap(0.5) - 0.5).abs() < 1e-12);
        assert!((saaty_snap(1.0 / 9.0) - 1.0 / 9.0).abs() < 1e-12);
        let (conn, snap, md) = world();
        let id = make(&conn, &snap, &md);
        let out = call(Some(&conn), &snap, &md, "update_wizard", &json!({ "scenario_id": id, "suggestions": [{ "i": "Annual spend", "j": "Lead time", "value": 0.33 }, { "i": "Annual spend", "j": "Support quality", "value": 4.6 }] })).unwrap();
        let (_, _, props) = pane_of(&out);
        assert!((props["suggestions"][0]["value"].as_f64().unwrap() - 1.0 / 3.0).abs() < 1e-12);
        assert_eq!(props["suggestions"][1]["value"], 5.0);
    }

    #[test]
    fn suggestions_are_drafts_resolved_to_ids_and_not_recorded() {
        let (conn, snap, md) = world();
        let id = make(&conn, &snap, &md);
        let out = call(Some(&conn), &snap, &md, "update_wizard", &json!({
            "scenario_id": id, "step": "judgments",
            "suggestions": [{ "i": "Annual spend", "j": "Lead time", "value": 3, "reason": "budget is tight" }]
        }))
        .unwrap();
        let (_, action, props) = pane_of(&out);
        assert_eq!(action, "update");
        assert_eq!(props["step"], "judgments");
        assert_eq!(props["suggestions"][0]["scope"], "criteria");
        assert_eq!(props["suggestions"][0]["i"], "annual_spend");
        assert_eq!(props["suggestions"][0]["reason"], "budget is tight");
        assert!(store::get(&conn, id).unwrap().unwrap().judgments.is_empty(), "nothing recorded until the user accepts");
        let bad_value = call(Some(&conn), &snap, &md, "update_wizard", &json!({ "scenario_id": id, "suggestions": [{ "i": "Annual spend", "j": "Lead time", "value": 12 }] }));
        assert!(bad_value.is_err());
        let no_id = call(Some(&conn), &snap, &md, "update_wizard", &json!({ "suggestions": [{ "i": "a", "j": "b", "value": 3 }] }));
        assert!(no_id.unwrap_err().to_string().contains("scenario_id"));
        let moon = call(Some(&conn), &snap, &md, "update_wizard", &json!({ "scenario_id": id, "suggestions": [{ "i": "Annual spend", "j": "Moon", "value": 3 }] }));
        assert!(moon.unwrap_err().to_string().contains("It holds:"));
    }

    #[test]
    fn the_tools_that_need_a_database_say_so_without_one() {
        let (_, snap, md) = world();
        for name in NEEDS_DB {
            assert!(call(None, &snap, &md, name, &json!({})).unwrap_err().to_string().contains("database"), "{name}");
        }
    }
}
