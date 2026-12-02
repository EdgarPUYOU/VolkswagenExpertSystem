//! Criterion weighting methods. Subjective ones take the stakeholder's input (direct, rank-based);
//! objective ones read the data matrix (entropy, CRITIC). `blend` mixes one of each.
//! Every function returns the intermediate values so the UI can show the working.

use crate::services::finance::bad;
use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RankScheme {
    /// Rank order centroid: w_k = (1/n) * sum_{i=k..n} 1/i
    Roc,
    /// Rank sum: w_k = (n + 1 - k) / sum
    Sum,
    /// Rank reciprocal: w_k = (1/k) / sum(1/i)
    Reciprocal,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct DirectTrace {
    pub raw: Vec<f64>,
    pub total: f64,
    pub weights: Vec<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RankTrace {
    pub scheme: RankScheme,
    /// 1 = most important. Ties are allowed.
    pub ranks: Vec<usize>,
    /// Unnormalised weight per criterion, before dividing by `total`.
    pub raw: Vec<f64>,
    pub total: f64,
    pub weights: Vec<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EntropyTrace {
    /// Column-shifted data (only when some value was negative).
    pub shift: Vec<f64>,
    /// p_ij = x_ij / sum_i x_ij
    pub proportions: Vec<Vec<f64>>,
    /// e_j = -k * sum p ln p, k = 1 / ln m
    pub entropy: Vec<f64>,
    /// d_j = 1 - e_j
    pub divergence: Vec<f64>,
    pub weights: Vec<f64>,
    /// True when no criterion varies, so equal weights were used.
    pub degenerate: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CriticTrace {
    /// Min-max normalised data, oriented so higher is better.
    pub normalized: Vec<Vec<f64>>,
    pub std_dev: Vec<f64>,
    pub correlation: Vec<Vec<f64>>,
    /// conflict_j = sum_k (1 - r_jk)
    pub conflict: Vec<f64>,
    /// C_j = std_j * conflict_j
    pub information: Vec<f64>,
    pub weights: Vec<f64>,
    pub degenerate: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct BlendTrace {
    pub alpha: f64,
    pub subjective: Vec<f64>,
    pub objective: Vec<f64>,
    pub weights: Vec<f64>,
}

fn scale(raw: &[f64]) -> (f64, Vec<f64>) {
    let total: f64 = raw.iter().sum();
    (total, raw.iter().map(|v| v / total).collect())
}

fn equal(n: usize) -> Vec<f64> {
    vec![1.0 / n as f64; n]
}

fn check_matrix(data: &[Vec<f64>], what: &str) -> Result<(usize, usize)> {
    let m = data.len();
    let n = data.first().map_or(0, Vec::len);
    if m < 2 || n == 0 {
        return bad(format!("{what} weights need at least two alternatives and one criterion"));
    }
    if data.iter().any(|r| r.len() != n) {
        return bad("every alternative needs a value for every criterion");
    }
    if data.iter().flatten().any(|v| !v.is_finite()) {
        return bad(format!("{what} weights need a number for every alternative and criterion"));
    }
    Ok((m, n))
}

pub fn direct(raw: &[f64]) -> Result<DirectTrace> {
    if raw.is_empty() {
        return bad("no criteria to weight");
    }
    if raw.iter().any(|v| !v.is_finite() || *v < 0.0) {
        return bad("weights must be zero or positive numbers");
    }
    let (total, weights) = scale(raw);
    if total <= 0.0 {
        return bad("at least one weight must be above zero");
    }
    Ok(DirectTrace { raw: raw.to_vec(), total, weights })
}

pub fn rank_based(scheme: RankScheme, ranks: &[usize]) -> Result<RankTrace> {
    let n = ranks.len();
    if n == 0 {
        return bad("no criteria to rank");
    }
    if ranks.iter().any(|r| *r < 1 || *r > n) {
        return bad(format!("ranks must be between 1 and {n}"));
    }
    // raw weight of ordinal position p (1 = best)
    let at = |p: usize| -> f64 {
        match scheme {
            RankScheme::Roc => (p..=n).map(|i| 1.0 / i as f64).sum::<f64>() / n as f64,
            RankScheme::Sum => (n + 1 - p) as f64,
            RankScheme::Reciprocal => 1.0 / p as f64,
        }
    };
    // tied criteria share the average of the positions they occupy
    let raw: Vec<f64> = ranks
        .iter()
        .map(|&r| {
            let tied = ranks.iter().filter(|&&x| x == r).count();
            (r..r + tied).filter(|p| *p <= n).map(at).sum::<f64>() / tied as f64
        })
        .collect();
    let (total, weights) = scale(&raw);
    Ok(RankTrace { scheme, ranks: ranks.to_vec(), raw, total, weights })
}

pub fn entropy(data: &[Vec<f64>]) -> Result<EntropyTrace> {
    let (m, n) = check_matrix(data, "entropy")?;
    let shift: Vec<f64> = (0..n)
        .map(|j| {
            let lo = data.iter().map(|r| r[j]).fold(f64::INFINITY, f64::min);
            if lo < 0.0 { -lo } else { 0.0 }
        })
        .collect();
    let k = 1.0 / (m as f64).ln();
    let mut proportions = vec![vec![0.0; n]; m];
    let mut entropy = vec![0.0; n];
    for j in 0..n {
        let col: Vec<f64> = data.iter().map(|r| r[j] + shift[j]).collect();
        let total: f64 = col.iter().sum();
        let p: Vec<f64> = col.iter().map(|x| if total > 0.0 { x / total } else { 1.0 / m as f64 }).collect();
        entropy[j] = -k * p.iter().filter(|x| **x > 0.0).map(|x| x * x.ln()).sum::<f64>();
        for i in 0..m {
            proportions[i][j] = p[i];
        }
    }
    let divergence: Vec<f64> = entropy.iter().map(|e| (1.0 - e).max(0.0)).collect();
    let total: f64 = divergence.iter().sum();
    let degenerate = total < 1e-12;
    let weights = if degenerate { equal(n) } else { divergence.iter().map(|d| d / total).collect() };
    Ok(EntropyTrace { shift, proportions, entropy, divergence, weights, degenerate })
}

pub fn critic(data: &[Vec<f64>], benefit: &[bool]) -> Result<CriticTrace> {
    let (m, n) = check_matrix(data, "CRITIC")?;
    if benefit.len() != n {
        return bad("every criterion needs a direction");
    }
    let normalized: Vec<Vec<f64>> = (0..m)
        .map(|i| {
            (0..n)
                .map(|j| {
                    let lo = data.iter().map(|r| r[j]).fold(f64::INFINITY, f64::min);
                    let hi = data.iter().map(|r| r[j]).fold(f64::NEG_INFINITY, f64::max);
                    if hi - lo < 1e-12 {
                        0.0
                    } else if benefit[j] {
                        (data[i][j] - lo) / (hi - lo)
                    } else {
                        (hi - data[i][j]) / (hi - lo)
                    }
                })
                .collect()
        })
        .collect();
    let col = |j: usize| -> Vec<f64> { normalized.iter().map(|r| r[j]).collect() };
    let mean: Vec<f64> = (0..n).map(|j| col(j).iter().sum::<f64>() / m as f64).collect();
    let std_dev: Vec<f64> = (0..n)
        .map(|j| (col(j).iter().map(|x| (x - mean[j]).powi(2)).sum::<f64>() / (m as f64 - 1.0)).sqrt())
        .collect();
    let mut correlation = vec![vec![0.0; n]; n];
    for a in 0..n {
        for b in 0..n {
            correlation[a][b] = if a == b {
                1.0
            } else if std_dev[a] < 1e-12 || std_dev[b] < 1e-12 {
                0.0
            } else {
                let cov: f64 = (0..m).map(|i| (normalized[i][a] - mean[a]) * (normalized[i][b] - mean[b])).sum::<f64>() / (m as f64 - 1.0);
                (cov / (std_dev[a] * std_dev[b])).clamp(-1.0, 1.0)
            };
        }
    }
    let conflict: Vec<f64> = (0..n).map(|a| (0..n).map(|b| 1.0 - correlation[a][b]).sum()).collect();
    let information: Vec<f64> = (0..n).map(|j| std_dev[j] * conflict[j]).collect();
    let total: f64 = information.iter().sum();
    let degenerate = total < 1e-12;
    let weights = if degenerate { equal(n) } else { information.iter().map(|c| c / total).collect() };
    Ok(CriticTrace { normalized, std_dev, correlation, conflict, information, weights, degenerate })
}

pub fn blend(subjective: &[f64], objective: &[f64], alpha: f64) -> Result<BlendTrace> {
    if subjective.is_empty() || subjective.len() != objective.len() {
        return bad("both weight vectors must cover the same criteria");
    }
    if !alpha.is_finite() || !(0.0..=1.0).contains(&alpha) {
        return bad("the blend factor must be between 0 and 1");
    }
    let mut weights: Vec<f64> = subjective.iter().zip(objective).map(|(s, o)| alpha * s + (1.0 - alpha) * o).collect();
    let total: f64 = weights.iter().sum();
    if (total - 1.0).abs() > 1e-12 {
        weights.iter_mut().for_each(|w| *w /= total);
    }
    Ok(BlendTrace { alpha, subjective: subjective.to_vec(), objective: objective.to_vec(), weights })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }
    fn sum(v: &[f64]) -> f64 {
        v.iter().sum()
    }

    #[test]
    fn direct_weights_are_normalised() {
        let t = direct(&[50.0, 30.0, 20.0]).unwrap();
        assert_eq!(t.total, 100.0);
        assert!(close(t.weights[0], 0.5, 1e-12) && close(t.weights[2], 0.2, 1e-12));
        let t = direct(&[1.0, 1.0, 2.0]).unwrap();
        assert!(close(t.weights[2], 0.5, 1e-12));
    }

    #[test]
    fn direct_rejects_negative_nan_or_all_zero() {
        assert!(direct(&[]).is_err());
        assert!(direct(&[1.0, -1.0]).is_err());
        assert!(direct(&[1.0, f64::NAN]).is_err());
        assert!(direct(&[0.0, 0.0]).is_err());
    }

    #[test]
    fn roc_weights_match_the_formula() {
        // n = 3: w1 = (1 + 1/2 + 1/3)/3 = 0.6111, w2 = (1/2 + 1/3)/3 = 0.2778, w3 = (1/3)/3 = 0.1111
        let t = rank_based(RankScheme::Roc, &[1, 2, 3]).unwrap();
        assert!(close(t.weights[0], 0.6111, 1e-3));
        assert!(close(t.weights[1], 0.2778, 1e-3));
        assert!(close(t.weights[2], 0.1111, 1e-3));
        assert!(close(sum(&t.weights), 1.0, 1e-12));
    }

    #[test]
    fn rank_sum_and_reciprocal_follow_their_formulas_and_input_order() {
        // ranks given per criterion, not sorted: criterion 0 is third, criterion 1 first
        let t = rank_based(RankScheme::Sum, &[3, 1, 2]).unwrap();
        assert!(close(t.weights[1], 3.0 / 6.0, 1e-12));
        assert!(close(t.weights[2], 2.0 / 6.0, 1e-12));
        assert!(close(t.weights[0], 1.0 / 6.0, 1e-12));
        let r = rank_based(RankScheme::Reciprocal, &[1, 2, 3]).unwrap();
        let h = 1.0 + 0.5 + 1.0 / 3.0;
        assert!(close(r.weights[0], 1.0 / h, 1e-12));
        assert!(close(r.weights[2], (1.0 / 3.0) / h, 1e-12));
    }

    #[test]
    fn tied_ranks_share_equal_weight() {
        let t = rank_based(RankScheme::Sum, &[1, 1, 3]).unwrap();
        assert!(close(t.weights[0], t.weights[1], 1e-12));
        assert!(t.weights[0] > t.weights[2]);
        assert!(close(sum(&t.weights), 1.0, 1e-12));
    }

    #[test]
    fn rank_based_rejects_zero_or_empty_ranks() {
        assert!(rank_based(RankScheme::Roc, &[]).is_err());
        assert!(rank_based(RankScheme::Roc, &[0, 1]).is_err());
        assert!(rank_based(RankScheme::Roc, &[1, 9]).is_err(), "rank above the number of criteria");
    }

    #[test]
    fn entropy_gives_more_weight_to_the_criterion_that_varies() {
        // criterion 0 is constant, criterion 1 varies a lot
        let data = vec![vec![5.0, 1.0], vec![5.0, 9.0], vec![5.0, 4.0]];
        let t = entropy(&data).unwrap();
        assert!(close(t.entropy[0], 1.0, 1e-9), "constant column has maximal entropy");
        assert!(close(t.divergence[0], 0.0, 1e-9));
        assert!(close(t.weights[1], 1.0, 1e-9));
        assert!(!t.degenerate);
    }

    #[test]
    fn entropy_matches_a_hand_calculation() {
        // column: 1, 3 -> p = .25, .75; e = -(.25 ln .25 + .75 ln .75)/ln 2 = 0.8113
        let data = vec![vec![1.0, 1.0], vec![3.0, 1.0]];
        let t = entropy(&data).unwrap();
        assert!(close(t.proportions[0][0], 0.25, 1e-12));
        assert!(close(t.entropy[0], 0.8113, 1e-3));
        assert!(close(t.divergence[0], 0.1887, 1e-3));
        assert!(close(t.weights[0], 1.0, 1e-9), "the other column is constant");
    }

    #[test]
    fn entropy_falls_back_to_equal_weights_when_nothing_varies() {
        let data = vec![vec![2.0, 2.0], vec![2.0, 2.0]];
        let t = entropy(&data).unwrap();
        assert!(t.degenerate);
        assert!(close(t.weights[0], 0.5, 1e-12));
    }

    #[test]
    fn entropy_shifts_negative_columns_and_needs_two_alternatives() {
        let data = vec![vec![-2.0, 1.0], vec![0.0, 1.0], vec![2.0, 1.0]];
        let t = entropy(&data).unwrap();
        assert_eq!(t.shift[0], 2.0);
        assert!(t.weights.iter().all(|w| w.is_finite() && *w >= 0.0));
        assert!(close(sum(&t.weights), 1.0, 1e-9));
        assert!(entropy(&[vec![1.0, 2.0]]).is_err());
        assert!(entropy(&[vec![1.0, f64::NAN], vec![1.0, 2.0]]).is_err());
    }

    #[test]
    fn critic_rewards_spread_and_penalises_redundancy() {
        // c0 and c1 are perfectly correlated (redundant); c2 varies independently
        let data = vec![vec![1.0, 10.0, 5.0], vec![2.0, 20.0, 1.0], vec![3.0, 30.0, 4.0], vec![4.0, 40.0, 2.0]];
        let t = critic(&data, &[true, true, true]).unwrap();
        assert!(close(t.correlation[0][1], 1.0, 1e-9));
        assert!(close(t.correlation[0][0], 1.0, 1e-12));
        assert!(t.weights[2] > t.weights[0], "independent criterion outweighs the redundant pair: {:?}", t.weights);
        assert!(close(t.weights[0], t.weights[1], 1e-9));
        assert!(close(sum(&t.weights), 1.0, 1e-12));
    }

    #[test]
    fn critic_orients_cost_criteria_before_normalising() {
        let data = vec![vec![1.0, 10.0], vec![3.0, 30.0]];
        let t = critic(&data, &[true, false]).unwrap();
        // cost criterion is flipped: the smaller value scores 1
        assert_eq!(t.normalized[0][1], 1.0);
        assert_eq!(t.normalized[1][1], 0.0);
        assert!(close(t.correlation[0][1], -1.0, 1e-9), "flipped, they now move in opposite directions");
    }

    #[test]
    fn critic_handles_constant_columns_and_bad_input() {
        let data = vec![vec![1.0, 7.0], vec![2.0, 7.0]];
        let t = critic(&data, &[true, true]).unwrap();
        assert!(t.weights.iter().all(|w| w.is_finite()));
        assert!(close(sum(&t.weights), 1.0, 1e-12));
        assert!(critic(&data, &[true]).is_err(), "direction count must match");
        assert!(critic(&[vec![1.0, 2.0]], &[true, true]).is_err());
        let flat = vec![vec![3.0, 3.0], vec![3.0, 3.0]];
        assert!(critic(&flat, &[true, true]).unwrap().degenerate);
    }

    #[test]
    fn blend_mixes_linearly_and_validates_alpha() {
        let t = blend(&[0.6, 0.4], &[0.2, 0.8], 0.5).unwrap();
        assert!(close(t.weights[0], 0.4, 1e-12) && close(t.weights[1], 0.6, 1e-12));
        assert_eq!(blend(&[0.6, 0.4], &[0.2, 0.8], 1.0).unwrap().weights, vec![0.6, 0.4]);
        assert_eq!(blend(&[0.6, 0.4], &[0.2, 0.8], 0.0).unwrap().weights, vec![0.2, 0.8]);
        assert!(blend(&[0.6, 0.4], &[0.2, 0.8], 1.5).is_err());
        assert!(blend(&[1.0], &[0.5, 0.5], 0.5).is_err());
    }
}
