//! Rectangular eight-node brick with nine incompatible gradient modes. They
//! integrate to zero against uniform strain and are eliminated element-locally.
//! Component order is xx, yy, zz, xy, yz, xz with engineering shear strains.
use nalgebra::{DMatrix, DVector};
pub(super) struct Element {
    pub k: DMatrix<f64>,
    stress: DMatrix<f64>,
}
fn derivatives(h: [f64; 3], q: [f64; 3]) -> DMatrix<f64> {
    let mut b = DMatrix::zeros(6, 33);
    for n in 0..8 {
        let sign: [f64; 3] = std::array::from_fn(|i| if n & (1 << i) == 0 { -1. } else { 1. });
        let g = std::array::from_fn(|i| {
            let j = (i + 1) % 3;
            let k = (i + 2) % 3;
            sign[i] * (1. + sign[j] * q[j]) * (1. + sign[k] * q[k]) / (4. * h[i])
        });
        for d in 0..3 {
            column(&mut b, 3 * n + d, d, g);
        }
    }
    for axis in 0..3 {
        let mut grad = [0.; 3];
        grad[axis] = -4. * q[axis] / h[axis];
        for d in 0..3 {
            column(&mut b, 24 + 3 * axis + d, d, grad);
        }
    }
    b
}
fn column(b: &mut DMatrix<f64>, j: usize, d: usize, g: [f64; 3]) {
    b[(d, j)] = g[d];
    for (row, (a, c)) in [(0, 1), (1, 2), (0, 2)].into_iter().enumerate() {
        if d == a {
            b[(row + 3, j)] = g[c];
        } else if d == c {
            b[(row + 3, j)] = g[a];
        }
    }
}
impl Element {
    pub fn new(h: [f64; 3], e: f64, nu: f64) -> Result<Self, String> {
        let mu = e / (2. * (1. + nu));
        let lambda = e * nu / ((1. + nu) * (1. - 2. * nu));
        let mut c = DMatrix::zeros(6, 6);
        for i in 0..3 {
            for j in 0..3 {
                c[(i, j)] = lambda;
            }
            c[(i, i)] += 2. * mu;
            c[(i + 3, i + 3)] = mu;
        }
        let mut full = DMatrix::zeros(33, 33);
        let a = 1. / 3f64.sqrt();
        for x in [-a, a] {
            for y in [-a, a] {
                for z in [-a, a] {
                    let b = derivatives(h, [x, y, z]);
                    full += b.transpose() * &c * b * (h.iter().product::<f64>() / 8.);
                }
            }
        }
        let kaa = full.view((24, 24), (9, 9)).into_owned();
        let kau = full.view((24, 0), (9, 24)).into_owned();
        let recovery = kaa
            .cholesky()
            .ok_or("singular enhanced strain modes")?
            .solve(&kau);
        let k = full.view((0, 0), (24, 24)).into_owned() - kau.transpose() * &recovery;
        let bc = derivatives(h, [0.; 3]);
        let stress = c * (bc.columns(0, 24).into_owned() - bc.columns(24, 9) * recovery);
        Ok(Self { k, stress })
    }
    pub fn stress(&self, disp: &[f64; 24]) -> [f64; 6] {
        let s = &self.stress * DVector::from_column_slice(disp);
        std::array::from_fn(|i| s[i])
    }
}
