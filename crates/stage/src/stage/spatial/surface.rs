use super::{Host, Stage, UiEvent, memory, scale};
use lince_wire::scale::{SurfacePose, WorkspaceSurface};
use lince_world::{
    camera::Camera,
    math::{DVec3 as V, Quat},
};
use std::sync::Arc;

pub(super) fn height(field: &WorkspaceSurface, p: V) -> f64 {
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

pub(super) fn intersect(field: &WorkspaceSurface, pos: V, dir: V) -> Option<V> {
    if field.samples.is_empty() {
        return None;
    }
    let mut start = 0.;
    let mut end = 0.1;
    for _ in 0..96 {
        let p = pos + dir * end;
        let delta = p.z - height(field, p);
        if delta <= 0. {
            for _ in 0..32 {
                let middle = (start + end) * 0.5;
                let p = pos + dir * middle;
                if p.z > height(field, p) {
                    start = middle
                } else {
                    end = middle
                }
            }
            return Some(pos + dir * end);
        }
        if end > 6.4e9 {
            break;
        }
        start = end;
        end += (delta * 0.45).max(0.1).max(end * 0.25);
    }
    None
}

impl<H: Host> Stage<H> {
    pub fn has_workspace_surface(&self, workspace: u8) -> bool {
        self.shell
            .workspaces
            .get(workspace as usize)
            .and_then(|ws| ws.spatial)
            .is_some_and(|s| self.spatial.scale.floors.contains_key(&s.world))
    }

    pub fn surface_hit(&self, view: u32, pixel: Option<[f64; 2]>) -> Option<[f64; 3]> {
        let sv = self.spatial.view(view)?;
        let field = self.spatial.scale.floors.get(&sv.world)?;
        let cam = sv.camera;
        let dir = pixel.map_or_else(
            || cam.forward(),
            |at| super::pick::ray(&cam, self.shell.views[view as usize].target, at).1,
        );
        intersect(field, cam.pos, dir.as_dvec3()).map(V::to_array)
    }

    pub(crate) fn set_workspace_surface(
        &mut self,
        workspace: u8,
        surface: Option<Arc<WorkspaceSurface>>,
    ) {
        let Some(entry) = self
            .shell
            .workspaces
            .get(workspace as usize)
            .and_then(|w| w.spatial)
        else {
            return;
        };
        let views = self.canvases_of(workspace);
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
            {
                return;
            }
            let seek = frame.seek;
            let first = self
                .spatial
                .scale
                .floors
                .insert(entry.world, frame)
                .is_none();
            self.gfx.want_world_pipelines();
            let layers = &mut self.spatial.scale;
            if layers.gpu.is_none()
                && layers.wait.is_none()
                && matches!(self.gfx, crate::stage::gfx::Gfx::Vulkan(_))
            {
                let memory = &mut self.spatial.memory;
                memory.want_ring();
                layers.wait =
                    Some(memory.ask(memory::Job::World(scale::CAP), crate::time::now_ns()));
                if !memory::worker_on() {
                    self.make_queued_now()
                }
            }
            for &v in &views {
                let Some(sv) = self.spatial.view(v) else {
                    continue;
                };
                if seek || first {
                    let camera = Camera {
                        pos: V::from_array(p.position),
                        orient: Quat::from_array(p.rotation).normalize(),
                        fov_y: p.fov,
                        ..sv.camera
                    };
                    self.set_spatial_camera(v, camera);
                    self.spatial_travel(v, p.travel, p.speed);
                    self.spatial.scale.reported.insert(v, p);
                }
            }
        } else {
            self.spatial.scale.floors.remove(&entry.world);
        }
        for vi in views {
            if let Some(sv) = self.spatial.view_mut(vi) {
                sv.layer_shows = None;
                sv.over_shows = None;
                sv.ctl.settle = true;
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
        let (travel, speed) = sv.ctl.travel.unwrap_or((base.pose.travel, base.pose.speed));
        let pose = SurfacePose {
            position: sv.camera.pos.to_array(),
            rotation: sv.camera.orient.to_array(),
            fov: sv.camera.fov_y,
            travel,
            speed,
        };
        let previous = self.spatial.scale.reported.insert(view, pose);
        if previous != Some(pose)
            && (pose.position != base.pose.position
                || pose
                    .rotation
                    .iter()
                    .zip(base.pose.rotation)
                    .any(|(a, b)| (a - b).abs() > 1e-5)
                || pose.travel != base.pose.travel
                || pose.speed != base.pose.speed)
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
            seek: false,
            revision: 1,
            pitch: 50.,
            samples: Arc::from([0., 10., 20., 0., 10., 20., 0., 10., 20.]),
            sensitivity: 1.,
        };
        for x in [0., -355234040.] {
            f.pose.position[0] = x;
            let eye = V::new(x + 25., 0., 178.);
            let hit = intersect(&f, eye, -V::Z).unwrap();
            assert!((hit.z - 15.).abs() < 1e-5);
            assert!((height(&f, hit) - hit.z).abs() < 1e-5);
            assert!(intersect(&f, eye, V::Z).is_none());
        }
    }
}
