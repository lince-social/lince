//! The anisotropic elastic network model (ANM; Atilgan et al. 2001) over alpha carbons: every
//! pair of nodes closer than the cutoff is joined by a Hookean spring of one stiffness γ at its
//! deposited length. The Hessian of that potential, 3N × 3N, has six zero modes for a rigid
//! network (three translations, three rotations); its non-trivial modes are the network's
//! harmonic motions about the deposited structure, and the diagonal blocks of its pseudo-inverse
//! give each node's mean square fluctuation: ⟨ΔRᵢ²⟩ = k_B T Σₖ |uₖ,ᵢ|² / λₖ, so
//! Bᵢ = (8π²/3) ⟨ΔRᵢ²⟩. Comparing those with the file's B-factors needs one scale, fitted here;
//! the correlation does not depend on it.
//!
//! Nothing here claims folding or dynamics: these are harmonic fluctuations of the deposited
//! conformation.

use crate::eigen::{self, Eigen};

/// The Boltzmann constant in kcal mol⁻¹ K⁻¹.
pub const BOLTZMANN_KCAL: f64 = 0.001_987_204_3;

/// Eigenvalues below this fraction of the largest count as zero modes.
pub const ZERO_MODE_FRACTION: f64 = 1e-6;

/// The Hessian of the network with unit stiffness (γ = 1), row-major, and its contact count.
pub fn hessian(positions: &[[f64; 3]], cutoff: f64) -> Result<(Vec<f64>, usize), String> {
    if !(cutoff.is_finite() && cutoff > 0.0) {
        return Err(format!("the cutoff {cutoff} Å is not a positive length"));
    }
    let nodes = positions.len();
    let n = 3 * nodes;
    let mut h = vec![0.0; n * n];
    let mut contacts = 0;
    let limit = cutoff * cutoff;
    for i in 0..nodes {
        for j in i + 1..nodes {
            let delta = [
                positions[j][0] - positions[i][0],
                positions[j][1] - positions[i][1],
                positions[j][2] - positions[i][2],
            ];
            let d2 = delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2];
            if d2 > limit {
                continue;
            }
            if d2 < 1e-6 {
                return Err(format!("nodes {i} and {j} are at the same position"));
            }
            contacts += 1;
            for a in 0..3 {
                for b in 0..3 {
                    let k = delta[a] * delta[b] / d2;
                    h[(3 * i + a) * n + 3 * j + b] -= k;
                    h[(3 * j + a) * n + 3 * i + b] -= k;
                    h[(3 * i + a) * n + 3 * i + b] += k;
                    h[(3 * j + a) * n + 3 * j + b] += k;
                }
            }
        }
    }
    Ok((h, contacts))
}

/// One non-trivial mode, summarised.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Mode {
    /// 1 for the lowest non-trivial mode.
    pub rank: usize,
    /// In units of γ (the stiffness is fitted afterwards).
    pub eigenvalue: f64,
    /// How many nodes move in it: exp(−Σ aᵢ ln aᵢ) / N with aᵢ the node's share of the unit
    /// vector (Brüschweiler 1995, equal masses); 1 when every node moves alike.
    pub collectivity: f64,
    /// The node that moves most.
    pub peak: usize,
}

/// The network's normal modes and the fluctuations they predict.
#[derive(Clone, Debug)]
pub struct Analysis {
    pub cutoff: f64,
    pub contacts: usize,
    /// Eigenvalues counted as zero: six for a rigid network.
    pub zero_modes: usize,
    /// Σₖ |uₖ,ᵢ|² / λₖ per node, Å² in units of k_B T / γ.
    pub fluctuations: Vec<f64>,
    /// The lowest `keep` non-trivial modes.
    pub modes: Vec<Mode>,
    /// The eigenpairs, for comparing modes between conditions.
    pub eigen: Eigen,
}

impl Analysis {
    /// The network holds its shape: exactly six zero modes.
    pub fn rigid(&self) -> bool {
        self.zero_modes == 6
    }

    /// The unit vector of non-trivial mode `rank` (1 for the lowest).
    pub fn mode_vector(&self, rank: usize) -> Option<&[f64]> {
        let k = self.zero_modes + rank.checked_sub(1)?;
        (k < self.eigen.n).then(|| self.eigen.vector(k))
    }
}

