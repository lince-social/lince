//! A bounding-volume hierarchy over triangles (`02e` §11.1 `TriMeshBvh`): collision of the camera's
//! sphere with models, and picking rays. Built once per model at import, immutable, shared.
//!
//! Binned surface-area heuristic over triangle centroids (12 bins per axis), leaves of at most 4
//! triangles; nodes in one array, the second child following the first's subtree.

use crate::math::Vec3;

const LEAF: usize = 4;
const BINS: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Node {
    lo: Vec3,
    hi: Vec3,
    /// Leaf: first triangle. Inner: index of the second child (the first follows this node).
    index: u32,
    /// Triangles in a leaf; 0 for an inner node.
    count: u32,
}

/// A triangle BVH in the model's coordinates.
#[derive(Clone, Debug, Default)]
pub struct TriBvh {
    nodes: Vec<Node>,
    tris: Vec<[Vec3; 3]>,
}

/// The nearest point of a surface to a query.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    pub point: Vec3,
    pub distance: f32,
    /// From the surface towards the query point (or the face normal when they coincide).
    pub normal: Vec3,
    /// The front normal of the triangle touched (by the winding rule).
    pub face: Vec3,
}

fn bounds(t: &[Vec3; 3]) -> (Vec3, Vec3) {
    (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]))
}

fn area(lo: Vec3, hi: Vec3) -> f32 {
    let d = (hi - lo).max(Vec3::ZERO);
    d.x * d.y + d.y * d.z + d.z * d.x
}

impl TriBvh {
    pub fn build(tris: Vec<[Vec3; 3]>) -> TriBvh {
        let mut bvh = TriBvh {
            nodes: Vec::with_capacity(tris.len().max(1) * 2 / LEAF + 1),
            tris,
        };
        if bvh.tris.is_empty() {
            return bvh;
        }
        let n = bvh.tris.len();
        let mut centroids: Vec<Vec3> = bvh
            .tris
            .iter()
            .map(|t| (t[0] + t[1] + t[2]) * (1.0 / 3.0))
            .collect();
        let mut order: Vec<u32> = (0..n as u32).collect();
        bvh.split(&mut order, &mut centroids, 0, n);
        let tris = std::mem::take(&mut bvh.tris);
        bvh.tris = order.iter().map(|&i| tris[i as usize]).collect();
        bvh
    }

