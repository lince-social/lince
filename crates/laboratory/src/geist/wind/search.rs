//! Resolve once, then reserve exactly the reference and withheld integrations.
//! Hand-authored, tuned and searched pairs go through the same trial and observer.
use super::{
    Alternative, Comparison, Design, Digest, Gust, MS, Metrics, Mode, digest, grade, revision,
    trial,
};
use crate::geist::{
    encode,
    goals::{Action, Experiment, Method, Product, frontier},
    learning::karma::Controller,
};
use serde::{Deserialize, Serialize};

const RUN_STEPS: u64 = 15_000;
const GAINS: [[f64; 2]; 3] = [[2., 2.], [5., 3.], [9., 4.]];

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub mode: Mode,
    pub design: Design,
    pub gains: [f64; 2],
    /// Only an Open proposal may request a live change, in integer nanoseconds.
    pub change_ns: Option<u64>,
}

impl Mode {
    pub fn controlled(self) -> bool {
        matches!(self, Self::Motion | Self::Open)
    }
    pub fn redesigned(self) -> bool {
        matches!(self, Self::Design | Self::Open)
    }
}

impl Proposal {
    fn validate(self, grant: Digest) -> Result<(), String> {
        self.design.validate()?;
        if !self.mode.redesigned() && self.design != Design::default()
            || !self.mode.controlled() && self.gains != [0., 0.]
            || self.gains.iter().any(|v| !(0.0..=20.).contains(v))
            || self.change_ns.is_some() != (self.mode == Mode::Open)
            || self.mode.redesigned() && self.design == Design::default()
        {
            return Err("design, gains or timing disagree with the chosen wind branch".into());
        }
        if let Some(ns) = self.change_ns {
            if !ns.is_multiple_of(MS) {
                return Err("change must be on a decision boundary".into());
            }
            revision::Prepared::new(Design::default(), self.design, grant, ns / MS)?;
        }
        Ok(())
    }

    fn run(
        self,
        controller: Option<&Controller>,
        gust: Gust,
        grant: Digest,
    ) -> Result<Metrics, String> {
        let swap = self
            .change_ns
            .map(|ns| {
                revision::Prepared::new(Design::default(), self.design, grant, ns / MS)
                    .map(|revision| (revision, grant, ns / MS))
            })
            .transpose()?;
        let initial = if swap.is_some() {
            Design::default()
        } else {
            self.design
        };
        trial(
            initial,
            swap,
            gust,
            |shape, a, v, u| {
                let Some(controller) = controller else {
                    return 0.;
                };
                let moment = shape.force(u) * a.cos() * shape.model.length_m;
                // The same prepared decimal law is exported at adoption. An invalid
                // observation fails the trial instead of becoming a zero command.
                controller.torque(a, v, Some(moment)).unwrap_or(f64::NAN)
            },
            gust == Gust::Reference,
        )
    }
}

fn designs(mode: Mode) -> Vec<Design> {
    let original = Design::default();
    if !mode.redesigned() {
        return vec![original];
    }
    let mut choices = vec![
        Design {
            area_m2: 0.002,
            ..original
        },
        Design {
            area_m2: 0.004,
            ..original
        },
        Design {
            area_m2: 0.006,
            ..original
        },
        Design {
            screen_loss: 3.,
            ..original
        },
    ];
    let mut damped = original;
    damped.model.damping = 0.8;
    choices.push(damped);
    let mut shorter = damped;
    shorter.model.length_m = 0.8;
    shorter.area_m2 = 0.004;
    choices.push(shorter);
    if mode == Mode::Design {
        // Changing the fixed support or importing a different mass is a cold start.
        let mut dense = original;
        dense.model.mass_kg = 2.;
        dense.area_m2 = 0.005;
        choices.push(dense);
        choices.push(Design {
            pivot_m: [0.06, 0.08],
            ..damped
        });
    }
    choices
}

fn grid(mode: Mode, method: Method) -> Vec<Proposal> {
    let mut result = Vec::new();
    for design in designs(mode) {
        let gains: &[[f64; 2]] = if mode.controlled() {
            &GAINS
        } else {
            &[[0., 0.]]
        };
        for &gains in gains {
            result.push(Proposal {
                mode,
                design,
                gains,
                change_ns: (mode == Mode::Open).then_some(4000 * MS),
            });
            if method == Method::Direct {
                return result;
            }
        }
    }
    result
}

/// Opaque so admission and execution cannot silently use different grids.
pub struct Campaign {
    grant: Digest,
    observer: Digest,
    branches: Vec<Vec<Proposal>>,
}

impl Campaign {
    pub(crate) fn maximum_steps() -> u64 {
        static MAX: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
        *MAX.get_or_init(|| {
            [Mode::Passive, Mode::Motion, Mode::Design, Mode::Open]
                .into_iter()
                .map(|mode| grid(mode, Method::Search).len() as u64 + 2)
                .sum::<u64>()
                * RUN_STEPS
        })
    }

