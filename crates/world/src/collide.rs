//! Camera collision and picking rays against the world's static geometry (`05g` §15, C9.6, `02e`
//! §10.2 and §11.2): slab bodies and room proxies as oriented boxes, models through their triangle
//! BVHs, the ground (the canvas plane lifted by the terrain's effects).
//!
//! A [`Colliders`] value is an immutable snapshot, replaced when static geometry changes and
//! shared with whoever moves the camera (the Stage, or Dynamics: `05g` §15 puts the sphere's slide
//! on the physics thread). The camera is a sphere of [`CAMERA_RADIUS`] units that slides along
//! what it meets (at most three corrections per sub-step); a camera that starts inside geometry is
//! pushed out; failing that, [`Colliders::clear_spot`] searches 32 positions backwards and upwards
//! (C9.6) and the caller keeps edit mode with the product's notice when none is free.

use crate::bvh::TriBvh;
use crate::math::{DVec3, Quat, Vec3};
use crate::mesh::Meshes;
use crate::terrain::Field;
use crate::world::{ObjectKind, Pose, World};
use std::sync::Arc;

/// The camera's collision sphere (the product's: 8 units).
pub const CAMERA_RADIUS: f32 = 8.0;
/// Corrections per sub-step of a slide (`02e` §11.2: ≤ 3 iterations).
pub const SLIDE_ITERATIONS: usize = 3;
/// Candidate positions tried when a camera cannot be pushed out (C9.6).
pub const CLEAR_CANDIDATES: usize = 32;
/// The notice when no clear position exists (the product's text, `05g` §15).
pub const NO_CLEAR_POSITION: &str =
    "No clear flight position. Move out of the object before leaving edit mode.";

/// An oriented box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Obb {
    pub centre: DVec3,
    pub rot: Quat,
    pub half: Vec3,
}

/// A model's triangles under a pose (uniform scale: the largest of the pose's).
#[derive(Clone, Debug)]
pub struct MeshCollider {
    pub bvh: Arc<TriBvh>,
    pub pose: Pose,
    /// Whose it is, for picking (a model placement's pid); `None` for an anonymous one.
    pub tag: Option<u128>,
    centre: DVec3,
    radius: f64,
}

/// What a ray meets first ([`Colliders::ray_hit`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayHit {
    /// Its distance along the ray.
    pub t: f64,
    /// The tag of the model it met; `None` for a box, the ground or an anonymous model.
    pub tag: Option<u128>,
}

/// What a sphere touches most deeply.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    /// How far the sphere must move along `normal` to touch only.
    pub depth: f64,
    pub normal: Vec3,
}

/// The static geometry the camera collides with and picking rays stop at.
#[derive(Clone, Debug, Default)]
pub struct Colliders {
    pub boxes: Vec<Obb>,
    pub meshes: Vec<MeshCollider>,
    /// The ground: the canvas plane plus the terrain's effects. `None`: no ground.
    pub ground: Option<Field>,
    /// Bumped by the owner on every replacement.
    pub version: u64,
    /// A tree over the boxes, made at the first query of a snapshot with many boxes (public only so
    /// that `Colliders { .., ..Default::default() }` builds; nothing to set).
    pub tree: BoxTreeCache,
}

/// Boxes from which a snapshot's queries use a tree over the boxes' bounds rather than a scan (a
/// dense room: 1,000 slabs cost a pick about 95 µs scanned, W-73).
const TREE_MIN: usize = 32;
/// Boxes in a leaf of that tree.
const TREE_LEAF: usize = 4;

/// The tree over a snapshot's boxes, made once at its first query (W-73).
#[derive(Clone, Debug, Default)]
pub struct BoxTreeCache(std::sync::OnceLock<BoxTree>);

/// A bounding volume tree over the boxes' axis-aligned bounds: median splits on the longest axis of
/// the centres, leaves of at most [`TREE_LEAF`] boxes.
#[derive(Clone, Debug, Default)]
pub struct BoxTree {
    nodes: Vec<BoxNode>,
    order: Vec<u32>,
    /// The boxes it was made over (a snapshot changed since falls back to a scan).
    boxes: usize,
}

#[derive(Clone, Copy, Debug, Default)]
struct BoxNode {
    lo: [f64; 3],
    hi: [f64; 3],
    /// A leaf (`count > 0`): `order[first..first + count]`; an inner node: children `first` and
    /// `first + 1`.
    first: u32,
    count: u32,
}

