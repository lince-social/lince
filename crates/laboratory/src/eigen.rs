//! Eigenvalues and eigenvectors of a dense real symmetric matrix: Householder reduction to
//! tridiagonal form, then the implicit QL method with Wilkinson-style shifts (the EISPACK
//! `tred2`/`tql2` pair, as in the public-domain JAMA library). Every eigenpair is found, which a
//! fluctuation study needs: predicted B-factors sum over all the non-trivial modes.
//!
//! The work is O(n³) in time and two n × n matrices in memory; [`crate::specimen::MAX_RESIDUES`]
//! bounds n. A sparse solver for the lowest modes only (Lanczos with shift and invert) is the
//! later step for large specimens.

/// The eigenpairs of a symmetric matrix of order `n`, eigenvalues ascending.
#[derive(Clone, Debug, PartialEq)]
pub struct Eigen {
    pub n: usize,
    /// Ascending.
    pub values: Vec<f64>,
    /// Row `k` (`vectors[k * n..(k + 1) * n]`) is the unit eigenvector of `values[k]`.
    pub vectors: Vec<f64>,
}

impl Eigen {
    /// The unit eigenvector of `values[k]`.
    pub fn vector(&self, k: usize) -> &[f64] {
        &self.vectors[k * self.n..(k + 1) * self.n]
    }
}

/// Sweeps of the QL method one eigenvalue may take before the solver gives up.
const MAX_ITERATIONS: usize = 64;

/// The eigenpairs of the symmetric matrix `a` of order `n`, stored row-major; only symmetry is
/// assumed, not checked beyond the shape.
pub fn symmetric(a: &[f64], n: usize) -> Result<Eigen, String> {
    if a.len() != n * n {
        return Err(format!("a matrix of order {n} needs {} entries", n * n));
    }
    if n == 0 {
        return Ok(Eigen {
            n,
            values: Vec::new(),
            vectors: Vec::new(),
        });
    }
    if a.iter().any(|x| !x.is_finite()) {
        return Err("the matrix has an entry that is not finite".into());
    }
    let mut v = a.to_vec();
    let mut d = vec![0.0; n];
    let mut e = vec![0.0; n];
    tridiagonalize(&mut v, &mut d, &mut e, n);
    // The QL rotations act on eigenvector columns; transposed, they act on contiguous rows.
    let mut w = vec![0.0; n * n];
    for r in 0..n {
        for c in 0..n {
            w[c * n + r] = v[r * n + c];
        }
    }
    drop(v);
    diagonalize(&mut w, &mut d, &mut e, n)?;
    sort(&mut w, &mut d, n);
    Ok(Eigen {
        n,
        values: d,
        vectors: w,
    })
}

/// Householder reduction of `v` to tridiagonal form: diagonal in `d`, subdiagonal in `e[1..]`,
/// the orthogonal transformation accumulated in `v`.
fn tridiagonalize(v: &mut [f64], d: &mut [f64], e: &mut [f64], n: usize) {
    for j in 0..n {
        d[j] = v[(n - 1) * n + j];
    }
    for i in (1..n).rev() {
        let mut scale = 0.0;
        let mut h = 0.0;
        for dk in d.iter().take(i) {
            scale += dk.abs();
        }
        if scale == 0.0 {
            e[i] = d[i - 1];
            for j in 0..i {
                d[j] = v[(i - 1) * n + j];
                v[i * n + j] = 0.0;
                v[j * n + i] = 0.0;
            }
        } else {
            for dk in d.iter_mut().take(i) {
                *dk /= scale;
                h += *dk * *dk;
            }
            let mut f = d[i - 1];
            let mut g = h.sqrt();
            if f > 0.0 {
                g = -g;
            }
            e[i] = scale * g;
            h -= f * g;
            d[i - 1] = f - g;
            for ej in e.iter_mut().take(i) {
                *ej = 0.0;
            }
            for j in 0..i {
                f = d[j];
                v[j * n + i] = f;
                g = e[j] + v[j * n + j] * f;
                for k in j + 1..i {
                    g += v[k * n + j] * d[k];
                    e[k] += v[k * n + j] * f;
                }
                e[j] = g;
            }
            f = 0.0;
            for j in 0..i {
                e[j] /= h;
                f += e[j] * d[j];
            }
            let hh = f / (h + h);
            for j in 0..i {
                e[j] -= hh * d[j];
            }
            for j in 0..i {
                f = d[j];
                g = e[j];
                for k in j..i {
                    v[k * n + j] -= f * e[k] + g * d[k];
                }
                d[j] = v[(i - 1) * n + j];
                v[i * n + j] = 0.0;
            }
        }
        d[i] = h;
    }
    // Accumulate the transformations.
    for i in 0..n - 1 {
        v[(n - 1) * n + i] = v[i * n + i];
        v[i * n + i] = 1.0;
        let h = d[i + 1];
        if h != 0.0 {
            for k in 0..=i {
                d[k] = v[k * n + i + 1] / h;
            }
            for j in 0..=i {
                let mut g = 0.0;
                for k in 0..=i {
                    g += v[k * n + i + 1] * v[k * n + j];
                }
                for k in 0..=i {
                    v[k * n + j] -= g * d[k];
                }
            }
        }
        for k in 0..=i {
            v[k * n + i + 1] = 0.0;
        }
    }
    for j in 0..n {
        d[j] = v[(n - 1) * n + j];
        v[(n - 1) * n + j] = 0.0;
    }
    v[(n - 1) * n + n - 1] = 1.0;
    e[0] = 0.0;
}

