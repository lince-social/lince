use crate::{Error, Group, Model, Node, State, linear::Plan};

#[derive(Clone, Copy)]
enum Mode<'a> {
    Dc,
    // With zero diagonal time, impose the stored V or I as an initial condition.
    Stage {
        history: &'a [f64],
        diagonal_seconds: f64,
    },
}

fn newton(
    plan: &Plan,
    s: &State,
    mode: Mode<'_>,
    mut x: Vec<f64>,
    source: f64,
    gmin: f64,
) -> Result<Vec<f64>, Error> {
    for _ in 0..96 {
        let mut a = plan.system();
        for i in 0..s.nodes.len() {
            a.add(Some(i), Some(i), gmin);
        }
        for (i, (&p, &m)) in s.ports.iter().zip(&s.models).enumerate() {
            let v = p.voltage(&x);
            if p.branch.is_some() {
                a.add(p.a, p.branch, 1.);
                a.add(p.b, p.branch, -1.);
                let (across, through, rhs) = match (m, mode) {
                    (Model::Voltage { volts }, _) => (1., 0., volts * source),
                    (Model::Capacitor { .. }, Mode::Dc) => (0., 1., 0.),
                    (Model::Inductor { .. }, Mode::Dc) => (1., 0., 0.),
                    (
                        Model::Capacitor { farads, .. },
                        Mode::Stage {
                            history,
                            diagonal_seconds,
                        },
                    ) => (1., -diagonal_seconds / farads, history[i]),
                    (
                        Model::Inductor { henries, .. },
                        Mode::Stage {
                            history,
                            diagonal_seconds,
                        },
                    ) => (-diagonal_seconds / henries, 1., history[i]),
                    _ => unreachable!(),
                };
                a.add(p.branch, p.a, across);
                a.add(p.branch, p.b, -across);
                a.add(p.branch, p.branch, through);
                a.rhs(p.branch, rhs);
            } else if let Model::Heat { source } = m {
                // The source's loss, linearised about its present voltage, injected from a to b.
                let k = s
                    .ports
                    .binary_search_by_key(&source, |q| q.id)
                    .map_err(|_| Error::UnknownPort)?;
                let q = s.ports[k];
                let sensed = q.voltage(&x);
                let (loss, slope) = s.models[k].loss(sensed).ok_or(Error::InvalidModel)?;
                let bias = loss - slope * sensed;
                a.add(p.a, q.a, slope);
                a.add(p.a, q.b, -slope);
                a.add(p.b, q.a, -slope);
                a.add(p.b, q.b, slope);
                a.rhs(p.a, -bias);
                a.rhs(p.b, bias);
            } else {
                let (g, bias) = match m {
                    Model::Resistor { ohms } => (1. / ohms, 0.),
                    Model::Current { amps } => (0., amps * source),
                    Model::Switch {
                        closed,
                        on_ohms,
                        off_ohms,
                    } => (1. / if closed { on_ohms } else { off_ohms }, 0.),
                    Model::Diode {
                        saturation_amps,
                        thermal_volts,
                    } => {
                        let z = v / thermal_volts;
                        let g = saturation_amps / thermal_volts * z.exp();
                        (g, saturation_amps * z.exp_m1() - g * v)
                    }
                    _ => unreachable!(),
                };
                a.add(p.a, p.a, g);
                a.add(p.b, p.b, g);
                a.add(p.a, p.b, -g);
                a.add(p.b, p.a, -g);
                a.rhs(p.a, -bias);
                a.rhs(p.b, bias);
            }
        }
        for &link in &s.couplings {
            link.stamp(s, &x, &mut a)?;
        }
        let next = a.solve()?;
        let mut fraction = 1_f64;
        let mut converged = true;
        for &m in &s.models {
            // A heat element is converged once the voltage it was linearised about holds.
            if let Model::Heat { source } = m
                && let Ok(k) = s.ports.binary_search_by_key(&source, |q| q.id)
            {
                let q = s.ports[k];
                let new = q.voltage(&next);
                converged &= (new - q.voltage(&x)).abs() <= 1e-10 * (1. + new.abs());
            }
        }
        for (&p, &m) in s.ports.iter().zip(&s.models) {
            if let Model::Diode { thermal_volts, .. } = m {
                let v = p.voltage(&x);
                let new = p.voltage(&next);
                let delta = new - v;
                converged &= delta.abs() <= 1e-10 * (1. + new.abs());
                if new > 8. * thermal_volts && delta > 2. * thermal_volts {
                    fraction =
                        fraction.min((delta / thermal_volts).ln_1p() * thermal_volts / delta);
                }
            }
        }
        for &link in &s.couplings {
            converged &= link.converged(s, &x, &next)?;
        }
        if converged {
            return Ok(next);
        }
        for (v, n) in x.iter_mut().zip(next) {
            *v += fraction * (n - *v);
        }
    }
    Err(Error::NonConverged)
}