/// An oriented box's axis-aligned bounds, a hair larger than the rounding of its single-precision
/// rotation and extents.
fn obb_bounds(b: &Obb) -> ([f64; 3], [f64; 3]) {
    let [c0, c1, c2] = b.rot.to_basis();
    let (hx, hy, hz) = (b.half.x.abs(), b.half.y.abs(), b.half.z.abs());
    let e = [
        c0.x.abs() * hx + c1.x.abs() * hy + c2.x.abs() * hz,
        c0.y.abs() * hx + c1.y.abs() * hy + c2.y.abs() * hz,
        c0.z.abs() * hx + c1.z.abs() * hy + c2.z.abs() * hz,
    ];
    let c = [b.centre.x, b.centre.y, b.centre.z];
    let m = |i: usize| e[i] as f64 * (1.0 + 1e-5) + 1e-3;
    (
        [c[0] - m(0), c[1] - m(1), c[2] - m(2)],
        [c[0] + m(0), c[1] + m(1), c[2] + m(2)],
    )
}

impl BoxTree {
    fn build(boxes: &[Obb]) -> BoxTree {
        let bounds: Vec<([f64; 3], [f64; 3])> = boxes.iter().map(obb_bounds).collect();
        let centre = |i: u32, a: usize| 0.5 * (bounds[i as usize].0[a] + bounds[i as usize].1[a]);
        let mut order: Vec<u32> = (0..boxes.len() as u32).collect();
        let mut nodes = vec![BoxNode::default()];
        let mut stack = vec![(0usize, 0usize, order.len())];
        while let Some((n, s, e)) = stack.pop() {
            let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
            let (mut clo, mut chi) = ([f64::MAX; 3], [f64::MIN; 3]);
            for &i in &order[s..e] {
                for a in 0..3 {
                    lo[a] = lo[a].min(bounds[i as usize].0[a]);
                    hi[a] = hi[a].max(bounds[i as usize].1[a]);
                    clo[a] = clo[a].min(centre(i, a));
                    chi[a] = chi[a].max(centre(i, a));
                }
            }
            nodes[n].lo = lo;
            nodes[n].hi = hi;
            if e - s <= TREE_LEAF {
                (nodes[n].first, nodes[n].count) = (s as u32, (e - s) as u32);
                continue;
            }
            let axis = (0..3)
                .max_by(|&a, &b| (chi[a] - clo[a]).total_cmp(&(chi[b] - clo[b])))
                .unwrap_or(0);
            let mid = (s + e) / 2;
            order[s..e].select_nth_unstable_by(mid - s, |&a, &b| {
                centre(a, axis).total_cmp(&centre(b, axis))
            });
            let left = nodes.len();
            nodes.push(BoxNode::default());
            nodes.push(BoxNode::default());
            (nodes[n].first, nodes[n].count) = (left as u32, 0);
            stack.push((left, s, mid));
            stack.push((left + 1, mid, e));
        }
        BoxTree {
            nodes,
            order,
            boxes: boxes.len(),
        }
    }

    /// Calls `f` with each box whose leaf's bounds `overlaps` accepts (every inner node on the way
    /// accepted too). No allocation: a fixed stack (the depth is about log₂ of the boxes).
    fn visit(&self, overlaps: impl Fn(&[f64; 3], &[f64; 3]) -> bool, mut f: impl FnMut(usize)) {
        let mut stack = [0u32; 64];
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let n = self.nodes[stack[top] as usize];
            if !overlaps(&n.lo, &n.hi) {
                continue;
            }
            if n.count > 0 {
                for &i in &self.order[n.first as usize..(n.first + n.count) as usize] {
                    f(i as usize);
                }
            } else if top + 2 <= stack.len() {
                stack[top] = n.first;
                stack[top + 1] = n.first + 1;
                top += 2;
            } else {
                for &i in &self.order {
                    f(i as usize);
                }
                return;
            }
        }
    }
}

