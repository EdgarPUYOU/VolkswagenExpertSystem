//! What the HTTP layer calls: resource catalogues, creating a scenario from a resource pick, and
//! stateless previews. Everything else is `store` and `engine` directly.
use super::engine::{self, DssResult};
use super::resources::{self, Catalogue};
use super::store::{self, NewScenario};
use super::{Criterion, Direction, DssSpec, Judgment};
use crate::services::finance::{bad, Snapshot};
use crate::services::market::MarketData;
use anyhow::Result;
use rusqlite::Connection;
use serde::Deserialize;

/// Create a scenario either from a resource pick (`items` and `metrics`) or from a full `spec`.
#[derive(Deserialize, Debug, Default)]
pub struct CreateRequest {
    pub name: String,
    #[serde(default)]
    pub goal: String,
    pub resource_kind: Option<String>,
    #[serde(default)]
    pub items: Vec<String>,
    #[serde(default)]
    pub metrics: Vec<String>,
    /// Criteria of the user's own, added next to the measured ones and judged by pairwise comparison.
    #[serde(default)]
    pub criteria: Vec<NewCriterion>,
    pub spec: Option<DssSpec>,
}

#[derive(Deserialize, serde::Serialize, Debug, Clone)]
pub struct NewCriterion {
    pub label: String,
    #[serde(default)]
    pub direction: Direction,
    /// Makes this a sub-criterion: the label (or id) of another criterion, which must come earlier in the list
    /// or already be in the spec. That criterion becomes a group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}

/// Append the user's own criteria. Ids come from the label and never collide with an existing id.
fn add_own_criteria(spec: &mut DssSpec, own: &[NewCriterion]) -> Result<()> {
    for c in own {
        let label = c.label.trim();
        if label.is_empty() {
            return bad("a criterion needs a name");
        }
        let base: String = {
            let s: String = label.chars().map(|ch| if ch.is_ascii_alphanumeric() { ch.to_ascii_lowercase() } else { '_' }).collect();
            let s = s.split('_').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("_");
            if s.is_empty() { "criterion".into() } else { s }
        };
        let mut id = base.clone();
        let mut n = 2;
        while id == super::CRITERIA_SCOPE || spec.criteria.iter().any(|x| x.id == id) {
            id = format!("{base}_{n}");
            n += 1;
        }
        let parent = match c.parent.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            None => None,
            Some(p) => {
                let Some(pi) = spec.criteria.iter().position(|x| x.id == p || x.label.eq_ignore_ascii_case(p)) else {
                    return bad(format!("the parent '{p}' of '{label}' is not a criterion that comes before it"));
                };
                // a group holds no values of its own
                let parent = &mut spec.criteria[pi];
                if parent.metric.is_some() || !parent.values.is_empty() {
                    return bad(format!("'{}' is measured from the data and cannot have sub-criteria", parent.label));
                }
                Some(parent.id.clone())
            }
        };
        spec.criteria.push(Criterion { id, label: label.to_string(), direction: c.direction, unit: None, metric: None, parent, values: Default::default() });
    }
    Ok(())
}

/// The kind and spec a request describes, without saving anything.
pub fn build_spec(snap: &Snapshot, md: &MarketData, req: &CreateRequest) -> Result<(String, DssSpec)> {
    let (kind, mut spec) = match (&req.spec, req.items.is_empty()) {
        (Some(spec), _) => (req.resource_kind.clone().unwrap_or_else(|| "custom".into()), spec.clone()),
        (None, false) => {
            let Some(kind) = req.resource_kind.clone() else {
                return bad("name the resource kind the items come from");
            };
            let cat = resources::catalogue(&kind, snap, md)?;
            (kind, resources::build_spec(&cat, &req.items, &req.metrics)?)
        }
        (None, true) => return bad("pick resources to compare or send a full spec"),
    };
    add_own_criteria(&mut spec, &req.criteria)?;
    Ok((kind, spec))
}

pub fn create(conn: &Connection, snap: &Snapshot, md: &MarketData, req: CreateRequest) -> Result<i64> {
    let (kind, spec) = build_spec(snap, md, &req)?;
    store::create(conn, &NewScenario { name: req.name, goal: req.goal, resource_kind: kind, spec })
}

/// Run a spec with judgments without saving anything. Used for live feedback while editing.
pub fn preview(spec: &DssSpec, judgments: &[Judgment]) -> Result<DssResult> {
    engine::evaluate(spec, judgments)
}

