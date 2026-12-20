//! Steady 1-D source-free slab with Dirichlet, insulated and combined film/radiation faces.
//! Temperature is in kelvin, outward heat flux in W/m². Emissivity assumes a large black enclosure.
//!
//! ## Where this model is allowed to be used (Ailuros 07)
//!
//! The model conducts along one axis between two faces and treats every other face as insulated.
//! That is only credible while those other faces are small: [`admits`] refuses a geometry whose
//! sides exceed the two end faces, which for an equivalent square section means
//! `length_m ≤ √area_m2 / 2`. A rod is therefore refused by name instead of being answered as if
//! its sides did not exist. [`face_of`] maps a named boundary condition onto a face of this model
//! and reports anything this model does not have, rather than approximating it.
use crate::study::{self, Boundary};
const SIGMA: f64 = 5.670374419e-8;
/// A boundary condition on one face: a held temperature, or a film exchanging with an ambient by
/// convection and radiation. `Debug` because it is the success half of [`face_of`]'s result, and
/// a case that asserts a face is *not* supported has to be able to print the one it got instead.
#[derive(Clone, Copy, Debug)]
pub enum Face {
    Fixed(f64),
    Film {
        ambient: f64,
        h: f64,
        emissivity: f64,
    },
}
impl Face {
    fn initial(self) -> Result<f64, String> {
        let t = match self {
            Self::Fixed(t) => t,
            Self::Film {
                ambient,
                h,
                emissivity,
            } => {
                if !h.is_finite() || h < 0. || !(0.0..=1.).contains(&emissivity) {
                    return Err("invalid convection or emissivity".into());
                }
                ambient
            }
        };
        if !(1.0..=5000.).contains(&t) {
            return Err("boundary temperature outside 1–5000 K".into());
        }
        Ok(t)
    }
    fn residual(self, t: f64, neighbor: f64, g: f64) -> (f64, f64, f64) {
        match self {
            Self::Fixed(k) => (t - k, 1., 0.),
            Self::Film {
                ambient,
                h,
                emissivity,
            } => (
                (t - neighbor) * g
                    + h * (t - ambient)
                    + emissivity * SIGMA * (t.powi(4) - ambient.powi(4)),
                g + h + 4. * emissivity * SIGMA * t.powi(3),
                -g,
            ),
        }
    }
    fn floating(self) -> bool {
        matches!(
            self,
            Self::Film {
                h: 0.,
                emissivity: 0.,
                ..
            }
        )
    }
}
/// The geometry one 1-D slab stands for: a conduction path of `length_m` between two faces of
/// `area_m2`, every other face insulated. SI.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlabGeometry {
    pub length_m: f64,
    pub area_m2: f64,
}

/// Why a geometry is outside this model's validity.
#[derive(Clone, Debug, PartialEq)]
pub enum Violation {
    /// A measure that must be positive and finite is not.
    NotPositive(&'static str),
    /// The insulated sides are larger than the two conducting faces: this is a rod, not a slab.
    SideArea { ratio: f64, limit: f64 },
}

impl std::fmt::Display for Violation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotPositive(what) => write!(f, "{what} must be positive and finite"),
            Self::SideArea { ratio, limit } => write!(
                f,
                "the insulated sides are {ratio} of the conducting faces, over the limit of {limit}: \
                 the 1-D slab model does not apply"
            ),
        }
    }
}

impl From<Violation> for study::Error {
    fn from(violation: Violation) -> study::Error {
        study::Error::Geometry {
            condition: violation.to_string(),
        }
    }
}

/// The side-area ratio at which the insulated-sides assumption is given up.
pub const SIDE_AREA_LIMIT: f64 = 1.0;

/// Whether the 1-D slab model may be used on this geometry at all. The violated condition is
/// named; nothing is answered outside it.
pub fn admits(geometry: SlabGeometry) -> Result<(), Violation> {
    if !geometry.length_m.is_finite() || geometry.length_m <= 0. {
        return Err(Violation::NotPositive("the conduction length"));
    }
    if !geometry.area_m2.is_finite() || geometry.area_m2 <= 0. {
        return Err(Violation::NotPositive("the conducting area"));
    }
    // Four sides of the equivalent square section against the two end faces.
    let ratio = 2. * geometry.length_m / geometry.area_m2.sqrt();
    if !ratio.is_finite() || ratio > SIDE_AREA_LIMIT {
        return Err(Violation::SideArea {
            ratio,
            limit: SIDE_AREA_LIMIT,
        });
    }
    Ok(())
}

