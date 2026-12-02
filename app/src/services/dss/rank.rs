//! Ranking methods: turn criterion weights and alternative scores into an ordered list.
//! `data[alternative][criterion]`, `benefit[j]` true when higher is better.
//! Each method returns its intermediate tables for the explanation view.

use crate::services::finance::bad;
use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum RankingMethod {
    /// Weighted sum of local AHP priorities (Saaty's synthesis).
    #[default]
    AhpSynthesis,
    Topsis,
    Saw,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SynthesisTrace {
    /// Local priority of each alternative under each criterion.
    pub local: Vec<Vec<f64>>,
    /// weight_j * local_ij
    pub contributions: Vec<Vec<f64>>,
    pub scores: Vec<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SawTrace {
    /// benefit: x / max, cost: min / x
    pub normalized: Vec<Vec<f64>>,
    pub contributions: Vec<Vec<f64>>,
    pub scores: Vec<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TopsisTrace {
    /// Euclidean column norm of the raw data.
    pub norms: Vec<f64>,
    /// x / norm
    pub normalized: Vec<Vec<f64>>,
    /// weight * normalised
    pub weighted: Vec<Vec<f64>>,
    pub ideal: Vec<f64>,
    pub anti_ideal: Vec<f64>,
    pub dist_ideal: Vec<f64>,
    pub dist_anti: Vec<f64>,
    /// d- / (d+ + d-); higher is better
    pub closeness: Vec<f64>,
}

fn shape(data: &[Vec<f64>], weights: &[f64], benefit: &[bool]) -> Result<(usize, usize)> {
    let m = data.len();
    let n = weights.len();
    if m == 0 || n == 0 {
        return bad("ranking needs at least one alternative and one criterion");
    }
    if data.iter().any(|r| r.len() != n) || benefit.len() != n {
        return bad("every alternative needs a value for every criterion");
    }
    if data.iter().flatten().chain(weights).any(|v| !v.is_finite()) {
        return bad("values and weights must be numbers");
    }
    Ok((m, n))
}

pub fn ahp_synthesis(local: &[Vec<f64>], weights: &[f64]) -> Result<SynthesisTrace> {
    shape(local, weights, &vec![true; weights.len()])?;
    let contributions: Vec<Vec<f64>> = local.iter().map(|r| r.iter().zip(weights).map(|(l, w)| l * w).collect()).collect();
    let scores = contributions.iter().map(|r| r.iter().sum()).collect();
    Ok(SynthesisTrace { local: local.to_vec(), contributions, scores })
}

pub fn saw(data: &[Vec<f64>], weights: &[f64], benefit: &[bool]) -> Result<SawTrace> {
    let (m, n) = shape(data, weights, benefit)?;
    let col = |j: usize| data.iter().map(move |r| r[j]);
    let mut normalized = vec![vec![0.0; n]; m];
    for j in 0..n {
        if benefit[j] {
            let hi = col(j).fold(f64::NEG_INFINITY, f64::max);
            for i in 0..m {
                normalized[i][j] = if hi > 0.0 { data[i][j] / hi } else { 0.0 };
            }
        } else {
            let lo = col(j).fold(f64::INFINITY, f64::min);
            if lo <= 0.0 {
                return bad("a cost criterion needs positive values for the weighted-sum method");
            }
            for i in 0..m {
                normalized[i][j] = lo / data[i][j];
            }
        }
    }
    let contributions: Vec<Vec<f64>> = normalized.iter().map(|r| r.iter().zip(weights).map(|(v, w)| v * w).collect()).collect();
    let scores = contributions.iter().map(|r| r.iter().sum()).collect();
    Ok(SawTrace { normalized, contributions, scores })
}

pub fn topsis(data: &[Vec<f64>], weights: &[f64], benefit: &[bool]) -> Result<TopsisTrace> {
    let (m, n) = shape(data, weights, benefit)?;
    let norms: Vec<f64> = (0..n).map(|j| data.iter().map(|r| r[j] * r[j]).sum::<f64>().sqrt()).collect();
    let normalized: Vec<Vec<f64>> = data.iter().map(|r| (0..n).map(|j| if norms[j] > 0.0 { r[j] / norms[j] } else { 0.0 }).collect()).collect();
    let weighted: Vec<Vec<f64>> = normalized.iter().map(|r| r.iter().zip(weights).map(|(v, w)| v * w).collect()).collect();
    let pick = |best: bool| -> Vec<f64> {
        (0..n)
            .map(|j| {
                let hi = weighted.iter().map(|r| r[j]).fold(f64::NEG_INFINITY, f64::max);
                let lo = weighted.iter().map(|r| r[j]).fold(f64::INFINITY, f64::min);
                if benefit[j] == best { hi } else { lo }
            })
            .collect()
    };
    let ideal = pick(true);
    let anti_ideal = pick(false);
    let dist = |to: &[f64]| -> Vec<f64> {
        weighted.iter().map(|r| r.iter().zip(to).map(|(a, b)| (a - b).powi(2)).sum::<f64>().sqrt()).collect()
    };
    let dist_ideal = dist(&ideal);
    let dist_anti = dist(&anti_ideal);
    let closeness = (0..m)
        .map(|i| {
            let d = dist_ideal[i] + dist_anti[i];
            if d > 0.0 { dist_anti[i] / d } else { 0.5 }
        })
        .collect();
    Ok(TopsisTrace { norms, normalized, weighted, ideal, anti_ideal, dist_ideal, dist_anti, closeness })
}

pub fn ranks_from_scores(scores: &[f64]) -> Vec<usize> {
    scores.iter().map(|s| 1 + scores.iter().filter(|o| **o > *s + 1e-12).count()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn synthesis_is_the_weighted_sum_of_local_priorities() {
        let t = ahp_synthesis(&[vec![0.6, 0.2], vec![0.4, 0.8]], &[0.5, 0.5]).unwrap();
        assert!(close(t.scores[0], 0.4) && close(t.scores[1], 0.6));
        assert!(close(t.contributions[0][0], 0.3) && close(t.contributions[0][1], 0.1));
        assert!(ahp_synthesis(&[vec![0.6]], &[0.5, 0.5]).is_err());
        assert!(ahp_synthesis(&[], &[1.0]).is_err());
    }

    #[test]
    fn saw_normalises_benefit_by_max_and_cost_by_min() {
        let data = vec![vec![100.0, 20.0], vec![50.0, 10.0]];
        let t = saw(&data, &[0.6, 0.4], &[true, false]).unwrap();
        assert!(close(t.normalized[0][0], 1.0) && close(t.normalized[1][0], 0.5));
        assert!(close(t.normalized[0][1], 0.5) && close(t.normalized[1][1], 1.0));
        assert!(close(t.scores[0], 0.8) && close(t.scores[1], 0.7));
        assert!(close(t.contributions[0][1], 0.2));
    }

    #[test]
    fn saw_rejects_cost_criteria_with_non_positive_values() {
        assert!(saw(&[vec![0.0], vec![2.0]], &[1.0], &[false]).is_err());
        assert!(saw(&[vec![-1.0], vec![2.0]], &[1.0], &[false]).is_err());
        assert!(saw(&[vec![0.0], vec![2.0]], &[1.0], &[true]).is_ok());
    }

    #[test]
    fn topsis_matches_a_hand_calculation() {
        let data = vec![vec![3.0, 0.0], vec![0.0, 4.0]];
        let t = topsis(&data, &[0.7, 0.3], &[true, true]).unwrap();
        assert_eq!(t.norms, vec![3.0, 4.0]);
        assert!(close(t.weighted[0][0], 0.7) && close(t.weighted[1][1], 0.3));
        assert_eq!(t.ideal, vec![0.7, 0.3]);
        assert_eq!(t.anti_ideal, vec![0.0, 0.0]);
        assert!(close(t.dist_ideal[0], 0.3) && close(t.dist_ideal[1], 0.7));
        assert!(close(t.dist_anti[0], 0.7) && close(t.dist_anti[1], 0.3));
        assert!(close(t.closeness[0], 0.7) && close(t.closeness[1], 0.3));
    }

    #[test]
    fn topsis_flips_ideal_points_for_cost_criteria() {
        let t = topsis(&[vec![2.0], vec![4.0]], &[1.0], &[false]).unwrap();
        assert!(close(t.ideal[0], t.weighted[0][0]), "the smaller cost is ideal");
        assert!(close(t.closeness[0], 1.0) && close(t.closeness[1], 0.0));
    }

    #[test]
    fn topsis_copes_with_a_zero_column_and_identical_alternatives() {
        let t = topsis(&[vec![0.0, 1.0], vec![0.0, 1.0]], &[0.5, 0.5], &[true, true]).unwrap();
        assert!(t.closeness.iter().all(|c| c.is_finite()));
        assert!(close(t.closeness[0], t.closeness[1]));
        assert!(topsis(&[], &[1.0], &[true]).is_err());
        assert!(topsis(&[vec![1.0, 2.0]], &[1.0], &[true]).is_err());
    }

    #[test]
    fn ranks_use_competition_ordering_with_ties() {
        assert_eq!(ranks_from_scores(&[0.2, 0.5, 0.3]), vec![3, 1, 2]);
        assert_eq!(ranks_from_scores(&[0.5, 0.5, 0.1]), vec![1, 1, 3]);
        assert_eq!(ranks_from_scores(&[]), Vec::<usize>::new());
    }
}
