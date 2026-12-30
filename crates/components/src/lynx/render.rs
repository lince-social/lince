use std::sync::OnceLock;

type Vec3 = [f32; 3];
type Matrix = [[f32; 4]; 3];

const GUARD: u8 = 0;
const DETAIL: u8 = 1;
const REFLECTIVE_GUARD: u8 = 2;

struct Sample {
    point: Vec3,
    normal: Vec3,
    strand: Vec3,
    color: Vec3,
    size: u8,
    joints: [u8; 4],
    weights: [f32; 4],
}

pub(super) struct Model {
    pub starts: [usize; 10],
    sheen: Sheen,
    pub fps: usize,
    tracks: Vec<Vec<Matrix>>,
    samples: Vec<Sample>,
}

impl Model {
    pub fn get() -> &'static Self {
        static MODEL: OnceLock<Model> = OnceLock::new();
        MODEL.get_or_init(|| Self::load(include_bytes!("lynx.bin")))
    }

    fn load(bytes: &[u8]) -> Self {
        assert_eq!(&bytes[..4], b"LYX2");
        let word = |i| u16::from_le_bytes([bytes[i], bytes[i + 1]]) as usize;
        let joints = word(4);
        let fps = word(6);
        let starts: [usize; 10] = std::array::from_fn(|i| word(8 + i * 2) - 1);
        let value = |i: usize| {
            let offset = 28 + i * 4;
            f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
        };
        let sheen = Sheen {
            strength: value(0),
            roughness: value(1),
            plum: std::array::from_fn(|i| value(2 + i)),
            violet: std::array::from_fn(|i| value(5 + i)),
        };
        let (frames, samples) = bytes[60..].split_at(starts[9] * joints * 48);
        let tracks = frames
            .chunks_exact(joints * 48)
            .map(|frame| {
                frame
                    .as_chunks::<48>()
                    .0
                    .iter()
                    .map(|m| {
                        std::array::from_fn(|i| {
                            std::array::from_fn(|j| {
                                let k = i * 16 + j * 4;
                                f32::from_le_bytes(m[k..k + 4].try_into().unwrap())
                            })
                        })
                    })
                    .collect()
            })
            .collect();
        assert!(samples.len().is_multiple_of(24));
        let samples = samples
            .as_chunks::<24>()
            .0
            .iter()
            .map(|b| Sample {
                point: std::array::from_fn(|i| {
                    i16::from_le_bytes([b[2 * i], b[2 * i + 1]]) as f32 / 32767.
                }),
                normal: std::array::from_fn(|i| b[6 + i] as i8 as f32 / 127.),
                strand: std::array::from_fn(|i| b[9 + i] as i8 as f32 / 1024.),
                color: std::array::from_fn(|i| b[12 + i] as f32),
                size: b[15],
                joints: b[16..20].try_into().unwrap(),
                weights: std::array::from_fn(|i| b[20 + i] as f32 / 255.),
            })
            .collect();
        Self {
            starts,
            sheen,
            fps,
            tracks,
            samples,
        }
    }
}

fn dot([x, y, z]: Vec3, a: &[f32; 4]) -> f32 {
    x * a[0] + y * a[1] + z * a[2]
}

fn view(m: &Matrix, yaw: f32) -> Matrix {
    let (s, c) = yaw.sin_cos();
    let (up, flat) = 0.135_f32.sin_cos();
    let mut out = [[0.; 4]; 3];
    for i in 0..4 {
        let d = s * m[0][i] - c * m[1][i];
        out[0][i] = c * m[0][i] + s * m[1][i];
        out[1][i] = up * d - flat * m[2][i];
        out[2][i] = flat * d + up * m[2][i];
    }
    out
}

impl Sample {
    fn skin(&self, joints: &[Matrix]) -> Matrix {
        let mut m = joints[self.joints[0] as usize];
        if self.weights[0] == 1. {
            return m;
        }
        for row in &mut m {
            for v in row {
                *v *= self.weights[0];
            }
        }
        for k in 1..4 {
            let w = self.weights[k];
            if w == 0. {
                break;
            }
            let joint = &joints[self.joints[k] as usize];
            for i in 0..3 {
                for j in 0..4 {
                    m[i][j] += w * joint[i][j];
                }
            }
        }
        m
    }
}

struct Sheen {
    strength: f32,
    roughness: f32,
    plum: Vec3,
    violet: Vec3,
}

fn unit(v: Vec3) -> Vec3 {
    let [x, y, z] = v;
    let len = (x * x + y * y + z * z).sqrt().max(1e-6);
    v.map(|a| a / len)
}

