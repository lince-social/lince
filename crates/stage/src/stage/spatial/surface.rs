use super::{Host, Stage, UiEvent, memory, scale};
use lince_wire::scale::{SurfaceAlignment, SurfaceContact, SurfacePose, WorkspaceSurface};
use lince_world::{
    camera::Camera,
    math::{DVec3 as V, Quat},
};
use std::sync::Arc;

pub(super) fn height(field: &WorkspaceSurface, p: V) -> f64 {
    field
        .volumes
        .iter()
        .filter_map(|v| v.support(p.to_array()))
        .fold(terrain(field, p), f64::max)
}

pub(super) fn sweep(field: &WorkspaceSurface, pos: V, motion: V) -> V {
    let mut delta = motion;
    for solid in field.volumes.iter() {
        let bottom = solid.centre[2] - solid.half[2];
        let top = solid.centre[2] + solid.half[2];
        if pos.z.min(pos.z + delta.z) > top + 12. || pos.z.max(pos.z + delta.z) + 12.0 < bottom {
            continue;
        }
        if let Some(t) = solid.hit(pos.to_array(), delta.to_array(), [12., 12., 12.])
            && t <= 1.
            && t > 0.
        {
            delta *= t * 0.999;
        } else if pos.z < bottom
            && delta.z > 0.
            && solid.hit(pos.to_array(), delta.to_array(), [12., 12., 12.]) == Some(0.)
        {
            delta.z = delta.z.min((bottom - pos.z - 12.).max(0.));
        }
    }
    delta
}

fn terrain(field: &WorkspaceSurface, p: V) -> f64 {
    let n = field.samples.len().isqrt();
    if n < 2 {
        return 0.;
    }
    let axis = |v: f64| {
        let x = (v / field.pitch + 0.5 * (n - 1) as f64).clamp(0., (n - 1) as f64);
        (x as usize, (x as usize + 1).min(n - 1), x.fract())
    };
    let (a, b, u) = axis(p.x - field.pose.position[0]);
    let (c, d, v) = axis(p.y - field.pose.position[1]);
    let row = |y: usize| {
        f64::from(field.samples[y * n + a]) * (1. - u) + f64::from(field.samples[y * n + b]) * u
    };
    row(c) * (1. - v) + row(d) * v
}

fn contact(field: Option<&WorkspaceSurface>, mut point: V) -> SurfaceContact {
    let mut normal = V::Z;
    if let Some(f) = field {
        point.z = height(f, point);
        let rise = |dir: V| height(f, point + dir * f.pitch) - height(f, point - dir * f.pitch);
        normal = V::new(-rise(V::X), -rise(V::Y), 2. * f.pitch).normalize_or_zero();
    }
    SurfaceContact {
        point: point.to_array(),
        normal: normal.to_array(),
        up: V::Z.to_array(),
        gravity: (-V::Z * 981.).to_array(),
        revision: field.map_or(0, |f| f.revision),
        alignment: field.map_or(SurfaceAlignment::Free, |f| f.alignment),
    }
}

pub(super) fn intersect(field: &WorkspaceSurface, pos: V, dir: V) -> Option<V> {
    if field.samples.is_empty() || !pos.is_finite() || !dir.is_finite() {
        return None;
    }
    let ceiling = field
        .volumes
        .iter()
        .filter_map(|volume| volume.hit(pos.to_array(), dir.to_array(), [0.; 3]))
        .min_by(f64::total_cmp);
    let mut start = 0.;
    let mut end = 0.1;
    for _ in 0..96 {
        let p = pos + dir * end;
        let delta = p.z - terrain(field, p);
        if delta <= 0. {
            for _ in 0..32 {
                let middle = (start + end) * 0.5;
                let p = pos + dir * middle;
                if p.z > terrain(field, p) {
                    start = middle
                } else {
                    end = middle
                }
            }
            return Some(pos + dir * ceiling.map_or(end, |t| t.min(end)));
        }
        if end > 6.4e9 {
            break;
        }
        start = end;
        end += (delta * 0.45).max(0.1).max(end * 0.25);
    }
    ceiling.map(|t| pos + dir * t)
}

