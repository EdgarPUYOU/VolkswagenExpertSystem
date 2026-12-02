//! AI assist for the DSS builder. The model only proposes: criteria to use, pairwise judgments
//! (with a reason each), and a plain-language explanation of a result. It never calculates; every
//! number in a result comes from `engine`. When no model is configured or a call fails, each
//! function falls back to a deterministic answer built from the measured data, marked `via: "metrics"`.

use super::engine::{self, DssResult};
use super::resources::Catalogue;
use super::{Direction, DssSpec, Judgment, JudgmentSource, CRITERIA_SCOPE, SUB_PREFIX};
use crate::services::finance::bad;
use crate::services::llm::ChatBackend;
use anyhow::Result;
use serde::Serialize;
use serde_json::{json, Value};

pub const WEIGHTINGS: [&str; 6] = ["ahp", "direct", "rank", "entropy", "critic", "hybrid"];
pub const RANKINGS: [&str; 3] = ["ahp_synthesis", "topsis", "saw"];

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct SuggestedCriterion {
    pub key: String,
    pub reason: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct Suggestion {
    pub rationale: String,
    pub criteria: Vec<SuggestedCriterion>,
    pub weighting: String,
    pub ranking: String,
    pub via: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct JudgeDrafts {
    pub judgments: Vec<Judgment>,
    pub via: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct Explanation {
    pub text: String,
    pub via: String,
}

/// The nearest value on the Saaty scale (1/9 .. 1 .. 9).
pub fn snap(v: f64) -> f64 {
    if !v.is_finite() || v <= 0.0 {
        return 1.0;
    }
    if v >= 1.0 {
        v.round().min(9.0)
    } else {
        1.0 / (1.0 / v).round().min(9.0)
    }
}

/// Pull the first JSON object out of a model reply, tolerating code fences and surrounding prose.
pub fn extract_json(text: &str) -> Option<Value> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    if end < start {
        return None;
    }
    serde_json::from_str(&text[start..=end]).ok()
}

const SYSTEM: &str = "You help a stakeholder build an explainable multi-criteria decision (AHP and related methods). \
You only propose; a separate engine does all calculations. Use only the data in the message, never invent figures. \
Answer with exactly the JSON object requested, no prose around it, unless told to write text.";

/// One model call. Returns the reply text, or the error.
async fn ask<B: ChatBackend>(backend: &B, model: &str, user: String) -> Result<String> {
    let body = json!({
        "model": model,
        "temperature": 0.2,
        "messages": [{ "role": "system", "content": SYSTEM }, { "role": "user", "content": user }],
    });
    let reply = backend.complete(body).await?;
    Ok(reply["choices"][0]["message"]["content"].as_str().unwrap_or("").to_string())
}

fn dir_word(d: Direction) -> &'static str {
    if d == Direction::Cost { "cost (lower is better)" } else { "benefit (higher is better)" }
}

// ---------------------------------------------------------------- suggest

fn words(s: &str) -> Vec<String> {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() >= 3).map(String::from).collect()
}

fn suggest_from_metrics(goal: &str, cat: &Catalogue, note: &str) -> Suggestion {
    let goal_words = words(goal);
    let mut scored: Vec<(usize, &super::resources::Metric)> = cat
        .metrics
        .iter()
        .map(|m| {
            let hay = format!("{} {} {}", m.key, m.label, m.description).to_lowercase();
            (goal_words.iter().filter(|w| hay.contains(w.as_str())).count(), m)
        })
        .collect();
    let matched = scored.iter().any(|(n, _)| *n > 0);
    let picked: Vec<SuggestedCriterion> = if matched {
        scored.sort_by(|a, b| b.0.cmp(&a.0));
        scored.iter().filter(|(n, _)| *n > 0).take(5).map(|(_, m)| SuggestedCriterion { key: m.key.clone(), reason: format!("{} matches words in the goal", m.label) }).collect()
    } else {
        cat.metrics.iter().take(3).map(|m| SuggestedCriterion { key: m.key.clone(), reason: format!("{} is a common measure for {}", m.label, cat.kind) }).collect()
    };
    Suggestion { rationale: note.to_string(), criteria: picked, weighting: "ahp".into(), ranking: "ahp_synthesis".into(), via: "metrics".into() }
}

