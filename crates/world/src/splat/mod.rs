//! Splat clouds (`02e` §11.2, C9.4–C9.5): import into an octree of chunks with coarser merged
//! levels, written once in a memory-mappable file; per view a cut by projected size for a budget,
//! a radix sort by view depth on a worker, and the predicted fragment count that lets the governor
//! know the `over` pass's cost before it is recorded.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`format`] | the cloud file: header, chunk table, 16-byte splats in blocks, the height order |
//! | [`build`] | Gaussians → octree → merged levels → quantised blocks → file bytes |
//! | [`import`] | Gaussian PLY and the product's `.gcloud` |
//! | [`cut`] | the cut for a budget, counts per tier, the sort trigger |
//! | [`sort`] | radix sort of the cut by view depth: the order the GPU draws |
//! | [`resident`] | which chunks are on the GPU, uploads under the budget, eviction |
//! | [`flat`] | the flat view's cached image: cut, stored height order, tiles |

pub mod build;
pub mod cut;
pub mod flat;
pub mod format;
pub mod import;
pub mod resident;
pub mod sort;

use crate::math::{Quat, Vec3};

/// One Gaussian, in the cloud's own coordinates (z up: DECISIONS.md W-42).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gaussian {
    pub pos: Vec3,
    pub rot: Quat,
    /// Standard deviations along the Gaussian's own axes, units.
    pub scale: Vec3,
    /// Colour as trained (display-referred), 0–1.
    pub colour: [f32; 3],
    pub opacity: f32,
}

impl Gaussian {
    /// Whether every number is usable.
    pub fn is_valid(&self) -> bool {
        self.pos.is_finite()
            && self.scale.is_finite()
            && self.scale.min_element() > 0.0
            && self.opacity.is_finite()
            && self.opacity > 0.0
            && self.colour.iter().all(|c| c.is_finite())
            && self.rot.length().is_finite()
            && self.rot.length() > 0.0
    }

    /// Mean projected area of the quad drawn for it, at unit distance, in units² (C9.3
    /// `area_unit`): the oriented quad spans ±3σ along the projected ellipse's axes, so its area is
    /// 36 σ₁σ₂, and the mean of σ₁σ₂ over view directions is about (ab + bc + ca) / 3.
    pub fn area_unit(&self) -> f32 {
        let (a, b, c) = (self.scale.x, self.scale.y, self.scale.z);
        12.0 * (a * b + b * c + c * a)
    }
}

/// The product's axes (Y up, as Bevy and glTF) to the world's (z up): `(x, y, z) ↦ (x, z, y)`.
/// A reflection, so rotations change sense: `q ↦ (−q.x, −q.z, −q.y, q.w)`.
pub fn y_up_to_z_up(g: Gaussian) -> Gaussian {
    Gaussian {
        pos: Vec3::new(g.pos.x, g.pos.z, g.pos.y),
        rot: Quat { x: -g.rot.x, y: -g.rot.z, z: -g.rot.y, w: g.rot.w },
        scale: Vec3::new(g.scale.x, g.scale.z, g.scale.y),
        ..g
    }
}

/// The covariance `R S² Rᵀ` as `[xx, xy, xz, yy, yz, zz]`.
pub fn covariance(rot: Quat, scale: Vec3) -> [f32; 6] {
    let [c0, c1, c2] = rot.normalize().to_basis();
    let (s0, s1, s2) = (scale.x * scale.x, scale.y * scale.y, scale.z * scale.z);
    let m = |i: usize, j: usize| c0[i] * c0[j] * s0 + c1[i] * c1[j] * s1 + c2[i] * c2[j] * s2;
    [m(0, 0), m(0, 1), m(0, 2), m(1, 1), m(1, 2), m(2, 2)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axis_change_keeps_the_covariance_physical() {
        let mut rng = crate::math::Rng::new(11);
        for _ in 0..200 {
            let g = Gaussian { pos: Vec3::new(1.0, 2.0, 3.0), rot: rng.quat(), scale: Vec3::new(0.5, 2.0, 7.0), colour: [0.5; 3], opacity: 0.8 };
            let h = y_up_to_z_up(g);
            let a = covariance(g.rot, g.scale);
            let b = covariance(h.rot, h.scale);
            // Swapping y and z swaps those rows and columns of the covariance.
            let swapped = [a[0], a[2], a[1], a[5], a[4], a[3]];
            for k in 0..6 {
                assert!((b[k] - swapped[k]).abs() < 1e-3, "{a:?} {b:?}");
            }
            assert_eq!(h.pos, Vec3::new(1.0, 3.0, 2.0));
        }
    }
}