fn follow(
    old: &WorkspaceSurface,
    next: &WorkspaceSurface,
    mut pose: lince_wire::dynamics::Pose,
) -> Option<lince_wire::dynamics::Pose> {
    let p = V::from_array(pose.pos);
    for field in [old, next] {
        let radius = (field.samples.len().isqrt() as f64 - 3.) * field.pitch * 0.5;
        if (p.x - field.pose.position[0]).abs() > radius
            || (p.y - field.pose.position[1]).abs() > radius
        {
            return None;
        }
    }
    let before = contact(Some(old), p);
    let after = contact(Some(next), p);
    if before.point == after.point && before.normal == after.normal {
        return None;
    }
    pose.pos[2] += after.point[2] - before.point[2];
    let a = V::from_array(before.normal).as_vec3();
    let b = V::from_array(after.normal).as_vec3();
    let axis = a.cross(b);
    let q = Quat::from_xyzw(axis.x, axis.y, axis.z, 1. + a.dot(b)).normalize();
    pose.rot = (q * Quat::from_array(pose.rot)).normalize().to_array();
    Some(pose)
}

impl<H: Host> Stage<H> {
    fn refine_support(&mut self, workspace: u8, old: &WorkspaceSurface, next: &WorkspaceSurface) {
        use crate::shell::placements::{Authority, pl_flags};
        use lince_scene::PlacementFlags;
        if old.samples.is_empty() || next.samples.is_empty() {
            return;
        }
        for row in 0..self.shell.placements.len() {
            let i = row as usize;
            let pl = &self.shell.placements;
            if pl.workspace[i] != workspace
                || pl.flags[i] & (pl_flags::PINNED | pl_flags::REMOVED) != 0
            {
                continue;
            }
            let flags = PlacementFlags(self.shell.tiling.bits(row));
            if !flags.has(PlacementFlags::FOLLOW_SLOPE) || flags.has(PlacementFlags::CAMERA_BOUND) {
                continue;
            }
            let fixed =
                pl.authority[i] == Authority::Physics && flags.has(PlacementFlags::WORLD_PINNED);
            if !(fixed || pl.authority[i] == Authority::Authored) {
                continue;
            }
            if let Some(pose) = follow(old, next, pl.resolved[i]) {
                self.place_row_box(row, pose, pl.half_ext[i]);
                if fixed {
                    self.body_placed(row);
                }
            }
        }
    }

    fn surface_world(&self, workspace: u8) -> Option<usize> {
        self.shell
            .workspaces
            .get(workspace as usize)?
            .spatial
            .map(|entry| entry.world)
            .or_else(|| self.records_world(workspace))
    }

    pub fn has_workspace_surface(&self, workspace: u8) -> bool {
        self.surface_world(workspace)
            .is_some_and(|id| self.spatial.scale.floors.contains_key(&id))
    }

    pub(crate) fn selection_plane(&self, workspace: u8, point: [f64; 3]) -> f64 {
        self.surface_world(workspace)
            .and_then(|id| self.spatial.scale.floors.get(&id))
            .map_or(0., |field| height(field, V::from_array(point)))
    }

    pub fn placement_contact(&self, view: u32, at: Option<[f64; 2]>) -> Option<SurfaceContact> {
        let entry = self.shell.views.get(view as usize)?;
        let id = self.surface_world(entry.workspace)?;
        let field = self
            .spatial
            .scale
            .secondary
            .get(&view)
            .or_else(|| self.spatial.scale.floors.get(&id))
            .map(AsRef::as_ref);
        if !self.is_spatial(view) {
            let hit = match self.hit(self.seat.output, self.seat.pos) {
                Some(crate::stage::input::Hit::Background { view: v, world, .. }) if v == view => {
                    world
                }
                _ => entry.camera.centre,
            };
            let [x, y] = at
                .filter(|at| at.iter().all(|p| p.is_finite()))
                .unwrap_or(hit);
            let mut surface = contact(field, V::new(x, y, 0.));
            if surface.alignment == SurfaceAlignment::Upright {
                surface.alignment = SurfaceAlignment::Ground;
            }
            return Some(surface);
        }
        if field.is_some_and(|f| f.samples.is_empty()) {
            return None;
        }
        if let Some([x, y]) = at.filter(|at| at.iter().all(|p| p.is_finite())) {
            return Some(contact(field, V::new(x, y, 0.)));
        }
        let target = entry.target;
        let pointer = self.seat.pos;
        let over_canvas = self.seat.output == entry.output as usize
            && matches!(self.hit(self.seat.output,pointer),Some(crate::stage::input::Hit::Background{view:v,..}) if v==view);
        let aim = if over_canvas {
            pointer
        } else {
            [
                f64::from(target.x0) + f64::from(target.width()) * 0.5,
                f64::from(target.y0) + f64::from(target.height()) * 0.61,
            ]
        };
        let p = self.surface_hit(view, Some(aim))?;
        Some(contact(field, V::from_array(p)))
    }

