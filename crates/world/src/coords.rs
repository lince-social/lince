//! Coordinates and precision by cells (`02e` §11.2, `05g` §14).
//!
//! World positions are `f64` units on the CPU (100 units = 1 m; the canvas plane is z = 0 and z is
//! the elevation). The GPU never sees them: every node carries an integer cell of [`CELL`] units and
//! a single-precision offset inside it, and shaders form
//! `rel = vec3(cell_n − cell_v) · 64 + (off_n − off_v)`, whose integer part is exact. So an item at
//! 900,000,000.25 units is placed to 0.00002 px while a single `f32` coordinate would resolve
//! 64 units there.
//!
//! The scene's own positions (`lince_scene::WorldPos`) add sectors of 2²⁰ units above this; the
//! world works in units from one sector-group origin, which the Stage chooses per view.

use crate::math::{DVec3, Vec3};

/// Size of one GPU cell, in units. The same constant as the Stage's (`lince_stage::geom::CELL`).
pub const CELL: f64 = 64.0;

/// `p` as (cell, offset in `[0, 64)`). The cell is exact; the offset is `p − 64 · cell` rounded
/// once to single precision.
#[inline]
pub fn split(p: f64) -> (i32, f32) {
    let cell = (p / CELL).floor();
    let off = (p - cell * CELL) as f32;
    // Rounding can carry a value a hair below the next cell boundary up to 64.0 exactly.
    if off >= CELL as f32 { (cell as i32 + 1, 0.0) } else { (cell as i32, off) }
}

/// [`split`] per axis.
#[inline]
pub fn split3(p: DVec3) -> ([i32; 3], [f32; 3]) {
    let (cx, ox) = split(p.x);
    let (cy, oy) = split(p.y);
    let (cz, oz) = split(p.z);
    ([cx, cy, cz], [ox, oy, oz])
}

/// The position a (cell, offset) pair stands for.
#[inline]
pub fn join3(cell: [i32; 3], off: [f32; 3]) -> DVec3 {
    DVec3::new(
        cell[0] as f64 * CELL + off[0] as f64,
        cell[1] as f64 * CELL + off[1] as f64,
        cell[2] as f64 * CELL + off[2] as f64,
    )
}

/// The shader's expression on the CPU: node relative to view, single precision, the integer
/// cell difference first (exact) and the offsets' difference after.
#[inline]
pub fn rel(cell_n: [i32; 3], off_n: [f32; 3], cell_v: [i32; 3], off_v: [f32; 3]) -> Vec3 {
    let d = |a: i32, b: i32| (a.wrapping_sub(b)) as f32 * CELL as f32;
    Vec3::new(
        d(cell_n[0], cell_v[0]) + (off_n[0] - off_v[0]),
        d(cell_n[1], cell_v[1]) + (off_n[1] - off_v[1]),
        d(cell_n[2], cell_v[2]) + (off_n[2] - off_v[2]),
    )
}

/// `a − b` evaluated in double precision and rounded once: for camera-relative quantities the
/// CPU writes into per-frame uniforms (lights, shadow origins, the ground plane).
#[inline]
pub fn rel_d(a: DVec3, b: DVec3) -> Vec3 {
    (a - b).as_vec3()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_is_exact_and_in_range() {
        for &p in &[0.0, 63.999, 64.0, -0.001, -64.0, 1.0e7 + 0.125, -3.0e8 - 17.5, 64.0 - 1e-12, -1e-12, 900_000_000.25] {
            let (c, o) = split(p);
            assert!((0.0..64.0).contains(&o), "offset {o} for {p}");
            let back = c as f64 * CELL + o as f64;
            assert!((back - p).abs() < 1e-5, "{p} -> {back}");
        }
    }

    /// `05g` §14: far from the origin the relative position resolves 0.0000076 units, where a
    /// single-precision world coordinate would resolve 64 units.
    #[test]
    fn far_from_the_origin_stays_exact() {
        let item = DVec3::new(900_000_000.25, -900_000_000.75, 0.0);
        let view = DVec3::new(900_000_100.0, -900_000_000.75, 0.0);
        let (ci, oi) = split3(item);
        let (cv, ov) = split3(view);
        assert_eq!(ci[0], 14_062_500);
        assert_eq!(oi[0], 0.25);
        let r = rel(ci, oi, cv, ov);
        assert!((r.x as f64 - (-99.75)).abs() < 1e-5, "{r:?}");
        assert_eq!(r.y, 0.0);
        // A single f32 coordinate cannot even tell the item from its neighbour 32 units away.
        assert_eq!(900_000_000.25_f32, 900_000_032.0_f32);
        // One step of the relative position near ±100 units:
        let step = f32::EPSILON * 128.0;
        assert!(step < 2e-5);
    }

    #[test]
    fn rel_d_matches_rel() {
        let a = DVec3::new(12_345.678, -98_765.432, 321.5);
        let b = DVec3::new(12_000.0, -98_000.0, 300.0);
        let (ca, oa) = split3(a);
        let (cb, ob) = split3(b);
        let r1 = rel(ca, oa, cb, ob);
        let r2 = rel_d(a, b);
        assert!((r1 - r2).abs().max_element() < 1e-3);
        assert!((join3(ca, oa) - a).abs().max_element() < 1e-5);
    }
}
