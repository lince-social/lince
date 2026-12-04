//! The sort (`02e` §11.2, C9.4): the splats of a cut ordered by view depth, far to near, as the
//! keys the GPU draws (`slot << 16 | index`). A worker job, never awaited by the frame (`04d` §2.1:
//! 1.5–2.3 ms for 150,000 splats).
//!
//! Depth per splat is one affine function of its three position codes, set up once per block of
//! 256 (the block's quantisation folded into the camera's forward axis), so no splat is decoded.
//! Keys are the depth's float bits above the near plane, shifted to 22 bits: positive floats sort
//! by their bits, and the bits are close to a logarithm, so the key keeps a relative precision of
//! about 5 × 10⁻⁶ at every distance. Two passes of an 11-bit radix sort.

use super::format::{SplatCloud, unpack_11_10_11};
use crate::camera::Camera;
use crate::gpu::{BLOCK_HEADER_RECORDS, SPLAT_BLOCK};
use crate::math::Vec3;
use crate::world::Pose;

const KEY_BITS: u32 = 22;
const KEY_MAX: u32 = (1 << KEY_BITS) - 1;
const DIGIT: u32 = 11;

/// Reusable buffers of the sort: entries `key << 32 | value`, and the second buffer of each pass.
#[derive(Clone, Debug, Default)]
pub struct SortScratch {
    a: Vec<u64>,
    b: Vec<u64>,
}

/// What a sort did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SortStats {
    /// Splats in the order.
    pub n: u32,
    /// Splats of the cut dropped for lying behind the near plane.
    pub behind: u32,
}

/// Orders the splats of `chunks` far to near for `cam`. `slot_of` maps a chunk to its GPU slot.
pub fn sort(
    cloud: &SplatCloud,
    pose: &Pose,
    chunks: &[u32],
    slot_of: impl Fn(u32) -> u32,
    cam: &Camera,
    out: &mut Vec<u32>,
    scratch: &mut SortScratch,
) -> SortStats {
    let fwd = cam.forward();
    let [c0, c1, c2] = pose.rot.to_basis();
    let (c0, c1, c2) = (c0 * pose.scale.x, c1 * pose.scale.y, c2 * pose.scale.z);
    let af = Vec3::new(c0.dot(fwd), c1.dot(fwd), c2.dot(fwd));
    let ft = (pose.pos - cam.pos).as_vec3().dot(fwd);
    let near_bits = cam.near.to_bits();
    let s = scratch;
    s.a.clear();
    s.a.reserve(
        chunks
            .iter()
            .map(|&c| cloud.chunk(c).n_splats as usize)
            .sum(),
    );
    let mut stats = SortStats::default();
    for &chunk in chunks {
        let c = cloud.chunk(chunk);
        let records = cloud.chunk_records(chunk);
        let body = &records[c.n_blocks as usize * BLOCK_HEADER_RECORDS..];
        let slot = slot_of(chunk) << 16;
        for b in 0..c.n_blocks as usize {
            let h = super::format::BlockHeader::from_records(
                &records[b * BLOCK_HEADER_RECORDS..(b + 1) * BLOCK_HEADER_RECORDS],
            );
            let a = Vec3::new(af.x * h.step[0], af.y * h.step[1], af.z * h.step[2]);
            let base = af.dot(Vec3::from_array(h.lo)) + ft;
            let start = b * SPLAT_BLOCK;
            let end = (start + SPLAT_BLOCK).min(c.n_splats as usize);
            for (i, sp) in body[start..end].iter().enumerate() {
                let (x, y, z) = unpack_11_10_11(sp.w[0]);
                let depth = a.x * x as f32 + a.y * y as f32 + a.z * z as f32 + base;
                if depth < cam.near {
                    stats.behind += 1;
                    continue;
                }
                let key = ((depth.to_bits() - near_bits) >> (31 - KEY_BITS - 2)).min(KEY_MAX);
                s.a.push(((KEY_MAX - key) as u64) << 32 | (slot | (start + i) as u32) as u64);
            }
        }
    }
    let n = s.a.len();
    s.b.resize(n, 0);
    const MASK: u64 = (1 << DIGIT) - 1;
    for pass in 0..KEY_BITS.div_ceil(DIGIT) {
        let shift = 32 + pass * DIGIT;
        let mut hist = [0u32; 1 << DIGIT];
        for &e in &s.a {
            hist[((e >> shift) & MASK) as usize] += 1;
        }
        let mut sum = 0;
        for h in hist.iter_mut() {
            let c = *h;
            *h = sum;
            sum += c;
        }
        for &e in &s.a {
            let d = ((e >> shift) & MASK) as usize;
            s.b[hist[d] as usize] = e;
            hist[d] += 1;
        }
        std::mem::swap(&mut s.a, &mut s.b);
    }
    out.clear();
    out.extend(s.a.iter().map(|&e| e as u32));
    stats.n = n as u32;
    stats
}

#[cfg(test)]
mod tests {
    use super::super::build::{BuildOptions, build, tests::random_cloud};
    use super::super::cut::{CutParams, cut};
    use super::*;
    use crate::math::{DVec3, Quat};

    #[test]
    fn the_order_is_far_to_near_and_complete() {
        let cloud = SplatCloud::from_bytes(&build(
            random_cloud(40_000, 3),
            &BuildOptions {
                leaf_max: 1024,
                max_depth: 21,
            },
        ))
        .unwrap();
        let pose = Pose {
            pos: DVec3::new(1.0e6, -2.0e6, 50.0),
            rot: Quat::from_axis_angle(Vec3::Z, 0.3),
            scale: Vec3::splat(1.5),
        };
        let cam = Camera::from_yaw_pitch(
            DVec3::new(1.0e6 + 100.0, -2.0e6 + 3500.0, 600.0),
            0.2,
            -0.2,
            1.0,
            0.5,
            1.6,
        );
        let k = cut(
            &cloud,
            &pose,
            &CutParams::new(cam, 1080.0, 30_000, 0),
            |_| true,
        );
        assert!(k.n > 1000);
        let slots: std::collections::HashMap<u32, u32> = k
            .chunks
            .iter()
            .enumerate()
            .map(|(s, &c)| (c, s as u32))
            .collect();
        let mut order = Vec::new();
        let stats = sort(
            &cloud,
            &pose,
            &k.chunks,
            |c| slots[&c],
            &cam,
            &mut order,
            &mut SortScratch::default(),
        );
        assert_eq!(stats.n + stats.behind, k.n);
        assert_eq!(order.len() as u32, stats.n);
        let back: std::collections::HashMap<u32, u32> =
            slots.iter().map(|(&c, &s)| (s, c)).collect();
        let depth = |key: u32| {
            let g = cloud.decode(back[&(key >> 16)], key & 0xFFFF);
            (pose.apply(g.pos) - cam.pos).as_vec3().dot(cam.forward())
        };
        let mut worst = 0.0f32;
        for w in order.windows(2) {
            let (a, b) = (depth(w[0]), depth(w[1]));
            worst = worst.max((b - a) / a);
        }
        assert!(worst < 1e-4, "out of order by {worst}");
        let mut seen = order.clone();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), order.len());
    }
}