    pub fn surface_hit(&self, view: u32, pixel: Option<[f64; 2]>) -> Option<[f64; 3]> {
        let sv = self.spatial.view(view)?;
        let field = self
            .spatial
            .scale
            .secondary
            .get(&view)
            .or_else(|| self.spatial.scale.floors.get(&sv.world));
        let cam = sv.camera;
        let dir = pixel.map_or_else(
            || cam.forward(),
            |at| super::pick::ray(&cam, self.shell.views[view as usize].target, at).1,
        );
        if let Some(field) = field {
            return intersect(field, cam.pos, dir.as_dvec3()).map(V::to_array);
        }
        let entry = self.shell.views.get(view as usize)?;
        let plane = self.shell.workspaces[entry.workspace as usize]
            .view3d
            .working_plane;
        let t = (plane - cam.pos.z) / f64::from(dir.z);
        (t.is_finite() && t >= 0.).then(|| (cam.pos + dir.as_dvec3() * t).to_array())
    }

    fn prepare_floor(&mut self) {
        self.gfx.want_world_pipelines();
        let layers = &mut self.spatial.scale;
        if layers.gpu.is_none()
            && layers.wait.is_none()
            && matches!(self.gfx, crate::stage::gfx::Gfx::Vulkan(_))
        {
            let memory = &mut self.spatial.memory;
            memory.want_ring();
            layers.wait = Some(memory.ask(memory::Job::World(scale::CAP), crate::time::now_ns()));
            if !memory::worker_on() {
                self.make_queued_now()
            }
        }
    }

