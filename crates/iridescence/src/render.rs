use crate::{field::sample, *};
use rayon::prelude::*;
use std::{
    f64::consts::{PI, TAU},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU8, Ordering},
    },
};

#[derive(Clone)]
pub enum PixelMap {
    Square(usize),
    Surface(Arc<[u32]>),
    Pair(usize, Arc<[u32]>),
}
impl PixelMap {
    pub fn point([u, v]: [f32; 2]) -> u32 {
        let pack = |v: f32| (v.clamp(0., 1.) * 65535.).round() as u32;
        pack(u) | (pack(v) << 16)
    }
    pub fn count(&self) -> usize {
        match self {
            Self::Square(n) => n.saturating_mul(*n),
            Self::Surface(p) => p.len(),
            Self::Pair(n, p) => n.saturating_mul(*n).saturating_add(p.len()),
        }
    }
    fn position(&self, i: usize) -> [f32; 2] {
        let (n, points) = match self {
            Self::Square(n) => (*n, &[][..]),
            Self::Surface(p) => (0, p.as_ref()),
            Self::Pair(n, p) => (*n, p.as_ref()),
        };
        if i < n * n {
            [(i % n) as f32, (i / n) as f32].map(|x| (x + 0.5) * 2. / n as f32 - 1.)
        } else {
            let packed = points[i - n * n];
            [packed & 65535, packed >> 16].map(|x| x as f32 * (2. / 65535.) - 1.)
        }
    }
}