pub async fn suggest<B: ChatBackend>(backend: Option<&B>, model: &str, goal: &str, cat: &Catalogue) -> Result<Suggestion> {
    if goal.trim().is_empty() {
        return bad("describe the goal of the decision first");
    }
    let fallback = |why: &str| suggest_from_metrics(goal, cat, why);
    let Some(backend) = backend else {
        return Ok(fallback("No language model is configured, so metrics were matched to the goal by keywords."));
    };
    let metrics: Vec<Value> = cat
        .metrics
        .iter()
        .map(|m| json!({ "key": m.key, "label": m.label, "unit": m.unit, "direction": dir_word(m.direction), "description": m.description }))
        .collect();
    let user = format!(
        "Goal of the decision: {goal}\nAlternatives are {kind}.\nMeasured metrics available (use these keys only):\n{}\n\n\
         Pick the 2 to 5 metrics that matter for this goal. Return JSON: {{\"rationale\": string, \"criteria\": [{{\"key\": string, \"reason\": string}}], \
         \"weighting\": one of {WEIGHTINGS:?}, \"ranking\": one of {RANKINGS:?}}}",
        serde_json::to_string_pretty(&metrics)?,
        kind = cat.kind
    );
    let text = match ask(backend, model, user).await {
        Ok(t) => t,
        Err(e) => return Ok(fallback(&format!("The language model could not be reached ({e}); metrics were matched by keywords."))),
    };
    let Some(v) = extract_json(&text) else {
        return Ok(fallback("The language model's answer could not be read; metrics were matched by keywords."));
    };
    let criteria: Vec<SuggestedCriterion> = v["criteria"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let key = c["key"].as_str()?;
            cat.metrics.iter().find(|m| m.key == key)?;
            Some(SuggestedCriterion { key: key.to_string(), reason: c["reason"].as_str().unwrap_or("").to_string() })
        })
        .fold(Vec::new(), |mut acc, c| {
            if !acc.iter().any(|x: &SuggestedCriterion| x.key == c.key) {
                acc.push(c);
            }
            acc
        });
    if criteria.is_empty() {
        return Ok(fallback("The language model named no known metric; metrics were matched by keywords."));
    }
    let pick = |field: &str, allowed: &[&str], default: &str| -> String {
        v[field].as_str().filter(|x| allowed.contains(x)).unwrap_or(default).to_string()
    };
    Ok(Suggestion {
        rationale: v["rationale"].as_str().unwrap_or("").to_string(),
        criteria,
        weighting: pick("weighting", &WEIGHTINGS, "ahp"),
        ranking: pick("ranking", &RANKINGS, "ahp_synthesis"),
        via: "model".into(),
    })
}

// ---------------------------------------------------------------- judge

/// Items of a scope in spec order: the top-level criteria, the children of a group, or the alternatives.
fn items_of<'a>(spec: &'a DssSpec, scope: &str) -> Result<Vec<(&'a str, &'a str)>> {
    spec.scope_items(scope).ok_or_else(|| crate::services::finance::BadRequest(format!("'{scope}' is not something that is compared")).into())
}

fn parse_judgments(v: &Value, scope: &str, items: &[(&str, &str)]) -> Vec<Judgment> {
    let pos = |id: &str| items.iter().position(|(i, _)| *i == id);
    let mut out: Vec<Judgment> = Vec::new();
    for e in v["judgments"].as_array().into_iter().flatten() {
        let (Some(i), Some(j)) = (e["i"].as_str(), e["j"].as_str()) else { continue };
        let (Some(pi), Some(pj)) = (pos(i), pos(j)) else { continue };
        let Some(value) = e["value"].as_f64().filter(|x| x.is_finite() && *x > 0.0) else { continue };
        if pi == pj {
            continue;
        }
        let (a, b, value) = if pi < pj { (i, j, value) } else { (j, i, 1.0 / value) };
        if out.iter().any(|x| x.i == a && x.j == b) {
            continue;
        }
        let note = e["reason"].as_str().map(str::trim).filter(|r| !r.is_empty()).map(String::from);
        out.push(Judgment { scope: scope.into(), i: a.into(), j: b.into(), value: snap(value), source: JudgmentSource::Ai, note });
    }
    out
}

