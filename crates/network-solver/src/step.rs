use crate::{Error, Group, Model, Node, RegulatorMode, State, linear::Plan};

#[derive(Clone, Copy)]
enum Mode<'a> {
    Dc,
    Stage {
        history: &'a [f64],
        diagonal_seconds: f64,
    },
}

pub const NEWTON_ITERATIONS: usize = 96;
pub const NEWTON_RELATIVE: f64 = 1e-10;
pub const SOURCE_LEVELS: u32 = 10;
pub const GMIN_START: f64 = 1e-6;
pub const GMIN_LADDER: [f64; 3] = [1e-8, 1e-10, 0.];
pub const STEP_ABSOLUTE: f64 = 1e-9;
pub const STEP_RELATIVE: f64 = 1e-5;
pub const RESOLUTION_NS: u64 = 1;

fn newton(
    plan: &Plan,
    s: &State,
    mode: Mode<'_>,
    mut x: Vec<f64>,
    source: f64,
    gmin: f64,
) -> Result<Vec<f64>, Error> {
    for _ in 0..NEWTON_ITERATIONS {
        #[cfg(test)]
        crate::studies::iteration();
        let mut a = plan.system();
        for i in 0..s.nodes.len() {
            a.add(Some(i), Some(i), gmin);
        }
        for (i, (&p, &m)) in s.ports.iter().zip(&s.models).enumerate() {
            let v = p.voltage(&x);
            if let Model::Regulator { input, law } = m {
                a.add(p.a, p.branch, 1.);
                a.add(p.b, p.branch, -1.);
                let (q, delivered) = regulator_terms(s, input, p, &x)?;
                let law = law.scaled(source);
                match law.mode(v, q.voltage(&x), delivered) {
                    RegulatorMode::Regulating => {
                        a.add(p.branch, p.a, 1.);
                        a.add(p.branch, p.b, -1.);
                        a.add(p.branch, q.a, -law.line);
                        a.add(p.branch, q.b, law.line);
                        a.add(p.branch, p.branch, -law.load_ohms);
                        a.rhs(p.branch, law.volts - law.line * law.at_input_volts);
                    }
                    RegulatorMode::Dropout => {
                        a.add(p.branch, p.a, 1.);
                        a.add(p.branch, p.b, -1.);
                        a.add(p.branch, q.a, -1.);
                        a.add(p.branch, q.b, 1.);
                        a.rhs(p.branch, -law.dropout_volts);
                    }
                    RegulatorMode::Limiting => {
                        a.add(p.branch, p.branch, -1.);
                        a.rhs(p.branch, law.limit_amps);
                    }
                }
            } else if p.branch.is_some() {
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
            } else if let Model::Controlled { source, gain } = m {
                let k = s
                    .ports
                    .binary_search_by_key(&source, |q| q.id)
                    .map_err(|_| Error::UnknownPort)?;
                let q = s.ports[k];
                if let Some(branch) = q.branch {
                    a.add(p.a, Some(branch), gain);
                    a.add(p.b, Some(branch), -gain);
                } else {
                    let sensed = q.voltage(&x);
                    let (amps, slope) =
                        s.models[k].conduction(sensed).ok_or(Error::InvalidModel)?;
                    let (slope, bias) = (gain * slope, gain * (amps - slope * sensed));
                    a.add(p.a, q.a, slope);
                    a.add(p.a, q.b, -slope);
                    a.add(p.b, q.a, -slope);
                    a.add(p.b, q.b, slope);
                    a.rhs(p.a, -bias);
                    a.rhs(p.b, bias);
                }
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
            if let Model::Heat { source } | Model::Controlled { source, .. } = m
                && let Ok(k) = s.ports.binary_search_by_key(&source, |q| q.id)
            {
                let q = s.ports[k];
                let new = q.voltage(&next);
                converged &= (new - q.voltage(&x)).abs() <= NEWTON_RELATIVE * (1. + new.abs());
            }
        }
        for (&p, &m) in s.ports.iter().zip(&s.models) {
            if let Model::Regulator { input, law } = m {
                let law = law.scaled(source);
                let (q, was) = regulator_terms(s, input, p, &x)?;
                let (_, now) = regulator_terms(s, input, p, &next)?;
                converged &= law.mode(p.voltage(&x), q.voltage(&x), was)
                    == law.mode(p.voltage(&next), q.voltage(&next), now);
            }
            if let Model::Diode { thermal_volts, .. } = m {
                let v = p.voltage(&x);
                let new = p.voltage(&next);
                let delta = new - v;
                converged &= delta.abs() <= NEWTON_RELATIVE * (1. + new.abs());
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

fn regulator_terms(
    s: &State,
    input: crate::ElementId,
    p: crate::Port,
    x: &[f64],
) -> Result<(crate::Port, f64), Error> {
    let k = s
        .ports
        .binary_search_by_key(&input, |q| q.id)
        .map_err(|_| Error::UnknownPort)?;
    let branch = p.branch.ok_or(Error::InvalidModel)?;
    Ok((s.ports[k], -x[branch]))
}

fn solve(plan: &Plan, s: &State, mode: Mode<'_>, guess: &[f64]) -> Result<Vec<f64>, Error> {
    match newton(plan, s, mode, guess.to_vec(), 1., 0.) {
        Err(Error::NonConverged) => {
            let mut x = vec![0.; guess.len()];
            for level in 0..=SOURCE_LEVELS {
                let source = f64::from(level) / f64::from(SOURCE_LEVELS);
                x = newton(plan, s, mode, x, source, GMIN_START)?;
            }
            for gmin in GMIN_LADDER {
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
    s.pending = None;
    Ok(())
}
pub(super) fn restage(plan: &Plan, s: &mut State) {
    s.equilibrium = solve(plan, s, Mode::Dc, &s.x).ok();
    s.asleep = settled(s, &s.x);
    s.next_step = 1000;
    s.pending = None;
}

fn settled(s: &State, x: &[f64]) -> bool {
    if let Some(dc) = &s.equilibrium {
        return scaled_distance(x, dc, 1e-12, 1e-10) <= 1.;
    }
    s.models.iter().zip(&s.ports).all(|(m, p)| match m {
        Model::Capacitor { .. } => x[p.branch.unwrap()] == 0.,
        Model::Inductor { .. } => p.voltage(x) == 0.,
        _ => true,
    })
}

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

#[derive(Debug, Clone, Copy, PartialEq)]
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

pub const MAX_MONITORS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Monitor {
    pub threshold: Threshold,
    pub edge: Option<Crossing>,
}

impl Monitor {
    pub fn rising(node: Node, volts: f64) -> Self {
        Self {
            threshold: Threshold { node, volts },
            edge: Some(Crossing::Rising),
        }
    }
    pub fn falling(node: Node, volts: f64) -> Self {
        Self {
            threshold: Threshold { node, volts },
            edge: Some(Crossing::Falling),
        }
    }
    pub fn either(node: Node, volts: f64) -> Self {
        Self {
            threshold: Threshold { node, volts },
            edge: None,
        }
    }
}
impl From<Threshold> for Monitor {
    fn from(threshold: Threshold) -> Self {
        Self {
            threshold,
            edge: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fired {
    pub monitor: usize,
    pub node: Node,
    pub volts: f64,
    pub edge: Crossing,
    pub at_ns: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    revision: u64,
    fingerprint: u64,
    advance: Advance,
    fired: Vec<Fired>,
    candidate: State,
}

impl Proposal {
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn fingerprint(&self) -> u64 {
        self.fingerprint
    }
    pub fn advance(&self) -> Advance {
        self.advance
    }
    pub fn fired(&self) -> &[Fired] {
        &self.fired
    }
    pub fn reached_ns(&self) -> u64 {
        self.advance.reached_ns
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Armed {
    monitor: usize,
    row: usize,
    node: Node,
    level: f64,
    edge: Option<Crossing>,
}

fn arm(s: &State, monitors: &[Monitor]) -> Result<Vec<Armed>, Error> {
    if monitors.len() > MAX_MONITORS {
        return Err(Error::MonitorLimit {
            limit: MAX_MONITORS,
            found: monitors.len(),
        });
    }
    let mut armed = Vec::with_capacity(monitors.len());
    for (monitor, m) in monitors.iter().enumerate() {
        if !m.threshold.volts.is_finite() {
            return Err(Error::InvalidModel);
        }
        if let Some(row) = s.node(m.threshold.node)? {
            armed.push(Armed {
                monitor,
                row,
                node: m.threshold.node,
                level: m.threshold.volts,
                edge: m.edge,
            });
        }
    }
    Ok(armed)
}

fn hit(armed: &Armed, from: f64, to: f64) -> Option<Crossing> {
    let edge = crossed(from, to, armed.level)?;
    match armed.edge {
        Some(declared) if declared != edge => None,
        _ => Some(edge),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Pending {
    from_ns: u64,
    from_x: Vec<f64>,
    to_ns: u64,
    to_x: Vec<f64>,
    fired: Vec<Fired>,
    next_step: u64,
    armed: Vec<Armed>,
}

impl Pending {
    pub(crate) fn retained_bytes(&self) -> usize {
        (self.from_x.capacity() + self.to_x.capacity()) * size_of::<f64>()
            + self.fired.capacity() * size_of::<Fired>()
            + self.armed.capacity() * size_of::<Armed>()
    }

    pub(crate) fn fingerprint(&self, put: &mut impl FnMut(u64)) {
        put(self.from_ns);
        put(self.to_ns);
        put(self.next_step);
        put(self.fired.len() as u64);
        for f in &self.fired {
            put(f.monitor as u64);
            put(f.at_ns);
        }
        put(self.armed.len() as u64);
        for a in &self.armed {
            put(a.monitor as u64);
            put(a.row as u64);
            put(a.level.to_bits());
            put(match a.edge {
                None => 0,
                Some(Crossing::Rising) => 1,
                Some(Crossing::Falling) => 2,
            });
        }
        for x in self.from_x.iter().chain(&self.to_x) {
            put(x.to_bits());
        }
    }
}

fn refined_from(plan: &Plan, s: &State, x: &[f64], ticks: u64) -> Result<Vec<f64>, Error> {
    let half = ticks as f64 * 0.5e-9;
    let mid = integrate(plan, s, x, half)?;
    integrate(plan, s, &mid, half)
}

fn resolve_tick(
    plan: &Plan,
    s: &State,
    mut coarse: Vec<f64>,
    cancel: &impl Fn() -> bool,
) -> Result<Vec<f64>, Error> {
    for parts in [4, 8, 16, 32, 64, 128, 256, 512] {
        let dt = RESOLUTION_NS as f64 * 1e-9 / f64::from(parts);
        let mut fine = s.x.clone();
        for _ in 0..parts {
            if cancel() {
                return Err(Error::Cancelled);
            }
            fine = integrate(plan, s, &fine, dt)?;
        }
        if scaled_distance(&coarse, &fine, STEP_ABSOLUTE, STEP_RELATIVE) / 3. <= 1. {
            return Ok(fine);
        }
        #[cfg(test)]
        crate::studies::rejected();
        coarse = fine;
    }
    Err(Error::TimeResolution)
}

fn take_step(
    plan: &Plan,
    s: &State,
    armed: &[Armed],
    cancel: &impl Fn() -> bool,
) -> Result<Pending, Error> {
    let mut h = s.next_step.min(s.step_limit_ns).clamp(1, u64::MAX - s.time);
    loop {
        if cancel() {
            return Err(Error::Cancelled);
        }
        let candidate = (|| {
            let coarse = integrate(plan, s, &s.x, h as f64 * 1e-9)?;
            let fine = refined(plan, s, h)?;
            let err = scaled_distance(&coarse, &fine, STEP_ABSOLUTE, STEP_RELATIVE) / 3.;
            Ok((fine, err))
        })();
        let (mut next, error) = match candidate {
            Err(Error::NonConverged) if h > RESOLUTION_NS => {
                #[cfg(test)]
                crate::studies::rejected();
                h = (h / 2).max(RESOLUTION_NS);
                continue;
            }
            other => other?,
        };
        let scale = (0.85 / error.max(1e-12).cbrt()).clamp(0.2, 3.);
        let next_step = ((h as f64 * scale) as u64).max(RESOLUTION_NS);
        if error > 1. {
            #[cfg(test)]
            crate::studies::rejected();
            if h == RESOLUTION_NS {
                next = resolve_tick(plan, s, next, cancel)?;
            } else {
                h = next_step.min(h - 1);
                continue;
            }
        }
        let mut accepted = h;
        let mut fired = Vec::new();
        if armed
            .iter()
            .any(|a| hit(a, s.x[a.row], next[a.row]).is_some())
        {
            let mut low = 0;
            while accepted - low > 1 {
                if cancel() {
                    return Err(Error::Cancelled);
                }
                let mid = low + (accepted - low) / 2;
                let sample = refined(plan, s, mid)?;
                if armed
                    .iter()
                    .any(|a| hit(a, s.x[a.row], sample[a.row]).is_some())
                {
                    accepted = mid;
                    next = sample;
                } else {
                    low = mid;
                }
            }
            let at_ns = s.time + accepted;
            for a in armed {
                if let Some(edge) = hit(a, s.x[a.row], next[a.row]) {
                    fired.push(Fired {
                        monitor: a.monitor,
                        node: a.node,
                        volts: a.level,
                        edge,
                        at_ns,
                    });
                }
            }
            fired.sort_by_key(|f| (f.at_ns, f.monitor));
        }
        #[cfg(test)]
        crate::studies::accepted(s.time + accepted);
        return Ok(Pending {
            from_ns: s.time,
            from_x: s.x.clone(),
            to_ns: s.time + accepted,
            to_x: next,
            fired,
            next_step,
            armed: armed.to_vec(),
        });
    }
}

fn run(
    plan: &Plan,
    mut s: State,
    target_ns: u64,
    armed: &[Armed],
    cancel: &impl Fn() -> bool,
) -> Result<(State, u64, Vec<Fired>), Error> {
    let mut steps = 0;
    let mut fired = Vec::new();
    if s.pending.as_ref().is_some_and(|p| p.armed != armed) {
        s.pending = None;
    }
    while s.time < target_ns {
        if cancel() {
            return Err(Error::Cancelled);
        }
        let step = match s.pending.take() {
            Some(step) => step,
            None => {
                steps += 1;
                take_step(plan, &s, armed, cancel)?
            }
        };
        if step.to_ns > target_ns {
            s.x = refined_from(plan, &s, &step.from_x, target_ns - step.from_ns)?;
            s.time = target_ns;
            s.pending = Some(step);
            break;
        }
        s.x = step.to_x;
        s.time = step.to_ns;
        s.next_step = step.next_step;
        s.asleep = settled(&s, &s.x);
        if !step.fired.is_empty() {
            #[cfg(test)]
            crate::studies::crossings(step.fired.len());
            fired = step.fired;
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
    Ok((s, steps, fired))
}

impl Group {
    pub fn advance_to(&mut self, target_ns: u64) -> Result<Advance, Error> {
        self.advance(self.revision(), target_ns, None, || false)
    }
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
        let monitors: Vec<Monitor> = threshold.into_iter().map(Monitor::from).collect();
        let armed = arm(&self.state, &monitors)?;
        if self.quiescent() || target_ns == self.time_ns() {
            self.state.time = target_ns;
            return Ok(Advance {
                reached_ns: target_ns,
                steps: 0,
                crossing: None,
            });
        }
        let (state, steps, fired) = run(&self.plan, self.get_state(), target_ns, &armed, &cancel)?;
        self.state = state;
        let crossing = fired.first().map(|f| f.edge);
        self.fired = fired;
        Ok(Advance {
            reached_ns: self.time_ns(),
            steps,
            crossing,
        })
    }
    pub fn propose(&self, target_ns: u64, monitors: &[Threshold]) -> Result<Proposal, Error> {
        let declared: Vec<Monitor> = monitors.iter().copied().map(Monitor::from).collect();
        self.propose_edges(target_ns, &declared)
    }
    pub fn propose_edges(&self, target_ns: u64, monitors: &[Monitor]) -> Result<Proposal, Error> {
        if target_ns < self.time_ns() {
            return Err(Error::PastTime);
        }
        let armed = arm(&self.state, monitors)?;
        let revision = self.state.revision;
        let fingerprint = self.fingerprint();
        if self.quiescent() || target_ns == self.time_ns() {
            let mut candidate = self.get_state();
            candidate.time = target_ns;
            return Ok(Proposal {
                revision,
                fingerprint,
                advance: Advance {
                    reached_ns: target_ns,
                    steps: 0,
                    crossing: None,
                },
                fired: Vec::new(),
                candidate,
            });
        }
        let (candidate, steps, fired) =
            run(&self.plan, self.get_state(), target_ns, &armed, &|| false)?;
        Ok(Proposal {
            revision,
            fingerprint,
            advance: Advance {
                reached_ns: candidate.time,
                steps,
                crossing: fired.first().map(|f| f.edge),
            },
            fired,
            candidate,
        })
    }
    pub fn commit(&mut self, proposal: Proposal) -> Result<Advance, Error> {
        if proposal.revision != self.state.revision {
            return Err(Error::StaleRevision {
                expected: self.state.revision,
                found: proposal.revision,
            });
        }
        if proposal.fingerprint != self.fingerprint() {
            return Err(Error::Stale);
        }
        self.state = proposal.candidate;
        self.fired = proposal.fired;
        Ok(proposal.advance)
    }
    pub fn advance_watching(
        &mut self,
        target_ns: u64,
        monitors: &[Threshold],
    ) -> Result<Advance, Error> {
        let proposal = self.propose(target_ns, monitors)?;
        self.commit(proposal)
    }
    pub fn advance_edges(
        &mut self,
        target_ns: u64,
        monitors: &[Monitor],
    ) -> Result<Advance, Error> {
        let proposal = self.propose_edges(target_ns, monitors)?;
        self.commit(proposal)
    }
    pub fn last_fired(&self) -> &[Fired] {
        &self.fired
    }
}
