use super::skeleton::{Matrix, Reader, Rig};
pub(super) use super::skeleton::{Point, Skeleton};
use std::sync::OnceLock;

impl Reader {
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
    pub(super) point: Point,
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

pub(super) struct Model {
    rig: Rig,
    pub meshes: [Mesh; 3],
}

impl std::ops::Deref for Model {
    type Target = Rig;

    fn deref(&self) -> &Rig {
        &self.rig
    }
}

impl Model {
    pub fn get() -> &'static Self {
        static LYNX: OnceLock<Model> = OnceLock::new();
        LYNX.get_or_init(|| {
            let (rig, mut reader) = Rig::read(include_bytes!("facets.bin"));
            let meshes = std::array::from_fn(|_| reader.mesh());
            assert!(reader.0.is_empty());
            Self { rig, meshes }
        })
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
        for (mesh, limit) in m.meshes.iter().zip([2178, 1162, 682]) {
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
