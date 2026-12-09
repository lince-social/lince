//! The one nonlinear least-squares core (Workspace D10.5, stage 034): assembly relations, the
//! inverse kinematics of articulated models and, later, sketches solve on it.
//!
//! - **Structure first.** [`pattern`] reads which variables each equation touches; [`matching`]
//!   matches equations to variables (augmenting paths) and [`overdetermined`] gives the
//!   over-determined block of the Dulmage–Mendelsohn decomposition: the equations reachable from
//!   an unmatched one by alternating paths. A structurally redundant set lies inside it.
//! - **Numeric rank second.** [`rank`] eliminates with partial pivoting on rows scaled to their
//!   largest entry; [`smallest_dependent`] finds the smallest groups of equations (a relation's
//!   equations form one group) whose rows are linearly dependent: the smallest conflicting set.
//! - **The solve.** [`solve`] is damped Gauss–Newton (Levenberg–Marquardt) with a central
//!   difference Jacobian ([`jacobian`]), box bounds clamped after each step (the limit clamping
//!   of D11.2), a bounded number of iterations and a residual tolerance.
//!
//! Everything is dense and small: a part's six coordinates, a chain's few joints.

use std::ops::Range;

/// A dense matrix, row by row.
#[derive(Clone, Debug, PartialEq)]
pub struct Matrix {
    rows: usize,
    cols: usize,
    data: Vec<f64>,
}

