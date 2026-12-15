//! Nonlinear teaching fixture. Positive angles are measured from vertical
//! down, angular momentum in N·m·s and torque in N·m. Observation and decision
//! intervals are exact multiples of the integrator step.

use lince_kernel::{
    Advanced, Clock, Dim, DomainId, Master, Port, PortId, SECOND, Snapshot, StepError, Stepping,
    Time, Ty, Value,
};
use lince_wire::stepping::StateHasher;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Motion {
    pub angle: f64,
    pub rate: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pendulum {
    pub mass_kg: f64,
    pub length_m: f64,
    pub damping: f64,
    pub gravity: f64,
}

impl Default for Pendulum {
    fn default() -> Self {
        Self {
            mass_kg: 1.0,
            length_m: 1.0,
            damping: 0.05,
            gravity: 9.81,
        }
    }
}

impl Pendulum {
    pub fn inertia(&self) -> f64 {
        self.mass_kg * self.length_m * self.length_m
    }

    pub fn validate(&self, state: Motion) -> Result<(), &'static str> {
        if !(self.mass_kg > 0.0
            && self.length_m > 0.0
            && self.gravity >= 0.0
            && self.damping >= 0.0
            && self.damping.is_finite()
            && self.inertia() > 0.0
            && self.inertia().is_finite()
            && self.energy(state).is_finite())
        {
            return Err("invalid pendulum or motion");
        }
        Ok(())
    }

    pub fn energy(&self, state: Motion) -> f64 {
        self.mass_kg * self.gravity * self.length_m * (1.0 - state.angle.cos())
            + 0.5 * self.inertia() * state.rate * state.rate
    }

    pub fn impulse(&self, state: &mut Motion, j_nm_s: f64) -> Result<f64, &'static str> {
        self.validate(*state)?;
        let delta = j_nm_s / self.inertia();
        let work = j_nm_s * (state.rate + 0.5 * delta);
        let next = Motion {
            rate: state.rate + delta,
            ..*state
        };
        if !work.is_finite() {
            return Err("non-finite impulse work");
        }
        self.validate(next)?;
        *state = next;
        Ok(work)
    }

    /// One RK4 substep and the integral of absolute applied power by the same
    /// quadrature. For a wind trial call SwingClock::advance_with to meter the
    /// intervention alone.
    #[inline]
    pub fn step(
        &self,
        state: &mut Motion,
        torque_nm: f64,
        step_ns: u64,
    ) -> Result<f64, &'static str> {
        self.step_metered(state, torque_nm, torque_nm, step_ns)
    }

    /// Integrate total generalized torque while charging the controller only
    /// for its own contribution. Both use exactly the same RK4 stage rates.
    #[inline]
    pub(crate) fn step_metered(
        &self,
        state: &mut Motion,
        total: f64,
        applied: f64,
        step_ns: u64,
    ) -> Result<f64, &'static str> {
        self.validate(*state)?;
        self.integrate(state, total, applied, step_ns)
    }

    #[inline]
    fn integrate(
        &self,
        state: &mut Motion,
        total: f64,
        applied: f64,
        step_ns: u64,
    ) -> Result<f64, &'static str> {
        if step_ns == 0 || step_ns > SECOND {
            return Err("invalid integration interval");
        }
        let dt = step_ns as f64 / SECOND as f64;
        let half = dt * 0.5;
        let sixth = dt / 6.0;
        let scale = self.mass_kg * self.gravity * self.length_m;
        let inv_i = 1.0 / self.inertia();
        let a = |q: f64, v: f64| (total - scale * q.sin() - self.damping * v) * inv_i;
        let Motion { angle: q, rate: v1 } = *state;
        let a1 = a(q, v1);
        let v2 = v1 + half * a1;
        let a2 = a(q + half * v1, v2);
        let v3 = v1 + half * a2;
        let a3 = a(q + half * v2, v3);
        let v4 = v1 + dt * a3;
        let a4 = a(q + dt * v3, v4);
        let next = Motion {
            angle: q + sixth * (v1 + 2.0 * (v2 + v3) + v4),
            rate: v1 + sixth * (a1 + 2.0 * (a2 + a3) + a4),
        };
        let work = sixth * applied.abs() * (v1.abs() + 2.0 * (v2.abs() + v3.abs()) + v4.abs());
        if !next.angle.is_finite() || !next.rate.is_finite() || !work.is_finite() {
            return Err("pendulum diverged");
        }
        *state = next;
        Ok(work)
    }
}

