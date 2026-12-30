use super::math::{Transform, V};
use std::sync::OnceLock;

pub(super) type Face = [u16; 3];

pub(super) struct Base {
    pub color: V,
    pub depth: f32,
    pub silver: f32,
    pub warmth: f32,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Skin {
    pub point: V,
    pub normal: V,
    pub comb: V,
    pub tension: f32,
    pub fold: f32,
    pub shade: f32,
}

impl Skin {
    fn read(p: &[u8; 11]) -> Self {
        Self {
            point: V::packed(p, 1. / 8192.),
            normal: V::oct(p[6], p[7]),
            comb: V::oct(p[8], p[9]),
            tension: (p[10] & 15) as f32 * (1. / 15.),
            fold: (p[10] >> 4) as f32 * (1. / 15.),
            shade: 1.,
        }
    }
    pub fn mix(self, b: Self, t: f32) -> Self {
        Self {
            point: self.point.mix(b.point, t),
            normal: self.normal.mix(b.normal, t).unit(),
            comb: self.comb.mix(b.comb, t).unit(),
            tension: self.tension + (b.tension - self.tension) * t,
            fold: self.fold + (b.fold - self.fold) * t,
            shade: 1.,
        }
    }
}

pub(super) struct SurfaceSample {
    pub frame: usize,
    data: &'static [[u8; 11]],
}

pub(super) struct Joint {
    pub name: &'static str,
    head: V,
    tail: V,
}

#[derive(Default, Clone, Copy)]
pub(super) struct Detail {
    pub point: V,
    pub normal: V,
    pub color: V,
    pub joint: u8,
    pub kind: u8,
}

#[derive(Clone, Copy)]
pub(super) struct Sheen {
    pub strength: f32,
    pub fraction: f32,
    pub roughness: f32,
    pub tension: f32,
    pub plum: V,
    pub violet: V,
}

pub(super) struct Model {
    pub starts: [usize; 11],
    pub fps: usize,
    pub head: usize,
    pub sheen: Sheen,
    pub joints: Vec<Joint>,
    pub poses: Vec<Transform>,
    pub base: Vec<Base>,
    pub triangles: Vec<Face>,
    pub roots: &'static [[u8; 16]],
    pub detail: Vec<Detail>,
    pub features: Vec<Face>,
    pub preview: (Vec<Detail>, Vec<Face>),
    pub strands: Vec<&'static [u8]>,
    pub shapes: Vec<SurfaceSample>,
}

struct Reader(&'static [u8]);

impl Reader {
    fn take(&mut self, n: usize) -> &'static [u8] {
        let (data, rest) = self.0.split_at(n);
        self.0 = rest;
        data
    }
    fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.take(2).try_into().unwrap())
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn scalar(&mut self) -> f32 {
        f32::from_bits(self.u32())
    }
    fn vector(&mut self) -> V {
        V(self.scalar(), self.scalar(), self.scalar())
    }
    fn faces(&mut self, n: usize) -> Vec<Face> {
        (0..n)
            .map(|_| [self.u16(), self.u16(), self.u16()])
            .collect()
    }
}

