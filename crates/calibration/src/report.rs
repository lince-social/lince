//! Run configuration and the JSON shape of a measured series.

use crate::gpu::Samples;
use crate::stats::{Fit, fit_line, summarize};
use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Cfg {
    /// Repetitions per data point after warm-up (at least 30 for reported numbers).
    pub reps: usize,
    pub warmup: usize,
    /// Smallest size of a sweep is chosen so that one pass takes at least this long on the GPU.
    pub min_ms: f64,
    pub dump_dir: Option<PathBuf>,
    /// CPU-heavy threads running while this set is measured (0, 1 or 4).
    pub load_threads: usize,
    pub quick: bool,
    pub font_path: String,
    pub only: Vec<String>,
    pub skip: Vec<String>,
    pub validate: bool,
    /// Directory holding the physics binaries built in the other configurations.
    pub physics_bin_dir: Option<PathBuf>,
    /// Passed to the physics binaries as `--only`: run only the scenarios whose id contains this text.
    pub physics_only: Option<String>,
}

impl Cfg {
    pub fn wants(&self, name: &str) -> bool {
        if self.skip.iter().any(|s| name.contains(s.as_str())) {
            return false;
        }
        self.only.is_empty() || self.only.iter().any(|s| name.contains(s.as_str()))
    }

    /// True when some test of the group (a name prefix such as "blur/") can run under the filters: the group is
    /// not skipped, and an `--only` pattern either names the whole group or a test inside it.
    pub fn wants_group(&self, group: &str) -> bool {
        if self.skip.iter().any(|s| group.contains(s.as_str())) {
            return false;
        }
        self.only.is_empty() || self.only.iter().any(|o| o.contains(group) || group.contains(o.as_str()))
    }
}

pub struct SeriesPoint {
    /// The sweep variable (layers, draws, copies, …).
    pub n: f64,
    /// Units of work at this size (pixels, primitives, …): the x of the fit.
    pub units: f64,
    pub samples: Samples,
}

/// A size sweep of one test under one condition.
pub struct Series {
    pub points: Vec<SeriesPoint>,
}

impl Series {
    pub fn gpu_fit(&self) -> Fit {
        let xs: Vec<f64> = self.points.iter().map(|p| p.units).collect();
        let ys: Vec<f64> = self.points.iter().map(|p| summarize(&p.samples.gpu_ns).median).collect();
        fit_line(&xs, &ys)
    }

    pub fn wall_fit(&self) -> Fit {
        let xs: Vec<f64> = self.points.iter().map(|p| p.units).collect();
        let ys: Vec<f64> = self.points.iter().map(|p| summarize(&p.samples.wall_ns).median).collect();
        fit_line(&xs, &ys)
    }

    /// Slope fitted through the p95 of each size instead of the median.
    pub fn gpu_fit_p95(&self) -> Fit {
        let xs: Vec<f64> = self.points.iter().map(|p| p.units).collect();
        let ys: Vec<f64> = self.points.iter().map(|p| summarize(&p.samples.gpu_ns).p95).collect();
        fit_line(&xs, &ys)
    }

    /// Slope fitted through the fastest repetition of each size: what the work costs when nothing else (another
    /// GPU client of the desktop session, a clock dip) disturbed the pass. Compared with the median slope it
    /// shows how much disturbance the medians carry.
    pub fn gpu_fit_min(&self) -> Fit {
        let xs: Vec<f64> = self.points.iter().map(|p| p.units).collect();
        let ys: Vec<f64> = self.points.iter().map(|p| summarize(&p.samples.gpu_ns).min).collect();
        fit_line(&xs, &ys)
    }

    pub fn median_gpu_ns(&self, i: usize) -> f64 {
        summarize(&self.points[i].samples.gpu_ns).median
    }

    pub fn to_json(&self, unit: &str) -> Value {
        let points: Vec<Value> = self
            .points
            .iter()
            .map(|p| {
                let mhz: Vec<f64> = p.samples.gt_mhz.iter().filter(|m| **m > 0).map(|m| *m as f64).collect();
                json!({
                    "n": p.n,
                    "units": p.units,
                    "gpu_ns": summarize(&p.samples.gpu_ns).to_json(),
                    "wall_ns": summarize(&p.samples.wall_ns).to_json(),
                    "submit_ns": summarize(&p.samples.submit_ns).to_json(),
                    "gt_act_mhz": if mhz.is_empty() { Value::Null } else { summarize(&mhz).to_json() },
                    "raw_gpu_ns": p.samples.gpu_ns,
                    "raw_wall_ns": p.samples.wall_ns,
                })
            })
            .collect();
        let g = self.gpu_fit();
        let w = self.wall_fit();
        json!({
            "unit": unit,
            "points": points,
            "fit_gpu_ns_per_unit": g.to_json(),
            "fit_gpu_p95_ns_per_unit": self.gpu_fit_p95().to_json(),
            "fit_gpu_min_ns_per_unit": self.gpu_fit_min().to_json(),
            "fit_wall_ns_per_unit": w.to_json(),
            "wall_over_gpu_slope": w.slope / g.slope,
        })
    }
}
