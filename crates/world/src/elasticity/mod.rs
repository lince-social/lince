//! B12 small-strain isotropic static elasticity on an aligned prismatic part.
//! Retain the source face/material identities, tensor units and mesh indices at
//! every result. Linear work/energy and support reactions are independently observable.
mod element;
mod grid;
mod multigrid;
/// The mount study of Ailuros 07 over the part's own named regions, behind a bounded job. The
/// pinned fixture below stays the control.
pub mod study;
/// Selected solid studies on the same incompatible-mode bricks as the controls.
pub mod selected;
use grid::{Grid, SIZE};
use multigrid::Hierarchy;
use serde::{Deserialize, Serialize};
use std::time::Instant;
pub const PINNED: &[u8] = include_bytes!("mesh-v1.json");
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tier {
    Bricks,
    Reference,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Case {
    AxialPatch,
    Cantilever,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setup {
    pub revision: u64,
    pub source: String,
    pub support: String,
    pub loaded_face: String,
    pub material_region: String,
    pub young_pa: f64,
    pub poisson: f64,
    pub load_n: f64,
    pub case: Case,
    pub tier: Tier,
    pub fine: bool,
}
impl Default for Setup {
    fn default() -> Self {
        Self {
            revision: 1,
            source: "B12-rectangular-part".into(),
            support: "root-x0".into(),
            loaded_face: "tip-xL".into(),
            material_region: "solid".into(),
            young_pa: 70e9,
            poisson: 0.,
            load_n: 0.1,
            case: Case::Cantilever,
            tier: Tier::Bricks,
            fine: false,
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mesh {
    source: String,
    revision: u64,
    solver: String,
    length_m: [f64; 3],
    coarse: [usize; 3],
    fine: [usize; 3],
    node_order: String,
    fixed_face: String,
    traction_face: String,
    material_region: String,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Solved {
    pub setup: Setup,
    pub solver: String,
    pub mesh: [usize; 3],
    pub free_dofs: usize,
    pub iterations: usize,
    pub workspace_bytes: usize,
    pub elapsed_us: u64,
    pub tip_m: f64,
    pub reference_m: f64,
    pub error: f64,
    pub stress_pa: f64,
    pub stress_reference_pa: f64,
    pub stress_error: f64,
    pub reaction_n: f64,
    pub residual: f64,
    pub energy_j: f64,
    pub displacement_m: Vec<[f64; 3]>,
    pub cell_stress_pa: Vec<[f64; 6]>,
}
impl Solved {
    /// Timoshenko estimate for the rectangular cantilever with an end force.
    /// The original bending-only reference remains the acceptance check.
    pub fn shear_inclusive_tip_m(&self) -> Option<f64> {
        if self.setup.case != Case::Cantilever {
            return None;
        }
        let [length, width, height] = SIZE;
        let shear_modulus = self.setup.young_pa / (2. * (1. + self.setup.poisson));
        let effective_area = (5. / 6.) * width * height;
        Some(self.reference_m + self.setup.load_n * length / (shear_modulus * effective_area))
    }

    pub fn passed(&self) -> bool {
        self.error <= 0.01
            && self.stress_error <= 0.01
            && self.residual < 1e-6
            && (self.reaction_n + self.setup.load_n).abs() <= self.setup.load_n.abs() * 1e-6
    }
    /// Nodes and cell centroids are in the source frame. x is the fastest index.
    pub fn coordinate_m(&self, id: usize, cell: bool) -> Option<[f64; 3]> {
        let n = self.mesh.map(|v| if cell { v } else { v + 1 });
        if id >= n.iter().product::<usize>() {
            return None;
        }
        let xyz = [id % n[0], (id / n[0]) % n[1], id / n[0] / n[1]];
        Some(std::array::from_fn(|i| {
            (xyz[i] as f64 + if cell { 0.5 } else { 0. }) * SIZE[i] / self.mesh[i] as f64
        }))
    }
}
pub fn solve(s: Setup) -> Result<Solved, String> {
    let clock = Instant::now();
    let m: Mesh = serde_json::from_slice(PINNED).map_err(|e| e.to_string())?;
    if s.revision != m.revision || s.source != m.source {
        return Err("Stale part revision".into());
    }
    if s.support != m.fixed_face {
        return Err("Underconstrained part · clamp root-x0".into());
    }
    if s.loaded_face != m.traction_face || s.material_region != m.material_region {
        return Err("Unmapped load face or material region".into());
    }
    if m.solver != "hex8-incompatible-9/1" || m.node_order != "x-fastest" || m.length_m != SIZE {
        return Err("Unsupported pinned mesh".into());
    }
    if !(1e6..=1e12).contains(&s.young_pa)
        || !(0.0..=0.45).contains(&s.poisson)
        || !s.load_n.is_finite()
        || s.load_n == 0.
    {
        return Err("Unsupported linear material or load".into());
    }
    let [l, b, h] = SIZE;
    let area = b * h;
    let inertia = b * h.powi(3) / 12.;
    let axis = if s.case == Case::AxialPatch { 0 } else { 2 };
    let reference = if axis == 0 {
        s.load_n * l / (area * s.young_pa)
    } else {
        s.load_n * l.powi(3) / (3. * s.young_pa * inertia)
    };
    if reference.abs() > l / 100. {
        return Err("Load exceeds the small-displacement verification envelope".into());
    }
    let n = match s.tier {
        Tier::Reference => {
            if s.fine {
                m.fine
            } else {
                m.coarse
            }
        }
        Tier::Bricks => {
            if s.fine {
                [64, 4, 4]
            } else {
                [32, 2, 2]
            }
        }
    };
    let g = Grid::new(n, s.young_pa, s.poisson, s.tier == Tier::Bricks)?;
    let f = g.tip_load(s.load_n, axis);
    let free_dofs = g.free.iter().filter(|&&v| v).count();
    // Keep exactly one owner of the element grid in both dispatch paths.
    enum Owner {
        Direct(Grid),
        Pcg(Hierarchy),
    }
    let owner = match s.tier {
        Tier::Bricks => Owner::Pcg(Hierarchy::new(g, s.young_pa, s.poisson)?),
        Tier::Reference => Owner::Direct(g),
    };
    let (g, u, it, bytes) = match &owner {
        Owner::Pcg(levels) => {
            let (u, it) = levels.solve(&f)?;
            (levels.fine(), u, it, levels.bytes())
        }
        Owner::Direct(grid) => {
            let u = grid.factor()?.solve(&f);
            (
                grid,
                u,
                1,
                free_dofs * free_dofs * 8
                    + grid.cells.len() * 8 * 8
                    + grid.diag.len() * 8 * 7
                    + 24 * 24 * 8,
            )
        }
    };
    let internal = g.apply(&u);
    let mut rr = 0.;
    let mut ff = 0.;
    let mut reaction = 0.;
    for j in 0..u.len() {
        if g.free[j] {
            rr += (internal[j] - f[j]).powi(2);
            ff += f[j] * f[j];
        } else if j % 3 == axis {
            reaction += internal[j] - f[j];
        }
    }
    let residual = (rr / ff).sqrt();
    let energy = 0.5 * u.iter().zip(&f).map(|(a, b)| a * b).sum::<f64>();
    // Consistent surface interpolation: the displacement is averaged with the very
    // same tip face shape functions that carried the traction.
    let tip = 2. * energy / s.load_n;
    let displacement_m = u.chunks_exact(3).map(|p| [p[0], p[1], p[2]]).collect();
    let cell_stress_pa: Vec<_> = g
        .cells
        .iter()
        .map(|nodes| {
            g.element
                .stress(&std::array::from_fn(|i| u[3 * nodes[i / 3] + i % 3]))
        })
        .collect();
    let sample = n[0] / 2 + n[0] * (n[1] / 2 + n[1] * (n[2] - 1));
    let x = (n[0] / 2) as f64 * g.h[0] + g.h[0] / 2.;
    let z = h / 2. - g.h[2] / 2.;
    let stress_reference = if axis == 0 {
        s.load_n / area
    } else {
        -s.load_n * (l - x) * z / inertia
    };
    let stress = cell_stress_pa[sample][0];
    let stress_error = (stress / stress_reference - 1.).abs();
    if !tip.is_finite() || !residual.is_finite() || !stress_error.is_finite() {
        return Err("Nonfinite elastic result".into());
    }
    Ok(Solved {
        setup: s,
        solver: m.solver,
        mesh: n,
        free_dofs,
        iterations: it,
        workspace_bytes: bytes,
        elapsed_us: clock.elapsed().as_micros().min(u64::MAX as u128) as u64,
        tip_m: tip,
        reference_m: reference,
        error: (tip / reference - 1.).abs(),
        stress_pa: stress,
        stress_reference_pa: stress_reference,
        stress_error,
        reaction_n: reaction,
        residual,
        energy_j: energy,
        displacement_m,
        cell_stress_pa,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn axial_patch_is_reproduced_by_both_assemblies() {
        for tier in [Tier::Bricks, Tier::Reference] {
            let r = solve(Setup {
                case: Case::AxialPatch,
                tier,
                ..Setup::default()
            })
            .unwrap();
            assert!(
                r.passed(),
                "tip {} stress {} residual {}",
                r.error,
                r.stress_error,
                r.residual
            );
        }
    }
    #[test]
    fn cantilever_refinement_and_support_refusal() {
        for tier in [Tier::Bricks, Tier::Reference] {
            let [coarse, fine] = [false, true].map(|fine| {
                let r = solve(Setup {
                    tier,
                    fine,
                    ..Setup::default()
                })
                .unwrap();
                let [nx, ny, nz] = r.mesh;
                eprintln!(
                    "{tier:?} {:?}: {} free DOFs, {} bytes, {} µs, tip error {}, stress error {}, residual {}, reaction {} N",
                    r.mesh, r.free_dofs, r.workspace_bytes, r.elapsed_us, r.error,
                    r.stress_error, r.residual, r.reaction_n
                );
                assert_eq!(r.free_dofs, 3 * nx * (ny + 1) * (nz + 1));
                assert!(r.residual < 1e-6);
                assert!((r.reaction_n + 0.1).abs() <= 1e-7);
                // Euler–Bernoulli deflection and bending stress at the sampled
                // cell centre. The centres move when the grid is refined.
                let inertia = 0.010_f64.powi(4) / 12.;
                let tip = 0.1 * 0.160_f64.powi(3) / (3. * 70e9 * inertia);
                let arm = 0.080 - 0.080 / nx as f64;
                let z = 0.005 - 0.005 / nz as f64;
                let stress = -0.1 * arm * z / inertia;
                assert!((r.reference_m / tip - 1.).abs() < 1e-12);
                assert!((r.stress_reference_pa / stress - 1.).abs() < 1e-12);
                // For ν = 0 the rectangular section has G = 35 GPa.
                let shear = 0.1 * 0.160 * 1.2 / (35e9 * 0.010_f64.powi(2));
                assert!((r.shear_inclusive_tip_m().unwrap() / (tip + shear) - 1.).abs() < 1e-12);
                assert!(r.passed());
                // Linear bending stress at both centroids is already reproduced
                // within the iterative solve tolerance, even on the coarse mesh.
                assert!(r.stress_error < 1e-9, "{tier:?}: {}", r.stress_error);
                r
            });
            assert!(fine.workspace_bytes > coarse.workspace_bytes);
            // Both 3D solutions include shear. A discretization error can
            // cancel part of that displacement on the coarser grid.
            let target = fine.shear_inclusive_tip_m().unwrap();
            let [tip0, tip1] = [&coarse, &fine].map(|r| (r.tip_m / target - 1.).abs());
            assert!(
                tip1 < tip0,
                "{tier:?}: shear-inclusive tip error {tip0} → {tip1}"
            );
        }
        assert!(
            solve(Setup {
                support: "free".into(),
                ..Setup::default()
            })
            .is_err()
        );
        assert!(
            solve(Setup {
                revision: 2,
                ..Setup::default()
            })
            .is_err()
        );
    }
}
