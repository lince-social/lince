//! Picking in 3D (`02e` §10.2 "Hit testing, spatial view"; the 3D workstream's DW-19).
//!
//! A ray from the view's camera through the device point. The faces it meets — the view's visible
//! rows, each a rectangle in its pose's plane, seen from the front — are tried nearest first,
//! each by its content exactly as the flat test does ([`Stage::hit_content`]: a program window, a
//! native item's hit map, an item drawn below Live as its body), so content, focus and typing are
//! the same in 2D and 3D. A face behind static geometry (the World's colliders: slab bodies, room
//! walls, models, the ground) is not hit; a model met first is its placement's item, which a press
//! then focuses or selects. Nothing: the background, at the canvas-plane point under the ray.
//!
//! Cost: one plane test per visible face and one ray through the colliders, cut at the farthest
//! face the ray meets (none when it meets no face). Measured per pick (`CameraProbe`).

use super::super::input::Hit;
use crate::host::Host;
use crate::input::held::HeldBack;
use crate::shell::placements::{ContentRef, Row, pl_flags};
use crate::shell::view::Lod;
use crate::stage::Stage;
#[cfg(feature = "measure")]
use crate::time::now_ns;
use lince_world::camera::Camera;
use lince_world::math::{DVec3, Quat, Vec3};

/// Picks a little shorter than geometry they share a plane with (a face and its own slab's front,
/// a card lying on the ground): a face is hidden only by geometry nearer by more than this share of
/// its distance plus a hundredth of a unit.
const COPLANAR: f64 = 1e-4;

/// What [`Stage::spatial_hit`] has measured: picks, and with the `measure` feature their total and
/// longest time and the last one's.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PickStats {
    pub n: u64,
    pub total_ns: u64,
    pub max_ns: u64,
    pub last_ns: u64,
}

/// The ray from `cam` through device point `pos` of a view whose target is `target` (device px):
/// its origin (the camera) and unit direction.
pub(crate) fn ray(cam: &Camera, target: crate::geom::IRect, pos: [f64; 2]) -> (DVec3, Vec3) {
    let (w, h) = (target.width().max(1) as f64, target.height().max(1) as f64);
    let x = ((pos[0] - target.x0 as f64) / w * 2.0 - 1.0) as f32;
    let y = ((pos[1] - target.y0 as f64) / h * 2.0 - 1.0) as f32;
    let ty = (cam.fov_y * 0.5).tan();
    let [r, d, f] = cam.view_rows();
    (
        cam.pos,
        (r * (x * ty * cam.aspect) + d * (y * ty) + f).normalize_or_zero(),
    )
}

/// Where a ray meets the face of a row posed at `pose` with half extents `half`, from the front:
/// its distance and the point in item space (top-left origin, item units). `None` when the ray
/// meets the back, runs along the plane, meets it behind the camera or outside the box.
pub(crate) fn face_hit(
    origin: DVec3,
    dir: Vec3,
    pose: &lince_wire::Pose,
    half: [f32; 3],
) -> Option<(f64, [f32; 2])> {
    let rot = Quat::from_array(pose.rot).normalize();
    let n = rot.rotate(Vec3::Z).as_dvec3();
    let d = dir.as_dvec3();
    let denom = d.dot(n);
    if denom >= -1e-9 {
        return None;
    }
    let centre = DVec3::new(pose.pos[0], pose.pos[1], pose.pos[2]);
    let t = (centre - origin).dot(n) / denom;
    if !(t > 0.0 && t.is_finite()) {
        return None;
    }
    let q = origin + d * t - centre;
    let s = (pose.scale as f64).max(1e-9);
    let lx = q.dot(rot.rotate(Vec3::X).as_dvec3()) / s + half[0] as f64;
    let ly = q.dot(rot.rotate(Vec3::Y).as_dvec3()) / s + half[1] as f64;
    let inside =
        (0.0..=2.0 * half[0] as f64).contains(&lx) && (0.0..=2.0 * half[1] as f64).contains(&ly);
    inside.then_some((t, [lx as f32, ly as f32]))
}