#[derive(Copy, Clone, Default)]
pub(super) struct Wave {
    pub strength: f32,
    pub phase: f32,
    pub kx: f32,
    pub ky: f32,
    pub sx: f32,
    pub sy: f32,
    pub bias: f32,
    pub falloff: f32,
}
#[derive(Copy, Clone, Default)]
pub(super) struct Dye {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub dx: f32,
    pub dy: f32,
    pub phase: f32,
    pub draw: f32,
    pub frequency: f32,
    pub polar: f32,
}
pub(super) struct Scene {
    pub seed: u32,
    pub coeffs: [f32; 23],
    pub waves: [Wave; COUNT],
    pub dyes: Vec<Dye>,
    pub draws: [f32; COUNT],
    pub indices: Vec<usize>,
    pub knots: Arc<[f32]>,
}
fn stream(seed: u32, drift: f64, salt: u32) -> impl FnMut() -> f64 {
    let s = seed.wrapping_add(drift.floor() as u32);
    let (mut a, mut b) = (s ^ salt, s.wrapping_add(1) ^ salt);
    move || {
        let x = random(&mut a);
        x + drift.fract() * (random(&mut b) - x)
    }
}
fn knots(seed: u32) -> Arc<[f32]> {
    static LAST: Mutex<Option<(u32, Arc<[f32]>)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap();
    if let Some((old, values)) = &*last
        && seed == *old
    {
        return values.clone();
    }
    let mut cursor = seed.wrapping_add(0x8395dcd7);
    let values: Arc<[f32]> = (0..65536)
        .map(|_| (random(&mut cursor) * 2. - 1.) as f32)
        .collect();
    *last = Some((seed, values.clone()));
    values
}
impl Scene {
    pub fn prepare(f: &Frame) -> Self {
        let mut rand = stream(f.seed, f.drift, 0xb2481a36);
        let mut local = stream(f.seed, f.drift, 0x91c25a28);
        let mut indices = Vec::with_capacity(COUNT);
        let mut draws = [0.; COUNT];
        let waves = std::array::from_fn(|i| {
            let w = &WEIGHTS[i];
            let draw = rand();
            draws[i] = draw as f32;
            let strength = if w.required <= f.colors.len() {
                (f.weights[i] as f64 * 0.01 * draw) as f32
            } else {
                0.
            };
            if strength != 0. {
                indices.push(i)
            }
            let angle = rand() * TAU;
            let frequency = PI * w.band as f64 * (0.64 + rand() * 0.88);
            let direction = local() * TAU;
            let scale = 1.65 + 3.16 * local();
            Wave {
                strength,
                phase: (rand() * TAU) as f32,
                kx: (angle.cos() * frequency) as f32,
                ky: (angle.sin() * frequency) as f32,
                sx: (scale * direction.cos()) as f32,
                sy: (scale * direction.sin()) as f32,
                bias: (local() * TAU) as f32,
                falloff: (w.gain as f64 / (1. + 0.11 * frequency * frequency)) as f32,
            }
        });
        let mut cursor = f.seed;
        let mut rand = || random(&mut cursor);
        let strength = |i: usize| waves[i].strength as f64;
        let symmetry = strength(SYMMETRY);
        let mirror = 1. - (-3.4 * symmetry.max(0.).powi(2)).exp();
        let shear = (2.6 * (-symmetry).max(0.)).tanh();
        let calm = 1. / (1. + 5. * (-strength(TURBULENCE)).max(0.));
        let angle = rand() * TAU;
        let offset = rand() * 0.59;
        let tilt = 0.77 + rand() * 0.63;
        let curl = if rand() > 0.5 { 1. } else { -1. };
        let phase = rand() * TAU + f.drift;
        let frequency = 1.6 + rand() * 4.4;
        let ridges = 10. + rand() * 18.;
        let focal = rand() * 0.46 - 0.23;
        let turn = rand() * TAU + 2.5 * (1.5 * strength(ROTATION)).tanh();
        let light = rand() * TAU + f.drift * 0.6 + 3.1 * (1.6 * strength(AZIMUTH)).tanh();
        let tint = rand() * TAU;
        let bearing = angle + 1.56 * (1.5 * strength(SLANT)).tanh();
        let coeffs = [
            mirror,
            shear,
            calm,
            angle.cos(),
            angle.sin(),
            offset,
            tilt,
            curl,
            phase,
            frequency,
            ridges,
            focal,
            turn.cos(),
            turn.sin(),
            light,
            light.cos(),
            light.sin(),
            5.6 + 4.8 * tilt,
            2.4 + 3.1 * offset,
            bearing.cos(),
            bearing.sin(),
            (-0.96 * (1.55 * strength(BRUSHWIDTH)).tanh()).exp(),
            (-0.98 * (1.55 * strength(LENGTH)).tanh()).exp(),
        ]
        .map(|x| x as f32);
        let dyes = f
            .colors
            .iter()
            .enumerate()
            .map(|(j, &color)| {
                let c = rgb(color).map(|n| n as f64 / 255.);
                let direction =
                    tint + TAU * (j as f64 + (rand() - 0.5) * 0.56) / f.colors.len() as f64;
                let m = c.into_iter().fold(0., f64::max);
                let [r, g, b] = c.map(|v| (v / (0.28 + 0.72 * m)).powf(2.1) as f32);
                Dye {
                    r,
                    g,
                    b,
                    dx: direction.cos() as f32,
                    dy: direction.sin() as f32,
                    phase: (rand() * TAU + f.drift * (j + 1) as f64 * 0.7) as f32,
                    draw: (0.52 + rand() * 0.48) as f32,
                    frequency: (1.7 + rand() * 2.4) as f32,
                    polar: (r - b) * 0.68 + (g - 0.5 * (r + b)) * 0.89,
                }
            })
            .collect();
        Self {
            seed: f.seed,
            coeffs,
            waves,
            dyes,
            draws,
            indices,
            knots: knots(f.seed),
        }
    }
    pub fn packed(&self, map: &PixelMap) -> Vec<f32> {
        let mut out = vec![
            f32::from_bits(match map {
                PixelMap::Square(n) | PixelMap::Pair(n, _) => *n as u32,
                _ => 0,
            }),
            f32::from_bits(map.count() as u32),
            f32::from_bits(self.dyes.len() as u32),
        ];
        out.extend(self.coeffs);
        for &Wave {
            strength,
            phase,
            kx,
            ky,
            sx,
            sy,
            bias,
            falloff,
        } in &self.waves
        {
            out.extend([strength, phase, kx, ky, sx, sy, bias, falloff])
        }
        for &Dye {
            r,
            g,
            b,
            dx,
            dy,
            phase,
            draw,
            frequency,
            polar,
        } in &self.dyes
        {
            out.extend([r, g, b, dx, dy, phase, draw, frequency, polar])
        }
        out.resize(26 + COUNT * 8 + 72, 0.);
        out.push(f32::from_bits(self.indices.len() as u32));
        out.extend(self.indices.iter().map(|&n| f32::from_bits(n as u32)));
        out.resize(26 + COUNT * 9 + 73, 0.);
        out
    }
}
static BACKEND: AtomicU8 = AtomicU8::new(0);
pub fn backend() -> &'static str {
    match BACKEND.load(Ordering::Relaxed) {
        1 => "GPU",
        2 => "CPU",
        _ => "Preparing",
    }
}
pub(super) fn cpu(s: &Scene, map: &PixelMap) -> Arc<[u8]> {
    static THREADS: OnceLock<rayon::ThreadPool> = OnceLock::new();
    let mut pixels = vec![0; map.count() * 4];
    let pool = THREADS.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(std::thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 6)))
            .build()
            .unwrap()
    });
    pool.install(|| {
        pixels.par_chunks_mut(4).enumerate().for_each(|(i, p)| {
            let [x, y] = map.position(i);
            p.copy_from_slice(&sample(s, x, y, None))
        })
    });
    pixels.into()
}
pub fn first_preview(f: &Frame) -> (usize, Arc<[u8]>) {
    const SIDE: usize = 96;
    (SIDE, cpu(&Scene::prepare(f), &PixelMap::Square(SIDE)))
}
pub fn render(f: &Frame, map: &PixelMap) -> Arc<[u8]> {
    if !(1..=4194304).contains(&map.count()) || !(1..=8).contains(&f.colors.len()) {
        return Arc::from([]);
    }
    let scene = Scene::prepare(f);
    if BACKEND.load(Ordering::Relaxed) != 2 {
        static GPU: OnceLock<Mutex<Option<gpu::Device>>> = OnceLock::new();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut gpu = GPU
                .get_or_init(|| Mutex::new(gpu::Device::open()))
                .lock()
                .ok()?;
            gpu.as_mut()?.render(&scene, map)
        }));
        if let Ok(Some(pixels)) = result {
            BACKEND.store(1, Ordering::Relaxed);
            return pixels;
        }
        BACKEND.store(2, Ordering::Relaxed);
    }
    cpu(&scene, map)
}
