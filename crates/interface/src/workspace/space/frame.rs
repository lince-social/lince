use super::*;
use lince_wire::{
    scale::{ScaleView, SurfacePose, WorkspaceSurface},
    screen::SpatialTravel,
};
use lince_world::{math::Quat, scale::frame::DQuat as Q};
use navigation::{eye, rotation};
use std::sync::Arc;

fn axes(p: V) -> V {
    V::new(p.x, p.z, p.y)
}

fn units(s: &Space, v: &View) -> f64 {
    if ground::Ground::at(s, v).is_some() {
        100.
    } else {
        1000. / v.distance.max(1e-25)
    }
}

pub(super) fn coordinates(s: &Space, p: [f64; 3]) -> [f64; 3] {
    let [a, b] = s.globe.floor_origin;
    let deg = 360. / (100. * lince_map::geometry::WORLD_METERS);
    [
        (a - p[1] * deg).clamp(-89.9999999, 89.9999999),
        (b + p[0] * deg / a.to_radians().cos().max(0.001) + 180.).rem_euclid(360.) - 180.,
        p[2] / 100.,
    ]
}

pub(super) fn pose(s: &Space, v: &View, speed: f64) -> SurfacePose {
    let (position, q) = if let Some(g) = ground::Ground::at(s, v) {
        let [lat, lon, z] = g.at;
        let [a, b] = s.globe.floor_origin;
        let [x, y] = earth::metres(lat, lon, a, b);
        let site = g.frame.rot * g.body.site(g.at).rot;
        (
            [x * 100., y * 100., z * 100.],
            site.conjugate() * rotation(v),
        )
    } else {
        ((axes(eye(v)) * units(s, v)).to_array(), rotation(v))
    };
    let rotation = Quat::from_basis(
        axes(q.rotate(V::X)).as_vec3(),
        -axes(q.rotate(V::Y)).as_vec3(),
        axes(q.rotate(V::Z)).as_vec3(),
    )
    .normalize()
    .to_array();
    SurfacePose {
        position,
        rotation,
        fov: v.fov.to_radians() as f32,
        travel: match v.travel {
            Travel::Walk => SpatialTravel::Walk,
            Travel::Fly => SpatialTravel::Fly,
            Travel::Orbit => SpatialTravel::Orbit,
        },
        speed,
    }
}

pub(crate) fn cameras(s: &Space) -> lince_scene::Cameras {
    let v = s.camera.as_ref().unwrap_or(&s.destinations[0].view);
    let p = pose(s, v, 1.);
    let mut cameras = lince_scene::Cameras {
        dim: lince_scene::Dim::Spatial,
        ..Default::default()
    };
    cameras.spatial.pos = lince_scene::WorldPos::from_units(p.position);
    cameras.spatial.orient = p.rotation;
    cameras.spatial.fov_y = p.fov;
    cameras.flat.centre = lince_scene::WorldPos::from_units([p.position[0], p.position[1], 0.]);
    cameras
}

pub(super) fn apply(s: &Space, v: &mut View, p: SurfacePose) {
    let [r, d, b] = Quat::from_array(p.rotation)
        .normalize()
        .to_basis()
        .map(|v| axes(v.as_dvec3()));
    let q = Q::from_basis(r, -d, b);
    let (loc, q) = if let Some(g) = ground::Ground::at(s, v) {
        let site = g.frame.compose(&g.body.site(coordinates(s, p.position)));
        (site.trans, site.rot * q)
    } else {
        (axes(V::from_array(p.position)) / units(s, v), q)
    };
    v.travel = match p.travel {
        SpatialTravel::Walk => Travel::Walk,
        SpatialTravel::Fly => Travel::Fly,
        SpatialTravel::Orbit => Travel::Orbit,
    };
    v.fov = f64::from(p.fov).to_degrees();
    if v.travel == Travel::Orbit && ground::Ground::at(s, v).is_some() {
        v.distance = (p.position[2].abs() / 100.).max(0.2);
    }
    navigation::set_rotation(v, q);
    v.offset = (loc - q.rotate(V::Z) * v.distance).to_array();
}

pub(super) type Context = (usize, f64, Option<usize>, Travel);

pub(super) fn context(v: &View) -> Context {
    (v.node, v.distance, v.selected, v.travel)
}

pub(super) fn decode(raw: &str, s: &Space) -> Option<Context> {
    let value: Context = serde_json::from_str(raw).ok()?;
    (value.0 < s.nodes.len()
        && value.1 > 0.
        && value.1.is_finite()
        && value.2.is_none_or(|i| i < s.nodes.len()))
    .then_some(value)
}

pub(super) fn restored(s: &mut Space, cam: lince_scene::SpatialCamera, saved: Option<Context>) {
    if cam == lince_scene::SpatialCamera::default() {
        return;
    }
    let Some(mut v) = s.camera.clone() else {
        return;
    };
    if let Some((node, distance, selected, mode)) = saved {
        v.node = node;
        v.distance = distance;
        v.selected = selected;
        v.travel = mode;
    }
    let matches = |candidate: &View| {
        if context(candidate) != context(&v) {
            return false;
        }
        let p = pose(s, candidate, 1.);
        (V::from_array(p.position) - V::from_array(cam.pos.to_units())).length() < 0.0001
            && p.rotation
                .iter()
                .zip(cam.orient)
                .all(|(a, b)| (a - b).abs() < 1e-6)
            && (p.fov - cam.fov_y).abs() < 1e-6
    };
    if let Some(original) = s
        .camera
        .iter()
        .chain(s.destinations.iter().map(|d| &d.view))
        .find(|v| matches(v))
    {
        s.camera = Some(original.clone());
        return;
    }
    let mut p = pose(s, &v, 1.);
    p.position = cam.pos.to_units();
    p.rotation = cam.orient;
    p.fov = cam.fov_y;
    apply(s, &mut v, p);
    if let Some((_, distance, _, _)) = saved {
        let position = eye(&v);
        v.distance = distance;
        v.offset = (position - rotation(&v).rotate(V::Z) * distance).to_array();
    }
    s.camera = Some(v);
}

