//! Exercise the deployed common binding, arbitration, owner and integration
//! together. The checked reference intentionally requests the full schema
//! at each boundary instead of relying on an identity/revision shortcut.
use super::{Distribution, Motion, PERIOD_NS, Prepared, Schedule, Slot, distribution, nanos, swing};
use crate::geist::{
    Digest,
    control::{
        Binding, Combination, Command, Controller, ControllerSet, Decision, Feature, Mode,
        ObservationFault, Priority, Schema, model::Model, trial::{Objective, Problem, Simulation, World},
    },
};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Path { Passive, Reference, Prepared, Checked }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OwnerBatch {
    pub route: Path,
    pub repetition: u8,
    pub roles: usize,
    pub samples: u32,
    pub wall_paced: bool,
    pub cold_ns: u64,
    /// Every successful open during admission, including compatibility
    /// probes. The deployed instances share one retained set of weights.
    pub model_loads: usize,
    pub hot_model_loads: usize,
    pub shared_instances: usize,
    pub checkpoint_bytes: usize,
    pub decision: Distribution,
    pub integration: Distribution,
    pub wake: Distribution,
    pub total: Distribution,
    pub minimum_slack_ns: i64,
    pub missed: u32,
    pub skipped: u64,
    pub duplicate: u64,
    pub resets: u64,
    pub refusals: u64,
    pub owner_calls: u64,
    pub level_payload_bytes: u64,
    pub trace: Digest,
    pub allocations: Option<u64>,
    pub release_allocations: Option<u64>,
    pub interruption_allocations: Option<u64>,
    pub decision_budget_met: bool,
}

struct Hinge {
    plant: Simulation,
    checked: bool,
    writes: u64,
    levels: u64,
    // Inject an unavailable or malformed owner reading only for interruptions.
    first_reading: Option<Option<f64>>,
}

impl Feature for Hinge {
    fn schema(&self) -> Result<Schema, String> { self.plant.schema() }
    fn identity(&self) -> Option<&str> {
        if self.checked { None } else { self.plant.identity() }
    }
    fn stamp(&self) -> Option<u64> {
        if self.checked { None } else { self.plant.stamp() }
    }
    fn read(&self, i: usize) -> Option<f64> {
        if i == 0 && let Some(value) = self.first_reading {
            return value;
        }
        self.plant.read(i)
    }
    fn apply(&mut self, commands: &[Command]) -> Result<(), String> {
        self.plant.apply(commands)?;
        self.writes += 1;
        self.levels += commands.len() as u64;
        Ok(())
    }
    fn release(&mut self) -> Result<(), String> {
        self.plant.release()?;
        self.writes += 1;
        Ok(())
    }
}

struct Role {
    owner: Hinge,
    baseline: Option<Box<Slot>>,
    active: Option<ControllerSet>,
    resets: u64,
    refused: u64,
    skipped: u64,
    duplicate: u64,
    previous: Option<u64>,
    applied: bool,
}

fn install(owner: &Hinge, base: &Controller, activation: u64) -> Result<ControllerSet,String> {
    let priority = Priority { activation, rank: 1, preemptible: false };
    ControllerSet::prepare(owner, vec![(priority,base.fork(owner,Mode::Live)?)],
        vec![Combination::default()],1)
}

impl Role {
    fn decide(&mut self, at: u64) -> Result<(), String> {
        if let Some(previous) = self.previous {
            self.skipped += (at.saturating_sub(previous) / PERIOD_NS).saturating_sub(1);
            self.duplicate += u64::from(at <= previous);
        }
        self.previous = Some(at);
        if self.owner.plant.now() != at {
            return Err("Controller and integrator clocks diverged".into());
        }
        if let Some(slot) = &mut self.baseline {
            slot.motion = Motion {
                angle: self.owner.plant.state()[0], rate: self.owner.plant.state()[1],
            };
            slot.decide(at / PERIOD_NS + 1, true)?;
            self.refused = slot.refusals;
            self.applied = slot.torque != 0.;
            if self.applied {
                self.owner.apply(&[Command { port: 0, value: slot.torque }])?;
            } else {
                self.owner.release()?;
            }
        }
        if let Some(set) = &mut self.active {
            set.tick(&mut self.owner, at)?;
            let receipt = set.receipts()[0];
            self.applied = receipt.decision == Decision::Applied;
            self.refused += u64::from(receipt.conflict.is_some()
                || !matches!(receipt.decision, Decision::Applied | Decision::Pass));
            if self.applied && receipt.until_ns != Some(at + PERIOD_NS) {
                return Err("Unexpected torque hold duration".into());
            }
        }
        Ok(())
    }