impl Matrix {
    /// A matrix of zeros.
    pub fn zeros(rows: usize, cols: usize) -> Matrix {
        Matrix {
            rows,
            cols,
            data: vec![0.0; rows.saturating_mul(cols)],
        }
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    fn index(&self, row: usize, col: usize) -> Option<usize> {
        (row < self.rows && col < self.cols).then(|| row * self.cols + col)
    }

    /// The entry at `row`, `col`; zero outside the matrix.
    pub fn get(&self, row: usize, col: usize) -> f64 {
        self.index(row, col)
            .and_then(|i| self.data.get(i))
            .copied()
            .unwrap_or(0.0)
    }

    /// Sets the entry at `row`, `col`; nothing outside the matrix.
    pub fn set(&mut self, row: usize, col: usize, value: f64) {
        if let Some(entry) = self.index(row, col).and_then(|i| self.data.get_mut(i)) {
            *entry = value;
        }
    }

    /// The matrix of the rows `rows`, in that order.
    pub fn select_rows(&self, rows: &[usize]) -> Matrix {
        let mut out = Matrix::zeros(rows.len(), self.cols);
        for (to, from) in rows.iter().enumerate() {
            for col in 0..self.cols {
                out.set(to, col, self.get(*from, col));
            }
        }
        out
    }
}

/// The tolerance of [`rank`] on rows scaled to their largest entry.
pub const RANK_TOLERANCE: f64 = 1e-7;
/// Entries of a Jacobian below this are structurally zero ([`pattern`]).
pub const PATTERN_TOLERANCE: f64 = 1e-9;
/// The most subsets [`smallest_dependent`] tries before it reduces instead.
pub const MAX_SUBSETS: usize = 4096;

/// The numeric rank of `m`: Gaussian elimination with partial pivoting, each row first scaled to
/// its largest entry, a pivot below `tolerance` counted as zero.
pub fn rank(m: &Matrix, tolerance: f64) -> usize {
    let mut a = m.clone();
    for row in 0..a.rows {
        let largest = (0..a.cols).map(|c| a.get(row, c).abs()).fold(0.0, f64::max);
        if largest > 0.0 && largest.is_finite() {
            for col in 0..a.cols {
                a.set(row, col, a.get(row, col) / largest);
            }
        }
    }
    let mut rank = 0usize;
    for col in 0..a.cols {
        if rank >= a.rows {
            break;
        }
        let (pivot, size) =
            (rank..a.rows)
                .map(|r| (r, a.get(r, col).abs()))
                .fold(
                    (rank, -1.0),
                    |best, next| if next.1 > best.1 { next } else { best },
                );
        if size.is_nan() || size <= tolerance {
            continue;
        }
        for c in 0..a.cols {
            let (x, y) = (a.get(rank, c), a.get(pivot, c));
            a.set(rank, c, y);
            a.set(pivot, c, x);
        }
        let p = a.get(rank, col);
        for r in rank + 1..a.rows {
            let factor = a.get(r, col) / p;
            if factor != 0.0 {
                for c in col..a.cols {
                    a.set(r, c, a.get(r, c) - factor * a.get(rank, c));
                }
            }
        }
        rank += 1;
    }
    rank
}

/// Solves the square system `a · x = b` by elimination with partial pivoting; `None` when `a` is
/// singular or the sizes do not agree.
pub fn solve_linear(a: &Matrix, b: &[f64]) -> Option<Vec<f64>> {
    let n = a.rows;
    if a.cols != n || b.len() != n {
        return None;
    }
    let mut m = a.clone();
    let mut x = b.to_vec();
    for col in 0..n {
        let (pivot, size) =
            (col..n)
                .map(|r| (r, m.get(r, col).abs()))
                .fold(
                    (col, -1.0),
                    |best, next| if next.1 > best.1 { next } else { best },
                );
        if !size.is_finite() || size <= 1e-300 {
            return None;
        }
        for c in 0..n {
            let (p, q) = (m.get(col, c), m.get(pivot, c));
            m.set(col, c, q);
            m.set(pivot, c, p);
        }
        x.swap(col, pivot);
        let p = m.get(col, col);
        for r in col + 1..n {
            let factor = m.get(r, col) / p;
            if factor != 0.0 {
                for c in col..n {
                    m.set(r, c, m.get(r, c) - factor * m.get(col, c));
                }
                let delta = factor * x.get(col).copied().unwrap_or(0.0);
                if let Some(v) = x.get_mut(r) {
                    *v -= delta;
                }
            }
        }
    }
    for row in (0..n).rev() {
        let mut sum = x.get(row).copied().unwrap_or(0.0);
        for c in row + 1..n {
            sum -= m.get(row, c) * x.get(c).copied().unwrap_or(0.0);
        }
        let v = sum / m.get(row, row);
        if !v.is_finite() {
            return None;
        }
        if let Some(slot) = x.get_mut(row) {
            *slot = v;
        }
    }
    Some(x)
}

/// A system of equations in some variables, each equation's residual zero when it holds.
pub trait Residuals {
    /// How many variables.
    fn variables(&self) -> usize;
    /// How many equations.
    fn equations(&self) -> usize;
    /// The residuals at `x` into `out` (as long as [`Residuals::equations`]).
    fn residuals(&self, x: &[f64], out: &mut [f64]);
}

/// The step of the central differences [`jacobian`] takes.
pub const DIFFERENCE: f64 = 1e-6;

/// The Jacobian of `p` at `x` by central differences of step `h`: one row per equation, one
/// column per variable.
pub fn jacobian(p: &impl Residuals, x: &[f64], h: f64) -> Matrix {
    let (m, n) = (p.equations(), p.variables());
    let mut j = Matrix::zeros(m, n);
    let mut plus = vec![0.0; m];
    let mut minus = vec![0.0; m];
    let mut at = x.to_vec();
    for col in 0..n {
        let Some(v) = at.get(col).copied() else {
            break;
        };
        if let Some(e) = at.get_mut(col) {
            *e = v + h;
        }
        p.residuals(&at, &mut plus);
        if let Some(e) = at.get_mut(col) {
            *e = v - h;
        }
        p.residuals(&at, &mut minus);
        if let Some(e) = at.get_mut(col) {
            *e = v;
        }
        for (row, (a, b)) in plus.iter().zip(&minus).enumerate() {
            j.set(row, col, (a - b) / (2.0 * h));
        }
    }
    j
}

/// How a solve is bounded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// The most iterations.
    pub iterations: usize,
    /// The largest residual accepted as a solution.
    pub tolerance: f64,
    /// The first damping.
    pub damping: f64,
}

impl Options {
    /// Sixty-four iterations to a residual of 10⁻¹⁰, damping 10⁻³.
    pub const DEFAULT: Options = Options {
        iterations: 64,
        tolerance: 1e-10,
        damping: 1e-3,
    };
}

impl Default for Options {
    fn default() -> Self {
        Options::DEFAULT
    }
}

/// What a solve reached.
#[derive(Clone, Debug, PartialEq)]
pub struct Solved {
    pub x: Vec<f64>,
    /// The largest residual at `x`.
    pub residual: f64,
    pub iterations: usize,
    /// The residual is within the tolerance.
    pub converged: bool,
}

fn largest(values: &[f64]) -> f64 {
    values
        .iter()
        .map(|v| {
            if v.is_finite() {
                v.abs()
            } else {
                f64::INFINITY
            }
        })
        .fold(0.0, f64::max)
}

fn squared(values: &[f64]) -> f64 {
    values.iter().map(|v| v * v).sum()
}

