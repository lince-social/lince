//! Import: Gaussians → an octree of chunks with coarser merged levels → quantised blocks → the
//! bytes of a cloud file (`02e` §11.2, C9.4: `area_unit` computed here; C9.5: the height order
//! computed here, once per cloud version).
//!
//! The tree splits a cube by octants until a node holds at most [`BuildOptions::leaf_max`]
//! splats. Every inner node then gets its own, coarser representation: its children's splats
//! clustered on a voxel grid sized for about a quarter of their count, each cluster merged by
//! moment matching (weighted mean and covariance, colour by weight, opacity that keeps the
//! covered area's opacity). A node's `error` is its grid's cell size: the cut refines it when that
//! size would show as more than a pixel (DECISIONS.md W-43).

use super::format::{
    BlockHeader, ChunkRecord, Header, MAGIC, NONE, VERSION, encode_rotation, pack_11_10_11,
    sh_records_per_splat,
};
use super::{Gaussian, SH_REST, ShCoeffs};
use crate::gpu::{BLOCK_HEADER_RECORDS, SPLAT_BLOCK, SplatGpu};
use crate::math::{Quat, Vec3, pack_rgba8};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BuildOptions {
    /// Most splats in a chunk (≤ 65,536, `02e` §11.1).
    pub leaf_max: usize,
    /// Deepest split; below it a crowded node is cut into chunks by count.
    pub max_depth: u32,
}

impl Default for BuildOptions {
    fn default() -> BuildOptions {
        BuildOptions {
            leaf_max: 8192,
            max_depth: 21,
        }
    }
}

struct Node {
    lo: [f32; 3],
    half: f32,
    range: std::ops::Range<usize>,
    level: u32,
    children: Vec<usize>,
    parent: usize,
    splats: Vec<Gaussian>,
    error: f32,
}

/// Builds a cloud file from Gaussians in the cloud's own coordinates (z up). Invalid Gaussians
/// are dropped.
pub fn build(mut gaussians: Vec<Gaussian>, opts: &BuildOptions) -> Vec<u8> {
    gaussians.retain(Gaussian::is_valid);
    for g in &mut gaussians {
        g.rot = g.rot.normalize();
        g.opacity = g.opacity.clamp(0.0, 1.0);
    }
    let leaf_max = opts.leaf_max.clamp(256, 65_536);
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for g in &gaussians {
        lo = lo.min(g.pos);
        hi = hi.max(g.pos);
    }
    if gaussians.is_empty() {
        (lo, hi) = (Vec3::ZERO, Vec3::ZERO);
    }
    let half = ((hi - lo).max_element() * 0.5).max(1e-3) * 1.0001;
    let centre = (lo + hi) * 0.5;
    let root_lo = centre - Vec3::splat(half);

    let mut order: Vec<u32> = (0..gaussians.len() as u32).collect();
    let mut nodes = vec![Node {
        lo: root_lo.to_array(),
        half,
        range: 0..gaussians.len(),
        level: 0,
        children: Vec::new(),
        parent: usize::MAX,
        splats: Vec::new(),
        error: 0.0,
    }];
    let mut next = 0;
    while next < nodes.len() {
        let (range, level, nlo, nhalf) = (
            nodes[next].range.clone(),
            nodes[next].level,
            nodes[next].lo,
            nodes[next].half,
        );
        let n = range.end - range.start;
        if n > leaf_max {
            let mut parts: Vec<(std::ops::Range<usize>, [f32; 3], f32)> = Vec::new();
            if level < opts.max_depth {
                let c = [nlo[0] + nhalf, nlo[1] + nhalf, nlo[2] + nhalf];
                let oct = |i: u32| {
                    let p = gaussians[i as usize].pos;
                    (p.x >= c[0]) as usize
                        | (((p.y >= c[1]) as usize) << 1)
                        | (((p.z >= c[2]) as usize) << 2)
                };
                let mut count = [0usize; 8];
                for &i in &order[range.clone()] {
                    count[oct(i)] += 1;
                }
                let mut start = [0usize; 8];
                for k in 1..8 {
                    start[k] = start[k - 1] + count[k - 1];
                }
                let mut sorted = vec![0u32; n];
                let mut fill = start;
                for &i in &order[range.clone()] {
                    let o = oct(i);
                    sorted[fill[o]] = i;
                    fill[o] += 1;
                }
                order[range.clone()].copy_from_slice(&sorted);
                let h = nhalf * 0.5;
                for k in 0..8 {
                    if count[k] > 0 {
                        let clo = [
                            nlo[0] + if k & 1 != 0 { nhalf } else { 0.0 },
                            nlo[1] + if k & 2 != 0 { nhalf } else { 0.0 },
                            nlo[2] + if k & 4 != 0 { nhalf } else { 0.0 },
                        ];
                        parts.push((
                            range.start + start[k]..range.start + start[k] + count[k],
                            clo,
                            h,
                        ));
                    }
                }
                if parts.len() == 1 && level + 1 >= opts.max_depth {
                    parts.clear();
                }
            }
            if parts.is_empty() {
                let mut s = range.start;
                while s < range.end {
                    let e = (s + leaf_max).min(range.end);
                    parts.push((s..e, nlo, nhalf));
                    s = e;
                }
            }
            for (r, clo, h) in parts {
                let id = nodes.len();
                nodes.push(Node {
                    lo: clo,
                    half: h,
                    range: r,
                    level: level + 1,
                    children: Vec::new(),
                    parent: next,
                    splats: Vec::new(),
                    error: 0.0,
                });
                nodes[next].children.push(id);
            }
        }
        next += 1;
    }

    for id in (0..nodes.len()).rev() {
        if nodes[id].children.is_empty() {
            let r = nodes[id].range.clone();
            nodes[id].splats = order[r].iter().map(|&i| gaussians[i as usize]).collect();
        } else {
            let mut input: Vec<Gaussian> = Vec::new();
            for &c in &nodes[id].children.clone() {
                input.extend_from_slice(&nodes[c].splats);
            }
            let target = (input.len() / 4).clamp(1, leaf_max);
            let (merged, cell) = merge(&input, nodes[id].lo, nodes[id].half, target);
            let child_error = nodes[id]
                .children
                .iter()
                .map(|&c| nodes[c].error)
                .fold(0.0, f32::max);
            nodes[id].splats = merged;
            nodes[id].error = cell.max(child_error * 1.0001);
        }
    }
    drop(gaussians);
    let sh_degree = nodes
        .iter()
        .flat_map(|n| n.splats.iter())
        .map(|g| g.sh.degree)
        .max()
        .unwrap_or(0);
    write(nodes, root_lo, half, sh_degree)
}

