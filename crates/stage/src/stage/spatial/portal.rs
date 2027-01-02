use super::*;
use lince_wire::{
    scale::{SurfaceObserver, SurfacePose},
    screen::SpatialTravel,
};
use lince_world::math::{DVec3 as V, Quat, Vec3};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Doorway {
    pub owner: u8,
    pub index: usize,
    pub reverse: bool,
    pub from: u8,
    pub to: u8,
    pub entrance: [f64; 3],
    pub exit: [f64; 3],
    pub yaw: f32,
    pub exit_yaw: f32,
    pub width: f64,
    pub height: f64,
    pub reveal: f64,
    pub range: f64,
    pub depth: u8,
    pub manual: bool,
    pub two_sided: bool,
    pub globe: bool,
}

fn turn(yaw: f32) -> Quat {
    Quat::from_axis_angle(Vec3::Z, yaw)
}

impl Doorway {
    fn local(self, pos: V) -> V {
        turn(-self.yaw).rotate_d(pos - V::from_array(self.entrance))
    }

    fn mapped(self, camera: Camera) -> Camera {
        Camera {
            pos: V::from_array(self.exit) + turn(self.exit_yaw).rotate_d(self.local(camera.pos)),
            orient: (turn(self.exit_yaw - self.yaw) * camera.orient).normalize(),
            ..camera
        }
    }

    pub fn contact(self, mut start: SurfacePose, end: SurfacePose) -> SurfacePose {
        let eye = V::from_array(start.position);
        let delta = V::from_array(end.position) - eye;
        if let Some(t) = self.hit(eye, delta).filter(|&t| t <= 1.) {
            start.position = (eye + delta * (t - 1e-6).max(0.)).to_array();
        }
        start
    }

    pub fn landing(self, mut p: SurfacePose, walking: bool) -> SurfacePose {
        let local = self.local(V::from_array(p.position));
        let side = if self.two_sided && local.y < 0. {
            -1.
        } else {
            1.
        };
        let offset = if walking {
            V::new(local.x, -side * 6., local.z.max(168.))
        } else {
            V::new(0., -side * 46., 168.)
        };
        p.position = (V::from_array(self.exit) + turn(self.exit_yaw).rotate_d(offset)).to_array();
        let mut heading =
            (turn(self.exit_yaw - self.yaw) * Quat::from_array(p.rotation)).normalize();
        let dir = turn(self.exit_yaw).rotate(-Vec3::Y) * side as f32;
        if !walking && heading.rotate(-Vec3::Z).dot(dir) < 0.75 {
            heading = Quat::from_basis(Vec3::Z.cross(dir), -Vec3::Z, -dir);
        }
        p.rotation = heading.to_array();
        if p.travel == SpatialTravel::Orbit {
            p.travel = SpatialTravel::Walk;
        }
        p
    }

    fn hit(self, pos: V, dir: V) -> Option<f64> {
        let p = self.local(pos);
        let d = turn(-self.yaw).rotate_d(dir);
        if (!self.two_sided && p.y <= 0.) || p.y * d.y >= 0. {
            return None;
        }
        let t = -p.y / d.y;
        let q = p + d * t;
        (q.x.abs() <= self.width * 0.5 && (0. ..=self.height).contains(&q.z)).then_some(t)
    }

    fn sole_target(camera: Camera, doors: impl Iterator<Item = Self>) -> Option<(f64, Self, Vec3)> {
        let mut nearby = doors.filter_map(|d| {
            let offset = V::from_array(d.entrance) + V::Z * (d.height * 0.5) - camera.pos;
            let distance = offset.length();
            if distance > d.reveal.max(1200.) {
                return None;
            }
            let [x, y, _] = camera.project(offset.as_vec3())?;
            if x.abs() > 1. || y.abs() > 1. {
                return None;
            }
            d.hit(camera.pos, offset)?;
            Some((distance, d, offset.as_vec3().normalize_or_zero()))
        });
        let only = nearby.next()?;
        nearby.next().is_none().then_some(only)
    }