const TORQUE: PortId = 0;
const WIND: PortId = 1;
const PUSH: PortId = 2;
const ANGLE: PortId = 3;
const RATE: PortId = 4;
const WORK: PortId = 5;
const IMPULSE_WORK: PortId = 6;
const FAILED: PortId = 7;
const NEWTON: Dim = Dim::MASS.times(Dim::LENGTH).per(Dim::TIME.times(Dim::TIME));
const MOMENT: Dim = NEWTON.times(Dim::LENGTH);

#[derive(Clone, Copy, Debug, PartialEq)]
struct State {
    model: Pendulum,
    step: Time,
    limits: Option<[f64; 2]>,
    time: Time,
    motion: Motion,
    torque: f64,
    wind: f64,
    work: f64,
    impulse_work: f64,
    failed: bool,
}

struct HingeDomain {
    state: State,
    ports: [Port; 8],
}

impl HingeDomain {
    fn new(state: State) -> Self {
        Self {
            state,
            ports: [
                Port::input("external torque", Ty::real(MOMENT)),
                Port::input("wind torque", Ty::real(MOMENT)),
                Port::input("angular impulse", Ty::real(MOMENT.times(Dim::TIME))),
                Port::output("angle", Ty::real(Dim::NONE)),
                Port::output("rate", Ty::real(Dim::NONE.per(Dim::TIME))),
                Port::output("absolute work", Ty::real(MOMENT)),
                Port::output("impulse work", Ty::real(MOMENT)),
                Port::output("diverged", Ty::Bool),
            ],
        }
    }
}

impl Stepping for HingeDomain {
    fn name(&self) -> &str {
        "point pendulum"
    }
    fn clock(&self) -> Clock {
        Clock::fixed(self.state.step)
    }
    fn ports(&self) -> &[Port] {
        &self.ports
    }
    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        vec![(PUSH, RATE), (PUSH, IMPULSE_WORK)]
    }
    fn now(&self) -> Time {
        self.state.time
    }
    fn next_due(&self) -> Option<Time> {
        if self.state.failed {
            None
        } else {
            self.state.time.checked_add(self.state.step)
        }
    }
    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
        let expected = self
            .ports
            .get(usize::from(port))
            .ok_or(StepError::NoSuchPort(port))?
            .ty;
        let invalid = StepError::WrongType { port, expected };
        let v = value
            .as_real()
            .filter(|x| x.is_finite())
            .ok_or_else(|| invalid.clone())?;
        match port {
            TORQUE => self.state.torque = v,
            WIND => self.state.wind = v,
            PUSH => {
                let mut motion = self.state.motion;
                let work = self
                    .state
                    .model
                    .impulse(&mut motion, v)
                    .map_err(|_| invalid.clone())?;
                if self.state.limits.is_some_and(|[low, high]| {
                    (motion.angle == low && motion.rate < 0.0)
                        || (motion.angle == high && motion.rate > 0.0)
                }) {
                    return Err(invalid);
                }
                self.state.motion = motion;
                self.state.impulse_work = work;
            }
            _ => return Err(StepError::NotAnInput(port)),
        }
        Ok(())
    }
    fn output(&self, port: PortId) -> Option<Value> {
        Some(match port {
            ANGLE => Value::Real(self.state.motion.angle),
            RATE => Value::Real(self.state.motion.rate),
            WORK => Value::Real(self.state.work),
            IMPULSE_WORK => Value::Real(self.state.impulse_work),
            FAILED => Value::Bool(self.state.failed),
            _ => return None,
        })
    }
    fn advance_to(&mut self, t: Time) -> Advanced {
        let s = &mut self.state;
        let mut work = 0;
        while !s.failed && t.saturating_sub(s.time) >= s.step && work < 1_000_000 {
            let mut next = s.motion;
            let result = s
                .model
                .integrate(&mut next, s.torque + s.wind, s.torque, s.step);
            let Some(mut added) = result.ok().filter(|v| (s.work + *v).is_finite()) else {
                s.failed = true;
                break;
            };
            if let Some([low, high]) = s.limits {
                if next.angle < low || next.angle > high {
                    let stop = next.angle.clamp(low, high);
                    // A mechanical stop does no angular displacement. Exclude
                    // the work of the extrapolated path beyond contact.
                    added = (added - (next.angle - stop).abs() * s.torque.abs()).max(0.0);
                    if s.motion.angle == stop && s.motion.rate == 0.0 {
                        added = 0.0;
                    }
                    next.angle = stop;
                    next.rate = if stop == low {
                        next.rate.max(0.0)
                    } else {
                        next.rate.min(0.0)
                    };
                }
            }
            s.work += added;
            s.motion = next;
            s.time += s.step;
            work += 1;
        }
        Advanced {
            reached: self.now(),
            work,
        }
    }
    fn save_into(&self, slot: &mut Snapshot) -> bool {
        let Some(dst) = slot.state.downcast_mut::<State>() else { return false };
        *dst = self.state;
        slot.time = self.now();
        slot.hash = self.state_hash();
        true
    }
    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.now(),
            hash: self.state_hash(),
            state: Box::new(self.state),
        }
    }
    fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
        let s = snapshot
            .state
            .downcast_ref::<State>()
            .ok_or(StepError::ForeignSnapshot)?;
        if s.model != self.state.model || s.step != self.state.step || s.limits != self.state.limits
        {
            return Err(StepError::ForeignSnapshot);
        }
        self.state = *s;
        Ok(())
    }
    fn state_hash(&self) -> u64 {
        let s = self.state;
        let mut hash = StateHasher::new();
        hash.u64(s.time);
        hash.u64(s.step);
        for v in [
            s.model.mass_kg,
            s.model.length_m,
            s.model.damping,
            s.model.gravity,
            s.motion.angle,
            s.motion.rate,
            s.torque,
            s.wind,
            s.impulse_work,
            s.work,
        ] {
            hash.f64(v);
        }
        hash.bytes(&[u8::from(s.failed), u8::from(s.limits.is_some())]);
        if let Some([lo, hi]) = s.limits {
            hash.f64(lo);
            hash.f64(hi);
        }
        hash.finish()
    }
}