fn clamp(x: &mut [f64], bounds: &[(f64, f64)]) {
    for (v, (lower, upper)) in x.iter_mut().zip(bounds) {
        if lower <= upper {
            *v = v.clamp(*lower, *upper);
        }
    }
}

/// Damped Gauss–Newton from `x`: each step solves `(JᵀJ + λI) δ = −Jᵀr`, is clamped to `bounds`
/// (one `(lower, upper)` per variable; fewer leave the rest free) and is taken only when it
/// lowers the squared residual, else the damping grows tenfold.
pub fn solve(p: &impl Residuals, x: Vec<f64>, bounds: &[(f64, f64)], o: &Options) -> Solved {
    solve_traced(p, x, bounds, o, &mut |_| {})
}

/// [`solve`], handing `visit` the start and every accepted iterate: what a caller checks "on the
/// way" (stage 037's chains stay within their joint limits at every step).
pub fn solve_traced(
    p: &impl Residuals,
    x: Vec<f64>,
    bounds: &[(f64, f64)],
    o: &Options,
    visit: &mut dyn FnMut(&[f64]),
) -> Solved {
    let (m, n) = (p.equations(), p.variables());
    let mut x = x;
    x.resize(n, 0.0);
    clamp(&mut x, bounds);
    visit(&x);
    let mut r = vec![0.0; m];
    p.residuals(&x, &mut r);
    let mut cost = squared(&r);
    let mut lambda = o.damping.max(1e-12);
    let mut iterations = 0usize;
    while iterations < o.iterations && largest(&r) > o.tolerance {
        iterations += 1;
        let j = jacobian(p, &x, DIFFERENCE);
        let mut a = Matrix::zeros(n, n);
        let mut g = vec![0.0; n];
        for (row, residual) in r.iter().enumerate() {
            for c in 0..n {
                let jc = j.get(row, c);
                if let Some(gc) = g.get_mut(c) {
                    *gc -= jc * residual;
                }
                for d in 0..n {
                    a.set(c, d, a.get(c, d) + jc * j.get(row, d));
                }
            }
        }
        for c in 0..n {
            a.set(c, c, a.get(c, c) + lambda);
        }
        let Some(step) = solve_linear(&a, &g) else {
            lambda *= 10.0;
            if lambda > 1e12 {
                break;
            }
            continue;
        };
        let mut next: Vec<f64> = x.iter().zip(&step).map(|(v, d)| v + d).collect();
        clamp(&mut next, bounds);
        let mut rn = vec![0.0; m];
        p.residuals(&next, &mut rn);
        let next_cost = squared(&rn);
        if next_cost.is_finite() && next_cost < cost {
            let moved = largest(&x.iter().zip(&next).map(|(a, b)| a - b).collect::<Vec<_>>());
            x = next;
            visit(&x);
            r = rn;
            cost = next_cost;
            lambda = (lambda / 10.0).max(1e-12);
            if moved < 1e-15 {
                break;
            }
        } else {
            lambda *= 10.0;
            if lambda > 1e12 {
                break;
            }
        }
    }
    let residual = largest(&r);
    Solved {
        x,
        residual,
        iterations,
        converged: residual <= o.tolerance,
    }
}

/// Which variables each equation touches: the entries of `j` above `tolerance`.
pub fn pattern(j: &Matrix, tolerance: f64) -> Vec<Vec<usize>> {
    (0..j.rows())
        .map(|row| {
            (0..j.cols())
                .filter(|col| j.get(row, *col).abs() > tolerance)
                .collect()
        })
        .collect()
}

fn augment(
    pattern: &[Vec<usize>],
    equation: usize,
    seen: &mut [bool],
    owner: &mut [Option<usize>],
) -> bool {
    let Some(vars) = pattern.get(equation) else {
        return false;
    };
    for v in vars {
        match seen.get(*v) {
            Some(false) => {}
            _ => continue,
        }
        if let Some(s) = seen.get_mut(*v) {
            *s = true;
        }
        let free = match owner.get(*v).copied().flatten() {
            None => true,
            Some(other) => augment(pattern, other, seen, owner),
        };
        if free {
            if let Some(o) = owner.get_mut(*v) {
                *o = Some(equation);
            }
            return true;
        }
    }
    false
}

/// A maximum matching of equations to `variables` (augmenting paths): for each equation, the
/// variable matched to it.
pub fn matching(pattern: &[Vec<usize>], variables: usize) -> Vec<Option<usize>> {
    let mut owner: Vec<Option<usize>> = vec![None; variables];
    for equation in 0..pattern.len() {
        let mut seen = vec![false; variables];
        augment(pattern, equation, &mut seen, &mut owner);
    }
    let mut matched = vec![None; pattern.len()];
    for (v, e) in owner.iter().enumerate() {
        if let Some(slot) = e.and_then(|e| matched.get_mut(e)) {
            *slot = Some(v);
        }
    }
    matched
}

