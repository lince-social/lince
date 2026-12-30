use std::sync::OnceLock;

type Vec3 = [f32; 3];
type Matrix = [[f32; 4]; 3];

struct Sample {
    point: Vec3,
    normal: Vec3,
    strand: Vec3,
    color: Vec3,
    radius: f32,
    joints: [u8; 4],
    weights: [f32; 4],
}

pub(super) struct Model {
    pub starts: [usize; 8],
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
        assert_eq!(&bytes[..4], b"LYX1");
        let word = |i| u16::from_le_bytes([bytes[i], bytes[i + 1]]) as usize;
        let joints = word(4);
        let fps = word(6);
        let starts: [usize; 8] = std::array::from_fn(|i| word(8 + i * 2) - 1);
        let (frames, samples) = bytes[24..].split_at(starts[7] * joints * 48);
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
                radius: b[15] as f32 * 0.0001,
                joints: b[16..20].try_into().unwrap(),
                weights: std::array::from_fn(|i| b[20 + i] as f32 / 255.),
            })
            .collect();
        Self {
            starts,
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

fn interference(cosine: f32) -> Vec3 {
    let path = 1100. * (1.1025 + cosine * cosine).sqrt();
    let phase = (path - 1160.) / 310.;
    const BAND: [(f32, Vec3); 6] = [
        (0.22, [0.; 3]),
        (0.334, [0.003, 0.0008, 0.012]),
        (0.406, [0.029, 0.003, 0.125]),
        (0.458, [0.096, 0.009, 0.19]),
        (0.54, [0.032, 0.004, 0.059]),
        (0.651, [0.; 3]),
    ];
    if !(0.22..0.651).contains(&phase) {
        return [0.; 3];
    }
    for pair in BAND.windows(2) {
        let [(lo, a), (hi, b)] = [pair[0], pair[1]];
        if phase < hi {
            let t = (phase - lo) / (hi - lo);
            let mix = t * t * (3. - 2. * t);
            return std::array::from_fn(|i| a[i] + mix * (b[i] - a[i]));
        }
    }
    [0.; 3]
}

fn shade(base: Vec3, normal: Vec3, light: Vec3, coat: bool) -> [u8; 4] {
    let [x, y, z] = normal;
    let key = (light[0] * x + light[1] * y + light[2] * z).max(0.);
    let diffuse = 0.72 + 0.38 * key + 0.055 * z;
    let mut color = base.map(|v| v * diffuse);
    if coat {
        let pigment = (0.58 - (base[1] / 255.).powi(2)) * 1.81;
        if pigment > 0. {
            let glint = interference(z);
            for i in 0..3 {
                color[i] = (color[i] * color[i] + 65025. * pigment.min(1.) * glint[i]).sqrt();
            }
        }
    }
    [color[0] as u8, color[1] as u8, color[2] as u8, 255]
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
        let light = view(&[[0.07; 4], [-0.72; 4], [0.69; 4]], yaw).map(|row| row[0]);
        let scale = edge as f32 / 1.395;
        let origin = [
            edge as f32 * 0.5 + 0.032 * yaw.sin() * scale,
            edge as f32 * 0.835 + model.tracks[frame][0][2][3] * scale * 0.50,
        ];
        for sample in &model.samples {
            let m = sample.skin(&self.joints);
            let strand = sample.radius < 0.0002;
            let detail = strand && sample.radius > 0.;
            let nz = dot(sample.normal, &m[2]);
            if !detail && nz < if strand { -0.48 } else { -0.14 } {
                continue;
            }
            let normal = [dot(sample.normal, &m[0]), dot(sample.normal, &m[1]), nz];
            let len = (normal[0] * normal[0] + normal[1] * normal[1] + nz * nz)
                .sqrt()
                .max(1e-5);
            let rgba = if detail {
                let opacity = if sample.point[1] < -0.49 { 0.42 } else { 1. };
                let [r, g, b] = sample.color.map(|v| (v * opacity) as u8);
                [r, g, b, (255. * opacity) as u8]
            } else {
                shade(
                    sample.color,
                    normal.map(|v| v / len),
                    light,
                    strand || sample.radius > 0.004,
                )
            };
            let at = |i: usize| (dot(sample.point, &m[i]) + m[i][3]) * scale;
            let mut x = at(0) + origin[0];
            let mut y = at(1) + origin[1];
            let mut z = at(2);
            let mut put = |x: i32, y: i32, z: f32| {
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
                        } else if strand && px[3] == 255 && z - self.depth[i] < scale * 0.055 {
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
                let dx = dot(sample.strand, &m[0]) * scale;
                let dy = dot(sample.strand, &m[1]) * scale;
                let dz = dot(sample.strand, &m[2]) * scale;
                let n = dx.abs().max(dy.abs()).ceil().max(1.);
                let [sx, sy, sz] = [dx / n, dy / n, dz / n];
                for _ in 0..=n as usize {
                    put(x as i32, y as i32, z);
                    x += sx;
                    y += sy;
                    z += sz;
                }
            } else {
                let r = (sample.radius * scale).max(0.73);
                let (cx, cy) = (x as i32, y as i32);
                let span = r.round() as i32;
                for iy in cy - span..=cy + span {
                    let h = iy as f32 + 0.5 - y;
                    for ix in cx - span..=cx + span {
                        let w = ix as f32 + 0.5 - x;
                        if w * w + h * h <= r * r {
                            put(ix, iy, z);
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
    fn violet_is_limited_to_dark_fibers_at_an_intermediate_angle() {
        let response = |v: f32, level, coat| {
            shade(
                [level; 3],
                [(1. - v * v).sqrt(), 0., v],
                [0., -1., 0.],
                coat,
            )
        };
        for angle in [0., 0.2, 0.8, 1.] {
            assert_eq!(response(angle, 55., true), response(angle, 55., false));
        }
        let [r, g, b, _] = response(0.54, 55., true);
        assert!(b > r && r > g);
        assert_eq!(response(0.54, 238., true), response(0.54, 238., false));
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
