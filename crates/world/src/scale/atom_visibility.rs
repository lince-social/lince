//! Optional CPU depth/ID measurement of a submitted atom layer. Run this
//! off the render thread. No per-atom GPU storage or readback is required.
//! The count refers to the World image, before UI resampling and occlusion.

use crate::{
    coords,
    math::{Vec3, mat4_mul_vec4},
};
use lince_wire::scale::{ScaleView, atom_radius};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Visibility {
    pub serial: u64,
    pub positioned: u32,
    pub missing: u32,
    /// Quad rejected by the view volume.
    pub clipped: u32,
    /// Intersects the view but the disc covers no pixel centre.
    pub unsampled: u32,
    /// Covered a pixel but lost every final depth comparison.
    pub occluded: u32,
    /// Distinct atom rows winning at least one pixel.
    pub visible: u32,
    pub pixels: u32,
}

/// Mirror atom_vertex and fs_main in world.wgsl. Centre depth determines
/// clipping of the quad. Fragment depth includes the front hemisphere.
/// D32 and GREATER keep the earlier row on a tie. As on other software
/// rasterizers, subpixel rounding at the silhouette may differ by device.
pub fn measure(view: &ScaleView) -> Result<Visibility, &'static str> {
    rasterize(view).map(|(stats, _)| stats)
}

type DepthIds = Vec<(f32, u32)>;