fn solve(plan: &Plan, s: &State, mode: Mode<'_>, guess: &[f64]) -> Result<Vec<f64>, Error> {
    match newton(plan, s, mode, guess.to_vec(), 1., 0.) {
        Err(Error::NonConverged) => {
            let mut x = vec![0.; guess.len()];
            for level in 0..=10 {
                x = newton(plan, s, mode, x, f64::from(level) / 10., 1e-6)?;
            }
            for gmin in [1e-8, 1e-10, 0.] {
                x = newton(plan, s, mode, x, 1., gmin)?;
            }
            Ok(x)
        }
        result => result,
    }
}

fn scaled_distance(a: &[f64], b: &[f64], abs: f64, rel: f64) -> f64 {
    a.iter()
        .zip(b)
        .map(|(&u, &v)| (u - v).abs() / (abs + rel * u.abs().max(v.abs())))
        .fold(0., f64::max)
}

pub(super) fn initialize(plan: &Plan, s: &mut State, storage: &[f64]) -> Result<(), Error> {
    s.x = solve(
        plan,
        s,
        Mode::Stage {
            history: storage,
            diagonal_seconds: 0.,
        },
        &s.x,
    )?;
    s.equilibrium = solve(plan, s, Mode::Dc, &s.x).ok();
    s.asleep = settled(s, &s.x);
    s.next_step = 1000;
    Ok(())
}
fn settled(s: &State, x: &[f64]) -> bool {
    if let Some(dc) = &s.equilibrium {
        return scaled_distance(x, dc, 1e-12, 1e-10) <= 1.;
    }
    // Memory can hold a constant even when DC has infinitely many solutions
    // (for example, an isolated charged capacitor). Require exactly zero rate.
    s.models.iter().zip(&s.ports).all(|(m, p)| match m {
        Model::Capacitor { .. } => x[p.branch.unwrap()] == 0.,
        Model::Inductor { .. } => p.voltage(x) == 0.,
        _ => true,
    })
}

// The same two-stage L-stable, stiffly accurate tableau advances MNA storage or chemical
// concentrations. Each domain supplies its own stage residual and history rate.
pub(crate) fn sdirk2(
    mut history: Vec<f64>,
    x: &[f64],
    seconds: f64,
    mut solve_stage: impl FnMut(&[f64], f64, &[f64]) -> Result<Vec<f64>, Error>,
    add_rate: impl FnOnce(&mut [f64], &[f64], f64),
) -> Result<Vec<f64>, Error> {
    let gamma = 1. - std::f64::consts::FRAC_1_SQRT_2;
    let diagonal_seconds = seconds * gamma;
    let first = solve_stage(&history, diagonal_seconds, x)?;
    add_rate(&mut history, &first, seconds * (1. - gamma));
    solve_stage(&history, diagonal_seconds, &first)
}
fn integrate(plan: &Plan, s: &State, x: &[f64], seconds: f64) -> Result<Vec<f64>, Error> {
    sdirk2(
        s.storage(x),
        x,
        seconds,
        |history, diagonal_seconds, guess| {
            solve(
                plan,
                s,
                Mode::Stage {
                    history,
                    diagonal_seconds,
                },
                guess,
            )
        },
        |history, first, weight| {
            for ((value, m), p) in history.iter_mut().zip(&s.models).zip(&s.ports) {
                let rate = match m {
                    Model::Capacitor { farads, .. } => first[p.branch.unwrap()] / farads,
                    Model::Inductor { henries, .. } => p.voltage(first) / henries,
                    _ => 0.,
                };
                *value += weight * rate;
            }
        },
    )
}
fn refined(plan: &Plan, s: &State, ticks: u64) -> Result<Vec<f64>, Error> {
    let half = ticks as f64 * 0.5e-9;
    let mid = integrate(plan, s, &s.x, half)?;
    integrate(plan, s, &mid, half)
}