/// Small port handle. The actual motion belongs to the master's domain.
#[derive(Clone, Copy, Debug)]
pub(super) struct Axis(DomainId);

impl Axis {
    pub(super) fn add(
        master: &mut Master,
        model: Pendulum,
        motion: Motion,
        step: u64,
        limits: Option<[f64; 2]>,
        work: f64,
    ) -> Result<Self, &'static str> {
        model.validate(motion)?;
        if !work.is_finite() || work < 0.0 {
            return Err("invalid work integral");
        }
        if !(1..=SECOND).contains(&step)
            || limits.is_some_and(|[a, b]| {
                !(a.is_finite() && b.is_finite() && a < b && (a..=b).contains(&motion.angle))
            })
        {
            return Err("invalid integration step or limits");
        }
        let state = State {
            model,
            motion,
            step,
            limits,
            time: master.now(),
            torque: 0.0,
            wind: 0.0,
            work,
            impulse_work: 0.0,
            failed: false,
        };
        Ok(Self(master.add(Box::new(HingeDomain::new(state)))))
    }
    fn read(self, master: &Master, port: PortId) -> f64 {
        master
            .domain(self.0)
            .and_then(|d| d.output(port))
            .and_then(Value::as_real)
            .expect("resolved point pendulum port")
    }
    pub(super) fn motion(self, master: &Master) -> Motion {
        Motion {
            angle: self.read(master, ANGLE),
            rate: self.read(master, RATE),
        }
    }
    pub(super) fn work(self, master: &Master) -> Result<f64, &'static str> {
        if master.domain(self.0).and_then(|d| d.output(FAILED)) != Some(Value::Bool(false)) {
            return Err("pendulum diverged");
        }
        Ok(self.read(master, WORK))
    }
    pub(super) fn impulse(self, master: &mut Master, j: f64) -> Result<f64, &'static str> {
        master
            .set_input(self.0, PUSH, Value::Real(j))
            .map_err(|_| "invalid angular impulse")?;
        Ok(self.read(master, IMPULSE_WORK))
    }
    pub(super) fn torque(self, master: &mut Master, t: f64) -> Result<(), &'static str> {
        master
            .set_input(self.0, TORQUE, Value::Real(t))
            .map_err(|_| "invalid torque")
    }
}

