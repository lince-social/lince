//! Linear elasticity in the orthonormal Kelvin basis (xx, yy, zz, yz, xz, xy).
//! The shear coordinates of *both* stress and strain carry √2. Rotation
//! matrices map Cartesian vectors from crystal coordinates into specimen axes.
mod aggregate;
mod jet;
pub use aggregate::{Aggregate, Moduli};

use super::Evidence;
use crate::Result;
use nalgebra::{Matrix3, SMatrix};

type M = SMatrix<f64, 6, 6>;
pub type Tensor = [[f64; 6]; 6];
pub type Rotation = [[f64; 3]; 3];
const PAIRS: [(usize, usize); 6] = [(0, 0), (1, 1), (2, 2), (1, 2), (0, 2), (0, 1)];
const fn shear(i: usize) -> f64 {
    if i < 3 { 1. } else { std::f64::consts::SQRT_2 }
}

fn unit_pa(unit: &str) -> Result<f64> {
    match unit {
        "Pa" => Ok(1.),
        "MPa" => Ok(1e6),
        "GPa" => Ok(1e9),
        _ => Err("expected Pa, MPa or GPa".into()),
    }
}
fn array(m: &M) -> Tensor {
    std::array::from_fn(|i| std::array::from_fn(|j| m[(i, j)]))
}
fn finite(m: &M) -> Result<()> {
    if m.iter().all(|v| v.is_finite()) {
        Ok(())
    } else {
        Err("non-finite elastic tensor".into())
    }
}
fn compliance(m: M) -> Result<M> {
    finite(&m)?;
    let inv = m
        .cholesky()
        .ok_or("stiffness must be positive definite")?
        .inverse();
    finite(&inv)?;
    Ok(inv)
}
fn kelvin_rotation(axes: Rotation) -> Result<M> {
    let r = Matrix3::from_fn(|i, j| axes[i][j]);
    if !r.iter().all(|x| x.is_finite())
        || (r.transpose() * r - Matrix3::identity()).norm() > 1e-10
        || (r.determinant() - 1.).abs() > 1e-10
    {
        return Err("orientation must be a finite right-handed orthonormal matrix".into());
    }
    Ok(M::from_fn(|i, j| {
        let (a, b) = PAIRS[i];
        let (c, d) = PAIRS[j];
        let product = if c == d {
            r[(a, c)] * r[(b, c)]
        } else {
            (r[(a, c)] * r[(b, d)] + r[(a, d)] * r[(b, c)]) / shear(j)
        };
        shear(i) * product
    }))
}

#[derive(Clone, Debug)]
struct Components {
    kelvin: M,
    // Bulk and the two shears in the *crystal* frame. Retain under rotation.
    cubic: Option<[f64; 3]>,
}
impl Components {
    fn engineering(entries: Tensor, scale: f64) -> Result<Self> {
        let kelvin = M::from_fn(|i, j| entries[i][j] * scale * shear(i) * shear(j));
        finite(&kelvin)?;
        if kelvin != kelvin.transpose() {
            return Err("stiffness or its covariance factor must be symmetric".into());
        }
        Ok(Self {
            kelvin,
            cubic: None,
        })
    }
    fn cubic([c11, c12, c44]: [f64; 3], scale: f64) -> Result<Self> {
        let c11 = c11 * scale;
        let c12 = c12 * scale;
        let c44 = c44 * scale;
        let kelvin = M::from_fn(|i, j| match (i < 3 && j < 3, i == j) {
            (true, true) => c11,
            (true, false) => c12,
            (false, true) => 2. * c44,
            (false, false) => 0.,
        });
        finite(&kelvin)?;
        Ok(Self {
            kelvin,
            cubic: Some([(c11 + 2. * c12) / 3., (c11 - c12) / 2., c44]),
        })
    }
    fn oriented(&self, q: &M) -> Self {
        Self {
            kelvin: q * self.kelvin * q.transpose(),
            cubic: self.cubic,
        }
    }
}

/// Covariance factors, when present, travel through rotations and inversions.
/// Each direction is one standard deviation of one independent latent variable.
#[derive(Clone, Debug)]
pub struct Stiffness {
    value: Components,
    modes: Option<Vec<Components>>,
}
impl Stiffness {
    /// Engineering-Voigt stiffness in stress=(C × engineering strain) notation.
    pub fn engineering(entries: Tensor, unit: &str) -> Result<Self> {
        let value = Components::engineering(entries, unit_pa(unit)?)?;
        compliance(value.kelvin)?;
        Ok(Self { value, modes: None })
    }

