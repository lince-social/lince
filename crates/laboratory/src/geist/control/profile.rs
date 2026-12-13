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
    #[serde(default)]
    pub p99_ns: u64,
    #[serde(default)]
    pub batches: Vec<Batch>,
    pub worst_ns: u64,
    pub late: usize,
    pub period_ns: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Batch {
    pub controllers: usize,
    pub p99_ns: Option<u64>,
    pub worst_ns: Option<u64>,
    pub late: usize,
    pub refused: Option<String>,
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
    c.reserve_decisions((samples + 1) as u64)?;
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
    let mut batches = Vec::with_capacity(2);
    let mut batch_times = Vec::with_capacity(samples);
    let rank = (samples * 99).div_ceil(100) - 1;
    let mut work = 1;
    for controllers in [10, 100] {
        // Charge all private scratch, routing and recurrent state before
        // forking. Static weights remain shared between the activations.
        let mut batch = Batch {
            controllers,
            p99_ns: None,
            worst_ns: None,
            late: 0,
            refused: None,
        };
        let calls = (samples + 1) * (controllers + work);
        if let Err(e) = c.reserve_decisions(calls as u64) {
            batch.refused = Some(e);
        } else if c.fork_budget().saturating_mul(controllers) > 128 << 20 {
            batch.refused = Some("Profile copies exceed 128 MiB".into());
        } else {
            let mut group = Vec::with_capacity(controllers);
            for _ in 0..controllers {
                if stop() {
                    return Err("Profiling cancelled".into());
                }
                group.push(c.fork(&view, Mode::Shadow)?);
            }
            batch_times.clear();
            for i in 0..=samples {
                if stop() {
                    return Err("Profiling cancelled".into());
                }
                let t = i as u64 * period_ns;
                let start = Instant::now();
                for model in &mut group {
                    std::hint::black_box(model.tick(&mut view, t)?);
                    std::hint::black_box(model.output());
                }
                if i != 0 {
                    let ns = elapsed(start);
                    batch_times.push(ns);
                    batch.late += usize::from(ns > period_ns);
                }
            }
            batch_times.sort_unstable();
            batch.p99_ns = Some(batch_times[rank]);
            batch.worst_ns = batch_times.last().copied();
            work += controllers;
        }
        batches.push(batch);
    }
    Ok(Profile {
        prepare_ns,
        samples,
        median_ns: times[(samples - 1) / 2],
        p95_ns: times[(samples * 95).div_ceil(100) - 1],
        p99_ns: times[rank],
        batches,
        worst_ns: times[samples - 1],
        late,
        period_ns,
    })
}
