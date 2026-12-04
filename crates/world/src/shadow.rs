//! Shadow maps of the ≤ 2 shadowed lights (`02e` §11.1–11.2, C9.2 `SHADOW(i)`).
//!
//! Per shadowed light: the light's camera, the uniform of its depth-only pass, the matrix with
//! which the opaque pass looks a fragment up in the map, and the frustum for culling its casters.
//! Directional lights get an orthographic map fitted to the part of the view within
//! [`ShadowSettings::distance`], sized by a sphere so its scale does not change as the camera
//! turns, and snapped to whole texels so it does not shimmer as the camera moves. Spot lights get
//! a perspective map over their cone; shadowed point lights over a downward cone
//! (DECISIONS.md W-13).

use crate::camera::{Camera, OrthoCamera};
use crate::coords::split3;
use crate::cull::{Detail, ListView};
use crate::gpu::{MAX_SHADOWS, ShadowGpu, ShadowViewGpu};
use crate::math::{DVec3, Mat4, Quat, Vec3};
use crate::world::{Light, LightKind, POINT_SHADOW_CONE, World};

/// Shadow parameters of a view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowSettings {
    /// How far from the camera directional shadows reach, units.
    pub distance: f32,
    /// How far behind the fitted region (toward the light) casters are still drawn, units.
    pub caster_reach: f32,
}

impl Default for ShadowSettings {
    fn default() -> ShadowSettings {
        ShadowSettings {
            distance: 4000.0,
            caster_reach: 20_000.0,
        }
    }
}

/// One shadow map to render this frame.
#[derive(Clone, Debug)]
pub struct ShadowPlan {
    /// Light slot.
    pub light: usize,
    /// Layer of the shadow map array.
    pub layer: u32,
    /// Map size, pixels.
    pub size: u32,
    /// Uniform of the depth-only pass.
    pub view: ShadowViewGpu,
    /// What the opaque pass reads (`WorldViewGpu::shadows[layer]`).
    pub receiver: ShadowGpu,
    /// For `cull(.., Purpose::Shadow, ..)`.
    pub list: ListView,
    /// Half the side of a directional light's map, units (0 for a perspective map): how far its
    /// region's centre may move before the map no longer covers the view.
    pub radius: f32,
}

enum LightCam {
    Ortho(OrthoCamera),
    Persp(Camera),
}

fn basis_looking(dir: Vec3) -> Quat {
    let back = (-dir).normalize_or_zero();
    let reference = if back.z.abs() > 0.99 {
        Vec3::Y
    } else {
        Vec3::Z
    };
    let right = reference.cross(back).normalize_or_zero();
    let down = back.cross(right);
    Quat::from_basis(right, down, back)
}

fn translate_then(p: &Mat4, v: DVec3) -> Mat4 {
    let col3 = [0, 1, 2, 3].map(|r| {
        p[0][r] as f64 * v.x + p[1][r] as f64 * v.y + p[2][r] as f64 * v.z + p[3][r] as f64
    });
    [
        p[0],
        p[1],
        p[2],
        [
            col3[0] as f32,
            col3[1] as f32,
            col3[2] as f32,
            col3[3] as f32,
        ],
    ]
}

/// Plans the shadow maps of the frame: the first [`MAX_SHADOWS`] enabled lights that have a
/// shadow size.
pub fn plan(world: &World, cam: &Camera, settings: &ShadowSettings) -> Vec<ShadowPlan> {
    let mut out = Vec::new();
    for (i, light) in world.lights().iter().enumerate() {
        let Some(light) = light else { continue };
        let Some(size) = light.shadow else { continue };
        if !light.enabled || out.len() >= MAX_SHADOWS {
            continue;
        }
        let layer = out.len() as u32;
        out.push(plan_one(
            i,
            layer,
            size.clamp(64, 4096),
            light,
            cam,
            settings,
        ));
    }
    out
}