impl Colliders {
    /// The boxes of a world's slabs and room proxies (unit boxes under their poses), and the
    /// ground.
    pub fn from_world(world: &World, meshes: &Meshes, ground: Option<Field>) -> Colliders {
        let mut c = Colliders {
            ground,
            ..Colliders::default()
        };
        for (_, o) in world.objects() {
            if matches!(o.kind, ObjectKind::Slab | ObjectKind::RoomProxy) && !o.hidden {
                let b = meshes
                    .get(o.mesh)
                    .map_or(crate::mesh::Sphere::default(), |m| m.bounds);
                c.boxes.push(Obb {
                    centre: o.pose.apply(b.centre),
                    rot: o.pose.rot,
                    half: o.pose.scale.abs() * 0.5,
                });
            }
        }
        c
    }

    pub fn add_box(&mut self, b: Obb) {
        self.boxes.push(b);
    }

    pub fn add_mesh(&mut self, bvh: Arc<TriBvh>, pose: Pose) {
        self.add_mesh_tagged(bvh, pose, None);
    }

    /// [`Colliders::add_mesh`] with whose it is, which [`Colliders::ray_hit`] reports.
    pub fn add_mesh_tagged(&mut self, bvh: Arc<TriBvh>, pose: Pose, tag: Option<u128>) {
        let (centre, radius) = match bvh.bounds() {
            Some((lo, hi)) => {
                let s = pose.scale.abs().max_element() as f64;
                (
                    pose.apply((lo + hi) * 0.5),
                    ((hi - lo).length() * 0.5) as f64 * s,
                )
            }
            None => (pose.pos, 0.0),
        };
        self.meshes.push(MeshCollider {
            bvh,
            pose,
            tag,
            centre,
            radius,
        });
    }

    /// Calls `f` with the index of each box a query may touch: every box of a small snapshot; in a
    /// large one those whose bounds `overlaps` accepts, through the tree (W-73).
    fn boxes_where(
        &self,
        overlaps: impl Fn(&[f64; 3], &[f64; 3]) -> bool,
        mut f: impl FnMut(usize),
    ) {
        if self.boxes.len() >= TREE_MIN {
            let tree = self.tree.0.get_or_init(|| BoxTree::build(&self.boxes));
            if tree.boxes == self.boxes.len() {
                tree.visit(overlaps, f);
                return;
            }
        }
        (0..self.boxes.len()).for_each(&mut f);
    }

    /// The deepest contact of a sphere, if it touches anything.
    pub fn contact(&self, p: DVec3, r: f32) -> Option<Contact> {
        let mut best: Option<Contact> = None;
        let mut take = |c: Contact| {
            if c.depth > 0.0 && best.is_none_or(|b| c.depth > b.depth) {
                best = Some(c);
            }
        };
        let rr = r as f64;
        let near = |lo: &[f64; 3], hi: &[f64; 3]| {
            let d = |a: usize, v: f64| {
                if v < lo[a] {
                    lo[a] - v
                } else if v > hi[a] {
                    v - hi[a]
                } else {
                    0.0
                }
            };
            let (dx, dy, dz) = (d(0, p.x), d(1, p.y), d(2, p.z));
            dx * dx + dy * dy + dz * dz <= rr * rr
        };
        self.boxes_where(near, |i| {
            if let Some(c) = box_contact(&self.boxes[i], p, r) {
                take(c);
            }
        });
        for m in &self.meshes {
            let reach = m.radius + r as f64;
            if (p - m.centre).length_squared() > reach * reach {
                continue;
            }
            let s = m.pose.scale.abs().max_element().max(1e-6);
            let local = m.pose.rot.conjugate().rotate((p - m.pose.pos).as_vec3()) * (1.0 / s);
            let inside_box = m.bvh.bounds().is_some_and(|(lo, hi)| {
                local.x >= lo.x
                    && local.y >= lo.y
                    && local.z >= lo.z
                    && local.x <= hi.x
                    && local.y <= hi.y
                    && local.z <= hi.z
            });
            let limit = if inside_box { f32::MAX } else { r / s };
            if let Some(hit) = m.bvh.nearest(local, limit)
                && (!inside_box || hit.distance <= r / s || (local - hit.point).dot(hit.face) < 0.0)
            {
                let face = hit.face;
                let behind = (local - hit.point).dot(face) < 0.0;
                let (depth, n) = if behind {
                    (r / s + hit.distance, face)
                } else {
                    (r / s - hit.distance, hit.normal)
                };
                take(Contact {
                    depth: (depth * s) as f64,
                    normal: m.pose.rot.rotate(n),
                });
            }
        }
        if let Some(g) = &self.ground {
            let h = g.height(p.x, p.y);
            let n = g.normal(p.x, p.y, 2.0);
            let d = (p.z - h) * n.z as f64;
            if d < r as f64 {
                take(Contact {
                    depth: r as f64 - d,
                    normal: n,
                });
            }
        }
        best
    }

