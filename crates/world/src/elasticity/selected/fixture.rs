//! Distributed spring bed, consistent pressure and body loads. A unilateral
//! seat is a checked no-slip hypothesis, never a tensile adhesive constraint.
use super::*;
use nalgebra::{Matrix3, SymmetricEigen, Vector3};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Fixture {
    /// Total stiffness in part axes. None is a rigid clamp.
    pub stiffness_n_mm: Option<[f64; 3]>,
    /// None allows bonded traction. A coefficient requests compression and stick.
    pub seated_friction: Option<f64>,
    pub gravity_m_s2: [f64; 3],
    /// The force is distributed over the face. An eccentric point is converted
    /// into an equivalent bending moment on the same traction face.
    pub point_mm: Option<[f64; 3]>,
    pub couple_nm: [f64; 3],
    pub modes: u8,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mode {
    pub frequency_hz: f64,
    /// Unit peak displacement, arbitrary amplitude.
    pub shape: Vec<[f64; 3]>,
    pub residual: f64,
}

pub(super) struct Loads {
    pub springs: Vec<f64>,
    pub force: Vec<f64>,
    pub mass: Vec<f64>,
}

impl Quality {
    pub fn node_mm(&self, i: usize) -> [f64; 3] {
        let [nx, ny, _] = self.grid.map(|n| n + 1);
        let pos = [i % nx, (i / nx) % ny, i / nx / ny];
        [0, 1, 2].map(|d| self.origin_mm[d] + pos[d] as f64 * self.pitch_mm[d])
    }
}

impl Fixture {
    pub fn check(&self) -> Result<(), String> {
        if self.modes > 12 {
            return Err("Request 0 to 12 natural modes".into());
        }
        if let Some(k) = self.stiffness_n_mm
            && k.iter().any(|v| !v.is_finite() || *v <= 0.)
        {
            return Err("Free motion · joint stiffness must be positive in all three axes".into());
        }
        if self
            .seated_friction
            .is_some_and(|mu| !mu.is_finite() || mu < 0.)
        {
            return Err("The friction coefficient must be finite and nonnegative".into());
        }
        if self
            .gravity_m_s2
            .into_iter()
            .chain(self.couple_nm)
            .chain(self.point_mm.into_iter().flatten())
            .any(|x| !x.is_finite())
        {
            return Err("Check gravity, moment and load location".into());
        }
        Ok(())
    }

    pub(super) fn assemble(
        &self,
        g: &mut Grid,
        q: &Quality,
        kg: f64,
        force_n: [f64; 3],
    ) -> Result<Loads, String> {
        self.check()?;
        if !kg.is_finite() || kg <= 0. {
            return Err("A positive mass is required for gravity and modes".into());
        }
        let mut springs = vec![0.; g.free.len()];
        g.free.fill(true);
        for (&j, &weight) in &q.support.weights {
            if let Some(stiffness) = self.stiffness_n_mm {
                for d in 0..3 {
                    springs[3 * j + d] = 1e3 * stiffness[d] * weight
                }
            } else {
                g.free[3 * j..3 * j + 3].fill(false);
            }
        }
        let mut mass = vec![0.; g.free.len() / 3];
        for cell in &g.cells {
            for &j in cell {
                mass[j] += kg / (8 * g.cells.len()) as f64;
            }
        }
        let mut force = Vec::with_capacity(g.free.len());
        for kg in &mass {
            force.extend(self.gravity_m_s2.map(|a| kg * a))
        }
        let of = |j| Vector3::from(q.node_mm(j)) * 1e-3;
        let centre = q
            .loaded
            .weights
            .iter()
            .fold(Vector3::zeros(), |c, (&j, &w)| c + of(j) * w);
        let mut moment = Vector3::from(self.couple_nm);
        let resultant = Vector3::from(force_n);
        if let Some(point) = self.point_mm {
            let offset = Vector3::from(point) * 1e-3 - centre;
            for i in 0..3 {
                let half = if q.loaded.normal[i] != 0. {
                    0.
                } else {
                    q.pitch_mm[i] * q.grid[i] as f64 * 0.0005
                };
                if offset[i].abs() > half + 1e-9 {
                    return Err(format!(
                        "Reaction location does not lie on {}",
                        q.loaded.reference
                    ));
                }
            }
            moment += offset.cross(&resultant);
        }
        // D is the second moment of the nodal weights. D b = M ensures the
        // sum of r × (b × r) equals the input couple with zero net force.
        let mut d = Matrix3::zeros();
        for (&j, &weight) in &q.loaded.weights {
            let r = of(j) - centre;
            d += (Matrix3::identity() * r.norm_squared() - r * r.transpose()) * weight;
        }
        let b = d
            .cholesky()
            .ok_or("The face cannot transmit this moment")?
            .solve(&moment);
        for (&j, &weight) in &q.loaded.weights {
            let nodal = (resultant + b.cross(&(of(j) - centre))) * weight;
            for i in 0..3 {
                force[3 * j + i] += nodal[i];
            }
        }
        Ok(Loads {
            springs,
            force,
            mass,
        })
    }

    pub(super) fn contact(
        &self,
        face: &Surface,
        reactions: &BTreeMap<usize, [f64; 3]>,
    ) -> Result<(), String> {
        let Some(mu) = self.seated_friction else {
            return Ok(());
        };
        let n = Vector3::from(face.normal);
        for (&j, &f) in reactions {
            let f = Vector3::from(f);
            let normal = -f.dot(&n);
            let shear = (f + normal * n).norm();
            if normal <= 1e-9 {
                return Err(format!(
                    "Seat may separate at node {j} · compressive force {normal:.6} N. Review the fastening"
                ));
            }
            if shear > mu * normal + 1e-9 {
                return Err(format!(
                    "Seat slips at node {j} · shear {shear:.6} N exceeds {:.6} N",
                    mu * normal
                ));
            }
        }
        Ok(())
    }
}

pub(super) fn modes(g: &Grid, loads: &Loads, count: u8) -> Result<Vec<Mode>, String> {
    if count == 0 {
        return Ok(Vec::new());
    }
    if g.free.len() > 300 {
        return Err("Modes require refinement 0 or 1 for the dense eigensolve".into());
    }
    let (index, mut k) = g.reduced(&loads.springs)?;
    let mut scale = vec![0.; k.nrows()];
    for (j, &row) in index.iter().enumerate() {
        if row != usize::MAX {
            scale[row] = 1. / loads.mass[j / 3].sqrt();
        }
    }
    for i in 0..k.nrows() {
        for j in 0..k.nrows() {
            k[(i, j)] *= scale[i] * scale[j]
        }
    }
    let eig = SymmetricEigen::try_new(k.clone(), 1e-14, 50_000)
        .ok_or("The vibration modes did not converge")?;
    let mut order = (0..scale.len()).collect::<Vec<_>>();
    order.sort_by(|&a, &b| eig.eigenvalues[a].total_cmp(&eig.eigenvalues[b]));
    let mut modes = Vec::new();
    for i in order.into_iter().take(count as usize) {
        let v = eig.eigenvectors.column(i);
        let lambda = eig.eigenvalues[i];
        if !lambda.is_finite() || lambda <= 0. {
            return Err("Free motion or a nonpositive eigenvalue".into());
        }
        let residual = (&k * v - v * lambda).norm() / lambda;
        if !residual.is_finite() || residual > 1e-5 {
            return Err(format!(
                "Mode residual {residual:.4e}. Review the stiffness contrast"
            ));
        }
        let mut shape = index
            .chunks_exact(3)
            .map(|r| {
                [0, 1, 2].map(|j| {
                    if r[j] == usize::MAX {
                        0.
                    } else {
                        scale[r[j]] * v[r[j]]
                    }
                })
            })
            .collect::<Vec<_>>();
        let peak = shape
            .iter()
            .flatten()
            .copied()
            .max_by(|a, b| a.abs().total_cmp(&b.abs()))
            .ok_or("Missing mode")?;
        if !peak.is_finite() || peak == 0. {
            return Err("Mode has no finite amplitude".into());
        }
        for v in shape.iter_mut().flatten() {
            *v /= peak;
        }
        modes.push(Mode {
            frequency_hz: lambda.sqrt() / std::f64::consts::TAU,
            shape,
            residual,
        })
    }
    Ok(modes)
}