    fn split(
        &mut self,
        order: &mut [u32],
        centroids: &mut [Vec3],
        start: usize,
        end: usize,
    ) -> usize {
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        let (mut clo, mut chi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for &i in &order[start..end] {
            let (a, b) = bounds(&self.tris[i as usize]);
            lo = lo.min(a);
            hi = hi.max(b);
            clo = clo.min(centroids[i as usize]);
            chi = chi.max(centroids[i as usize]);
        }
        let me = self.nodes.len();
        self.nodes.push(Node {
            lo,
            hi,
            index: start as u32,
            count: (end - start) as u32,
        });
        let n = end - start;
        if n <= LEAF {
            return me;
        }
        let mut best = (f32::MAX, 0usize, 0.0f32);
        for axis in 0..3 {
            let (a, b) = (clo[axis], chi[axis]);
            if b - a <= 1e-12 {
                continue;
            }
            let mut bins = [(0usize, Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)); BINS];
            for &i in &order[start..end] {
                let k = (((centroids[i as usize][axis] - a) / (b - a) * BINS as f32) as usize)
                    .min(BINS - 1);
                let (tlo, thi) = bounds(&self.tris[i as usize]);
                bins[k].0 += 1;
                bins[k].1 = bins[k].1.min(tlo);
                bins[k].2 = bins[k].2.max(thi);
            }
            for cut in 1..BINS {
                let (mut nl, mut ll, mut lh) = (0, Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                let (mut nr, mut rl, mut rh) = (0, Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                for (k, bin) in bins.iter().enumerate() {
                    if bin.0 == 0 {
                        continue;
                    }
                    if k < cut {
                        nl += bin.0;
                        ll = ll.min(bin.1);
                        lh = lh.max(bin.2);
                    } else {
                        nr += bin.0;
                        rl = rl.min(bin.1);
                        rh = rh.max(bin.2);
                    }
                }
                if nl == 0 || nr == 0 {
                    continue;
                }
                let cost = nl as f32 * area(ll, lh) + nr as f32 * area(rl, rh);
                if cost < best.0 {
                    best = (cost, axis, a + (b - a) * cut as f32 / BINS as f32);
                }
            }
        }
        let mid = if best.0 < f32::MAX {
            let (axis, at) = (best.1, best.2);
            let slice = &mut order[start..end];
            let mut i = 0;
            let mut j = slice.len();
            while i < j {
                if centroids[slice[i] as usize][axis] < at {
                    i += 1;
                } else {
                    j -= 1;
                    slice.swap(i, j);
                }
            }
            start + i
        } else {
            start + n / 2
        };
        let mid = if mid == start || mid == end {
            start + n / 2
        } else {
            mid
        };
        self.nodes[me].count = 0;
        self.split(order, centroids, start, mid);
        let second = self.split(order, centroids, mid, end);
        self.nodes[me].index = second as u32;
        me
    }

    pub fn triangles(&self) -> usize {
        self.tris.len()
    }

    /// The model's bounds, if it has triangles.
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        self.nodes.first().map(|n| (n.lo, n.hi))
    }

    /// The nearest surface point within `max_distance` of `p`.
    pub fn nearest(&self, p: Vec3, max_distance: f32) -> Option<Contact> {
        if self.nodes.is_empty() {
            return None;
        }
        let mut best: Option<Contact> = None;
        let mut limit = max_distance;
        let mut stack = vec![0usize];
        while let Some(i) = stack.pop() {
            let node = self.nodes[i];
            let q = p.max(node.lo).min(node.hi);
            if (q - p).length_squared() > limit * limit {
                continue;
            }
            if node.count > 0 {
                for t in &self.tris[node.index as usize..(node.index + node.count) as usize] {
                    let c = closest_on_triangle(p, t);
                    let d = (c - p).length();
                    if d <= limit {
                        limit = d;
                        let face = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
                        let normal = if d > 1e-6 { (p - c) * (1.0 / d) } else { face };
                        best = Some(Contact {
                            point: c,
                            distance: d,
                            normal,
                            face,
                        });
                    }
                }
            } else {
                let (a, b) = (i + 1, node.index as usize);
                let da = (p.max(self.nodes[a].lo).min(self.nodes[a].hi) - p).length_squared();
                let db = (p.max(self.nodes[b].lo).min(self.nodes[b].hi) - p).length_squared();
                if da <= db {
                    stack.push(b);
                    stack.push(a);
                } else {
                    stack.push(a);
                    stack.push(b);
                }
            }
        }
        best
    }

    /// The first hit of a ray (`dir` unit length) within `t_max`: distance and face normal.
    pub fn ray(&self, origin: Vec3, dir: Vec3, t_max: f32) -> Option<(f32, Vec3)> {
        if self.nodes.is_empty() {
            return None;
        }
        let inv = Vec3::new(1.0 / dir.x, 1.0 / dir.y, 1.0 / dir.z);
        let mut best: Option<(f32, Vec3)> = None;
        let mut limit = t_max;
        let mut stack = vec![0usize];
        while let Some(i) = stack.pop() {
            let node = self.nodes[i];
            if !slab(origin, inv, node.lo, node.hi, limit) {
                continue;
            }
            if node.count > 0 {
                for t in &self.tris[node.index as usize..(node.index + node.count) as usize] {
                    if let Some(d) = ray_triangle(origin, dir, t)
                        && d < limit
                    {
                        limit = d;
                        best = Some((d, (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero()));
                    }
                }
            } else {
                stack.push(node.index as usize);
                stack.push(i + 1);
            }
        }
        best
    }
}

/// Whether a ray meets a box before `t_max`.
pub fn slab(origin: Vec3, inv: Vec3, lo: Vec3, hi: Vec3, t_max: f32) -> bool {
    let mut t0 = 0.0f32;
    let mut t1 = t_max;
    for a in 0..3 {
        let (o, iv) = (origin[a], inv[a]);
        let (mut n, mut f) = ((lo[a] - o) * iv, (hi[a] - o) * iv);
        if n > f {
            std::mem::swap(&mut n, &mut f);
        }
        if n.is_nan() || f.is_nan() {
            if o < lo[a] || o > hi[a] {
                return false;
            }
            continue;
        }
        t0 = t0.max(n);
        t1 = t1.min(f);
        if t0 > t1 {
            return false;
        }
    }
    true
}

/// Möller–Trumbore, both sides.
pub fn ray_triangle(o: Vec3, d: Vec3, t: &[Vec3; 3]) -> Option<f32> {
    let e1 = t[1] - t[0];
    let e2 = t[2] - t[0];
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - t[0];
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let dist = e2.dot(q) * inv;
    (dist >= 0.0).then_some(dist)
}

/// The point of a triangle nearest to `p` (Ericson, Real-Time Collision Detection 5.1.5).
pub fn closest_on_triangle(p: Vec3, t: &[Vec3; 3]) -> Vec3 {
    let (a, b, c) = (t[0], t[1], t[2]);
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let denom = 1.0 / (va + vb + vc);
    let v = vb * denom;
    let w = vc * denom;
    a + ab * v + ac * w
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Rng;

    fn soup(n: usize, seed: u64) -> Vec<[Vec3; 3]> {
        let mut rng = Rng::new(seed);
        (0..n)
            .map(|_| {
                let c = Vec3::new(
                    rng.range(-100.0, 100.0),
                    rng.range(-100.0, 100.0),
                    rng.range(-100.0, 100.0),
                );
                let r = |rng: &mut Rng| {
                    Vec3::new(
                        rng.range(-3.0, 3.0),
                        rng.range(-3.0, 3.0),
                        rng.range(-3.0, 3.0),
                    )
                };
                [c + r(&mut rng), c + r(&mut rng), c + r(&mut rng)]
            })
            .collect()
    }

    #[test]
    fn nearest_and_rays_agree_with_brute_force() {
        let tris = soup(2000, 1);
        let bvh = TriBvh::build(tris.clone());
        assert_eq!(bvh.triangles(), 2000);
        let mut rng = Rng::new(2);
        for _ in 0..300 {
            let p = Vec3::new(
                rng.range(-120.0, 120.0),
                rng.range(-120.0, 120.0),
                rng.range(-120.0, 120.0),
            );
            let brute = tris
                .iter()
                .map(|t| (closest_on_triangle(p, t) - p).length())
                .fold(f32::MAX, f32::min);
            let got = bvh.nearest(p, 1e9).unwrap();
            assert!(
                (got.distance - brute).abs() < 1e-3,
                "{} vs {brute}",
                got.distance
            );
            assert!(bvh.nearest(p, brute * 0.5).is_none() || brute < 1e-3);
            let dir = Vec3::new(rng.normal(), rng.normal(), rng.normal()).normalize_or_zero();
            let brute_ray = tris
                .iter()
                .filter_map(|t| ray_triangle(p, dir, t))
                .fold(f32::MAX, f32::min);
            match bvh.ray(p, dir, 1e9) {
                Some((t, _)) => assert!((t - brute_ray).abs() < 1e-3),
                None => assert_eq!(brute_ray, f32::MAX),
            }
        }
    }

    #[test]
    fn closest_point_regions() {
        let t = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::new(0.0, 10.0, 0.0),
        ];
        assert_eq!(closest_on_triangle(Vec3::new(-5.0, -5.0, 1.0), &t), t[0]);
        assert!(
            (closest_on_triangle(Vec3::new(2.0, 2.0, 5.0), &t) - Vec3::new(2.0, 2.0, 0.0)).length()
                < 1e-5
        );
        assert!(
            (closest_on_triangle(Vec3::new(5.0, -3.0, 0.0), &t) - Vec3::new(5.0, 0.0, 0.0))
                .length()
                < 1e-5
        );
        let c = closest_on_triangle(Vec3::new(10.0, 10.0, 0.0), &t);
        assert!((c - Vec3::new(5.0, 5.0, 0.0)).length() < 1e-5);
    }
}
