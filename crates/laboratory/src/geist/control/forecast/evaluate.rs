use super::{BTreeMap, Request, Split, Transition};
use crate::geist::control::model::Prepared;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Errors {
    pub samples: u64,
    pub rmse: Vec<f64>,
    pub persistence_rmse: Vec<f64>,
    #[serde(default)]
    pub linear_rmse: Option<Vec<f64>>,
    #[serde(default)]
    pub event_recall: Option<f64>,
    pub misses: u64,
    pub false_events: u64,
    pub matched_events: u64,
    pub mean_timing_error_ns: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Horizon {
    pub steps: usize,
    pub validation: Option<Errors>,
    pub test: Option<Errors>,
    pub stress: Option<Errors>,
    /// Absolute residuals at the empirical 95th percentile on validation
    /// windows. These are diagnostics, not guaranteed safety bounds.
    pub radius: Option<Vec<f64>>,
    pub validation_episodes: usize,
}

struct Totals {
    count: u64,
    squared: Vec<f64>,
    baseline: Vec<f64>,
    linear: Option<Vec<f64>>,
    misses: u64,
    false_events: u64,
    matched: u64,
    timing: f64,
}

impl Totals {
    fn new(n: usize, linear: bool) -> Self {
        Self {
            count: 0,
            squared: vec![0.; n],
            baseline: vec![0.; n],
            linear: linear.then(|| vec![0.; n]),
            misses: 0,
            false_events: 0,
            matched: 0,
            timing: 0.,
        }
    }
    fn finish(self) -> Option<Errors> {
        if self.count == 0 {
            return None;
        }
        let rmse = |v: Vec<f64>| {
            v.into_iter()
                .map(|x| (x / self.count as f64).sqrt())
                .collect()
        };
        Some(Errors {
            samples: self.count,
            rmse: rmse(self.squared),
            persistence_rmse: rmse(self.baseline),
            linear_rmse: self.linear.filter(|v| v.iter().all(|x| x.is_finite())).map(rmse),
            event_recall: (self.matched + self.misses != 0)
                .then(|| self.matched as f64 / (self.matched + self.misses) as f64),
            misses: self.misses,
            false_events: self.false_events,
            matched_events: self.matched,
            mean_timing_error_ns: (self.matched > 0).then(|| self.timing / self.matched as f64),
        })
    }
}

pub(super) fn measure(
    request: &Request,
    machine: &mut Prepared,
    episodes: BTreeMap<u64, Vec<&Transition>>,
    splits: &BTreeMap<u64, Split>,
    stop: &impl Fn() -> bool,
) -> Result<Vec<Horizon>, String> {
    let data = &request.data;
    let n = data.schema.inputs.len();
    let linear = super::linear::Linear::fit(data, splits, stop)?;
    let mut reference = vec![0.; n];
    let mut residuals = vec![vec![Vec::new(); n]; request.horizon];
    let mut totals: Vec<[Totals; 3]> = (0..request.horizon)
        .map(|_| std::array::from_fn(|_| Totals::new(n, linear.is_some())))
        .collect();
    let mut counts = vec![0_usize; request.horizon];
    let mut input = Vec::with_capacity(data.width());
    let mut predicted = vec![0.; n];
    for (id, rows) in episodes {
        let split = match splits[&id] {
            Split::Train => return Err("Cannot evaluate training episodes".into()),
            Split::Validation => 0,
            Split::Test => 1,
            Split::Stress => 2,
        };
        if split == 0 {
            for n in counts.iter_mut().take(rows.len()) {
                *n += 1;
            }
        }
        // Recreate actual history once at each root. The open-loop branch
        // below never consumes later measurements as observations.
        machine.reset();
        let mut prior = machine.state().to_vec();
        for (start, root) in rows.iter().enumerate() {
            if stop() {
                return Err("Forecast cancelled".into());
            }
            machine.restore(&prior)?;
            predicted.copy_from_slice(&root.before);
            reference.copy_from_slice(&root.before);
            let (mut real_event, mut forecast_event) = (None, None);
            for (h, row) in rows[start..].iter().take(request.horizon).enumerate() {
                if h.is_multiple_of(64) && stop() {
                    return Err("Forecast cancelled".into());
                }
                input.clear();
                input.extend_from_slice(&predicted);
                data.append(&mut input, &row.applied, &row.events, row.duration_ns);
                machine.infer(&input, &mut predicted)?;
                if h == 0 {
                    prior.copy_from_slice(machine.state());
                }
                let t = &mut totals[h][split];
                if let Some(model) = &linear {
                    input[..n].copy_from_slice(&reference);
                    model.step(&input, &mut reference);
                    // Compare like for like. The ridge comparator receives
                    // the same fixed task inputs as the learned model.
                    for &i in &data.invariant_inputs {
                        reference[i] = input[i];
                    }
                }
                t.count += 1;
                for (j, (&y, &truth)) in predicted.iter().zip(&row.after).enumerate() {
                    let error = (y - truth).abs();
                    t.squared[j] += error * error;
                    t.baseline[j] += (root.before[j] - truth).powi(2);
                    if let Some(squared) = &mut t.linear {
                        squared[j] += (reference[j] - truth).powi(2);
                    }
                    if !t.squared[j].is_finite() || !t.baseline[j].is_finite() {
                        return Err("Forecast error exceeds numeric range".into());
                    }
                    if split == 0 {
                        residuals[h][j].push(error);
                    }
                }
                if let Some(event) = &request.event {
                    let when = row.at_ns + row.duration_ns;
                    if row.after[event.port] >= event.threshold {
                        real_event.get_or_insert(when);
                    }
                    if predicted[event.port] >= event.threshold {
                        forecast_event.get_or_insert(when);
                    }
                    match (real_event, forecast_event) {
                        (Some(a), Some(b)) => {
                            t.matched += 1;
                            t.timing += a.abs_diff(b) as f64;
                        }
                        (Some(_), None) => t.misses += 1,
                        (None, Some(_)) => t.false_events += 1,
                        _ => {}
                    }
                }
            }
        }
    }
    Ok(totals
        .into_iter()
        .zip(residuals)
        .enumerate()
        .map(|(i, ([validation, test, stress], columns))| {
            let radius = (validation.count > 0).then(|| {
                columns
                    .into_iter()
                    .map(|mut v| {
                        let index = (v.len() * 95).div_ceil(100) - 1;
                        *v.select_nth_unstable_by(index, f64::total_cmp).1
                    })
                    .collect()
            });
            Horizon {
                steps: i + 1,
                validation: validation.finish(),
                test: test.finish(),
                stress: stress.finish(),
                radius,
                validation_episodes: counts[i],
            }
        })
        .collect())
}
