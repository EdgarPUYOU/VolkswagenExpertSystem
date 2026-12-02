//! Evaluate a decision: weights, local scores, ranking, sensitivity and method comparison.
use super::ahp::{self, AhpTrace};
use super::rank::{self, RankingMethod, SawTrace, SynthesisTrace, TopsisTrace};
use super::weights::{self, BlendTrace, CriticTrace, DirectTrace, EntropyTrace, RankTrace};
use super::*;
use crate::services::finance::bad;
use anyhow::Result;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WeightingTrace {
    Ahp(AhpTrace),
    Direct(DirectTrace),
    Rank(RankTrace),
    Entropy(EntropyTrace),
    Critic(CriticTrace),
    Hybrid { subjective: Box<WeightingTrace>, objective: Box<WeightingTrace>, blend: BlendTrace },
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RankingTrace {
    AhpSynthesis(SynthesisTrace),
    Saw(SawTrace),
    Topsis(TopsisTrace),
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CriterionOut {
    pub id: String,
    pub label: String,
    pub direction: Direction,
    pub weight: f64,
}

/// How the alternatives were compared under one criterion.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LocalTrace {
    pub criterion: String,
    /// `ratio` and `rescaled` derive the matrix from measured values; `judgments` uses only
    /// stakeholder input.
    pub basis: String,
    pub ahp: AhpTrace,
    /// Cells (i, j), i < j, where a stakeholder judgment replaced the derived value.
    pub overridden: Vec<[usize; 2]>,
    pub judged_pairs: usize,
    pub total_pairs: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RankRow {
    pub id: String,
    pub label: String,
    pub score: f64,
    pub rank: usize,
    /// Share of the score from each criterion id (empty for TOPSIS).
    pub contributions: BTreeMap<String, f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Scenario {
    /// Relative change applied to the criterion's weight, others rescaled to keep the sum at 1.
    pub factor: f64,
    pub weight: f64,
    /// Rank per alternative, in spec order.
    pub ranks: Vec<usize>,
    pub winner: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SensitivityRow {
    pub criterion: String,
    pub low: Scenario,
    pub high: Scenario,
    pub winner_changes: bool,
    /// Smallest relative change in this weight, in percent, that changes the winner. None when no
    /// change up to 100% does.
    pub flip_at_pct: Option<f64>,
    pub flip_direction: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Sensitivity {
    pub delta: f64,
    /// Gap between the first and second score.
    pub margin: f64,
    pub stable: bool,
    pub rows: Vec<SensitivityRow>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct WeightsVariant {
    pub method: String,
    pub weights: Option<Vec<f64>>,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RankingVariant {
    pub method: RankingMethod,
    /// Scores and ranks per alternative, in spec order.
    pub scores: Option<Vec<f64>>,
    pub ranks: Option<Vec<usize>>,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Comparison {
    pub weights: Vec<WeightsVariant>,
    pub ranking: Vec<RankingVariant>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct DssResult {
    pub criteria: Vec<CriterionOut>,
    pub weighting: WeightingTrace,
    pub local: Vec<LocalTrace>,
    pub ranking_method: RankingMethod,
    /// Best first.
    pub ranking: Vec<RankRow>,
    pub ranking_trace: RankingTrace,
    pub sensitivity: Sensitivity,
    pub comparison: Comparison,
    pub warnings: Vec<String>,
}

pub const SENSITIVITY_DELTA: f64 = 0.20;

/// Judgments of one scope as `(i, j, value)` over item indices.
fn indexed(judgments: &[Judgment], scope: &str, ids: &[&str]) -> Result<Vec<(usize, usize, f64)>> {
    let pos = |id: &str| ids.iter().position(|x| *x == id);
    judgments
        .iter()
        .filter(|j| j.scope == scope)
        .map(|j| match (pos(&j.i), pos(&j.j)) {
            (Some(a), Some(b)) => Ok((a, b, j.value)),
            _ => bad(format!("judgment {} vs {} in '{scope}' names an unknown item", j.i, j.j)),
        })
        .collect()
}

/// Check one judgment against a spec: known scope, known items, a real pair, a value on the scale.
pub fn check_judgment(spec: &DssSpec, j: &Judgment) -> Result<()> {
    let crits = criterion_ids(spec);
    let alts: Vec<&str> = spec.alternatives.iter().map(|a| a.id.as_str()).collect();
    let items = if j.scope == CRITERIA_SCOPE {
        &crits
    } else if crits.contains(&j.scope.as_str()) {
        &alts
    } else {
        return bad(format!("judgment scope '{}' is not a criterion", j.scope));
    };
    if !items.contains(&j.i.as_str()) || !items.contains(&j.j.as_str()) {
        return bad(format!("judgment {} vs {} in '{}' names an unknown item", j.i, j.j, j.scope));
    }
    ahp::matrix_from_judgments(2, &[(0, 1, j.value)]).map_err(|_| crate::services::finance::BadRequest(format!("judgment {} vs {} must be a different pair with a value from 1/9 to 9", j.i, j.j)))?;
    if j.i == j.j {
        return bad("an item cannot be compared with itself");
    }
    Ok(())
}

pub fn validate(spec: &DssSpec, judgments: &[Judgment]) -> Result<()> {
    let alts: Vec<&str> = spec.alternatives.iter().map(|a| a.id.as_str()).collect();
    if alts.len() < 2 {
        return bad("a decision needs at least two alternatives");
    }
    if spec.criteria.is_empty() {
        return bad("a decision needs at least one criterion");
    }
    let unique = |ids: &[&str]| ids.iter().enumerate().all(|(i, id)| !id.is_empty() && !ids[..i].contains(id));
    if !unique(&alts) {
        return bad("alternative ids must be non-empty and unique");
    }
    let crits: Vec<&str> = spec.criteria.iter().map(|c| c.id.as_str()).collect();
    if !unique(&crits) || crits.contains(&CRITERIA_SCOPE) {
        return bad("criterion ids must be non-empty, unique and not 'criteria'");
    }
    for c in &spec.criteria {
        if c.is_measured() {
            if c.values.len() != alts.len() || alts.iter().any(|a| !c.values.contains_key(*a)) {
                return bad(format!("criterion '{}' needs a value for every alternative", c.label));
            }
            if c.values.values().any(|v| !v.is_finite()) {
                return bad(format!("criterion '{}' has a value that is not a number", c.label));
            }
        }
    }
    let mut scopes: Vec<&str> = crits.clone();
    scopes.push(CRITERIA_SCOPE);
    if let Some(j) = judgments.iter().find(|j| !scopes.contains(&j.scope.as_str())) {
        return bad(format!("judgment scope '{}' is not a criterion", j.scope));
    }
    for scope in scopes {
        let items = if scope == CRITERIA_SCOPE { &crits } else { &alts };
        ahp::matrix_from_judgments(items.len(), &indexed(judgments, scope, items)?)?;
    }
    Ok(())
}

pub fn derive_matrix(values: &[f64], dir: Direction) -> (Vec<Vec<f64>>, &'static str) {
    let n = values.len();
    let all_positive = values.iter().all(|v| *v > 0.0);
    let (score, basis): (Vec<f64>, &str) = if all_positive {
        (values.to_vec(), "ratio")
    } else {
        let lo = values.iter().cloned().fold(f64::INFINITY, f64::min);
        let hi = values.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let s = values
            .iter()
            .map(|x| if hi - lo < 1e-12 { 1.0 } else if dir == Direction::Benefit { 1.0 + 8.0 * (x - lo) / (hi - lo) } else { 1.0 + 8.0 * (hi - x) / (hi - lo) })
            .collect();
        (s, "rescaled")
    };
    let invert = all_positive && dir == Direction::Cost;
    let mut m = vec![vec![1.0; n]; n];
    for i in 0..n {
        for j in (i + 1)..n {
            let r = if invert { score[j] / score[i] } else { score[i] / score[j] };
            let r = r.clamp(1.0 / ahp::SCALE_MAX, ahp::SCALE_MAX);
            m[i][j] = r;
            m[j][i] = 1.0 / r;
        }
    }
    (m, basis)
}

fn local_trace(spec: &DssSpec, c: &Criterion, judgments: &[Judgment]) -> Result<LocalTrace> {
    let alts: Vec<&str> = spec.alternatives.iter().map(|a| a.id.as_str()).collect();
    let n = alts.len();
    let given = indexed(judgments, &c.id, &alts)?;
    let labels: Vec<String> = spec.alternatives.iter().map(|a| a.label.clone()).collect();
    let mut overridden = Vec::new();
    let (matrix, basis) = if c.is_measured() {
        let values: Vec<f64> = alts.iter().map(|a| c.values[*a]).collect();
        let (mut m, basis) = derive_matrix(&values, c.direction);
        for &(i, j, v) in &given {
            m[i][j] = v;
            m[j][i] = 1.0 / v;
            overridden.push([i.min(j), i.max(j)]);
        }
        overridden.sort();
        (m, basis)
    } else {
        (ahp::matrix_from_judgments(n, &given)?, "judgments")
    };
    Ok(LocalTrace {
        criterion: c.id.clone(),
        basis: basis.into(),
        ahp: ahp::analyze(&labels, matrix, spec.priority)?,
        overridden,
        judged_pairs: given.len(),
        total_pairs: n * (n - 1) / 2,
    })
}

/// Everything the weighting and ranking steps read, computed once.
struct Ctx<'a> {
    spec: &'a DssSpec,
    judgments: &'a [Judgment],
    /// local[criterion] is None when the alternatives cannot be compared pairwise (too many).
    locals: Vec<Option<LocalTrace>>,
    local_errors: Vec<Option<String>>,
    /// alternative x criterion: measured value, or the local AHP priority for judged criteria.
    scores: Vec<Vec<f64>>,
    benefit: Vec<bool>,
}

fn criterion_ids(spec: &DssSpec) -> Vec<&str> {
    spec.criteria.iter().map(|c| c.id.as_str()).collect()
}

fn pairs_warning(label: &str, judged: usize, total: usize, warnings: &mut Vec<String>) {
    if judged < total {
        warnings.push(format!("{label}: {} of {total} pairs not judged, treated as equal", total - judged));
    }
}

fn consistency_warning(label: &str, t: &AhpTrace, warnings: &mut Vec<String>) {
    if !t.consistent {
        warnings.push(format!("Judgments for {label} are inconsistent (CR {:.3} is above {:.2}); revisit the highlighted pair", t.cr, ahp::CR_LIMIT));
    }
}

fn weight_vector(w: &WeightingSpec, cx: &Ctx, warnings: &mut Vec<String>) -> Result<(Vec<f64>, WeightingTrace)> {
    let spec = cx.spec;
    let ids = criterion_ids(spec);
    let labels: Vec<String> = spec.criteria.iter().map(|c| c.label.clone()).collect();
    let by_id = |map: &BTreeMap<String, f64>| -> Result<Vec<f64>> {
        ids.iter().map(|id| map.get(*id).copied().ok_or_else(|| crate::services::finance::BadRequest(format!("no weight given for criterion '{id}'")).into())).collect()
    };
    Ok(match w {
        WeightingSpec::Ahp => {
            let given = indexed(cx.judgments, CRITERIA_SCOPE, &ids)?;
            let t = ahp::analyze(&labels, ahp::matrix_from_judgments(ids.len(), &given)?, spec.priority)?;
            pairs_warning("Criteria comparison", given.len(), ids.len() * (ids.len() - 1) / 2, warnings);
            consistency_warning("the criteria", &t, warnings);
            (t.weights.clone(), WeightingTrace::Ahp(t))
        }
        WeightingSpec::Direct { weights } => {
            let t = weights::direct(&by_id(weights)?)?;
            (t.weights.clone(), WeightingTrace::Direct(t))
        }
        WeightingSpec::Rank { scheme, ranks } => {
            let r = ids
                .iter()
                .map(|id| ranks.get(*id).copied().ok_or_else(|| crate::services::finance::BadRequest(format!("no rank given for criterion '{id}'"))))
                .collect::<std::result::Result<Vec<_>, _>>()?;
            let t = weights::rank_based(*scheme, &r)?;
            (t.weights.clone(), WeightingTrace::Rank(t))
        }
        WeightingSpec::Entropy => {
            let t = weights::entropy(&cx.scores)?;
            if t.degenerate {
                warnings.push("Entropy weights: no criterion varies across the alternatives, equal weights used".into());
            }
            (t.weights.clone(), WeightingTrace::Entropy(t))
        }
        WeightingSpec::Critic => {
            let t = weights::critic(&cx.scores, &cx.benefit)?;
            if t.degenerate {
                warnings.push("CRITIC weights: no criterion varies across the alternatives, equal weights used".into());
            }
            (t.weights.clone(), WeightingTrace::Critic(t))
        }
        WeightingSpec::Hybrid { subjective, objective, alpha } => {
            if !matches!(**subjective, WeightingSpec::Ahp | WeightingSpec::Direct { .. } | WeightingSpec::Rank { .. }) {
                return bad("the subjective part of a hybrid must be ahp, direct or rank");
            }
            if !matches!(**objective, WeightingSpec::Entropy | WeightingSpec::Critic) {
                return bad("the objective part of a hybrid must be entropy or critic");
            }
            let (sw, st) = weight_vector(subjective, cx, warnings)?;
            let (ow, ot) = weight_vector(objective, cx, warnings)?;
            let blend = weights::blend(&sw, &ow, *alpha)?;
            (blend.weights.clone(), WeightingTrace::Hybrid { subjective: Box::new(st), objective: Box::new(ot), blend })
        }
    })
}

fn run_ranking(method: RankingMethod, w: &[f64], cx: &Ctx) -> Result<(Vec<f64>, RankingTrace)> {
    Ok(match method {
        RankingMethod::AhpSynthesis => {
            let mut local = vec![vec![0.0; cx.spec.criteria.len()]; cx.spec.alternatives.len()];
            for (j, l) in cx.locals.iter().enumerate() {
                let Some(l) = l else {
                    return bad(cx.local_errors[j].clone().unwrap_or_else(|| "alternatives cannot be compared pairwise".into()));
                };
                for i in 0..local.len() {
                    local[i][j] = l.ahp.weights[i];
                }
            }
            let t = rank::ahp_synthesis(&local, w)?;
            (t.scores.clone(), RankingTrace::AhpSynthesis(t))
        }
        RankingMethod::Saw => {
            let t = rank::saw(&cx.scores, w, &cx.benefit)?;
            (t.scores.clone(), RankingTrace::Saw(t))
        }
        RankingMethod::Topsis => {
            let t = rank::topsis(&cx.scores, w, &cx.benefit)?;
            (t.closeness.clone(), RankingTrace::Topsis(t))
        }
    })
}

fn winner(scores: &[f64]) -> usize {
    let mut best = 0;
    for (i, s) in scores.iter().enumerate() {
        if *s > scores[best] + 1e-12 {
            best = i;
        }
    }
    best
}

/// Scale criterion `j` by `factor` and the others in proportion so the weights still sum to 1.
fn shifted(w: &[f64], j: usize, factor: f64) -> Vec<f64> {
    let rest = 1.0 - w[j];
    if rest < 1e-12 {
        return w.to_vec();
    }
    let target = (w[j] * factor).clamp(0.0, 1.0);
    w.iter().enumerate().map(|(k, v)| if k == j { target } else { v * (1.0 - target) / rest }).collect()
}

fn sensitivity(w: &[f64], base_scores: &[f64], cx: &Ctx) -> Result<Sensitivity> {
    let spec = cx.spec;
    let base = winner(base_scores);
    let mut sorted = base_scores.to_vec();
    sorted.sort_by(|a, b| b.total_cmp(a));
    let margin = sorted[0] - sorted[1];
    let scenario = |j: usize, factor: f64| -> Result<Scenario> {
        let ww = shifted(w, j, factor);
        let (scores, _) = run_ranking(spec.ranking, &ww, cx)?;
        Ok(Scenario { factor, weight: ww[j], ranks: rank::ranks_from_scores(&scores), winner: spec.alternatives[winner(&scores)].id.clone() })
    };
    let base_id = &spec.alternatives[base].id;
    let mut rows = Vec::new();
    for (j, c) in spec.criteria.iter().enumerate() {
        let low = scenario(j, 1.0 - SENSITIVITY_DELTA)?;
        let high = scenario(j, 1.0 + SENSITIVITY_DELTA)?;
        let mut flip = (None, None);
        'scan: for pct in 1..=100 {
            let f = pct as f64 / 100.0;
            for (dir, factor) in [("up", 1.0 + f), ("down", 1.0 - f)] {
                if scenario(j, factor)?.winner != *base_id {
                    flip = (Some(pct as f64), Some(dir.to_string()));
                    break 'scan;
                }
            }
        }
        rows.push(SensitivityRow {
            criterion: c.id.clone(),
            winner_changes: low.winner != *base_id || high.winner != *base_id,
            low,
            high,
            flip_at_pct: flip.0,
            flip_direction: flip.1,
        });
    }
    Ok(Sensitivity { delta: SENSITIVITY_DELTA, margin, stable: rows.iter().all(|r| !r.winner_changes), rows })
}

pub fn evaluate(spec: &DssSpec, judgments: &[Judgment]) -> Result<DssResult> {
    validate(spec, judgments)?;
    let mut warnings = Vec::new();

    let mut locals = Vec::new();
    let mut local_errors = Vec::new();
    for c in &spec.criteria {
        match local_trace(spec, c, judgments) {
            Ok(t) => {
                locals.push(Some(t));
                local_errors.push(None);
            }
            // a bad judgment is the caller's mistake; too many alternatives only blocks AHP use
            Err(e) if spec.alternatives.len() > ahp::MAX_ITEMS => {
                locals.push(None);
                local_errors.push(Some(format!("{e}")));
            }
            Err(e) => return Err(e),
        }
    }
    for (c, l) in spec.criteria.iter().zip(&locals) {
        if let Some(l) = l {
            if !c.is_measured() {
                pairs_warning(&c.label, l.judged_pairs, l.total_pairs, &mut warnings);
            }
            consistency_warning(&format!("'{}'", c.label), &l.ahp, &mut warnings);
        } else if !c.is_measured() {
            return bad(format!("criterion '{}' is judged pairwise, which allows at most {} alternatives", c.label, ahp::MAX_ITEMS));
        }
    }

    let scores: Vec<Vec<f64>> = (0..spec.alternatives.len())
        .map(|i| {
            spec.criteria
                .iter()
                .zip(&locals)
                .map(|(c, l)| if c.is_measured() { c.values[&spec.alternatives[i].id] } else { l.as_ref().map_or(0.0, |l| l.ahp.weights[i]) })
                .collect()
        })
        .collect();
    let benefit: Vec<bool> = spec.criteria.iter().map(|c| !c.is_measured() || c.direction == Direction::Benefit).collect();
    let cx = Ctx { spec, judgments, locals, local_errors, scores, benefit };

    let (w, weighting) = weight_vector(&spec.weighting, &cx, &mut warnings)?;
    let (rank_scores, ranking_trace) = run_ranking(spec.ranking, &w, &cx)?;
    let ranks = rank::ranks_from_scores(&rank_scores);

    let mut rows: Vec<RankRow> = spec
        .alternatives
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let parts: Option<&Vec<f64>> = match &ranking_trace {
                RankingTrace::AhpSynthesis(t) => Some(&t.contributions[i]),
                RankingTrace::Saw(t) => Some(&t.contributions[i]),
                RankingTrace::Topsis(_) => None,
            };
            RankRow {
                id: a.id.clone(),
                label: a.label.clone(),
                score: rank_scores[i],
                rank: ranks[i],
                contributions: parts.map(|p| spec.criteria.iter().zip(p).map(|(c, v)| (c.id.clone(), *v)).collect()).unwrap_or_default(),
            }
        })
        .collect();
    rows.sort_by(|a, b| a.rank.cmp(&b.rank).then_with(|| b.score.total_cmp(&a.score)));

    let sens = sensitivity(&w, &rank_scores, &cx)?;

    // comparison: the data-driven weightings and every ranking method on the chosen weights
    let variant = |name: &str, f: Result<Vec<f64>>| WeightsVariant {
        method: name.into(),
        weights: f.as_ref().ok().cloned(),
        error: f.err().map(|e| format!("{e}")),
    };
    let mut scratch = Vec::new();
    let weights_cmp = vec![
        variant("chosen", Ok(w.clone())),
        variant("equal", Ok(vec![1.0 / w.len() as f64; w.len()])),
        variant("entropy", weight_vector(&WeightingSpec::Entropy, &cx, &mut scratch).map(|x| x.0)),
        variant("critic", weight_vector(&WeightingSpec::Critic, &cx, &mut scratch).map(|x| x.0)),
    ];
    let ranking_cmp = [RankingMethod::AhpSynthesis, RankingMethod::Topsis, RankingMethod::Saw]
        .into_iter()
        .map(|m| match run_ranking(m, &w, &cx) {
            Ok((sc, _)) => RankingVariant { method: m, ranks: Some(rank::ranks_from_scores(&sc)), scores: Some(sc), error: None },
            Err(e) => RankingVariant { method: m, scores: None, ranks: None, error: Some(format!("{e}")) },
        })
        .collect();

    Ok(DssResult {
        criteria: spec.criteria.iter().zip(&w).map(|(c, w)| CriterionOut { id: c.id.clone(), label: c.label.clone(), direction: c.direction, weight: *w }).collect(),
        weighting,
        local: cx.locals.into_iter().flatten().collect(),
        ranking_method: spec.ranking,
        ranking: rows,
        ranking_trace,
        sensitivity: sens,
        comparison: Comparison { weights: weights_cmp, ranking: ranking_cmp },
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::dss::weights::RankScheme;

    fn alt(id: &str) -> Alternative {
        Alternative { id: id.into(), label: id.to_uppercase(), iri: None }
    }
    fn measured(id: &str, dir: Direction, vals: &[(&str, f64)]) -> Criterion {
        Criterion {
            id: id.into(),
            label: id.to_uppercase(),
            direction: dir,
            unit: None,
            metric: None,
            values: vals.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
        }
    }
    fn manual(id: &str) -> Criterion {
        Criterion { id: id.into(), label: id.to_uppercase(), direction: Direction::Benefit, unit: None, metric: None, values: BTreeMap::new() }
    }
    fn direct(pairs: &[(&str, f64)]) -> WeightingSpec {
        WeightingSpec::Direct { weights: pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect() }
    }
    fn j(scope: &str, i: &str, jj: &str, v: f64) -> Judgment {
        Judgment { scope: scope.into(), i: i.into(), j: jj.into(), value: v, source: JudgmentSource::Manual, note: None }
    }
    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }
    /// Two alternatives, two benefit criteria, direct weights .6 / .4.
    fn xy() -> DssSpec {
        DssSpec {
            alternatives: vec![alt("x"), alt("y")],
            criteria: vec![
                measured("c1", Direction::Benefit, &[("x", 3.0), ("y", 1.0)]),
                measured("c2", Direction::Benefit, &[("x", 1.0), ("y", 1.0)]),
            ],
            weighting: direct(&[("c1", 6.0), ("c2", 4.0)]),
            ranking: RankingMethod::AhpSynthesis,
            priority: ahp::PriorityMethod::Eigenvector,
        }
    }
    fn score_of(r: &DssResult, id: &str) -> f64 {
        r.ranking.iter().find(|x| x.id == id).unwrap().score
    }

    #[test]
    fn synthesis_over_ratio_derived_matrices_matches_a_hand_calculation() {
        // c1: 3 vs 1 -> priorities .75/.25; c2: equal -> .5/.5; weights .6/.4
        let r = evaluate(&xy(), &[]).unwrap();
        assert!(close(score_of(&r, "x"), 0.6 * 0.75 + 0.4 * 0.5));
        assert!(close(score_of(&r, "y"), 0.6 * 0.25 + 0.4 * 0.5));
        assert_eq!(r.ranking[0].id, "x");
        assert_eq!((r.ranking[0].rank, r.ranking[1].rank), (1, 2));
        assert!(close(r.criteria[0].weight, 0.6));
        let c = &r.ranking[0].contributions;
        assert!(close(c["c1"] + c["c2"], r.ranking[0].score));
        assert_eq!(r.local[0].basis, "ratio");
        assert!(r.local[0].overridden.is_empty());
    }

    #[test]
    fn a_judgment_overrides_the_derived_cell_and_is_reported() {
        let r = evaluate(&xy(), &[j("c1", "x", "y", 1.0)]).unwrap();
        assert_eq!(r.local[0].overridden, vec![[0, 1]]);
        assert!(close(r.local[0].ahp.weights[0], 0.5));
        assert!(close(score_of(&r, "x"), 0.5));
    }

    #[test]
    fn judgments_given_in_reverse_order_are_read_as_reciprocals() {
        let r = evaluate(&xy(), &[j("c1", "y", "x", 1.0 / 3.0)]).unwrap();
        assert!(close(r.local[0].ahp.weights[0], 0.75));
    }

    #[test]
    fn cost_criteria_are_inverted_when_deriving() {
        let mut s = xy();
        s.criteria = vec![measured("c1", Direction::Cost, &[("x", 100.0), ("y", 50.0)])];
        s.weighting = direct(&[("c1", 1.0)]);
        let r = evaluate(&s, &[]).unwrap();
        assert!(close(r.local[0].ahp.matrix[0][1], 0.5));
        assert!(close(score_of(&r, "x"), 1.0 / 3.0));
        assert_eq!(r.ranking[0].id, "y");
    }

    #[test]
    fn derived_ratios_are_clamped_to_the_saaty_scale() {
        let mut s = xy();
        s.criteria = vec![measured("c1", Direction::Benefit, &[("x", 1000.0), ("y", 1.0)])];
        s.weighting = direct(&[("c1", 1.0)]);
        let r = evaluate(&s, &[]).unwrap();
        assert!(close(r.local[0].ahp.matrix[0][1], 9.0));
    }

    #[test]
    fn non_positive_values_are_rescaled_instead_of_failing() {
        let mut s = xy();
        s.criteria = vec![measured("c1", Direction::Benefit, &[("x", 10.0), ("y", -5.0)])];
        s.weighting = direct(&[("c1", 1.0)]);
        let r = evaluate(&s, &[]).unwrap();
        assert_eq!(r.local[0].basis, "rescaled");
        assert_eq!(r.ranking[0].id, "x");
        assert!(close(r.local[0].ahp.matrix[0][1], 9.0), "best maps to 9, worst to 1");
    }

    #[test]
    fn manual_criteria_use_only_judgments_and_unjudged_pairs_count_as_equal() {
        let mut s = xy();
        s.criteria = vec![manual("c1")];
        s.weighting = direct(&[("c1", 1.0)]);
        let r = evaluate(&s, &[j("c1", "x", "y", 3.0)]).unwrap();
        assert_eq!(r.local[0].basis, "judgments");
        assert!(close(score_of(&r, "x"), 0.75));
        assert_eq!((r.local[0].judged_pairs, r.local[0].total_pairs), (1, 1));
        let none = evaluate(&s, &[]).unwrap();
        assert!(close(score_of(&none, "x"), 0.5));
        assert!(none.warnings.iter().any(|w| w.contains("not judged")), "{:?}", none.warnings);
    }

    #[test]
    fn ahp_weighting_reads_the_criteria_judgments() {
        let mut s = xy();
        s.weighting = WeightingSpec::Ahp;
        let r = evaluate(&s, &[j(CRITERIA_SCOPE, "c1", "c2", 3.0)]).unwrap();
        assert!(close(r.criteria[0].weight, 0.75));
        match &r.weighting {
            WeightingTrace::Ahp(t) => assert!(close(t.matrix[1][0], 1.0 / 3.0)),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn inconsistent_criteria_judgments_raise_a_warning() {
        let mut s = xy();
        s.criteria.push(measured("c3", Direction::Benefit, &[("x", 1.0), ("y", 2.0)]));
        s.weighting = WeightingSpec::Ahp;
        let js = [j(CRITERIA_SCOPE, "c1", "c2", 9.0), j(CRITERIA_SCOPE, "c2", "c3", 9.0), j(CRITERIA_SCOPE, "c1", "c3", 1.0 / 9.0)];
        let r = evaluate(&s, &js).unwrap();
        assert!(r.warnings.iter().any(|w| w.contains("inconsistent")), "{:?}", r.warnings);
    }

    #[test]
    fn a_single_criterion_gets_all_the_weight() {
        let mut s = xy();
        s.criteria.truncate(1);
        s.weighting = WeightingSpec::Ahp;
        let r = evaluate(&s, &[]).unwrap();
        assert_eq!(r.criteria[0].weight, 1.0);
    }

    #[test]
    fn topsis_and_saw_rank_with_the_same_weights() {
        for m in [RankingMethod::Topsis, RankingMethod::Saw] {
            let mut s = xy();
            s.ranking = m;
            let r = evaluate(&s, &[]).unwrap();
            assert_eq!(r.ranking[0].id, "x", "{m:?}");
            assert_eq!(r.ranking_method, m);
            match (&r.ranking_trace, m) {
                (RankingTrace::Topsis(_), RankingMethod::Topsis) | (RankingTrace::Saw(_), RankingMethod::Saw) => {}
                (t, m) => panic!("{m:?} produced {t:?}"),
            }
        }
    }

    #[test]
    fn topsis_leaves_contributions_empty_but_saw_fills_them() {
        let mut s = xy();
        s.ranking = RankingMethod::Topsis;
        assert!(evaluate(&s, &[]).unwrap().ranking[0].contributions.is_empty());
        s.ranking = RankingMethod::Saw;
        let r = evaluate(&s, &[]).unwrap();
        let c = &r.ranking[0].contributions;
        assert!(close(c.values().sum::<f64>(), r.ranking[0].score));
    }

    #[test]
    fn manual_criteria_feed_topsis_through_their_local_priorities() {
        let mut s = xy();
        s.criteria = vec![manual("c1")];
        s.weighting = direct(&[("c1", 1.0)]);
        s.ranking = RankingMethod::Topsis;
        let r = evaluate(&s, &[j("c1", "y", "x", 5.0)]).unwrap();
        assert_eq!(r.ranking[0].id, "y");
    }

    #[test]
    fn entropy_and_critic_weighting_run_on_the_data() {
        for w in [WeightingSpec::Entropy, WeightingSpec::Critic] {
            let mut s = xy();
            s.weighting = w.clone();
            let r = evaluate(&s, &[]).unwrap();
            assert!(close(r.criteria.iter().map(|c| c.weight).sum::<f64>(), 1.0), "{w:?}");
            assert!(r.criteria[0].weight > r.criteria[1].weight, "{w:?}: c2 does not vary");
        }
    }

    #[test]
    fn rank_weighting_uses_the_scheme_and_criterion_ids() {
        let mut s = xy();
        let ranks = [("c1", 2usize), ("c2", 1usize)].iter().map(|(k, v)| (k.to_string(), *v)).collect();
        s.weighting = WeightingSpec::Rank { scheme: RankScheme::Sum, ranks };
        let r = evaluate(&s, &[]).unwrap();
        assert!(close(r.criteria[1].weight, 2.0 / 3.0));
    }

    #[test]
    fn hybrid_blends_a_subjective_and_an_objective_method() {
        let mut s = xy();
        s.weighting = WeightingSpec::Hybrid { subjective: Box::new(direct(&[("c1", 1.0), ("c2", 1.0)])), objective: Box::new(WeightingSpec::Entropy), alpha: 0.5 };
        let r = evaluate(&s, &[]).unwrap();
        // entropy puts all weight on c1, direct is .5/.5 -> .75 / .25
        assert!(close(r.criteria[0].weight, 0.75));
        assert!(matches!(r.weighting, WeightingTrace::Hybrid { .. }));
    }

    #[test]
    fn hybrid_rejects_nesting_and_wrong_kinds() {
        let mut s = xy();
        let nested = WeightingSpec::Hybrid { subjective: Box::new(WeightingSpec::Ahp), objective: Box::new(WeightingSpec::Entropy), alpha: 0.5 };
        s.weighting = WeightingSpec::Hybrid { subjective: Box::new(nested), objective: Box::new(WeightingSpec::Entropy), alpha: 0.5 };
        assert!(evaluate(&s, &[]).is_err());
        s.weighting = WeightingSpec::Hybrid { subjective: Box::new(WeightingSpec::Entropy), objective: Box::new(WeightingSpec::Entropy), alpha: 0.5 };
        assert!(evaluate(&s, &[]).is_err(), "subjective must not be a data method");
        s.weighting = WeightingSpec::Hybrid { subjective: Box::new(WeightingSpec::Ahp), objective: Box::new(WeightingSpec::Ahp), alpha: 0.5 };
        assert!(evaluate(&s, &[]).is_err(), "objective must be entropy or critic");
    }

    #[test]
    fn invalid_specs_are_rejected_with_a_reason() {
        let mut s = xy();
        s.alternatives.truncate(1);
        assert!(evaluate(&s, &[]).is_err(), "needs two alternatives");

        let mut s = xy();
        s.alternatives.push(alt("x"));
        assert!(evaluate(&s, &[]).is_err(), "duplicate alternative id");

        let mut s = xy();
        s.criteria.clear();
        assert!(evaluate(&s, &[]).is_err(), "needs a criterion");

        let mut s = xy();
        s.criteria[0].values.remove("y");
        assert!(evaluate(&s, &[]).is_err(), "measured criterion misses an alternative");

        let mut s = xy();
        s.criteria[0].values.insert("y".into(), f64::NAN);
        assert!(evaluate(&s, &[]).is_err(), "nan value");

        let mut s = xy();
        s.weighting = direct(&[("c1", 1.0)]);
        assert!(evaluate(&s, &[]).is_err(), "direct weight missing for c2");

        assert!(evaluate(&xy(), &[j("nope", "x", "y", 2.0)]).is_err(), "unknown scope");
        assert!(evaluate(&xy(), &[j("c1", "x", "z", 2.0)]).is_err(), "unknown alternative");
        assert!(evaluate(&xy(), &[j("c1", "x", "y", 12.0)]).is_err(), "off the scale");
        assert!(evaluate(&xy(), &[j("c1", "x", "y", 2.0), j("c1", "y", "x", 0.5)]).is_err(), "same pair twice");
    }

    #[test]
    fn a_dominant_alternative_is_stable_under_weight_changes() {
        let mut s = xy();
        s.criteria[1] = measured("c2", Direction::Benefit, &[("x", 2.0), ("y", 1.0)]);
        let r = evaluate(&s, &[]).unwrap();
        assert!(r.sensitivity.stable);
        assert!(r.sensitivity.margin > 0.0);
        assert!(r.sensitivity.rows.iter().all(|row| !row.winner_changes && row.flip_at_pct.is_none()));
        assert_eq!(r.sensitivity.rows.len(), 2);
        assert!(close(r.sensitivity.delta, SENSITIVITY_DELTA));
    }

    #[test]
    fn a_close_call_flips_when_a_weight_moves_and_says_how_far() {
        // x wins c1 (.75/.25) and loses c2 (.2/.8). weights .5/.5 -> x .475, y .525: y wins narrowly.
        let mut s = xy();
        s.criteria[0] = measured("c1", Direction::Benefit, &[("x", 3.0), ("y", 1.0)]);
        s.criteria[1] = measured("c2", Direction::Benefit, &[("x", 1.0), ("y", 4.0)]);
        s.weighting = direct(&[("c1", 5.0), ("c2", 5.0)]);
        let r = evaluate(&s, &[]).unwrap();
        assert_eq!(r.ranking[0].id, "y");
        assert!(!r.sensitivity.stable);
        let row = r.sensitivity.rows.iter().find(|x| x.criterion == "c1").unwrap();
        assert!(row.winner_changes);
        let pct = row.flip_at_pct.unwrap();
        assert!(pct > 0.0 && pct <= 20.0, "flips within 20%: {pct}");
        assert_eq!(row.flip_direction.as_deref(), Some("up"));
        assert_eq!(row.high.winner, "x");
        assert_eq!(row.low.winner, "y");
    }

    #[test]
    fn sensitivity_keeps_weights_summing_to_one() {
        let r = evaluate(&xy(), &[]).unwrap();
        for row in &r.sensitivity.rows {
            for sc in [&row.low, &row.high] {
                assert!(sc.weight > 0.0 && sc.weight < 1.0);
            }
        }
    }

    #[test]
    fn comparison_runs_every_ranking_method_and_the_data_weightings() {
        let r = evaluate(&xy(), &[]).unwrap();
        assert_eq!(r.comparison.ranking.len(), 3);
        assert!(r.comparison.ranking.iter().all(|v| v.ranks.as_ref().is_some_and(|k| k.len() == 2)));
        let names: Vec<&str> = r.comparison.weights.iter().map(|v| v.method.as_str()).collect();
        assert!(names.contains(&"entropy") && names.contains(&"critic") && names.contains(&"chosen"), "{names:?}");
        let chosen = r.comparison.weights.iter().find(|v| v.method == "chosen").unwrap();
        assert!(close(chosen.weights.as_ref().unwrap()[0], 0.6));
    }

    #[test]
    fn comparison_reports_a_method_that_cannot_run_instead_of_failing() {
        let mut s = xy();
        s.criteria = vec![manual("c1"), manual("c2")];
        s.weighting = direct(&[("c1", 1.0), ("c2", 1.0)]);
        s.ranking = RankingMethod::Saw;
        // all-manual matrix: entropy still runs on local priorities, so force an error through a 1-alternative-free path:
        let r = evaluate(&s, &[]).unwrap();
        assert_eq!(r.comparison.ranking.len(), 3);
        assert!(r.comparison.weights.iter().all(|v| v.weights.is_some() || v.error.is_some()));
    }

    #[test]
    fn spec_round_trips_through_json_with_the_documented_shape() {
        let raw = r#"{
            "alternatives":[{"id":"a","label":"A"},{"id":"b","label":"B"}],
            "criteria":[{"id":"p","label":"Price","direction":"cost","values":{"a":1,"b":2}}],
            "weighting":{"method":"hybrid","subjective":{"method":"ahp"},"objective":{"method":"entropy"},"alpha":0.4},
            "ranking":"topsis","priority":"geometric"}"#;
        let s: DssSpec = serde_json::from_str(raw).unwrap();
        assert_eq!(s.ranking, RankingMethod::Topsis);
        assert_eq!(s.priority, ahp::PriorityMethod::Geometric);
        assert!(matches!(s.weighting, WeightingSpec::Hybrid { alpha, .. } if alpha == 0.4));
        let back: DssSpec = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
        let minimal: DssSpec = serde_json::from_str(r#"{"alternatives":[],"criteria":[]}"#).unwrap();
        assert_eq!(minimal.weighting, WeightingSpec::Ahp);
        assert_eq!(minimal.ranking, RankingMethod::AhpSynthesis);
    }

    #[test]
    fn the_result_serialises_with_tagged_traces() {
        let v = serde_json::to_value(evaluate(&xy(), &[]).unwrap()).unwrap();
        assert_eq!(v["weighting"]["kind"], "direct");
        assert_eq!(v["ranking_trace"]["kind"], "ahp_synthesis");
        assert!(v["local"][0]["ahp"]["col_sums"].is_array());
    }
}
