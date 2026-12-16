//! Headless measurements for the 50 Hz control loop. Timing evidence lives
//! outside replay hashes. A missing allocation meter is reported as unknown.
//! The native harness can supply its thread-local monotonic allocation count.
use super::package::{Binding, Instance, Prepared};
pub use super::predict::bell::timing::{BellTiming, Cost as BellCost, bell_planning};
use super::predict::{Bell, plans, simulate};
use super::swing::{self, Conditions, Observation, PERIOD_NS, Split};
use super::{Study, run, training};
use crate::geist::digest;
use crate::geist::runtime::{
    Access, Command, Decision, Effect, Host, Limits, Motion, Pendulum, Reason, Rights, Window,
};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

mod shared;
pub use shared::{Lifecycle, OwnerBatch, Path, Resources, owner_batches, owner_lifecycle};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Schedule {
    pub warmup: u32,
    pub samples: u32,
    pub repetitions: u8,
    /// When false, measure compute cost back to back. Such runs give no
    /// evidence about scheduler wake jitter or on-time presentation.
    pub wall_paced: bool,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            warmup: 500,
            samples: 3_000,
            repetitions: 5,
            wall_paced: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Distribution {
    pub p50_ns: u64,
    pub p95_ns: u64,
    pub p99_ns: u64,
    pub worst_ns: u64,
}

pub(super) fn distribution(values: &mut [u64]) -> Distribution {
    values.sort_unstable();
    let rank = |percent: usize| values[(values.len() * percent).div_ceil(100) - 1];
    Distribution {
        p50_ns: rank(50),
        p95_ns: rank(95),
        p99_ns: rank(99),
        worst_ns: rank(100),
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Batch {
    #[serde(default)]
    pub repetition: u8,
    pub enabled: bool,
    pub instances: usize,
    pub samples: u32,
    pub wall_paced: bool,
    pub decisions: Distribution,
    pub integration: Distribution,
    pub total: Distribution,
    pub allocation_count: Option<u64>,
    pub deadline_misses: u32,
    pub minimum_slack_ns: i64,
    pub resets: u64,
    pub refusals: u64,
}

struct Slot {
    policy: Instance,
    host: Host,
    motion: Motion,
    target_rad: f64,
    last: Option<u64>,
    torque: f64,
    refusals: u64,
    resets: u64,
}

impl Slot {
    fn new(policy: &Prepared, i: usize) -> Result<Self, String> {
        let binding = Binding {
            grant: i as u64 + 1,
            ..Binding::default()
        };
        let contract = policy.compatibility(binding)?;
        if contract.hold_steps * binding.step_ns != PERIOD_NS {
            return Err("batch benchmark requires a 50 Hz policy".into());
        }
        let mut instance = policy.attach(binding)?;
        // A private, simulated comparison. It grants no Workspace access.
        instance.activate(binding.grant, true)?;
        let access = Access {
            trial: 1,
            branch: 1,
            reset: 1,
            binding: i as u64 + 1,
            grant: binding.grant,
            membership: 1,
            actor: i as u128 + 1,
            delegator: 1,
            reads: digest(b"hinge/v1"),
            rights: Rights::READ.with(Rights::TORQUE),
        };
        let limits = Limits {
            max_requests: u32::MAX,
            max_actions: u32::MAX,
            ..Limits::default()
        };
        Ok(Self {
            policy: instance,
            host: Host::new(access, limits).map_err(|_| "host admission failed")?,
            motion: Motion::default(),
            target_rad: f64::from(swing::TARGETS[i % 3]).to_radians(),
            last: None,
            torque: 0.0,
            refusals: 0,
            resets: 0,
        })
    }

    fn decide(&mut self, event: u64, enabled: bool) -> Result<(), &'static str> {
        let now = (event - 1) * PERIOD_NS;
        let access = self.host.access();
        let observation = Observation {
            motion: self.motion,
            target_rad: self.target_rad,
            elapsed_ns: self.last.map(|t| now - t),
            mask: [true; 3],
        };
        let mut hash = blake3::Hasher::new();
        hash.update(&event.to_le_bytes());
        hash.update(&observation.motion.angle.to_le_bytes());
        hash.update(&observation.motion.rate.to_le_bytes());
        hash.update(&observation.target_rad.to_le_bytes());
        let window = Window::local(now).map_err(|_| "invalid observation time")?;
        let request = self
            .host
            .ask(event, *hash.finalize().as_bytes(), window, access)
            .map_err(|_| "observation refused")?;
        let decision = if enabled {
            let sample = self
                .policy
                .sample(now, observation.mask)?
                .ok_or("missed model cadence")?;
            let (decision, duration_ns) =
                self.policy
                    .resolve(sample, now, access.grant, Some(observation))?;
            match decision {
                Decision::Apply(t) => Decision::Apply(Command::Torque {
                    nm: t.0,
                    duration_ns,
                }),
                Decision::Pass => Decision::Pass,
                Decision::Release => Decision::Release,
            }
        } else {
            Decision::Pass
        };
        let receipt = self
            .host
            .answer(
                request.reply(decision),
                access.actor,
                access,
                now,
                0,
                |action| {
                    let Decision::Apply(Command::Torque { nm, .. }) = action else {
                        return Err(Reason::Rejected);
                    };
                    Ok(Effect {
                        natural: 0.0,
                        effective: nm,
                        work_j: 0.0,
                        measurement: None,
                    })
                },
            )
            .map_err(|_| "action refused")?;
        self.torque = receipt.effective.unwrap_or(0.0);
        self.refusals += u64::from(!receipt.accepted);
        if receipt.applied.is_some() {
            self.last = Some(now);
        }
        Ok(())
    }

    fn integrate(&mut self) -> Result<(), &'static str> {
        let model = Pendulum::default();
        for _ in 0..20 {
            model.step(&mut self.motion, self.torque, 1_000_000)?;
        }
        if self.motion.angle.abs() > std::f64::consts::FRAC_PI_4 {
            self.motion = Motion::default();
            self.last = None;
            self.resets += 1;
        }
        Ok(())
    }
}

pub(super) fn nanos(d: Duration) -> u64 {
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

fn measure(
    model: &Prepared,
    instances: usize,
    repetition: u8,
    enabled: bool,
    schedule: Schedule,
    allocations: &impl Fn() -> Option<u64>,
    stop: &impl Fn() -> bool,
) -> Result<Batch, String> {
    let mut slots = (0..instances)
        .map(|i| Slot::new(model, i))
        .collect::<Result<Vec<_>, _>>()?;
    let mut decisions = Vec::with_capacity(schedule.samples as usize);
    let mut integration = Vec::with_capacity(schedule.samples as usize);
    let mut totals = Vec::with_capacity(schedule.samples as usize);
    let mut deadline_misses = 0;
    let mut allocation_count = Some(0_u64);
    let mut minimum_slack_ns = PERIOD_NS as i64;
    let epoch = Instant::now();
    for i in 0..schedule.warmup + schedule.samples {
        if stop() {
            return Err("batch measurement cancelled".into());
        }
        let due = epoch + Duration::from_nanos(u64::from(i) * PERIOD_NS);
        if schedule.wall_paced
            && let Some(wait) = due.checked_duration_since(Instant::now())
        {
            std::thread::sleep(wait);
        }
        let event = u64::from(i) + 1;
        let initial = allocations();
        let begin = Instant::now();
        for slot in &mut slots {
            slot.decide(event, enabled)?;
        }
        let solved = Instant::now();
        let final_count = allocations();
        let physics = Instant::now();
        for slot in &mut slots {
            slot.integrate()?;
        }
        let end = Instant::now();
        if i < schedule.warmup {
            if i + 1 == schedule.warmup {
                for slot in &mut slots {
                    slot.resets = 0;
                    slot.refusals = 0;
                }
            }
            continue;
        }
        let elapsed_ns = nanos(end - if schedule.wall_paced { due } else { begin });
        let slack = PERIOD_NS as i64 - elapsed_ns.min(i64::MAX as u64) as i64;
        minimum_slack_ns = minimum_slack_ns.min(slack);
        deadline_misses += u32::from(slack < 0);
        allocation_count =
            allocation_count.and_then(|n| n.checked_add(final_count?.checked_sub(initial?)?));
        decisions.push(nanos(solved - begin));
        integration.push(nanos(end - physics));
        totals.push(elapsed_ns);
    }
    Ok(Batch {
        repetition,
        enabled,
        instances,
        samples: schedule.samples,
        wall_paced: schedule.wall_paced,
        decisions: distribution(&mut decisions),
        integration: distribution(&mut integration),
        total: distribution(&mut totals),
        allocation_count,
        deadline_misses,
        minimum_slack_ns,
        resets: slots.iter().map(|s| s.resets).sum(),
        refusals: slots.iter().map(|s| s.refusals).sum(),
    })
}

/// Alternate order to avoid measuring one side only after warm-up. An
/// optional monotonic counter may come from the measurement build.
pub fn batches(
    model: &Prepared,
    schedule: Schedule,
    allocations: impl Fn() -> Option<u64>,
    stop: impl Fn() -> bool,
) -> Result<Vec<Batch>, String> {
    if !(1..=100_000).contains(&schedule.samples)
        || schedule.warmup > 100_000
        || !(1..=10).contains(&schedule.repetitions)
    {
        return Err("invalid measurement budget".into());
    }
    let mut results = Vec::new();
    for instances in [1, 10, 100] {
        for run in 0..schedule.repetitions {
            for enabled in [run % 2 == 1, run % 2 == 0] {
                results.push(measure(
                    model,
                    instances,
                    run,
                    enabled,
                    schedule,
                    &allocations,
                    &stop,
                )?);
            }
        }
    }
    Ok(results)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Rate {
    pub elapsed_ns: u64,
    pub trials: u64,
    pub physics_steps: u64,
    pub feasible: u64,
    pub trials_per_s: f64,
    pub simulated_seconds_per_s: f64,
    pub feasible_per_million_steps: f64,
}

fn rate(start: Instant, trials: u64, physics_steps: u64, feasible: u64) -> Rate {
    let elapsed_ns = nanos(start.elapsed()).max(1);
    Rate {
        elapsed_ns,
        trials,
        physics_steps,
        feasible,
        trials_per_s: trials as f64 * 1e9 / elapsed_ns as f64,
        simulated_seconds_per_s: physics_steps as f64 * 1e6 / elapsed_ns as f64,
        feasible_per_million_steps: feasible as f64 * 1e6 / physics_steps as f64,
    }
}

/// The first measurement covers all 19 bell candidates. The second
/// covers all training, validation and final starts under frozen weights.
pub fn throughput(model: &Prepared, stop: impl Fn() -> bool) -> Result<[Rate; 2], String> {
    let mut passed = 0;
    let start = Instant::now();
    let plans = plans();
    for &plan in &plans {
        if stop() {
            return Err("throughput cancelled".into());
        }
        passed += u64::from(simulate(Bell::default(), plan)?.feasible());
    }
    let bells = rate(
        start,
        plans.len() as u64,
        plans.len() as u64 * 2_000,
        passed,
    );
    let (mut trials, mut steps, mut feasible) = (0, 0, 0);
    let start = Instant::now();
    for split in [Split::Train, Split::Validation, Split::Final] {
        for fixture in training::starts(split) {
            if stop() {
                return Err("throughput cancelled".into());
            }
            let episode = swing::trial(fixture, Conditions::Nominal, 1_000_000, false, |o| {
                model.choose(o).map_err(Into::into)
            })?;
            steps += u64::from(episode.score.steps);
            trials += 1;
            feasible += u64::from(episode.score.feasible);
        }
    }
    Ok([bells, rate(start, trials, steps, feasible)])
}

/// One nominal teacher trajectory from rest at the middle swing target.
/// Charge decisions, integration and scoring. A truncated learned rollout
/// cannot stand in for the full twenty seconds of this reference task.
pub fn reference_swing() -> Result<Rate, String> {
    let initial = swing::Start::rest(20);
    let start = Instant::now();
    let episode = swing::trial(initial, Conditions::Nominal, 1_000_000, false, |o| {
        Ok(swing::teacher(o))
    })?;
    Ok(rate(start, 1, episode.score.steps.into(), episode.score.feasible.into()))
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Cancellation {
    pub acknowledgement_ns: Option<u64>,
    pub checkpoint_bytes: usize,
}

/// Measure from the requested deadline through actual return, including
/// polling delay and checkpoint encoding. A completed job has no sample.
pub fn stop_latency(study: Study, after: Duration) -> Result<Cancellation, String> {
    if !matches!(
        study,
        Study::Swing { .. } | Study::Bell | Study::Resume { .. }
    ) {
        return Err("stop timing supports swing training and bell planning".into());
    }
    let start = Instant::now();
    let seen = std::cell::Cell::new(false);
    let result = run(study, || {
        let requested = start.elapsed() >= after;
        seen.set(requested);
        requested
    });
    let elapsed = start.elapsed();
    let checkpoint_bytes = match result {
        Ok(report) => report.checkpoint.map_or(0, |bytes| bytes.len()),
        Err(error) if seen.get() && error.contains("cancelled") => 0,
        Err(error) => return Err(error),
    };
    Ok(Cancellation {
        acknowledgement_ns: seen.get().then(|| nanos(elapsed.saturating_sub(after))),
        checkpoint_bytes,
    })
}