fn plan_one(
    index: usize,
    layer: u32,
    size: u32,
    light: &Light,
    cam: &Camera,
    settings: &ShadowSettings,
) -> ShadowPlan {
    let lc = match light.kind {
        LightKind::Directional => {
            let ty = (cam.fov_y * 0.5).tan();
            let tx = ty * cam.aspect;
            let d = settings.distance;
            let corner = (d * d * (1.0 + tx * tx + ty * ty)).sqrt();
            let radius = 0.5 * corner.max(d) + 1.0;
            let centre_world = cam.pos + (cam.forward() * (0.5 * d)).as_dvec3();
            let orient = basis_looking(light.dir);
            let texel = (2.0 * radius / size as f32) as f64;
            let r = orient.rotate(Vec3::X).as_dvec3();
            let dn = orient.rotate(Vec3::Y).as_dvec3();
            let cx = (centre_world.dot(r) / texel).round() * texel;
            let cy = (centre_world.dot(dn) / texel).round() * texel;
            let along = orient.rotate(Vec3::Z).as_dvec3();
            let cz = centre_world.dot(along);
            let centre = r * cx + dn * cy + along * cz;
            LightCam::Ortho(OrthoCamera {
                centre,
                orient,
                half: [radius, radius],
                depth: [
                    -(radius + settings.caster_reach),
                    radius + settings.caster_reach,
                ],
            })
        }
        LightKind::Spot { outer, .. } => LightCam::Persp(Camera {
            pos: light.pos,
            orient: basis_looking(light.dir),
            fov_y: (2.0 * outer).clamp(0.1, 3.0),
            near: 1.0,
            aspect: 1.0,
        }),
        LightKind::Point => LightCam::Persp(Camera {
            pos: light.pos,
            orient: basis_looking(-Vec3::Z),
            fov_y: 2.0 * POINT_SHADOW_CONE,
            near: 1.0,
            aspect: 1.0,
        }),
    };
    let (origin, p, frustum, detail, texel_world, bias) = match &lc {
        LightCam::Ortho(o) => {
            let texel = 2.0 * o.half[0] / size as f32;
            (
                o.centre,
                o.rel_to_clip(),
                o.frustum(),
                Detail::orthographic(size as f32 / (2.0 * o.half[0])),
                texel,
                0.5 * texel / (o.depth[1] - o.depth[0]),
            )
        }
        LightCam::Persp(c) => {
            let typical = (light.range * 0.5).max(50.0);
            let texel = 2.0 * typical * (c.fov_y * 0.5).tan() / size as f32;
            (
                c.pos,
                c.rel_to_clip(),
                c.frustum(),
                Detail::perspective(c, size as f32),
                texel,
                1.0e-5,
            )
        }
    };
    let (cell, off) = split3(origin);
    ShadowPlan {
        light: index,
        layer,
        size,
        view: ShadowViewGpu {
            cell,
            flags: 0,
            off,
            _pad: 0.0,
            rel_to_clip: p,
        },
        receiver: ShadowGpu {
            rel_to_clip: translate_then(&p, cam.pos - origin),
            texel: 1.0 / size as f32,
            bias,
            normal_offset: 1.5 * texel_world,
            layer,
        },
        list: ListView {
            frustum,
            origin,
            detail,
        },
        radius: match &lc {
            LightCam::Ortho(o) => o.half[0],
            LightCam::Persp(_) => 0.0,
        },
    }
}

impl ShadowPlan {
    /// What the opaque pass reads for a camera at `cam_pos`: a map drawn for an earlier frame (the
    /// camera has moved since) is still looked up where it was drawn.
    pub fn receiver_at(&self, cam_pos: DVec3) -> ShadowGpu {
        ShadowGpu {
            rel_to_clip: translate_then(&self.view.rel_to_clip, cam_pos - self.list.origin),
            ..self.receiver
        }
    }
}

