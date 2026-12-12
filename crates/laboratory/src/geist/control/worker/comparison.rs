//! Find the exact decision boundary where two policies diverge, including
//! differences hidden by the decimated trajectories in a long comparison.
use super::{Config, Data, Model};
use crate::geist::control::{
    Controller, Decision, Feature, Mode,
    train::{Loss, winner},
    trial::Simulation,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pair {
    pub data: Data,
    pub config: Config,
    pub left: Model,
    pub right: Model,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Difference {
    pub episode: Option<u64>,
    pub at_ns: Option<u64>,
    pub row: usize,
    pub input: [Vec<f64>; 2],
    pub output: [Vec<f64>; 2],
    pub action: Option<[Vec<f64>; 2]>,
    pub decision: Option<[Decision; 2]>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PairReport {
    pub first_output: Option<Difference>,
    /// For classification, compare the winning legal class. For a simulator,
    /// compare decisions and effective levels after clipping and hold.
    pub first_action: Option<Difference>,
}

impl Pair {
    pub fn run(self, stop: impl Fn() -> bool) -> Result<PairReport, String> {
        let mut report = PairReport::default();
        let mut a = self.left.prepare()?;
        let mut b = self.right.prepare()?;
        let calls = match &self.data {
            Data::Examples(rows) => rows.len() as u64,
            Data::Simulation(p) => u64::from(p.goal.horizon),
        };
        let work = (a.requirements().work + b.requirements().work) as u64;
        if a.shape() != b.shape() || calls.saturating_mul(work) > 32_000_000_000 {
            return Err("Compared models differ in shape or exceed the paired work budget".into());
        }
        match self.data {
            Data::Examples(rows) => {
                self.config.validate_examples(&rows)?;
                if a.shape() != (rows[0].input.len(), rows[0].target.len()) {
                    return Err("Compared models differ from the labelled examples".into());
                }
                let mut x = vec![0.; a.shape().1];
                let mut y = vec![0.; x.len()];
                let mut order: Vec<_> = (0..rows.len()).collect();
                order.sort_unstable_by_key(|&i| (rows[i].episode, i));
                let mut episode = None;
                for i in order {
                    if stop() {
                        return Err("Comparison cancelled".into());
                    }
                    let row = &rows[i];
                    if episode != Some(row.episode) {
                        a.reset();
                        b.reset();
                        episode = Some(row.episode);
                    }
                    a.infer(&row.input, &mut x)?;
                    b.infer(&row.input, &mut y)?;
                    if x == y {
                        continue;
                    }
                    let mask = self.config.masks.get(i).map(Vec::as_slice);
                    let action = match self.config.loss {
                        Loss::Mse => None,
                        Loss::CrossEntropy => {
                            Some([vec![winner(&x, mask) as f64], vec![winner(&y, mask) as f64]])
                        }
                    };
                    let differs = action.as_ref().is_some_and(|[u, v]| u != v);
                    if differs || report.first_output.is_none() {
                        let frame = Difference {
                            episode,
                            at_ns: None,
                            row: i,
                            input: [row.input.clone(), row.input.clone()],
                            output: [x.clone(), y.clone()],
                            action,
                            decision: None,
                        };
                        report.first_output.get_or_insert_with(|| frame.clone());
                        if differs {
                            report.first_action = Some(frame);
                            break;
                        }
                        if self.config.loss == Loss::Mse {
                            break;
                        }
                    }
                }
            }
            Data::Simulation(p) => {
                drop((a, b));
                p.charge(2)?;
                let mut left = Simulation::new(&p, None)?;
                let mut right = left.clone();
                let schema = left.schema()?;
                let mut a = Controller::attach(&schema, &p.binding, &self.left, &left, Mode::Live)?;
                let mut b =
                    Controller::attach(&schema, &p.binding, &self.right, &right, Mode::Live)?;
                for i in 0..p.goal.horizon {
                    if stop() {
                        return Err("Comparison cancelled".into());
                    }
                    let now = left.now();
                    let da = a.tick(&mut left, now)?;
                    let db = b.tick(&mut right, now)?;
                    left.advance_until(&stop)?;
                    right.advance_until(&stop)?;
                    let differs = da != db || left.levels() != right.levels();
                    if differs || (report.first_output.is_none() && a.output() != b.output()) {
                        let frame = Difference {
                            episode: None,
                            at_ns: Some(now),
                            row: i as usize,
                            input: [a.input().to_vec(), b.input().to_vec()],
                            output: [a.output().to_vec(), b.output().to_vec()],
                            action: Some([left.levels().to_vec(), right.levels().to_vec()]),
                            decision: Some([da, db]),
                        };
                        report.first_output.get_or_insert_with(|| frame.clone());
                        if differs {
                            report.first_action = Some(frame);
                            break;
                        }
                    }
                }
                a.release(&mut left)?;
                b.release(&mut right)?;
            }
        }
        Ok(report)
    }
}