#[derive(Debug, Clone, Copy)]
pub struct Threshold {
    pub node: Node,
    pub volts: f64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Crossing {
    Rising,
    Falling,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Advance {
    pub reached_ns: u64,
    pub steps: u64,
    pub crossing: Option<Crossing>,
}

fn crossed(a: f64, b: f64, level: f64) -> Option<Crossing> {
    if a < level && b >= level {
        Some(Crossing::Rising)
    } else if a > level && b <= level {
        Some(Crossing::Falling)
    } else {
        None
    }
}

impl Group {
    /// The master splits its request at the next input breakpoint. A located
    /// output crossing returns control early so the master can order its events.
    pub fn advance_to(&mut self, target_ns: u64) -> Result<Advance, Error> {
        self.advance(self.revision(), target_ns, None, || false)
    }
    /// Candidate work is private until acceptance. The revision fences stale
    /// callers. Cancellation and numerical failures preserve the starting state.
    pub fn advance(
        &mut self,
        revision: u64,
        target_ns: u64,
        threshold: Option<Threshold>,
        cancel: impl Fn() -> bool,
    ) -> Result<Advance, Error> {
        if revision != self.revision() {
            return Err(Error::Stale);
        }
        if target_ns < self.time_ns() {
            return Err(Error::PastTime);
        }
        if cancel() {
            return Err(Error::Cancelled);
        }
        let monitor = threshold
            .map(|t| {
                if !t.volts.is_finite() {
                    return Err(Error::InvalidModel);
                }
                Ok((self.state.node(t.node)?, t.volts))
            })
            .transpose()?;
        if self.quiescent() || target_ns == self.time_ns() {
            self.state.time = target_ns;
            return Ok(Advance {
                reached_ns: target_ns,
                steps: 0,
                crossing: None,
            });
        }
        let mut s = self.get_state();
        let mut steps = 0;
        let mut crossing = None;
        while s.time < target_ns {
            if cancel() {
                return Err(Error::Cancelled);
            }
            let h = s.next_step.min(target_ns - s.time);
            let candidate = (|| {
                let coarse = integrate(&self.plan, &s, &s.x, h as f64 * 1e-9)?;
                let fine = refined(&self.plan, &s, h)?;
                let err = scaled_distance(&coarse, &fine, 1e-9, 1e-5) / 3.;
                Ok((fine, err))
            })();
            let (mut next, error) = match candidate {
                Err(Error::NonConverged) if h > 1 => {
                    s.next_step = (h / 2).max(1);
                    continue;
                }
                other => other?,
            };
            let scale = (0.85 / error.max(1e-12).cbrt()).clamp(0.2, 3.);
            s.next_step = ((h as f64 * scale) as u64).max(1);
            if error > 1. {
                if h == 1 {
                    return Err(Error::TimeResolution);
                }
                continue;
            }
            let mut accepted = h;
            if let Some((Some(i), level)) = monitor {
                crossing = crossed(s.x[i], next[i], level);
                if crossing.is_some() {
                    let mut low = 0;
                    while accepted - low > 1 {
                        if cancel() {
                            return Err(Error::Cancelled);
                        }
                        let mid = low + (accepted - low) / 2;
                        let sample = refined(&self.plan, &s, mid)?;
                        if crossed(s.x[i], sample[i], level).is_some() {
                            accepted = mid;
                            next = sample;
                        } else {
                            low = mid;
                        }
                    }
                }
            }
            s.x = next;
            s.time += accepted;
            steps += 1;
            s.asleep = settled(&s, &s.x);
            if crossing.is_some() {
                break;
            }
            if s.asleep {
                s.time = target_ns;
                break;
            }
        }
        if cancel() {
            return Err(Error::Cancelled);
        }
        self.state = s;
        Ok(Advance {
            reached_ns: self.time_ns(),
            steps,
            crossing,
        })
    }
}