fn judge_from_values(spec: &DssSpec, scope: &str) -> Option<Vec<Judgment>> {
    let c = spec.criteria.iter().find(|c| c.id == scope).filter(|c| c.is_measured())?;
    let values: Vec<f64> = spec.alternatives.iter().map(|a| c.values[&a.id]).collect();
    let (m, _) = engine::derive_matrix(&values, c.direction);
    let mut out = Vec::new();
    for (i, a) in spec.alternatives.iter().enumerate() {
        for (j, b) in spec.alternatives.iter().enumerate().skip(i + 1) {
            out.push(Judgment {
                scope: scope.into(),
                i: a.id.clone(),
                j: b.id.clone(),
                value: snap(m[i][j]),
                source: JudgmentSource::Ai,
                note: Some(format!("ratio of measured values ({}: {}, {}: {})", a.label, values[i], b.label, values[j])),
            });
        }
    }
    Some(out)
}

pub async fn judge<B: ChatBackend>(backend: Option<&B>, model: &str, goal: &str, spec: &DssSpec, scope: &str) -> Result<JudgeDrafts> {
    let items = items_of(spec, scope)?;
    let measured = judge_from_values(spec, scope);
    let from_data = |measured: Option<Vec<Judgment>>| measured.map(|judgments| JudgeDrafts { judgments, via: "metrics".into() });
    let Some(backend) = backend else {
        return from_data(measured).ok_or_else(|| crate::services::finance::BadRequest("a language model is needed to suggest these judgments; none is configured".into()).into());
    };

    let mut pairs = Vec::new();
    for (k, (a, _)) in items.iter().enumerate() {
        for (b, _) in items.iter().skip(k + 1) {
            pairs.push(format!("{a} vs {b}"));
        }
    }
    let list: Vec<String> = items.iter().map(|(id, label)| format!("- {id}: {label}")).collect();
    let (what, data) = if scope == CRITERIA_SCOPE || scope.starts_with(SUB_PREFIX) {
        let crit: Vec<String> = items
            .iter()
            .filter_map(|(id, _)| spec.criteria.iter().find(|c| c.id == *id))
            .map(|c| format!("- {}: {} [{}{}]", c.id, c.label, dir_word(c.direction), c.unit.as_ref().map(|u| format!(", unit {u}")).unwrap_or_default()))
            .collect();
        let within = scope.strip_prefix(SUB_PREFIX).and_then(|g| spec.criteria.iter().find(|c| c.id == g)).map(|g| format!(" within the group '{}'", g.label)).unwrap_or_default();
        (format!("how much more important the first criterion is than the second{within} for the goal"), crit.join("\n"))
    } else {
        let c = spec.criteria.iter().find(|c| c.id == scope).expect("scope checked above");
        let table = if c.is_measured() {
            let rows: Vec<String> = spec.alternatives.iter().map(|a| format!("- {}: {} {}", a.id, c.values[&a.id], c.unit.clone().unwrap_or_default())).collect();
            format!("Measured values:\n{}", rows.join("\n"))
        } else {
            "No measured values exist. Judge only the pairs you can justify from the names and the goal; skip the rest.".to_string()
        };
        (format!("how much better the first alternative is than the second under the criterion '{}' [{}]", c.label, dir_word(c.direction)), table)
    };
    let user = format!(
        "Goal of the decision: {goal}\nItems:\n{}\n{data}\n\nFor each pair below give {what}. Use the Saaty scale: 1 equal, 3 moderate, 5 strong, 7 very strong, 9 extreme \
         (2, 4, 6, 8 in between); a value below 1 (1/3, 1/5, ...) means the second item is better. Give a one-sentence reason grounded in the data.\n\
         Pairs:\n{}\nReturn JSON: {{\"judgments\": [{{\"i\": id, \"j\": id, \"value\": number, \"reason\": string}}]}}",
        list.join("\n"),
        pairs.join("\n"),
    );
    match ask(backend, model, user).await {
        Ok(text) => match extract_json(&text) {
            Some(v) => Ok(JudgeDrafts { judgments: parse_judgments(&v, scope, &items), via: "model".into() }),
            None => from_data(measured).ok_or_else(|| crate::services::finance::BadRequest("the language model's answer could not be read".into()).into()),
        },
        Err(e) => from_data(measured).ok_or(e),
    }
}

