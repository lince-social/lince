//! CPU change gate, connected foreground components, overlap tracking and deterministic rules.
//! Frame loading and expensive verification are callbacks, invoked only after admission.
use std::collections::BTreeMap;
const W: usize = 32;
const H: usize = 24;
#[derive(Clone, Copy, Debug)]
pub struct Box2 {
    pub lo: [f32; 2],
    pub hi: [f32; 2],
}
impl Box2 {
    fn centre(self) -> [f32; 2] {
        std::array::from_fn(|i| (self.lo[i] + self.hi[i]) * 0.5)
    }
    fn overlap(self, b: Self) -> f32 {
        let d = |i: usize| (self.hi[i].min(b.hi[i]) - self.lo[i].max(b.lo[i])).max(0.);
        let inter = d(0) * d(1);
        let area = |b: Self| (b.hi[0] - b.lo[0]) * (b.hi[1] - b.lo[1]);
        inter / (area(self) + area(b) - inter).max(1e-9)
    }
}
#[derive(Clone, Copy, Debug)]
pub enum Predicate {
    Zone(Box2),
    CrossX(f32),
    Present,
    Count(usize),
    Dwell { zone: Box2, ms: u64 },
}
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub at_ms: u64,
    pub domain: String,
    pub confidence: f32,
    pub count: usize,
}
#[derive(Debug, Default)]
pub struct Stats {
    pub decoded: u64,
    pub detections: u64,
    pub confirmations: u64,
    pub incomparable: u64,
    pub skipped: u64,
}
#[derive(Clone, Copy, Debug)]
struct Track {
    rect: Box2,
    x: f32,
    velocity: f32,
    entered: Option<u64>,
}
#[derive(Debug)]
pub struct Watch {
    pub stats: Stats,
    predicate: Predicate,
    cadence: u64,
    budget: u64,
    last: Option<(String, u64)>,
    running: bool,
    reference: Option<Vec<f32>>,
    tracks: Vec<Track>,
    active: bool,
}
impl Watch {
    pub fn new(
        predicate: Predicate,
        cadence_ms: u64,
        max_confirmations: u64,
    ) -> Result<Self, String> {
        let zone = |z: Box2| (0..2).all(|i| z.lo[i] >= 0. && z.hi[i] <= 1. && z.lo[i] < z.hi[i]);
        let ok = match predicate {
            Predicate::Zone(z) | Predicate::Dwell { zone: z, .. } => zone(z),
            Predicate::CrossX(x) => (0.0..=1.).contains(&x),
            Predicate::Count(n) => n > 0,
            Predicate::Present => true,
        };
        if !ok || cadence_ms < 50 {
            return Err("Invalid predicate or cadence (minimum 50 ms)".into());
        }
        Ok(Self {
            stats: Stats::default(),
            predicate,
            cadence: cadence_ms,
            budget: max_confirmations,
            last: None,
            running: true,
            reference: None,
            tracks: Vec::new(),
            active: false,
        })
    }
    pub fn stop(&mut self) {
        self.running = false;
        self.reference = None;
        self.tracks.clear()
    }
    pub fn push(
        &mut self,
        domain: &str,
        at: u64,
        decode: impl FnOnce() -> Result<Vec<u8>, String>,
        mut confirm: Option<&mut dyn FnMut() -> Result<f32, String>>,
    ) -> Result<Option<Event>, String> {
        if !self.running {
            return Ok(None);
        }
        if let Some((clock, last)) = &self.last {
            if clock != domain || at < *last {
                self.stats.incomparable += 1;
                return Ok(None);
            }
            if at - last < self.cadence {
                self.stats.skipped += 1;
                return Ok(None);
            }
        }
        if domain.is_empty() {
            return Err("Specify the capture clock domain".into());
        }
        let frame = decode()?;
        if frame.len() != W * H {
            return Err("Detector expects 32×24 luma".into());
        }
        self.stats.decoded += 1;
        self.last = Some((domain.to_owned(), at));
        let mean = frame.iter().map(|x| f32::from(*x)).sum::<f32>() / (W * H) as f32;
        let sd = (frame
            .iter()
            .map(|x| (f32::from(*x) - mean).powi(2))
            .sum::<f32>()
            / (W * H) as f32)
            .sqrt()
            .max(8.);
        let current = frame
            .into_iter()
            .map(|c| (f32::from(c) - mean) / sd)
            .collect::<Vec<_>>();
        let Some(reference) = &self.reference else {
            self.reference = Some(current);
            return Ok(None);
        };
        let mut mask: Vec<bool> = current
            .iter()
            .zip(reference)
            .map(|(c, r)| (c - r).abs() > 1.)
            .collect();
        let mut boxes = Vec::new();
        if mask.iter().filter(|&&v| v).count() >= 4 {
            self.stats.detections += 1;
            for i in 0..mask.len() {
                if !mask[i] {
                    continue;
                }
                mask[i] = false;
                let mut todo = vec![i];
                let (mut lo, mut hi, mut n) = ([W, H], [0, 0], 0);
                while let Some(at) = todo.pop() {
                    let (x, y) = (at % W, at / W);
                    n += 1;
                    lo = [lo[0].min(x), lo[1].min(y)];
                    hi = [hi[0].max(x + 1), hi[1].max(y + 1)];
                    for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                        let (a, b) = (x as isize + dx, y as isize + dy);
                        if a >= 0 && b >= 0 && a < W as isize && b < H as isize {
                            let j = b as usize * W + a as usize;
                            if mask[j] {
                                mask[j] = false;
                                todo.push(j)
                            }
                        }
                    }
                }
                if n >= 4 {
                    boxes.push(Box2 {
                        lo: [lo[0] as f32 / W as f32, lo[1] as f32 / H as f32],
                        hi: [hi[0] as f32 / W as f32, hi[1] as f32 / H as f32],
                    })
                }
            }
        }
        let mut old = std::mem::take(&mut self.tracks);
        let mut passed = match self.predicate {
            Predicate::Count(n) => boxes.len() >= n,
            _ => false,
        };
        for b in &boxes {
            let [x, y] = b.centre();
            let best = old
                .iter()
                .enumerate()
                .map(|(i, t)| (i, t.rect.overlap(*b)))
                .max_by(|a, b| a.1.total_cmp(&b.1));
            let prev = best.filter(|p| p.1 > 0.1).map(|(i, _)| old.swap_remove(i));
            let mut tr = Track {
                rect: *b,
                x,
                velocity: 0.,
                entered: None,
            };
            if let Some(p) = prev {
                let estimate = p.x + p.velocity;
                let error = x - estimate;
                tr.x = estimate + 0.8 * error;
                tr.velocity = p.velocity + 0.2 * error;
                tr.entered = p.entered
            }
            match self.predicate {
                Predicate::Present => passed = true,
                Predicate::Count(_) => {}
                Predicate::CrossX(line) => {
                    passed |= prev.is_some_and(|p| (p.x < line) != (tr.x < line))
                }
                Predicate::Zone(z) | Predicate::Dwell { zone: z, .. } => {
                    if x >= z.lo[0] && x <= z.hi[0] && y >= z.lo[1] && y <= z.hi[1] {
                        let start = *tr.entered.get_or_insert(at);
                        passed |= match self.predicate {
                            Predicate::Dwell { ms, .. } => at - start >= ms,
                            _ => true,
                        }
                    } else {
                        tr.entered = None
                    }
                }
            }
            self.tracks.push(tr)
        }
        let rising = passed && !self.active;
        self.active = passed;
        if !rising {
            return Ok(None);
        }
        let confidence = if let Some(verify) = &mut confirm {
            if self.stats.confirmations >= self.budget {
                return Ok(None);
            }
            self.stats.confirmations += 1;
            let score = verify()?;
            if !(0.0..=1.).contains(&score) {
                return Err("Invalid confirmation confidence".into());
            }
            if score < 0.5 {
                return Ok(None);
            }
            score
        } else {
            1.
        };
        Ok(Some(Event {
            at_ms: at,
            domain: domain.into(),
            confidence,
            count: boxes.len(),
        }))
    }
}
/// A frame-time join reports partial coverage; unrelated clocks cannot supply a joint event.
pub fn coverage(
    required: &[String],
    samples: &BTreeMap<String, (String, u64)>,
    clock: &str,
    at: u64,
    skew: u64,
) -> Vec<String> {
    required
        .iter()
        .filter(|name| {
            !samples
                .get(*name)
                .is_some_and(|(d, t)| d == clock && at.abs_diff(*t) <= skew)
        })
        .cloned()
        .collect()
}
/// Real camera tap. Dropping it releases the shared acquisition's recognizer demand.
#[derive(Debug)]
pub struct CameraWatch {
    tap: Option<crate::camera::Frames>,
    pub watch: Watch,
}
impl CameraWatch {
    pub fn start(camera: &crate::camera::Camera, watch: Watch) -> std::io::Result<Self> {
        Ok(Self {
            tap: Some(camera.frames([W as u32, H as u32], None)?),
            watch,
        })
    }
    pub fn stop(&mut self) {
        self.tap.take();
        self.watch.stop()
    }
    pub fn poll(
        &mut self,
        domain: &str,
        confirm: Option<&mut dyn FnMut() -> Result<f32, String>>,
    ) -> Result<Option<Event>, String> {
        let Some(tap) = &self.tap else {
            return Ok(None);
        };
        let Some(f) = tap.take() else { return Ok(None) };
        let result = self.watch.push(
            domain,
            f.at / 1_000_000,
            || {
                Ok(f.rgb
                    .chunks_exact(3)
                    .map(|c| {
                        ((77 * u32::from(c[0]) + 150 * u32::from(c[1]) + 29 * u32::from(c[2])) >> 8)
                            as u8
                    })
                    .collect())
            },
            confirm,
        );
        tap.give_back(f);
        result
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hour_replay_is_deterministic_and_stopped_work_is_zero() {
        fn run() -> (Vec<Event>, u64) {
            let mut w = Watch::new(Predicate::Present, 1000, 8).unwrap();
            let mut e = Vec::new();
            let mut calls = 0;
            for tick in 0..3600 {
                let mut confirm = || {
                    calls += 1;
                    Ok(0.9)
                };
                if let Some(hit) = w
                    .push(
                        "A",
                        tick * 1000,
                        || {
                            let mut im = vec![20; W * H];
                            if tick == 7 {
                                im[..8].fill(220)
                            }
                            Ok(im)
                        },
                        Some(&mut confirm),
                    )
                    .unwrap()
                {
                    e.push(hit)
                }
            }
            w.stop();
            assert_eq!(
                w.push("A", 4_000_000, || panic!("decoded after stop"), None)
                    .unwrap(),
                None
            );
            (e, calls)
        }
        let r = run();
        assert_eq!(r, run());
        assert_eq!(r.1, 1);
        assert_eq!(r.0[0].at_ms, 7000);
    }
}
