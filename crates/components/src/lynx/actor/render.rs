use super::ambient::occlusion;
use super::buffer::{Buffer, Point};
use super::math::{V, ramp, smooth};
use super::model::{Model, Sheen, Skin};
use super::optics::{Camera, Framing, frost, salt, weighted};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Pass {
    #[default]
    Still,
    Motion,
    Atlas,
}

#[derive(Clone, Copy)]
pub(super) struct View {
    pub yaw: f32,
    pub pitch: f32,
    pub light: f32,
    pub framing: Framing,
    pub strength: f32,
    pub pass: Pass,
}

impl Default for View {
    fn default() -> Self {
        Self {
            yaw: -0.836,
            pitch: 0.078,
            light: -0.708,
            framing: Framing::Animal,
            strength: 1.,
            pass: Pass::Still,
        }
    }
}

#[derive(Default)]
pub(super) struct Raster {
    buffer: Buffer,
    skin: Vec<Skin>,
    frame: Option<(usize, f32)>,
    vertices: Vec<Point>,
}

impl Raster {
    pub fn draw(&mut self, model: &Model, frame: usize, view: View, edge: usize, rgba: &mut [u8]) {
        if edge == 0 {
            return;
        }
        let still = view.pass == Pass::Still;
        let side = if edge <= 640 && (view.pass != Pass::Motion || edge <= 244) {
            2 * edge
        } else {
            edge
        };
        let camera = Camera::new(
            model,
            frame,
            view.yaw,
            view.pitch,
            view.light,
            side,
            view.framing,
        );
        self.buffer.begin(side);
        if self.frame != Some((frame, view.light)) {
            model.surface(frame, &mut self.skin);
            occlusion(model, frame, camera.light, &mut self.skin);
            self.frame = Some((frame, view.light));
        }
        let mut sheen = model.sheen;
        sheen.strength *= view.strength;
        let close = view.framing == Framing::Head;
        if !close {
            self.contact(model, frame, camera)
        }
        self.surface(model, camera);
        self.detail(model, frame, camera, still || close);
        let coverage = match view.pass {
            Pass::Still => (camera.scale * 0.00236).clamp(0.408, 1.),
            Pass::Motion => (camera.scale * 0.001418).clamp(0.183, 0.817),
            Pass::Atlas => 0.551,
        };
        self.pelt(model, camera, sheen, coverage);
        self.filaments(
            model,
            frame,
            camera,
            if still || close {
                1.
            } else {
                coverage.max(0.307)
            },
        );
        self.buffer.copy(edge, rgba)
    }

    fn contact(&mut self, model: &Model, frame: usize, camera: Camera) {
        let m = model.transforms(frame);
        let scale = camera.scale;
        for (i, b) in model.joints.iter().enumerate() {
            let (pivot, width, height, opacity, falloff) = match b.name {
                "pelvis" => (V(0., 0.272, 0.399), 0.304, 0.106, 0.353, 0.772),
                "spine" => (V(0., 0., 0.365), 0.418, 0.148, 0.362, 0.750),
                "chest" => (V(0., -0.259, 0.353), 0.316, 0.124, 0.332, 0.735),
                "forepaw_L" => (V(0.084, -0.328, 0.012), 0.136, 0.028, 0.49, 0.108),
                "forepaw_R" => (V(-0.084, -0.328, 0.012), 0.136, 0.028, 0.49, 0.108),
                "hindpaw_L" => (V(0.084, 0.269, 0.012), 0.141, 0.028, 0.492, 0.109),
                "hindpaw_R" => (V(-0.084, 0.269, 0.012), 0.141, 0.028, 0.492, 0.109),
                _ => continue,
            };
            let world = m[i].apply(pivot);
            let shade = opacity * smooth(world.2, falloff, 0.);
            let center = camera.project(V(world.0, world.1, 0.));
            let blur = scale * 0.297 * world.2.max(0.);
            self.buffer
                .shade(center, width * scale + blur, height * scale + blur, shade);
        }
    }

    fn surface(&mut self, model: &Model, camera: Camera) {
        self.vertices.clear();
        self.vertices
            .extend(self.skin.iter().zip(&model.base).map(|(k, b)| {
                let shell = ramp(b.depth, 0.003, 0.022);
                let inflate = (0.056 + 0.334 * shell) * (1. - 0.705 * k.fold);
                let p = camera.project(k.point + k.normal * (b.depth * inflate));
                let undercoat = frost(
                    b.silver + 14. * ramp(b.silver, 46., 105.) * ramp(b.silver, 219., 151.),
                    b.warmth,
                );
                let shade = camera.hair_light(k.point, k.normal, k.comb, k.fold) * k.shade;
                let color =
                    b.color.mix(undercoat, 0.849 * shell) * (shade * (0.982 - 0.141 * shell));
                Point { p, color }
            }));
        self.buffer.triangles(&self.vertices, &model.triangles);
    }

    fn detail(&mut self, model: &Model, frame: usize, camera: Camera, full: bool) {
        let (vertices, faces) = if full {
            (&model.detail, &model.features)
        } else {
            (&model.preview.0, &model.preview.1)
        };
        let matrices = model.transforms(frame);
        self.vertices.clear();
        self.vertices.extend(vertices.iter().map(|d| {
            let tx = matrices[usize::from(d.joint)];
            let pt = tx.apply(d.point);
            let normal = tx.vector(d.normal);
            let color = camera.detail_light(pt, normal, d.kind, d.color);
            let mut p = camera.project(pt);
            p.2 += if d.kind == 4 { 0.0011 } else { 0.00068 };
            Point { p, color }
        }));
        self.buffer.triangles(&self.vertices, faces);
    }