/// Fills the view parameters' shadow fields from the plans.
pub fn apply(plans: &[ShadowPlan], view: &mut crate::world::ViewParams) {
    view.shadow_layers = [None; MAX_SHADOWS];
    for p in plans.iter().take(MAX_SHADOWS) {
        view.shadow_layers[p.layer as usize] = Some(p.light);
        view.shadows[p.layer as usize] = p.receiver;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::mat4_mul_vec4;

    /// The receiver matrix applied to a camera-relative point equals the pass's matrix applied to
    /// the same point relative to the light's origin: the map is looked up where it was drawn.
    #[test]
    fn receiver_and_pass_agree() {
        let mut w = World::new();
        let mut sun = Light::directional(Vec3::new(0.3, 0.2, -1.0), [1.0; 3], 2000.0);
        sun.shadow = Some(1024);
        let mut lamp = Light::point(
            DVec3::new(100_000.0, 50_000.0, 400.0),
            [1.0; 3],
            8000.0,
            1500.0,
        );
        lamp.shadow = Some(1024);
        w.set_light(0, Some(sun));
        w.set_light(3, Some(lamp));
        let cam = Camera::from_yaw_pitch(
            DVec3::new(100_050.0, 50_200.0, 180.0),
            0.3,
            -0.3,
            1.0,
            0.5,
            1.6,
        );
        let plans = plan(&w, &cam, &ShadowSettings::default());
        assert_eq!(plans.len(), 2);
        assert_eq!((plans[0].light, plans[1].light), (0, 3));
        for p in &plans {
            for q in [
                DVec3::new(100_000.0, 50_000.0, 0.0),
                DVec3::new(100_120.0, 49_950.0, 35.0),
            ] {
                let rel_cam = (q - cam.pos).as_vec3();
                let rel_light = (q - p.list.origin).as_vec3();
                let a = mat4_mul_vec4(
                    &p.receiver.rel_to_clip,
                    [rel_cam.x, rel_cam.y, rel_cam.z, 1.0],
                );
                let b = mat4_mul_vec4(
                    &p.view.rel_to_clip,
                    [rel_light.x, rel_light.y, rel_light.z, 1.0],
                );
                for k in 0..4 {
                    assert!(
                        (a[k] - b[k]).abs() < 1e-3 * b[k].abs().max(1.0),
                        "{a:?} vs {b:?}"
                    );
                }
                assert!(
                    a[3] > 0.0 && (a[0] / a[3]).abs() < 1.0 && (a[1] / a[3]).abs() < 1.0,
                    "{a:?}"
                );
            }
        }
    }

    /// A map drawn for one camera, read by a camera that moved on: the receiver for the new camera
    /// maps a world point to the same place in the map as the old receiver did from the old camera.
    #[test]
    fn an_older_map_is_read_where_it_was_drawn() {
        let mut w = World::new();
        let mut sun = Light::directional(Vec3::new(0.3, 0.2, -1.0), [1.0; 3], 2000.0);
        sun.shadow = Some(1024);
        w.set_light(0, Some(sun));
        let cam = Camera::from_yaw_pitch(
            DVec3::new(5_000.0, -3_000.0, 300.0),
            0.3,
            -0.3,
            1.0,
            0.5,
            1.6,
        );
        let p = &plan(&w, &cam, &ShadowSettings::default())[0];
        assert_eq!(p.receiver_at(cam.pos), p.receiver);
        let moved = DVec3::new(5_140.0, -2_910.0, 260.0);
        let q = DVec3::new(5_050.0, -2_950.0, 20.0);
        let (a, b) = ((q - cam.pos).as_vec3(), (q - moved).as_vec3());
        let old = mat4_mul_vec4(&p.receiver.rel_to_clip, [a.x, a.y, a.z, 1.0]);
        let new = mat4_mul_vec4(&p.receiver_at(moved).rel_to_clip, [b.x, b.y, b.z, 1.0]);
        for k in 0..4 {
            assert!(
                (old[k] - new[k]).abs() < 1e-3 * old[k].abs().max(1.0),
                "{old:?} vs {new:?}"
            );
        }
    }

    #[test]
    fn directional_map_is_stable_under_small_camera_moves() {
        let mut w = World::new();
        let mut sun = Light::directional(Vec3::new(0.5, 0.1, -1.0), [1.0; 3], 2000.0);
        sun.shadow = Some(1024);
        w.set_light(0, Some(sun));
        let cam = Camera::from_yaw_pitch(DVec3::new(10.0, 20.0, 150.0), 0.3, -0.3, 1.0, 0.5, 1.6);
        let a = &plan(&w, &cam, &ShadowSettings::default())[0];
        let mut moved = cam;
        moved.pos.x += 0.37;
        let b = &plan(&w, &moved, &ShadowSettings::default())[0];
        let q = DVec3::new(0.0, 0.0, 0.0);
        let proj = |p: &ShadowPlan| {
            let r = (q - p.list.origin).as_vec3();
            mat4_mul_vec4(&p.view.rel_to_clip, [r.x, r.y, r.z, 1.0])
        };
        let (pa, pb) = (proj(a), proj(b));
        let texels = (pa[0] - pb[0]) * 0.5 * a.size as f32;
        assert!((texels - texels.round()).abs() < 0.02, "{texels}");
    }
}
