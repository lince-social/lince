mod field;
mod gpu;
mod render;
mod weights;
pub use render::{PixelMap, backend, first_preview, render};
use serde::{Deserialize, Serialize};
pub use weights::*;

pub const VERSION: u8 = 1;
pub const SCHEMA: &str = "lince.iridescence.v1";

#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Debug)]
pub struct Setting {
    pub value: i8,
    pub low: i8,
    pub high: i8,
    pub locked: bool,
}
impl Setting {
    pub fn set(&mut self, value: i8) {
        self.value = value.clamp(self.low, self.high);
    }
    pub fn range(&mut self, a: i8, b: i8) {
        self.low = a.min(b).clamp(-100, 100);
        self.high = a.max(b).clamp(-100, 100);
        self.set(self.value);
    }
    pub fn sweep(self) -> impl Iterator<Item = i8> {
        let center = self.value as i16;
        (0..=400_i16)
            .map(move |n| {
                if n % 2 == 1 {
                    center - (n + 1) / 2
                } else {
                    center + n / 2
                }
            })
            .filter(move |v| (self.low as i16..=self.high as i16).contains(v))
            .map(|v| v as i8)
    }
}
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub version: u8,
    pub seed: u32,
    pub drift: f64,
    pub colors: Vec<u32>,
    pub settings: Vec<Setting>,
    pub live: bool,
    pub tick_ms: u32,
    pub draw_ms: u32,
    pub max_move: u8,
}
impl Default for Recipe {
    fn default() -> Self {
        Self::seeded(fastrand::u32(..))
    }
}
impl Recipe {
    pub fn seeded(seed: u32) -> Self {
        let mut rng = fastrand::Rng::with_seed(seed as u64);
        Self {
            version: VERSION,
            seed,
            drift: 0.,
            colors: (0..4).map(|_| rng.u32(0..0x1000000)).collect(),
            settings: WEIGHTS
                .iter()
                .map(|w| Setting {
                    value: w.initial,
                    low: -100,
                    high: 100,
                    locked: false,
                })
                .collect(),
            live: false,
            tick_ms: 1000,
            draw_ms: 3000,
            max_move: 10,
        }
    }
    pub fn read(value: &serde_json::Value) -> Option<Self> {
        let r = serde_json::from_value::<Self>(value.clone()).ok()?;
        r.valid().then_some(r)
    }
    pub fn valid(&self) -> bool {
        self.version == VERSION
            && (0.0..=u32::MAX as f64).contains(&self.drift)
            && (1..=8).contains(&self.colors.len())
            && self.colors.iter().all(|c| *c <= 0xffffff)
            && self.settings.len() == COUNT
            && self
                .settings
                .iter()
                .all(|v| v.low >= -100 && v.high <= 100 && (v.low..=v.high).contains(&v.value))
            && self.tick_ms > 0
            && self.draw_ms > 0
            && (1..=200).contains(&self.max_move)
    }
    pub fn randomize(&mut self) {
        for s in &mut self.settings {
            if !s.locked {
                s.value = fastrand::i8(s.low..=s.high)
            }
        }
    }
    pub fn applied(mut self) -> Self {
        self.tick_ms = self.tick_ms.max(1000);
        self.draw_ms = self.draw_ms.max(3000);
        self
    }
    pub fn frame(&self) -> Frame {
        Frame {
            seed: self.seed,
            drift: self.drift,
            colors: self.colors.clone(),
            weights: std::array::from_fn(|i| self.settings[i].value as f32),
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub seed: u32,
    pub drift: f64,
    pub colors: Vec<u32>,
    pub weights: [f32; COUNT],
}
#[derive(Clone, PartialEq, Debug)]
pub struct Motion {
    pub targets: [Option<i8>; COUNT],
    pub tick: u64,
    pub draw: u64,
    rng: u32,
}
impl Motion {
    pub fn new(seed: u32) -> Self {
        Self {
            targets: [None; COUNT],
            tick: 0,
            draw: 0,
            rng: seed ^ 0x3a2971,
        }
    }
    pub fn active(&self) -> usize {
        self.targets.iter().flatten().count()
    }
    pub fn constrain(&mut self, r: &Recipe) {
        for (i, s) in r.settings.iter().enumerate() {
            if s.locked || WEIGHTS[i].required > r.colors.len() {
                self.targets[i] = None;
                continue;
            }
            if let Some(t) = self.targets[i] {
                let x = s.value as i16;
                let cap = i16::from(r.max_move);
                let end = (t.clamp(s.low, s.high) as i16).clamp(x - cap, x + cap) as i8;
                self.targets[i] = (end != s.value).then_some(end);
            }
        }
    }
    fn pick(&mut self, r: &Recipe) {
        for (i, s) in r.settings.iter().enumerate() {
            if s.locked
                || self.targets[i].is_some()
                || s.low == s.high
                || WEIGHTS[i].required > r.colors.len()
                || random(&mut self.rng) >= 0.01
            {
                continue;
            }
            let delta = 1 + (random(&mut self.rng) * r.max_move as f64) as i16;
            let positive = s.value == s.low || s.value != s.high && random(&mut self.rng) < 0.5;
            self.targets[i] = Some(
                (s.value as i16 + if positive { delta } else { -delta })
                    .clamp(s.low as i16, s.high as i16) as i8,
            );
        }
    }
    fn step(&mut self, r: &mut Recipe, n: u64) {
        if n == 0 {
            return;
        }
        for (s, d) in r.settings.iter_mut().zip(&mut self.targets) {
            if let Some(target) = *d {
                let remaining = target as i16 - s.value as i16;
                let amount = n.min(200) as i16;
                s.value = (s.value as i16 + remaining.clamp(-amount, amount)) as i8;
                if target == s.value {
                    *d = None
                }
            }
        }
    }
    pub fn advance(&mut self, r: &mut Recipe, ms: u64) {
        self.constrain(r);
        let mut left = ms;
        r.drift = (r.drift + ms as f64 / 240000.) % u32::MAX as f64;
        let draw = u64::from(r.draw_ms);
        let tick = u64::from(r.tick_ms);
        self.draw %= draw;
        while left > 0 {
            let d = left.min(draw - self.draw);
            self.tick += d;
            self.draw += d;
            left -= d;
            self.step(r, self.tick / tick);
            self.tick %= tick;
            if self.draw == draw {
                self.draw = 0;
                self.pick(r)
            }
        }
    }
    pub fn sample(&self, r: &Recipe) -> Frame {
        let mut f = r.frame();
        let fraction = (self.tick as f32 / r.tick_ms as f32).min(1.);
        for (x, t) in f.weights.iter_mut().zip(&self.targets) {
            if let Some(end) = t {
                *x += (*end as f32 - *x).clamp(-fraction, fraction)
            }
        }
        f
    }
}
fn random(cursor: &mut u32) -> f64 {
    *cursor = cursor.wrapping_add(0x6d2b79f5);
    let s = *cursor;
    let mut t = (s ^ (s >> 15)).wrapping_mul(s | 1);
    t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
    (t ^ (t >> 14)) as f64 / 4294967296.
}
pub fn from_rgb([r, g, b]: [u8; 3]) -> u32 {
    u32::from_be_bytes([0, r, g, b])
}
pub fn rgb(c: u32) -> [u8; 3] {
    let [_, r, g, b] = c.to_be_bytes();
    [r, g, b]
}

pub struct Probe {
    pub rgb: [u8; 4],
    pub local: [f32; COUNT],
    pub draws: [f32; COUNT],
    pub strengths: [f32; COUNT],
    pub shares: [f32; 8],
}
pub fn probe(f: &Frame, uv: [f32; 2]) -> Probe {
    let scene = render::Scene::prepare(f);
    let mut out = Probe {
        rgb: [0; 4],
        local: [0.; COUNT],
        draws: scene.draws,
        strengths: scene.waves.map(|w| w.strength),
        shares: [0.; 8],
    };
    let [u, v] = uv.map(|x| x.clamp(0., 1.) * 2. - 1.);
    out.rgb = field::sample(&scene, u, v, Some(&mut out));
    out
}
#[cfg(test)]
mod tests;
