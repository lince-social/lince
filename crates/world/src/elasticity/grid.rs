//! Structured node numbering for the bounded prismatic part. The reference
//! mesh has published axes. Brick-tier cells come from sampled M7 occupancy.
use super::element::Element;
use crate::{
    field::{DistanceField, Edit, Frame, Op, Shape},
    math::Vec3,
};
use nalgebra::{DMatrix, DVector};
pub(super) const SIZE: [f64; 3] = [0.16, 0.01, 0.01];
pub(super) struct Grid {
    pub n: [usize; 3],
    pub h: [f64; 3],
    pub cells: Vec<[usize; 8]>,
    pub element: Element,
    pub diag: Vec<f64>,
    pub free: Vec<bool>,
    pub field_bytes: usize,
}
impl Grid {
    pub fn new(n: [usize; 3], e: f64, nu: f64, brick: bool) -> Result<Self, String> {
        Self::with_size(n, SIZE, e, nu, brick)
    }
    pub fn with_size(n: [usize; 3], size:[f64;3], e:f64, nu:f64, brick:bool) -> Result<Self,String> {
        if size.iter().any(|v|!v.is_finite() || *v <= 0.) {
            return Err("Every side of the selected solid must be positive".into());
        }
        if n.contains(&0) || n[0] > 128 || n[1] > 8 || n[2] > 8 {
            return Err("mesh dimensions exceed the admitted part".into());
        }
        let h = std::array::from_fn(|i| size[i] / n[i] as f64);
        let field = if brick {
            let mut f = DistanceField::new(Frame::default(), h[1] as f32 / 2.);
            let half = Vec3::new(
                size[0] as f32 / 2.,
                size[1] as f32 / 2.,
                size[2] as f32 / 2.,
            );
            f.apply(Edit {
                op: Op::Add,
                shape: Shape::Box { centre: half, half },
            });
            Some(f)
        } else {
            None
        };
        let element = Element::new(h, e, nu)?;
        let nodes = (n[0] + 1) * (n[1] + 1) * (n[2] + 1);
        let mut g = Self {
            n,
            h,
            cells: Vec::new(),
            element,
            diag: vec![0.; 3 * nodes],
            free: vec![true; 3 * nodes],
            field_bytes: field.as_ref().map_or(0, |f| f.budget().bytes),
        };
        for z in 0..n[2] {
            for y in 0..n[1] {
                for x in 0..n[0] {
                    if let Some(f) = &field {
                        let p = Vec3::new(
                            ((x as f64 + 0.5) * h[0]) as f32,
                            ((y as f64 + 0.5) * h[1]) as f32,
                            ((z as f64 + 0.5) * h[2]) as f32,
                        );
                        if f.distance(p) >= 0. {
                            continue;
                        }
                    }
                    let cell = std::array::from_fn(|i| {
                        g.node([x + (i & 1), y + ((i >> 1) & 1), z + ((i >> 2) & 1)])
                    });
                    for (a, &j) in cell.iter().enumerate() {
                        for d in 0..3 {
                            g.diag[3 * j + d] += g.element.k[(3 * a + d, 3 * a + d)];
                        }
                    }
                    g.cells.push(cell);
                }
            }
        }
        if g.cells.len() != n.iter().product::<usize>() {
            return Err("source geometry differs from supported aligned prism".into());
        }
        for z in 0..=n[2] {
            for y in 0..=n[1] {
                let j = g.node([0, y, z]);
                g.free[3 * j..3 * j + 3].fill(false);
            }
        }
        Ok(g)
    }
    pub fn node(&self, q: [usize; 3]) -> usize {
        q[0] + (self.n[0] + 1) * (q[1] + (self.n[1] + 1) * q[2])
    }
    pub fn apply(&self, x: &[f64]) -> Vec<f64> {
        let mut y = vec![0.; x.len()];
        for nodes in &self.cells {
            let u: [f64; 24] = std::array::from_fn(|i| x[3 * nodes[i / 3] + i % 3]);
            let mut out = [0.; 24];
            for (c, &uc) in u.iter().enumerate() {
                if uc != 0. {
                    for (r, k) in self.element.k.column(c).iter().enumerate() {
                        out[r] += k * uc;
                    }
                }
            }
            for (r, v) in out.into_iter().enumerate() {
                y[3 * nodes[r / 3] + r % 3] += v;
            }
        }
        y
    }
    pub fn project(&self, x: &mut [f64]) {
        for (i, p) in self.free.iter().enumerate() {
            if !p {
                x[i] = 0.;
            }
        }
    }
    pub fn factor(&self) -> Result<Factor, String> {
        self.factor_with(&[])
    }
    pub fn factor_with(&self,springs:&[f64]) -> Result<Factor,String>{
        let (index,a)=self.reduced(springs)?;
        let factor = a.cholesky().ok_or("singular support or material")?;
        Ok(Factor { index, factor })
    }
    pub fn reduced(&self,springs:&[f64])->Result<(Vec<usize>,DMatrix<f64>),String>{
        let f = &self.diag;
        if !springs.is_empty() && springs.len()!=f.len(){return Err("Spring layout differs from nodes".into())}
        let mut index = vec![usize::MAX; f.len()];
        let mut size = 0;
        for (i, &keep) in self.free.iter().enumerate() {
            if keep {
                index[i] = size;
                size += 1;
            }
        }
        if size > 1450 {
            return Err("reference dense allocation exceeds the admitted 1450 unknowns".into());
        }
        let mut a = DMatrix::zeros(size, size);
        for nodes in &self.cells {
            let dofs: [usize; 24] = std::array::from_fn(|j| index[3 * nodes[j / 3] + j % 3]);
            for (c, &col) in dofs.iter().enumerate() {
                if col == usize::MAX {
                    continue;
                }
                for (r, &row) in dofs.iter().enumerate() {
                    if row != usize::MAX {
                        a[(row, col)] += self.element.k[(r, c)];
                    }
                }
            }
        }
        for (&row,&k) in index.iter().zip(springs) {
            if row!=usize::MAX {a[(row,row)]+=k;}
        }
        Ok((index,a))
    }
    pub fn tip_load(&self, force: f64, axis: usize) -> Vec<f64> {
        let mut f = vec![0.; self.diag.len()];
        let [x, ny, nz] = self.n;
        let corner = force / (4 * ny * nz) as f64;
        for z in 0..nz {
            for y in 0..ny {
                for j in 0..4 {
                    let i = self.node([x, y + (j & 1), z + (j >> 1)]);
                    f[i * 3 + axis] += corner;
                }
            }
        }
        f
    }
}

pub(super) struct Factor {
    index: Vec<usize>,
    factor: nalgebra::linalg::Cholesky<f64, nalgebra::Dyn>,
}
impl Factor {
    pub fn solve(&self, f: &[f64]) -> Vec<f64> {
        let rhs = DVector::from_iterator(
            self.index.iter().filter(|&&i| i != usize::MAX).count(),
            f.iter()
                .zip(&self.index)
                .filter(|(_, i)| **i != usize::MAX)
                .map(|(v, _)| *v),
        );
        let u = self.factor.solve(&rhs);
        self.index
            .iter()
            .map(|&i| if i == usize::MAX { 0. } else { u[i] })
            .collect()
    }
}