/// The ANM of `positions` at `cutoff` Å, keeping `keep` modes' summaries.
pub fn analyse(positions: &[[f64; 3]], cutoff: f64, keep: usize) -> Result<Analysis, String> {
    let nodes = positions.len();
    if nodes < 3 {
        return Err(format!(
            "{nodes} alpha carbons: a network needs at least three"
        ));
    }
    let (h, contacts) = hessian(positions, cutoff)?;
    let n = 3 * nodes;
    let eigen = eigen::symmetric(&h, n)?;
    drop(h);
    let largest = eigen.values.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    if largest <= 0.0 {
        return Err(format!("no two alpha carbons are within {cutoff} Å"));
    }
    let tolerance = ZERO_MODE_FRACTION * largest;
    let zero_modes = eigen.values.iter().filter(|v| **v < tolerance).count();
    let mut fluctuations = vec![0.0; nodes];
    let mut modes = Vec::with_capacity(keep);
    let mut shares = vec![0.0; nodes];
    for k in zero_modes..n {
        let value = eigen.values[k];
        let u = eigen.vector(k);
        for (i, share) in shares.iter_mut().enumerate() {
            *share =
                u[3 * i] * u[3 * i] + u[3 * i + 1] * u[3 * i + 1] + u[3 * i + 2] * u[3 * i + 2];
        }
        for (f, share) in fluctuations.iter_mut().zip(&shares) {
            *f += share / value;
        }
        if modes.len() < keep {
            let entropy: f64 = shares
                .iter()
                .filter(|a| **a > 0.0)
                .map(|a| -a * a.ln())
                .sum();
            let peak = shares
                .iter()
                .enumerate()
                .fold(
                    (0, f64::MIN),
                    |best, (i, a)| {
                        if *a > best.1 { (i, *a) } else { best }
                    },
                )
                .0;
            modes.push(Mode {
                rank: modes.len() + 1,
                eigenvalue: value,
                collectivity: entropy.exp() / nodes as f64,
                peak,
            });
        }
    }
    Ok(Analysis {
        cutoff,
        contacts,
        zero_modes,
        fluctuations,
        modes,
        eigen,
    })
}

/// Pearson's correlation of `a` and `b`; none for fewer than three pairs or no spread.
pub fn pearson(a: &[f64], b: &[f64]) -> Option<f64> {
    let n = a.len().min(b.len());
    if n < 3 {
        return None;
    }
    let ma = a[..n].iter().sum::<f64>() / n as f64;
    let mb = b[..n].iter().sum::<f64>() / n as f64;
    let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
    for (x, y) in a[..n].iter().zip(&b[..n]) {
        sab += (x - ma) * (y - mb);
        saa += (x - ma) * (x - ma);
        sbb += (y - mb) * (y - mb);
    }
    let r = sab / (saa * sbb).sqrt();
    r.is_finite().then_some(r)
}

/// The scale s that best fits `observed ≈ s · predicted` in least squares (through the origin).
pub fn fit_scale(predicted: &[f64], observed: &[f64]) -> Option<f64> {
    let pp: f64 = predicted.iter().map(|p| p * p).sum();
    let po: f64 = predicted.iter().zip(observed).map(|(p, o)| p * o).sum();
    let s = po / pp;
    (s.is_finite() && s > 0.0).then_some(s)
}

/// The spring stiffness γ (kcal mol⁻¹ Å⁻²) at `temperature` K implied by the fitted scale `s`:
/// B = (8π²/3) k_B T P / γ, so γ = (8π²/3) k_B T / s.
pub fn stiffness(scale: f64, temperature: f64) -> f64 {
    8.0 * std::f64::consts::PI * std::f64::consts::PI / 3.0 * BOLTZMANN_KCAL * temperature / scale
}

