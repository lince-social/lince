//! A splat cloud in the flat view (C9.5, R32): a cached top-down image.
//!
//! The flat view looks straight down with an orthographic camera, so the splats' depth order is
//! their height for every pan and zoom: it was computed once at import and is stored with the
//! cloud. A refresh therefore never sorts: it takes the cut (by projected size, as in 3D), filters
//! the stored height order to the cut's chunks, and splits it into tiles of the image by each
//! splat's footprint, keeping the order within each tile. The Stage renders the tiles with the
//! flat splat pipeline as time allows and swaps the images when the last is done
//! (`FlatSplatLayer` is the Stage's).

use super::cut::{Cut, CutParams, cut};
use super::format::SplatCloud;
use crate::camera::OrthoCamera;
use crate::math::{DVec3, Vec3};
use crate::world::Pose;

/// Largest image of a flat layer, pixels (C9.5: ≤ 4 Mpx).
pub const MAX_IMAGE_PX: u64 = 4 << 20;
/// Default drawn-splat budget of a refresh (C9.5's worked figure: a 400,000-splat cut).
pub const FLAT_BUDGET: u32 = 400_000;

/// What the image covers: the cloud's footprint ∩ the viewport, inflated by 25 % (C9.5).
pub fn region(cloud_footprint: [f64; 4], viewport: [f64; 4]) -> Option<[f64; 4]> {
    let w = (viewport[2] - viewport[0]) * 0.125;
    let h = (viewport[3] - viewport[1]) * 0.125;
    let r = [
        viewport[0] - w,
        viewport[1] - h,
        viewport[2] + w,
        viewport[3] + h,
    ];
    let out = [
        r[0].max(cloud_footprint[0]),
        r[1].max(cloud_footprint[1]),
        r[2].min(cloud_footprint[2]),
        r[3].min(cloud_footprint[3]),
    ];
    (out[0] < out[2] && out[1] < out[3]).then_some(out)
}

/// The cloud's footprint on the canvas and its height range, world units.
pub fn footprint(cloud: &SplatCloud, pose: &Pose) -> ([f64; 4], [f64; 2]) {
    let (lo, hi) = (
        Vec3::from_array(cloud.header.bounds_lo),
        Vec3::from_array(cloud.header.bounds_hi),
    );
    let (mut a, mut b) = (DVec3::splat(f64::MAX), DVec3::splat(f64::MIN));
    for k in 0..8 {
        let p = Vec3::new(
            if k & 1 != 0 { hi.x } else { lo.x },
            if k & 2 != 0 { hi.y } else { lo.y },
            if k & 4 != 0 { hi.z } else { lo.z },
        );
        let w = pose.apply(p);
        a = a.min(w);
        b = b.max(w);
    }
    ([a.x, a.y, b.x, b.y], [a.z, b.z])
}

/// The cut of a refresh: over `region` at `px_per_unit`.
pub fn flat_cut(
    cloud: &SplatCloud,
    pose: &Pose,
    region: [f64; 4],
    px_per_unit: f32,
    budget: u32,
    resident: impl Fn(u32) -> bool,
) -> Cut {
    let (_, z) = footprint(cloud, pose);
    let camera = OrthoCamera::top_down(region, z);
    cut(
        cloud,
        pose,
        &CutParams::flat(camera, px_per_unit, budget),
        resident,
    )
}

/// Whether the stored height order is the drawing order for this pose: the cloud's own up axis is
/// the world's (it may turn about z and scale, not tilt).
pub fn stored_order_holds(pose: &Pose) -> bool {
    pose.rot.rotate(Vec3::Z).z > 0.9999
}

/// The cut's splats, lowest first, as order keys: the stored height order filtered to the cut's
/// chunks — no sort.
pub fn flat_order(
    cloud: &SplatCloud,
    chunks: &[u32],
    slot_of: impl Fn(u32) -> u32,
    out: &mut Vec<u32>,
) {
    let mut slot = vec![u32::MAX; cloud.header.n_chunks as usize];
    for &c in chunks {
        slot[c as usize] = slot_of(c);
    }
    out.clear();
    for &e in cloud.height_order() {
        let s = slot[(e >> 16) as usize];
        if s != u32::MAX {
            out.push((s << 16) | (e & 0xFFFF));
        }
    }
}

/// One tile of a refresh.
#[derive(Clone, Debug)]
pub struct FlatTile {
    /// World rectangle `[x0, y0, x1, y1]`.
    pub rect: [f64; 4],
    /// Pixel rectangle in the image `[x, y, w, h]`.
    pub px: [u32; 4],
    pub camera: OrthoCamera,
    /// Order keys of the splats whose footprint meets the tile, lowest first.
    pub order: Vec<u32>,
}