/// The equations of the over-determined block of the Dulmage–Mendelsohn decomposition: every
/// equation reachable from an unmatched one through a variable it touches and the equation that
/// variable is matched to. Empty when every equation is matched.
pub fn overdetermined(pattern: &[Vec<usize>], variables: usize) -> Vec<bool> {
    let matched = matching(pattern, variables);
    let mut owner: Vec<Option<usize>> = vec![None; variables];
    for (e, v) in matched.iter().enumerate() {
        if let Some(slot) = v.and_then(|v| owner.get_mut(v)) {
            *slot = Some(e);
        }
    }
    let mut reached = vec![false; pattern.len()];
    let mut queue: Vec<usize> = matched
        .iter()
        .enumerate()
        .filter(|(_, v)| v.is_none())
        .map(|(e, _)| e)
        .collect();
    for e in &queue {
        if let Some(r) = reached.get_mut(*e) {
            *r = true;
        }
    }
    while let Some(e) = queue.pop() {
        for v in pattern.get(e).into_iter().flatten() {
            if let Some(next) = owner.get(*v).copied().flatten()
                && let Some(r) = reached.get_mut(next)
                && !*r
            {
                *r = true;
                queue.push(next);
            }
        }
    }
    reached
}

fn rows_of(groups: &[Range<usize>], chosen: &[usize]) -> Vec<usize> {
    chosen
        .iter()
        .filter_map(|g| groups.get(*g))
        .flat_map(|r| r.clone())
        .collect()
}

/// Whether the rows of the groups `chosen` are linearly dependent.
pub fn dependent(j: &Matrix, groups: &[Range<usize>], chosen: &[usize], tolerance: f64) -> bool {
    let rows = rows_of(groups, chosen);
    !rows.is_empty() && rank(&j.select_rows(&rows), tolerance) < rows.len()
}

/// How many of the rows of the groups `chosen` are redundant: their count less their rank.
pub fn excess(j: &Matrix, groups: &[Range<usize>], chosen: &[usize], tolerance: f64) -> usize {
    let rows = rows_of(groups, chosen);
    rows.len()
        .saturating_sub(rank(&j.select_rows(&rows), tolerance))
}

/// The smallest set of the groups `candidates` whose rows of `j` are linearly dependent; of sets
/// of one size, the first that holds `focus`, else the first. Sets are tried by size up to
/// [`MAX_SUBSETS`] of them; past that the candidates are reduced one by one (each dropped while
/// the rest stay dependent), which gives a set none of whose groups can be dropped. `None` when
/// the candidates' rows are independent.
pub fn smallest_dependent(
    j: &Matrix,
    groups: &[Range<usize>],
    candidates: &[usize],
    focus: Option<usize>,
    tolerance: f64,
) -> Option<Vec<usize>> {
    if !dependent(j, groups, candidates, tolerance) {
        return None;
    }
    let n = candidates.len();
    let mut tried = 0usize;
    for size in 1..=n {
        let mut index: Vec<usize> = (0..size).collect();
        let mut first: Option<Vec<usize>> = None;
        loop {
            tried = tried.saturating_add(1);
            if tried > MAX_SUBSETS {
                return Some(reduce(j, groups, candidates, tolerance));
            }
            let chosen: Vec<usize> = index
                .iter()
                .filter_map(|i| candidates.get(*i).copied())
                .collect();
            if dependent(j, groups, &chosen, tolerance) {
                if focus.is_none_or(|f| chosen.contains(&f)) {
                    return Some(chosen);
                }
                if first.is_none() {
                    first = Some(chosen);
                }
            }
            // The next combination of `size` of `n`, in lexicographic order.
            let Some(at) = (0..size)
                .rev()
                .find(|&i| index.get(i).copied() < Some(n - size + i))
            else {
                break;
            };
            if let Some(v) = index.get_mut(at) {
                *v += 1;
            }
            let base = index.get(at).copied().unwrap_or(0);
            for (k, v) in index.iter_mut().enumerate().skip(at + 1) {
                *v = base + (k - at);
            }
        }
        if first.is_some() {
            return first;
        }
    }
    Some(reduce(j, groups, candidates, tolerance))
}