/// Reduce one regional level with the same membership rule on both sides of the merge.
pub fn reduce_masked(input: &[Gaussian], keep: impl Fn(Vec3) -> bool) -> Vec<Gaussian> {
    // Remove superseded centres before computing moments. A weighted centroid
    // can fall back inside a hole even if every contributing point is outside.
    let selected: Vec<_> = input
        .iter()
        .filter(|s| s.is_valid() && keep(s.pos))
        .cloned()
        .collect();
    if selected.len() < 2 {
        return selected;
    }
    let mut lo = selected[0].pos;
    let mut hi = lo;
    for s in &selected[1..] {
        lo = lo.min(s.pos);
        hi = hi.max(s.pos);
    }
    let half = ((hi - lo).max_element() * 0.5).max(1e-3) * 1.0001;
    let (mut merged, _) = merge(&selected, lo.to_array(), half, selected.len().div_ceil(4));
    merged.retain(|s| keep(s.pos));
    merged
}

/// Clusters `input` on a voxel grid over the cube `lo`, `half` so that about `target` cells are
/// occupied, and merges each cell. Returns the merged splats and the cell size.
fn merge(input: &[Gaussian], lo: [f32; 3], half: f32, target: usize) -> (Vec<Gaussian>, f32) {
    let side = 2.0 * half;
    let mut g = (target as f32).sqrt().ceil().max(1.0);
    let mut cells: HashMap<u64, Acc> = HashMap::new();
    let key = |p: Vec3, g: f32| {
        let f = |v: f32, l: f32| (((v - l) / side * g) as i64).clamp(0, g as i64 - 1) as u64;
        f(p.x, lo[0]) | (f(p.y, lo[1]) << 21) | (f(p.z, lo[2]) << 42)
    };
    for _ in 0..8 {
        cells.clear();
        for s in input {
            cells.entry(key(s.pos, g)).or_default().count += 1;
        }
        let occupied = cells.len();
        if occupied > target + target / 4 && g > 1.0 {
            g = (g * (target as f32 / occupied as f32).sqrt().max(0.5))
                .floor()
                .max(1.0);
        } else if occupied < target / 2 && g < 1_000_000.0 {
            g = (g * (target as f32 / occupied.max(1) as f32).sqrt().min(2.0)).ceil();
        } else {
            break;
        }
    }
    cells.clear();
    let centre = Vec3::new(lo[0] + half, lo[1] + half, lo[2] + half);
    for s in input {
        cells.entry(key(s.pos, g)).or_default().add(s, centre);
    }
    let mut keys: Vec<u64> = cells.keys().copied().collect();
    keys.sort_unstable();
    let out = keys
        .iter()
        .filter_map(|k| cells[k].finish(centre))
        .collect();
    (out, side / g)
}