/// Splits a refresh into tiles of at most `tile_px` pixels a side. `order` holds the keys of
/// [`flat_order`]; `chunk_of_slot` maps their slots back to chunks. A splat goes to every tile its
/// ±3σ footprint meets, so tiles together draw each splat about once.
pub fn flat_tiles(
    cloud: &SplatCloud,
    pose: &Pose,
    region: [f64; 4],
    image_px: [u32; 2],
    tile_px: u32,
    order: &[u32],
    chunk_of_slot: impl Fn(u32) -> u32,
) -> Vec<FlatTile> {
    let (_, z) = footprint(cloud, pose);
    let tx = image_px[0].div_ceil(tile_px).max(1);
    let ty = image_px[1].div_ceil(tile_px).max(1);
    let upp_x = (region[2] - region[0]) / image_px[0] as f64;
    let upp_y = (region[3] - region[1]) / image_px[1] as f64;
    let mut tiles: Vec<FlatTile> = Vec::with_capacity((tx * ty) as usize);
    for j in 0..ty {
        for i in 0..tx {
            let px = [
                i * tile_px,
                j * tile_px,
                tile_px.min(image_px[0] - i * tile_px),
                tile_px.min(image_px[1] - j * tile_px),
            ];
            let rect = [
                region[0] + px[0] as f64 * upp_x,
                region[1] + px[1] as f64 * upp_y,
                region[0] + (px[0] + px[2]) as f64 * upp_x,
                region[1] + (px[1] + px[3]) as f64 * upp_y,
            ];
            tiles.push(FlatTile {
                rect,
                px,
                camera: OrthoCamera::top_down(rect, z),
                order: Vec::new(),
            });
        }
    }
    let scale = pose.scale.abs().max_element() as f64;
    let tile_w = tile_px as f64 * upp_x;
    let tile_h = tile_px as f64 * upp_y;
    for &key in order {
        let chunk = chunk_of_slot(key >> 16);
        let g = cloud.decode(chunk, key & 0xFFFF);
        let c = pose.apply(g.pos);
        let r = 3.0 * g.scale.max_element() as f64 * scale;
        let x0 = (((c.x - r - region[0]) / tile_w).floor().max(0.0) as u32).min(tx - 1);
        let x1 = (((c.x + r - region[0]) / tile_w).floor().max(0.0) as u32).min(tx - 1);
        let y0 = (((c.y - r - region[1]) / tile_h).floor().max(0.0) as u32).min(ty - 1);
        let y1 = (((c.y + r - region[1]) / tile_h).floor().max(0.0) as u32).min(ty - 1);
        if c.x + r < region[0] || c.y + r < region[1] || c.x - r > region[2] || c.y - r > region[3]
        {
            continue;
        }
        for j in y0..=y1 {
            for i in x0..=x1 {
                tiles[(j * tx + i) as usize].order.push(key);
            }
        }
    }
    tiles
}

#[cfg(test)]
mod tests {
    use super::super::build::{BuildOptions, build, tests::random_cloud};
    use super::*;

    #[test]
    fn a_refresh_needs_no_sort_and_tiles_keep_the_height_order() {
        let cloud = SplatCloud::from_bytes(&build(
            random_cloud(30_000, 5),
            &BuildOptions {
                leaf_max: 1024,
                max_depth: 21,
            },
        ))
        .unwrap();
        let pose = Pose {
            pos: DVec3::new(5000.0, 5000.0, 0.0),
            rot: crate::math::Quat::from_axis_angle(Vec3::Z, 0.5),
            scale: Vec3::splat(1.0),
        };
        assert!(stored_order_holds(&pose));
        let (fp, _) = footprint(&cloud, &pose);
        let viewport = [4000.0, 4000.0, 6000.0, 5200.0];
        let reg = region(fp, viewport).unwrap();
        let k = flat_cut(&cloud, &pose, reg, 0.5, 20_000, |_| true);
        assert!(k.n > 1000 && k.n <= 20_000, "{}", k.n);
        let slots: Vec<u32> = k.chunks.clone();
        let slot_of = |c: u32| slots.iter().position(|&x| x == c).unwrap() as u32;
        let mut order = Vec::new();
        flat_order(&cloud, &k.chunks, slot_of, &mut order);
        assert_eq!(order.len() as u32, k.n);
        let z = |key: u32| {
            cloud
                .decode(slots[(key >> 16) as usize], key & 0xFFFF)
                .pos
                .z
        };
        assert!(order.windows(2).all(|w| z(w[0]) <= z(w[1])), "lowest first");
        let tiles = flat_tiles(&cloud, &pose, reg, [1000, 600], 256, &order, |s| {
            slots[s as usize]
        });
        assert_eq!(tiles.len(), 4 * 3);
        for t in &tiles {
            assert!(
                t.order.windows(2).all(|w| z(w[0]) <= z(w[1])),
                "each tile keeps the order"
            );
        }
        let total: usize = tiles.iter().map(|t| t.order.len()).sum();
        assert!(
            total as u32 >= k.n / 2 && (total as u32) < k.n * 3,
            "each splat about once: {total} for {}",
            k.n
        );
        let tilted = Pose {
            rot: crate::math::Quat::from_axis_angle(Vec3::X, 0.3),
            ..pose
        };
        assert!(!stored_order_holds(&tilted));
    }
}