    pub(crate) fn set_workspace_surface(
        &mut self,
        workspace: u8,
        surface: Option<Arc<WorkspaceSurface>>,
    ) {
        let Some(world) = self.surface_world(workspace) else {
            return;
        };
        let views = self.canvases_of(workspace);
        let active = self
            .canvas_view(self.active_output())
            .filter(|v| views.contains(v))
            .or_else(|| views.first().copied());
        let mut settle = true;
        if let Some(frame) = surface {
            let p = frame.pose;
            if frame.view.instances.len() > scale::CAP[2] as usize
                || !frame.view.metres_per_unit.is_finite()
                || frame.view.metres_per_unit <= 0.
                || frame.view.atoms.is_some()
                || !frame.view.tiles.is_empty()
                || !p.position.iter().all(|x| x.is_finite())
                || !p.rotation.iter().all(|x| x.is_finite())
                || !(0.001..std::f32::consts::PI).contains(&p.fov)
                || !(frame.pitch > 0. && frame.pitch.is_finite())
                || frame.samples.iter().any(|x| !x.is_finite())
                || frame.volumes.len() > 16
                || frame.volumes.iter().any(|v| !v.valid())
            {
                return;
            }
            if let Some(v) = frame.observer {
                if Some(v) != active
                    && (views.contains(&v)
                        || self.spatial.view(v).is_some_and(|s| {
                            s.through
                                .is_some_and(|t| t.door.to == workspace && t.door.globe)
                        }))
                    && let Some(sv) = self.spatial.view_mut(v)
                    && sv.world == world
                {
                    sv.layer_shows = None;
                    sv.over_shows = None;
                    self.spatial.scale.secondary.insert(v, frame);
                    self.prepare_floor();
                    self.damage_output(self.shell.views[v as usize].output as usize);
                    self.arm_dirty(crate::time::now_ns());
                }
                return;
            }
            if let Some(old) = self.spatial.scale.floors.get(&world).cloned() {
                self.refine_support(workspace, &old, &frame);
            }
            let seek = frame.seek;
            let first = self.spatial.scale.floors.insert(world, frame).is_none();
            if self.shell.workspaces[workspace as usize].spatial.is_none() {
                self.project_plan(workspace, true);
            }
            if !views.iter().any(|&v| self.is_spatial(v)) {
                return;
            }
            settle = !seek && !first;
            self.prepare_floor();
            for &v in &views {
                let Some(current) = self.spatial.view(v).map(|sv| sv.camera) else {
                    continue;
                };
                if !first && Some(v) != active {
                    continue;
                }
                self.spatial.scale.secondary.remove(&v);
                if seek || first {
                    let camera = Camera {
                        pos: V::from_array(p.position),
                        orient: Quat::from_array(p.rotation).normalize(),
                        fov_y: p.fov,
                        ..current
                    };
                    self.set_spatial_camera(v, camera);
                    self.spatial_travel(v, p.travel, p.speed);
                    if let Some(sv) = self.spatial.view_mut(v) {
                        sv.ctl.accept_pose();
                    }
                    self.spatial.scale.reported.insert(v, p);
                }
            }
        } else {
            self.spatial.scale.floors.remove(&world);
            self.spatial.scale.observers.remove(&world);
            for v in &views {
                self.spatial.scale.secondary.remove(v);
            }
        }
        for vi in views {
            if self.spatial.scale.secondary.contains_key(&vi) {
                continue;
            }
            if let Some(sv) = self.spatial.view_mut(vi) {
                sv.layer_shows = None;
                sv.over_shows = None;
                sv.ctl.settle = settle;
            }
            self.damage_output(self.shell.views[vi as usize].output as usize);
        }
        self.arm_dirty(crate::time::now_ns());
    }