/// |cos| of the angle between two vectors of the same length (1 for the same motion).
pub fn overlap(a: &[f64], b: &[f64]) -> Option<f64> {
    if a.len() != b.len() || a.is_empty() {
        return None;
    }
    let dot: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na: f64 = a.iter().map(|x| x * x).sum::<f64>().sqrt();
    let nb: f64 = b.iter().map(|x| x * x).sum::<f64>().sqrt();
    let c = (dot / (na * nb)).abs();
    c.is_finite().then_some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_nodes_have_one_stretching_mode_of_twice_the_stiffness() {
        // The third node is out of every spring's reach: free, its three translations add to the
        // pair's five zero modes, and the network is not rigid.
        let analysis =
            analyse(&[[0.0; 3], [1.0, 2.0, 2.0], [40.0, 0.0, 0.0]], 5.0, 3).expect("analysed");
        assert_eq!(analysis.contacts, 1);
        assert!(!analysis.rigid());
        assert_eq!(analysis.zero_modes, 8);
        assert!((analysis.modes[0].eigenvalue - 2.0).abs() < 1e-12);
        // Its vector is (r̂, −r̂)/√2 with r̂ = (1, 2, 2)/3, up to sign.
        let u = analysis.mode_vector(1).expect("the mode");
        let s = 1.0 / (3.0 * 2f64.sqrt());
        let want = [-s, -2.0 * s, -2.0 * s, s, 2.0 * s, 2.0 * s, 0.0, 0.0, 0.0];
        let sign = if u[0] * want[0] > 0.0 { 1.0 } else { -1.0 };
        for (x, y) in u.iter().zip(want) {
            assert!((x * sign - y).abs() < 1e-12);
        }
        // Two of three nodes share it equally: exp(ln 2) / 3.
        assert!((analysis.modes[0].collectivity - 2.0 / 3.0).abs() < 1e-12);
    }

    #[test]
    fn an_equilateral_triangle_breathes_at_three_and_shears_at_one_and_a_half() {
        let s = 3.8;
        let triangle = [
            [0.0; 3],
            [s, 0.0, 0.0],
            [s / 2.0, s * 3f64.sqrt() / 2.0, 0.0],
        ];
        let analysis = analyse(&triangle, 5.0, 3).expect("analysed");
        assert_eq!(analysis.contacts, 3);
        assert!(analysis.rigid(), "a triangle is rigid: six zero modes");
        let values: Vec<f64> = analysis.modes.iter().map(|m| m.eigenvalue).collect();
        for (v, want) in values.iter().zip([1.5, 1.5, 3.0]) {
            assert!((v - want).abs() < 1e-12, "{values:?}");
        }
        // The breathing mode moves the three corners alike.
        assert!((analysis.modes[2].collectivity - 1.0).abs() < 1e-12);
        // By symmetry every corner fluctuates alike.
        let f = &analysis.fluctuations;
        assert!((f[0] - f[1]).abs() < 1e-12 && (f[1] - f[2]).abs() < 1e-12);
    }

    #[test]
    fn a_straight_chain_of_nearest_neighbours_has_the_longitudinal_spectrum() {
        // Four nodes on a line, springs to nearest neighbours only: the stretching modes are
        // 2 − 2 cos(kπ/4), k = 1, 2, 3; every transverse motion is free.
        let chain: Vec<[f64; 3]> = (0..4).map(|i| [3.8 * i as f64, 0.0, 0.0]).collect();
        let analysis = analyse(&chain, 4.0, 3).expect("analysed");
        assert_eq!(analysis.contacts, 3);
        assert_eq!(analysis.zero_modes, 9);
        for (k, mode) in analysis.modes.iter().enumerate() {
            let want = 2.0 - 2.0 * ((k + 1) as f64 * std::f64::consts::FRAC_PI_4).cos();
            assert!((mode.eigenvalue - want).abs() < 1e-12);
        }
    }

    #[test]
    fn correlation_scale_stiffness_and_overlap() {
        let p = [1.0, 2.0, 3.0, 4.0];
        let o = [2.0, 4.0, 6.0, 8.0];
        assert!((pearson(&p, &o).expect("r") - 1.0).abs() < 1e-12);
        assert!((pearson(&p, &[8.0, 6.0, 4.0, 2.0]).expect("r") + 1.0).abs() < 1e-12);
        assert_eq!(pearson(&p, &[1.0; 4]), None);
        assert_eq!(pearson(&p[..2], &o[..2]), None);
        assert!((fit_scale(&p, &o).expect("s") - 2.0).abs() < 1e-12);
        let gamma = stiffness(1.0, 300.0);
        assert!((gamma - 15.6903).abs() < 1e-3, "{gamma}");
        assert!((overlap(&[1.0, 0.0], &[-2.0, 0.0]).expect("o") - 1.0).abs() < 1e-12);
        assert!(overlap(&[1.0, 0.0], &[0.0, 1.0]).expect("o") < 1e-12);
        assert!(hessian(&[[0.0; 3], [0.0; 3]], 5.0).is_err());
        assert!(hessian(&[[0.0; 3]], -1.0).is_err());
    }
}