    /// Whether a sphere touches nothing.
    pub fn is_clear(&self, p: DVec3, r: f32) -> bool {
        self.contact(p, r).is_none()
    }

    /// Pushes a sphere out of what it overlaps; `None` if it is still inside after eight tries.
    pub fn push_out(&self, p: DVec3, r: f32) -> Option<DVec3> {
        let mut p = p;
        for _ in 0..8 {
            match self.contact(p, r) {
                None => return Some(p),
                Some(c) => p += c.normal.as_dvec3() * (c.depth + 0.01),
            }
        }
        self.is_clear(p, r).then_some(p)
    }

    /// Moves a sphere by `motion`, sliding along what it meets: sub-steps of at most half the
    /// radius, at most [`SLIDE_ITERATIONS`] corrections each, the motion into a contact removed.
    pub fn slide(&self, from: DVec3, motion: DVec3, r: f32) -> DVec3 {
        self.slide_clear(from, motion, r).0
    }

    /// [`Colliders::slide`], and whether the sphere is known clear where it ends (its last
    /// correction found no contact): the next move may then start there without a query.
    pub fn slide_clear(&self, from: DVec3, motion: DVec3, r: f32) -> (DVec3, bool) {
        let len = motion.length();
        let steps = (len / (r as f64 * 0.5)).ceil().clamp(1.0, 4096.0) as usize;
        let mut step = motion * (1.0 / steps as f64);
        let mut p = from;
        let mut clear = false;
        for _ in 0..steps {
            p += step;
            clear = false;
            for _ in 0..SLIDE_ITERATIONS {
                let Some(c) = self.contact(p, r) else {
                    clear = true;
                    break;
                };
                let n = c.normal.as_dvec3();
                p += n * (c.depth + 1e-4);
                let into = step.dot(n);
                if into < 0.0 {
                    step -= n * into;
                }
            }
        }
        (p, clear)
    }

    /// C9.6: a free position for a camera that cannot be pushed out — candidates backwards along
    /// the view and upwards, alternating, two radii apart.
    pub fn clear_spot(&self, p: DVec3, forward: Vec3, r: f32) -> Option<DVec3> {
        let back = (-forward).normalize_or_zero().as_dvec3();
        let up = DVec3::Z;
        let step = 2.0 * r as f64;
        (1..=CLEAR_CANDIDATES / 2)
            .flat_map(|k| [p + back * (k as f64 * step), p + up * (k as f64 * step)])
            .find(|c| self.is_clear(*c, r))
    }

    /// The first static geometry along a ray (`dir` unit length) within `t_max`: picking rejects
    /// a face behind it (`02e` §10.2).
    pub fn ray(&self, origin: DVec3, dir: Vec3, t_max: f64) -> Option<f64> {
        self.ray_hit(origin, dir, t_max).map(|h| h.t)
    }

