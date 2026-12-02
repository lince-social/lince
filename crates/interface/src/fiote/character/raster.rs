//! Orthographic projection and depth-tested triangles for the small, transparent media frame.
use super::model::{Model, Role, color};
use glam::{Mat4, Vec2, Vec3, Vec4};
use lince_fiote_castle::character::Palette;

#[derive(Clone, Copy, Default)]
struct Projected {
    screen: Vec3,
    uv: Vec2,
    light: f32,
}

#[derive(Default)]
pub(super) struct Raster {
    pub pixels: Vec<u8>,
    depth: Vec<f32>,
    points: Vec<Projected>,
}
impl Raster {
    pub fn paint(
        &mut self,
        model: &Model,
        skin: &[Mat4],
        motion: &[f32],
        palette: Palette,
        edge: u32,
    ) {
        let side = edge as usize;
        self.pixels.resize(side * side * 4, 0);
        self.pixels.fill(0);
        self.depth.resize(side * side, 0.);
        self.depth.fill(f32::NEG_INFINITY);
        let camera = Mat4::look_at_rh(Vec3::new(0., 1.35, 5.), Vec3::new(0., 1.05, 0.), Vec3::Y);
        let scale = edge as f32 / 2.45;
        let key = Vec3::new(-3., 4., 4.).normalize();
        let fill = Vec3::new(3., 2., 3.).normalize();
        let (fur, light, accent) = (
            color(palette.fur),
            color(palette.light),
            color(palette.accent),
        );
        for part in &model.parts {
            let (tint, emission) = match part.role {
                Role::Fur => (fur, Vec3::ZERO),
                Role::Light => (light.lerp(fur, 0.12), Vec3::ZERO),
                Role::Detail => (light.lerp(fur, 0.62), Vec3::ZERO),
                Role::Motion(j) => (
                    fur.lerp(accent, motion[j] * 0.22),
                    accent.truncate() * motion[j] * 0.10,
                ),
            };
            if tint.w == 0. {
                continue;
            }
            self.points.clear();
            self.points.extend(part.vertices.iter().map(|v| {
                let mut position = Vec3::ZERO;
                let mut normal = Vec3::ZERO;
                for (j, weight) in v.joints.into_iter().zip(v.weights) {
                    if weight > 0. {
                        let transform = skin[j as usize];
                        position += transform.transform_point3(v.position) * weight;
                        normal += transform.transform_vector3(v.normal) * weight;
                    }
                }
                let normal = normal.normalize_or_zero();
                let p = camera.transform_point3(position);
                Projected {
                    screen: Vec3::new(
                        edge as f32 * 0.5 + p.x * scale,
                        edge as f32 * 0.5 - p.y * scale,
                        p.z,
                    ),
                    uv: v.uv,
                    light: 0.47 + 0.44 * normal.dot(key).max(0.) + 0.27 * normal.dot(fill).max(0.),
                }
            }));
            for tri in part.indices.chunks_exact(3) {
                let [a, b, c] = [
                    self.points[tri[0] as usize],
                    self.points[tri[1] as usize],
                    self.points[tri[2] as usize],
                ];
                let origin = a.screen.truncate();
                let u = b.screen.truncate() - origin;
                let v = c.screen.truncate() - origin;
                let area = u.perp_dot(v);
                if area.abs() < 1e-6 || (!part.double_sided && area > 0.) {
                    continue;
                }
                let min = a.screen.min(b.screen).min(c.screen).floor().max(Vec3::ZERO);
                let max = a
                    .screen
                    .max(b.screen)
                    .max(c.screen)
                    .ceil()
                    .min(Vec3::splat(edge as f32));
                for y in min.y as usize..max.y.max(0.) as usize {
                    for x in min.x as usize..max.x.max(0.) as usize {
                        let d = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - origin;
                        let wb = d.perp_dot(v) / area;
                        let wc = u.perp_dot(d) / area;
                        let wa = 1. - wb - wc;
                        if wa < 0. || wb < 0. || wc < 0. {
                            continue;
                        }
                        let z = wa * a.screen.z + wb * b.screen.z + wc * c.screen.z;
                        let at = y * side + x;
                        if z <= self.depth[at] {
                            continue;
                        }
                        let tex = if part.textured {
                            let uv = a.uv * wa + b.uv * wb + c.uv * wc;
                            let tx = (uv.x.rem_euclid(1.) * model.texture.width() as f32) as u32;
                            let ty = (uv.y.rem_euclid(1.) * model.texture.height() as f32) as u32;
                            color(
                                model
                                    .texture
                                    .get_pixel(
                                        tx.min(model.texture.width() - 1),
                                        ty.min(model.texture.height() - 1),
                                    )
                                    .0,
                            )
                        } else {
                            Vec4::ONE
                        };
                        let base = tint * tex;
                        let alpha = base.w;
                        if alpha <= 0. {
                            continue;
                        }
                        let lit = (base.truncate() * (wa * a.light + wb * b.light + wc * c.light)
                            + emission)
                            .clamp(Vec3::ZERO, Vec3::ONE)
                            * alpha;
                        let px = &mut self.pixels[at * 4..at * 4 + 4];
                        for (channel, value) in px.iter_mut().zip(lit.extend(alpha).to_array()) {
                            *channel =
                                (value * 255. + (*channel as f32) * (1. - alpha)).round() as u8;
                        }
                        self.depth[at] = z;
                    }
                }
            }
        }
    }
}
