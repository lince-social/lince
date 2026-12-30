use super::math::{V, ramp, smooth};
use super::model::{Model, Sheen, Skin};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) enum Framing {
    #[default]
    Animal,
    Head,
}

#[derive(Clone, Copy)]
pub(super) struct Camera {
    pub right: V,
    pub up: V,
    pub eye: V,
    pub focus: V,
    pub light: V,
    pub scale: f32,
    pub distance: f32,
    pub center: f32,
}

impl Camera {
    pub fn new(
        model: &Model,
        frame: usize,
        yaw: f32,
        pitch: f32,
        light: f32,
        side: usize,
        framing: Framing,
    ) -> Self {
        let (s, c) = yaw.sin_cos();
        let (a, b) = pitch.sin_cos();
        let (x, y) = light.sin_cos();
        let right = V(c, s, 0.);
        let eye = V(s * b, -c * b, a);
        let up = V(-s * a, c * a, b);
        let (focus, span) = match framing {
            Framing::Animal => frame_size(model, frame),
            Framing::Head => {
                let head = model.head;
                let target = model.transforms(frame)[head].apply(V(0., -0.491, 0.638));
                (target, 0.602)
            }
        };
        Self {
            right,
            up,
            eye,
            focus,
            light: V(x * 0.763, -y * 0.763, 0.646),
            scale: side as f32 / span,
            distance: span * 4.17,
            center: (side as f32 - 1.) * 0.5,
        }
    }

    #[inline]
    pub fn project(self, world: V) -> V {
        let d = world - self.focus;
        let depth = self.eye.dot(d);
        let zoom = self.scale * self.distance / (self.distance - depth);
        V(
            self.center + self.right.dot(d) * zoom,
            self.center - self.up.dot(d) * zoom,
            depth,
        )
    }

    pub fn visible(self, point: V, margin: f32) -> bool {
        (point.0 - self.center)
            .abs()
            .max((point.1 - self.center).abs())
            <= self.center + margin
    }

    pub fn diffuse(self, n: V) -> f32 {
        let sky = 0.84 + 0.102 * n.2;
        let key = 0.207 * self.light.dot(n).max(0.);
        let silk = 0.049 * (1. - n.dot(self.eye).abs());
        sky + key + silk
    }

    pub fn hair_light(self, p: V, n: V, d: V, fold: f32) -> f32 {
        let reflected = 1. - self.light.dot(d).powi(2);
        self.diffuse(n)
            * (0.952 + 0.139 * reflected)
            * (0.776 + 0.224 * smooth(p.2, 0., 0.056))
            * (1. - 0.191 * fold)
    }

    pub fn detail_light(self, p: V, n: V, kind: u8, tint: V) -> V {
        let diffuse = self.diffuse(n);
        let reflected = (self.light + self.eye).unit();
        let eye = kind == 4;
        if eye {
            let spot = n.dot(reflected).max(0.).powi(486);
            let gloss = 0.098 * (1. - n.dot(self.eye).abs()).powi(2);
            let iris = tint * (0.879 + 0.173 * diffuse);
            return iris + V(217., 231., 255.) * (0.73 * spot + gloss);
        }
        let glaze = match kind {
            2 => n.dot(reflected).max(0.).powi(64) * 12.,
            3 => n.dot(reflected).max(0.).powi(36) * 19.,
            _ => 0.,
        };
        tint * (diffuse * (0.904 + 0.096 * smooth(p.2, 0.01, 0.131))) + V(glaze, glaze, glaze)
    }
}