/// The implicit QL method on the tridiagonal (`d`, `e`), rotating the rows of `w` (the
/// transposed transformation) into eigenvectors.
fn diagonalize(w: &mut [f64], d: &mut [f64], e: &mut [f64], n: usize) -> Result<(), String> {
    for i in 1..n {
        e[i - 1] = e[i];
    }
    e[n - 1] = 0.0;
    let mut f = 0.0;
    let mut tst1: f64 = 0.0;
    let eps = f64::EPSILON;
    for l in 0..n {
        tst1 = tst1.max(d[l].abs() + e[l].abs());
        let mut m = l;
        while m < n - 1 {
            if e[m].abs() <= eps * tst1 {
                break;
            }
            m += 1;
        }
        if m > l {
            let mut iterations = 0;
            loop {
                iterations += 1;
                if iterations > MAX_ITERATIONS {
                    return Err(format!(
                        "the eigenvalue solver did not converge for eigenvalue {l}"
                    ));
                }
                // The implicit shift.
                let mut g = d[l];
                let mut p = (d[l + 1] - g) / (2.0 * e[l]);
                let mut r = p.hypot(1.0);
                if p < 0.0 {
                    r = -r;
                }
                d[l] = e[l] / (p + r);
                d[l + 1] = e[l] * (p + r);
                let dl1 = d[l + 1];
                let mut h = g - d[l];
                for di in d.iter_mut().take(n).skip(l + 2) {
                    *di -= h;
                }
                f += h;
                // The implicit QL transformation.
                p = d[m];
                let mut c = 1.0;
                let mut c2 = c;
                let mut c3 = c;
                let el1 = e[l + 1];
                let mut s = 0.0;
                let mut s2 = 0.0;
                for i in (l..m).rev() {
                    c3 = c2;
                    c2 = c;
                    s2 = s;
                    g = c * e[i];
                    h = c * p;
                    r = p.hypot(e[i]);
                    e[i + 1] = s * r;
                    s = e[i] / r;
                    c = p / r;
                    p = c * d[i] - s * g;
                    d[i + 1] = h + s * (c * g + s * d[i]);
                    let (low, high) = w.split_at_mut((i + 1) * n);
                    let row_i = &mut low[i * n..];
                    let row_next = &mut high[..n];
                    for (a, b) in row_i.iter_mut().zip(row_next.iter_mut()) {
                        let t = *b;
                        *b = s * *a + c * t;
                        *a = c * *a - s * t;
                    }
                }
                p = -s * s2 * c3 * el1 * e[l] / dl1;
                e[l] = s * p;
                d[l] = c * p;
                if e[l].abs() <= eps * tst1 {
                    break;
                }
            }
        }
        d[l] += f;
        e[l] = 0.0;
    }
    if d.iter().any(|x| !x.is_finite()) {
        return Err("the eigenvalue solver produced a value that is not finite".into());
    }
    Ok(())
}

