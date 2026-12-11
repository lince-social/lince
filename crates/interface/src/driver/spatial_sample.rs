//! Small metric scenes in Laboratory. All geometry is shared across snapshots.
use lince_wire::scale::{ScaleInstance, ScaleMesh, ScaleView};
use lince_world::{
    camera::Camera,
    math::{DVec3, Quat, Vec3},
    mesh::{unit_box, vertex},
    world::Pose,
};
use std::sync::{Arc, OnceLock};

pub(super) fn cube() -> Arc<ScaleMesh> {
    static CUBE: OnceLock<Arc<ScaleMesh>> = OnceLock::new();
    CUBE.get_or_init(|| {
        let m = unit_box();
        Arc::new(ScaleMesh {
            vertices: m.vertices.into(),
            indices: m.indices.into(),
        })
    })
    .clone()
}

/// A closed shade with separate rim and cap normals. Same bounds at either detail.
pub(super) fn shade(coarse: bool) -> Arc<ScaleMesh> {
    static SHADES: [OnceLock<Arc<ScaleMesh>>; 2] = [OnceLock::new(), OnceLock::new()];
    SHADES[usize::from(coarse)]
        .get_or_init(|| {
            let n = if coarse { 6u32 } else { 48 };
            let mut v = Vec::new();
            let mut ix = Vec::new();
            let point = |p, normal| vertex(p, normal, [0.; 2], [1.; 4]);
            v.push(point(-Vec3::Z * 0.5, -Vec3::Z));
            v.push(point(Vec3::Z * 0.5, Vec3::Z));
            for i in 0..n {
                let (s, c) = (i as f32 * std::f32::consts::TAU / n as f32).sin_cos();
                let normal = Vec3::new(c, s, 0.25).normalize_or_zero();
                let bottom = Vec3::new(c * 0.5, s * 0.5, -0.5);
                let top = Vec3::new(c * 0.25, s * 0.25, 0.5);
                v.extend([
                    point(bottom, normal),
                    point(top, normal),
                    point(bottom, -Vec3::Z),
                    point(top, Vec3::Z),
                ]);
                let a = 2 + 4 * i;
                let b = 2 + 4 * ((i + 1) % n);
                ix.extend([
                    a,
                    b,
                    b + 1,
                    a,
                    b + 1,
                    a + 1,
                    0,
                    b + 2,
                    a + 2,
                    1,
                    a + 3,
                    b + 3,
                ]);
            }
            Arc::new(ScaleMesh {
                vertices: v.into(),
                indices: ix.into(),
            })
        })
        .clone()
}

#[derive(Default)]
pub(crate) struct Scene(Vec<ScaleInstance>);
impl Scene {
    pub fn add(&mut self, mesh: Arc<ScaleMesh>, at: [f64; 3], size: [f32; 3], tint: u32) {
        self.place(
            mesh,
            Pose {
                pos: DVec3::from_array(at),
                scale: Vec3::from_array(size),
                rot: Quat::IDENTITY,
            },
            tint,
        )
    }

    pub(super) fn place(&mut self, mesh: Arc<ScaleMesh>, pose: Pose, tint: u32) {
        let (model, cell) = pose.model();
        self.0.push(ScaleInstance {
            frame: 1,
            index: self.0.len() as u32,
            cell,
            model,
            tint,
            mesh,
        });
    }

    /// A narrow solid segment keeps its width in metres as the camera moves.
    pub fn line(&mut self, a: [f64; 3], b: [f64; 3], width: f32, tint: u32) {
        let (a, b) = (DVec3::from_array(a), DVec3::from_array(b));
        let delta = (b - a).as_vec3();
        let x = delta.normalize_or_zero();
        let y = Vec3::Z.cross(x).normalize_or_zero();
        if y.length_squared() == 0. {
            return;
        }
        self.place(
            cube(),
            Pose {
                pos: (a + b) * 0.5,
                scale: Vec3::new(delta.length(), width, width),
                rot: Quat::from_basis(x, y, x.cross(y)),
            },
            tint,
        );
    }

    pub fn view(
        mut self,
        size: [u32; 2],
        eye: [f64; 3],
        aim: [f64; 3],
        fov: f32,
    ) -> Arc<ScaleView> {
        let pos = DVec3::from_array(eye);
        let d = (DVec3::from_array(aim) - pos).normalize_or_zero().as_vec3();
        let camera = Camera::from_yaw_pitch(
            pos,
            d.x.atan2(-d.y),
            d.z.asin(),
            fov,
            0.02,
            size[0] as f32 / size[1] as f32,
        );
        let (cell, off) = camera.split();
        let depth = |i: &ScaleInstance| {
            let p = Vec3::from_array(std::array::from_fn(|k| {
                (i.cell[k] - cell[k]) as f32 * 64. + i.model[k * 4 + 3] - off[k]
            }));
            p.dot(d)
        };
        self.0.sort_by(|a, b| depth(b).total_cmp(&depth(a)));
        Arc::new(ScaleView {
            atoms: None,
            tiles: Default::default(),
            root: 1,
            metres_per_unit: 1.,
            cell,
            off,
            projection: camera.rel_to_clip(),
            near: camera.near,
            size,
            instances: self.0.into(),
        })
    }
}
