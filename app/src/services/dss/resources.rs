//! Resources a decision can be built on. Each kind lists its alternatives and the metrics measured
//! for them from the current data. `build_spec` copies the chosen values into the spec, so a saved
//! decision keeps the numbers it was made with even after the data changes.

use super::{Alternative, Criterion, Direction, DssSpec};
use crate::services::finance::{bad, short, Shocks, Snapshot};
use crate::services::market::MarketData;
use crate::services::questions;
use anyhow::Result;
use serde::Serialize;
use std::collections::BTreeMap;

pub const KINDS: [(&str, &str, &str); 3] = [
    ("suppliers", "Suppliers", "Suppliers with at least one contract: spend, lead time, exposure and single-sourcing."),
    ("models", "Car models", "Models of the portfolio: price, volume, material cost and contribution margin."),
    ("sites", "Production sites", "Production sites: revenue produced, brands and brand groups hosted."),
];

#[derive(Serialize, Clone, Debug)]
pub struct KindInfo {
    pub kind: &'static str,
    pub label: &'static str,
    pub description: &'static str,
}

#[derive(Serialize, Clone, Debug)]
pub struct Metric {
    pub key: String,
    pub label: String,
    pub unit: String,
    /// Default direction; the user can flip it per decision.
    pub direction: Direction,
    pub description: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct Item {
    pub id: String,
    pub label: String,
    pub iri: Option<String>,
    pub values: BTreeMap<String, f64>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Catalogue {
    pub kind: String,
    pub metrics: Vec<Metric>,
    pub items: Vec<Item>,
}

pub fn kinds() -> Vec<KindInfo> {
    KINDS.iter().map(|(kind, label, description)| KindInfo { kind, label, description }).collect()
}

fn metric(key: &str, label: &str, unit: &str, direction: Direction, description: &str) -> Metric {
    Metric { key: key.into(), label: label.into(), unit: unit.into(), direction, description: description.into() }
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

pub fn catalogue(kind: &str, snap: &Snapshot, md: &MarketData) -> Result<Catalogue> {
    let (metrics, items) = match kind {
        "suppliers" => suppliers(snap)?,
        "models" => models(snap)?,
        "sites" => sites(snap, md),
        other => return bad(format!("unknown resource kind '{other}'")),
    };
    Ok(Catalogue { kind: kind.into(), metrics, items })
}

fn suppliers(snap: &Snapshot) -> Result<(Vec<Metric>, Vec<Item>)> {
    use Direction::{Benefit, Cost};
    let metrics = vec![
        metric("annual_spend", "Annual spend", "EUR", Cost, "Yearly spend across the supplier's contracts."),
        metric("lead_time_days", "Lead time", "days", Cost, "Days from order to delivery."),
        metric("revenue_at_risk", "Revenue at risk", "EUR", Cost, "Revenue of the models that use the supplier's components."),
        metric("single_sourced_components", "Single-sourced components", "count", Cost, "Components that have no other supplier."),
        metric("alternative_suppliers", "Alternative suppliers", "count", Benefit, "Other suppliers named as alternatives on its contracts."),
    ];
    let items = questions::supplier_risk(snap)?
        .into_iter()
        .map(|r| Item {
            id: slug(&short(&r.iri)),
            label: r.label,
            iri: Some(r.iri),
            values: BTreeMap::from([
                ("annual_spend".to_string(), r.annual_spend),
                ("lead_time_days".to_string(), r.lead_time_days),
                ("revenue_at_risk".to_string(), r.revenue_at_risk),
                ("single_sourced_components".to_string(), r.single_sourced_components as f64),
                ("alternative_suppliers".to_string(), r.alternatives.len() as f64),
            ]),
        })
        .collect();
    Ok((metrics, items))
}

fn models(snap: &Snapshot) -> Result<(Vec<Metric>, Vec<Item>)> {
    use Direction::{Benefit, Cost};
    let metrics = vec![
        metric("price", "Unit price", "EUR", Benefit, "Net price per car."),
        metric("planned_units", "Planned units", "units", Benefit, "Planned production for the year."),
        metric("revenue", "Revenue", "EUR", Benefit, "Price times planned units."),
        metric("material_cost_per_unit", "Material cost", "EUR", Cost, "Direct material per car at current index values."),
        metric("contribution_margin_pct", "Contribution margin", "%", Benefit, "(Price - material - overhead) / price."),
        metric("profit", "Contribution", "EUR", Benefit, "Contribution per car times planned units."),
    ];
    let none = Shocks::default();
    let mut items = Vec::new();
    for m in &snap.models {
        let mat = snap.material_cost(m, &snap.asof, &none)?;
        let per_car = m.price - mat - snap.overhead_of(m);
        items.push(Item {
            id: slug(&short(&m.iri)),
            label: m.label.clone(),
            iri: Some(m.iri.clone()),
            values: BTreeMap::from([
                ("price".to_string(), m.price),
                ("planned_units".to_string(), m.planned),
                ("revenue".to_string(), m.price * m.planned),
                ("material_cost_per_unit".to_string(), mat),
                ("contribution_margin_pct".to_string(), if m.price > 0.0 { per_car / m.price * 100.0 } else { 0.0 }),
                ("profit".to_string(), per_car * m.planned),
            ]),
        });
    }
    Ok((metrics, items))
}

fn sites(snap: &Snapshot, md: &MarketData) -> (Vec<Metric>, Vec<Item>) {
    use Direction::Benefit;
    let metrics = vec![
        metric("revenue", "Revenue produced", "EUR", Benefit, "Revenue of the brands built at the site."),
        metric("brands", "Brands hosted", "count", Benefit, "Distinct brands built at the site."),
        metric("groups", "Brand groups", "count", Benefit, "Brand groups that use the site."),
    ];
    let mut by_site: BTreeMap<String, (f64, std::collections::BTreeSet<&str>, std::collections::BTreeSet<&str>)> = BTreeMap::new();
    for (group, brand, site) in &md.sites {
        let revenue: f64 = snap.models.iter().filter(|m| &m.brand_iri == brand).map(|m| m.price * m.planned).sum();
        let label = if site.is_empty() { "unknown site" } else { site.as_str() };
        let e = by_site.entry(label.to_string()).or_default();
        e.0 += revenue;
        e.1.insert(brand);
        e.2.insert(group);
    }
    let items = by_site
        .into_iter()
        .map(|(label, (revenue, brands, groups))| Item {
            id: slug(&label),
            label,
            iri: None,
            values: BTreeMap::from([("revenue".to_string(), revenue), ("brands".to_string(), brands.len() as f64), ("groups".to_string(), groups.len() as f64)]),
        })
        .collect();
    (metrics, items)
}

pub fn build_spec(cat: &Catalogue, item_ids: &[String], metric_keys: &[String]) -> Result<DssSpec> {
    let dup = |v: &[String]| v.iter().enumerate().any(|(i, x)| v[..i].contains(x));
    if dup(item_ids) {
        return bad("an alternative was picked twice");
    }
    if dup(metric_keys) {
        return bad("a metric was picked twice");
    }
    let items: Vec<&Item> = item_ids
        .iter()
        .map(|id| cat.items.iter().find(|i| &i.id == id).ok_or_else(|| crate::services::finance::BadRequest(format!("unknown {} '{id}'", cat.kind))))
        .collect::<std::result::Result<_, _>>()?;
    let metrics: Vec<&Metric> = metric_keys
        .iter()
        .map(|k| cat.metrics.iter().find(|m| &m.key == k).ok_or_else(|| crate::services::finance::BadRequest(format!("unknown metric '{k}' for {}", cat.kind))))
        .collect::<std::result::Result<_, _>>()?;
    Ok(DssSpec {
        alternatives: items.iter().map(|i| Alternative { id: i.id.clone(), label: i.label.clone(), iri: i.iri.clone() }).collect(),
        criteria: metrics
            .iter()
            .map(|m| Criterion {
                id: m.key.clone(),
                label: m.label.clone(),
                direction: m.direction,
                unit: Some(m.unit.clone()),
                metric: Some(m.key.clone()),
                parent: None,
                values: items.iter().map(|i| (i.id.clone(), i.values[&m.key])).collect(),
            })
            .collect(),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::market;

    fn data() -> (Snapshot, MarketData) {
        let (kg, mut conn) = crate::kg::load_for_test();
        crate::seed::seed(&kg, &mut conn).unwrap();
        (Snapshot::load(&kg, &conn).unwrap(), MarketData::load(&kg, &conn).unwrap())
    }

    #[test]
    fn every_listed_kind_has_a_catalogue_with_complete_numbers() {
        let (snap, md) = data();
        for k in kinds() {
            let c = catalogue(k.kind, &snap, &md).unwrap();
            assert!(c.items.len() >= 2, "{} has {} items", k.kind, c.items.len());
            assert!(!c.metrics.is_empty());
            let mut ids = std::collections::BTreeSet::new();
            for it in &c.items {
                assert!(ids.insert(it.id.clone()), "{}: duplicate id {}", k.kind, it.id);
                for m in &c.metrics {
                    let v = it.values.get(&m.key).unwrap_or_else(|| panic!("{}: {} lacks {}", k.kind, it.label, m.key));
                    assert!(v.is_finite(), "{}: {} {} = {v}", k.kind, it.label, m.key);
                }
            }
        }
    }

    #[test]
    fn an_unknown_kind_is_a_caller_error() {
        let (snap, md) = data();
        let e = catalogue("planets", &snap, &md).unwrap_err();
        assert!(e.downcast_ref::<crate::services::finance::BadRequest>().is_some());
    }

    #[test]
    fn supplier_metrics_agree_with_the_supplier_risk_report() {
        let (snap, md) = data();
        let c = catalogue("suppliers", &snap, &md).unwrap();
        let risk = questions::supplier_risk(&snap).unwrap();
        assert_eq!(c.items.len(), risk.len());
        let first = &risk[0];
        let item = c.items.iter().find(|i| i.iri.as_deref() == Some(first.iri.as_str())).unwrap();
        assert_eq!(item.label, first.label);
        assert_eq!(item.values["annual_spend"], first.annual_spend);
        assert_eq!(item.values["lead_time_days"], first.lead_time_days);
        assert_eq!(item.values["revenue_at_risk"], first.revenue_at_risk);
        assert_eq!(item.values["single_sourced_components"], first.single_sourced_components as f64);
        assert_eq!(item.values["alternative_suppliers"], first.alternatives.len() as f64);
        let dir = |k: &str| c.metrics.iter().find(|m| m.key == k).unwrap().direction;
        assert_eq!(dir("annual_spend"), Direction::Cost);
        assert_eq!(dir("alternative_suppliers"), Direction::Benefit);
    }

    #[test]
    fn model_margin_follows_price_less_material_and_overhead() {
        let (snap, md) = data();
        let c = catalogue("models", &snap, &md).unwrap();
        assert_eq!(c.items.len(), snap.models.len());
        let m = &snap.models[0];
        let item = c.items.iter().find(|i| i.iri.as_deref() == Some(m.iri.as_str())).unwrap();
        let mat = snap.material_cost(m, &snap.asof, &Shocks::default()).unwrap();
        let margin = (m.price - mat - snap.overhead_of(m)) / m.price * 100.0;
        assert!((item.values["contribution_margin_pct"] - margin).abs() < 1e-9);
        assert!((item.values["profit"] - (m.price - mat - snap.overhead_of(m)) * m.planned).abs() < 1e-6);
        assert_eq!(item.values["revenue"], m.price * m.planned);
        assert_eq!(item.values["price"], m.price);
    }

    #[test]
    fn site_revenue_adds_up_across_brand_groups() {
        let (snap, md) = data();
        let c = catalogue("sites", &snap, &md).unwrap();
        let from_report: f64 = market::site_dependency(&snap, &md).iter().flat_map(|g| g.sites.iter()).map(|s| s.revenue).sum();
        let ours: f64 = c.items.iter().map(|i| i.values["revenue"]).sum();
        assert!((ours - from_report).abs() < 1e-6, "{ours} vs {from_report}");
        assert!(c.items.iter().all(|i| i.values["brands"] >= 1.0));
    }

    #[test]
    fn build_spec_snapshots_values_and_default_directions() {
        let (snap, md) = data();
        let c = catalogue("suppliers", &snap, &md).unwrap();
        let ids: Vec<String> = c.items.iter().take(3).map(|i| i.id.clone()).collect();
        let spec = build_spec(&c, &ids, &["annual_spend".into(), "alternative_suppliers".into()]).unwrap();
        assert_eq!(spec.alternatives.iter().map(|a| a.id.clone()).collect::<Vec<_>>(), ids);
        assert_eq!(spec.criteria.len(), 2);
        let spend = &spec.criteria[0];
        assert_eq!((spend.id.as_str(), spend.direction, spend.metric.as_deref()), ("annual_spend", Direction::Cost, Some("annual_spend")));
        assert_eq!(spend.values.len(), 3);
        assert_eq!(spend.values[&ids[0]], c.items[0].values["annual_spend"]);
        assert_eq!(spec.alternatives[0].iri, c.items[0].iri);
        super::super::engine::validate(&spec, &[]).unwrap();
    }

    #[test]
    fn build_spec_rejects_unknown_picks_and_duplicates() {
        let (snap, md) = data();
        let c = catalogue("models", &snap, &md).unwrap();
        let id = c.items[0].id.clone();
        assert!(build_spec(&c, &[id.clone(), "ghost".into()], &["price".into()]).is_err());
        assert!(build_spec(&c, &[id.clone(), id.clone()], &["price".into()]).is_err(), "duplicate item");
        assert!(build_spec(&c, &[id.clone()], &["nope".into()]).is_err());
        assert!(build_spec(&c, &[id.clone()], &["price".into(), "price".into()]).is_err(), "duplicate metric");
    }

    #[test]
    fn a_decision_runs_end_to_end_on_real_data() {
        let (snap, md) = data();
        let c = catalogue("suppliers", &snap, &md).unwrap();
        let ids: Vec<String> = c.items.iter().map(|i| i.id.clone()).collect();
        let mut spec = build_spec(&c, &ids, &["annual_spend".into(), "lead_time_days".into(), "single_sourced_components".into()]).unwrap();
        spec.weighting = super::super::WeightingSpec::Critic;
        spec.ranking = super::super::rank::RankingMethod::Topsis;
        let r = super::super::engine::evaluate(&spec, &[]).unwrap();
        assert_eq!(r.ranking.len(), ids.len());
        assert_eq!(r.ranking[0].rank, 1);
    }
}