impl Model {
    pub fn get() -> &'static Model {
        static DATA: OnceLock<Model> = OnceLock::new();
        DATA.get_or_init(|| Self::read(include_bytes!("../lynx.bin")))
    }

    fn read(data: &'static [u8]) -> Self {
        let mut r = Reader(data);
        assert_eq!(r.take(4), b"LYX5");
        let bones = usize::from(r.u16());
        let fps = usize::from(r.u16());
        let starts = std::array::from_fn(|_| usize::from(r.u16()) - 1);
        let sheen = Sheen {
            strength: r.scalar(),
            fraction: r.scalar(),
            roughness: r.scalar(),
            tension: r.scalar(),
            plum: r.vector(),
            violet: r.vector(),
        };
        let [nv, nt, nr, nd, nf, ns, nk] = std::array::from_fn(|_| r.u32() as usize);
        let joints: Vec<_> = (0..bones)
            .map(|_| {
                let name = r.take(64).split(|&v| v == 0).next().unwrap();
                Joint {
                    name: std::str::from_utf8(name).unwrap(),
                    head: r.vector(),
                    tail: r.vector(),
                }
            })
            .collect();
        let poses = (0..bones * starts[10])
            .map(|_| {
                let a = r.vector();
                let x = r.scalar();
                let b = r.vector();
                let y = r.scalar();
                let c = r.vector();
                let z = r.scalar();
                Transform {
                    rows: [a, b, c],
                    offset: V(x, y, z),
                }
            })
            .collect();
        let base = r
            .take(nv * 6)
            .as_chunks::<6>()
            .0
            .iter()
            .map(|p| Base {
                color: V::rgb(p),
                depth: p[3] as f32 / 5000.,
                silver: p[4] as f32,
                warmth: p[5] as f32 / 255.,
            })
            .collect();
        let triangles = r.faces(nt);
        let roots = r.take(nr * 16).as_chunks::<16>().0;
        let detail: Vec<_> = r
            .take(nd * 13)
            .as_chunks::<13>()
            .0
            .iter()
            .map(|p| Detail {
                point: V::packed(p, 1. / 32767.),
                normal: V::oct(p[6], p[7]),
                color: V::rgb(&p[8..]),
                joint: p[11],
                kind: p[12],
            })
            .collect();
        let features = r.faces(nf);
        let strands = (0..ns)
            .map(|_| {
                let count = [3, 5, 9][r.0[2] as usize];
                r.take(12 + count * 6)
            })
            .collect();
        let frames: Vec<_> = (0..nk).map(|_| usize::from(r.u16()) - 1).collect();
        let shapes = frames
            .into_iter()
            .map(|frame| SurfaceSample {
                frame,
                data: r.take(nv * 11).as_chunks::<11>().0,
            })
            .collect();
        assert!(r.0.is_empty());
        let head = joints.iter().position(|j| j.name == "head").unwrap();
        let preview = reduce_detail(&detail, &features);
        Self {
            preview,
            starts,
            fps,
            head,
            sheen,
            joints,
            poses,
            base,
            triangles,
            roots,
            detail,
            features,
            strands,
            shapes,
        }
    }

    pub fn transforms(&self, frame: usize) -> &[Transform] {
        let n = self.joints.len();
        &self.poses[n * frame..][..n]
    }

    pub fn joint(&self, frame: usize, name: &str) -> Option<[[f32; 3]; 2]> {
        let index = self.joints.iter().position(|b| b.name == name)?;
        let bone = &self.joints[index];
        let m = self.transforms(frame)[index];
        Some([m.apply(bone.head).array(), m.apply(bone.tail).array()])
    }

    pub fn surface(&self, frame: usize, skin: &mut Vec<Skin>) {
        let index = self.shapes.partition_point(|a| a.frame < frame);
        let b = &self.shapes[index];
        skin.clear();
        if b.frame == frame {
            skin.extend(b.data.iter().map(Skin::read));
        } else {
            let a = &self.shapes[index - 1];
            let t = (frame - a.frame) as f32 / (b.frame - a.frame) as f32;
            skin.extend(
                a.data
                    .iter()
                    .zip(b.data)
                    .map(|(a, b)| Skin::read(a).mix(Skin::read(b), t)),
            );
        }
    }
}

impl Detail {
    fn region(&self) -> (u8, u8, u8, i16, i16, i16) {
        let grid = match self.kind {
            0 => 0.00193,
            1 => 0.00484,
            2 => 0.00233,
            3 => 0.00187,
            _ => 0.00157,
        };
        let p = self.point * (1. / grid);
        let band = match self.kind {
            1 => 0,
            4 => u8::from(self.color.0 < 65.),
            _ => (self.color.0 / 101.) as u8,
        };
        (
            self.kind,
            self.joint,
            band,
            p.0.round() as i16,
            p.1.round() as i16,
            p.2.round() as i16,
        )
    }
}

fn reduce_detail(vertices: &[Detail], faces: &[Face]) -> (Vec<Detail>, Vec<Face>) {
    let mut cells = std::collections::HashMap::new();
    let mut result: Vec<Detail> = Vec::new();
    let mut counts = Vec::new();
    let map: Vec<u16> = vertices
        .iter()
        .map(|v| {
            let index = *cells.entry(v.region()).or_insert_with(|| {
                let slot = result.len();
                result.push(Detail {
                    joint: v.joint,
                    kind: v.kind,
                    ..Detail::default()
                });
                counts.push(0.0);
                slot
            });
            let row = &mut result[index];
            row.normal = row.normal + v.normal;
            row.point = row.point + v.point;
            row.color = row.color + v.color;
            counts[index] += 1.;
            index as u16
        })
        .collect();
    for (v, n) in result.iter_mut().zip(counts) {
        v.point = v.point * (1. / n);
        v.normal = v.normal.unit();
        v.color = v.color * (1. / n);
    }
    let polygons = faces
        .iter()
        .filter_map(|f| {
            let [a, b, c] = f.map(|index| map[usize::from(index)]);
            (a != b && b != c && c != a).then_some([a, b, c])
        })
        .collect();
    (result, polygons)
}
