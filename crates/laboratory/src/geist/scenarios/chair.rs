//! Synthetic lateral chair study. The reduced model has horizontal dry
//! friction and compliant roll capped by the contact support interval.
//! It cannot certify a real chair, a caster, or a flexible floor.

use crate::geist::learning::karma::Brace;
use lince_kernel::{Clock, SECOND};
use serde::{Deserialize, Serialize};

// The repair exchanges parts of equal mass. Mass and occupant are fixed
// across the branches, including withdrawal and held-out pushes.
const MASS: f64 = 12.0; // 6 kg frame, 4 kg seated proxy, 2 kg guided ballast
const HEIGHT: f64 = 0.56;
const SEAT: f64 = 0.45;
const BALLAST: f64 = 2.0;
const INERTIA: f64 = 4.2;
const WEIGHT: f64 = MASS * 9.81;
const START: u64 = SECOND / 10;
const END: u64 = 3 * SECOND / 10;
const HORIZON: u64 = 3 * SECOND;
const STEP: u64 = SECOND / 1000;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Design {
    pub half_spread_m: f64,
    pub friction_factor: f64,
    pub stiffness_nm_rad: f64,
}

impl Default for Design {
    fn default() -> Self {
        Self {
            half_spread_m: 0.14,
            friction_factor: 1.0,
            stiffness_nm_rad: 180.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Response {
    Passive,
    CounterForce,
    MovingMass,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Floor {
    Timber,
    Tile,
}

impl Floor {
    pub fn friction(self) -> f64 {
        match self {
            Self::Timber => 0.4,
            Self::Tile => 0.12,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Push {
    pub floor: Floor,
    pub force_n: f64,
    pub height_m: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub at_ns: u64,
    pub tilt_deg: f64,
    pub slip_m: f64,
    pub lateral_speed_m_s: f64,
    pub ballast_m: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Score {
    pub max_tilt_deg: f64,
    pub max_slip_m: f64,
    pub max_reaction_n: f64,
    pub max_seat_acceleration: f64,
    pub final_tilt_deg: f64,
    pub recovery_ns: Option<u64>,
    pub absolute_work_j: f64,
    pub active_ns: u64,
    pub max_ballast_m: f64,
    pub steps: u32,
}

impl Score {
    pub fn stable(&self) -> bool {
        self.max_tilt_deg <= 5.0
            && self.max_slip_m <= 0.020
            && self.final_tilt_deg.abs() <= 1.0
            && self.steps > 0
    }

    fn observe(&mut self, p: Point) -> Result<(), String> {
        if ![p.tilt_deg, p.slip_m, p.lateral_speed_m_s, p.ballast_m]
            .into_iter()
            .all(f64::is_finite)
        {
            return Err("non-finite trajectory".into());
        }
        self.max_tilt_deg = self.max_tilt_deg.max(p.tilt_deg.abs());
        self.max_slip_m = self.max_slip_m.max(p.slip_m.abs());
        self.max_ballast_m = self.max_ballast_m.max(p.ballast_m.abs());
        self.final_tilt_deg = p.tilt_deg;
        if p.at_ns >= END {
            if p.tilt_deg.abs() <= 1.0 && p.lateral_speed_m_s.abs() < 0.005 {
                self.recovery_ns.get_or_insert(p.at_ns - END);
            } else {
                self.recovery_ns = None;
            }
        }
        Ok(())
    }
}

/// Independent scorer for full-resolution measurement streams. A gap, a
/// teleport or a clipped horizon cannot be repaired by a good final sample.
pub fn score_trace(trace: &[Point], step_ns: u64) -> Result<Score, String> {
    if ![STEP, STEP / 2, STEP / 4].contains(&step_ns)
        || trace.len() != (HORIZON / step_ns + 1) as usize
    {
        return Err("incomplete chair trace".into());
    }
    let mut score = Score::default();
    let mut last = Point::default();
    for (i, &point) in trace.iter().enumerate() {
        let dt_s = step_ns as f64 * 1e-9;
        if (i == 0 && point != Point::default())
            || point.at_ns != i as u64 * step_ns
            || (point.ballast_m - last.ballast_m).abs() > 2.0 * dt_s
            || (point.lateral_speed_m_s - last.lateral_speed_m_s).abs() > 100.0 * dt_s
            || (point.tilt_deg - last.tilt_deg).abs() > 360.0 * dt_s
            || (point.slip_m - last.slip_m).abs() > 3.0 * dt_s
        {
            return Err("chair trace gap or discontinuity".into());
        }
        score.max_seat_acceleration = score
            .max_seat_acceleration
            .max((point.lateral_speed_m_s - last.lateral_speed_m_s).abs() / dt_s);
        score.observe(point)?;
        last = point;
    }
    score.steps = (trace.len() - 1) as u32;
    Ok(score)
}

#[derive(Default)]
struct State {
    roll: f64,
    rate: f64,
    slip: f64,
    speed: f64,
    ballast: f64,
    ballast_rate: f64,
}

impl State {
    fn point(&self, at_ns: u64) -> Point {
        Point {
            at_ns,
            tilt_deg: self.roll.to_degrees(),
            slip_m: self.slip,
            lateral_speed_m_s: self.speed + SEAT * self.rate * self.roll.cos(),
            ballast_m: self.ballast,
        }
    }
}

struct Contact {
    friction: f64,
    damper: f64,
    support_limit: f64,
    design: Design,
}

impl Contact {
    // Solve the current friction mode first. At a stop the remaining
    // duration is re-solved under static contact or reversed slip.
    fn horizontal(&self, speed: f64, force: f64) -> (f64, f64) {
        let reaction = if speed == 0.0 {
            -force.clamp(-self.friction, self.friction)
        } else {
            -speed.signum() * self.friction
        };
        (reaction, (force + reaction) / MASS)
    }

    fn support(&self, state: &State) -> f64 {
        (self.design.stiffness_nm_rad * state.roll + self.damper * state.rate)
            .clamp(-self.support_limit, self.support_limit)
    }
}

#[derive(Clone, Copy)]
struct Load {
    force: f64,
    height: f64,
    counter: f64,
    actuator: f64,
}

fn total_travel(v: f64, a: f64, dt: f64) -> f64 {
    let distance = dt * (v + 0.5 * dt * a);
    if v * (v + dt * a) < 0.0 {
        let to_turn = -0.5 * v * v / a;
        to_turn.abs() + (distance - to_turn).abs()
    } else {
        distance.abs()
    }
}

impl State {
    fn advance(&mut self, dt: f64, load: Load, contact: &Contact, score: &mut Score) {
        let net = load.force + load.counter;
        let (reaction, a) = contact.horizontal(self.speed, net - load.actuator);
        let stopping = self.speed * (self.speed + a * dt) < 0.0;
        let span = if stopping { -self.speed / a } else { dt };
        let support = contact.support(self);
        let moment = net * load.height - load.actuator * SEAT
            + BALLAST * 9.81 * self.ballast
            + WEIGHT * HEIGHT * self.roll.sin()
            - MASS * HEIGHT * a * self.roll.cos();
        let alpha = (moment - support) / INERTIA;
        let next_rate = self.rate + span * alpha;
        if self.rate * next_rate < 0.0 {
            let turn = self.roll - 0.5 * self.rate * self.rate / alpha;
            score.max_tilt_deg = score.max_tilt_deg.max(turn.to_degrees().abs());
            if turn.to_degrees().abs() > 1.0 {
                score.recovery_ns = None;
            }
        }
        // Measure both sides of load changes, reversals and contact events.
        let observe_load = |state: &State, score: &mut Score| {
            let seat_accel =
                a + SEAT * (alpha * state.roll.cos() - state.rate.powi(2) * state.roll.sin());
            let loaded_foot =
                0.5 * (WEIGHT + contact.support(state).abs() / contact.design.half_spread_m);
            score.max_seat_acceleration = score.max_seat_acceleration.max(seat_accel.abs());
            score.max_reaction_n = score.max_reaction_n.max(loaded_foot.hypot(0.5 * reaction));
        };
        observe_load(self, score);
        let ballast_a = load.actuator / BALLAST;
        score.absolute_work_j += load.actuator.abs()
            * total_travel(self.ballast_rate, ballast_a, span)
            + load.counter.abs()
                * total_travel(
                    self.speed + load.height * self.rate,
                    a + load.height * alpha,
                    span,
                );
        if self.ballast_rate * (self.ballast_rate + ballast_a * span) < 0.0 {
            let turn = self.ballast - 0.5 * self.ballast_rate.powi(2) / ballast_a;
            score.max_ballast_m = score.max_ballast_m.max(turn.abs());
        }
        self.ballast += span * (self.ballast_rate + 0.5 * span * ballast_a);
        self.ballast_rate += span * ballast_a;
        self.roll += 0.5 * span * (self.rate + next_rate);
        self.rate = next_rate;
        self.slip += span * (self.speed + 0.5 * span * a);
        self.speed = if stopping { 0.0 } else { self.speed + span * a };
        observe_load(self, score);
        if stopping {
            score.max_slip_m = score.max_slip_m.max(self.slip.abs());
            score.max_tilt_deg = score.max_tilt_deg.max(self.roll.to_degrees().abs());
            // The second piece starts from rest so there is at most one split.
            self.advance(dt - span, load, contact, score);
        }
    }
}

fn simulate(
    design: Design,
    push: Push,
    response: Response,
    step_ns: u64,
    mut record: impl FnMut(Point),
) -> Result<Score, String> {
    let clock = Clock::fixed(step_ns);
    let dt = step_ns as f64 * 1e-9;
    let stiffness = design.stiffness_nm_rad;
    let damper = 1.4 * (stiffness * INERTIA).sqrt();
    let bearing_limit = WEIGHT * design.half_spread_m;
    let friction = WEIGHT * push.floor.friction() * design.friction_factor;
    let contact = Contact {
        friction,
        damper,
        support_limit: bearing_limit,
        design,
    };
    let mut state = State::default();
    let mut actuator = 0.0;
    let mut brace = Brace::default();
    let mut score = Score::default();
    record(state.point(0));
    for tick in 0..clock.ticks_at(HORIZON) {
        let at = clock.time_of(tick);
        let force = if (START..END).contains(&at) {
            push.force_n
        } else {
            0.0
        };
        let counter = if response == Response::CounterForce {
            -force
        } else {
            0.0
        };
        // Refinement changes only the plant's integration step. The
        // controller samples and updates its force once per millisecond.
        if response == Response::MovingMass && at.is_multiple_of(STEP) {
            let seat_speed = state.point(at).lateral_speed_m_s;
            let armed = brace.update(at, seat_speed)?;
            let target = if armed {
                (-2.0 * state.roll - 0.3 * seat_speed).clamp(-0.16, 0.16)
            } else {
                0.0
            };
            let a = (144.0 * (target - state.ballast) - 24.0 * state.ballast_rate).clamp(-8.0, 8.0);
            actuator = BALLAST * a;
        }
        if actuator.abs() > 1e-6 || counter != 0.0 {
            score.active_ns += step_ns;
        }
        state.advance(
            dt,
            Load {
                force,
                height: push.height_m,
                counter,
                actuator,
            },
            &contact,
            &mut score,
        );
        let point = state.point(clock.time_of(tick + 1));
        score.observe(point)?;
        record(point);
        score.steps += 1;
    }
    Ok(score)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Trial {
    pub push: Push,
    pub assisted: Score,
    pub withdrawn: Score,
    pub refined: bool,
    pub resolved: bool,
    pub held_out: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Branch {
    pub design: Design,
    pub response: Response,
    pub trials: Vec<Trial>,
    pub passes: usize,
    pub passes_after_withdrawal: usize,
    pub held_out_passes: usize,
    pub example: Vec<Point>,
    pub unassisted_example: Vec<Point>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spares {
    pub outriggers: u8,
    pub rubber_feet: u8,
    pub stiffeners: u8,
}

impl Spares {
    fn cost(self) -> u16 {
        u16::from(self.outriggers) + u16::from(self.rubber_feet) + u16::from(self.stiffeners)
    }
    fn consume(self, stock: Self) -> Option<Self> {
        Some(Self {
            outriggers: stock.outriggers.checked_sub(self.outriggers)?,
            rubber_feet: stock.rubber_feet.checked_sub(self.rubber_feet)?,
            stiffeners: stock.stiffeners.checked_sub(self.stiffeners)?,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Comparison {
    pub summary: String,
    pub feasible: bool,
    pub simulated_steps: u64,
    pub branches: Vec<Branch>,
    pub used: Spares,
    pub remaining: Spares,
    pub candidates: usize,
}

fn cases(magnitude: f64) -> impl Iterator<Item = Push> {
    [Floor::Timber, Floor::Tile]
        .into_iter()
        .flat_map(move |floor| {
            [0.6, 0.9].into_iter().flat_map(move |height_m| {
                [-magnitude, magnitude].map(|force_n| Push {
                    floor,
                    force_n,
                    height_m,
                })
            })
        })
}

fn design(mask: u8) -> (Design, Spares) {
    let mut d = Design::default();
    let mut used = Spares::default();
    if mask & 1 != 0 {
        d.half_spread_m = 0.23;
        used.outriggers = 2;
    }
    if mask & 2 != 0 {
        d.friction_factor = 2.3;
        used.rubber_feet = 4;
    }
    if mask & 4 != 0 {
        d.stiffness_nm_rad = 540.0;
        used.stiffeners = 2;
    }
    (d, used)
}

fn run(
    d: Design,
    push: Push,
    response: Response,
    steps: &mut u64,
    plot: &mut Vec<Point>,
) -> Result<(Score, bool, bool), String> {
    let mut last = simulate(d, push, response, STEP, |_| {})?;
    *steps += u64::from(last.steps);
    for step in [STEP / 2, STEP / 4] {
        plot.clear();
        let fine = simulate(d, push, response, step, |p| {
            if p.at_ns.is_multiple_of(20 * STEP) {
                plot.push(p);
            }
        })?;
        *steps += u64::from(fine.steps);
        let slip_error = (fine.max_slip_m - last.max_slip_m).abs();
        let tilt_error = (fine.max_tilt_deg - last.max_tilt_deg).abs();
        let recovery_error = (fine.final_tilt_deg - last.final_tilt_deg).abs();
        if slip_error < 0.00025
            && tilt_error < 0.05
            && recovery_error < 0.05
            && (fine.max_slip_m - 0.020).abs() > slip_error
            && (fine.max_tilt_deg - 5.0).abs() > tilt_error
            && (fine.final_tilt_deg.abs() - 1.0).abs() > recovery_error
            && last.stable() == fine.stable()
        {
            return Ok((fine, step == STEP / 4, true));
        }
        last = fine;
    }
    Ok((last, true, false))
}

fn evaluate(d: Design, response: Response, steps: &mut u64) -> Result<Branch, String> {
    let mut branch = Branch {
        design: d,
        response,
        trials: Vec::with_capacity(16),
        passes: 0,
        passes_after_withdrawal: 0,
        held_out_passes: 0,
        example: Vec::new(),
        unassisted_example: Vec::new(),
    };
    let mut plot = Vec::with_capacity(151);
    let mut free = Vec::with_capacity(151);
    for push in cases(20.0).chain(cases(30.0)) {
        let held_out = push.force_n.abs() > 20.0;
        let (assisted, a_refined, a_ok) = run(d, push, response, steps, &mut plot)?;
        let (withdrawn, w_refined, w_ok) = if response == Response::Passive {
            // There is no active controller to withdraw in this branch.
            free.clone_from(&plot);
            (assisted, a_refined, a_ok)
        } else {
            run(d, push, Response::Passive, steps, &mut free)?
        };
        if !held_out && push.floor == Floor::Tile && push.height_m == 0.9 && push.force_n > 0.0 {
            branch.example.clone_from(&plot);
            branch.unassisted_example.clone_from(&free);
        }
        if a_ok && assisted.stable() {
            if held_out {
                branch.held_out_passes += 1;
            } else {
                branch.passes += 1;
            }
        }
        if !held_out && w_ok && withdrawn.stable() {
            branch.passes_after_withdrawal += 1;
        }
        branch.trials.push(Trial {
            push,
            assisted,
            withdrawn,
            held_out,
            refined: a_refined || w_refined,
            resolved: a_ok && w_ok,
        });
    }
    Ok(branch)
}

/// Search uses the nominal trials only. The 30 N pushes are withheld until
/// after the selected hardware has been frozen.
pub fn with_stock(stock: Spares) -> Result<Comparison, String> {
    let mut steps = 0;
    let mut branches = Vec::new();
    for response in [
        Response::Passive,
        Response::CounterForce,
        Response::MovingMass,
    ] {
        branches.push(evaluate(Design::default(), response, &mut steps)?);
    }
    let mut best = None;
    let mut candidates = 0;
    for mask in 0..8 {
        let (d, used) = design(mask);
        let Some(remaining) = used.consume(stock) else {
            continue;
        };
        candidates += 1;
        let mut failures = 0;
        let mut peak = 0.0_f64;
        let mut plot = Vec::with_capacity(151);
        for push in cases(20.0) {
            let (score, _, resolved) = run(d, push, Response::Passive, &mut steps, &mut plot)?;
            peak = peak.max(score.max_seat_acceleration);
            if !resolved || !score.stable() {
                failures += 1;
            }
        }
        let rank = (failures, used.cost(), peak.to_bits(), mask);
        if best.as_ref().is_none_or(|(old, _, _, _)| rank < *old) {
            best = Some((rank, d, used, remaining));
        }
    }
    let (_, repaired, used, remaining) = best.ok_or("no chair configuration")?;
    let passive = evaluate(repaired, Response::Passive, &mut steps)?;
    let feasible = passive.passes_after_withdrawal == 8;
    let summary = format!(
        "Chair repair passed {}/8 pushes after withdrawal and {}/8 stronger pushes. {} spare parts used.",
        passive.passes_after_withdrawal,
        passive.held_out_passes,
        used.cost(),
    );
    branches.push(passive);
    Ok(Comparison {
        summary,
        feasible,
        simulated_steps: steps,
        branches,
        used,
        remaining,
        candidates,
    })
}

pub fn compare() -> Result<Comparison, String> {
    with_stock(Spares {
        outriggers: 2,
        rubber_feet: 4,
        stiffeners: 2,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuous_evidence_and_withdrawal() {
        let result = compare().unwrap();
        assert_eq!(result.candidates, 8);
        assert_eq!(result.branches[1].passes, 8);
        assert!(result.branches[1].passes_after_withdrawal < 8);
        assert!(result.feasible);
        assert_eq!(result.branches[3].passes_after_withdrawal, 8);
        assert!(result.used.rubber_feet > 0);
        let limited = with_stock(Spares::default()).unwrap();
        assert_eq!(limited.candidates, 1);
        assert!(!limited.feasible);
    }

    #[test]
    fn contact_reversal_measures_the_hidden_maximum_and_opposing_work() {
        let contact = Contact {
            friction: 12.0,
            damper: 0.0,
            support_limit: 20.0,
            design: Design::default(),
        };
        // Before stopping at 0.5 ms the friction and force produce −4 m/s².
        // After stopping, friction reverses and the acceleration is −2 m/s².
        let mut state = State {
            speed: 0.002,
            ..State::default()
        };
        let load = Load {
            force: -36.0,
            height: 0.6,
            counter: 0.0,
            actuator: 0.0,
        };
        let mut score = Score::default();
        state.advance(0.001, load, &contact, &mut score);
        assert!((state.speed + 0.001).abs() < 1e-12);
        assert!((state.slip - 0.00000025).abs() < 1e-12);
        assert!((score.max_slip_m - 0.0000005).abs() < 1e-12);
        assert!((total_travel(0.002, -4.0, 0.001) - 0.000001).abs() < 1e-12);
    }

    #[test]
    fn a_finer_solver_does_not_increase_the_brace_decision_rate() {
        let push = cases(20.0).next().unwrap();
        for dt in [STEP, STEP / 2, STEP / 4] {
            let mut onset = None;
            let score = simulate(Design::default(), push, Response::MovingMass, dt, |p| {
                if p.ballast_m != 0.0 {
                    onset.get_or_insert(p.at_ns - dt);
                }
            })
            .unwrap();
            assert!(score.absolute_work_j > 0.0);
            assert!(onset.unwrap().is_multiple_of(STEP));
            assert!(score.active_ns.is_multiple_of(STEP));
            assert!(score.max_ballast_m <= 0.161);
        }
    }

    #[test]
    fn missing_data_and_hidden_reset() {
        let mut points = Vec::new();
        simulate(
            Design::default(),
            cases(20.0).next().unwrap(),
            Response::CounterForce,
            STEP,
            |p| points.push(p),
        )
        .unwrap();
        assert!(score_trace(&points, STEP).unwrap().stable());
        points[0].slip_m = 0.0001;
        assert!(score_trace(&points, STEP).is_err());
        points[0] = Point::default();
        points[150].tilt_deg = 9.0;
        assert!(score_trace(&points, STEP).is_err());
        points.remove(150);
        assert!(score_trace(&points, STEP).is_err());
    }
}