/// [`solve`] behind the explicit precondition: a study of a *selected part* must come through
/// here, so the 1-D model is never used outside the geometry it applies to.
///
/// [`solve`] itself is left as it is on purpose. Its existing callers — the bench form and the
/// thermal-expansion study — declare their own validity domain with their own stated axes, and
/// changing what they accept would change results that are already relied on.
pub fn solve_region(
    geometry: SlabGeometry,
    conductivity: f64,
    faces: [Face; 2],
    cells: usize,
) -> Result<ResultField, study::Error> {
    admits(geometry)?;
    if !(2..=256).contains(&cells) {
        return Err(study::Error::Budget { what: format!("{cells} slab cells"), limit: "2 to 256".into() });
    }
    solve(
        geometry.length_m,
        geometry.area_m2,
        conductivity,
        faces,
        cells,
    )
    .map_err(|reason| study::Error::Geometry { condition: reason })
}

/// One face of this model from a named boundary condition. A condition the 1-D slab does not have
/// is reported with its name.
pub fn face_of(region: &str, boundary: &Boundary, ambient_k: f64) -> Result<Face, study::Error> {
    match boundary {
        Boundary::Fixed => Ok(Face::Fixed(ambient_k)),
        Boundary::Convection {
            w_per_m2k,
            ambient_k,
        } => Ok(Face::Film {
            ambient: *ambient_k,
            h: *w_per_m2k,
            emissivity: 0.,
        }),
        other => Err(study::Error::UnsupportedBoundary {
            region: region.to_owned(),
            name: format!("{} on a face of the 1-D slab model", other.word()),
        }),
    }
}

/// A steady temperature field and signed heat paths for a set of slabs.
pub fn solve_connected(network: &crate::connected_heat::Network, settings: &study::StudySettings)
    -> Result<crate::connected_heat::Trace, String> {
    crate::connected_heat::solve(network, None, settings)
}

pub struct ResultField {
    pub samples: Vec<(f64, f64)>,
    pub flux: f64,
    pub power: f64,
    pub residual: f64,
}
pub fn solve(
    length: f64,
    area: f64,
    conductivity: f64,
    faces: [Face; 2],
    cells: usize,
) -> Result<ResultField, String> {
    if ![length, area, conductivity]
        .iter()
        .all(|x| x.is_finite() && *x > 0. && *x <= 1e8)
        || !(1..=4096).contains(&cells)
    {
        return Err("invalid slab geometry, conductivity or mesh".into());
    }
    if faces.iter().all(|f| f.floating()) {
        return Err("two insulated boundaries do not fix absolute temperature".into());
    }
    let g = conductivity / length;
    let (mut a, mut b) = (faces[0].initial()?, faces[1].initial()?);
    for _ in 0..96 {
        let (p, j11, j12) = faces[0].residual(a, b, g);
        let (q, j22, j21) = faces[1].residual(b, a, g);
        let residual = p.abs().max(q.abs());
        if residual < 1e-8 * (1. + (g * (a - b)).abs()) {
            let flux = g * (a - b);
            let samples = (0..=cells)
                .map(|i| {
                    let f = i as f64 / cells as f64;
                    (f * length, a + (b - a) * f)
                })
                .collect();
            return Ok(ResultField {
                samples,
                flux,
                power: flux * area,
                residual,
            });
        }
        let det = j11 * j22 - j12 * j21;
        if !det.is_finite() || det <= 0. {
            return Err("singular thermal boundaries".into());
        }
        let da = (j12 * q - j22 * p) / det;
        let db = (j21 * p - j11 * q) / det;
        let mut step = 1.;
        while step > 1e-10 {
            let (na, nb) = (a + step * da, b + step * db);
            if na > 0.
                && nb > 0.
                && faces[0]
                    .residual(na, nb, g)
                    .0
                    .abs()
                    .max(faces[1].residual(nb, na, g).0.abs())
                    < residual
            {
                a = na;
                b = nb;
                break;
            }
            step *= 0.5
        }
        if step <= 1e-10 {
            break;
        }
    }
    Err("thermal boundary solve did not converge".into())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn analytic_slab_and_film() {
        for n in [1, 4, 32] {
            let s = solve(
                0.1,
                0.2,
                2.,
                [
                    Face::Fixed(400.),
                    Face::Film {
                        ambient: 300.,
                        h: 20.,
                        emissivity: 0.,
                    },
                ],
                n,
            )
            .unwrap();
            assert!((s.power - 200.).abs() < 1e-8);
            assert_eq!(s.samples[n].1, 350.);
        }
    }
}