#[derive(Clone, Copy, Debug)]
struct Acc {
    count: u32,
    w: f64,
    mean: [f64; 3],
    second: [f64; 6],
    colour: [f64; 3],
    mass: f64,
    first: Option<Gaussian>,
    sh_degree: u8,
    sh: [f32; SH_REST],
}

impl Default for Acc {
    fn default() -> Acc {
        Acc {
            count: 0,
            w: 0.0,
            mean: [0.0; 3],
            second: [0.0; 6],
            colour: [0.0; 3],
            mass: 0.0,
            first: None,
            sh_degree: 0,
            sh: [0.0; SH_REST],
        }
    }
}

impl Acc {
    fn add(&mut self, s: &Gaussian, centre: Vec3) {
        self.count += 1;
        if self.first.is_none() {
            self.first = Some(*s);
        }
        let area = s.area_unit() as f64;
        let w = s.opacity as f64 * area + 1e-30;
        let p = s.pos - centre;
        let p = [p.x as f64, p.y as f64, p.z as f64];
        let c = super::covariance(s.rot, s.scale);
        self.w += w;
        for k in 0..3 {
            self.mean[k] += w * p[k];
            self.colour[k] += w * s.colour[k] as f64;
        }
        let pairs = [(0, 0), (0, 1), (0, 2), (1, 1), (1, 2), (2, 2)];
        for (k, (i, j)) in pairs.iter().enumerate() {
            self.second[k] += w * (c[k] as f64 + p[*i] * p[*j]);
        }
        self.mass += s.opacity as f64 * area;
        if s.sh.degree > 0 {
            self.sh_degree = self.sh_degree.max(s.sh.degree);
            for (j, acc) in self
                .sh
                .iter_mut()
                .enumerate()
                .take(ShCoeffs::count(s.sh.degree))
            {
                *acc += (w * s.sh.get(j) as f64) as f32;
            }
        }
    }

    fn finish(&self, centre: Vec3) -> Option<Gaussian> {
        if self.count == 0 || self.w <= 0.0 {
            return None;
        }
        if self.count == 1 {
            return self.first;
        }
        let inv = 1.0 / self.w;
        let m = [self.mean[0] * inv, self.mean[1] * inv, self.mean[2] * inv];
        let s = |k: usize| self.second[k] * inv;
        let cov = [
            [s(0) - m[0] * m[0], s(1) - m[0] * m[1], s(2) - m[0] * m[2]],
            [s(1) - m[0] * m[1], s(3) - m[1] * m[1], s(4) - m[1] * m[2]],
            [s(2) - m[0] * m[2], s(4) - m[1] * m[2], s(5) - m[2] * m[2]],
        ];
        let (values, vectors) = eigen_sym3(cov);
        let scale = Vec3::new(
            values[0].max(1e-12).sqrt() as f32,
            values[1].max(1e-12).sqrt() as f32,
            values[2].max(1e-12).sqrt() as f32,
        );
        let col = |k: usize| {
            Vec3::new(
                vectors[0][k] as f32,
                vectors[1][k] as f32,
                vectors[2][k] as f32,
            )
        };
        let (c0, c1) = (col(0).normalize_or_zero(), col(1).normalize_or_zero());
        let c2 = c0.cross(c1);
        let rot = Quat::from_basis(c0, c1, c2);
        let probe = Gaussian {
            pos: Vec3::ZERO,
            rot,
            scale,
            colour: [0.0; 3],
            opacity: 1.0,
            sh: ShCoeffs::NONE,
        };
        let opacity =
            (self.mass / probe.area_unit().max(1e-30) as f64).clamp(1.0 / 255.0, 1.0) as f32;
        let sh = if self.sh_degree > 0 {
            ShCoeffs::from_f32(self.sh_degree, &self.sh.map(|v| (v as f64 * inv) as f32))
        } else {
            ShCoeffs::NONE
        };
        Some(Gaussian {
            pos: centre + Vec3::new(m[0] as f32, m[1] as f32, m[2] as f32),
            rot,
            scale,
            colour: [
                (self.colour[0] * inv) as f32,
                (self.colour[1] * inv) as f32,
                (self.colour[2] * inv) as f32,
            ],
            opacity,
            sh,
        })
    }
}

