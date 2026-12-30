use super::gait::{Sample, Score};
use std::sync::OnceLock;

pub(super) type Point = [f32; 3];
pub(super) type Matrix = [[f32; 4]; 3];

struct Reader(&'static [u8]);

impl Reader {
    fn take(&mut self, n: usize) -> &'static [u8] {
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }

    fn byte(&mut self) -> usize {
        self.take(1)[0] as usize
    }

    fn count(&mut self) -> usize {
        u16::from_le_bytes(self.take(2).try_into().unwrap()) as usize
    }

    fn float(&mut self) -> f32 {
        f32::from_le_bytes(self.take(4).try_into().unwrap())
    }

    fn keys(&mut self, n: usize, width: usize) -> Box<[[i16; 11]]> {
        let mut keys = vec![[0; 11]; n];
        let mut last = [0i16; 11];
        for block in keys.chunks_mut(8) {
            for (c, value) in last.iter_mut().enumerate().take(width + 1) {
                let bits = self.byte();
                assert!(bits <= 16);
                let mask = (1u32 << bits) - 1;
                let mut packed = self.take(bits).iter();
                let (mut buffer, mut available) = (0u32, 0);
                for key in block.iter_mut() {
                    while available < bits {
                        buffer |= u32::from(*packed.next().unwrap()) << available;
                        available += 8;
                    }
                    let code = buffer & mask;
                    let delta = ((code >> 1) as i16) ^ -((code & 1) as i16);
                    *value = value.wrapping_add(delta);
                    key[c] = *value;
                    buffer >>= bits;
                    available -= bits;
                }
            }
        }
        keys.into_boxed_slice()
    }

    fn mesh(&mut self) -> Mesh {
        let count = self.count();
        let faces = self.count();
        let body = self.count();
        let vertices = self
            .take(count * 16)
            .as_chunks::<16>()
            .0
            .iter()
            .map(|b| Vertex {
                point: std::array::from_fn(|i| {
                    i16::from_le_bytes([b[2 * i], b[2 * i + 1]]) as f32 / 32767.
                }),
                joints: b[6..10].try_into().unwrap(),
                weights: b[10..14].try_into().unwrap(),
                eyelid: [b[14] as i8, b[15] as i8],
            })
            .collect();
        let triangles = self
            .take(faces * 6)
            .as_chunks::<6>()
            .0
            .iter()
            .map(|b| std::array::from_fn(|i| u16::from_le_bytes([b[2 * i], b[2 * i + 1]])))
            .collect();
        Mesh {
            vertices,
            triangles,
            body,
        }
    }
}

pub(super) struct Vertex {
    point: Point,
    joints: [u8; 4],
    weights: [u8; 4],
    eyelid: [i8; 2],
}

impl Vertex {
    pub fn skin(&self, matrices: &[Matrix], blink: f32) -> Point {
        let [x, mut y, mut z] = self.point;
        y += blink * self.eyelid[0] as f32 / 8192.;
        z += blink * self.eyelid[1] as f32 / 8192.;
        let mut out = [0.; 3];
        for (&joint, &weight) in self.joints.iter().zip(&self.weights) {
            if weight == 0 {
                break;
            }
            let w = weight as f32 / 255.;
            for (v, &[a, b, c, d]) in out.iter_mut().zip(&matrices[joint as usize]) {
                *v += (x * a + y * b + z * c + d) * w;
            }
        }
        out[2] = out[2].max(0.);
        out
    }
}

pub(super) struct Mesh {
    pub vertices: Box<[Vertex]>,
    pub triangles: Box<[[u16; 3]]>,
    pub body: usize,
}

struct Track {
    name: &'static str,
    center: Point,
    width: usize,
    keys: Box<[[i16; 11]]>,
}

#[derive(Clone, Copy, Default)]
struct Pose([f32; 10]);

impl Track {
    fn sample(&self, f: f32) -> Pose {
        let k = &self.keys;
        let b = k
            .partition_point(|row| (row[0] as f32) <= f)
            .clamp(1, k.len() - 1);
        let a = b - 1;
        let left = &k[a.saturating_sub(1)];
        let right = &k[(b + 1).min(k.len() - 1)];
        let a = &k[a];
        let b = &k[b];
        let span = (b[0] - a[0]) as f32;
        let before = (a[0] - left[0]) as f32;
        let after = (right[0] - b[0]) as f32;
        let t = (f - a[0] as f32) / span;
        let ramp = t * t * (3. - 2. * t);
        let p = if before > 0. {
            t * (1. - t) * (1. - t) / (before + span)
        } else {
            0.
        };
        let q = if after > 0. {
            t * t * (1. - t) / (after + span)
        } else {
            0.
        };
        let d = ramp + p * before - q * after;
        let l = p * span * span / before.max(1.);
        let r = q * span * span / after.max(1.);
        let mut pose = Pose::default();
        for c in 1..=self.width {
            let x = a[c] as f32;
            let y = b[c] as f32;
            pose.0[c - 1] = x + d * (y - x) + l * (x - left[c] as f32) - r * (right[c] as f32 - y);
        }
        pose
    }
}