    /// [`Colliders::ray`], with the tag of the model met first, if it is one: picking selects that
    /// model's placement.
    pub fn ray_hit(&self, origin: DVec3, dir: Vec3, t_max: f64) -> Option<RayHit> {
        let mut best = t_max;
        let mut hit = false;
        let mut tag = None;
        let inv_d = [1.0 / dir.x as f64, 1.0 / dir.y as f64, 1.0 / dir.z as f64];
        let o = [origin.x, origin.y, origin.z];
        let along =
            |lo: &[f64; 3], hi: &[f64; 3]| aabb_entry(o, inv_d, lo, hi).is_some_and(|t| t <= t_max);
        self.boxes_where(along, |i| {
            if let Some(t) = box_ray(&self.boxes[i], origin, dir)
                && t < best
            {
                best = t;
                hit = true;
                tag = None;
            }
        });
        for m in &self.meshes {
            let s = m.pose.scale.abs().max_element().max(1e-6);
            let inv = m.pose.rot.conjugate();
            let o = inv.rotate((origin - m.pose.pos).as_vec3()) * (1.0 / s);
            let d = inv.rotate(dir);
            if let Some((t, _)) = m.bvh.ray(o, d, (best / s as f64) as f32)
                && (t * s) as f64 <= best
            {
                best = (t * s) as f64;
                hit = true;
                tag = m.tag;
            }
        }
        if let Some(g) = &self.ground {
            let above = |t: f64| {
                let q = origin + dir.as_dvec3() * t;
                q.z - g.height(q.x, q.y)
            };
            if above(0.0) > 0.0 {
                let step = 16.0;
                let mut t0 = 0.0;
                let mut t = step;
                while t < best {
                    if above(t) <= 0.0 {
                        let mut lo = t0;
                        let mut hi = t;
                        for _ in 0..30 {
                            let mid = 0.5 * (lo + hi);
                            if above(mid) > 0.0 { lo = mid } else { hi = mid }
                        }
                        if hi < best {
                            best = hi;
                            hit = true;
                            tag = None;
                        }
                        break;
                    }
                    t0 = t;
                    t += step.max(t * 0.01);
                }
            }
        }
        hit.then_some(RayHit { t: best, tag })
    }
}

/// What a sphere touches of a box: its depth and the way out (from inside, by the nearest face).
fn box_contact(b: &Obb, p: DVec3, r: f32) -> Option<Contact> {
    let reach = b.half.length() as f64 + r as f64;
    if (p - b.centre).length_squared() > reach * reach {
        return None;
    }
    let inv = b.rot.conjugate();
    let l = inv.rotate((p - b.centre).as_vec3());
    let q = l.max(-b.half).min(b.half);
    let d = (l - q).length();
    if d > 0.0 {
        return (d < r).then(|| Contact {
            depth: (r - d) as f64,
            normal: b.rot.rotate((l - q) * (1.0 / d)),
        });
    }
    let gaps = [
        b.half.x - l.x.abs(),
        b.half.y - l.y.abs(),
        b.half.z - l.z.abs(),
    ];
    let a = (0..3)
        .min_by(|&i, &j| gaps[i].total_cmp(&gaps[j]))
        .unwrap_or(0);
    let mut n = Vec3::ZERO;
    let sign = if l[a] >= 0.0 { 1.0 } else { -1.0 };
    match a {
        0 => n.x = sign,
        1 => n.y = sign,
        _ => n.z = sign,
    }
    Some(Contact {
        depth: (gaps[a] + r) as f64,
        normal: b.rot.rotate(n),
    })
}

/// Where a ray (`dir` unit length) enters a box, if it does.
fn box_ray(b: &Obb, origin: DVec3, dir: Vec3) -> Option<f64> {
    let inv = b.rot.conjugate();
    let o = inv.rotate((origin - b.centre).as_vec3());
    let d = inv.rotate(dir);
    let id = Vec3::new(1.0 / d.x, 1.0 / d.y, 1.0 / d.z);
    slab_entry(o, id, -b.half, b.half).map(|t| t as f64)
}

/// Entry distance of a ray into axis-aligned bounds, in double precision (0 if it starts inside).
fn aabb_entry(o: [f64; 3], inv: [f64; 3], lo: &[f64; 3], hi: &[f64; 3]) -> Option<f64> {
    let (mut t0, mut t1) = (0.0f64, f64::MAX);
    for a in 0..3 {
        let (mut n, mut f) = ((lo[a] - o[a]) * inv[a], (hi[a] - o[a]) * inv[a]);
        if n > f {
            std::mem::swap(&mut n, &mut f);
        }
        if n.is_nan() || f.is_nan() {
            if o[a] < lo[a] || o[a] > hi[a] {
                return None;
            }
            continue;
        }
        t0 = t0.max(n);
        t1 = t1.min(f);
        if t0 > t1 {
            return None;
        }
    }
    Some(t0)
}

