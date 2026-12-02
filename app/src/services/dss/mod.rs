//! Decision Support System builder: explainable multi-criteria decisions.
//!
//! A decision is a set of alternatives scored on criteria. Criterion weights come from a weighting
//! method (AHP pairwise judgments, direct, rank-based, entropy, CRITIC, or a blend). Alternatives
//! are ranked by AHP synthesis, TOPSIS or weighted sum. `engine::evaluate` is pure: it takes the
//! spec (with a snapshot of the measured values) and the stakeholder's judgments and returns the
//! ranking plus a trace of every calculation.

pub mod ahp;
pub mod ai;
pub mod engine;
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
}

impl Criterion {
    pub fn is_measured(&self) -> bool {
        !self.values.is_empty()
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