    fn visible(self, camera: Camera) -> Option<f64> {
        let p = self.local(camera.pos);
        let centre = V::from_array(self.entrance) + V::Z * (0.5 * self.height) - camera.pos;
        let dist = centre.length();
        let forward = turn(-self.yaw).rotate(camera.forward()).as_dvec3();
        let farthest =
            -forward.dot(p) + forward.x.abs() * self.width * 0.5 + forward.z.max(0.) * self.height;
        if self.depth == 0
            || farthest <= 0.
            || dist > self.reveal
            || p.y.abs() < 0.01
            || (!self.two_sided && p.y < 0.)
            || !camera.frustum().sphere(
                centre.as_vec3(),
                (0.5 * self.width.hypot(self.height)) as f32,
            )
        {
            return None;
        }
        Some(dist)
    }

    fn mask(self, camera: Camera) -> [[f32; 4]; 3] {
        let inv = turn(-self.yaw);
        let p = self.local(camera.pos).as_vec3();
        let [r, d, f] = camera.view_rows().map(|v| inv.rotate(v));
        let mut mask = [[0.; 4]; 3];
        for (i, a) in [r * (camera.aspect / camera.focal()), d / camera.focal(), f]
            .into_iter()
            .enumerate()
        {
            let depth = -camera.near * a.y / p.y;
            mask[0][i] = (p.x * depth + a.x * camera.near) / (self.width as f32 * 0.5);
            mask[1][i] = ((p.z - self.height as f32 * 0.5) * depth + a.z * camera.near)
                / (self.height as f32 * 0.5);
            mask[2][i] = depth;
        }
        mask[2][3] = camera.near / (self.range + p.y.abs() as f64).max(1.) as f32;
        mask
    }
}

