//! Small statistics helpers: order statistics and a least-squares line.

use serde_json::{Value, json};

/// Summary of one set of repeated samples (nanoseconds unless stated otherwise).
#[derive(Clone, Debug, Default)]
pub struct Summary {
    pub n: usize,
    pub min: f64,
    pub median: f64,
    pub mean: f64,
    pub p95: f64,
    pub max: f64,
}

/// Quantile by linear interpolation between closest ranks (the "type 7" definition).
pub fn quantile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let pos = q * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - lo as f64;
    sorted[lo] * (1.0 - frac) + sorted[hi] * frac
}

pub fn summarize(samples: &[f64]) -> Summary {
    let mut s: Vec<f64> = samples.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = s.len();
    if n == 0 {
        return Summary { n: 0, min: f64::NAN, median: f64::NAN, mean: f64::NAN, p95: f64::NAN, max: f64::NAN };
    }
    Summary {
        n,
        min: s[0],
        median: quantile(&s, 0.5),
        mean: s.iter().sum::<f64>() / n as f64,
        p95: quantile(&s, 0.95),
        max: s[n - 1],
    }
}

impl Summary {
    pub fn to_json(&self) -> Value {
        json!({ "n": self.n, "min": self.min, "median": self.median, "mean": self.mean, "p95": self.p95, "max": self.max })
    }
}

/// Least-squares fit y = intercept + slope * x.
#[derive(Clone, Debug, Default)]
pub struct Fit {
    pub slope: f64,
    pub intercept: f64,
    /// Coefficient of determination; 1.0 for two points.
    pub r2: f64,
    /// Largest relative deviation of a point from the line, |y - fit| / y.
    pub max_rel_residual: f64,
}

pub fn fit_line(xs: &[f64], ys: &[f64]) -> Fit {
    let n = xs.len() as f64;
    if xs.len() < 2 {
        return Fit { slope: f64::NAN, intercept: f64::NAN, r2: f64::NAN, max_rel_residual: f64::NAN };
    }
    let mx = xs.iter().sum::<f64>() / n;
    let my = ys.iter().sum::<f64>() / n;
    let sxx: f64 = xs.iter().map(|x| (x - mx) * (x - mx)).sum();
    let sxy: f64 = xs.iter().zip(ys).map(|(x, y)| (x - mx) * (y - my)).sum();
    let slope = if sxx > 0.0 { sxy / sxx } else { f64::NAN };
    let intercept = my - slope * mx;
    let ss_tot: f64 = ys.iter().map(|y| (y - my) * (y - my)).sum();
    let ss_res: f64 = xs.iter().zip(ys).map(|(x, y)| { let e = y - (intercept + slope * x); e * e }).sum();
    let r2 = if ss_tot > 0.0 { 1.0 - ss_res / ss_tot } else { 1.0 };
    let max_rel_residual = xs
        .iter()
        .zip(ys)
        .map(|(x, y)| ((y - (intercept + slope * x)) / y).abs())
        .fold(0.0, f64::max);
    Fit { slope, intercept, r2, max_rel_residual }
}

impl Fit {
    pub fn to_json(&self) -> Value {
        json!({ "slope": self.slope, "intercept": self.intercept, "r2": self.r2, "max_rel_residual": self.max_rel_residual })
    }
}

/// Least-squares fit of y = a*x1 + b*x2 + c (two regressors plus a constant), via the normal equations.
/// Returns (a, b, c). Used to separate a per-item cost from a per-pixel cost.
pub fn fit_plane(x1: &[f64], x2: &[f64], y: &[f64]) -> Option<(f64, f64, f64)> {
    let n = y.len();
    if n < 3 {
        return None;
    }
    // Normal equations A^T A p = A^T y with columns [x1, x2, 1].
    let mut ata = [[0.0f64; 3]; 3];
    let mut aty = [0.0f64; 3];
    for i in 0..n {
        let row = [x1[i], x2[i], 1.0];
        for r in 0..3 {
            for c in 0..3 {
                ata[r][c] += row[r] * row[c];
            }
            aty[r] += row[r] * y[i];
        }
    }
    solve3(ata, aty).map(|p| (p[0], p[1], p[2]))
}

fn solve3(mut a: [[f64; 3]; 3], mut b: [f64; 3]) -> Option<[f64; 3]> {
    for col in 0..3 {
        let mut piv = col;
        for r in col + 1..3 {
            if a[r][col].abs() > a[piv][col].abs() {
                piv = r;
            }
        }
        if a[piv][col].abs() < 1e-300 {
            return None;
        }
        a.swap(col, piv);
        b.swap(col, piv);
        for r in 0..3 {
            if r != col {
                let f = a[r][col] / a[col][col];
                for c in col..3 {
                    a[r][c] -= f * a[col][c];
                }
                b[r] -= f * b[col];
            }
        }
    }
    Some([b[0] / a[0][0], b[1] / a[1][1], b[2] / a[2][2]])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantiles_of_a_ramp() {
        let v: Vec<f64> = (0..=100).map(f64::from).collect();
        let s = summarize(&v);
        assert_eq!(s.median, 50.0);
        assert_eq!(s.p95, 95.0);
        assert_eq!(s.min, 0.0);
        assert_eq!(s.max, 100.0);
    }

    #[test]
    fn line_recovers_slope_and_intercept() {
        let xs = [1.0, 2.0, 4.0];
        let ys = [5.0, 7.0, 11.0];
        let f = fit_line(&xs, &ys);
        assert!((f.slope - 2.0).abs() < 1e-12);
        assert!((f.intercept - 3.0).abs() < 1e-12);
        assert!(f.max_rel_residual < 1e-12);
    }

    #[test]
    fn plane_recovers_coefficients() {
        let x1 = [1.0, 2.0, 3.0, 4.0, 1.0];
        let x2 = [1.0, 1.0, 2.0, 5.0, 7.0];
        let y: Vec<f64> = x1.iter().zip(&x2).map(|(a, b)| 3.0 * a + 0.5 * b + 2.0).collect();
        let (a, b, c) = fit_plane(&x1, &x2, &y).unwrap();
        assert!((a - 3.0).abs() < 1e-9 && (b - 0.5).abs() < 1e-9 && (c - 2.0).abs() < 1e-9);
    }
}
