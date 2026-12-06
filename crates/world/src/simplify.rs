//! Detail chains for meshes (`02e` §11.2 "optimise meshes"; C9.2 "mesh LOD by projected error").
//!
//! Quadric error metrics with half-edge collapses: a vertex is only ever moved onto one of its
//! neighbours, so every level indexes the same vertices and the whole chain costs one vertex range
//! plus an index list per level. Collapses that would flip a triangle are refused; boundary edges
//! carry a perpendicular plane so open borders keep their outline; vertices shared by an attribute
//! seam (the same position with another normal or uv) stay put. Collapses stop when a vertex's
//! root-mean-square distance to the planes it accumulated would pass the allowed error. Each
//! level's error is then measured: the largest distance from its triangles' centres to the full
//! mesh (a one-sided Hausdorff distance, sampled), so the detail rule compares a true distance.

use crate::math::Vec3;
use std::collections::{BinaryHeap, HashMap};

/// A symmetric 4 × 4 quadric `[a², ab, ac, ad, b², bc, bd, c², cd, d²]` and the sum of its planes'
/// weights.
#[derive(Clone, Copy, Debug, Default)]
struct Quadric([f64; 10], f64);

impl Quadric {
    fn plane(n: Vec3, d: f32, w: f64) -> Quadric {
        let (a, b, c, d) = (n.x as f64, n.y as f64, n.z as f64, d as f64);
        Quadric(
            [
                a * a * w,
                a * b * w,
                a * c * w,
                a * d * w,
                b * b * w,
                b * c * w,
                b * d * w,
                c * c * w,
                c * d * w,
                d * d * w,
            ],
            w,
        )
    }

    fn add(&mut self, o: &Quadric) {
        for i in 0..10 {
            self.0[i] += o.0[i];
        }
        self.1 += o.1;
    }

    /// Root-mean-square distance of `p` to the planes.
    fn rms(&self, p: Vec3) -> f64 {
        (self.eval(p).max(0.0) / self.1.max(1e-30)).sqrt()
    }

    fn eval(&self, p: Vec3) -> f64 {
        let (x, y, z) = (p.x as f64, p.y as f64, p.z as f64);
        let q = &self.0;
        q[0] * x * x
            + 2.0 * q[1] * x * y
            + 2.0 * q[2] * x * z
            + 2.0 * q[3] * x
            + q[4] * y * y
            + 2.0 * q[5] * y * z
            + 2.0 * q[6] * y
            + q[7] * z * z
            + 2.0 * q[8] * z
            + q[9]
    }
}

/// One level of a chain: its indices and error.
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    pub indices: Vec<u32>,
    pub error: f32,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Candidate {
    cost: std::cmp::Reverse<u64>,
    from: u32,
    to: u32,
    version: u32,
}

/// Simplifies `indices` over `positions` towards each of `targets` (triangle counts, decreasing),
/// returning one level per target reached. Stops early if `max_error` would be exceeded.
pub fn chain(positions: &[Vec3], indices: &[u32], targets: &[usize], max_error: f32) -> Vec<Level> {
    protected_chain(positions, indices, targets, max_error, &[], false, None)
}

/// [`chain`] with vertices that must stay where they are: `pinned[i]` true keeps vertex `i` (a
/// field brick's border, shared with its neighbours; the rim of a protected opening). A vertex
/// past the end of `pinned` is free. Collapses onto a pinned vertex are still allowed.
pub fn chain_locked(
    positions: &[Vec3],
    indices: &[u32],
    pinned: &[bool],
    targets: &[usize],
    max_error: f32,
) -> Vec<Level> {
    let pins: Vec<u32> = (0..pinned.len() as u32)
        .filter(|&i| pinned[i as usize])
        .collect();
    protected_chain(positions, indices, targets, max_error, &pins, false, None)
}