    /// Independent covariance factors of a general symmetric engineering tensor.
    pub fn measured_engineering(entries: Tensor, unit: &str, modes: &[Tensor]) -> Result<Self> {
        if modes.len() > 21 {
            return Err("at most 21 elastic covariance factors supported".into());
        }
        let mut input = Self::engineering(entries, unit)?;
        let scale = unit_pa(unit)?;
        input.modes = Some(
            modes
                .iter()
                .map(|m| Components::engineering(*m, scale))
                .collect::<Result<_>>()?,
        );
        Ok(input)
    }

    pub fn cubic(c11: f64, c12: f64, c44: f64, unit: &str) -> Result<Self> {
        if c11 <= c12 || c11 + 2.0 * c12 <= 0.0 || c44 <= 0.0 {
            return Err(
                "unstable cubic crystal: bulk and both shear eigenmodes must be positive".into(),
            );
        }
        let value = Components::cubic([c11, c12, c44], unit_pa(unit)?)?;
        compliance(value.kelvin)?;
        Ok(Self { value, modes: None })
    }

    /// Correlated one-sigma modes for (C11,C12,C44), in the declared units.
    /// An empty set explicitly declares exact elastic parameters.
    pub fn measured_cubic(constants: [f64; 3], unit: &str, modes: &[[f64; 3]]) -> Result<Self> {
        if modes.len() > 21 {
            return Err("elastic covariance rank exceeds the number of tensor entries".into());
        }
        let scale = unit_pa(unit)?;
        let mut input = Self::cubic(constants[0], constants[1], constants[2], unit)?;
        input.modes = Some(
            modes
                .iter()
                .map(|m| Components::cubic(*m, scale))
                .collect::<Result<_>>()?,
        );
        Ok(input)
    }

    pub fn rotate(&self, axes: Rotation) -> Result<Self> {
        let q = kelvin_rotation(axes)?;
        let value = self.value.oriented(&q);
        finite(&value.kelvin)?;
        let modes = self
            .modes
            .as_ref()
            .map(|m| m.iter().map(|d| d.oriented(&q)).collect::<Vec<_>>());
        if let Some(modes) = &modes {
            for m in modes {
                finite(&m.kelvin)?;
            }
        }
        Ok(Self { value, modes })
    }

    pub fn kelvin_pa(&self) -> Tensor {
        array(&self.value.kelvin)
    }
    pub fn kelvin_std_pa(&self) -> Option<Tensor> {
        self.modes.as_ref().map(|m| {
            std::array::from_fn(|i| {
                std::array::from_fn(|j| {
                    m.iter().fold(0.0_f64, |sum, d| sum.hypot(d.kelvin[(i, j)]))
                })
            })
        })
    }

    /// Report one selected orientation beside the estimates for uniformly random
    /// grain orientations. The orientation changes the tensor components.
    pub fn report(&self, axes: Rotation, evidence: Evidence) -> Result<Report> {
        evidence.validate()?;
        let oriented = self.rotate(axes)?;
        Ok(Report {
            evidence,
            axes,
            oriented_kelvin_pa: oriented.kelvin_pa(),
            oriented_std_pa: oriented.kelvin_std_pa(),
            random: self.random_aggregate()?,
            random_std: self.random_aggregate_std()?,
        })
    }

    /// Discrete orientation distribution with nonnegative volume weights.
    /// Average stiffness and compliance separately, then invert the mean compliance.
    pub fn average_texture(&self, grains: &[(Rotation, f64)]) -> Result<Texture> {
        if grains.is_empty() || grains.len() > 4096 {
            return Err("expected 1..4096 grain orientations".into());
        }
        let total: f64 = grains.iter().map(|(_, w)| *w).sum();
        if !total.is_finite() || total <= 0. || grains.iter().any(|(_, w)| *w < 0.) {
            return Err("expected nonnegative grain weights with finite positive sum".into());
        }
        let s = compliance(self.value.kelvin)?;
        let mut voigt = M::zeros();
        let mut mean_s = M::zeros();
        let mut transforms = Vec::with_capacity(grains.len());
        for &(axes, weight) in grains {
            let q = kelvin_rotation(axes)?;
            let w = weight / total;
            voigt += (q * self.value.kelvin * q.transpose()) * w;
            mean_s += (q * s * q.transpose()) * w;
            transforms.push((q, w));
        }
        let reuss = compliance(mean_s)?;
        let tensors = TextureValues::from_matrices(voigt, reuss)?;
        let uncertainty = if let Some(modes) = &self.modes {
            let mut std = TextureValues::default();
            for mode in modes {
                let neg_ds = s * mode.kelvin * s;
                let mut dv = M::zeros();
                let mut negative_mean_ds = M::zeros();
                for (q, w) in &transforms {
                    dv += (q * mode.kelvin * q.transpose()) * *w;
                    negative_mean_ds += (q * neg_ds * q.transpose()) * *w;
                }
                let dr = reuss * negative_mean_ds * reuss;
                std.add_mode(TextureValues::from_matrices(dv, dr)?);
            }
            Some(std)
        } else {
            None
        };
        Ok(Texture {
            tensors,
            standard_uncertainties: uncertainty,
        })
    }
}

