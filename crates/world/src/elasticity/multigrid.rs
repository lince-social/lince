//! Additive geometric multigrid preconditioning. Transpose restriction and
//! trilinear prolongation keep the preconditioner symmetric for CG.
use super::grid::{Factor, Grid};
fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}
pub(super) struct Hierarchy {
    grids: Vec<Grid>,
    coarse: Factor,
}
impl Hierarchy {
    pub fn new(first: Grid, e: f64, nu: f64) -> Result<Self, String> {
        let mut grids = vec![first];
        while grids.last().unwrap().n.iter().all(|v| v % 2 == 0) {
            let n = grids.last().unwrap().n.map(|v| v / 2);
            grids.push(Grid::new(n, e, nu, false)?);
        }
        let coarse = grids.last().unwrap().factor()?;
        Ok(Self { grids, coarse })
    }
    pub fn fine(&self) -> &Grid {
        &self.grids[0]
    }
    pub fn bytes(&self) -> usize {
        self.grids
            .iter()
            .map(|g| g.diag.len() * 8 * 10 + g.cells.len() * 8 * 8 + 24 * 24 * 8 + g.field_bytes)
            .sum::<usize>()
            + self.grids.last().unwrap().diag.len().pow(2) * 8
    }
    fn precondition(&self, level: usize, r: &[f64]) -> Vec<f64> {
        let g = &self.grids[level];
        if level + 1 == self.grids.len() {
            return self.coarse.solve(r);
        }
        let coarse = &self.grids[level + 1];
        let mut cr = vec![0.; coarse.diag.len()];
        prolongation(g, coarse, |i, j, w| {
            for d in 0..3 {
                cr[3 * j + d] += w * r[3 * i + d];
            }
        });
        coarse.project(&mut cr);
        let cz = self.precondition(level + 1, &cr);
        let mut z: Vec<f64> = r.iter().zip(&g.diag).map(|(v, d)| 0.6 * v / d).collect();
        prolongation(g, coarse, |i, j, w| {
            for d in 0..3 {
                z[3 * i + d] += w * cz[3 * j + d];
            }
        });
        g.project(&mut z);
        z
    }
    pub fn solve(&self, load: &[f64]) -> Result<(Vec<f64>, usize), String> {
        let g = self.fine();
        let mut r = load.to_vec();
        g.project(&mut r);
        let norm = dot(&r, &r).sqrt();
        if norm == 0. {
            return Err("zero applied load".into());
        }
        let mut u = vec![0.; r.len()];
        let mut z = self.precondition(0, &r);
        let mut p = z.clone();
        let mut rz = dot(&r, &z);
        for it in 1..=2500 {
            let mut kp = g.apply(&p);
            g.project(&mut kp);
            let curvature = dot(&p, &kp);
            if curvature <= 0. || !curvature.is_finite() {
                return Err("non-positive elastic search direction".into());
            }
            let alpha = rz / curvature;
            for i in 0..r.len() {
                u[i] += alpha * p[i];
                r[i] -= alpha * kp[i];
            }
            if dot(&r, &r).sqrt() < 1e-9 * norm {
                return Ok((u, it));
            }
            z = self.precondition(0, &r);
            let next = dot(&r, &z);
            let beta = next / rz;
            for i in 0..p.len() {
                p[i] = z[i] + beta * p[i];
            }
            rz = next;
        }
        Err("elastic PCG did not converge within its iteration budget".into())
    }
}
fn prolongation(g: &Grid, c: &Grid, mut visit: impl FnMut(usize, usize, f64)) {
    for z in 0..=g.n[2] {
        for y in 0..=g.n[1] {
            for x in 0..=g.n[0] {
                let fine = g.node([x, y, z]);
                let q = [x, y, z];
                let base = q.map(|v| v / 2);
                for dz in 0..=z % 2 {
                    for dy in 0..=y % 2 {
                        for dx in 0..=x % 2 {
                            let j = c.node([base[0] + dx, base[1] + dy, base[2] + dz]);
                            let copies = (1 + x % 2) * (1 + y % 2) * (1 + z % 2);
                            visit(fine, j, 1. / copies as f64);
                        }
                    }
                }
            }
        }
    }
}