/// Adds exact vertex locks (for mounts and landmarks), optionally freezes every open border,
/// and tracks the original triangle IDs of surviving faces in every snapshot.
pub fn protected_chain(
    positions: &[Vec3],
    indices: &[u32],
    targets: &[usize],
    max_error: f32,
    pins: &[u32],
    borders: bool,
    mut provenance: Option<&mut Vec<Vec<u32>>>,
) -> Vec<Level> {
    let n = positions.len();
    let mut tris: Vec<[u32; 3]> = indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| [t[0], t[1], t[2]])
        .collect();
    let mut alive = vec![true; tris.len()];
    let mut live = tris.len();
    let mut by_pos: HashMap<[u32; 3], u32> = HashMap::new();
    let mut locked = vec![false; n];
    for &pin in pins {
        if let Some(v) = locked.get_mut(pin as usize) {
            *v = true
        }
    }
    for (i, p) in positions.iter().enumerate() {
        let key = [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
        if let Some(&j) = by_pos.get(&key) {
            locked[i] = true;
            locked[j as usize] = true;
        } else {
            by_pos.insert(key, i as u32);
        }
    }
    let mut around: Vec<Vec<u32>> = vec![Vec::new(); n];
    for (t, tri) in tris.iter().enumerate() {
        for &v in tri {
            around[v as usize].push(t as u32);
        }
    }
    let mut quad = vec![Quadric::default(); n];
    let mut edges: HashMap<(u32, u32), u32> = HashMap::new();
    for tri in &tris {
        let (a, b, c) = (
            positions[tri[0] as usize],
            positions[tri[1] as usize],
            positions[tri[2] as usize],
        );
        let nrm = (b - a).cross(c - a).normalize_or_zero();
        if nrm == Vec3::ZERO {
            continue;
        }
        let q = Quadric::plane(nrm, -nrm.dot(a), 1.0);
        for &v in tri {
            quad[v as usize].add(&q);
        }
        for k in 0..3 {
            let (u, v) = (tri[k], tri[(k + 1) % 3]);
            *edges.entry((u.min(v), u.max(v))).or_insert(0) += 1;
        }
    }
    for tri in &tris {
        let (a, b, c) = (
            positions[tri[0] as usize],
            positions[tri[1] as usize],
            positions[tri[2] as usize],
        );
        let nrm = (b - a).cross(c - a).normalize_or_zero();
        for k in 0..3 {
            let (u, v) = (tri[k], tri[(k + 1) % 3]);
            if edges.get(&(u.min(v), u.max(v))) == Some(&1) {
                if borders {
                    locked[u as usize] = true;
                    locked[v as usize] = true;
                }
                let (pu, pv) = (positions[u as usize], positions[v as usize]);
                let side = (pv - pu).cross(nrm).normalize_or_zero();
                if side != Vec3::ZERO {
                    let q = Quadric::plane(side, -side.dot(pu), 10.0);
                    quad[u as usize].add(&q);
                    quad[v as usize].add(&q);
                }
            }
        }
    }
    let mut version = vec![0u32; n];
    let mut remap: Vec<u32> = (0..n as u32).collect();
    let mut heap = BinaryHeap::new();
    let cost_of = |quad: &[Quadric], from: u32, to: u32| {
        let mut q = quad[from as usize];
        q.add(&quad[to as usize]);
        q.eval(positions[to as usize]).max(0.0)
    };
    let push = |heap: &mut BinaryHeap<Candidate>,
                quad: &[Quadric],
                version: &[u32],
                locked: &[bool],
                from: u32,
                to: u32| {
        if from == to || locked[from as usize] {
            return;
        }
        let c = cost_of(quad, from, to);
        heap.push(Candidate {
            cost: std::cmp::Reverse(c.to_bits()),
            from,
            to,
            version: version[from as usize],
        });
    };
    for tri in &tris {
        for k in 0..3 {
            let (u, v) = (tri[k], tri[(k + 1) % 3]);
            push(&mut heap, &quad, &version, &locked, u, v);
            push(&mut heap, &quad, &version, &locked, v, u);
        }
    }
    let mut levels = Vec::new();
    let mut worst = 0.0f64;
    let (mut ring_u, mut ring_v, mut neighbours) = (Vec::new(), Vec::new(), Vec::new());
    let mut target_iter = targets.iter().peekable();
    let snapshot = |tris: &[[u32; 3]], alive: &[bool]| -> Vec<u32> {
        tris.iter()
            .zip(alive)
            .filter(|(_, a)| **a)
            .flat_map(|(t, _)| t.iter().copied())
            .collect()
    };
    while let Some(&&target) = target_iter.peek() {
        if live <= target {
            if let Some(ids) = provenance.as_deref_mut() {
                ids.push(
                    alive
                        .iter()
                        .enumerate()
                        .filter_map(|(i, &a)| a.then_some(i as u32))
                        .collect(),
                );
            }
            levels.push(Level {
                indices: snapshot(&tris, &alive),
                error: worst.sqrt() as f32,
            });
            target_iter.next();
            continue;
        }
        let Some(c) = heap.pop() else { break };
        let (from, to) = (c.from, c.to);
        if c.version != version[from as usize]
            || remap[from as usize] != from
            || remap[to as usize] != to
        {
            continue;
        }
        let cost = f64::from_bits(c.cost.0);
        let now = cost_of(&quad, from, to);
        if now > cost * 1.0001 + 1e-12 {
            push(&mut heap, &quad, &version, &locked, from, to);
            continue;
        }
        let mut merged = quad[from as usize];
        merged.add(&quad[to as usize]);
        if merged.rms(positions[to as usize]) as f32 > max_error {
            continue;
        }
        let ring = |v: u32, r: &mut Vec<u32>| {
            r.clear();
            r.extend(
                around[v as usize]
                    .iter()
                    .filter(|&&t| alive[t as usize])
                    .flat_map(|&t| tris[t as usize])
                    .filter(|&x| x != v),
            );
            r.sort_unstable();
            r.dedup();
        };
        ring(from, &mut ring_u);
        ring(to, &mut ring_v);
        let shared = ring_u
            .iter()
            .filter(|x| ring_v.binary_search(x).is_ok())
            .count();
        let on_edge = around[from as usize]
            .iter()
            .filter(|&&t| alive[t as usize] && tris[t as usize].contains(&to))
            .count();
        if shared != on_edge {
            continue;
        }
        let pt = positions[to as usize];
        let mut flips = false;
        for &t in &around[from as usize] {
            if !alive[t as usize] {
                continue;
            }
            let tri = tris[t as usize];
            if tri.contains(&to) {
                continue;
            }
            let p = tri.map(|v| positions[v as usize]);
            let before = (p[1] - p[0]).cross(p[2] - p[0]);
            if before.length_squared() == 0.0 {
                continue;
            }
            let q = tri.map(|v| if v == from { pt } else { positions[v as usize] });
            let after = (q[1] - q[0]).cross(q[2] - q[0]);
            if after.dot(before) <= 0.25 * after.length() * before.length()
                || after.length_squared() < before.length_squared() * 1e-6
            {
                flips = true;
                break;
            }
        }
        if flips {
            continue;
        }
        remap[from as usize] = to;
        worst = worst.max(merged.rms(positions[to as usize]).powi(2));
        let moved: Vec<u32> = std::mem::take(&mut around[from as usize]);
        for t in moved {
            let ti = t as usize;
            if !alive[ti] {
                continue;
            }
            if tris[ti].contains(&to) {
                alive[ti] = false;
                live -= 1;
                continue;
            }
            for v in tris[ti].iter_mut() {
                if *v == from {
                    *v = to;
                }
            }
            around[to as usize].push(t);
        }
        let qf = quad[from as usize];
        quad[to as usize].add(&qf);
        version[to as usize] += 1;
        neighbours.clear();
        neighbours.extend(
            around[to as usize]
                .iter()
                .filter(|&&t| alive[t as usize])
                .flat_map(|&t| tris[t as usize])
                .filter(|&v| v != to),
        );
        neighbours.sort_unstable();
        neighbours.dedup();
        for &v in &neighbours {
            push(&mut heap, &quad, &version, &locked, to, v);
            push(&mut heap, &quad, &version, &locked, v, to);
        }
    }
    levels
}