// ---------------------------------------------------------------- explain

fn explain_from_result(goal: &str, spec: &DssSpec, r: &DssResult) -> String {
    let first = &r.ranking[0];
    let mut t = format!("For **{goal}**, **{}** ranks first with a score of {:.3}", first.label, first.score);
    if let Some(second) = r.ranking.get(1) {
        t.push_str(&format!(", ahead of **{}** ({:.3}) by a margin of {:.3}.", second.label, second.score, r.sensitivity.margin));
    } else {
        t.push('.');
    }
    let method = serde_json::to_value(&spec.weighting).ok().and_then(|v| v["method"].as_str().map(String::from)).unwrap_or_default();
    let mut weights: Vec<_> = r.criteria.iter().collect();
    weights.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    let list: Vec<String> = weights.iter().map(|c| format!("{} {:.0}%", c.label, c.weight * 100.0)).collect();
    t.push_str(&format!("\n\nCriterion weights ({method} weighting): {}.", list.join(", ")));
    if r.sensitivity.stable {
        t.push_str(&format!("\n\nSensitivity: the winner stays first when any single weight moves by {:.0}% up or down.", r.sensitivity.delta * 100.0));
    } else {
        let flips: Vec<String> = r
            .sensitivity
            .rows
            .iter()
            .filter(|x| x.winner_changes)
            .map(|x| {
                let label = r.criteria.iter().find(|c| c.id == x.criterion).map_or(x.criterion.as_str(), |c| c.label.as_str());
                match (x.flip_at_pct, x.flip_direction.as_deref()) {
                    (Some(p), Some(d)) => format!("{label} ({d} {p:.0}%)"),
                    _ => label.to_string(),
                }
            })
            .collect();
        t.push_str(&format!("\n\nSensitivity: the result is not robust. First place changes when these weights move: {}.", flips.join(", ")));
    }
    if !r.warnings.is_empty() {
        t.push_str("\n\nCheck before relying on this:\n");
        for w in &r.warnings {
            t.push_str(&format!("- {w}\n"));
        }
    }
    t.trim_end().to_string()
}

