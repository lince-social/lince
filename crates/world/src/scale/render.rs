//! Prepare a live World layer without ever flattening the frame tree to world metres.
//! Uniform meshes are shared across views. Ellipsoid vertices are residuals from
//! their own patch centre, computed in double precision before the final cast.

use super::frame::{ElementKey, Frames, Shape};
use super::view::{GRID, Lens, Picture, patch_parts, surface};
use crate::math::{DVec3, Quat, Vec3};
use crate::mesh::{unit_box, vertex};
use crate::world::Pose;
use lince_wire::scale::{ScaleInstance, ScaleMesh, ScaleView};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

fn grid_indices(n: u32, faces: u32) -> Arc<[u32]> {
    let mut indices = Vec::with_capacity((6 * n * n * faces) as usize);
    for face in 0..faces {
        for y in 0..n {
            for x in 0..n {
                let a = (face * (n + 1) + y) * (n + 1) + x;
                let b = a + n + 1;
                indices.extend_from_slice(&[a, a + 1, b + 1, a, b + 1, b]);
            }
        }
    }
    indices.into()
}

fn sphere() -> Arc<ScaleMesh> {
    static MESH: OnceLock<Arc<ScaleMesh>> = OnceLock::new();
    MESH.get_or_init(|| {
        const N: u32 = 32;
        let mut vertices = Vec::new();
        for face in 0..6 {
            for y in 0..=N {
                for x in 0..=N {
                    let p = surface(
                        DVec3::splat(1.),
                        face,
                        2. * x as f64 / N as f64 - 1.,
                        2. * y as f64 / N as f64 - 1.,
                    )
                    .as_vec3();
                    vertices.push(vertex(p, p, [0.; 2], [1.; 4]));
                }
            }
        }
        Arc::new(ScaleMesh {
            vertices: vertices.into(),
            indices: grid_indices(N, 6),
        })
    })
    .clone()
}

fn cube() -> Arc<ScaleMesh> {
    static MESH: OnceLock<Arc<ScaleMesh>> = OnceLock::new();
    MESH.get_or_init(|| {
        let m = unit_box();
        Arc::new(ScaleMesh {
            vertices: m.vertices.into(),
            indices: m.indices.into(),
        })
    })
    .clone()
}

fn patch(radii: DVec3, code: u64) -> Arc<ScaleMesh> {
    static INDICES: OnceLock<Arc<[u32]>> = OnceLock::new();
    let (face, level, i, j) = patch_parts(code);
    let step = 2. / (1u64 << level) as f64;
    let at = |x: f64, y: f64| {
        surface(
            radii,
            face as usize,
            -1. + step * (i as f64 + x),
            -1. + step * (j as f64 + y),
        )
    };
    let centre = at(0.5, 0.5);
    let sq = radii.mul_elem(radii);
    let inv = DVec3::new(1. / sq.x, 1. / sq.y, 1. / sq.z);
    let mut vertices = Vec::with_capacity(((GRID + 1) * (GRID + 1)) as usize);
    for y in 0..=GRID {
        for x in 0..=GRID {
            let p = at(x as f64 / GRID as f64, y as f64 / GRID as f64);
            let normal = p.mul_elem(inv).normalize_or_zero().as_vec3();
            vertices.push(vertex((p - centre).as_vec3(), normal, [0.; 2], [1.; 4]));
        }
    }
    Arc::new(ScaleMesh {
        vertices: vertices.into(),
        indices: INDICES.get_or_init(|| grid_indices(GRID, 1)).clone(),
    })
}

/// Retain only patches visible on the previous frame of this camera.
#[derive(Default)]
pub struct Layer {
    patches: HashMap<(u64, [u64; 3]), Arc<ScaleMesh>>,
}

impl Layer {
    pub fn snapshot(
        &mut self,
        picture: &Picture,
        frames: &Frames,
        lens: Lens,
        selected: impl Fn(ElementKey) -> bool,
    ) -> Arc<ScaleView> {
        let mut next = HashMap::new();
        let instances = picture
            .drawn
            .iter()
            .filter_map(|d| {
                let (_, e) = frames.element(d.element)?;
                let (mesh, dims, tint) = match e.shape {
                    Shape::Ball { radius } => (sphere(), Vec3::splat(radius as f32), 0xffedb663),
                    Shape::Box { half } => (cube(), half.as_vec3() * 2., 0xffc7c1ab),
                    Shape::Ellipsoid { radii } => {
                        let key = (d.patch, radii.to_array().map(f64::to_bits));
                        let mesh = self
                            .patches
                            .remove(&key)
                            .unwrap_or_else(|| patch(radii, d.patch));
                        next.insert(key, mesh.clone());
                        (mesh, Vec3::splat(1.), 0xff8f9868)
                    }
                };
                let (mut model, _) = Pose {
                    pos: DVec3::ZERO,
                    rot: Quat::from_array(d.rot),
                    scale: dims * d.scale,
                }
                .model();
                for (row, off) in model.chunks_exact_mut(4).zip(d.off) {
                    row[3] = off;
                }
                Some(ScaleInstance {
                    frame: d.element.frame.0,
                    index: d.element.index,
                    cell: d.cell,
                    model,
                    tint: if selected(d.element) {
                        0xff429eff
                    } else {
                        tint
                    },
                    mesh,
                })
            })
            .collect();
        self.patches = next;
        let camera = &picture.camera;
        Arc::new(ScaleView {
            atoms: None,
            tiles: Default::default(),
            root: picture.unit.frame.0,
            metres_per_unit: picture.unit.metres,
            cell: picture.view.0,
            off: picture.view.1,
            projection: picture
                .ortho
                .as_ref()
                .map_or_else(|| camera.rel_to_clip(), |o| o.rel_to_clip()),
            near: picture.ortho.as_ref().map_or(camera.near, |o| o.depth[0]),
            size: [
                (lens.height_px * lens.aspect).round() as u32,
                lens.height_px.round() as u32,
            ],
            instances,
        })
    }
}
