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
pub const NO_CLEAR_POSITION: &str = "No clear flight position. Move out of the object before leaving edit mode.";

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
}

impl Colliders {
    /// The boxes of a world's slabs and room proxies (unit boxes under their poses), and the
    /// ground.
    pub fn from_world(world: &World, meshes: &Meshes, ground: Option<Field>) -> Colliders {
        let mut c = Colliders { ground, ..Colliders::default() };
        for (_, o) in world.objects() {
            if matches!(o.kind, ObjectKind::Slab | ObjectKind::RoomProxy) && !o.hidden {
                let b = meshes.get(o.mesh).map_or(crate::mesh::Sphere::default(), |m| m.bounds);
                c.boxes.push(Obb { centre: o.pose.apply(b.centre), rot: o.pose.rot, half: o.pose.scale.abs() * 0.5 });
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
                (pose.apply((lo + hi) * 0.5), ((hi - lo).length() * 0.5) as f64 * s)
            }
            None => (pose.pos, 0.0),
        };
        self.meshes.push(MeshCollider { bvh, pose, tag, centre, radius });
    }

    /// The deepest contact of a sphere, if it touches anything.
    pub fn contact(&self, p: DVec3, r: f32) -> Option<Contact> {
        let mut best: Option<Contact> = None;
        let mut take = |c: Contact| {
            if c.depth > 0.0 && best.is_none_or(|b| c.depth > b.depth) {
                best = Some(c);
            }
        };
        for b in &self.boxes {
            let reach = b.half.length() as f64 + r as f64;
            if (p - b.centre).length_squared() > reach * reach {
                continue;
            }
            let inv = b.rot.conjugate();
            let l = inv.rotate((p - b.centre).as_vec3());
            let q = l.max(-b.half).min(b.half);
            let d = (l - q).length();
            if d > 0.0 {
                if d < r {
                    take(Contact { depth: (r - d) as f64, normal: b.rot.rotate((l - q) * (1.0 / d)) });
                }
            } else {
                // Inside: leave by the nearest face.
                let gaps = [b.half.x - l.x.abs(), b.half.y - l.y.abs(), b.half.z - l.z.abs()];
                let a = (0..3).min_by(|&i, &j| gaps[i].total_cmp(&gaps[j])).unwrap_or(0);
                let mut n = Vec3::ZERO;
                let sign = if l[a] >= 0.0 { 1.0 } else { -1.0 };
                match a {
                    0 => n.x = sign,
                    1 => n.y = sign,
                    _ => n.z = sign,
                }
                take(Contact { depth: (gaps[a] + r) as f64, normal: b.rot.rotate(n) });
            }
        }
        for m in &self.meshes {
            let reach = m.radius + r as f64;
            if (p - m.centre).length_squared() > reach * reach {
                continue;
            }
            let s = m.pose.scale.abs().max_element().max(1e-6);
            let local = m.pose.rot.conjugate().rotate((p - m.pose.pos).as_vec3()) * (1.0 / s);
            // Inside the model's box the nearest surface may be farther than the radius: a camera
            // deep inside a closed model must still be found (behind the nearest face).
            let inside_box = m.bvh.bounds().is_some_and(|(lo, hi)| local.x >= lo.x && local.y >= lo.y && local.z >= lo.z && local.x <= hi.x && local.y <= hi.y && local.z <= hi.z);
            let limit = if inside_box { f32::MAX } else { r / s };
            if let Some(hit) = m.bvh.nearest(local, limit)
                && (!inside_box || hit.distance <= r / s || (local - hit.point).dot(hit.face) < 0.0)
            {
                let face = hit.face;
                let behind = (local - hit.point).dot(face) < 0.0;
                let (depth, n) = if behind { (r / s + hit.distance, face) } else { (r / s - hit.distance, hit.normal) };
                take(Contact { depth: (depth * s) as f64, normal: m.pose.rot.rotate(n) });
            }
        }
        if let Some(g) = &self.ground {
            let h = g.height(p.x, p.y);
            let n = g.normal(p.x, p.y, 2.0);
            // Distance to the ground's tangent plane at (x, y).
            let d = (p.z - h) * n.z as f64;
            if d < r as f64 {
                take(Contact { depth: r as f64 - d, normal: n });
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
        (1..=CLEAR_CANDIDATES / 2).flat_map(|k| [p + back * (k as f64 * step), p + up * (k as f64 * step)]).find(|c| self.is_clear(*c, r))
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
        for b in &self.boxes {
            let inv = b.rot.conjugate();
            let o = inv.rotate((origin - b.centre).as_vec3());
            let d = inv.rotate(dir);
            let id = Vec3::new(1.0 / d.x, 1.0 / d.y, 1.0 / d.z);
            if let Some(t) = slab_entry(o, id, -b.half, b.half)
                && (t as f64) < best
            {
                best = t as f64;
                hit = true;
                tag = None;
            }
        }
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
            // March, then bisect, against the ground's height.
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
        // A wall: x from −10 to 10, y from 95 to 105, z from 0 to 300.
        c.add_box(Obb { centre: DVec3::new(0.0, 100.0, 150.0), rot: Quat::IDENTITY, half: Vec3::new(10.0, 5.0, 150.0) });
        c.ground = Some(Field::default());
        c
    }

    #[test]
    fn the_camera_slides_along_a_wall_and_stays_above_the_ground() {
        let c = room();
        let start = DVec3::new(-30.0, 50.0, 100.0);
        // Fly diagonally into the wall: the y motion is stopped, the x motion kept.
        let end = c.slide(start, DVec3::new(60.0, 100.0, 0.0), CAMERA_RADIUS);
        assert!(end.y <= 95.0 - CAMERA_RADIUS as f64 + 0.01, "stopped by the wall: {end:?}");
        assert!(end.x > 20.0, "slid along it: {end:?}");
        assert!(c.is_clear(end, CAMERA_RADIUS));
        // Diving into the ground stops at the radius above it.
        let low = c.slide(DVec3::new(0.0, 0.0, 50.0), DVec3::new(10.0, 0.0, -200.0), CAMERA_RADIUS);
        assert!((low.z - CAMERA_RADIUS as f64).abs() < 0.05 && low.x > 9.0, "{low:?}");
    }

    #[test]
    fn a_camera_inside_is_pushed_out_or_finds_a_clear_spot() {
        let c = room();
        let inside = DVec3::new(0.0, 99.0, 150.0);
        assert!(!c.is_clear(inside, CAMERA_RADIUS));
        let out = c.push_out(inside, CAMERA_RADIUS).unwrap();
        assert!(c.is_clear(out, CAMERA_RADIUS));
        assert!((out.y - 99.0).abs() > 4.0, "left by the nearest face (y): {out:?}");
        let spot = c.clear_spot(inside, Vec3::new(0.0, 1.0, 0.0), CAMERA_RADIUS).unwrap();
        assert!(c.is_clear(spot, CAMERA_RADIUS));
        assert!(NO_CLEAR_POSITION.starts_with("No clear flight position."));
    }

    #[test]
    fn models_terrain_and_rays() {
        let mut c = room();
        let (p, idx) = crate::simplify::tests::sphere(16, 32, 1.0);
        let tris: Vec<[Vec3; 3]> = idx.as_chunks::<3>().0.iter().map(|t| [p[t[0] as usize], p[t[1] as usize], p[t[2] as usize]]).collect();
        c.add_mesh(Arc::new(TriBvh::build(tris)), Pose { pos: DVec3::new(300.0, 0.0, 100.0), rot: Quat::IDENTITY, scale: Vec3::splat(50.0) });
        // Touching the ball from outside, and from inside: both push outward.
        let near = c.contact(DVec3::new(355.0, 0.0, 100.0), CAMERA_RADIUS).unwrap();
        assert!(near.normal.x > 0.9 && near.depth > 2.0 && near.depth < 4.0, "{near:?}");
        let inside = c.contact(DVec3::new(340.0, 0.0, 100.0), CAMERA_RADIUS).unwrap();
        assert!(inside.normal.x > 0.9, "out of the ball, not into it: {inside:?}");
        // Rays: the wall, the ball, the ground.
        let t = c.ray(DVec3::new(0.0, 0.0, 150.0), Vec3::new(0.0, 1.0, 0.0), 1e9).unwrap();
        assert!((t - 95.0).abs() < 1e-3);
        let t = c.ray(DVec3::new(200.0, 0.0, 100.0), Vec3::new(1.0, 0.0, 0.0), 1e9).unwrap();
        assert!((t - 50.0).abs() < 1.0, "{t}");
        let t = c.ray(DVec3::new(0.0, -500.0, 100.0), Vec3::new(0.0, 0.6, -0.8), 1e9).unwrap();
        assert!((t - 125.0).abs() < 0.01, "{t}");
        // A tagged model says whose it is; the wall in front of it hides it.
        let mut tagged = room();
        tagged.ground = None;
        let (p, idx) = crate::simplify::tests::sphere(16, 32, 1.0);
        let tris: Vec<[Vec3; 3]> = idx.as_chunks::<3>().0.iter().map(|t| [p[t[0] as usize], p[t[1] as usize], p[t[2] as usize]]).collect();
        tagged.add_mesh_tagged(Arc::new(TriBvh::build(tris)), Pose { pos: DVec3::new(0.0, 300.0, 150.0), rot: Quat::IDENTITY, scale: Vec3::splat(50.0) }, Some(7));
        let h = tagged.ray_hit(DVec3::new(0.0, 500.0, 150.0), Vec3::new(0.0, -1.0, 0.0), 1e9).unwrap();
        assert!(h.tag == Some(7) && (h.t - 150.0).abs() < 1.0, "{h:?}");
        let h = tagged.ray_hit(DVec3::new(0.0, 0.0, 150.0), Vec3::new(0.0, 1.0, 0.0), 1e9).unwrap();
        assert!(h.tag.is_none() && (h.t - 95.0).abs() < 1e-3, "the wall first: {h:?}");
        // A hill lifts the ground.
        c.ground = Some(Field { effects: vec![Effect::preset(Preset::Hill, [0.0, 0.0], 100.0, [1000.0, 1000.0])] });
        assert!(!c.is_clear(DVec3::new(0.0, -100.0, 90.0), CAMERA_RADIUS));
        let up = c.push_out(DVec3::new(0.0, -100.0, 90.0), CAMERA_RADIUS).unwrap();
        assert!(up.z > 97.0, "{up:?}");
    }
}