    pub fn resolve(task: &Experiment, authored: Option<Proposal>) -> Result<Self, String> {
        let draft = task.draft();
        if draft.methods.len() != 1
            || draft.products.iter().any(|p| {
                !matches!(
                    p,
                    Product::Design | Product::Karma | Product::Comparison | Product::Binding
                )
            })
        {
            return Err("choose one wind method and compatible outputs".into());
        }
        let method = *draft.methods.first().ok_or("choose a wind method")?;
        if !matches!(method, Method::Direct | Method::Tune | Method::Search) {
            return Err("unsupported wind method".into());
        }
        let grant = task.id()?;
        let can = |action| {
            task.offer()
                .actions
                .iter()
                .any(|op| op.action == action && task.allowed(op, task.offer()))
        };
        let needs_control =
            draft.products.contains(&Product::Binding) || draft.products.contains(&Product::Karma);
        let needs_design = draft.products.contains(&Product::Design);
        let allowed = |mode: Mode| {
            (!mode.controlled() || can(Action::Torque))
                && (!mode.redesigned() || can(Action::Redesign))
                && (!needs_control || mode.controlled())
                && (!needs_design || mode.redesigned())
                && (draft.products.contains(&Product::Comparison)
                    || (mode.controlled() == needs_control && mode.redesigned() == needs_design))
        };
        let mut branches = vec![grid(Mode::Passive, Method::Direct)];
        if let Some(pair) = authored {
            pair.validate(grant)?;
            if pair.mode == Mode::Passive
                || !allowed(pair.mode)
                || method == Method::Search
                || method == Method::Tune && !pair.mode.controlled()
            {
                return Err(
                    "choose Direct or tune an authorized controller on the supplied design".into(),
                );
            }
            let mut choices = vec![pair];
            if method == Method::Tune {
                choices.extend(
                    GAINS
                        .into_iter()
                        .filter(|g| *g != pair.gains)
                        .map(|gains| Proposal { gains, ..pair }),
                );
            }
            branches.push(choices);
        } else {
            for mode in [Mode::Motion, Mode::Design, Mode::Open] {
                if allowed(mode) && (method != Method::Tune || mode == Mode::Motion) {
                    branches.push(grid(mode, method));
                }
            }
        }
        if branches.len() == 1 && (needs_control || needs_design || method == Method::Tune) {
            return Err("the requested output cannot be produced within the wind grant".into());
        }
        // Budget and permissions affect admission, not reference-frame physics.
        let offer = task.offer();
        let observer = digest(&encode(&(
            Design::default(),
            offer.evaluator,
            offer.suite,
            offer.observations,
            &draft.targets,
        ))?);
        Ok(Self {
            grant,
            observer,
            branches,
        })
    }

    /// Validate a retained winner against the exact grid without repeating a
    /// search under the adoption lock. Verified reports are pinned by the host.
    pub(crate) fn permits(&self, index: usize, a: &Alternative) -> Result<bool, String> {
        let Some(branch) = self.branches.get(index) else {
            return Ok(false);
        };
        let Some(reference) = a.results.first() else {
            return Ok(false);
        };
        if a.mode == Mode::Passive
            || a.results.len() != 3
            || a.evaluated as usize != branch.len()
            || a.results
                .iter()
                .any(|m| !m.feasible || m.swap_ns != reference.swap_ns)
            || !branch.iter().any(|p| {
                p.mode == a.mode
                    && p.gains == a.gains
                    && p.design == a.design
                    && p.change_ns == reference.swap_ns
            })
        {
            return Ok(false);
        }
        let observed = grade(self.observer, a.mode, a.design, &a.results);
        Ok(observed.feasible() && encode(&observed)? == encode(&a.score)?)
    }

    pub fn steps(&self) -> u64 {
        self.branches
            .iter()
            .map(|b| b.len() as u64 + 2)
            .sum::<u64>()
            * RUN_STEPS
    }

    pub fn run(&self, stop: impl Fn() -> bool) -> Result<Comparison, String> {
        let mut controllers: Vec<([f64; 2], Controller)> = Vec::new();
        let mut candidates = Vec::with_capacity(self.branches.len());
        for branch in &self.branches {
            let mut best = None;
            let mut minimum = f64::INFINITY;
            for &proposal in branch {
                if stop() {
                    return Err("wind search cancelled".into());
                }
                let index = if proposal.mode.controlled() {
                    let [k, c] = proposal.gains;
                    let existing = controllers
                        .iter()
                        .position(|(gains, _)| *gains == proposal.gains);
                    Some(match existing {
                        Some(i) => i,
                        None => {
                            controllers.push((proposal.gains, Controller::new(k, c, true)?));
                            controllers.len() - 1
                        }
                    })
                } else {
                    None
                };
                let m = proposal.run(
                    index.map(|i| &controllers[i].1),
                    Gust::Reference,
                    self.grant,
                )?;
                let loss =
                    (if m.feasible { 0. } else { 100. }) + m.angle_rad + m.rate_rad_s + m.work_j;
                if loss < minimum {
                    minimum = loss;
                    best = Some((proposal, index, m));
                }
            }
            let (pair, index, reference) = best.ok_or("empty wind search")?;
            let mut results = vec![reference];
            // Never alter the frozen pair based on either held case.
            for gust in [Gust::Reversed, Gust::Shifted] {
                if stop() {
                    return Err("wind validation cancelled".into());
                }
                results.push(pair.run(index.map(|i| &controllers[i].1), gust, self.grant)?);
            }
            let score = grade(self.observer, pair.mode, pair.design, &results);
            candidates.push(Alternative {
                mode: pair.mode,
                design: pair.design,
                gains: pair.gains,
                results,
                score,
                evaluated: branch.len() as u32,
            });
        }
        let scores: Vec<_> = candidates.iter().map(|a| a.score.clone()).collect();
        Ok(Comparison {
            candidates,
            frontier: frontier(self.observer, &scores),
            simulated_steps: self.steps(),
        })
    }
}

pub fn compare(modes: &[Mode]) -> Result<Comparison, String> {
    if modes.is_empty()
        || modes.len() > 4
        || modes
            .iter()
            .enumerate()
            .any(|(i, m)| modes[..i].contains(m))
    {
        return Err("choose distinct wind branches".into());
    }
    let observer = digest(&encode(&(Design::default(), "wind/fixed-frame/2"))?);
    Campaign {
        grant: digest(&encode(&modes)?),
        observer,
        branches: modes
            .iter()
            .map(|&mode| grid(mode, Method::Search))
            .collect(),
    }
    .run(|| false)
}