    pub(super) fn report_surface(&mut self, view: u32, k: usize, workspace: u8) {
        let sv = &self.spatial.views[k];
        let Some(base) = self.spatial.scale.floors.get(&sv.world) else {
            return;
        };
        let world = sv.world;
        let default_pose = base.pose;
        let active = self
            .canvas_view(self.active_output())
            .filter(|&v| self.spatial.view(v).is_some_and(|c| c.world == world))
            .or_else(|| {
                self.spatial
                    .views
                    .iter()
                    .find(|s| s.world == world && s.through.is_none())
                    .map(|s| s.view)
            });
        if self.spatial.views.len() > 1 || self.spatial.scale.observers.contains_key(&world) {
            let observers: Vec<_> = self
                .spatial
                .views
                .iter()
                .filter(|v| v.world == world && v.through.is_none() && Some(v.view) != active)
                .map(|v| {
                    let target = self.shell.views[v.view as usize].target;
                    let (travel, speed) = v
                        .ctl
                        .travel
                        .unwrap_or((default_pose.travel, default_pose.speed));
                    lince_wire::scale::SurfaceObserver {
                        view: v.view,
                        size: [target.width() as u32, target.height() as u32],
                        pose: SurfacePose {
                            position: v.camera.pos.to_array(),
                            rotation: v.camera.orient.to_array(),
                            fov: v.camera.fov_y,
                            travel,
                            speed,
                        },
                    }
                })
                .collect();
            if self
                .spatial
                .scale
                .observers
                .get(&world)
                .map_or(&[][..], |old| old.as_ref())
                != observers.as_slice()
            {
                let views: Arc<[_]> = observers.into();
                if views.is_empty() {
                    self.spatial.scale.observers.remove(&world);
                } else {
                    self.spatial.scale.observers.insert(world, views.clone());
                }
                self.send_ui(UiEvent::SurfaceObservers { workspace, views });
            }
        }
        if active != Some(view) {
            return;
        }
        let sv = &self.spatial.views[k];
        let (travel, speed) = sv
            .ctl
            .travel
            .unwrap_or((default_pose.travel, default_pose.speed));
        let pose = SurfacePose {
            position: sv.camera.pos.to_array(),
            rotation: sv.camera.orient.to_array(),
            fov: sv.camera.fov_y,
            travel,
            speed,
        };
        let previous = self.spatial.scale.reported.insert(view, pose);
        if previous != Some(pose)
            && (pose
                .position
                .iter()
                .zip(default_pose.position)
                .any(|(a, b)| (a - b).abs() > 1e-5)
                || pose
                    .rotation
                    .iter()
                    .zip(default_pose.rotation)
                    .any(|(a, b)| (a - b).abs() > 1e-5)
                || pose.travel != default_pose.travel
                || pose.speed != default_pose.speed)
        {
            self.send_ui(UiEvent::SurfaceView {
                workspace,
                pose: Some(pose),
                centre: [0.; 2],
                zoom: 1.,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_wire::scale::ScaleView;
    #[test]
    fn surface_ray_and_support_agree_after_a_rebase() {
        let mut f = WorkspaceSurface {
            observer: None,
            view: Arc::new(ScaleView {
                atoms: None,
                tiles: Default::default(),
                instances: Default::default(),
                root: 0,
                metres_per_unit: 1.,
                near: 0.1,
                size: [1, 1],
                projection: [[0.; 4]; 4],
                cell: [0; 3],
                off: [0.; 3],
            }),
            pose: SurfacePose {
                position: [0.; 3],
                rotation: [0., 0., 0., 1.],
                fov: 1.,
                travel: Default::default(),
                speed: 1.,
            },
            alignment: SurfaceAlignment::Upright,
            seek: false,
            revision: 1,
            volumes: Default::default(),
            pitch: 50.,
            samples: Arc::from([0., 10., 20., 0., 10., 20., 0., 10., 20.]),
            sensitivity: 1.,
        };
        for x in [0., -355234040.] {
            f.pose.position[0] = x;
            let mut moved = (*f.samples).to_vec();
            for v in &mut moved {
                *v += 37.;
            }
            let old = f.samples.clone();
            let mut n = WorkspaceSurface {
                observer: None,
                view: f.view.clone(),
                pose: f.pose,
                alignment: f.alignment,
                seek: false,
                revision: 2,
                volumes: Default::default(),
                pitch: 50.,
                samples: moved.into(),
                sensitivity: 1.,
            };
            let original = lince_wire::dynamics::Pose::flat(x, 0.);
            let on_new = follow(&f, &n, original).unwrap();
            assert_eq!(on_new.pos[2], 37.);
            assert_eq!(follow(&n, &f, on_new).unwrap().pos, original.pos);
            n.samples = old;
            assert!(follow(&n, &f, original).is_none());
            let eye = V::new(x + 25., 0., 178.);
            let hit = intersect(&f, eye, -V::Z).unwrap();
            assert!((hit.z - 15.).abs() < 1e-5);
            assert!((height(&f, hit) - hit.z).abs() < 1e-5);
            assert!(intersect(&f, eye, V::Z).is_none());
            let support = contact(Some(&f), hit);
            assert_eq!(support.revision, 1);
            let lid = lince_wire::scale::SurfaceVolume {
                centre: [x, 0., 320.],
                half: [100., 80., 20.],
                east_scale: 0.66,
                heading: 0.75,
            };
            f.volumes = Arc::from([lid]);
            let head = V::new(x, 0., 178.);
            let over = V::new(x, 0., 550.);
            assert_eq!(height(&f, head), 10.);
            assert_eq!(height(&f, over), 340.);
            assert_eq!(intersect(&f, head, V::Z).unwrap().z, 300.);
            assert_eq!(intersect(&f, over, -V::Z).unwrap().z, 340.);
            assert!(sweep(&f, head, V::Z * 500.).z < 122.);
            let across = V::X * 500.;
            assert_eq!(sweep(&f, head, across), across);
            f.volumes = Arc::default();
            assert!(support.normal[2] > 0.9 && support.gravity[2] < 0.);
            assert!((support.point[2] - hit.z).abs() < 1e-5);
        }
    }
}