impl Pose {
    fn mix(self, other: Self, t: f32) -> Self {
        let flip = (3..7).map(|k| self.0[k] * other.0[k]).sum::<f32>() < 0.;
        Self(std::array::from_fn(|k| {
            let target = if flip && (3..7).contains(&k) {
                -other.0[k]
            } else {
                other.0[k]
            };
            self.0[k] + (target - self.0[k]) * t
        }))
    }

    fn matrix(self, center: Point) -> Matrix {
        let [a, b, c, w, x, y, z, u, v, s] = self.0;
        let q = 2. / (w * w + x * x + y * y + z * z);
        let [sx, sy, sz] = [u, v, s].map(|value| 1. + value / 16384.);
        let mut rows = [
            [
                (1. - q * (y * y + z * z)) * sx,
                q * (x * y - w * z) * sy,
                q * (x * z + w * y) * sz,
                a / 16384.,
            ],
            [
                q * (x * y + w * z) * sx,
                (1. - q * (x * x + z * z)) * sy,
                q * (y * z - w * x) * sz,
                b / 16384.,
            ],
            [
                q * (x * z - w * y) * sx,
                q * (y * z + w * x) * sy,
                (1. - q * (x * x + y * y)) * sz,
                c / 16384.,
            ],
        ];
        for m in &mut rows {
            m[3] -= m[0] * center[0] + m[1] * center[1] + m[2] * center[2];
        }
        rows
    }
}
pub(super) struct Model {
    pub score: Score,
    pub meshes: [Mesh; 3],
    tracks: Box<[Track]>,
    pub paws: [usize; 4],
    lids: &'static [u8],
    head: usize,
}

impl std::ops::Deref for Model {
    type Target = Score;

    fn deref(&self) -> &Score {
        &self.score
    }
}

impl Model {
    pub fn get() -> &'static Self {
        static LYNX: OnceLock<Model> = OnceLock::new();
        LYNX.get_or_init(|| Self::load(include_bytes!("facets.bin")))
    }

    fn load(bytes: &'static [u8]) -> Self {
        let (score, offset) = Score::read(bytes);
        let joints = u16::from_le_bytes(bytes[6..8].try_into().unwrap()) as usize;
        let frames = score.starts[10];
        let mut r = Reader(&bytes[offset..]);
        let lids = r.take(frames + 1);
        let tracks: Box<[Track]> = (0..joints)
            .map(|_| {
                let name = r.byte();
                let width = r.byte();
                assert!(matches!(width, 7 | 10));
                let count = r.count();
                let center = std::array::from_fn(|_| r.float());
                let name = std::str::from_utf8(r.take(name)).unwrap();
                let keys = r.keys(count, width);
                assert_eq!(keys[0][0], 0);
                assert_eq!(keys[count - 1][0], frames as i16);
                Track {
                    name,
                    center,
                    width,
                    keys,
                }
            })
            .collect();
        let paws = ["forepaw_L", "forepaw_R", "hindpaw_L", "hindpaw_R"]
            .map(|name| tracks.iter().position(|t| t.name == name).unwrap());
        let meshes = std::array::from_fn(|_| r.mesh());
        assert!(r.0.is_empty());
        let head = tracks.iter().position(|t| t.name == "head").unwrap();
        Self {
            score,
            meshes,
            tracks,
            lids,
            paws,
            head,
        }
    }
}

#[derive(Default)]
pub(super) struct Skeleton {
    pub joints: Vec<Matrix>,
    pub blink: f32,
}

fn lids(model: &Model, frame: f32) -> f32 {
    let i = (frame as usize).min(model.lids.len() - 2);
    let t = frame - i as f32;
    ((1. - t) * model.lids[i] as f32 + t * model.lids[i + 1] as f32) / 255.
}

impl Skeleton {
    #[cfg(test)]
    pub fn sample(&mut self, model: &Model, frame: f32, amount: f32) {
        assert_eq!(amount, 1.);
        self.perform(
            model,
            Sample {
                frame,
                ..Sample::default()
            },
            0.,
            0.,
        );
    }