fn frame_size(m: &Model, index: usize) -> (V, f32) {
    let n = index + 1;
    let p = n as f32;
    let jump = smooth(p, 166., 181.) * smooth(p, 204., 190.);
    let curl = smooth(p, 201., 233.) * smooth(p, 344., 311.);
    let sit = smooth(p, 345., 370.) * smooth(p, 406., 396.);
    let reach = smooth(p, 406., 424.) * smooth(p, 450., 433.);
    let strike = smooth(p, 145., 153.) * smooth(p, 168., 159.);
    let side = m.starts[7] as f32;
    let rising = smooth(p, side, side + 34.);
    let snow = smooth(p, 450., 465.) * smooth(p, 595., 578.);
    let fold = smooth(p, 379., 392.) * smooth(p, 404., 395.);
    let z = 0.435 + 0.245 * jump - 0.176 * curl + 0.092 * sit + 0.366 * reach
        - 0.022 * snow
        - 0.056 * strike;
    let y = -0.057 + 0.101 * sit - 0.049 * strike - 0.013 * curl;
    let span = 1.477 + 0.593 * jump + 0.123 * curl - 0.079 * sit
        + 0.365 * reach
        + 0.093 * fold
        + 0.111 * snow
        + 0.211 * strike;
    (V(0., y, z), span + 0.061 * rising * reach)
}

pub(super) fn weighted(skin: &[Skin], v: [u16; 3], guide: &[u8; 16]) -> Skin {
    let [a, b, c] = v.map(|i| skin[usize::from(i)]);
    let x = guide[2] as f32 * (1. / 255.);
    let y = guide[3] as f32 * (1. / 255.);
    let z = 1. - x - y;
    Skin {
        point: a.point * x + b.point * y + c.point * z,
        normal: a.normal * x + b.normal * y + c.normal * z,
        comb: a.comb * x + b.comb * y + c.comb * z,
        tension: a.tension * x + b.tension * y + c.tension * z,
        fold: a.fold * x + b.fold * y + c.fold * z,
        shade: a.shade * x + b.shade * y + c.shade * z,
    }
}

impl Sheen {
    pub fn reflection(
        self,
        n: V,
        t: V,
        camera: Camera,
        guide: &[u8; 16],
        tension: f32,
        seed: f32,
    ) -> (V, f32) {
        if self.strength <= 0. || seed >= self.fraction {
            return (V::default(), 0.);
        }
        let facing = n.dot(camera.eye);
        let gate = ramp(facing, -0.018, 0.137) * ramp(camera.light.dot(n), -0.354, 0.448);
        if gate <= 0. {
            return (V::default(), 0.);
        }
        let macro_direction = guide[9] as i8 as f32 / 49.;
        let islands = guide[8] as i8 as f32 / 49.;
        let scatter = ramp(
            0.614 * islands + 0.536 * macro_direction + self.tension * tension,
            -0.132,
            0.878,
        );
        let angle = 5.131 * t.dot(camera.eye)
            + 3.817 * n.cross(camera.eye).dot(t)
            + 1.12 * macro_direction
            + 1.183 * facing;
        let bandwidth = (self.roughness * (2.94 + 0.71 * seed)).max(0.035);
        let aperture = ramp((angle - 0.42).cos(), 1. - bandwidth, 0.974);
        let offset = -0.107 + 0.231 * seed + 0.066 * (guide[7] as i8 as f32 / 89.);
        let incidence = (camera.light.dot(t) + camera.eye.dot(t)) * 0.5 - offset;
        let width = 0.136 + self.roughness * (0.775 + 0.444 * seed);
        let lobe = 1. / (1. + (incidence / width).powi(2));
        let tint = self.plum.mix(self.violet, ramp(angle.sin(), -0.493, 1.));
        let weight = gate * aperture.sqrt() * scatter * self.strength * (0.487 + 0.553 * lobe);
        (tint.map(f32::sqrt) * (159. + 73. * lobe), weight)
    }
}

pub(super) fn frost(value: f32, warm: f32) -> V {
    V(
        value * (1.023 + 0.022 * warm),
        value * 0.995,
        value * (1.028 - 0.052 * warm),
    )
}

pub(super) fn salt(index: usize) -> u32 {
    let mut q = (index as u32)
        .wrapping_mul(0x9e37_79b9)
        .wrapping_add(0x1478_d4bf);
    q = (q ^ (q >> 15)).wrapping_mul(0x85eb_ca6b);
    q ^ (q >> 16)
}