/// Drops each candidate in turn while the rest stay dependent.
fn reduce(j: &Matrix, groups: &[Range<usize>], candidates: &[usize], tolerance: f64) -> Vec<usize> {
    let mut kept = candidates.to_vec();
    let mut i = 0usize;
    while i < kept.len() {
        let mut without = kept.clone();
        without.remove(i);
        if dependent(j, groups, &without, tolerance) {
            kept = without;
        } else {
            i += 1;
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matrix(rows: &[&[f64]]) -> Matrix {
        let cols = rows.first().map_or(0, |r| r.len());
        let mut m = Matrix::zeros(rows.len(), cols);
        for (r, row) in rows.iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                m.set(r, c, *v);
            }
        }
        m
    }

    #[test]
    fn rank_counts_independent_rows() {
        assert_eq!(
            rank(&matrix(&[&[1.0, 0.0], &[0.0, 1.0]]), RANK_TOLERANCE),
            2
        );
        assert_eq!(
            rank(&matrix(&[&[1.0, 2.0], &[2.0, 4.0]]), RANK_TOLERANCE),
            1
        );
        assert_eq!(
            rank(
                &matrix(&[&[1.0, 0.0, 0.0], &[0.0, 1.0, 0.0], &[1.0, 1.0, 0.0]]),
                RANK_TOLERANCE
            ),
            2
        );
        assert_eq!(rank(&Matrix::zeros(3, 2), RANK_TOLERANCE), 0);
    }

    #[test]
    fn a_square_system_solves_and_a_singular_one_does_not() {
        let a = matrix(&[&[2.0, 1.0], &[1.0, 3.0]]);
        let x = solve_linear(&a, &[3.0, 5.0]).expect("solves");
        assert!((x[0] - 0.8).abs() < 1e-12 && (x[1] - 1.4).abs() < 1e-12);
        assert_eq!(
            solve_linear(&matrix(&[&[1.0, 2.0], &[2.0, 4.0]]), &[1.0, 2.0]),
            None
        );
    }

    struct Circle;

    impl Residuals for Circle {
        fn variables(&self) -> usize {
            2
        }
        fn equations(&self) -> usize {
            2
        }
        fn residuals(&self, x: &[f64], out: &mut [f64]) {
            out[0] = x[0] * x[0] + x[1] * x[1] - 1.0;
            out[1] = x[0] - x[1];
        }
    }

    #[test]
    fn gauss_newton_reaches_a_root_and_bounds_clamp_it() {
        let s = solve(&Circle, vec![2.0, 0.5], &[], &Options::DEFAULT);
        assert!(s.converged, "{s:?}");
        let half = std::f64::consts::FRAC_1_SQRT_2;
        assert!((s.x[0] - half).abs() < 1e-9 && (s.x[1] - half).abs() < 1e-9);
        // Bounded below the root: the solve stops at the bound, unconverged.
        let s = solve(
            &Circle,
            vec![0.1, 0.1],
            &[(0.0, 0.5), (0.0, 0.5)],
            &Options::DEFAULT,
        );
        assert!(!s.converged);
        assert!(s.x.iter().all(|v| *v <= 0.5));
    }

    #[test]
    fn the_overdetermined_block_holds_the_redundant_equations() {
        // e0, e1 on x; e2 on y: e0 and e1 compete for x.
        let p = vec![vec![0], vec![0], vec![1]];
        let over = overdetermined(&p, 2);
        assert_eq!(over, vec![true, true, false]);
        assert!(overdetermined(&[vec![0], vec![1]], 2).iter().all(|o| !o));
        assert_eq!(matching(&[vec![0, 1], vec![0]], 2), vec![Some(1), Some(0)]);
    }

    #[test]
    fn the_smallest_dependent_set_prefers_the_focus() {
        // Groups: a = {x}, b = {y}, c = {z}, d = {x, y} as two rows.
        let j = matrix(&[
            &[1.0, 0.0, 0.0],
            &[0.0, 1.0, 0.0],
            &[0.0, 0.0, 1.0],
            &[1.0, 0.0, 0.0],
            &[0.0, 1.0, 0.0],
        ]);
        let groups = vec![0..1, 1..2, 2..3, 3..5];
        let all = [0, 1, 2, 3];
        assert_eq!(
            smallest_dependent(&j, &groups, &all, Some(3), RANK_TOLERANCE),
            Some(vec![0, 3])
        );
        assert_eq!(
            smallest_dependent(&j, &groups, &[0, 1, 2], None, RANK_TOLERANCE),
            None
        );
        assert_eq!(excess(&j, &groups, &all, RANK_TOLERANCE), 2);
        assert_eq!(reduce(&j, &groups, &all, RANK_TOLERANCE), vec![1, 3]);
    }
}