/// Eigenvalues ascending, their rows of `w` with them.
fn sort(w: &mut [f64], d: &mut [f64], n: usize) {
    for i in 0..n.saturating_sub(1) {
        let mut k = i;
        let mut p = d[i];
        for (j, dj) in d.iter().enumerate().skip(i + 1) {
            if *dj < p {
                k = j;
                p = *dj;
            }
        }
        if k != i {
            d[k] = d[i];
            d[i] = p;
            let (low, high) = w.split_at_mut(k * n);
            low[i * n..(i + 1) * n].swap_with_slice(&mut high[..n]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_pairs(a: &[f64], eigen: &Eigen, tolerance: f64) {
        let n = eigen.n;
        for k in 0..n {
            let u = eigen.vector(k);
            for r in 0..n {
                let au: f64 = (0..n).map(|c| a[r * n + c] * u[c]).sum();
                assert!(
                    (au - eigen.values[k] * u[r]).abs() < tolerance,
                    "A u = λ u fails for pair {k}"
                );
            }
            for j in 0..n {
                let dot: f64 = u.iter().zip(eigen.vector(j)).map(|(x, y)| x * y).sum();
                let want = if j == k { 1.0 } else { 0.0 };
                assert!((dot - want).abs() < tolerance, "vectors {k} and {j}");
            }
        }
        assert!(eigen.values.windows(2).all(|p| p[0] <= p[1]), "ascending");
    }

    #[test]
    fn the_second_difference_matrix_has_its_known_spectrum() {
        // tridiag(-1, 2, -1) of order n: 2 − 2 cos(kπ/(n + 1)).
        let n = 7;
        let mut a = vec![0.0; n * n];
        for i in 0..n {
            a[i * n + i] = 2.0;
            if i + 1 < n {
                a[i * n + i + 1] = -1.0;
                a[(i + 1) * n + i] = -1.0;
            }
        }
        let eigen = symmetric(&a, n).expect("solved");
        for (k, value) in eigen.values.iter().enumerate() {
            let want = 2.0 - 2.0 * ((k + 1) as f64 * std::f64::consts::PI / (n + 1) as f64).cos();
            assert!(
                (value - want).abs() < 1e-12,
                "eigenvalue {k}: {value} vs {want}"
            );
        }
        check_pairs(&a, &eigen, 1e-12);
    }

    #[test]
    fn a_dense_matrix_is_diagonalized_to_rounding() {
        // A deterministic dense symmetric matrix with distinct and repeated structure.
        let n = 24;
        let mut a = vec![0.0; n * n];
        let mut x: u64 = 0x2545_F491_4F6C_DD1D;
        for i in 0..n {
            for j in i..n {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let v = (x >> 11) as f64 / (1u64 << 53) as f64 - 0.5;
                a[i * n + j] = v;
                a[j * n + i] = v;
            }
        }
        let eigen = symmetric(&a, n).expect("solved");
        check_pairs(&a, &eigen, 1e-10);
        let trace: f64 = (0..n).map(|i| a[i * n + i]).sum();
        let sum: f64 = eigen.values.iter().sum();
        assert!((trace - sum).abs() < 1e-10);
    }

    #[test]
    fn small_and_degenerate_orders() {
        let one = symmetric(&[3.0], 1).expect("order 1");
        assert_eq!(one.values, vec![3.0]);
        assert_eq!(one.vectors, vec![1.0]);
        let two = symmetric(&[2.0, 1.0, 1.0, 2.0], 2).expect("order 2");
        assert!((two.values[0] - 1.0).abs() < 1e-14 && (two.values[1] - 3.0).abs() < 1e-14);
        let zero = symmetric(&[0.0; 9], 3).expect("the zero matrix");
        assert_eq!(zero.values, vec![0.0; 3]);
        check_pairs(&[0.0; 9], &zero, 1e-14);
        assert!(symmetric(&[1.0, 2.0], 2).is_err());
        assert!(symmetric(&[f64::NAN], 1).is_err());
    }
}