/// Eigen-decomposition of a symmetric 3 × 3 matrix by cyclic Jacobi rotations: eigenvalues, and
/// eigenvectors as the columns of the returned matrix (`v[row][column]`).
pub fn eigen_sym3(a: [[f64; 3]; 3]) -> ([f64; 3], [[f64; 3]; 3]) {
    let mut a = a;
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let scale = a
        .iter()
        .flatten()
        .fold(0.0f64, |m, x| m.max(x.abs()))
        .max(1e-300);
    for _ in 0..16 {
        let off = a[0][1] * a[0][1] + a[0][2] * a[0][2] + a[1][2] * a[1][2];
        if off <= 1e-28 * scale * scale {
            break;
        }
        for (p, q) in [(0, 1), (0, 2), (1, 2)] {
            if a[p][q].abs() <= 1e-300 {
                continue;
            }
            let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
            let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
            let c = 1.0 / (t * t + 1.0).sqrt();
            let s = t * c;
            for row in &mut a {
                let (akp, akq) = (row[p], row[q]);
                row[p] = c * akp - s * akq;
                row[q] = s * akp + c * akq;
            }
            for k in 0..3 {
                let (apk, aqk) = (a[p][k], a[q][k]);
                a[p][k] = c * apk - s * aqk;
                a[q][k] = s * apk + c * aqk;
            }
            for row in &mut v {
                let (vkp, vkq) = (row[p], row[q]);
                row[p] = c * vkp - s * vkq;
                row[q] = s * vkp + c * vkq;
            }
        }
    }
    ([a[0][0], a[1][1], a[2][2]], v)
}

fn spread10(v: u32) -> u32 {
    let mut x = v & 0x3FF;
    x = (x | (x << 16)) & 0x030000FF;
    x = (x | (x << 8)) & 0x0300F00F;
    x = (x | (x << 4)) & 0x030C30C3;
    x = (x | (x << 2)) & 0x09249249;
    x
}