impl Surface {
    pub(super) fn update_view(
        self: &Rc<Self>,
        w: &mut World,
        p: Option<SurfacePose>,
        centre: [f64; 2],
        zoom: f64,
    ) {
        let before = self.camera.borrow().clone();
        let mut next = before.clone();
        if let Some(p) = p {
            if self.flat.get() {
                return;
            }
            if self.speed.replace(p.speed) != p.speed {
                self.save_choices(w);
            }
            apply(&self.data.borrow(), &mut next, p);
        } else {
            if !self.flat.get() {
                return;
            }
            let size = w.item_size(self.item);
            let mut p = pose(&self.data.borrow(), &next, 1.);
            let [a, b, _] = coordinates(&self.data.borrow(), [centre[0], centre[1], 0.]);
            p.position = [
                centre[0],
                centre[1],
                self.height(a, b) * 100.
                    + f64::from(size[1])
                        / (2. * zoom.max(1e-9) * (next.fov.to_radians() * 0.5).tan()),
            ];
            p.travel = SpatialTravel::Orbit;
            p.rotation = [0., 0., 0., 1.];
            apply(&self.data.borrow(), &mut next, p);
        }
        self.interrupt();
        if !self.editing.get() && self.blocked(w, &before, &next) {
            self.seek.set(true);
        } else {
            let mode_changed = before.travel != next.travel;
            *self.camera.borrow_mut() = next;
            if mode_changed {
                self.remember();
            }
            if !self.editing.get() && !self.flat.get() {
                self.crossing(w, &before)
            }
        }
        self.refresh(w);
    }

    pub(super) fn observer(&self, pose: SurfacePose) -> View {
        let mut view = self.camera.borrow().clone();
        apply(&self.data.borrow(), &mut view, pose);
        view
    }

    pub(super) fn submit(
        &self,
        w: &mut World,
        view: Arc<ScaleView>,
        camera: &View,
        observer: Option<lince_wire::scale::SurfaceObserver>,
    ) {
        let s = self.data.borrow();
        let v = camera;
        let p = observer.map_or_else(|| pose(&s, v, self.speed.get()), |o| o.pose);
        let mut samples = Vec::new();
        let height = ground::Ground::at(&s, v).map_or(0., |g| {
            self.earth
                .borrow()
                .height(&s, &self.terrain.borrow(), g.at[0], g.at[1])
        });
        let pitch = ((p.position[2] - 100. * height).abs() / 6.).clamp(50., 500000.);
        if ground::Ground::at(&s, v).is_some()
            && (observer.is_some() || !self.moving.get())
            && !(s.diorama(v.node) && v.distance < 2000.)
        {
            samples.reserve(1089);
            let map = self.earth.borrow();
            let terrain = self.terrain.borrow();
            for y in -16..=16 {
                for x in -16..=16 {
                    let [a, b, _] = coordinates(
                        &s,
                        [
                            p.position[0] + x as f64 * pitch,
                            p.position[1] + y as f64 * pitch,
                            0.,
                        ],
                    );
                    samples.push((100. * map.height(&s, &terrain, a, b)) as f32);
                }
            }
        }
        let revision = self.revision.get().wrapping_add(1);
        self.revision.set(revision);
        w.workspace_surface(
            self.stage,
            Some(Arc::new(WorkspaceSurface {
                view,
                pose: p,
                alignment: self.alignment.get(),
                observer: observer.map(|o| o.view),
                seek: observer.is_none() && (self.seek.replace(false) || self.moving.get()),
                revision,
                pitch,
                volumes: if samples.is_empty() {
                    Arc::default()
                } else {
                    self.earth
                        .borrow()
                        .volumes(&s, &self.terrain.borrow())
                        .into()
                },
                samples: samples.into(),
                sensitivity: self.sensitivity.get() as f32,
            })),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn standard_scene_camera_restores_all_reference_frames() {
        let source = super::super::tests::sample();
        for target in &source.destinations {
            let mut start = source.clone();
            start.camera = Some(target.view.clone());
            let cam = cameras(&start).spatial;
            let mut reopened = source.clone();
            let saved = context(&target.view);
            let encoded = serde_json::to_string(&saved).unwrap();
            restored(&mut reopened, cam, decode(&encoded, &source));
            assert_eq!(
                reopened.camera.as_ref(),
                Some(&target.view),
                "{}",
                target.name
            );
        }
        assert!(decode("[999999,1,null,\"orbit\"]", &source).is_none());
    }

    #[test]
    fn stage_and_geographic_camera_round_trip() {
        let s = super::super::tests::sample();
        let mut v = s.camera.clone().unwrap();
        let old = eye(&v);
        let q = rotation(&v);
        let p = pose(&s, &v, 1.);
        assert!((p.position[2] - 168.).abs() < 0.2);
        apply(&s, &mut v, p);
        assert!((old - eye(&v)).length() < 1e-5);
        assert!((q.rotate(V::Z) - rotation(&v).rotate(V::Z)).length() < 1e-5);
    }
}