fn cosine(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

impl Sheen {
    fn tip(&self, base: [u8; 4], tangent: Vec3, half: Vec3, exposure: f32) -> [u8; 4] {
        let phase = cosine(unit(tangent), half);
        let width = self.roughness.clamp(0.01, 0.5) * 1.8;
        let lobe = |offset: f32| (1. - ((phase - offset) / width).powi(2)).max(0.).powi(2);
        let a = lobe(-0.046);
        let b = lobe(0.042);
        let mix = self.strength.clamp(0., 1.) * exposure * (a + b).min(1.);
        if mix <= 0. {
            return base;
        }
        let mut out = base;
        for i in 0..3 {
            let tint = (a * self.plum[i] + b * self.violet[i]) / (a + b);
            let pigment = (base[i] as f32).powi(2);
            out[i] = (pigment + mix * (22500. * tint - pigment)).sqrt() as u8;
        }
        out
    }
}

fn shade(base: Vec3, key: f32, facing: f32, depth: f32) -> [u8; 4] {
    let diffuse = 0.708 + 0.387 * key + 0.063 * facing + 0.118 * depth.clamp(-0.65, 0.5);
    let [r, g, b] = base.map(|v| (v * diffuse) as u8);
    [r, g, b, 255]
}

#[derive(Default)]
pub(super) struct Raster {
    depth: Vec<f32>,
    pixels: Vec<u8>,
    joints: Vec<Matrix>,
}

impl Raster {
    pub fn draw(&mut self, model: &Model, frame: usize, yaw: f32, edge: usize, rgba: &mut [u8]) {
        let output = &mut rgba[..edge * edge * 4];
        let edge = edge * 2;
        self.pixels.resize(edge * edge * 4, 0);
        let pixels = &mut self.pixels;
        pixels.fill(0);
        self.depth.resize(edge * edge, 0.);
        self.depth.fill(f32::NEG_INFINITY);
        self.joints.clear();
        self.joints
            .extend(model.tracks[frame].iter().map(|m| view(m, yaw)));
        let light = view(&[[0.49; 4], [-0.69; 4], [0.533; 4]], yaw).map(|row| row[0]);
        let elevation = model.tracks[frame][0][2][3];
        let rise = if frame >= model.starts[8] { 2.45 } else { 0.99 };
        let strike = if (model.starts[2]..model.starts[3]).contains(&frame) {
            let t = (frame - model.starts[2]) as f32 / (model.starts[3] - model.starts[2]) as f32;
            (std::f32::consts::PI * t).sin().powi(2)
        } else {
            0.
        };
        let target_y = -0.084 - 0.079 * strike;
        let target_z = 0.46 + rise * elevation - 0.054 * strike;
        let focus = view(&[[0.; 4], [target_y; 4], [target_z; 4]], yaw).map(|row| row[0]);
        let center = edge as f32 * 0.5;
        let scale =
            edge as f32 / (1.315 + 0.226 * yaw.sin().powi(2) + 2.48 * elevation + 0.15 * strike);
        let distance = 4.25;
        let focal = distance * scale;
        for sample in &model.samples {
            let m = sample.skin(&self.joints);
            let strand = matches!(sample.size, GUARD | DETAIL | REFLECTIVE_GUARD);
            let detail = sample.size == DETAIL;
            let nz = dot(sample.normal, &m[2]);
            if !detail && nz < if strand { -0.48 } else { -0.14 } {
                continue;
            }
            let normal = [dot(sample.normal, &m[0]), dot(sample.normal, &m[1]), nz];
            let normal = unit(normal);
            let key = cosine(light, normal).max(0.);
            let at = |i: usize| dot(sample.point, &m[i]) + m[i][3] - focus[i];
            let mut z = at(2);
            let projected = focal / (distance - z);
            let mut x = at(0) * projected + center;
            let mut y = at(1) * projected + center;
            let rgba = if detail {
                let opacity = if sample.point[1] < -0.49 { 0.42 } else { 1. };
                let [r, g, b] = sample.color.map(|v| (v * opacity) as u8);
                [r, g, b, (255. * opacity) as u8]
            } else {
                shade(sample.color, key, normal[2], z)
            };
            let mut put = |x: i32, y: i32, z: f32, rgba: [u8; 4]| {
                if (x as usize) < edge && (y as usize) < edge {
                    let i = y as usize * edge + x as usize;
                    if z > self.depth[i] {
                        let px = &mut pixels[i * 4..i * 4 + 4];
                        if rgba[3] < 255 {
                            for channel in 0..4 {
                                px[channel] = rgba[channel]
                                    + ((u16::from(px[channel]) * (255 - u16::from(rgba[3]))) / 255)
                                        as u8;
                            }
                        } else if strand && px[3] == 255 && z - self.depth[i] < 0.055 {
                            for channel in 0..3 {
                                px[channel] = ((u16::from(px[channel]) * 5
                                    + u16::from(rgba[channel]) * 3)
                                    / 8) as u8;
                            }
                        } else {
                            px.copy_from_slice(&rgba);
                        }
                        self.depth[i] = z;
                    }
                }
            };
            if strand {
                let tangent = m.map(|row| dot(sample.strand, &row));
                let [tx, ty, dz] = tangent;
                let projection = (distance - z - dz).recip();
                let dx = (focal * tx + (x - center) * dz) * projection;
                let dy = (focal * ty + (y - center) * dz) * projection;
                let n = dx.abs().max(dy.abs()).ceil().max(1.);
                let [sx, sy, sz] = [dx / n, dy / n, dz / n];
                let tip = if sample.size == REFLECTIVE_GUARD {
                    let sight = unit([center - x, center - y, focal]);
                    let half = unit(std::array::from_fn(|i| light[i] + sight[i]));
                    model.sheen.tip(
                        rgba,
                        tangent,
                        half,
                        key * cosine(normal, sight).max(0.).sqrt(),
                    )
                } else {
                    rgba
                };
                for i in 0..=n as usize {
                    put(
                        x as i32,
                        y as i32,
                        z,
                        if i as f32 > 0.47 * n { tip } else { rgba },
                    );
                    x += sx;
                    y += sy;
                    z += sz;
                }
            } else {
                let r = (sample.size as f32 * 0.0001 * projected).max(0.73);
                let (cx, cy) = (x as i32, y as i32);
                let span = r.round() as i32;
                for iy in cy - span..=cy + span {
                    let h = iy as f32 + 0.5 - y;
                    for ix in cx - span..=cx + span {
                        let w = ix as f32 + 0.5 - x;
                        if w * w + h * h <= r * r {
                            put(ix, iy, z, rgba);
                        }
                    }
                }
            }
        }
        let stride = edge * 4;
        for (dst, rows) in output
            .chunks_exact_mut(stride / 2)
            .zip(pixels.chunks_exact(stride * 2))
        {
            let (a, b) = rows.split_at(stride);
            for ((px, u), v) in dst
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(a.as_chunks::<8>().0.iter())
                .zip(b.as_chunks::<8>().0.iter())
            {
                for k in 0..4 {
                    px[k] = ((u16::from(u[k])
                        + u16::from(u[k + 4])
                        + u16::from(v[k])
                        + u16::from(v[k + 4]))
                        / 4) as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_lit_tips_reflect_across_the_strand() {
        let mut sheen = Sheen {
            strength: 0.46,
            roughness: 0.073,
            plum: [0.305, 0.127, 0.285],
            violet: [0.299, 0.112, 0.731],
        };
        let dark = [51, 51, 51, 255];
        let view = [0., 0., 1.];
        let tangent = [1., 0., 0.];
        let [r, g, b, _] = sheen.tip(dark, tangent, view, 1.);
        assert!(b > r && r > g);
        assert_eq!(sheen.tip(dark, tangent, view, 0.), dark);
        assert_eq!(sheen.tip(dark, tangent, unit([1., 0., 1.]), 1.), dark);
        sheen.strength = 0.;
        assert_eq!(sheen.tip(dark, tangent, view, 1.), dark);
    }

    #[test]
    fn extended_paws_fit_the_perspective_view() {
        let model = Model::get();
        let mut raster = Raster::default();
        let side = 128;
        let mut rgba = vec![0; side * side * 4];
        for (clip, offset, yaw) in [(2, 11, 0.), (2, 11, 1.4), (3, 16, -1.5), (8, 22, 0.54)] {
            let frame = model.starts[clip] + offset;
            raster.draw(model, frame, yaw, side, &mut rgba);
            let (pixels, _) = rgba.as_chunks::<4>();
            assert!(pixels.iter().any(|pixel| pixel[3] == 255));
            for (i, pixel) in pixels.iter().enumerate() {
                let (x, y) = (i % side, i / side);
                if x == 0 || x == side - 1 || y == 0 || y == side - 1 {
                    assert_eq!(pixel[3], 0, "frame {frame} at yaw {yaw}");
                }
            }
        }
    }

    #[test]
    fn the_export_has_animated_joints_and_normalized_weights() {
        let m = Model::get();
        assert!(m.starts.windows(2).all(|s| s[0] < s[1]));
        assert_ne!(m.tracks[0], m.tracks[m.starts[3] + 16]);
        for sample in &m.samples {
            assert!((sample.weights.iter().sum::<f32>() - 1.).abs() < 1e-5);
            assert!(
                sample
                    .joints
                    .iter()
                    .all(|&i| usize::from(i) < m.tracks[0].len())
            );
        }
    }
}