#[derive(Debug)]
pub struct Report {
    pub evidence: Evidence,
    pub axes: Rotation,
    pub oriented_kelvin_pa: Tensor,
    pub oriented_std_pa: Option<Tensor>,
    pub random: Aggregate,
    pub random_std: Option<Aggregate>,
}

#[derive(Debug, Default)]
pub struct TextureValues {
    pub voigt_pa: Tensor,
    pub reuss_pa: Tensor,
    pub hill_pa: Tensor,
}
impl TextureValues {
    fn from_matrices(v: M, r: M) -> Result<Self> {
        let h = 0.5 * v + 0.5 * r;
        finite(&v)?;
        finite(&r)?;
        finite(&h)?;
        Ok(Self {
            voigt_pa: array(&v),
            reuss_pa: array(&r),
            hill_pa: array(&h),
        })
    }
    fn add_mode(&mut self, other: Self) {
        for (out, input) in [
            (&mut self.voigt_pa, other.voigt_pa),
            (&mut self.reuss_pa, other.reuss_pa),
            (&mut self.hill_pa, other.hill_pa),
        ] {
            for (o, d) in out.iter_mut().flatten().zip(input.iter().flatten()) {
                *o = o.hypot(*d);
            }
        }
    }
}
#[derive(Debug)]
pub struct Texture {
    pub tensors: TextureValues,
    pub standard_uncertainties: Option<TextureValues>,
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(
            f,
            "Elasticity · {} · {} · {}",
            self.evidence.specimen_revision, self.evidence.data_source, self.evidence.conditions
        )?;
        writeln!(f, "Oriented Kelvin stiffness [GPa] (xx yy zz yz xz xy)")?;
        for (i, row) in self.oriented_kelvin_pa.iter().enumerate() {
            for (j, v) in row.iter().enumerate() {
                write!(f, " {:>10.4}", v * 1e-9)?;
                if let Some(std) = &self.oriented_std_pa {
                    write!(f, " ± {:.4}", std[i][j] * 1e-9)?;
                }
            }
            writeln!(f)?;
        }
        writeln!(
            f,
            "Uniform random polycrystal             K [GPa]       G [GPa]       E [GPa]         ν"
        )?;
        let std = self.random_std.as_ref();
        let hs = self.random.hashin_shtrikman;
        let hs_std = std.and_then(|s| s.hashin_shtrikman);
        for (label, value, u) in [
            (
                "Voigt · uniform strain",
                Some(self.random.voigt),
                std.map(|s| s.voigt),
            ),
            (
                "Reuss · uniform stress",
                Some(self.random.reuss),
                std.map(|s| s.reuss),
            ),
            (
                "Hill · midpoint",
                Some(self.random.hill),
                std.map(|s| s.hill),
            ),
            (
                "Hashin–Shtrikman lower",
                hs.map(|s| s[0]),
                hs_std.map(|s| s[0]),
            ),
            (
                "Hashin–Shtrikman upper",
                hs.map(|s| s[1]),
                hs_std.map(|s| s[1]),
            ),
            (
                "Self-consistent",
                self.random.self_consistent,
                std.and_then(|s| s.self_consistent),
            ),
        ] {
            write!(f, "{label:<31}")?;
            if let Some(m) = value {
                let values = [
                    m.bulk_pa * 1e-9,
                    m.shear_pa * 1e-9,
                    m.young_pa * 1e-9,
                    m.poisson,
                ];
                let uncertainties = u.map(|e| {
                    [
                        e.bulk_pa * 1e-9,
                        e.shear_pa * 1e-9,
                        e.young_pa * 1e-9,
                        e.poisson,
                    ]
                });
                for (i, v) in values.iter().enumerate() {
                    write!(f, " {v:>12.5}")?;
                    if let Some(err) = uncertainties {
                        write!(f, " ± {:.5}", err[i])?;
                    }
                }
                writeln!(f)?;
            } else {
                writeln!(f, " requires declared cubic crystal symmetry")?;
            }
        }
        if std.is_none() {
            writeln!(f, "Standard uncertainties unavailable")?;
        }
        Ok(())
    }
}
