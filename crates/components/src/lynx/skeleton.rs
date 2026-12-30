use super::gait::{Sample, Score};

pub(super) type Point = [f32; 3];
pub(super) type Matrix = [[f32; 4]; 3];

pub(super) struct Reader(pub &'static [u8]);

impl Reader {
    pub fn take(&mut self, n: usize) -> &'static [u8] {
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }

    fn byte(&mut self) -> usize {
        self.take(1)[0] as usize
    }

    pub fn count(&mut self) -> usize {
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
}

pub(super) struct Track {
    pub name: &'static str,
    center: Point,
    width: usize,
    pub keys: Box<[[i16; 11]]>,
}

#[derive(Clone, Copy, Default)]
struct Pose([f32; 10]);

impl Track {
    fn matrix(&self, step: Sample) -> Matrix {
        let mut pose = self.sample(step.frame);
        if step.blend > 0. {
            pose = pose.mix(self.sample(step.blend_frame), step.blend);
        }
        pose.matrix(self.center)
    }

    fn foothold(&self) -> Option<(usize, f32)> {
        let (key, side) = self.name.rsplit_once('_')?;
        let i = usize::from(side == "R");
        match key {
            "forepaw" | "front_toes" | "carpus" | "dewclaw" => Some((i, 1.)),
            "wrist" => Some((i, 0.83)),
            "radius" => Some((i, 0.58)),
            "elbow" => Some((i, 0.32)),
            "humerus" => Some((i, 0.20)),
            "hindpaw" | "hind_toes" | "instep" => Some((2 + i, 1.)),
            "hock" => Some((2 + i, 0.79)),
            "heel" => Some((2 + i, 0.63)),
            "tibia" => Some((2 + i, 0.49)),
            "knee" => Some((2 + i, 0.31)),
            "femur" => Some((2 + i, 0.17)),
            _ => None,
        }
    }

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
pub(super) struct Rig {
    pub score: Score,
    pub tracks: Box<[Track]>,
    pub paws: [usize; 4],
    pub lids: &'static [u8],
    head: usize,
}

impl std::ops::Deref for Rig {
    type Target = Score;

    fn deref(&self) -> &Score {
        &self.score
    }
}

impl Rig {
    pub fn pads(&self, step: Sample) -> [Point; 4] {
        std::array::from_fn(|i| {
            let bone = &self.tracks[self.paws[i]];
            let x = if i % 2 == 0 { 0.084 } else { -0.084 };
            let y = if i < 2 { -0.300 } else { 0.314 };
            bone.matrix(step)
                .map(|[a, b, c, d]| a * x + b * y + c * 0.045 + d)
        })
    }

    pub fn read(bytes: &'static [u8]) -> (Self, Reader) {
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

        let head = tracks.iter().position(|t| t.name == "head").unwrap();
        (
            Self {
                score,
                tracks,
                lids,
                paws,
                head,
            },
            r,
        )
    }
}

#[derive(Default)]
pub(super) struct Skeleton {
    pub joints: Vec<Matrix>,
    pub blink: f32,
}

fn lids(model: &Rig, frame: f32) -> f32 {
    let i = (frame as usize).min(model.lids.len() - 2);
    let t = frame - i as f32;
    ((1. - t) * model.lids[i] as f32 + t * model.lids[i + 1] as f32) / 255.
}

fn swivel(matrix: &mut Matrix, angle: f32, [px, py]: [f32; 2]) {
    let (s, c) = angle.sin_cos();
    let [a, b, _] = *matrix;
    for i in 0..4 {
        matrix[0][i] = c * a[i] - s * b[i];
        matrix[1][i] = s * a[i] + c * b[i];
    }
    matrix[0][3] += px * (1. - c) + s * py;
    matrix[1][3] += py * (1. - c) - s * px;
}

impl Skeleton {
    #[cfg(test)]
    pub fn sample(&mut self, model: &Rig, frame: f32, amount: f32) {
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

    pub fn perform(&mut self, model: &Rig, step: Sample, gaze: f32, blink: f32) {
        self.blink = lids(model, step.frame);
        if step.blend > 0. {
            self.blink += (lids(model, step.blend_frame) - self.blink) * step.blend;
        }
        self.blink = self.blink.max(blink);
        self.joints.clear();
        self.joints.reserve(model.tracks.len());
        for track in &model.tracks {
            let mut mat = track.matrix(step);
            if let Some(paws) = &step.paws {
                let leg = track.foothold();
                if step.bend != 0. {
                    let y = match track.name {
                        "head" | "ear_R" | "ear_L" | "pencil_R" | "pencil_L" => -0.52,
                        "throat" | "dewlap" => -0.44,
                        "scruff" | "mane" | "bib" => -0.35,
                        "tail_base" => 0.39,
                        "tail_mid" | "tail_tip" => 0.44,
                        "chest" => -0.26,
                        "pelvis" => 0.27,
                        "spine" | "abdomen" => 0.,
                        _ => track.center[1].clamp(-0.29, 0.29),
                    };
                    let weight = leg.map_or(1., |(_, w)| 1. - w);
                    swivel(&mut mat, -step.bend * y * weight, [0., y * 0.5]);
                }
                if let Some((i, weight)) = leg {
                    let paw = paws[i];
                    swivel(&mut mat, paw.yaw * weight * weight, paw.pivot);
                    for (row, d) in mat.iter_mut().zip(paw.shift) {
                        row[3] += d * weight;
                    }
                }
            }
            self.joints.push(mat);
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
                swivel(matrix, weight * gaze, [px, py]);
            }
        }
    }
}