pub async fn explain<B: ChatBackend>(backend: Option<&B>, model: &str, goal: &str, spec: &DssSpec, result: &DssResult) -> Result<Explanation> {
    let fallback = || Explanation { text: explain_from_result(goal, spec, result), via: "metrics".into() };
    let Some(backend) = backend else {
        return Ok(fallback());
    };
    let summary = json!({
        "goal": goal,
        "weighting": serde_json::to_value(&spec.weighting)?["method"],
        "ranking_method": result.ranking_method,
        "weights": result.criteria.iter().map(|c| json!({ "criterion": c.label, "direction": c.direction, "weight_percent": (c.weight * 1000.0).round() / 10.0 })).collect::<Vec<_>>(),
        "ranking": result.ranking.iter().take(6).map(|r| json!({ "rank": r.rank, "alternative": r.label, "score": (r.score * 1000.0).round() / 1000.0 })).collect::<Vec<_>>(),
        "margin_first_to_second": result.sensitivity.margin,
        "stable_under_weight_changes": result.sensitivity.stable,
        "weights_that_flip_the_winner": result.sensitivity.rows.iter().filter(|x| x.winner_changes).map(|x| json!({ "criterion": x.criterion, "flip_at_percent": x.flip_at_pct, "direction": x.flip_direction })).collect::<Vec<_>>(),
        "warnings": result.warnings,
    });
    let user = format!(
        "Explain this decision result to a non-technical stakeholder in at most 180 words of markdown. Say what ranks first and why (weights and the criteria that drove it), \
         how close the runner-up is, and any caveat (warnings, instability). Use only these numbers.\n{}",
        serde_json::to_string_pretty(&summary)?
    );
    match ask(backend, model, user).await {
        Ok(t) if !t.trim().is_empty() => Ok(Explanation { text: t.trim().to_string(), via: "model".into() }),
        _ => Ok(fallback()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::dss::rank::RankingMethod;
    use crate::services::dss::resources::{Item, Metric};
    use crate::services::dss::{Alternative, Criterion, WeightingSpec};
    use anyhow::anyhow;
    use std::collections::{BTreeMap, VecDeque};
    use std::sync::Mutex;

    struct Script {
        replies: Mutex<VecDeque<Result<Value>>>,
        seen: Mutex<Vec<Value>>,
    }
    impl Script {
        fn says(texts: &[&str]) -> Script {
            Script { replies: Mutex::new(texts.iter().map(|t| Ok(json!({ "choices": [{ "message": { "role": "assistant", "content": t } }] }))).collect()), seen: Mutex::new(vec![]) }
        }
        fn fails() -> Script {
            Script { replies: Mutex::new(VecDeque::from([Err(anyhow!("model API error: boom"))])), seen: Mutex::new(vec![]) }
        }
        fn prompt(&self) -> String {
            self.seen.lock().unwrap().iter().map(|b| b["messages"].to_string()).collect::<Vec<_>>().join("\n")
        }
    }
    impl ChatBackend for Script {
        async fn complete(&self, body: Value) -> Result<Value> {
            self.seen.lock().unwrap().push(body);
            self.replies.lock().unwrap().pop_front().unwrap_or_else(|| Err(anyhow!("script ran out")))
        }
    }
    const NONE: Option<&Script> = None;

    fn metric(key: &str, label: &str, dir: Direction, desc: &str) -> Metric {
        Metric { key: key.into(), label: label.into(), unit: "x".into(), direction: dir, description: desc.into() }
    }
    fn cat() -> Catalogue {
        Catalogue {
            kind: "suppliers".into(),
            metrics: vec![
                metric("annual_spend", "Annual spend", Direction::Cost, "Yearly spend across contracts."),
                metric("lead_time_days", "Lead time", Direction::Cost, "Days from order to delivery."),
                metric("revenue_at_risk", "Revenue at risk", Direction::Cost, "Revenue of dependent models."),
                metric("alternative_suppliers", "Alternative suppliers", Direction::Benefit, "Other suppliers on its contracts."),
            ],
            items: vec![Item { id: "a".into(), label: "A".into(), iri: None, values: BTreeMap::new() }],
        }
    }
    fn spec() -> DssSpec {
        let vals = |a: f64, b: f64, c: f64| BTreeMap::from([("a".to_string(), a), ("b".to_string(), b), ("c".to_string(), c)]);
        DssSpec {
            alternatives: ["a", "b", "c"].iter().map(|i| Alternative { id: i.to_string(), label: i.to_uppercase(), iri: None }).collect(),
            criteria: vec![
                Criterion { id: "spend".into(), label: "Spend".into(), direction: Direction::Cost, unit: Some("EUR".into()), metric: None, parent: None, values: vals(100.0, 50.0, 25.0) },
                Criterion { id: "trust".into(), label: "Trust".into(), direction: Direction::Benefit, unit: None, metric: None, parent: None, values: BTreeMap::new() },
            ],
            weighting: WeightingSpec::Ahp,
            ranking: RankingMethod::AhpSynthesis,
            priority: Default::default(),
        }
    }
    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    // ---- helpers

    #[test]
    fn snap_lands_on_the_saaty_scale() {
        assert_eq!(snap(1.0), 1.0);
        assert_eq!(snap(3.4), 3.0);
        assert_eq!(snap(3.6), 4.0);
        assert_eq!(snap(20.0), 9.0);
        assert_eq!(snap(1.2), 1.0);
        assert!(close(snap(0.34), 1.0 / 3.0));
        assert!(close(snap(0.01), 1.0 / 9.0));
        assert_eq!(snap(f64::NAN), 1.0);
        assert_eq!(snap(-4.0), 1.0);
    }

    #[test]
    fn json_is_found_inside_fences_and_prose() {
        assert_eq!(extract_json(r#"{"a":1}"#).unwrap()["a"], 1);
        assert_eq!(extract_json("Here you go:\n```json\n{\"a\": 2}\n```\nHope it helps").unwrap()["a"], 2);
        assert!(extract_json("no json here").is_none());
        assert!(extract_json("{broken").is_none());
    }

    // ---- suggest

    #[tokio::test]
    async fn suggest_keeps_only_known_metric_keys_and_valid_methods() {
        let m = Script::says(&[r#"```json
        {"rationale":"Cost and delivery matter most","criteria":[{"key":"annual_spend","reason":"cost"},{"key":"made_up","reason":"x"},{"key":"lead_time_days","reason":"speed"}],"weighting":"critic","ranking":"warp_drive"}
        ```"#]);
        let s = suggest(Some(&m), "m", "Pick the cheapest fast supplier", &cat()).await.unwrap();
        assert_eq!(s.via, "model");
        assert_eq!(s.criteria.iter().map(|c| c.key.as_str()).collect::<Vec<_>>(), vec!["annual_spend", "lead_time_days"]);
        assert_eq!(s.criteria[0].reason, "cost");
        assert_eq!(s.weighting, "critic");
        assert_eq!(s.ranking, "ahp_synthesis", "unknown method falls back to the default");
        assert_eq!(s.rationale, "Cost and delivery matter most");
        let prompt = m.prompt();
        assert!(prompt.contains("Pick the cheapest fast supplier") && prompt.contains("lead_time_days") && prompt.contains("Days from order"));
    }

    #[tokio::test]
    async fn suggest_falls_back_when_there_is_no_model_or_it_fails_or_returns_nothing_usable() {
        let goal = "Reduce lead time and spend";
        let none = suggest(NONE, "m", goal, &cat()).await.unwrap();
        assert_eq!(none.via, "metrics");
        let keys: Vec<&str> = none.criteria.iter().map(|c| c.key.as_str()).collect();
        assert!(keys.contains(&"lead_time_days") && keys.contains(&"annual_spend"), "{keys:?}");

        let failing = Script::fails();
        let f = suggest(Some(&failing), "m", goal, &cat()).await.unwrap();
        assert_eq!(f.via, "metrics");

        let junk = Script::says(&["I cannot help"]);
        assert_eq!(suggest(Some(&junk), "m", goal, &cat()).await.unwrap().via, "metrics");

        let empty = Script::says(&[r#"{"criteria":[{"key":"nope","reason":""}]}"#]);
        assert_eq!(suggest(Some(&empty), "m", goal, &cat()).await.unwrap().via, "metrics");
    }

    #[tokio::test]
    async fn the_fallback_still_suggests_something_for_a_goal_that_matches_nothing() {
        let s = suggest(NONE, "m", "zzz", &cat()).await.unwrap();
        assert_eq!(s.criteria.len(), 3);
        assert!(s.criteria.iter().all(|c| cat().metrics.iter().any(|m| m.key == c.key)));
        assert!(suggest(NONE, "m", "  ", &cat()).await.is_err(), "a goal is required");
    }

    // ---- judge

    #[tokio::test]
    async fn judge_turns_model_pairs_into_draft_judgments_in_spec_order() {
        let m = Script::says(&[r#"{"judgments":[
            {"i":"a","j":"b","value":3.4,"reason":"A is a bit better"},
            {"i":"c","j":"a","value":5,"reason":"C beats A"},
            {"i":"a","j":"b","value":9,"reason":"duplicate"},
            {"i":"a","j":"zzz","value":2,"reason":"unknown"},
            {"i":"b","j":"c","value":0,"reason":"bad value"}
        ]}"#]);
        let d = judge(Some(&m), "m", "Pick one", &spec(), "trust").await.unwrap();
        assert_eq!(d.via, "model");
        let get = |i: &str, j: &str| d.judgments.iter().find(|x| x.i == i && x.j == j);
        assert_eq!(get("a", "b").unwrap().value, 3.0, "snapped to the scale, first one wins");
        let ac = get("a", "c").unwrap();
        assert!(close(ac.value, 0.2), "reversed pair becomes a reciprocal in spec order: {}", ac.value);
        assert_eq!(ac.note.as_deref(), Some("C beats A"));
        assert!(d.judgments.iter().all(|x| x.source == JudgmentSource::Ai && x.scope == "trust"));
        assert!(get("b", "c").is_none(), "a zero value is dropped, not invented");
        assert_eq!(d.judgments.len(), 2, "{:?}", d.judgments.iter().map(|j| (&j.i, &j.j)).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn judge_shows_the_model_the_measured_values_it_must_ground_on() {
        let m = Script::says(&[r#"{"judgments":[]}"#]);
        judge(Some(&m), "m", "Pick one", &spec(), "spend").await.unwrap();
        let p = m.prompt();
        assert!(p.contains("100") && p.contains("25") && p.contains("EUR") && p.contains("cost"), "{p}");
    }

    #[tokio::test]
    async fn judge_criteria_scope_describes_the_criteria() {
        let m = Script::says(&[r#"{"judgments":[{"i":"spend","j":"trust","value":3,"reason":"money first"}]}"#]);
        let d = judge(Some(&m), "m", "Keep cost down", &spec(), CRITERIA_SCOPE).await.unwrap();
        assert_eq!(d.judgments.len(), 1);
        assert_eq!(d.judgments[0].scope, CRITERIA_SCOPE);
        assert!(m.prompt().contains("Keep cost down") && m.prompt().contains("Spend") && m.prompt().contains("Trust"));
    }

    #[tokio::test]
    async fn judge_falls_back_to_measured_ratios_for_a_measured_criterion() {
        let d = judge(NONE, "m", "x", &spec(), "spend").await.unwrap();
        assert_eq!(d.via, "metrics");
        assert_eq!(d.judgments.len(), 3);
        let ab = d.judgments.iter().find(|x| x.i == "a" && x.j == "b").unwrap();
        assert!(close(ab.value, 0.5), "cost 100 vs 50: A is half as good: {}", ab.value);
        let ac = d.judgments.iter().find(|x| x.i == "a" && x.j == "c").unwrap();
        assert!(close(ac.value, 0.25));
        assert!(ab.note.as_deref().is_some_and(|n| n.contains("measured")));
        assert!(d.judgments.iter().all(|x| x.source == JudgmentSource::Ai));
        let failing = Script::fails();
        assert_eq!(judge(Some(&failing), "m", "x", &spec(), "spend").await.unwrap().via, "metrics");
    }

    #[tokio::test]
    async fn judge_cannot_invent_judgments_without_a_model() {
        assert!(judge(NONE, "m", "x", &spec(), "trust").await.is_err(), "a judged criterion has no data to derive from");
        assert!(judge(NONE, "m", "x", &spec(), CRITERIA_SCOPE).await.is_err());
        let failing = Script::fails();
        assert!(judge(Some(&failing), "m", "x", &spec(), CRITERIA_SCOPE).await.is_err(), "the model error is reported, nothing is made up");
        assert!(judge(NONE, "m", "x", &spec(), "ghost").await.is_err(), "unknown scope");
    }

    fn tree() -> DssSpec {
        let mut s = spec();
        s.criteria = vec![
            Criterion { id: "cost".into(), label: "Cost".into(), direction: Direction::Cost, unit: None, metric: None, parent: None, values: BTreeMap::new() },
            Criterion { id: "price".into(), label: "Price".into(), direction: Direction::Cost, unit: Some("EUR".into()), metric: None, parent: Some("cost".into()), values: BTreeMap::from([("a".to_string(), 3.0), ("b".to_string(), 2.0), ("c".to_string(), 1.0)]) },
            Criterion { id: "upkeep".into(), label: "Upkeep".into(), direction: Direction::Cost, unit: None, metric: None, parent: Some("cost".into()), values: BTreeMap::new() },
            Criterion { id: "trust".into(), label: "Trust".into(), direction: Direction::Benefit, unit: None, metric: None, parent: None, values: BTreeMap::new() },
        ];
        s
    }

    #[tokio::test]
    async fn judge_compares_the_children_of_a_group_and_only_the_top_level_at_the_top() {
        let m = Script::says(&[r#"{"judgments":[{"i":"upkeep","j":"price","value":3,"reason":"running cost dominates"},{"i":"price","j":"trust","value":2,"reason":"not a sibling"}]}"#]);
        let d = judge(Some(&m), "m", "Keep cost low", &tree(), "sub:cost").await.unwrap();
        assert_eq!(d.judgments.len(), 1, "trust is not a child of cost, so that pair is dropped");
        let x = &d.judgments[0];
        assert_eq!((x.scope.as_str(), x.i.as_str(), x.j.as_str()), ("sub:cost", "price", "upkeep"));
        assert!(close(x.value, 1.0 / 3.0), "reversed pair becomes a reciprocal in child order");
        let p = m.prompt();
        assert!(p.contains("Price") && p.contains("Upkeep") && p.contains("Cost") && !p.contains("Trust"), "{p}");

        let m2 = Script::says(&[r#"{"judgments":[{"i":"cost","j":"trust","value":4,"reason":"budget"},{"i":"price","j":"trust","value":9,"reason":"nested"}]}"#]);
        let top = judge(Some(&m2), "m", "g", &tree(), CRITERIA_SCOPE).await.unwrap();
        assert_eq!(top.judgments.len(), 1);
        assert!(!m2.prompt().contains("Upkeep"), "sub-criteria are not compared at the top");
    }

    #[tokio::test]
    async fn judge_rejects_scopes_that_do_not_exist_in_the_tree() {
        assert!(judge(NONE, "m", "g", &tree(), "sub:price").await.is_err(), "price is a leaf");
        assert!(judge(NONE, "m", "g", &tree(), "cost").await.is_err(), "cost is a group");
        let d = judge(NONE, "m", "g", &tree(), "price").await.unwrap();
        assert_eq!(d.via, "metrics", "a measured leaf still derives from its values");
    }

    // ---- explain

    fn result() -> DssResult {
        let mut s = spec();
        s.weighting = WeightingSpec::Direct { weights: BTreeMap::from([("spend".to_string(), 3.0), ("trust".to_string(), 1.0)]) };
        engine::evaluate(&s, &[Judgment { scope: "trust".into(), i: "a".into(), j: "b".into(), value: 1.0 / 3.0, source: JudgmentSource::Manual, note: None }]).unwrap()
    }

    #[tokio::test]
    async fn explain_falls_back_to_a_template_built_from_the_result() {
        let r = result();
        let e = explain(NONE, "m", "Pick a supplier", &spec(), &r).await.unwrap();
        assert_eq!(e.via, "metrics");
        let winner = &r.ranking[0].label;
        assert!(e.text.contains(winner), "{}", e.text);
        assert!(e.text.contains("Spend"), "names the heaviest criterion");
        assert!(e.text.contains("75%"), "its weight in percent: {}", e.text);
        assert!(e.text.contains("Pick a supplier"));
        assert!(e.text.to_lowercase().contains("sensitiv") || e.text.to_lowercase().contains("margin"));
    }

    #[tokio::test]
    async fn explain_uses_the_model_text_and_gives_it_only_the_results_numbers() {
        let m = Script::says(&["The best choice is C because it is cheapest."]);
        let r = result();
        let e = explain(Some(&m), "m", "Pick a supplier", &spec(), &r).await.unwrap();
        assert_eq!(e.via, "model");
        assert_eq!(e.text, "The best choice is C because it is cheapest.");
        let p = m.prompt();
        assert!(p.contains(&r.ranking[0].label) && p.contains("Pick a supplier") && p.contains("Spend"));
        let failing = Script::fails();
        assert_eq!(explain(Some(&failing), "m", "g", &spec(), &r).await.unwrap().via, "metrics");
        let blank = Script::says(&["   "]);
        assert_eq!(explain(Some(&blank), "m", "g", &spec(), &r).await.unwrap().via, "metrics");
    }

    #[tokio::test]
    async fn explain_template_mentions_warnings_and_instability() {
        let mut s = spec();
        s.criteria.push(Criterion { id: "x".into(), label: "X".into(), direction: Direction::Benefit, unit: None, metric: None, parent: None, values: BTreeMap::new() });
        s.weighting = WeightingSpec::Ahp;
        let js = [
            Judgment { scope: CRITERIA_SCOPE.into(), i: "spend".into(), j: "trust".into(), value: 9.0, source: JudgmentSource::Manual, note: None },
            Judgment { scope: CRITERIA_SCOPE.into(), i: "trust".into(), j: "x".into(), value: 9.0, source: JudgmentSource::Manual, note: None },
            Judgment { scope: CRITERIA_SCOPE.into(), i: "spend".into(), j: "x".into(), value: 1.0 / 9.0, source: JudgmentSource::Manual, note: None },
        ];
        let r = engine::evaluate(&s, &js).unwrap();
        let e = explain(NONE, "m", "g", &s, &r).await.unwrap();
        assert!(e.text.contains("inconsistent"), "{}", e.text);
    }
}