pub fn catalogue(kind: &str, snap: &Snapshot, md: &MarketData) -> Result<Catalogue> {
    resources::catalogue(kind, snap, md)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::dss::JudgmentSource;

    fn world() -> (Connection, Snapshot, MarketData) {
        let (kg, mut conn) = crate::kg::load_for_test();
        crate::seed::seed(&kg, &mut conn).unwrap();
        let snap = Snapshot::load(&kg, &conn).unwrap();
        let md = MarketData::load(&kg, &conn).unwrap();
        (conn, snap, md)
    }

    fn req(items: usize) -> CreateRequest {
        let (_, snap, md) = world();
        let cat = resources::catalogue("suppliers", &snap, &md).unwrap();
        CreateRequest {
            name: "Pick a supplier".into(),
            goal: "Choose the supplier to expand".into(),
            resource_kind: Some("suppliers".into()),
            items: cat.items.iter().take(items).map(|i| i.id.clone()).collect(),
            metrics: vec!["annual_spend".into(), "lead_time_days".into()],
            criteria: vec![],
            spec: None,
        }
    }

    #[test]
    fn a_resource_pick_becomes_a_scenario_with_measured_criteria() {
        let (conn, snap, md) = world();
        let id = create(&conn, &snap, &md, req(3)).unwrap();
        let s = store::get(&conn, id).unwrap().unwrap();
        assert_eq!(s.resource_kind, "suppliers");
        assert_eq!(s.spec.alternatives.len(), 3);
        assert_eq!(s.spec.criteria.len(), 2);
        assert!(s.spec.criteria.iter().all(|c| c.is_measured()));
    }

    #[test]
    fn a_custom_spec_is_stored_as_given() {
        let (conn, snap, md) = world();
        let spec: DssSpec = serde_json::from_str(r#"{"alternatives":[{"id":"a","label":"A"},{"id":"b","label":"B"}],"criteria":[{"id":"fit","label":"Fit"}]}"#).unwrap();
        let id = create(&conn, &snap, &md, CreateRequest { name: "Manual".into(), spec: Some(spec.clone()), ..Default::default() }).unwrap();
        let s = store::get(&conn, id).unwrap().unwrap();
        assert_eq!(s.resource_kind, "custom");
        assert_eq!(s.spec, spec);
    }

    #[test]
    fn create_needs_a_resource_pick_or_a_spec() {
        let (conn, snap, md) = world();
        assert!(create(&conn, &snap, &md, CreateRequest { name: "Nothing".into(), ..Default::default() }).is_err());
        let mut r = req(3);
        r.resource_kind = None;
        assert!(create(&conn, &snap, &md, r).is_err(), "items without a kind");
        let mut r = req(3);
        r.items = vec!["ghost".into()];
        assert!(create(&conn, &snap, &md, r).is_err());
        let mut r = req(3);
        r.resource_kind = Some("planets".into());
        assert!(create(&conn, &snap, &md, r).is_err());
    }

    #[test]
    fn own_criteria_are_added_next_to_the_measured_ones() {
        let (conn, snap, md) = world();
        let mut r = req(3);
        r.criteria = vec![
            NewCriterion { label: "Vendor trust".into(), direction: Direction::Benefit, parent: None },
            NewCriterion { label: " Annual spend ".into(), direction: Direction::Cost, parent: None },
            NewCriterion { label: "Annual spend".into(), direction: Direction::Cost, parent: None },
        ];
        let id = create(&conn, &snap, &md, r).unwrap();
        let s = store::get(&conn, id).unwrap().unwrap();
        let ids: Vec<&str> = s.spec.criteria.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, vec!["annual_spend", "lead_time_days", "vendor_trust", "annual_spend_2", "annual_spend_3"], "ids stay unique");
        let own = &s.spec.criteria[2];
        assert!(!own.is_measured() && own.metric.is_none());
        assert_eq!(s.spec.criteria[3].direction, Direction::Cost);
        assert_eq!(s.spec.criteria[3].label, "Annual spend");
    }

    #[test]
    fn a_resource_pick_may_use_only_own_criteria() {
        let (conn, snap, md) = world();
        let mut r = req(3);
        r.metrics.clear();
        r.criteria = vec![NewCriterion { label: "Strategic fit".into(), direction: Direction::Benefit, parent: None }];
        let id = create(&conn, &snap, &md, r).unwrap();
        let s = store::get(&conn, id).unwrap().unwrap();
        assert_eq!(s.spec.criteria.len(), 1);
        assert_eq!(s.spec.alternatives.len(), 3);
    }

    #[test]
    fn own_criteria_also_extend_a_custom_spec_and_blank_names_are_rejected() {
        let (conn, snap, md) = world();
        let spec: DssSpec = serde_json::from_str(r#"{"alternatives":[{"id":"a","label":"A"},{"id":"b","label":"B"}],"criteria":[{"id":"fit","label":"Fit"}]}"#).unwrap();
        let id = create(&conn, &snap, &md, CreateRequest { name: "M".into(), spec: Some(spec), criteria: vec![NewCriterion { label: "Fit".into(), direction: Direction::Benefit, parent: None }], ..Default::default() }).unwrap();
        let ids: Vec<String> = store::get(&conn, id).unwrap().unwrap().spec.criteria.iter().map(|c| c.id.clone()).collect();
        assert_eq!(ids, vec!["fit", "fit_2"]);
        let mut r = req(3);
        r.criteria = vec![NewCriterion { label: "  ".into(), direction: Direction::Benefit, parent: None }];
        assert!(create(&conn, &snap, &md, r).is_err());
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM dss_scenarios", [], |x| x.get(0)).unwrap();
        assert_eq!(n, 1, "the rejected request stored nothing");
    }

    #[test]
    fn preview_evaluates_without_saving_anything() {
        let (conn, snap, md) = world();
        let id = create(&conn, &snap, &md, req(3)).unwrap();
        let sc = store::get(&conn, id).unwrap().unwrap();
        let js = vec![Judgment { scope: "criteria".into(), i: "annual_spend".into(), j: "lead_time_days".into(), value: 3.0, source: JudgmentSource::Manual, note: None }];
        let r = preview(&sc.spec, &js).unwrap();
        assert_eq!(r.ranking.len(), 3);
        assert!((r.criteria[0].weight - 0.75).abs() < 1e-9);
        assert!(store::runs(&conn, id).unwrap().is_empty());
        assert!(store::get(&conn, id).unwrap().unwrap().judgments.is_empty());
    }

    #[test]
    fn preview_reports_an_unusable_spec() {
        let (conn, snap, md) = world();
        let id = create(&conn, &snap, &md, req(1)).unwrap();
        let sc = store::get(&conn, id).unwrap().unwrap();
        assert!(preview(&sc.spec, &[]).is_err());
    }

    #[test]
    fn own_criteria_can_have_sub_criteria_that_come_after_their_parent() {
        let (conn, snap, md) = world();
        let mut r = req(3);
        r.criteria = vec![
            NewCriterion { label: "Support".into(), direction: Direction::Benefit, parent: None },
            NewCriterion { label: "Hotline".into(), direction: Direction::Benefit, parent: Some("support".into()) },
            NewCriterion { label: "Training".into(), direction: Direction::Benefit, parent: Some("Support".into()) },
            NewCriterion { label: "Languages".into(), direction: Direction::Benefit, parent: Some("Hotline".into()) },
        ];
        let id = create(&conn, &snap, &md, r).unwrap();
        let sc = store::get(&conn, id).unwrap().unwrap();
        let parent_of = |l: &str| sc.spec.criteria.iter().find(|c| c.label == l).unwrap().parent.clone();
        assert_eq!(parent_of("Hotline").as_deref(), Some("support"));
        assert_eq!(parent_of("Languages").as_deref(), Some("hotline"));
        assert!(parent_of("Support").is_none());
        // a parent that is not earlier in the list, or is measured, is refused
        let mut late = req(3);
        late.criteria = vec![NewCriterion { label: "Hotline".into(), direction: Direction::Benefit, parent: Some("Support".into()) }, NewCriterion { label: "Support".into(), direction: Direction::Benefit, parent: None }];
        assert!(create(&conn, &snap, &md, late).is_err());
        let mut measured = req(3);
        measured.criteria = vec![NewCriterion { label: "Capex".into(), direction: Direction::Cost, parent: Some("annual_spend".into()) }];
        assert!(create(&conn, &snap, &md, measured).unwrap_err().to_string().contains("measured"));
    }
}