impl<H: Host> Stage<H> {
    /// Axis-aligned canvas bounds of the four rays through a drag rectangle on its working plane.
    pub(crate) fn working_rectangle(
        &self,
        v: u32,
        start: [f64; 2],
        end: [f64; 2],
    ) -> Option<[f64; 4]> {
        let view = self.shell.views.get(v as usize)?;
        let sv = self.spatial.view(v)?;
        let height = self
            .shell
            .workspaces
            .get(view.workspace as usize)?
            .view3d
            .working_plane;
        let mut rect = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for pos in [start, [start[0], end[1]], end, [end[0], start[1]]] {
            let (origin, dir) = ray(&sv.camera, view.target, pos);
            if dir.z.abs() < 1e-6 {
                return None;
            }
            let t = (height - origin.z) / f64::from(dir.z);
            if !t.is_finite() || t < 0. {
                return None;
            }
            let p = origin + dir.as_dvec3() * t;
            rect = [
                rect[0].min(p.x),
                rect[1].min(p.y),
                rect[2].max(p.x),
                rect[3].max(p.y),
            ];
        }
        Some(rect)
    }

    /// The hit at device point `pos` of spatial view `v` on output `o` (DW-19): the nearest face
    /// along the camera's ray that takes the point, unless static geometry lies nearer; a model
    /// met first is its placement's item; else the background.
    pub(crate) fn spatial_hit(
        &self,
        o: usize,
        v: u32,
        pos: [f64; 2],
        wheel: bool,
        held: Option<&HeldBack>,
    ) -> Hit {
        #[cfg(feature = "measure")]
        let t0 = now_ns();
        let hit = self.spatial_hit_inner(o, v, pos, wheel, held, None);
        let mut s = self.spatial.picks.get();
        s.n += 1;
        #[cfg(feature = "measure")]
        {
            let ns = now_ns().saturating_sub(t0);
            (s.total_ns, s.max_ns, s.last_ns) = (s.total_ns + ns, s.max_ns.max(ns), ns);
        }
        self.spatial.picks.set(s);
        hit
    }

    pub(crate) fn spatial_hit_inner(
        &self,
        o: usize,
        v: u32,
        pos: [f64; 2],
        wheel: bool,
        held: Option<&HeldBack>,
        skip: Option<Row>,
    ) -> Hit {
        let view = &self.shell.views[v as usize];
        let Some(sv) = self.spatial.view(v) else {
            return Hit::Background {
                view: v,
                world: [0.0; 2],
            };
        };
        let (origin, dir) = ray(&sv.camera, view.target, pos);
        let at = |t: f64| {
            let p = origin + dir.as_dvec3() * t;
            [p.x, p.y]
        };
        let plane = self.shell.workspaces[view.workspace as usize]
            .view3d
            .working_plane;
        let ground_t = (plane - origin.z) / f64::from(dir.z);
        let ground = if ground_t.is_finite() && ground_t >= 0. {
            at(ground_t)
        } else {
            [origin.x, origin.y]
        };
        let pl = &self.shell.placements;
        let mut faces: Vec<(f64, usize, [f32; 2])> = Vec::new();
        for (k, vr) in view.visible.iter().enumerate() {
            if Some(vr.row) == skip {
                continue;
            }
            let i = vr.row as usize;
            if vr.lod == Lod::Hidden
                || pl.flags[i] & (pl_flags::REMOVED | pl_flags::HIDDEN) != 0
                || pl.workspace[i] != view.workspace
            {
                continue;
            }
            if let Some((t, local)) = face_hit(origin, dir, &pl.resolved[i], pl.half_ext[i])
                && (pl.clip[i] == 0 || self.layout_shows(vr.row, local))
            {
                faces.push((t, k, local));
            }
        }
        faces.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
        let scene = self.spatial.worlds.get(sv.world);
        let colliders = scene.and_then(|w| w.colliders.as_deref());
        let reach = faces.last().map_or(1.0e5, |f| f.0 * (1.0 + COPLANAR) + 1.0);
        let blocker = colliders.and_then(|c| c.ray_hit(origin, dir, reach));
        let hidden = |t: f64| blocker.is_some_and(|b| b.t < t * (1.0 - COPLANAR) - 0.01);
        for &(t, k, local) in &faces {
            if hidden(t) {
                break;
            }
            let vr = view.visible[k];
            if let Some(h) = self.hit_content(o, v, at(t), vr.row, local, vr.lod, wheel, held) {
                return h;
            }
        }
        if let Some(b) = blocker
            && let Some(tag) = b.tag
            && let Some(row) = scene
                .and_then(|w| w.records.as_deref())
                .and_then(|r| r.row_of(lince_scene::Pid(tag)))
            && let Some(h) = self.model_hit(v, row, at(b.t), wheel)
        {
            return h;
        }
        Hit::Background {
            view: v,
            world: ground,
        }
    }