    pub fn perform(&mut self, model: &Model, step: Sample, gaze: f32, blink: f32) {
        self.blink = lids(model, step.frame);
        if step.blend > 0. {
            self.blink += (lids(model, step.blend_frame) - self.blink) * step.blend;
        }
        self.blink = self.blink.max(blink);
        self.joints.clear();
        self.joints.reserve(model.tracks.len());
        for track in &model.tracks {
            let mut pose = track.sample(step.frame);
            if step.blend > 0. {
                pose = pose.mix(track.sample(step.blend_frame), step.blend);
            }
            self.joints.push(pose.matrix(track.center));
        }
        if gaze != 0. {
            let [x, y, z] = model.tracks[model.head].center;
            let [px, py, _] = self.joints[model.head].map(|[a, b, c, d]| a * x + b * y + c * z + d);
            for (track, matrix) in model.tracks.iter().zip(&mut self.joints) {
                let weight = match track.name {
                    "head" | "ear_L" | "ear_R" | "pencil_L" | "pencil_R" => 1.,
                    "throat" => 0.82,
                    "scruff" | "mane" => 0.45,
                    "dewlap" | "bib" => 0.24,
                    _ => continue,
                };
                let (s, c) = (weight * gaze).sin_cos();
                let [a, b, _] = *matrix;
                for i in 0..4 {
                    matrix[0][i] = c * a[i] - s * b[i];
                    matrix[1][i] = s * a[i] + c * b[i];
                }
                matrix[0][3] += px * (1. - c) + s * py;
                matrix[1][3] += py * (1. - c) - s * px;
            }
        }
    }
}

#[cfg(test)]
mod checks {
    use super::*;
    #[test]
    fn clips_and_meshes_use_the_same_rig() {
        let m = Model::get();
        assert_eq!(m.fps, 24);
        assert!(m.starts.windows(2).all(|p| p[0] < p[1]));
        assert_eq!(m.starts[10], 856);
        assert_eq!(m.lids.len(), m.starts[10] + 1);
        for track in &m.tracks {
            assert!(track.keys.windows(2).all(|w| w[0][0] < w[1][0]));
        }
        for (mesh, limit) in m.meshes.iter().zip([2082, 1162, 682]) {
            assert_eq!(mesh.triangles.len(), limit);
            assert_eq!(limit - mesh.body, 32);
            assert!(
                mesh.triangles
                    .iter()
                    .flatten()
                    .all(|&i| usize::from(i) < mesh.vertices.len())
            );
            for v in &mesh.vertices {
                assert_eq!(v.weights.iter().map(|&u| u32::from(u)).sum::<u32>(), 255);
                assert!(v.weights.windows(2).all(|p| p[0] != 0 || p[1] == 0));
                assert!(v.joints.iter().all(|&j| (j as usize) < m.tracks.len()));
            }
        }
        assert!(include_bytes!("facets.bin").len() < 448 * 1024);
    }

    #[test]
    fn strides_vary_but_support_feet_stay_planted() {
        let m = Model::get();
        assert_eq!(m.contacts.len(), 11);
        assert!(m.travel.windows(2).all(|p| p[0] < p[1]));
        let spans: Vec<f32> = m.contacts.windows(2).map(|t| t[1] - t[0]).collect();
        assert!(spans.iter().any(|&t| t < 28.) && spans.iter().any(|&t| t > 31.));
        let mut pose = Skeleton::default();
        let mut plants = [0; 4];
        let mut previous: [Option<[f32; 2]>; 4] = [None; 4];
        for f in m.begin * 2..m.end * 2 {
            let time = f as f32 * 0.5;
            pose.sample(m, time, 1.);
            let slot = f / 2 - m.starts[9];
            let distance = m.travel[slot] + (m.travel[slot + 1] - m.travel[slot]) * time.fract();
            for (i, &bone) in m.paws.iter().enumerate() {
                let x = if i % 2 == 0 { 0.084 } else { -0.084 };
                let y = if i < 2 { -0.300 } else { 0.314 };
                let [px, py, pz] =
                    pose.joints[bone].map(|[a, b, c, d]| a * x + b * y + c * 0.045 + d);
                let point = [px, py - distance];
                if pz < 0.0454 && pose.joints[bone][2][1].abs() < 0.035 {
                    if let Some([a, b]) = previous[i] {
                        let slip = f32::hypot(px - a, point[1] - b);
                        assert!(slip < 0.0009, "{time} {} {slip}", m.tracks[bone].name);
                        plants[i] += 1;
                    }
                    previous[i] = Some(point);
                } else {
                    previous[i] = None;
                }
            }
        }
        for count in plants {
            assert!(count > 130, "{count} half frames");
        }
    }
    #[test]
    fn repeating_motion_is_continuous_at_the_seam() {
        let m = Model::get();
        let mut left = Skeleton::default();
        let mut right = Skeleton::default();
        for phase in [-0.5, 0., 0.5] {
            left.sample(m, m.begin as f32 + phase, 1.);
            right.sample(m, m.end as f32 + phase, 1.);
            for mesh in &m.meshes {
                for vertex in &mesh.vertices {
                    let a = vertex.skin(&left.joints, left.blink);
                    let b = vertex.skin(&right.joints, right.blink);
                    for k in 0..3 {
                        assert!((a[k] - b[k]).abs() < 0.0004);
                    }
                }
            }
        }
    }
}