fn aperture_bounds(mask: [[f32; 4]; 3], target: crate::geom::IRect) -> crate::geom::IRect {
    use crate::geom::IRect;

    let empty = IRect::new(target.x0, target.y0, target.x0, target.y0);
    if target.is_empty() || !mask.iter().flatten().all(|v| v.is_finite()) {
        return empty;
    }
    let mut points = [[0.; 2]; 8];
    points[..4].copy_from_slice(&[[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]]);
    let mut count = 4;
    for axis in &mask[..2] {
        for sign in [-1., 1.] {
            let plane = |i: usize| f64::from(mask[2][i]) + sign * f64::from(axis[i]);
            let (a, b, c) = (plane(0), plane(1), plane(2));
            let distance = |[x, y]: [f64; 2]| a * x + b * y + c;
            let input = points;
            let mut prev = input[count - 1];
            let mut d0 = distance(prev);
            let mut n = 0;
            for &p in &input[..count] {
                let d1 = distance(p);
                if (d0 < 0.) != (d1 < 0.) {
                    let t = d0 / (d0 - d1);
                    points[n] = std::array::from_fn(|i| prev[i] + (p[i] - prev[i]) * t);
                    n += 1;
                }
                if d1 >= 0. {
                    points[n] = p;
                    n += 1;
                }
                prev = p;
                d0 = d1;
            }
            if n == 0 {
                return empty;
            }
            count = n;
        }
    }
    let mut bounds = IRect::new(target.x1, target.y1, target.x0, target.y0);
    for &[x, y] in &points[..count] {
        let x = f64::from(target.x0) + (x + 1.) * 0.5 * f64::from(target.width());
        let y = f64::from(target.y0) + (y + 1.) * 0.5 * f64::from(target.height());
        bounds.x0 = bounds.x0.min((x - 1.).floor() as i32);
        bounds.y0 = bounds.y0.min((y - 1.).floor() as i32);
        bounds.x1 = bounds.x1.max((x + 1.).ceil() as i32);
        bounds.y1 = bounds.y1.max((y + 1.).ceil() as i32);
    }
    bounds.intersect(&target)
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Through {
    pub parent: u32,
    pub door: Doorway,
    pub level: u8,
    pub mask: [[f32; 4]; 3],
    pub bounds: crate::geom::IRect,
}

#[derive(Default)]
pub(super) struct Portals {
    doors: Vec<Doorway>,
    observers: HashMap<u8, Arc<[SurfaceObserver]>>,
}

impl<H: Host> Stage<H> {
    pub fn set_doorways(&mut self, doors: Vec<Doorway>) {
        if self.spatial.portals.doors != doors {
            self.spatial.portals.doors = doors;
            for o in 0..self.outputs.len() {
                self.damage_output(o);
            }
        }
    }

    fn close_door_view(&mut self, view: u32, output: usize) {
        let ws = self.shell.views[view as usize].workspace;
        self.set_flat(view);
        self.retire_preview_view(view, output);
        if self.shell.workspaces[ws as usize].spatial.is_none()
            && !self
                .spatial
                .views
                .iter()
                .any(|v| self.shell.views[v.view as usize].workspace == ws)
        {
            self.project_plan(ws, true);
        }
    }

    pub(crate) fn place_doorways(&mut self, output: usize) {
        let mut pending: Vec<u32> = self
            .spatial
            .views
            .iter()
            .filter(|v| {
                v.through.is_some() && self.shell.views[v.view as usize].output as usize == output
            })
            .map(|v| v.view)
            .collect();
        if pending.is_empty() && self.spatial.portals.doors.is_empty() {
            return;
        }
        let mut queue = Vec::new();
        if let Some(parent) = self.canvas_view(output)
            && self.is_spatial(parent)
            && self.output_mode(output) == crate::input::gesture::Mode::Normal
        {
            queue.push(parent);
        }
        let limit = super::MAX_DOOR_VIEWS.min(
            crate::shell::previews::MAX_SHOWN.saturating_sub(
                self.shell
                    .previews
                    .list
                    .iter()
                    .filter(|p| p.view.is_some_and(|(_, o)| o == output))
                    .count(),
            ),
        );
        let mut next = 0;
        while let Some(&parent) = queue.get(next) {
            next += 1;
            if queue.len() > limit {
                break;
            }
            let parent_view = &self.shell.views[parent as usize];
            let (from, target) = (parent_view.workspace, parent_view.target);
            let sv = self.spatial.view(parent).unwrap();
            let (source, previous) = (sv.camera, sv.through);
            if previous.is_some_and(|p| p.level >= 2 || p.door.depth < 2) {
                continue;
            }
            let mut candidates: Vec<_> = self
                .spatial
                .portals
                .doors
                .iter()
                .copied()
                .filter(|d| {
                    d.from == from
                        && !previous.is_some_and(|p| {
                            (p.door.owner, p.door.index) == (d.owner, d.index)
                                || d.to == p.door.from
                        })
                })
                .filter_map(|d| {
                    let distance = d.visible(source)?;
                    let mask = d.mask(source);
                    let bounds = aperture_bounds(mask, target);
                    let bounds = previous.map_or(bounds, |p| bounds.intersect(&p.bounds));
                    (!bounds.is_empty()).then_some((distance, d, mask, bounds))
                })
                .collect();
            candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, door, mask, bounds) in candidates.into_iter().take(1 + limit - queue.len()) {
                let Some(world) = self.records_world(door.to) else {
                    continue;
                };
                let camera = door.mapped(source);
                let found = pending.iter().position(|&v| {
                    self.spatial.view(v).is_some_and(|s| {
                        s.world == world
                            && s.through.is_some_and(|p| {
                                p.parent == parent
                                    && (p.door.owner, p.door.index, p.door.reverse)
                                        == (door.owner, door.index, door.reverse)
                            })
                    })
                });
                let view = if let Some(at) = found {
                    pending.swap_remove(at)
                } else {
                    let v = self.preview_view(output, door.to);
                    let slot = &mut self.shell.views[v as usize];
                    slot.target = target;
                    slot.builds = true;
                    slot.portal = true;
                    self.project_plan(door.to, false);
                    self.set_spatial(v, world, camera);
                    v
                };
                let list = &mut self.outputs[output].views;
                list.retain(|&v| v != view);
                let pos = list.iter().position(|&v| v == parent).unwrap() + 1;
                list.insert(pos, view);
                let dest = &mut self.shell.views[view as usize];
                if dest.target != target {
                    dest.target = target;
                    dest.placements_changed = true;
                }
                let sv = self.spatial.view_mut(view).unwrap();
                if sv.through.is_some_and(|t| t.door != door) {
                    sv.layer_shows = None;
                }
                sv.through = Some(Through {
                    parent,
                    door,
                    level: previous.map_or(1, |p| p.level + 1),
                    mask,
                    bounds,
                });
                queue.push(view);
            }
        }
        for v in pending {
            self.close_door_view(v, output);
        }
    }

    pub(super) fn aim_doorway(&mut self, k: usize, mut through: Through, now: Ns) {
        let Some(parent) = self.spatial.view(through.parent) else {
            return;
        };
        let camera = through.door.mapped(parent.camera);
        through.mask = through.door.mask(parent.camera);
        let target = self.shell.views[through.parent as usize].target;
        through.bounds = aperture_bounds(through.mask, target);
        if let Some(up) = parent.through {
            through.bounds = through.bounds.intersect(&up.bounds);
        }
        let travel = parent.ctl.travel;
        let sv = &mut self.spatial.views[k];
        if sv.through.is_some_and(|old| old.bounds != through.bounds) {
            sv.layer_shows = None;
        }
        sv.through = Some(through);
        sv.ctl.travel = travel;
        if !same_camera(&camera, &sv.camera) {
            sv.camera = camera;
            sv.last_move = now;
        }
    }

    pub(crate) fn report_doorways(&mut self) {
        let mut observers: HashMap<u8, Vec<SurfaceObserver>> = HashMap::new();
        for sv in &self.spatial.views {
            if let Some(p) = sv.through
                && p.door.globe
            {
                let target = self.shell.views[sv.view as usize].target;
                observers
                    .entry(p.door.to)
                    .or_default()
                    .push(SurfaceObserver {
                        view: sv.view,
                        size: [target.width() as u32, target.height() as u32],
                        pose: pose(sv),
                    });
            }
        }
        let previous = &mut self.spatial.portals.observers;
        if observers.is_empty() && previous.is_empty() {
            return;
        }
        let mut updates: Vec<(u8, Arc<[SurfaceObserver]>)> = Vec::new();
        for &workspace in previous.keys() {
            if !observers.contains_key(&workspace) {
                updates.push((workspace, Arc::from([])));
            }
        }
        for (workspace, views) in observers {
            if previous.get(&workspace).map(|v| v.as_ref()) != Some(views.as_slice()) {
                updates.push((workspace, Arc::from(views)));
            }
        }
        for (workspace, views) in updates {
            if views.is_empty() {
                self.spatial.portals.observers.remove(&workspace);
            } else {
                self.spatial
                    .portals
                    .observers
                    .insert(workspace, views.clone());
            }
            self.send_ui(UiEvent::DoorObservers { workspace, views });
        }
    }

    pub(super) fn door_interval(&self, v: u32, pos: [f64; 2]) -> Option<(f64, f64)> {
        let sv = self.spatial.view(v)?;
        let p = sv.through?;
        let parent = self.spatial.view(p.parent)?;
        let (origin, dir) = pick::ray(
            &parent.camera,
            self.shell.views[p.parent as usize].target,
            pos,
        );
        let near = p.door.hit(origin, dir.as_dvec3())?;
        let far = (p.door.local(origin).y.abs() + p.door.range)
            / f64::from(dir.dot(parent.camera.forward())).max(0.001);
        (near < far).then_some((near, far))
    }

    pub(super) fn pick_interval(&self, v: u32, pos: [f64; 2]) -> (f64, f64) {
        let (start, mut end) = self.door_interval(v, pos).unwrap_or((0., f64::INFINITY));
        for child in &self.spatial.views {
            if child.through.is_some_and(|p| p.parent == v)
                && let Some((distance, _)) = self.door_interval(child.view, pos)
                && distance >= start
                && distance < end
            {
                end = distance;
            }
        }
        (start, end)
    }

    pub(crate) fn through_pixel(&self, v: u32, pos: [f64; 2]) -> bool {
        let Some(sv) = self.spatial.view(v) else {
            return true;
        };
        let Some(p) = sv.through else {
            return true;
        };
        let Some(parent) = self.spatial.view(p.parent) else {
            return false;
        };
        let (origin, dir) = pick::ray(
            &parent.camera,
            self.shell.views[p.parent as usize].target,
            pos,
        );
        let Some((t, _)) = self.door_interval(v, pos) else {
            return false;
        };
        let (start, end) = self
            .door_interval(p.parent, pos)
            .unwrap_or((0., f64::INFINITY));
        if t < start
            || t > end
            || self.spatial.worlds[parent.world]
                .colliders
                .as_ref()
                .is_some_and(|c| {
                    c.ray_hit(origin + dir.as_dvec3() * start, dir, t - start)
                        .is_some()
                })
        {
            return false;
        }
        self.through_pixel(p.parent, pos)
    }

    pub(crate) fn return_door(&mut self, view: u32, previous: Option<V>) -> bool {
        let Some(sv) = self.spatial.view(view) else {
            return false;
        };
        if sv.through.is_some() {
            return false;
        }
        let workspace = self.shell.views[view as usize].workspace;
        let cam = sv.camera;
        let eye = previous.unwrap_or(cam.pos);
        let dir = if previous.is_some() {
            cam.pos - eye
        } else {
            cam.forward().as_dvec3()
        };
        let doors = self
            .spatial
            .portals
            .doors
            .iter()
            .copied()
            .filter(|d| d.reverse && d.from == workspace && !(previous.is_some() && d.manual));
        let nearest = doors
            .clone()
            .filter_map(|d| {
                let t = d.hit(eye, dir)?;
                (t <= if previous.is_some() {
                    1.
                } else {
                    d.reveal.max(1200.)
                })
                .then_some((t, d, cam.forward()))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .or_else(|| {
                if previous.is_none() {
                    Doorway::sole_target(cam, doors)
                } else {
                    None
                }
            });
        let Some((t, d, aim)) = nearest else {
            return false;
        };
        let mut start = pose(sv);
        if previous.is_some() {
            start = d.contact(
                SurfacePose {
                    position: eye.to_array(),
                    ..start
                },
                start,
            );
        } else if self.spatial.worlds[sv.world]
            .colliders
            .as_ref()
            .is_some_and(|c| c.ray_hit(eye, aim, t).is_some())
        {
            return false;
        }
        let landing = d.landing(start, previous.is_some());
        self.send_ui(UiEvent::DoorReturn {
            output: self.shell.views[view as usize].output,
            workspace: d.owner,
            index: d.index,
            from: workspace,
            pose: landing,
        });
        true
    }
}

fn pose(sv: &SpatialView) -> SurfacePose {
    let (travel, speed) = sv.ctl.travel.unwrap_or((SpatialTravel::Walk, 1.));
    SurfacePose {
        position: sv.camera.pos.to_array(),
        rotation: sv.camera.orient.to_array(),
        fov: sv.camera.fov_y,
        travel,
        speed,
    }
}

pub(super) fn mask_view(spatial: &Spatial, view: u32, gpu: &mut ViewGpu) {
    let mut current = spatial.view(view);
    for i in 0..2 {
        let Some(mut p) = current.and_then(|v| v.through) else {
            break;
        };
        current = spatial.view(p.parent);
        if let Some(src) = current
            && let Some(layer) = &src.layer
        {
            p.mask[0][3] = layer.tex_depth as f32;
            p.mask[1][3] = SPATIAL_TIERS[src.tier].0;
        }
        for (dst, x) in gpu._reserved[1 + i * 12..]
            .iter_mut()
            .zip(p.mask.into_iter().flatten())
        {
            *dst = x.to_bits();
        }
    }
}

pub(super) fn clip(p: Option<Through>) -> [f32; 4] {
    p.map_or([0.; 4], |p| p.mask[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doorway() -> Doorway {
        Doorway {
            owner: 1,
            index: 0,
            reverse: false,
            from: 1,
            to: 2,
            entrance: [0.; 3],
            exit: [100., 200., 30.],
            yaw: 0.,
            exit_yaw: 0.,
            width: 200.,
            height: 300.,
            reveal: 1500.,
            range: 900.,
            depth: 2,
            manual: false,
            two_sided: false,
            globe: false,
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_flat_destination_has_a_live_3d_view_only_inside_the_frame_and_reveal_range() {
        use crate::harness::{NullStageConfig, spawn_null};
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let a = s.add_workspace();
            let b = s.add_workspace();
            let c = s.add_workspace();
            let v = s.add_view(0, a);
            let start = Camera::from_yaw_pitch(V::new(0., 450., 168.), 0., 0., 1., 0.1, 1.6);
            let world = s.world_install(a, Default::default());
            let room = s.world_install(b, Default::default());
            s.world_install(c, Default::default());
            s.set_workspace_spatial(a, Some((world, start)));
            let first = Doorway {
                owner: a,
                from: a,
                to: b,
                ..doorway()
            };
            let second = Doorway {
                owner: b,
                from: b,
                to: c,
                entrance: [100., -200., 30.],
                ..doorway()
            };
            s.set_doorways(vec![
                first,
                second,
                Doorway {
                    owner: c,
                    from: c,
                    to: a,
                    ..second
                },
            ]);
            s.place_doorways(0);
            assert_eq!(s.spatial.views.len(), 3);
            let preview = s.spatial.views.iter().find(|sv| sv.world == room).unwrap();
            let child = preview.view;
            let bounds = preview.through.unwrap().bounds;
            assert!(bounds.area() > 0);
            assert!(bounds.area() < s.shell.views[child as usize].target.area());
            let rect = s.shell.views[child as usize].target;
            let centre = [rect.width() as f64 * 0.5, rect.height() as f64 * 0.5];
            assert!(s.through_pixel(child, centre));
            let nested = s
                .spatial
                .views
                .iter()
                .find(|sv| sv.through.is_some_and(|p| p.level == 2))
                .unwrap()
                .view;
            assert!(s.through_pixel(nested, centre));
            let (root_near, root_far) = s.pick_interval(v, centre);
            let (room_near, room_far) = s.pick_interval(child, centre);
            assert_eq!(root_near, 0.);
            assert_eq!(root_far, room_near);
            assert!((room_far - s.door_interval(nested, centre).unwrap().0).abs() < 1e-5);
            assert!(room_far > room_near);
            assert!(s.pick_interval(v, [0., 0.]).1.is_infinite());
            s.set_doorways(vec![
                Doorway {
                    range: 200.,
                    ..first
                },
                second,
            ]);
            s.place_doorways(0);
            assert!(!s.through_pixel(nested, centre));
            assert!(s.pick_interval(child, centre).1 < room_far);
            assert!(!s.through_pixel(child, [0., 0.]));
            assert!(s.workspace_spatial_camera(b).is_none());
            assert_eq!(s.shown_workspace(0), Some(a));
            s.set_doorways(vec![Doorway { depth: 1, ..first }, second]);
            s.place_doorways(0);
            assert_eq!(s.spatial.views.len(), 2);
            s.set_spatial_camera(
                v,
                Camera {
                    pos: V::new(0., 1501., 168.),
                    ..start
                },
            );
            s.place_doorways(0);
            assert_eq!(s.spatial.views.len(), 1);
            assert!(s.workspace_spatial_camera(b).is_none());
            s.set_spatial_camera(v, start);
            s.set_workspace_spatial(b, Some((room, start)));
            let landing = first.landing(pose(s.spatial.view(v).unwrap()), false);
            s.seat.camera3d.view = Some(v);
            s.seat.camera3d.held = camera::FORWARD;
            s.spatial.view_mut(v).unwrap().ctl.drive = -V::Y * 210.;
            assert!(s.enter_door(v, a, b, landing));
            assert_eq!(s.seat.camera3d.held, camera::FORWARD);
            assert_eq!(s.spatial.view(v).unwrap().ctl.drive, -V::Y * 210.);
            assert_eq!(s.shown_workspace(0), Some(b));
            assert_eq!(
                s.spatial_camera(v).unwrap().pos.to_array(),
                landing.position
            );
            assert!(!s.enter_door(v, a, b, landing));
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[test]
    fn use_can_reach_a_single_visible_door_beside_the_crosshair_without_widening_the_walk_trigger()
    {
        let eye = V::new(0., 450., 168.);
        let c = Camera::from_yaw_pitch(eye, 0., 0., 1., 0.1, 1.6);
        let d = Doorway {
            entrance: [135., 0., 0.],
            ..doorway()
        };
        assert!(d.hit(eye, c.forward().as_dvec3()).is_none());
        assert!(d.hit(eye, -V::Y * 600.).is_none());
        let (distance, target, aim) = Doorway::sole_target(c, [d].into_iter()).unwrap();
        assert_eq!(target, d);
        assert!((d.hit(eye, aim.as_dvec3()).unwrap() - distance).abs() < 0.001);
        let other = Doorway {
            entrance: [-135., 0., 0.],
            ..d
        };
        assert!(Doorway::sole_target(c, [d, other].into_iter()).is_none());
        for entrance in [[830., 0., 0.], [0., -1600., 0.], [0., 700., 0.]] {
            assert!(Doorway::sole_target(c, [Doorway { entrance, ..d }].into_iter()).is_none());
        }
        let back = Doorway {
            yaw: std::f32::consts::PI,
            ..d
        };
        assert!(Doorway::sole_target(c, [back].into_iter()).is_none());
    }

    #[test]
    fn a_door_behind_the_eye_stops_using_a_view_even_inside_its_bounding_sphere() {
        let d = doorway();
        let mut c = Camera::from_yaw_pitch(V::new(0., 6., 168.), 0., 0., 1., 0.1, 1.6);
        assert!(d.visible(c).is_some());
        c.orient = turn(std::f32::consts::PI) * c.orient;
        assert!(d.visible(c).is_none());
    }

    #[test]
    fn the_opening_is_clipped_when_two_corners_are_behind_the_eye() {
        use crate::geom::IRect;
        let target = IRect::new(32, 18, 1632, 1018);
        let d = doorway();
        let camera = |x| {
            Camera::from_yaw_pitch(
                V::new(x, 25., 150.),
                std::f32::consts::FRAC_PI_2,
                0.,
                1.,
                0.1,
                1.6,
            )
        };
        let bounds = aperture_bounds(d.mask(camera(50.)), target);
        assert_eq!((bounds.x0, bounds.y0, bounds.y1), (32, 18, 1018));
        assert!((374..=377).contains(&bounds.x1), "{bounds:?}");
        assert!(aperture_bounds(d.mask(camera(90.)), target).is_empty());
        let head_on = Camera::from_yaw_pitch(V::new(0., 1., 150.), 0., 0., 1., 0.1, 1.6);
        assert_eq!(aperture_bounds(d.mask(head_on), target), target);
    }

    #[test]
    fn the_crop_contains_every_visible_door_pixel_during_traversal() {
        use crate::geom::IRect;
        let d = doorway();
        let target = IRect::from_size(320, 200);
        for step in -12..=12 {
            let camera = Camera::from_yaw_pitch(
                V::new(f64::from(step) * 10., 33., 168.),
                step as f32 * 0.12,
                0.34,
                1.,
                0.1,
                1.6,
            );
            let mask = d.mask(camera);
            let bounds = aperture_bounds(mask, target);
            for y in (0..200).step_by(3) {
                for x in (0..320).step_by(3) {
                    let u = (x as f32 + 0.5) / 160. - 1.;
                    let v = (y as f32 + 0.5) / 100. - 1.;
                    let [a, b, t] = mask.map(|r| r[0] * u + r[1] * v + r[2]);
                    if a.abs().max(b.abs()) < t {
                        assert!((bounds.x0..bounds.x1).contains(&x));
                        assert!((bounds.y0..bounds.y1).contains(&y));
                    }
                }
            }
        }
    }

    #[test]
    fn a_side_step_reveals_different_parts_of_the_room() {
        let d = doorway();
        let mut rays = Vec::new();
        for x in [-200., 0., 200.] {
            let cam = Camera::from_yaw_pitch(V::new(x, 450., 168.), 0.24, -0.11, 1., 0.1, 1.6);
            let dest = d.mapped(cam);
            let frame = cam.project((V::Z * 150. - cam.pos).as_vec3()).unwrap();
            let clock = dest
                .project((V::from_array(d.exit) + V::new(0., -300., 150.) - dest.pos).as_vec3())
                .unwrap();
            rays.push(clock[0] - frame[0]);
            let m = d.mask(cam);
            for (px, py) in [(-100., 0.), (100., 300.), (0., 150.)] {
                let [x, y, depth] = cam
                    .project((V::new(px, 0., py) - cam.pos).as_vec3())
                    .unwrap();
                let [u, v, t] = m.map(|r| r[0] * x + r[1] * y + r[2]);
                assert!((u / t - px as f32 / 100.).abs() < 0.00001);
                assert!((v / t - (py as f32 - 150.) / 150.).abs() < 0.00001);
                assert!((depth - t).abs() < 0.00001);
            }
        }
        assert!(rays[0] < -0.05 && rays[1].abs() < 0.01 && rays[2] > 0.05);
    }

    #[test]
    fn crossing_matches_the_virtual_eye_and_preserves_the_stride() {
        let mut d = doorway();
        d.exit_yaw = 1.5;
        let c = Camera::from_yaw_pitch(V::new(35., 4., 170.), 0.1, -0.18, 1., 0.1, 1.6);
        let mapped = d.mapped(c);
        let p = d.landing(
            SurfacePose {
                position: c.pos.to_array(),
                rotation: c.orient.to_array(),
                fov: c.fov_y,
                travel: SpatialTravel::Walk,
                speed: 1.25,
            },
            true,
        );
        assert!(
            (V::from_array(p.position) - mapped.pos - turn(d.exit_yaw).rotate_d(-V::Y * 10.))
                .length()
                < 0.0001
        );
        assert_eq!(p.rotation, mapped.orient.to_array());
        assert_eq!(p.travel, SpatialTravel::Walk);
        assert_eq!(p.speed, 1.25);
        assert_eq!(d.hit(c.pos, -V::Y), Some(4.));
        assert!(d.hit(V::new(101., 4., 168.), -V::Y).is_none());
        assert!(d.hit(V::new(0., 4., 301.), -V::Y).is_none());
        assert!(d.hit(V::new(0., -4., 168.), V::Y).is_none());
        let from = SurfacePose {
            position: [120., 200., 170.],
            ..p
        };
        let end = SurfacePose {
            position: [-120., -200., 170.],
            ..p
        };
        let contact = d.contact(from, end);
        assert!(contact.position[0].abs() < 0.001);
        assert!(contact.position[1] > 0.);
        d.two_sided = true;
        assert_eq!(d.hit(V::new(0., -4., 168.), V::Y), Some(4.));
        d.depth = 0;
        assert!(d.visible(c).is_none());
    }
}