/// The usual chain: full detail, then halves down to `min_triangles`, at most `max_levels` levels
/// in all (the first is the input). Errors are in the units of `positions`.
pub fn lod_chain(
    positions: &[Vec3],
    indices: &[u32],
    max_levels: usize,
    min_triangles: usize,
) -> Vec<Level> {
    let n = indices.len() / 3;
    let mut targets = Vec::new();
    let mut t = n / 2;
    while targets.len() + 1 < max_levels && t >= min_triangles {
        targets.push(t);
        t /= 2;
    }
    let size = crate::mesh::Sphere::around(positions.iter().copied())
        .radius
        .max(1e-6);
    let mut levels = vec![Level {
        indices: indices.to_vec(),
        error: 0.0,
    }];
    levels.extend(chain(positions, indices, &targets, size * 0.05));
    levels.dedup_by(|b, a| b.indices.len() * 10 > a.indices.len() * 9);
    if levels.len() > 1 {
        let full = crate::bvh::TriBvh::build(
            indices
                .as_chunks::<3>()
                .0
                .iter()
                .map(|t| {
                    [
                        positions[t[0] as usize],
                        positions[t[1] as usize],
                        positions[t[2] as usize],
                    ]
                })
                .collect(),
        );
        let mut floor = 0.0f32;
        for l in levels.iter_mut().skip(1) {
            let mut worst = 0.0f32;
            for t in l.indices.as_chunks::<3>().0 {
                let c = (positions[t[0] as usize]
                    + positions[t[1] as usize]
                    + positions[t[2] as usize])
                    * (1.0 / 3.0);
                let hit = full
                    .nearest(c, size * 0.1)
                    .or_else(|| full.nearest(c, f32::MAX));
                if let Some(hit) = hit {
                    worst = worst.max(hit.distance);
                }
            }
            floor = floor.max(worst).max(l.error.min(worst * 4.0));
            l.error = floor;
        }
    }
    levels
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A closed sphere: `rings − 1` rings of `segments` vertices and one vertex at each pole, all
    /// shared; front faces outward by the winding rule.
    pub(crate) fn sphere(rings: u32, segments: u32, r: f32) -> (Vec<Vec3>, Vec<u32>) {
        let mut p = vec![Vec3::new(0.0, 0.0, r)];
        for i in 1..rings {
            let th = std::f32::consts::PI * i as f32 / rings as f32;
            for j in 0..segments {
                let ph = std::f32::consts::TAU * j as f32 / segments as f32;
                p.push(Vec3::new(th.sin() * ph.cos(), th.sin() * ph.sin(), th.cos()) * r);
            }
        }
        p.push(Vec3::new(0.0, 0.0, -r));
        let south = p.len() as u32 - 1;
        let ring = |i: u32, j: u32| 1 + (i - 1) * segments + j % segments;
        let mut idx = Vec::new();
        let tri = |a: u32, b: u32, c: u32, idx: &mut Vec<u32>| {
            let n = (p[b as usize] - p[a as usize]).cross(p[c as usize] - p[a as usize]);
            let centre = p[a as usize] + p[b as usize] + p[c as usize];
            if n.dot(centre) >= 0.0 {
                idx.extend_from_slice(&[a, b, c])
            } else {
                idx.extend_from_slice(&[a, c, b])
            }
        };
        for j in 0..segments {
            tri(0, ring(1, j), ring(1, j + 1), &mut idx);
            tri(south, ring(rings - 1, j + 1), ring(rings - 1, j), &mut idx);
        }
        for i in 1..rings - 1 {
            for j in 0..segments {
                let (a, b, c, d) = (
                    ring(i, j),
                    ring(i, j + 1),
                    ring(i + 1, j + 1),
                    ring(i + 1, j),
                );
                tri(a, d, c, &mut idx);
                tri(a, c, b, &mut idx);
            }
        }
        (p, idx)
    }

    #[test]
    fn a_chain_halves_and_its_errors_bound_the_surface() {
        let (p, idx) = sphere(40, 80, 100.0);
        let levels = lod_chain(&p, &idx, 4, 64);
        assert_eq!(
            levels.len(),
            4,
            "{:?}",
            levels
                .iter()
                .map(|l| l.indices.len() / 3)
                .collect::<Vec<_>>()
        );
        let full = idx.len() / 3;
        for (k, l) in levels.iter().enumerate().skip(1) {
            let tris = l.indices.len() / 3;
            assert!(
                tris <= full >> k && tris > full >> (k + 2),
                "level {k}: {tris}"
            );
            assert!(l.error >= levels[k - 1].error);
            for t in l.indices.as_chunks::<3>().0 {
                let c = (p[t[0] as usize] + p[t[1] as usize] + p[t[2] as usize]) * (1.0 / 3.0);
                assert!(
                    100.0 - c.length() <= l.error + 1.0,
                    "level {k}: {} > {}",
                    100.0 - c.length(),
                    l.error
                );
                let n = (p[t[1] as usize] - p[t[0] as usize])
                    .cross(p[t[2] as usize] - p[t[0] as usize]);
                assert!(n.dot(c) > 0.0, "no flipped triangle");
            }
        }
        assert!(levels[3].error < 10.0);
    }

    #[test]
    fn seams_and_borders_hold() {
        let mut p = Vec::new();
        for j in 0..=20 {
            for i in 0..=20 {
                p.push(Vec3::new(
                    i as f32,
                    j as f32,
                    ((i * 7 + j * 3) % 5) as f32 * 0.01,
                ));
            }
        }
        let mut idx = Vec::new();
        for j in 0..20u32 {
            for i in 0..20u32 {
                let a = j * 21 + i;
                idx.extend_from_slice(&[a, a + 1, a + 22, a, a + 22, a + 21]);
            }
        }
        let levels = chain(&p, &idx, &[200], 1.0);
        let l = &levels[0];
        let corner_used = |v: u32| l.indices.contains(&v);
        for c in [0, 20, 420, 440] {
            assert!(corner_used(c), "corner {c} survives");
        }
    }
}
