//! Decision Support System builder: explainable multi-criteria decisions.
//!
//! A decision is a set of alternatives scored on criteria. Criterion weights come from a weighting
//! method (AHP pairwise judgments, direct, rank-based, entropy, CRITIC, or a blend). Alternatives
//! are ranked by AHP synthesis, TOPSIS or weighted sum. `engine::evaluate` is pure: it takes the
//! spec (with a snapshot of the measured values) and the stakeholder's judgments and returns the
//! ranking plus a trace of every calculation.

pub mod ahp;
pub mod ai;
pub mod drafts;
pub mod engine;
pub mod knowledge;
pub mod rank;
pub mod resources;
pub mod service;
pub mod store;
pub mod weights;

use ahp::PriorityMethod;
use rank::RankingMethod;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use weights::RankScheme;

/// Judgment scope for the comparison of criteria. Any other scope is a criterion id and holds the
/// comparison of alternatives under that criterion.
pub const CRITERIA_SCOPE: &str = "criteria";

/// Judgment scope for comparing the sub-criteria of one group: `sub:<group id>`.
pub const SUB_PREFIX: &str = "sub:";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    #[default]
    Benefit,
    Cost,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Alternative {
    pub id: String,
    pub label: String,
    /// Knowledge-graph IRI when the alternative is a resource.
    #[serde(default)]
    pub iri: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Criterion {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub direction: Direction,
    #[serde(default)]
    pub unit: Option<String>,
    /// Key of the resource metric this criterion was measured from.
    #[serde(default)]
    pub metric: Option<String>,
    /// Measured value per alternative id. Empty means the criterion is judged by pairwise comparison.
    #[serde(default)]
    pub values: BTreeMap<String, f64>,
    /// Id of the group this is a sub-criterion of. Depth is not limited. A criterion that has
    /// children is a group: it holds no values and is not compared on the alternatives itself.
    #[serde(default)]
    pub parent: Option<String>,
}

impl Criterion {
    pub fn is_measured(&self) -> bool {
        !self.values.is_empty()
    }
}

impl DssSpec {
    /// Indexes into `criteria` of the children of `parent` (None = the top level), in spec order.
    pub fn children(&self, parent: Option<&str>) -> Vec<usize> {
        self.criteria.iter().enumerate().filter(|(_, c)| c.parent.as_deref() == parent).map(|(i, _)| i).collect()
    }

    pub fn is_group(&self, id: &str) -> bool {
        self.criteria.iter().any(|c| c.parent.as_deref() == Some(id))
    }

    /// Any criterion with a parent makes the criteria a tree. Otherwise the list is flat.
    pub fn is_tree(&self) -> bool {
        self.criteria.iter().any(|c| c.parent.is_some())
    }

    /// Indexes of the criteria that carry the alternatives' scores (those with no children).
    pub fn leaves(&self) -> Vec<usize> {
        (0..self.criteria.len()).filter(|i| !self.is_group(&self.criteria[*i].id)).collect()
    }

    /// The spec and judgments of a run that calculates on only the `selected` criteria.
    /// Selecting a group selects every leaf below it. A group stays only while one of its leaves does,
    /// so the kept criteria are the selected leaves and their ancestors. Judgments that compare anything
    /// removed are dropped, and typed-in weights or ranks are cut to the kept criteria.
    pub fn restrict(&self, selected: &[String], judgments: &[Judgment]) -> anyhow::Result<(DssSpec, Vec<Judgment>)> {
        use crate::services::finance::bad;
        if let Some(unknown) = selected.iter().find(|s| !self.criteria.iter().any(|c| &c.id == *s)) {
            return bad(format!("'{unknown}' is not a criterion of this decision"));
        }
        let mut keep: std::collections::BTreeSet<String> = Default::default();
        for i in self.leaves() {
            let mut at = Some(self.criteria[i].id.as_str());
            let mut chosen = false;
            while let Some(id) = at {
                chosen |= selected.iter().any(|s| s == id);
                at = self.criteria.iter().find(|c| c.id == id).and_then(|c| c.parent.as_deref());
            }
            if !chosen {
                continue;
            }
            let mut at = Some(self.criteria[i].id.clone());
            while let Some(id) = at {
                at = self.criteria.iter().find(|c| c.id == id).and_then(|c| c.parent.clone());
                keep.insert(id);
            }
        }
        if keep.is_empty() {
            return bad("select at least one criterion to calculate");
        }
        let mut spec = self.clone();
        spec.criteria.retain(|c| keep.contains(&c.id));
        spec.weighting = restrict_weighting(&spec.weighting, &keep);
        let js = judgments
            .iter()
            .filter(|j| spec.scope_items(&j.scope).is_some_and(|items| items.iter().any(|(id, _)| *id == j.i) && items.iter().any(|(id, _)| *id == j.j)))
            .cloned()
            .collect();
        Ok((spec, js))
    }

    pub fn scope_of(parent: Option<&str>) -> String {
        match parent {
            None => CRITERIA_SCOPE.to_string(),
            Some(g) => format!("{SUB_PREFIX}{g}"),
        }
    }

    /// The `(id, label)` pairs a judgment scope compares, in spec order. None when the scope does not exist:
    /// `criteria` compares the top level, `sub:<g>` the children of group g, a leaf id the alternatives.
    pub fn scope_items(&self, scope: &str) -> Option<Vec<(&str, &str)>> {
        if scope == CRITERIA_SCOPE {
            return Some(self.children(None).into_iter().map(|i| (self.criteria[i].id.as_str(), self.criteria[i].label.as_str())).collect());
        }
        if let Some(g) = scope.strip_prefix(SUB_PREFIX) {
            return if self.is_group(g) { Some(self.children(Some(g)).into_iter().map(|i| (self.criteria[i].id.as_str(), self.criteria[i].label.as_str())).collect()) } else { None };
        }
        let c = self.criteria.iter().find(|c| c.id == scope)?;
        if self.is_group(&c.id) {
            return None;
        }
        Some(self.alternatives.iter().map(|a| (a.id.as_str(), a.label.as_str())).collect())
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum WeightingSpec {
    /// Pairwise judgments between criteria (scope `criteria`).
    Ahp,
    /// Typed-in weights, any positive scale, per criterion id.
    Direct { weights: BTreeMap<String, f64> },
    /// Importance order per criterion id, 1 = most important.
    Rank { scheme: RankScheme, ranks: BTreeMap<String, usize> },
    Entropy,
    Critic,
    /// `alpha * subjective + (1 - alpha) * objective`. `subjective` is ahp, direct or rank;
    /// `objective` is entropy or critic.
    Hybrid { subjective: Box<WeightingSpec>, objective: Box<WeightingSpec>, alpha: f64 },
}

fn restrict_weighting(w: &WeightingSpec, keep: &std::collections::BTreeSet<String>) -> WeightingSpec {
    match w {
        WeightingSpec::Direct { weights } => WeightingSpec::Direct { weights: weights.iter().filter(|(k, _)| keep.contains(*k)).map(|(k, v)| (k.clone(), *v)).collect() },
        WeightingSpec::Rank { scheme, ranks } => {
            // close the gaps a removed criterion leaves, keeping the order
            let mut kept: Vec<(&String, &usize)> = ranks.iter().filter(|(k, _)| keep.contains(*k)).collect();
            kept.sort_by_key(|(k, r)| (**r, (*k).clone()));
            let mut dense = BTreeMap::new();
            let mut n = 0;
            let mut last = None;
            for (k, r) in kept {
                if last != Some(*r) {
                    n += 1;
                    last = Some(*r);
                }
                dense.insert(k.clone(), n);
            }
            WeightingSpec::Rank { scheme: *scheme, ranks: dense }
        }
        WeightingSpec::Hybrid { subjective, objective, alpha } => WeightingSpec::Hybrid { subjective: Box::new(restrict_weighting(subjective, keep)), objective: objective.clone(), alpha: *alpha },
        other => other.clone(),
    }
}

impl Default for WeightingSpec {
    fn default() -> Self {
        Self::Ahp
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct DssSpec {
    pub alternatives: Vec<Alternative>,
    pub criteria: Vec<Criterion>,
    #[serde(default)]
    pub weighting: WeightingSpec,
    #[serde(default)]
    pub ranking: RankingMethod,
    /// How every AHP matrix is turned into priorities.
    #[serde(default)]
    pub priority: PriorityMethod,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum JudgmentSource {
    #[default]
    Manual,
    Ai,
}

/// One stakeholder judgment: how much item `i` matters more than item `j` within `scope`.
/// `value` is a_ij on the Saaty scale: 1 equal, 3 moderately more, 5 strongly, 7 very strongly,
/// 9 extremely; 1/3 .. 1/9 mean `j` matters more.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Judgment {
    pub scope: String,
    pub i: String,
    pub j: String,
    pub value: f64,
    #[serde(default)]
    pub source: JudgmentSource,
    #[serde(default)]
    pub note: Option<String>,
}