/// Entry distance of a ray into a box (0 if it starts inside).
fn slab_entry(o: Vec3, inv: Vec3, lo: Vec3, hi: Vec3) -> Option<f32> {
    let mut t0 = 0.0f32;
    let mut t1 = f32::MAX;
    for a in 0..3 {
        let (mut n, mut f) = ((lo[a] - o[a]) * inv[a], (hi[a] - o[a]) * inv[a]);
        if n > f {
            std::mem::swap(&mut n, &mut f);
        }
        if n.is_nan() || f.is_nan() {
            if o[a] < lo[a] || o[a] > hi[a] {
                return None;
            }
            continue;
        }
        t0 = t0.max(n);
        t1 = t1.min(f);
        if t0 > t1 {
            return None;
        }
    }
    Some(t0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain::{Effect, Preset};

    fn room() -> Colliders {
        let mut c = Colliders::default();
        c.add_box(Obb {
            centre: DVec3::new(0.0, 100.0, 150.0),
            rot: Quat::IDENTITY,
            half: Vec3::new(10.0, 5.0, 150.0),
        });
        c.ground = Some(Field::default());
        c
    }

    /// W-73: with many boxes the tree finds what a scan finds — the same deepest contact and the
    /// same nearest ray hit — for random rotated boxes, spheres and rays.
    #[test]
    fn the_box_tree_answers_as_a_scan() {
        let mut rng = crate::math::Rng::new(73);
        let mut c = Colliders::default();
        for _ in 0..2_000 {
            let axis = Vec3::new(
                rng.range(-1.0, 1.0),
                rng.range(-1.0, 1.0),
                rng.range(-1.0, 1.0),
            );
            let centre = DVec3::new(
                rng.range(-3000.0, 3000.0) as f64,
                rng.range(-3000.0, 3000.0) as f64,
                rng.range(0.0, 600.0) as f64,
            );
            c.add_box(Obb {
                centre,
                rot: Quat::from_axis_angle(axis, rng.range(0.0, 3.0)),
                half: Vec3::new(
                    rng.range(5.0, 120.0),
                    rng.range(5.0, 80.0),
                    rng.range(2.0, 40.0),
                ),
            });
        }
        let scan_contact = |p: DVec3, r: f32| {
            c.boxes
                .iter()
                .filter_map(|b| box_contact(b, p, r))
                .filter(|k| k.depth > 0.0)
                .max_by(|a, b| a.depth.total_cmp(&b.depth))
        };
        let scan_ray = |o: DVec3, d: Vec3| {
            c.boxes
                .iter()
                .filter_map(|b| box_ray(b, o, d))
                .min_by(f64::total_cmp)
        };
        let (mut contacts, mut hits) = (0, 0);
        for _ in 0..3_000 {
            let p = DVec3::new(
                rng.range(-3100.0, 3100.0) as f64,
                rng.range(-3100.0, 3100.0) as f64,
                rng.range(-50.0, 650.0) as f64,
            );
            let r = rng.range(1.0, 60.0);
            let (a, b) = (c.contact(p, r), scan_contact(p, r));
            assert_eq!(
                a.map(|k| k.depth),
                b.map(|k| k.depth),
                "contact at {p:?} r {r}"
            );
            contacts += a.is_some() as usize;
            let d = Vec3::new(
                rng.range(-1.0, 1.0),
                rng.range(-1.0, 1.0),
                rng.range(-0.5, 0.5),
            )
            .normalize_or_zero();
            let (a, b) = (c.ray(p, d, 1e9), scan_ray(p, d));
            assert_eq!(a, b, "ray from {p:?} along {d:?}");
            hits += a.is_some() as usize;
        }
        assert!(
            contacts > 100 && hits > 100,
            "the cases meet boxes: {contacts} contacts, {hits} hits"
        );
    }

    #[test]
    fn the_camera_slides_along_a_wall_and_stays_above_the_ground() {
        let c = room();
        let start = DVec3::new(-30.0, 50.0, 100.0);
        let end = c.slide(start, DVec3::new(60.0, 100.0, 0.0), CAMERA_RADIUS);
        assert!(
            end.y <= 95.0 - CAMERA_RADIUS as f64 + 0.01,
            "stopped by the wall: {end:?}"
        );
        assert!(end.x > 20.0, "slid along it: {end:?}");
        assert!(c.is_clear(end, CAMERA_RADIUS));
        let low = c.slide(
            DVec3::new(0.0, 0.0, 50.0),
            DVec3::new(10.0, 0.0, -200.0),
            CAMERA_RADIUS,
        );
        assert!(
            (low.z - CAMERA_RADIUS as f64).abs() < 0.05 && low.x > 9.0,
            "{low:?}"
        );
    }

    #[test]
    fn a_camera_inside_is_pushed_out_or_finds_a_clear_spot() {
        let c = room();
        let inside = DVec3::new(0.0, 99.0, 150.0);
        assert!(!c.is_clear(inside, CAMERA_RADIUS));
        let out = c.push_out(inside, CAMERA_RADIUS).unwrap();
        assert!(c.is_clear(out, CAMERA_RADIUS));
        assert!(
            (out.y - 99.0).abs() > 4.0,
            "left by the nearest face (y): {out:?}"
        );
        let spot = c
            .clear_spot(inside, Vec3::new(0.0, 1.0, 0.0), CAMERA_RADIUS)
            .unwrap();
        assert!(c.is_clear(spot, CAMERA_RADIUS));
        assert!(NO_CLEAR_POSITION.starts_with("No clear flight position."));
    }

    #[test]
    fn models_terrain_and_rays() {
        let mut c = room();
        let (p, idx) = crate::simplify::tests::sphere(16, 32, 1.0);
        let tris: Vec<[Vec3; 3]> = idx
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| [p[t[0] as usize], p[t[1] as usize], p[t[2] as usize]])
            .collect();
        c.add_mesh(
            Arc::new(TriBvh::build(tris)),
            Pose {
                pos: DVec3::new(300.0, 0.0, 100.0),
                rot: Quat::IDENTITY,
                scale: Vec3::splat(50.0),
            },
        );
        let near = c
            .contact(DVec3::new(355.0, 0.0, 100.0), CAMERA_RADIUS)
            .unwrap();
        assert!(
            near.normal.x > 0.9 && near.depth > 2.0 && near.depth < 4.0,
            "{near:?}"
        );
        let inside = c
            .contact(DVec3::new(340.0, 0.0, 100.0), CAMERA_RADIUS)
            .unwrap();
        assert!(
            inside.normal.x > 0.9,
            "out of the ball, not into it: {inside:?}"
        );
        let t = c
            .ray(DVec3::new(0.0, 0.0, 150.0), Vec3::new(0.0, 1.0, 0.0), 1e9)
            .unwrap();
        assert!((t - 95.0).abs() < 1e-3);
        let t = c
            .ray(DVec3::new(200.0, 0.0, 100.0), Vec3::new(1.0, 0.0, 0.0), 1e9)
            .unwrap();
        assert!((t - 50.0).abs() < 1.0, "{t}");
        let t = c
            .ray(
                DVec3::new(0.0, -500.0, 100.0),
                Vec3::new(0.0, 0.6, -0.8),
                1e9,
            )
            .unwrap();
        assert!((t - 125.0).abs() < 0.01, "{t}");
        let mut tagged = room();
        tagged.ground = None;
        let (p, idx) = crate::simplify::tests::sphere(16, 32, 1.0);
        let tris: Vec<[Vec3; 3]> = idx
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| [p[t[0] as usize], p[t[1] as usize], p[t[2] as usize]])
            .collect();
        tagged.add_mesh_tagged(
            Arc::new(TriBvh::build(tris)),
            Pose {
                pos: DVec3::new(0.0, 300.0, 150.0),
                rot: Quat::IDENTITY,
                scale: Vec3::splat(50.0),
            },
            Some(7),
        );
        let h = tagged
            .ray_hit(
                DVec3::new(0.0, 500.0, 150.0),
                Vec3::new(0.0, -1.0, 0.0),
                1e9,
            )
            .unwrap();
        assert!(h.tag == Some(7) && (h.t - 150.0).abs() < 1.0, "{h:?}");
        let h = tagged
            .ray_hit(DVec3::new(0.0, 0.0, 150.0), Vec3::new(0.0, 1.0, 0.0), 1e9)
            .unwrap();
        assert!(
            h.tag.is_none() && (h.t - 95.0).abs() < 1e-3,
            "the wall first: {h:?}"
        );
        c.ground = Some(Field {
            effects: vec![Effect::preset(
                Preset::Hill,
                [0.0, 0.0],
                100.0,
                [1000.0, 1000.0],
            )],
        });
        assert!(!c.is_clear(DVec3::new(0.0, -100.0, 90.0), CAMERA_RADIUS));
        let up = c
            .push_out(DVec3::new(0.0, -100.0, 90.0), CAMERA_RADIUS)
            .unwrap();
        assert!(up.z > 97.0, "{up:?}");
    }
}
