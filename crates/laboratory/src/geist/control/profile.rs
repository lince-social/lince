//! Explicit profiling on the target CPU. Nothing here grants authority or
//! predicts a result on a different machine. Time includes mapping, inference
//! and decoding, with the owner's effect and the renderer excluded.
use super::{Command, Controller, Deployment, Feature, Mode, Schema, store::Snapshot};
use serde::{Deserialize, Serialize};
use std::time::Instant;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Profile {
    pub prepare_ns: u64,
    pub samples: usize,
    pub median_ns: u64,
    pub p95_ns: u64,
    pub worst_ns: u64,
    pub late: usize,
    pub period_ns: u64,
}

struct Frozen<'a>(&'a Snapshot);
impl Feature for Frozen<'_> {
    fn schema(&self) -> Result<Schema, String> {
        self.0.schema()
    }
    fn identity(&self) -> Option<&str> {
        Some(&self.0.schema.identity)
    }
    fn stamp(&self) -> Option<u64> {
        Some(self.0.schema.revision)
    }
    fn read(&self, i: usize) -> Option<f64> {
        self.0.read(i)
    }
    fn apply(&mut self, _: &[Command]) -> Result<(), String> {
        Err("Observation-only measurement".into())
    }
    fn release(&mut self) -> Result<(), String> {
        Ok(())
    }
}

fn elapsed(start: Instant) -> u64 {
    start.elapsed().as_nanos().try_into().unwrap_or(u64::MAX)
}

pub fn measure(
    d: &Deployment,
    snapshot: &Snapshot,
    samples: usize,
    stop: impl Fn() -> bool,
) -> Result<Profile, String> {
    if !(1..=4096).contains(&samples) {
        return Err("Profile requires 1 to 4096 samples".into());
    }
    let mut view = Frozen(snapshot);
    let period_ns = d.binding.period_ns;
    let start = Instant::now();
    let mut c = Controller::new(d, &view, Mode::Shadow)?;
    let prepare_ns = elapsed(start);
    let mut times = Vec::with_capacity(samples);
    let mut late = 0;
    for i in 0..=samples {
        if stop() {
            return Err("Profiling cancelled".into());
        }
        let t = (i as u64)
            .checked_mul(period_ns)
            .ok_or("Profile clock overflow")?;
        let start = Instant::now();
        std::hint::black_box(c.tick(&mut view, t)?);
        std::hint::black_box(c.output());
        if i > 0 {
            let ns = elapsed(start);
            times.push(ns);
            late += usize::from(ns > period_ns);
        }
    }
    times.sort_unstable();
    Ok(Profile {
        prepare_ns,
        samples,
        median_ns: times[(samples - 1) / 2],
        p95_ns: times[(samples * 95).div_ceil(100) - 1],
        worst_ns: times[samples - 1],
        late,
        period_ns,
    })
}