    fn advance(&mut self) -> Result<(), String> {
        self.owner.plant.advance()?;
        if self.owner.plant.state()[0].abs() > std::f64::consts::FRAC_PI_4 {
            self.owner.plant.reset_hinge_state()?;
            self.resets += 1;
            if let Some(slot) = &mut self.baseline {
                slot.last = None;
            }
        }
        Ok(())
    }

    fn trace(&self, h: &mut blake3::Hasher) {
        h.update(&[u8::from(self.applied)]);
        h.update(&self.owner.plant.levels()[0].to_le_bytes());
        for x in self.owner.plant.state() { h.update(&x.to_le_bytes()); }
    }

    fn clear_counts(&mut self) {
        self.owner.writes = 0;
        self.owner.levels = 0;
        self.refused = 0;
        self.resets = 0;
        self.skipped = 0;
        self.duplicate = 0;
        if let Some(slot) = &mut self.baseline { slot.refusals = 0; }
    }

    fn release(&mut self) -> Result<(), String> {
        if let Some(set) = &mut self.active {
            set.release(&mut self.owner)?;
            if set.next_deadline().is_some() || !set.effective().is_empty() {
                return Err("A released activation retained a deadline or an effective command".into());
            }
        } else {
            self.owner.release()?;
        }
        if self.owner.plant.levels() != [0.] {
            return Err("The old controller still owns a hold".into());
        }
        Ok(())
    }
}

fn hinge(i: usize) -> Result<(Problem, Schema), String> {
    let world = World::Hinge {
        body: Default::default(), start: Motion::default(), wind_nm: 0.,
        target_rad: f64::from(swing::TARGETS[i % 3]).to_radians(),
    };
    let schema = world.snapshot()?.schema;
    let mut binding = Binding::direct(&schema, PERIOD_NS);
    binding.senses.truncate(3);
    binding.outputs = 2;
    binding.gate = Some(1);
    Ok((Problem { world, binding, goal: Objective::default() }, schema))
}

fn owners(bytes: &[u8], route: Path, count: usize) -> Result<Vec<Role>, String> {
    let mut roles = Vec::with_capacity(count);
    let reference = (route == Path::Reference).then(|| Prepared::open(bytes)).transpose()?;
    let mut base = None;
    for i in 0..count {
        let (problem, schema) = hinge(i)?;
        let owner = Hinge { plant: Simulation::new(&problem,None)?, checked: route == Path::Checked, writes: 0, levels: 0, first_reading: None };
        let active = if matches!(route, Path::Prepared | Path::Checked) {
            if base.is_none() {
                let model = Model::legacy(bytes.to_vec())?;
                base = Some(Controller::attach(&schema,&problem.binding,&model,&owner,Mode::Live)?);
            }
            Some(install(&owner,base.as_ref().ok_or("Missing controller")?,i as u64 + 1)?)
        } else { None };
        let baseline = reference.as_ref().map(|p| Slot::new(p,i).map(Box::new)).transpose()?;
        roles.push(Role { owner, baseline, active, resets: 0, refused: 0, skipped: 0, duplicate: 0,
            previous: None, applied: false });
    }
    Ok(roles)
}

