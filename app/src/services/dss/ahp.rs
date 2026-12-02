//! Analytic Hierarchy Process for one judgment matrix, with every intermediate step recorded so the
//! UI can show the working (Saaty 1980).
//!
//! Steps: matrix A (reciprocal), column sums, normalised matrix, priority vector, then the
//! consistency check Aw, Aw/w, lambda_max, CI = (lambda_max - n)/(n - 1), CR = CI / RI.

use crate::services::finance::bad;
use anyhow::Result;
use serde::{Deserialize, Serialize};

/// Saaty's random index by matrix size n (index 0 unused).
pub const RI: [f64; 16] = [0.0, 0.0, 0.0, 0.58, 0.90, 1.12, 1.24, 1.32, 1.41, 1.45, 1.49, 1.51, 1.48, 1.56, 1.57, 1.59];
pub const CR_LIMIT: f64 = 0.10;
pub const MAX_ITEMS: usize = 15;
pub const SCALE_MAX: f64 = 9.0;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PriorityMethod {
    /// Principal eigenvector by power iteration.
    #[default]
    Eigenvector,
    /// Row averages of the normalised matrix (the hand-calculation shortcut).
    NormalizedMean,
    /// Row geometric means, normalised.
    Geometric,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Inconsistency {
    pub i: usize,
    pub j: usize,
    pub given: f64,
    /// What the judgment would be if it agreed with the priority vector (w_i / w_j), clamped to 1/9..9.
    pub suggested: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AhpTrace {
    pub labels: Vec<String>,
    pub matrix: Vec<Vec<f64>>,
    pub col_sums: Vec<f64>,
    pub normalized: Vec<Vec<f64>>,
    pub method: PriorityMethod,
    pub priority_normalized_mean: Vec<f64>,
    pub priority_geometric: Vec<f64>,
    pub priority_eigenvector: Vec<f64>,
    pub power_iterations: usize,
    /// The vector the other numbers use, picked by `method`.
    pub weights: Vec<f64>,
    pub aw: Vec<f64>,
    /// Aw_i / w_i
    pub ratios: Vec<f64>,
    pub lambda_max: f64,
    pub ci: f64,
    pub ri: f64,
    pub cr: f64,
    pub consistent: bool,
    pub worst: Option<Inconsistency>,
}

/// Build the full reciprocal matrix from upper-triangle judgments `(i, j, a_ij)`, where `a_ij > 1`
/// means item i matters more than item j and `a_ij < 1` the reverse. Pairs not given count as equal.
pub fn matrix_from_judgments(n: usize, judgments: &[(usize, usize, f64)]) -> Result<Vec<Vec<f64>>> {
    if n > MAX_ITEMS {
        return bad(format!("at most {MAX_ITEMS} items can be compared pairwise, got {n}"));
    }
    let mut m = vec![vec![1.0; n]; n];
    let mut seen = vec![vec![false; n]; n];
    for &(i, j, v) in judgments {
        if i >= n || j >= n {
            return bad(format!("judgment ({i}, {j}) is outside the {n} items"));
        }
        if i == j {
            return bad("an item cannot be compared with itself");
        }
        if !v.is_finite() || v < 1.0 / SCALE_MAX - 1e-9 || v > SCALE_MAX + 1e-9 {
            return bad(format!("judgment {v} is outside the 1/9 to 9 scale"));
        }
        let (a, b) = if i < j { (i, j) } else { (j, i) };
        if std::mem::replace(&mut seen[a][b], true) {
            return bad(format!("pair ({a}, {b}) is judged twice"));
        }
        m[i][j] = v;
        m[j][i] = 1.0 / v;
    }
    Ok(m)
}

fn normalise(v: &[f64]) -> Vec<f64> {
    let s: f64 = v.iter().sum();
    v.iter().map(|x| x / s).collect()
}

fn mat_vec(m: &[Vec<f64>], w: &[f64]) -> Vec<f64> {
    m.iter().map(|row| row.iter().zip(w).map(|(a, b)| a * b).sum()).collect()
}

/// Principal eigenvector by power iteration, scaled to sum 1. Returns it with the iteration count.
fn power_iteration(m: &[Vec<f64>]) -> (Vec<f64>, usize) {
    let n = m.len();
    let mut w = vec![1.0 / n as f64; n];
    for step in 1..=1000 {
        let next = normalise(&mat_vec(m, &w));
        let delta = next.iter().zip(&w).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        w = next;
        if delta < 1e-13 {
            return (w, step);
        }
    }
    (w, 1000)
}

pub fn analyze(labels: &[String], matrix: Vec<Vec<f64>>, method: PriorityMethod) -> Result<AhpTrace> {
    let n = matrix.len();
    if n == 0 {
        return bad("a judgment matrix needs at least one item");
    }
    if n > MAX_ITEMS {
        return bad(format!("at most {MAX_ITEMS} items can be compared pairwise, got {n}"));
    }
    if labels.len() != n || matrix.iter().any(|r| r.len() != n) {
        return bad("the judgment matrix must be square and match the labels");
    }
    for i in 0..n {
        if (matrix[i][i] - 1.0).abs() > 1e-9 {
            return bad("the diagonal of a judgment matrix must be 1");
        }
        for j in 0..n {
            let v = matrix[i][j];
            if !v.is_finite() || v <= 0.0 {
                return bad("judgments must be positive numbers");
            }
            if (v * matrix[j][i] - 1.0).abs() > 1e-6 {
                return bad(format!("cells ({i}, {j}) and ({j}, {i}) are not reciprocal"));
            }
        }
    }

    let col_sums: Vec<f64> = (0..n).map(|c| matrix.iter().map(|r| r[c]).sum()).collect();
    let normalized: Vec<Vec<f64>> = matrix.iter().map(|r| r.iter().zip(&col_sums).map(|(v, s)| v / s).collect()).collect();
    let priority_normalized_mean: Vec<f64> = normalized.iter().map(|r| r.iter().sum::<f64>() / n as f64).collect();
    let priority_geometric = normalise(&matrix.iter().map(|r| (r.iter().map(|v| v.ln()).sum::<f64>() / n as f64).exp()).collect::<Vec<_>>());
    let (priority_eigenvector, power_iterations) = power_iteration(&matrix);
    let weights = match method {
        PriorityMethod::Eigenvector => priority_eigenvector.clone(),
        PriorityMethod::NormalizedMean => priority_normalized_mean.clone(),
        PriorityMethod::Geometric => priority_geometric.clone(),
    };

    let aw = mat_vec(&matrix, &weights);
    let ratios: Vec<f64> = aw.iter().zip(&weights).map(|(a, w)| a / w).collect();
    let lambda_max = ratios.iter().sum::<f64>() / n as f64;
    let ci = if n > 1 { ((lambda_max - n as f64) / (n as f64 - 1.0)).max(0.0) } else { 0.0 };
    let ri = RI[n.min(MAX_ITEMS)];
    let cr = if ri > 0.0 { ci / ri } else { 0.0 };

    let worst = if n < 3 {
        None
    } else {
        let mut best: Option<(f64, Inconsistency)> = None;
        for i in 0..n {
            for j in (i + 1)..n {
                let implied = weights[i] / weights[j];
                let gap = (matrix[i][j].ln() - implied.ln()).abs();
                if best.as_ref().is_none_or(|(g, _)| gap > *g) {
                    best = Some((gap, Inconsistency { i, j, given: matrix[i][j], suggested: implied.clamp(1.0 / SCALE_MAX, SCALE_MAX) }));
                }
            }
        }
        best.map(|(_, x)| x)
    };

    Ok(AhpTrace {
        labels: labels.to_vec(),
        matrix,
        col_sums,
        normalized,
        method,
        priority_normalized_mean,
        priority_geometric,
        priority_eigenvector,
        power_iterations,
        weights,
        aw,
        ratios,
        lambda_max,
        ci,
        ri,
        cr,
        consistent: cr <= CR_LIMIT,
        worst,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("c{i}")).collect()
    }
    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }
    fn saaty() -> Vec<Vec<f64>> {
        vec![vec![1.0, 3.0, 5.0], vec![1.0 / 3.0, 1.0, 3.0], vec![0.2, 1.0 / 3.0, 1.0]]
    }

    #[test]
    fn textbook_matrix_gives_known_priorities_and_consistency() {
        let t = analyze(&names(3), saaty(), PriorityMethod::Eigenvector).unwrap();
        for (w, want) in t.weights.iter().zip([0.637, 0.258, 0.105]) {
            assert!(close(*w, want, 0.003), "{w} vs {want}");
        }
        assert!(close(t.lambda_max, 3.0385, 0.002), "lambda {}", t.lambda_max);
        assert!(close(t.ci, 0.0193, 0.002));
        assert_eq!(t.ri, 0.58);
        assert!(close(t.cr, 0.0332, 0.004), "cr {}", t.cr);
        assert!(t.consistent);
    }

    #[test]
    fn trace_records_column_sums_and_normalised_matrix() {
        let t = analyze(&names(3), saaty(), PriorityMethod::NormalizedMean).unwrap();
        assert!(close(t.col_sums[0], 1.5333, 1e-3));
        assert!(close(t.col_sums[1], 4.3333, 1e-3));
        assert!(close(t.col_sums[2], 9.0, 1e-9));
        for c in 0..3 {
            let s: f64 = (0..3).map(|r| t.normalized[r][c]).sum();
            assert!(close(s, 1.0, 1e-9), "column {c} sums to {s}");
        }
        // hand method: row averages of the normalised matrix
        let row0: f64 = t.normalized[0].iter().sum::<f64>() / 3.0;
        assert!(close(t.weights[0], row0, 1e-12));
        assert!(close(t.weights.iter().sum::<f64>(), 1.0, 1e-9));
    }

    #[test]
    fn consistent_matrix_has_zero_cr_under_every_method() {
        let w = [0.5, 0.3, 0.2];
        let m: Vec<Vec<f64>> = w.iter().map(|a| w.iter().map(|b| a / b).collect()).collect();
        for method in [PriorityMethod::Eigenvector, PriorityMethod::NormalizedMean, PriorityMethod::Geometric] {
            let t = analyze(&names(3), m.clone(), method).unwrap();
            for (got, want) in t.weights.iter().zip(w) {
                assert!(close(*got, want, 1e-6), "{method:?}: {got} vs {want}");
            }
            assert!(t.cr < 1e-6, "{method:?} cr {}", t.cr);
            assert!(t.worst.as_ref().is_none_or(|x| (x.given - x.suggested).abs() < 1e-6));
        }
    }

    #[test]
    fn contradictory_judgments_fail_the_check_and_name_the_culprit() {
        // A >> B, B >> C, but C >> A
        let m = matrix_from_judgments(3, &[(0, 1, 9.0), (1, 2, 9.0), (0, 2, 1.0 / 9.0)]).unwrap();
        let t = analyze(&names(3), m, PriorityMethod::Eigenvector).unwrap();
        assert!(t.cr > CR_LIMIT, "cr {}", t.cr);
        assert!(!t.consistent);
        let w = t.worst.unwrap();
        assert!(w.suggested != w.given);
        assert!((1.0 / 9.0..=9.0).contains(&w.suggested));
    }

    #[test]
    fn two_items_are_always_consistent_and_one_item_is_trivial() {
        let m = matrix_from_judgments(2, &[(0, 1, 4.0)]).unwrap();
        let t = analyze(&names(2), m, PriorityMethod::Eigenvector).unwrap();
        assert!(close(t.weights[0], 0.8, 1e-9));
        assert_eq!(t.ri, 0.0);
        assert_eq!(t.cr, 0.0);
        assert!(t.consistent);
        let one = analyze(&names(1), vec![vec![1.0]], PriorityMethod::Eigenvector).unwrap();
        assert_eq!(one.weights, vec![1.0]);
        assert!(analyze(&[], vec![], PriorityMethod::Eigenvector).is_err());
    }

    #[test]
    fn matrix_builder_fills_reciprocals_and_defaults_missing_pairs_to_equal() {
        let m = matrix_from_judgments(3, &[(0, 1, 3.0), (2, 1, 1.0 / 5.0)]).unwrap();
        assert_eq!(m[0][1], 3.0);
        assert!(close(m[1][0], 1.0 / 3.0, 1e-12));
        // (2,1) given in reverse order is stored as its reciprocal at (1,2)
        assert!(close(m[2][1], 0.2, 1e-12));
        assert!(close(m[1][2], 5.0, 1e-12));
        assert_eq!(m[0][2], 1.0);
        assert_eq!(m[2][0], 1.0);
        assert!((0..3).all(|i| m[i][i] == 1.0));
    }

    #[test]
    fn matrix_builder_rejects_bad_judgments() {
        assert!(matrix_from_judgments(3, &[(0, 0, 1.0)]).is_err(), "self comparison");
        assert!(matrix_from_judgments(3, &[(0, 3, 2.0)]).is_err(), "out of range");
        assert!(matrix_from_judgments(3, &[(0, 1, 0.0)]).is_err(), "zero");
        assert!(matrix_from_judgments(3, &[(0, 1, 9.5)]).is_err(), "above scale");
        assert!(matrix_from_judgments(3, &[(0, 1, 0.1)]).is_err(), "below 1/9");
        assert!(matrix_from_judgments(3, &[(0, 1, f64::NAN)]).is_err(), "nan");
        assert!(matrix_from_judgments(3, &[(0, 1, 2.0), (1, 0, 3.0)]).is_err(), "same pair twice");
        assert!(matrix_from_judgments(MAX_ITEMS + 1, &[]).is_err(), "too many items");
    }

    #[test]
    fn analyze_rejects_malformed_matrices() {
        let bad_shape = vec![vec![1.0, 2.0], vec![0.5, 1.0], vec![1.0, 1.0]];
        assert!(analyze(&names(3), bad_shape, PriorityMethod::Eigenvector).is_err());
        assert!(analyze(&names(2), vec![vec![1.0, 2.0], vec![0.5, 1.0]], PriorityMethod::Eigenvector).is_ok());
        assert!(analyze(&names(2), vec![vec![1.0, 2.0], vec![0.7, 1.0]], PriorityMethod::Eigenvector).is_err(), "not reciprocal");
        assert!(analyze(&names(3), saaty(), PriorityMethod::Eigenvector).map(|t| t.labels.len()).unwrap() == 3);
    }

    #[test]
    fn methods_agree_roughly_on_a_mildly_inconsistent_matrix() {
        let e = analyze(&names(3), saaty(), PriorityMethod::Eigenvector).unwrap();
        let g = analyze(&names(3), saaty(), PriorityMethod::Geometric).unwrap();
        let n = analyze(&names(3), saaty(), PriorityMethod::NormalizedMean).unwrap();
        for k in 0..3 {
            assert!(close(e.weights[k], g.weights[k], 0.01));
            assert!(close(e.weights[k], n.weights[k], 0.01));
        }
        // every method's vector is kept in the trace
        assert!(close(e.priority_geometric[0], g.weights[0], 1e-12));
        assert!(close(e.priority_normalized_mean[0], n.weights[0], 1e-12));
        assert!(close(g.priority_eigenvector[0], e.weights[0], 1e-12));
        assert!(e.power_iterations > 0);
    }
}