/// Closed, single-axis clock with no cross-domain feeds. No per-decision
/// allocation, no rounding between decision time and the solver clock.
#[derive(Debug)]
pub struct SwingClock {
    master: Master,
    axis: Axis,
    step: u64,
    model: Pendulum,
    limits: Option<[f64; 2]>,
}

#[derive(Clone, Copy)]
pub(super) struct SwingPoint {
    now: u64,
    motion: Motion,
    work: f64,
}

impl SwingClock {
    pub fn new(model: Pendulum, motion: Motion, step_ns: u64) -> Result<Self, &'static str> {
        Self::at(model, motion, step_ns, 0, None)
    }

    pub(super) fn at(
        model: Pendulum,
        motion: Motion,
        step: u64,
        at: u64,
        limits: Option<[f64; 2]>,
    ) -> Result<Self, &'static str> {
        let mut master = Master::at(at);
        let axis = Axis::add(&mut master, model, motion, step, limits, 0.0)?;
        Ok(Self {
            master,
            axis,
            step,
            model,
            limits,
        })
    }

    pub fn motion(&self) -> Motion {
        self.axis.motion(&self.master)
    }
    pub fn now(&self) -> u64 {
        self.master.now()
    }
    pub fn impulse(&mut self, j_nm_s: f64) -> Result<f64, &'static str> {
        self.axis.impulse(&mut self.master, j_nm_s)
    }

    pub fn advance(&mut self, torque_nm: f64, duration_ns: u64) -> Result<f64, &'static str> {
        self.advance_with(torque_nm, 0.0, duration_ns)
    }

    // A closed axis has no outstanding input events or wires. Restoring the
    // three evolving quantities on failure keeps the normal path allocation-free.
    pub(super) fn point(&self) -> Result<SwingPoint, &'static str> {
        Ok(SwingPoint {
            now: self.now(),
            motion: self.motion(),
            work: self.axis.work(&self.master)?,
        })
    }

    pub(super) fn restore(&mut self, point: SwingPoint) -> Result<(), &'static str> {
        let mut master = Master::at(point.now);
        let axis = Axis::add(
            &mut master,
            self.model,
            point.motion,
            self.step,
            self.limits,
            point.work,
        )?;
        self.master = master;
        self.axis = axis;
        Ok(())
    }

    pub fn advance_with(
        &mut self,
        torque_nm: f64,
        wind_nm: f64,
        duration_ns: u64,
    ) -> Result<f64, &'static str> {
        let end = self.now().checked_add(duration_ns).ok_or("time overflow")?;
        if !duration_ns.is_multiple_of(self.step)
            || duration_ns / self.step > 1_000_000
            || !(torque_nm + wind_nm).is_finite()
        {
            return Err("incompatible cadence, step budget or torque");
        }
        let before = self.point()?;
        self.axis.torque(&mut self.master, torque_nm)?;
        self.master
            .set_input(self.axis.0, WIND, Value::Real(wind_nm))
            .map_err(|_| "invalid wind")?;
        self.master.advance_to(end);
        match self.axis.work(&self.master) {
            Ok(work) => Ok(work - before.work),
            Err(error) => {
                self.restore(before)?;
                Err(error)
            }
        }
    }
}

/// Vertical centre-of-mass dynamics in the world frame. Electrical power and
/// logical connections do not supply a mechanical restraint.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Board {
    pub mass_kg: f64,
    pub height_m: f64,
    pub speed_m_s: f64,
}

impl Board {
    pub fn hover(&self, target_m: f64) -> f64 {
        (self.mass_kg * 9.81 + 8.0 * (target_m - self.height_m) - 2.4 * self.speed_m_s)
            .clamp(0.0, 4.0)
    }

    pub fn step(&mut self, force_n: f64, dt_ns: u64) -> Result<(), &'static str> {
        if !(self.mass_kg.is_finite() && self.mass_kg > 0.0) || dt_ns == 0 {
            return Err("invalid mass or interval");
        }
        let dt = dt_ns as f64 / SECOND as f64;
        let v = self.speed_m_s + (force_n / self.mass_kg - 9.81) * dt;
        let h = self.height_m + 0.5 * (self.speed_m_s + v) * dt;
        if !h.is_finite() || !v.is_finite() {
            return Err("invalid board state");
        }
        self.height_m = h;
        self.speed_m_s = v;
        Ok(())
    }
}