fn delta(before: Option<u64>, after: Option<u64>) -> Option<u64> { after?.checked_sub(before?) }

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Resources {
    pub deadlines: usize,
    pub held_outputs: usize,
    pub live_bytes: i64,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Lifecycle {
    pub activated: Resources,
    pub prepared_replacement: Resources,
    pub replaced: Resources,
    pub released: Resources,
    pub retired: Resources,
}

/// Exercise two successive generations on the same owners, outside the
/// clock harness. No per-sample timing vectors exist in this interval.
pub fn owner_lifecycle(
    bytes: &[u8],
    count: usize,
    live_bytes: impl Fn() -> i64,
) -> Result<Lifecycle, String> {
    if !matches!(count, 1 | 10 | 100) {
        return Err("Choose a reference controller scale".into());
    }
    let inspect = |group: &[Role]| Resources {
        deadlines: group.iter().filter_map(|r| r.active.as_ref()?.next_deadline()).count(),
        held_outputs: group.iter().filter(|r| r.owner.plant.levels()[0] != 0.).count(),
        live_bytes: live_bytes(),
    };
    let mut group = owners(bytes, Path::Prepared, count)?;
    for role in &mut group {
        role.decide(0)?;
        role.advance()?;
    }
    let activated = inspect(&group);
    let next = {
        let (problem, schema) = hinge(0)?;
        let model = Model::legacy(bytes.to_vec())?;
        let base = Controller::attach(&schema, &problem.binding, &model, &group[0].owner, Mode::Live)?;
        group.iter().enumerate().map(|(i, role)| {
            install(&role.owner, &base, (count + i + 1) as u64)
        }).collect::<Result<Vec<_>, _>>()?
    };
    let prepared_replacement = inspect(&group);
    for (i, (role, replacement)) in group.iter_mut().zip(next).enumerate() {
        role.release()?;
        role.active = Some(replacement);
        role.decide(PERIOD_NS)?;
        let receipt = role.active.as_ref().ok_or("Missing replacement")?.receipts()[0];
        if receipt.activation != (count + i + 1) as u64 || role.refused != 0 {
            return Err("An obsolete controller issued the replacement decision".into());
        }
        role.advance()?;
    }
    let replaced = inspect(&group);
    for role in &mut group {
        role.release()?;
    }
    let released = inspect(&group);
    drop(group);
    Ok(Lifecycle { activated, prepared_replacement, replaced, released, retired: inspect(&[]) })
}

/// Force a hold before testing missing/expired input, replacement, withdrawal
/// and explicit cancellation. Replacements are fully prepared before timing.
fn interruptions(
    bytes: &[u8], route: Path, allocations: &impl Fn() -> Option<u64>,
) -> Result<Option<u64>,String> {
    if !matches!(route,Path::Prepared | Path::Checked) { return Ok(None); }
    let (problem, schema) = hinge(0)?;
    let sim = Simulation::new(&problem,None)?;
    let mut owner = Hinge{ plant:sim,checked:route==Path::Checked,writes:0,levels:0,first_reading:None };
    let model = Model::legacy(bytes.to_vec())?;
    let base = Controller::attach(&schema,&problem.binding,&model,&owner,Mode::Live)?;
    let mut a = install(&owner,&base,1)?;
    let mut b = install(&owner,&base,2)?;
    // A deliberately shorter grant exercises expiry in isolation, while the
    // model still has its normal 20 ms cadence. Hold the observation fixed.
    let mut short = problem.binding.clone();
    short.hold_ns = PERIOD_NS / 2;
    let short_base = Controller::attach(&schema,&short,&model,&owner,Mode::Live)?;
    let mut expiry = install(&owner,&short_base,3)?;
    expiry.tick(&mut owner,0)?;
    let torque = owner.plant.levels()[0];
    if torque.abs() != 0.5 || expiry.next_deadline() != Some(short.hold_ns) {
        return Err("The interruption fixture needs a real swing hold".into());
    }
    let begin = allocations();
    expiry.tick(&mut owner,short.hold_ns - 1)?;
    if owner.plant.levels()[0] != torque || expiry.receipts()[0].decision != Decision::Waiting {
        return Err("Torque expired before the granted deadline".into());
    }
    expiry.tick(&mut owner,short.hold_ns)?;
    if owner.plant.levels()[0] != 0. || expiry.receipts()[0].decision != Decision::Expired
        || expiry.next_deadline() != Some(PERIOD_NS) {
        return Err("Torque did not expire independently of the next decision".into());
    }
    expiry.release(&mut owner)?;
    let mut at = PERIOD_NS;
    a.tick(&mut owner,at)?;
    if owner.plant.levels()[0] != torque { return Err("First hold failed".into()); }
    for bad in [None, Some(f64::NAN), Some(f64::INFINITY)] {
        let expected = if bad.is_none() {
            ObservationFault::Missing(0)
        } else {
            ObservationFault::Invalid(0)
        };
        owner.first_reading = Some(bad);
        at += PERIOD_NS;
        a.tick(&mut owner, at)?;
        if owner.plant.levels()[0] != 0. || a.receipts()[0].observation_fault != Some(expected) {
            return Err("An invalid reading failed to retire the previous torque".into());
        }
        owner.first_reading = None;
        at += PERIOD_NS;
        a.tick(&mut owner, at)?;
        if owner.plant.levels()[0] != torque || a.receipts()[0].observation_fault.is_some() {
            return Err("The controller failed to recover on a fresh reading".into());
        }
    }
    a.manual(0, true)?;
    at += PERIOD_NS;
    a.tick(&mut owner, at)?;
    if owner.plant.levels()[0] != 0. { return Err("Manual takeover retained torque".into()); }
    a.manual(0, false)?;
    at += PERIOD_NS;
    a.tick(&mut owner, at)?;
    if owner.plant.levels()[0] != torque { return Err("Manual release stalled control".into()); }
    a.withdraw(1)?;
    at += PERIOD_NS;
    a.tick(&mut owner,at)?;
    if owner.plant.levels()[0] != 0. { return Err("Old lease survived replacement".into()); }
    b.tick(&mut owner,at)?;
    if owner.plant.levels()[0] != torque { return Err("Replacement failed".into()); }
    b.release(&mut owner)?;
    if owner.plant.levels()[0] != 0. { return Err("Cancellation failed".into()); }
    Ok(delta(begin,allocations()))
}

fn measure(
    bytes: &[u8], route: Path, count: usize, repetition: u8, schedule: Schedule,
    allocations: &impl Fn() -> Option<u64>, stop: &impl Fn() -> bool,
) -> Result<OwnerBatch,String> {
    let loads = super::super::package::package_loads();
    let start = Instant::now();
    let mut group = owners(bytes,route,count)?;
    let cold_ns = nanos(start.elapsed());
    let prepared = super::super::package::package_loads();
    let mut decisions = Vec::with_capacity(schedule.samples as usize);
    let mut integration = Vec::with_capacity(schedule.samples as usize);
    let mut wake = Vec::with_capacity(schedule.samples as usize);
    let mut total = Vec::with_capacity(schedule.samples as usize);
    let mut slack = i64::MAX;
    let mut missed = 0;
    let mut allocated = Some(0u64);
    let mut hash = blake3::Hasher::new();
    let epoch = Instant::now();
    for i in 0..schedule.warmup + schedule.samples {
        if stop() { return Err("Owner measurement cancelled".into()); }
        let at = u64::from(i) * PERIOD_NS;
        let due = epoch + Duration::from_nanos(at);
        if schedule.wall_paced && let Some(wait) = due.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
        let before = allocations();
        let begin = Instant::now();
        hash.update(&at.to_le_bytes());
        for role in &mut group {
            role.decide(at)?;
            role.trace(&mut hash);
        }
        let decision = Instant::now();
        for role in &mut group { role.advance()?; }
        let end = Instant::now();
        let after = allocations();
        if i < schedule.warmup {
            if i + 1 == schedule.warmup {
                for role in &mut group { role.clear_counts(); }
            }
            continue;
        }
        let delay = if schedule.wall_paced { nanos(begin.saturating_duration_since(due)) } else { 0 };
        let elapsed = nanos(end - begin).saturating_add(delay);
        let margin = PERIOD_NS as i64 - elapsed.min(i64::MAX as u64) as i64;
        slack = slack.min(margin);
        missed += u32::from(margin < 0);
        allocated = allocated.and_then(|n| n.checked_add(delta(before,after)?));
        decisions.push(nanos(decision - begin));
        integration.push(nanos(end - decision));
        total.push(elapsed);
        wake.push(delay);
    }
    let owner_calls = group.iter().map(|r| r.owner.writes).sum();
    let level_payload_bytes = group.iter().map(|r|r.owner.levels * size_of::<f64>() as u64).sum();
    let hot_model_loads = super::super::package::package_loads().saturating_sub(prepared);
    let before = allocations();
    for role in &mut group { role.release()?; }
    let release_allocations = delta(before,allocations());
    let decision = distribution(&mut decisions);
    let refusals = group.iter().map(|r| r.refused).sum();
    let skipped = group.iter().map(|r| r.skipped).sum();
    let duplicate = group.iter().map(|r| r.duplicate).sum();
    Ok(OwnerBatch {
        route, repetition, roles: count, samples: schedule.samples, wall_paced: schedule.wall_paced,
        cold_ns, model_loads: prepared.saturating_sub(loads), hot_model_loads, level_payload_bytes,
        shared_instances: if route == Path::Passive { 0 } else { count },
        checkpoint_bytes: if route == Path::Passive { 0 } else { bytes.len() },
        decision, wake: distribution(&mut wake), total: distribution(&mut total),
        integration: distribution(&mut integration), minimum_slack_ns: slack, missed, skipped,
        duplicate, refusals, resets: group.iter().map(|r| r.resets).sum(), owner_calls,
        trace: *hash.finalize().as_bytes(), allocations: allocated, release_allocations,
        interruption_allocations: interruptions(bytes,route,allocations)?,
        decision_budget_met: decision.p99_ns <= 1_000_000 && missed == 0 && skipped == 0
            && duplicate == 0 && refusals == 0 && hot_model_loads == 0,
    })
}

/// Session-independent repetitions. Rotate paths to vary thermal order.
/// Equal traces are a prerequisite for comparing controlled-path timings.
pub fn owner_batches(
    bytes: &[u8], schedule: Schedule, allocations: impl Fn() -> Option<u64>,
    stop: impl Fn() -> bool,
) -> Result<Vec<OwnerBatch>, String> {
    if !(1..=100_000).contains(&schedule.samples) || schedule.warmup > 100_000
        || !(1..=10).contains(&schedule.repetitions)
    { return Err("Invalid shared owner measurement schedule".into()); }
    let mut result = vec![];
    let mut paths = [Path::Passive,Path::Reference,Path::Prepared,Path::Checked];
    let preflight = Schedule { warmup: 0, samples: 32, repetitions: 1, wall_paced: false };
    let mut expected = None;
    for p in [Path::Reference,Path::Prepared,Path::Checked] {
        let sample = measure(bytes,p,3,0,preflight,&allocations,&stop)?;
        if expected.replace(sample.trace).is_some_and(|v| v != sample.trace) {
            return Err("Binding, owner and reference disagree before timing".into());
        }
    }
    for count in [1,10,100] {
        for repetition in 0..schedule.repetitions {
            let mut trace = None;
            for path in paths {
                let sample = measure(bytes,path,count,repetition,schedule,&allocations,&stop)?;
                if path != Path::Passive && trace.replace(sample.trace).is_some_and(|v| v != sample.trace) {
                    return Err("Controlled traces differ under the same decision schedule".into());
                }
                result.push(sample);
            }
            paths.rotate_left(1);
        }
    }
    Ok(result)
}