fn rasterize(view: &ScaleView) -> Result<(Visibility, DepthIds), &'static str> {
    let cloud = view.atoms.as_ref().ok_or("No atom layer.")?;
    let serial = *cloud
        .submitted
        .get()
        .ok_or("Waiting for a submitted camera frame.")?;
    let [w, h] = view.size;
    let m = &view.projection;
    if !(1..=4096).contains(&w)
        || !(1..=4096).contains(&h)
        || cloud.rows.len() > 1_000_000
        || [m[0][3], m[1][3], m[2][3], m[3][3]] != [0., 0., 0., 1.]
    {
        return Err("Expected a bounded orthographic atom layer.");
    }
    let scale = |i: usize| (m[0][i] * m[0][i] + m[1][i] * m[1][i] + m[2][i] * m[2][i]).sqrt();
    let [sx, sy, sz] = [scale(0), scale(1), scale(2)];
    if ![sx, sy, sz].into_iter().all(|s| s.is_finite() && s > 0.) {
        return Err("Invalid atom projection.");
    }
    let (cell, origin) = coords::split3(Vec3::from_array(cloud.origin).as_dvec3());
    let delta = [0, 1, 2].map(|i| cell[i].wrapping_sub(view.cell[i]) as f32 * coords::CELL as f32);
    let mut image = vec![(0_f32, u32::MAX); (w * h) as usize];
    let mut stats = Visibility {
        serial,
        ..Default::default()
    };
    let mut covered = 0;
    // Bound pathological near-coincident giant discs. Never report a partial count.
    let mut remaining = 128_000_000u64;
    for (id, &[xy, data]) in cloud.rows.iter().enumerate() {
        if data >> 31 != 0 {
            stats.missing += 1;
            continue;
        }
        stats.positioned += 1;
        let q = [xy & 65535, xy >> 16, data & 65535];
        let [x, y, z] = [0, 1, 2].map(|i| {
            let local = origin[i] + q[i] as f32 / 65535. * cloud.extent[i];
            (delta[i] + local) - view.off[i]
        });
        let [x, y, z, _] = mat4_mul_vec4(m, [x, y, z, 1.]);
        let r = atom_radius((data >> 16) as u8);
        let (rx, ry) = (sx * r, sy * r);
        if !(0.0..=1.).contains(&z) || x.abs() > 1. + rx || y.abs() > 1. + ry {
            stats.clipped += 1;
            continue;
        }
        let span = |c: f32, radius: f32, n: u32| {
            let half = n as f32 * 0.5;
            let mid = (c + 1.) * half - 0.5;
            let radius = radius * half;
            let lo = (mid - radius).ceil() as u32;
            // The indexed quad includes its top and left edges. Pixel centres
            // exactly on the bottom or right edge never run the fragment shader.
            let hi = (mid + radius).ceil() as u32;
            (lo.min(n)..hi.min(n), mid, radius)
        };
        let (xs, cx, rx) = span(x, rx, w);
        let (ys, cy, ry) = span(y, ry, h);
        remaining = remaining
            .checked_sub(xs.len() as u64 * ys.len() as u64)
            .ok_or("Overlapping atom discs exceed the measurement budget.")?;
        let mut sampled = false;
        for py in ys {
            let v = (py as f32 - cy) / ry;
            for px in xs.clone() {
                let u = (px as f32 - cx) / rx;
                let r2 = u * u + v * v;
                if r2 > 1. {
                    continue;
                }
                sampled = true;
                let depth = (z + (1. - r2).sqrt() * (r * sz)).min(1.);
                let pixel = &mut image[(py * w + px) as usize];
                if depth > pixel.0 {
                    *pixel = (depth, id as u32);
                }
            }
        }
        if sampled {
            covered += 1;
        } else {
            stats.unsampled += 1;
        }
    }
    let mut seen = vec![false; cloud.rows.len()];
    for &(_, id) in &image {
        if id != u32::MAX {
            stats.pixels += 1;
            if !std::mem::replace(&mut seen[id as usize], true) {
                stats.visible += 1;
            }
        }
    }
    stats.occluded = covered - stats.visible;
    Ok((stats, image))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_wire::scale::AtomCloud;

    fn layer(rows: Vec<[u32; 2]>) -> ScaleView {
        ScaleView {
            atoms: Some(AtomCloud {
                submitted: Default::default(),
                positioned: rows.iter().filter(|r| r[1] >> 31 == 0).count() as u32,
                rows: rows.into(),
                origin: [0.; 3],
                extent: [2., 0., 1.],
                selected: 0..0,
            }),
            root: 0,
            metres_per_unit: 1e-10,
            cell: [0; 3],
            off: [0.; 3],
            projection: [
                [1., 0., 0., 0.],
                [0., 1., 0., 0.],
                [0., 0., 1., 0.],
                [0., 0., 0.5, 1.],
            ],
            near: 0.05,
            size: [25, 25],
            instances: Default::default(),
            tiles: Default::default(),
        }
    }

    #[test]
    fn submitted_disc_has_spherical_depth_half_open_quad_edges_and_first_id_on_ties() {
        let hydrogen = [0, 1 << 16];
        let view = layer(vec![
            hydrogen,
            hydrogen,
            [0, 1 << 31],
            [65535, 1 << 16],
            [0, (1 << 16) | 65535],
        ]);
        assert!(
            measure(&view).is_err(),
            "a pending camera has no visibility result"
        );
        view.atoms.as_ref().unwrap().submitted.set(7).unwrap();
        let (stats, image) = rasterize(&view).unwrap();
        assert_eq!(
            stats,
            Visibility {
                serial: 7,
                positioned: 4,
                missing: 1,
                clipped: 2,
                unsampled: 0,
                occluded: 1,
                visible: 1,
                pixels: 27,
            }
        );
        let at = |x: usize, y: usize| image[y * 25 + x];
        assert_eq!(at(12, 12), (0.74, 0));
        assert_eq!(at(9, 12), (0.5, 0));
        assert_eq!(at(12, 9), (0.5, 0));
        assert_eq!(at(15, 12).1, u32::MAX);
        assert_eq!(at(12, 15).1, u32::MAX);
        assert!(at(14, 12).0 > at(9, 12).0 && at(14, 12).0 < at(12, 12).0);
    }

    #[test]
    fn a_smaller_forward_atom_can_win_the_centre_but_lose_the_rim() {
        let view = layer(vec![[0, 6 << 16], [0, (1 << 16) | 13107]]);
        view.atoms.as_ref().unwrap().submitted.set(8).unwrap();
        let (stats, image) = rasterize(&view).unwrap();
        assert_eq!(stats.visible, 2);
        assert_eq!(image[12 * 25 + 12].1, 1);
        assert_eq!(image[12 * 25 + 10].1, 0);
    }
}