    /// The hit on a model's placement `row`: its item as its body (a press focuses or selects it);
    /// the wheel passes over it as over an item drawn below Live.
    fn model_hit(&self, v: u32, row: Row, world: [f64; 2], wheel: bool) -> Option<Hit> {
        let pl = &self.shell.placements;
        let i = row as usize;
        if wheel || row >= pl.len() || pl.flags[i] & (pl_flags::REMOVED | pl_flags::HIDDEN) != 0 {
            return None;
        }
        let h = pl.half_ext[i];
        match pl.content[i] {
            ContentRef::Native(item) => Some(Hit::Item {
                view: v,
                world,
                row,
                item,
                region: None,
                local: [h[0], h[1]],
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_world::camera::yaw_pitch_orient;

    #[test]
    fn the_ray_through_a_pixel_projects_back_onto_it() {
        let cam = Camera::from_yaw_pitch(DVec3::new(10.0, 20.0, 300.0), 0.4, -0.3, 1.05, 0.5, 1.6);
        let target = crate::geom::IRect {
            x0: 100,
            y0: 50,
            x1: 1700,
            y1: 1050,
        };
        for pos in [
            [100.0, 50.0],
            [900.0, 550.0],
            [1650.0, 1000.0],
            [333.0, 777.0],
        ] {
            let (o, d) = ray(&cam, target, pos);
            let p = cam.project(d * 1000.0).expect("in front");
            let back = [
                target.x0 as f64 + (p[0] as f64 + 1.0) * 0.5 * 1600.0,
                target.y0 as f64 + (p[1] as f64 + 1.0) * 0.5 * 1000.0,
            ];
            assert!(
                (back[0] - pos[0]).abs() < 0.05 && (back[1] - pos[1]).abs() < 0.05,
                "{pos:?} → {back:?}"
            );
            assert_eq!(o, cam.pos);
        }
    }

    #[test]
    fn a_face_is_hit_from_the_front_inside_its_box_in_item_space() {
        let r = yaw_pitch_orient(0.0, 0.0);
        let pose = lince_wire::Pose {
            pos: [0.0, -600.0, 150.0],
            rot: [r.x, r.y, r.z, r.w],
            scale: 1.0,
        };
        let half = [100.0, 50.0, 10.0];
        let north = Vec3::new(0.0, -1.0, 0.0);
        let (t, local) = face_hit(DVec3::new(-50.0, 0.0, 170.0), north, &pose, half).expect("hit");
        assert!((t - 600.0).abs() < 1e-3, "{t}");
        assert!(
            (local[0] - 50.0).abs() < 1e-3 && (local[1] - 30.0).abs() < 1e-3,
            "{local:?}"
        );
        assert!(
            face_hit(DVec3::new(-150.0, 0.0, 150.0), north, &pose, half).is_none(),
            "outside the box"
        );
        assert!(
            face_hit(
                DVec3::new(0.0, -900.0, 150.0),
                Vec3::new(0.0, 1.0, 0.0),
                &pose,
                half
            )
            .is_none(),
            "from behind"
        );
        assert!(
            face_hit(DVec3::new(0.0, -900.0, 150.0), north, &pose, half).is_none(),
            "behind the camera"
        );
        let scaled = lince_wire::Pose { scale: 2.0, ..pose };
        let (_, local) =
            face_hit(DVec3::new(-50.0, 0.0, 170.0), north, &scaled, half).expect("hit");
        assert!(
            (local[0] - 75.0).abs() < 1e-3 && (local[1] - 40.0).abs() < 1e-3,
            "{local:?}"
        );
    }
}