/// Quantises one chunk's splats (Morton-ordered so blocks are compact) into block headers and
/// splats.
fn quantise(splats: &mut [Gaussian]) -> (Vec<SplatGpu>, u32) {
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for s in splats.iter() {
        lo = lo.min(s.pos);
        hi = hi.max(s.pos);
    }
    let ext = (hi - lo).max_element().max(1e-6);
    let morton = |p: Vec3| {
        let q = |v: f32, l: f32| (((v - l) / ext) * 1023.0) as u32;
        spread10(q(p.x, lo.x)) | (spread10(q(p.y, lo.y)) << 1) | (spread10(q(p.z, lo.z)) << 2)
    };
    splats.sort_by_cached_key(|s| morton(s.pos));
    let blocks = splats.len().div_ceil(SPLAT_BLOCK);
    let mut headers = Vec::with_capacity(blocks * BLOCK_HEADER_RECORDS);
    let mut body = Vec::with_capacity(splats.len());
    for block in splats.chunks(SPLAT_BLOCK) {
        let (mut plo, mut phi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        let (mut slo, mut shi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        let log = |s: Vec3| {
            Vec3::new(
                s.x.max(1e-12).log2(),
                s.y.max(1e-12).log2(),
                s.z.max(1e-12).log2(),
            )
        };
        for s in block {
            plo = plo.min(s.pos);
            phi = phi.max(s.pos);
            slo = slo.min(log(s.scale));
            shi = shi.max(log(s.scale));
        }
        let codes = Vec3::new(2047.0, 1023.0, 2047.0);
        let pstep = Vec3::new(
            (phi.x - plo.x).max(1e-9) / codes.x,
            (phi.y - plo.y).max(1e-9) / codes.y,
            (phi.z - plo.z).max(1e-9) / codes.z,
        );
        let sstep = Vec3::new(
            (shi.x - slo.x).max(1e-9) / codes.x,
            (shi.y - slo.y).max(1e-9) / codes.y,
            (shi.z - slo.z).max(1e-9) / codes.z,
        );
        let h = BlockHeader {
            lo: plo.to_array(),
            step: pstep.to_array(),
            slo: slo.to_array(),
            sstep: sstep.to_array(),
        };
        headers.extend_from_slice(&h.to_records());
        let code =
            |v: f32, l: f32, step: f32, max: f32| ((v - l) / step).round().clamp(0.0, max) as u32;
        for s in block {
            let ls = log(s.scale);
            body.push(SplatGpu {
                w: [
                    pack_11_10_11(
                        code(s.pos.x, plo.x, pstep.x, 2047.0),
                        code(s.pos.y, plo.y, pstep.y, 1023.0),
                        code(s.pos.z, plo.z, pstep.z, 2047.0),
                    ),
                    encode_rotation(s.rot),
                    pack_11_10_11(
                        code(ls.x, slo.x, sstep.x, 2047.0),
                        code(ls.y, slo.y, sstep.y, 1023.0),
                        code(ls.z, slo.z, sstep.z, 2047.0),
                    ),
                    pack_rgba8([s.colour[0], s.colour[1], s.colour[2], s.opacity]),
                ],
            });
        }
    }
    headers.extend_from_slice(&body);
    (headers, blocks as u32)
}

/// The colour-by-direction records of one chunk (splats already in their final order): per block
/// a scale record, then per splat the coefficients as signed bytes.
fn quantise_sh(splats: &[Gaussian], degree: u8) -> Vec<SplatGpu> {
    let n = ShCoeffs::count(degree);
    let per = sh_records_per_splat(degree as u32) as usize;
    let blocks = splats.len().div_ceil(SPLAT_BLOCK);
    let mut out = vec![SplatGpu::default(); blocks + splats.len() * per];
    for (b, block) in splats.chunks(SPLAT_BLOCK).enumerate() {
        let scale = block
            .iter()
            .flat_map(|s| (0..n).map(|j| s.sh.get(j).abs()))
            .fold(0.0f32, f32::max)
            .max(1e-12);
        out[b].w[0] = scale.to_bits();
        for (i, s) in block.iter().enumerate() {
            let mut bytes = [0u8; 48];
            for (j, byte) in bytes.iter_mut().enumerate().take(n) {
                *byte = ((s.sh.get(j) / scale * 127.0).round().clamp(-127.0, 127.0) as i8) as u8;
            }
            let at = blocks + (b * SPLAT_BLOCK + i) * per;
            let words: &[u32] = bytemuck::cast_slice(&bytes);
            for r in 0..per {
                out[at + r].w.copy_from_slice(&words[r * 4..r * 4 + 4]);
            }
        }
    }
    out
}

fn write(mut nodes: Vec<Node>, root_lo: Vec3, half: f32, sh_degree: u8) -> Vec<u8> {
    let mut chunks = Vec::with_capacity(nodes.len());
    let mut records: Vec<SplatGpu> = Vec::new();
    let mut sh_records: Vec<SplatGpu> = Vec::new();
    let n_leaf_splats: u64 = nodes
        .iter()
        .filter(|n| n.children.is_empty())
        .map(|n| n.splats.len() as u64)
        .sum();
    let mut heights: Vec<(u32, u32)> = Vec::new();
    let mut area_total = 0.0f64;
    let mut depth = 0;
    for (id, node) in nodes.iter_mut().enumerate() {
        let mut splats = std::mem::take(&mut node.splats);
        let (recs, blocks) = quantise(&mut splats);
        let sh_record = if sh_degree > 0 {
            let first = sh_records.len() as u32;
            sh_records.extend_from_slice(&quantise_sh(&splats, sh_degree));
            first
        } else {
            NONE
        };
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        let mut area = 0.0f64;
        for s in &splats {
            let r = Vec3::splat(3.0 * s.scale.max_element());
            lo = lo.min(s.pos - r);
            hi = hi.max(s.pos + r);
            area += s.area_unit() as f64;
        }
        if splats.is_empty() {
            (lo, hi) = (Vec3::ZERO, Vec3::ZERO);
        }
        let centre = (lo + hi) * 0.5;
        let radius = (hi - lo).length() * 0.5;
        if node.children.is_empty() {
            area_total += area;
        }
        depth = depth.max(node.level + 1);
        let body = &recs[blocks as usize * BLOCK_HEADER_RECORDS..];
        for (i, s) in body.iter().enumerate() {
            let b = i / SPLAT_BLOCK;
            let h = BlockHeader::from_records(
                &recs[b * BLOCK_HEADER_RECORDS..(b + 1) * BLOCK_HEADER_RECORDS],
            );
            let z = h.position(s.w[0]).z;
            heights.push((sortable(z), ((id as u32) << 16) | i as u32));
        }
        chunks.push(ChunkRecord {
            first_record: records.len() as u64,
            n_splats: splats.len() as u32,
            n_blocks: blocks,
            first_child: node.children.first().map_or(NONE, |&c| c as u32),
            n_children: node.children.len() as u32,
            parent: if node.parent == usize::MAX {
                NONE
            } else {
                node.parent as u32
            },
            level: node.level,
            centre: centre.to_array(),
            radius,
            area_unit: area as f32,
            error: node.error,
            sh_record,
            sh_degree: sh_degree as u32,
        });
        records.extend_from_slice(&recs);
    }
    heights.sort_unstable();
    let header_size = size_of::<Header>() as u64;
    let chunks_offset = header_size;
    let records_offset =
        (chunks_offset + (chunks.len() * size_of::<ChunkRecord>()) as u64).next_multiple_of(16);
    let height_offset = (records_offset + records.len() as u64 * 16).next_multiple_of(16);
    let sh_offset = (height_offset + heights.len() as u64 * 4).next_multiple_of(16);
    let total = sh_offset + sh_records.len() as u64 * 16;
    let hi = root_lo + Vec3::splat(2.0 * half);
    let header = Header {
        magic: MAGIC,
        version: VERSION,
        n_chunks: chunks.len() as u32,
        n_splats: n_leaf_splats,
        n_records: records.len() as u64,
        chunks_offset,
        records_offset,
        height_offset,
        height_len: heights.len() as u64,
        bounds_lo: root_lo.to_array(),
        root: 0,
        bounds_hi: hi.to_array(),
        depth,
        area_total: area_total as f32,
        sh_degree: sh_degree as u32,
        sh_offset,
        n_sh_records: sh_records.len() as u64,
        _reserved: [0; 2],
    };
    let mut out = vec![0u8; total as usize];
    out[..header_size as usize].copy_from_slice(bytemuck::bytes_of(&header));
    let c = bytemuck::cast_slice::<ChunkRecord, u8>(&chunks);
    out[chunks_offset as usize..chunks_offset as usize + c.len()].copy_from_slice(c);
    let r = bytemuck::cast_slice::<SplatGpu, u8>(&records);
    out[records_offset as usize..records_offset as usize + r.len()].copy_from_slice(r);
    let order: Vec<u32> = heights.iter().map(|&(_, e)| e).collect();
    let o = bytemuck::cast_slice::<u32, u8>(&order);
    out[height_offset as usize..height_offset as usize + o.len()].copy_from_slice(o);
    let sh = bytemuck::cast_slice::<SplatGpu, u8>(&sh_records);
    out[sh_offset as usize..sh_offset as usize + sh.len()].copy_from_slice(sh);
    out
}

/// Writes a cloud file as the memory map expects it: a new file beside the destination, flushed,
/// then renamed over it — a mapped cloud is never modified in place (`SplatCloud::open`).
pub fn write_cloud(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

/// An `f32` as a `u32` that sorts in the same order.
#[inline]
pub fn sortable(v: f32) -> u32 {
    let b = v.to_bits();
    if b & 0x8000_0000 != 0 {
        !b
    } else {
        b | 0x8000_0000
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::format::SplatCloud;
    use super::*;
    use crate::math::Rng;

    pub(crate) fn random_cloud(n: usize, seed: u64) -> Vec<Gaussian> {
        let mut rng = Rng::new(seed);
        (0..n)
            .map(|_| {
                let (x, y) = (rng.range(-2000.0, 2000.0), rng.range(-2000.0, 2000.0));
                let z = 80.0 * (x * 0.003).sin() * (y * 0.002).cos() + rng.normal() * 3.0;
                Gaussian {
                    pos: Vec3::new(x, y, z),
                    rot: rng.quat(),
                    scale: Vec3::new(
                        rng.range(1.0, 6.0),
                        rng.range(1.0, 6.0),
                        rng.range(0.2, 1.0),
                    ),
                    colour: [rng.f32(), rng.f32(), rng.f32()],
                    opacity: rng.range(0.2, 1.0),
                    sh: super::super::ShCoeffs::NONE,
                }
            })
            .collect()
    }

    #[test]
    fn eigen_decomposition_reconstructs() {
        let mut rng = Rng::new(3);
        for _ in 0..200 {
            let g = Gaussian {
                pos: Vec3::ZERO,
                rot: rng.quat(),
                scale: Vec3::new(
                    rng.range(0.1, 5.0),
                    rng.range(0.1, 5.0),
                    rng.range(0.1, 5.0),
                ),
                colour: [0.0; 3],
                opacity: 1.0,
                sh: super::super::ShCoeffs::NONE,
            };
            let c = super::super::covariance(g.rot, g.scale);
            let m = [
                [c[0] as f64, c[1] as f64, c[2] as f64],
                [c[1] as f64, c[3] as f64, c[4] as f64],
                [c[2] as f64, c[4] as f64, c[5] as f64],
            ];
            let (vals, vecs) = eigen_sym3(m);
            for i in 0..3 {
                for j in 0..3 {
                    let r: f64 = (0..3).map(|k| vecs[i][k] * vals[k] * vecs[j][k]).sum();
                    assert!((r - m[i][j]).abs() < 1e-4, "{r} vs {}", m[i][j]);
                }
            }
        }
    }

    #[test]
    fn a_built_cloud_reads_back_with_its_tree_and_bounds() {
        let src = random_cloud(30_000, 1);
        let bytes = build(
            src.clone(),
            &BuildOptions {
                leaf_max: 2048,
                max_depth: 21,
            },
        );
        let cloud = SplatCloud::from_bytes(&bytes).unwrap();
        let h = cloud.header;
        assert_eq!(h.n_splats, 30_000);
        assert!(h.n_chunks > 10);
        let chunks = cloud.chunks();
        let leaves: u64 = chunks
            .iter()
            .filter(|c| c.is_leaf())
            .map(|c| c.n_splats as u64)
            .sum();
        assert_eq!(leaves, 30_000);
        for (i, c) in chunks.iter().enumerate() {
            assert!(c.n_splats as usize <= 2048, "chunk {i}");
            for k in c.children() {
                assert_eq!(chunks[k as usize].parent, i as u32);
                assert_eq!(chunks[k as usize].level, c.level + 1);
                assert!(c.error >= chunks[k as usize].error);
            }
            if c.is_leaf() {
                assert_eq!(c.error, 0.0);
            } else {
                assert!(c.error > 0.0);
                let below: u32 = c.children().map(|k| chunks[k as usize].n_splats).sum();
                assert!(c.n_splats < below, "a parent is coarser than its children");
            }
        }
        let root = cloud.root();
        assert_eq!(chunks[root as usize].level, 0);
        let leaf = chunks.iter().position(|c| c.is_leaf()).unwrap() as u32;
        let g = cloud.decode(leaf, 0);
        let nearest = src
            .iter()
            .map(|s| (s.pos - g.pos).length())
            .fold(f32::MAX, f32::min);
        assert!(nearest < 1.5, "{nearest}");
        let order = cloud.height_order();
        assert_eq!(
            order.len() as u64,
            chunks.iter().map(|c| c.n_splats as u64).sum::<u64>()
        );
        let z = |e: u32| cloud.decode(e >> 16, e & 0xFFFF).pos.z;
        assert!(order.windows(2).all(|w| z(w[0]) <= z(w[1])));
    }

    #[test]
    fn view_dependent_colour_survives_the_file() {
        let mut rng = Rng::new(21);
        let src: Vec<Gaussian> = (0..3000)
            .map(|i| {
                let mut v = [0.0f32; SH_REST];
                for x in v.iter_mut() {
                    *x = rng.range(-0.3, 0.3);
                }
                Gaussian {
                    pos: Vec3::new(i as f32 * 3.0, (i % 7) as f32 * 2.0, 0.0),
                    rot: Quat::IDENTITY,
                    scale: Vec3::new(1.0, 1.0, 0.2),
                    colour: [0.5; 3],
                    opacity: 0.9,
                    sh: ShCoeffs::from_f32(3, &v),
                }
            })
            .collect();
        let bytes = build(
            src.clone(),
            &BuildOptions {
                leaf_max: 1024,
                max_depth: 21,
            },
        );
        let cloud = SplatCloud::from_bytes(&bytes).unwrap();
        assert_eq!(cloud.header.sh_degree, 3);
        let leaf = (0..cloud.header.n_chunks)
            .find(|&c| cloud.chunk(c).is_leaf())
            .unwrap();
        assert_eq!(
            cloud.chunk_sh_records(leaf).len() as u32,
            cloud.chunk(leaf).sh_records()
        );
        for i in (0..cloud.chunk(leaf).n_splats).step_by(37) {
            let g = cloud.decode(leaf, i);
            let s = src
                .iter()
                .min_by(|a, b| {
                    (a.pos - g.pos)
                        .length()
                        .total_cmp(&(b.pos - g.pos).length())
                })
                .unwrap();
            assert!((s.pos - g.pos).length() < 0.5);
            for j in 0..SH_REST {
                assert!(
                    (g.sh.get(j) - s.sh.get(j)).abs() < 0.01,
                    "coefficient {j}: {} vs {}",
                    g.sh.get(j),
                    s.sh.get(j)
                );
            }
            let d = Vec3::new(0.3, -0.5, 0.81).normalize_or_zero();
            let (a, b) = (g.colour_towards(d), s.colour_towards(d));
            assert!((a[0] - b[0]).abs() < 0.05, "{a:?} {b:?}");
        }
        assert!(cloud.decode_sh(cloud.root(), 0).degree == 3);
    }

    #[test]
    fn a_written_cloud_maps_back() {
        let bytes = build(
            random_cloud(5_000, 4),
            &BuildOptions {
                leaf_max: 1024,
                max_depth: 21,
            },
        );
        let dir = std::env::temp_dir().join(format!("lince-world-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cloud.lwsplat");
        write_cloud(&path, &bytes).unwrap();
        let mapped = SplatCloud::open(&path).unwrap();
        assert_eq!(mapped.bytes(), &bytes[..]);
        assert_eq!(mapped.header.n_splats, 5_000);
        let g = mapped.decode(mapped.root(), 0);
        assert!(g.opacity > 0.0);
        drop(mapped);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn merged_levels_keep_colour_and_coverage() {
        let mut rng = Rng::new(2);
        let src: Vec<Gaussian> = (0..20_000)
            .map(|_| Gaussian {
                pos: Vec3::new(rng.range(0.0, 1000.0), rng.range(0.0, 1000.0), 0.0),
                rot: Quat::IDENTITY,
                scale: Vec3::new(4.0, 4.0, 0.5),
                colour: [0.8, 0.4, 0.2],
                opacity: 0.6,
                sh: super::super::ShCoeffs::NONE,
            })
            .collect();
        let bytes = build(
            src,
            &BuildOptions {
                leaf_max: 1024,
                max_depth: 21,
            },
        );
        let cloud = SplatCloud::from_bytes(&bytes).unwrap();
        let root = cloud.root();
        let rc = cloud.chunk(root);
        let mut colour = [0.0f32; 3];
        for i in 0..rc.n_splats {
            let g = cloud.decode(root, i);
            for k in 0..3 {
                colour[k] += g.colour[k] / rc.n_splats as f32;
            }
        }
        assert!(
            (colour[0] - 0.8).abs() < 0.02 && (colour[1] - 0.4).abs() < 0.02,
            "{colour:?}"
        );
        let mass = |c: u32| {
            (0..cloud.chunk(c).n_splats)
                .map(|i| {
                    let g = cloud.decode(c, i);
                    g.opacity * g.area_unit()
                })
                .sum::<f32>()
        };
        let leaves: f32 = (0..cloud.header.n_chunks)
            .filter(|&c| cloud.chunk(c).is_leaf())
            .map(mass)
            .sum();
        let r = mass(root) / leaves;
        assert!(r > 0.3 && r < 1.5, "{r}");
    }
}