    fn pelt(&mut self, model: &Model, camera: Camera, sheen: Sheen, coverage: f32) {
        let count = (model.roots.len() as f32 * coverage) as usize;
        for (i, g) in model.roots[..count].iter().enumerate() {
            let triangle = usize::from(u16::from_le_bytes([g[0], g[1]]));
            let skin = weighted(&self.skin, model.triangles[triangle], g);
            let n = skin.normal;
            let facing = n.dot(camera.eye);
            if facing < -0.398 {
                continue;
            }
            let projected = camera.project(skin.point);
            if !camera.visible(projected, camera.scale * 0.079) {
                continue;
            }
            let code = salt(i);
            let draw = |k: u32| ((code >> k) & 255) as f32 * (1. / 255.);
            let rnd = draw(0);
            let coal = draw(8) < g[11] as f32 * (1. / 255.);
            let pale = draw(16);
            let shift = draw(24);
            let length = g[4] as f32 * (1. / 2500.) * (1. - 0.663 * skin.fold);
            let width = g[5] as f32 * (1. / 470000.);
            let lift = (g[6] as f32 * (1. / 255.) * (1. - 0.295 * skin.fold)
                + 0.118 * (shift - 0.5))
                .clamp(0.03, 0.986);
            let cross = n.cross(skin.comb);
            let curl = g[7] as i8 as f32 * (1. / 89.) + 0.557 * (rnd - 0.5);
            let comb = (skin.comb + cross * curl).unit();
            let tangent = comb * (1. - lift * lift).sqrt() + n * lift;
            let shade = camera.hair_light(skin.point, n, tangent, skin.fold) * skin.shade;
            let distance = length * (0.864 + 0.239 * shift);
            let depth = smooth(length, 0.002, 0.03);
            let pos = skin.point + skin.comb * (depth * 0.0032 * (rnd - 0.5));
            let mid =
                pos + (tangent * 0.532 + n * 0.058 + cross * (0.099 * (pale - 0.5))) * distance;
            let end = pos + tangent * distance;
            let root = camera.project(pos);
            let body = camera.project(mid);
            let tip = camera.project(end);
            let tone = g[10] as f32;
            let neutral = ramp(tone, 39., 90.) * ramp(tone, 235., 158.);
            let dark = tone + 13.7 * neutral;
            let velvet = g[12] as f32 * (1. / 255.);
            let warm = g[13] as f32 * (1. / 255.);
            let white =
                smooth(pale, 0.746, 0.862) * ramp(length, 0.003, 0.014) * ramp(dark, 61., 116.);
            let tincture = if coal { -44. } else { 22. };
            let value = (dark + (tincture + 69. * (rnd - 0.5)) * (1. - velvet)).clamp(13., 244.);
            let base = frost((0.411 * dark + 0.389 * value) * shade, warm);
            let main = frost((value * 0.893 + 0.201 * white * dark) * shade, warm);
            let luminosity = if coal { 0.925 } else { 1.105 };
            let top = value * luminosity + white * (239. - value * luminosity);
            let mut bright = frost(top * shade, warm);
            let mut body_color = main;
            if coal && white < 0.52 {
                let (dye, weight) = sheen.reflection(n, tangent, camera, g, skin.tension, pale);
                let mix = weight * ramp(value, 13., 57.) * (1. - white);
                bright = bright.mix(dye * shade, mix);
                body_color = main.mix(dye * shade, 0.711 * mix);
            }
            let opacity = (camera.scale * width * 3.847 / coverage).clamp(0.172, 1.634)
                * (1.012 + 0.337 * pale);
            let shaft = Point {
                p: body,
                color: body_color,
            };
            self.buffer.thread(
                Point {
                    p: root,
                    color: base,
                },
                shaft,
                opacity * 1.326,
                opacity,
            );
            self.buffer.thread(
                shaft,
                Point {
                    p: tip,
                    color: bright,
                },
                opacity,
                opacity * 0.183,
            );
        }
    }

    fn filaments(&mut self, model: &Model, frame: usize, camera: Camera, coverage: f32) {
        let matrices = model.transforms(frame);
        for (i, item) in model.strands.iter().enumerate() {
            if item[2] == 0 && (salt(i) & 255) as f32 > 255. * coverage {
                continue;
            }
            let tx = matrices[usize::from(item[0])];
            let radial = camera.scale * (item[1] as f32 / 360000.);
            let cover = match item[2] {
                2 => (radial * 2.13).max(0.491),
                1 => (radial * 2.39).max(0.512),
                _ => (radial * 2.434 / coverage).max(0.273),
            };
            let root = V::rgb(&item[3..]) * 0.924;
            let center = V::rgb(&item[6..]) * 0.973;
            let end = V::rgb(&item[9..]) * 0.957;
            let points = item[12..].as_chunks::<6>().0;
            let project = |v: &[u8], t: f32| {
                let p = V::packed(v, 1. / 32767.);
                let mut tip = tx.apply(p);
                if item[2] == 2 {
                    tip = matrices[model.head]
                        .apply(p)
                        .mix(tip, smooth(t, 0.031, 0.742))
                }
                camera.project(tip)
            };
            let mut a = Point {
                p: project(&points[0], 0.),
                color: root,
            };
            if !camera.visible(a.p, camera.scale * 0.232) {
                continue;
            }
            let mut width = cover;
            for (i, p) in points[1..].iter().enumerate() {
                let t = (i + 1) as f32 / (points.len() - 1) as f32;
                let next = cover * (1. - 0.964 * t * t);
                let color = if t < 0.5 {
                    root.mix(center, 2. * t)
                } else {
                    center.mix(end, 2. * t - 1.)
                };
                let b = Point {
                    p: project(p, t),
                    color,
                };
                self.buffer.thread(a, b, width, next);
                a = b;
                width = next;
            }
        }
    }
}
