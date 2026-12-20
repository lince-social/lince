//! Communication-point transactions for coordinated domain inputs. Snapshots stay on
//! the owner thread. Long captures keep domain bytes plus the external event log.
//!
//! # A model switch is one of them (Fidelity, "Switching a running object")
//!
//! [`Transaction`] makes replacing the model that owns a group of domains a transaction with four
//! properties:
//!
//! 1. Due inputs settle in **one deterministic order** — by domain, then port, then the order
//!    they were staged in — at an accepted time, **before** anything is swapped.
//! 2. Ownership transfers **exactly once**. The previous owner's jobs and timers are retired
//!    (it is paused, so nothing it had pending can still fire) and its generation is spent, so a
//!    **late result** from it is refused with [`crate::Refusal::Retired`].
//! 3. An event exactly at the switch is delivered **once**: it settles with the due inputs and is
//!    not staged again.
//! 4. A failure or a cancellation is an outcome, not a flag: [`Handover::KeptPrevious`] leaves
//!    the last valid owner in place when there is one, and [`Handover::Paused`] stops the whole
//!    affected group when there is not.
//!
//! # State maps stay beside their evaluators
//!
//! A switch carries a [`StateMap`]: bytes the evaluator supplies and the evaluator reads back.
//! **The kernel deliberately cannot read it.** It has no schema for it, never inspects or
//! rewrites it, and never decides from it — mapping phase, stored charge or energy is the
//! evaluator's, beside the model that understands those words. The kernel only guarantees that
//! the bytes reach the new owner with the switch they belong to, or do not reach it at all.

use super::{DomainId, Master, Mode, Wire};
use lince_wire::stepping::{
    Advanced, Causality, Clock, Port, PortId, Snapshot, Stamp, StepError, Time, Value,
};

use crate::refusal::Refusal;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Input {
    pub domain: DomainId,
    pub port: PortId,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettleError {
    Past,
    /// The current point was rolled back before publication.
    Cancelled { at: Time },
    TooManyInputs,
    DuplicateWriter(DomainId, PortId),
    Delivery(DomainId, StepError),
    Stalled {
        domain: DomainId,
        at: Time,
    },
    Rounds {
        at: Time,
        last: Option<Wire>,
    },
    /// A domain overran its own budget: when the rounds at the point ran out it still had work
    /// due there. An overrun, not a failure to converge.
    Behind {
        domain: DomainId,
        at: Time,
    },
    Guard {
        domain: DomainId,
        at: Time,
        path: Vec<Stamp>,
    },
    MissingOutput(DomainId, PortId),
    Incompatible,
    Restore(DomainId),
    /// The domain stopped at `stop` (master time), before the point `at`, with an event of its
    /// own ([`lince_wire::stepping::Stepping::early_return`]). The checked advance
    /// ([`Master::try_advance_to`]) accepts it: the peers go back, everyone agrees on `stop`, and
    /// the event is processed there once. Every other path refuses it with this error, having
    /// rolled everyone back to the last complete point.
    Early {
        domain: DomainId,
        at: Time,
        stop: Time,
    },
    /// An early return that cannot be accepted: no progress, a stop at or past the point asked
    /// for, or a time the domain reports that is not where it says it stopped.
    EarlyRefused {
        domain: DomainId,
        at: Time,
        stop: Time,
        why: &'static str,
    },
    /// The domain can no longer advance ([`lince_wire::stepping::Stepping::advance_failure`]):
    /// an external worker was lost, or its model refused the step. Never a reached point.
    Failed {
        domain: DomainId,
        at: Time,
        reason: String,
    },
}

#[derive(Debug)]
struct Frozen {
    name: String,
    clock: Clock,
    ports: Vec<Port>,
    initial_hash: u64,
    mode: Mode,
    offset: Time,
    state: Snapshot,
}

/// Synchronized fork point. Carries the actual last deliveries, including those
/// whose source changed while a domain was paused.
#[derive(Debug)]
pub struct Checkpoint {
    now: Time,
    wakes: u64,
    sources: super::Wakes,
    entries: Vec<Frozen>,
    wires: Vec<Wire>,
    delivered: Vec<Option<Value>>,
    behind_len: usize,
}

impl Checkpoint {
    pub fn now(&self) -> Time {
        self.now
    }
}

/// Restore each peer independently. Losing one process must not prevent
/// later peers in the list from returning to the complete boundary.
fn restore(entry: &mut super::Entry, saved: &Snapshot) -> bool {
    let domain = &mut entry.domain;
    let ok = if domain.advance_failure().is_some() {
        domain.recover_failed_point(saved).is_ok()
    } else {
        let restored = domain.set_state(saved).is_ok();
        if domain.advance_failure().is_some() {
            let _ = domain.recover_failed_point(saved);
            return false;
        }
        restored
    };
    ok && domain.now() == saved.time && domain.state_hash() == saved.hash
}

impl Master {
    /// For a fresh master whose domains have already been decoded at this time.
    pub fn at(now: Time) -> Self {
        Self { now, ..Self::new() }
    }

    pub fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            now: self.now,
            wakes: self.wakes,
            sources: self.sources,
            entries: self
                .entries
                .iter()
                .map(|e| Frozen {
                    name: e.domain.name().to_owned(),
                    clock: e.domain.clock(),
                    ports: e.domain.ports().to_vec(),
                    initial_hash: e.initial.hash,
                    mode: e.mode,
                    offset: e.offset,
                    state: e.domain.get_state(),
                })
                .collect(),
            wires: self.wires.clone(),
            delivered: self.delivered.clone(),
            behind_len: self.behind.len(),
        }
    }

    fn require_rollback(&self, at: Time) -> Result<(), SettleError> {
        for (i, entry) in self.entries.iter().enumerate() {
            if let Some(reason) = entry.domain.advance_failure()
                .or_else(||entry.domain.rollback_unavailable()) {
                return Err(SettleError::Failed { domain: i as DomainId, at, reason })
            }
        }
        Ok(())
    }

    /// The capture itself can lose a worker. Check the outcome before delivering
    /// a single input or advancing the first domain.
    pub(super) fn rollback_point(&self, at: Time) -> Result<Checkpoint, SettleError> {
        self.require_rollback(at)?;
        let saved = self.checkpoint();
        self.require_rollback(at)?;
        Ok(saved)
    }

    pub(super) fn load_point(&mut self, checkpoint: &Checkpoint) -> Result<(), SettleError> {
        self.load_point_except(checkpoint, None)
    }

    /// [`Master::load_point`] for every domain but `keep`, which stays where it stands: the one
    /// that returned early keeps the state it stopped in, so its event is not processed twice.
    fn load_point_except(
        &mut self,
        checkpoint: &Checkpoint,
        keep: Option<DomainId>,
    ) -> Result<(), SettleError> {
        let mut error = None;
        for (i, (e, saved)) in self.entries.iter_mut().zip(&checkpoint.entries).enumerate() {
            if keep != Some(i as DomainId) && !restore(e, &saved.state) && error.is_none() {
                error = Some(SettleError::Restore(i as DomainId));
            }
            e.mode = saved.mode;
            e.offset = saved.offset;
        }
        self.delivered.clone_from(&checkpoint.delivered);
        self.now = checkpoint.now;
        self.wakes = checkpoint.wakes;
        self.sources = checkpoint.sources;
        self.behind.truncate(checkpoint.behind_len);
        self.early.retain(|&(_, time)| time <= checkpoint.now);
        error.map_or(Ok(()), Err)
    }

    /// Restore time as well as state. For cross-world forks, call this on a
    /// scratch master rebuilt from the same source and swap it in only on success.
    pub fn rewind(&mut self, checkpoint: &Checkpoint) -> Result<(), SettleError> {
        if self.entries.len() != checkpoint.entries.len()
            || self.wires != checkpoint.wires
            || self
                .entries
                .iter()
                .zip(&checkpoint.entries)
                .any(|(e, saved)| {
                    e.domain.name() != saved.name
                        || e.domain.clock() != saved.clock
                        || e.domain.ports() != saved.ports
                        || e.initial.hash != saved.initial_hash
                })
        {
            return Err(SettleError::Incompatible);
        }
        let before = self.rollback_point(checkpoint.now)?;
        if let Err(error) = self.load_point(checkpoint) {
            self.load_point(&before)?;
            return Err(error);
        }
        Ok(())
    }

    fn validate_input(&self, input: Input) -> Result<(), SettleError> {
        let Input {
            domain,
            port,
            value,
        } = input;
        let endpoint = self
            .entries
            .get(domain as usize)
            .and_then(|e| e.domain.ports().get(port as usize))
            .ok_or(SettleError::Delivery(domain, StepError::NoSuchPort(port)))?;
        if endpoint.causality != Causality::Input {
            return Err(SettleError::Delivery(domain, StepError::NotAnInput(port)));
        }
        if !value.fits(endpoint.ty) || value.as_real().is_some_and(|v| !v.is_finite()) {
            return Err(SettleError::Delivery(
                domain,
                StepError::WrongType {
                    port,
                    expected: endpoint.ty,
                },
            ));
        }
        Ok(())
    }

    /// A single owner per receiver. Direct inputs are events, so even identical
    /// values in consecutive batches reach the domain. A wire carries levels.
    pub fn batch(&mut self, inputs: &[Input]) -> Result<Advanced, SettleError> {
        if inputs.len() > 4096 {
            return Err(SettleError::TooManyInputs);
        }
        self.one_writer(inputs)?;
        for input in inputs {
            self.validate_input(*input)?;
        }
        self.transaction(self.now, inputs)
    }

    fn one_writer(&self, inputs: &[Input]) -> Result<(), SettleError> {
        let mut writers = std::collections::BTreeSet::new();
        for to in self
            .wires
            .iter()
            .map(|wire| wire.to)
            .chain(inputs.iter().map(|i| (i.domain, i.port)))
        {
            if !writers.insert(to) {
                return Err(SettleError::DuplicateWriter(to.0, to.1));
            }
        }
        Ok(())
    }

    /// Resolve to the last complete communication point on failure. This path
    /// pays for rollback support. A closed, infallible hot solver can still use
    /// the allocation-free advance_to after validating a step.
    pub fn try_advance_to(&mut self, t: Time) -> Result<Advanced, SettleError> {
        self.try_advance_until(t, || false)
    }

    /// Like try_advance_to, polling between domain calls, during a retry
    /// and immediately before committing the new boundary.
    pub fn try_advance_until(
        &mut self,
        t: Time,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Advanced, SettleError> {
        if t < self.now {
            return Err(SettleError::Past);
        }
        self.one_writer(&[])?;
        let mut work = 0_u32;
        loop {
            let due = self.next_due().filter(|&at| at <= t);
            let point = due.unwrap_or(t).max(self.now);
            let result = self.checked_point_until(point, &mut cancelled)?;
            if due.is_some() && result.reached == point {
                self.wakes = self.wakes.saturating_add(1);
                self.sources.deadlines = self.sources.deadlines.saturating_add(1);
            }
            work = work.saturating_add(result.work);
            // An early return stands the run at an earlier boundary: go on from there.
            if result.reached == t {
                return Ok(Advanced { reached: t, work });
            }
        }
    }

    pub(super) fn advance_checked_batch(
        &mut self, to: Stamp, batch: super::Batch,
    ) -> Result<super::Advanced, Refusal> {
        let refused = |at, error: SettleError| Refusal::Unsettled {
            at, what: super::settle_reason(&error),
        };
        self.one_writer(&[]).map_err(|e| refused(self.now, e))?;
        let mut delivered = 0u32;
        while self.now < to.time || self.next_due().is_some_and(|d| d <= to.time) {
            if delivered >= batch.budget {
                break;
            }
            let due = self.next_due().filter(|&d| d <= to.time);
            let point = due.unwrap_or(to.time).max(self.now);
            let done = self.checked_point(point).map_err(|e| refused(point, e))?;
            if due.is_some() && done.reached == point {
                self.wakes = self.wakes.saturating_add(1);
                self.sources.deadlines = self.sources.deadlines.saturating_add(1);
            }
            delivered = delivered.saturating_add(done.work);
        }
        let backlog = self.backlog(to.time);
        Ok(super::Advanced {
            reached: Stamp::new(self.now, 0, super::SOURCE_INPUT),
            delivered,
            backlog,
            ended_early: self.now < to.time || backlog > 0,
        })
    }

    /// One communication point on the checked path, accepting a validated early return (FMI,
    /// "Extend the checked path … before accepting early return").
    ///
    /// When a domain stops at `stop` before `point` with an event of its own, every other domain
    /// — the peers that already advanced farther included — goes back to the last complete point,
    /// the early domain keeps the state it stopped in, and everyone settles at `stop` instead.
    /// The event is processed there **once**: the domain that raised it is never advanced over it
    /// a second time. A second early return while agreeing on the boundary moves it earlier
    /// again, the first early domain then going back with the peers; at most one per domain, since
    /// each one is strictly earlier. The point reached is returned, which is `stop` after an early
    /// return: an unmet point is never reported as reached.
    ///
    /// Any other failure — the settle at the earlier boundary included — puts every domain back at
    /// the last complete point, which stays inspectable, and is returned.
    pub(super) fn checked_point(&mut self, point: Time) -> Result<Advanced, SettleError> {
        self.checked_point_until(point, &mut || false)
    }

    fn checked_point_until(
        &mut self,
        point: Time,
        cancelled: &mut dyn FnMut() -> bool,
    ) -> Result<Advanced, SettleError> {
        if cancelled() {
            return Err(SettleError::Cancelled { at: point });
        }
        let before = self.rollback_point(point)?;
        let mut staged = Vec::with_capacity(self.wires.len());
        let mut target = point;
        let mut accepted = None;
        for _ in 0..=self.entries.len() {
            match self.settle(target, &[], &mut staged, None, cancelled) {
                Ok(done) => {
                    if cancelled() {
                        return Err(self.unwind(&before, SettleError::Cancelled { at: target }));
                    }
                    self.now = target;
                    if let Some(stopped) = accepted && self.early.len() < super::MAX_BEHIND {
                        self.early.push(stopped);
                    }
                    return Ok(done);
                }
                Err(SettleError::Early { domain, stop, .. })
                    if stop > before.now && stop < target =>
                {
                    if let Err(error) = self.load_point_except(&before, Some(domain)) {
                        return Err(self.unwind(&before, error));
                    }
                    // A different, earlier stop rolled the previous candidate
                    // back. It may stop again later, when that event is real.
                    accepted = Some((domain, stop));
                    target = stop;
                }
                Err(error) => return Err(self.unwind(&before, error)),
            }
        }
        Err(self.unwind(&before, SettleError::Rounds { at: point, last: None }))
    }

    fn transaction(&mut self, point: Time, inputs: &[Input]) -> Result<Advanced, SettleError> {
        let before = self.rollback_point(point)?;
        match self.settle(point, inputs, &mut Vec::with_capacity(self.wires.len()), None, &mut || false) {
            Ok(done) => {
                self.now = point;
                Ok(done)
            }
            Err(error) => Err(self.unwind(&before, error)),
        }
    }

    /// Roll back the peers and recover the last complete observation of
    /// a failed domain. A dead runtime stays failed after this operation.
    fn unwind(&mut self, before: &Checkpoint, error: SettleError) -> SettleError {
        self.load_point(before).err().unwrap_or(error)
    }

    fn defer_feedthrough(&self, staged: &mut Vec<(usize, Input)>) {
        use std::collections::{BTreeMap, BTreeSet};
        let mut downstream: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for wire in &self.wires {
            downstream.entry(wire.from).or_default().push(wire.to);
        }
        let mut blocked = BTreeSet::new();
        let mut pending: Vec<_> = staged.iter().map(|&(i, _)| self.wires[i].to).collect();
        let mut dependencies = BTreeMap::new();
        while let Some((domain, port)) = pending.pop() {
            if !blocked.insert((domain, port)) {
                continue;
            }
            let entry = &self.entries[domain as usize];
            let feedthrough = dependencies
                .entry(domain)
                .or_insert_with(|| entry.domain.feedthrough());
            for &(input, output) in feedthrough.iter() {
                if input == port
                    && blocked.insert((domain, output))
                    && let Some(edges) = downstream.get(&(domain, output))
                {
                    pending.extend(edges.iter().copied());
                }
            }
        }
        staged.retain(|&(i, _)| !blocked.contains(&self.wires[i].from));
    }

    fn settle(
        &mut self,
        point: Time,
        inputs: &[Input],
        staged: &mut Vec<(usize, Input)>,
        mut graph: Option<&mut Feedthrough>,
        cancelled: &mut dyn FnMut() -> bool,
    ) -> Result<Advanced, SettleError> {
        for input in inputs {
            self.entries[input.domain as usize]
                .domain
                .set_input(input.port, input.value)
                .map_err(|err| SettleError::Delivery(input.domain, err))?;
            self.sources.inputs = self.sources.inputs.saturating_add(1);
        }
        let mut work = 0_u32;
        let mut last = None;
        for _ in 0..self.max_rounds {
            for (id, e) in self.entries.iter_mut().enumerate() {
                if cancelled() {
                    return Err(SettleError::Cancelled { at: point });
                }
                if e.mode != Mode::Running {
                    continue;
                }
                let time = point.checked_sub(e.offset).ok_or(SettleError::Incompatible)?;
                let from = e.domain.now();
                if from > time {
                    return Err(SettleError::Incompatible);
                }
                let trips = e.domain.guard_trips();
                let done = e.domain.advance_to(time);
                // A lost worker or a refused step reached nothing, whatever it reports.
                if let Some(reason) = e.domain.advance_failure() {
                    return Err(SettleError::Failed {
                        domain: id as DomainId,
                        at: point,
                        reason,
                    });
                }
                if e.domain.guard_trips() != trips {
                    return Err(SettleError::Guard {
                        domain: id as DomainId,
                        at: point,
                        path: e.domain.guard_path(),
                    });
                }
                // An early return is checked here and accepted only by `checked_point`: it must
                // have made progress, stopped strictly before the point and stand where it says.
                if let Some(stop) = e.domain.early_return() {
                    let why = if stop <= from {
                        Some("it made no progress")
                    } else if stop >= time {
                        Some("it did not stop before the point it was asked for")
                    } else if done.reached != stop || e.domain.now() != stop {
                        Some("the time it reports is not the time it stopped at")
                    } else {
                        None
                    };
                    let stop = stop.saturating_add(e.offset);
                    let domain = id as DomainId;
                    return Err(match why {
                        Some(why) => SettleError::EarlyRefused {
                            domain,
                            at: point,
                            stop,
                            why,
                        },
                        None => SettleError::Early {
                            domain,
                            at: point,
                            stop,
                        },
                    });
                }
                // A budgeted advance may need another round. It must
                // expose the pending work before anyone can use its output.
                if done.reached != e.domain.now()
                    || done.reached < from || done.reached > time
                    || done.reached < time && (done.work == 0
                        || e.domain.next_due().is_none_or(|due| due > time))
                {
                    return Err(SettleError::Stalled {
                        domain: id as DomainId,
                        at: point,
                    });
                }
                // Work done and work still due here: the domain spent its own budget before the
                // point was complete. It gets another round; the overrun is kept to be reported.
                let overran = (id as DomainId, point);
                if done.work > 0
                    && e.domain.next_due().is_some_and(|due| due <= time)
                    && !self.behind.contains(&overran)
                    && self.behind.len() < super::MAX_BEHIND
                {
                    self.behind.push(overran);
                }
                work = work.saturating_add(done.work);
            }
            // Complete local zero-delay work before freezing outputs.
            if self.next_due().is_some_and(|due| due <= point) {
                continue;
            }
            if cancelled() {
                return Err(SettleError::Cancelled { at: point });
            }
            // Freeze every output before writing any receiver in this round.
            staged.clear();
            for (index, wire) in self.wires.iter().enumerate() {
                let Some(value) = self.entries[wire.from.0 as usize]
                    .domain
                    .output(wire.from.1)
                else {
                    return Err(SettleError::MissingOutput(wire.from.0, wire.from.1));
                };
                if self.delivered[index] != Some(value) {
                    let input = Input {
                        domain: wire.to.0,
                        port: wire.to.1,
                        value,
                    };
                    self.validate_input(input)?;
                    staged.push((index, input));
                }
            }
            if staged.is_empty() {
                return Ok(Advanced {
                    reached: point,
                    work,
                });
            }
            // If a selector changed locally but an upstream wire can also
            // change it now, withhold that output until both inputs settle.
            // Include transitive dependencies through unchanged intermediates.
            if staged.len() > 1 {
                if let Some(graph) = graph.as_deref_mut() {
                    graph.defer(staged);
                } else {
                    self.defer_feedthrough(staged);
                }
            }
            for &(index, input) in staged.iter() {
                self.entries[input.domain as usize]
                    .domain
                    .set_input(input.port, input.value)
                    .map_err(|err| SettleError::Delivery(input.domain, err))?;
                self.delivered[index] = Some(input.value);
                self.sources.output_changes = self.sources.output_changes.saturating_add(1);
                last = Some(self.wires[index]);
            }
        }
        // Work still due here when the rounds ran out is a domain behind its own budget, not an
        // exchange that would not converge: say which.
        if let Some(domain) = self.entries.iter().position(|e| {
            e.mode == Mode::Running
                && e
                    .domain
                    .next_due()
                    .is_some_and(|due| due <= point.saturating_sub(e.offset))
        }) {
            return Err(SettleError::Behind {
                domain: domain as DomainId,
                at: point,
            });
        }
        Err(SettleError::Rounds { at: point, last })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Activity, Quantity, SECOND, devices};

    #[test]
    fn a_rejected_second_owner_rolls_back_the_first_and_repeated_impulses_are_events() {
        use lince_dynamics::articulation::{
            Articulation, Controller, Influence, LinkPort, MECHANISM_MAP, link_port,
            mechanism_chain, mechanism_rig,
        };
        let make = |name| {
            Articulation::new(name, mechanism_chain(), &mechanism_rig(), &MECHANISM_MAP).unwrap()
        };
        let mut a = make("left");
        let b = make("right");
        let port = a.influence_port(0, Influence::AngularImpulse).unwrap();
        a.switch(Controller::Passive);
        let mut master = Master::new();
        let left = master.add(Box::new(a));
        let right = master.add(Box::new(b));
        master.try_advance_to(lince_wire::TICK_NS).unwrap();
        let initial = master.state_hashes();
        let event = Input {
            domain: left,
            port,
            value: Value::Real(0.01),
        };
        assert!(
            master
                .batch(&[
                    event,
                    Input {
                        domain: right,
                        ..event
                    }
                ])
                .is_err()
        );
        assert_eq!(initial, master.state_hashes());
        assert_eq!(
            master.batch(&[event, event]),
            Err(SettleError::DuplicateWriter(left, port))
        );
        let read = |m: &Master| {
            m.domain(left)
                .unwrap()
                .output(link_port(0, LinkPort::Rate))
                .unwrap()
                .as_real()
                .unwrap()
        };
        let before = read(&master);
        master.batch(&[event]).unwrap();
        let first = read(&master);
        master.batch(&[event]).unwrap();
        let second = read(&master);
        assert!(first > before);
        assert!((second - first - (first - before)).abs() < 1e-12);
    }

    #[test]
    fn a_guard_returns_the_path_and_retries_from_the_same_instant() {
        let mut activity = Activity::new("guarded", 8);
        activity.set_budget(crate::Budget {
            per_instant: 4,
            per_advance: 100,
        });
        let zero = Quantity::seconds(0.0);
        let timer = devices::timer(zero, Some(zero)).unwrap();
        activity.add("spinner", 1, timer.into()).unwrap();
        let mut master = Master::new();
        let spinner = master.add(Box::new(activity));
        let before = master.state_hashes();
        for _ in 0..2 {
            let SettleError::Guard { domain, at, path } =
                master.try_advance_to(SECOND).unwrap_err()
            else {
                panic!("missing guard");
            };
            assert_eq!((domain, at), (spinner, 0));
            assert_eq!(path.last().unwrap().micro, 5);
            assert_eq!(master.state_hashes(), before);
            assert_eq!(master.now(), 0);
            assert_eq!(master.next_due(), Some(0));
        }
    }

    #[test]
    fn no_transient_during_simultaneous_producer_and_selector_changes() {
        use crate::form::{Effect, Op, Trigger};
        use lince_wire::stepping::Ty;
        let counter = || {
            let mut a = Activity::new("counter", 16);
            let id = a
                .add("node", 1, devices::counter().unwrap().into())
                .unwrap();
            a.expose(a.end(id, "count").unwrap(), "in").unwrap();
            a.expose(a.end(id, "value").unwrap(), "out").unwrap();
            a
        };
        let mut form = crate::Form::new("selector");
        let input = form.port(Port::input("local", Ty::Int));
        let upstream = form.port(Port::input("mask", Ty::Int));
        let out = form.port(Port::output("out", Ty::Int));
        for (trigger, level) in [(input, 1), (upstream, 0)] {
            let value = form.push(Op::Const(Value::Int(level), Ty::Int));
            form.react(
                Trigger::Input(trigger),
                None,
                vec![Effect::Emit {
                    port: out,
                    value,
                    delay: 0,
                }],
            );
        }
        let mut selector = Activity::new("selector", 16);
        let node = selector
            .add("selector", 1, crate::check(form).unwrap().into())
            .unwrap();
        for name in ["local", "mask", "out"] {
            selector
                .expose(selector.end(node, name).unwrap(), name)
                .unwrap();
        }
        let mut master = Master::new();
        let producer = master.add(Box::new(counter()));
        let selector = master.add(Box::new(selector));
        let receiver = master.add(Box::new(counter()));
        master.connect((selector, 2), (receiver, 0)).unwrap();
        master.connect((producer, 1), (selector, 1)).unwrap();
        let event = |domain| Input {
            domain,
            port: 0,
            value: Value::Int(1),
        };
        master.batch(&[event(selector), event(producer)]).unwrap();
        assert_eq!(
            master.domain(receiver).unwrap().output(1),
            Some(Value::Int(0))
        );
    }

    #[test]
    fn equal_counts_do_not_make_different_timer_programs_compatible() {
        let make = |period| {
            let mut m = Master::new();
            let mut a = Activity::new("one", 8);
            a.add(
                "timer",
                1,
                devices::timer(Quantity::seconds(period), None)
                    .unwrap()
                    .into(),
            )
            .unwrap();
            m.add(Box::new(a));
            m
        };
        let a = make(1.0);
        let mut b = make(2.0);
        let before = b.state_hashes();
        assert!(b.rewind(&a.checkpoint()).is_err());
        assert_eq!(b.state_hashes(), before);
    }

    #[test]
    fn synchronized_fork_restores_three_edges_and_paused_offsets() {
        let mut timers = Activity::new("greeting", 64);
        for i in 0..8 {
            let timer = devices::timer(Quantity::seconds(f64::from(27 + i) / 10.0), None).unwrap();
            timers.add("edge", i + 1, timer.into()).unwrap();
        }
        let mut master = Master::new();
        let domain = master.add(Box::new(timers));
        master.try_advance_to(3_150_000_000).unwrap();
        let checkpoint = master.checkpoint();
        assert_eq!(master.next_due(), Some(3_200_000_000));
        master.try_advance_to(4 * SECOND).unwrap();
        let finished = master.state_hashes();
        assert_eq!(master.next_due(), None);
        master.rewind(&checkpoint).unwrap();
        assert_eq!(master.now(), 3_150_000_000);
        assert_eq!(master.next_due(), Some(3_200_000_000));
        master.try_advance_to(4 * SECOND).unwrap();
        assert_eq!(finished, master.state_hashes());
        master.pause(domain);
        let paused = master.checkpoint();
        master.run(domain);
        master.rewind(&paused).unwrap();
        assert_eq!(master.mode(domain), Some(Mode::Paused));
    }

    #[test]
    fn thousand_sleeping_greetings_need_no_early_evaluation() {
        let mut timers = Activity::new("later", 16);
        let timer = std::sync::Arc::new(devices::timer(Quantity::seconds(60.0), None).unwrap());
        for source in 1..=1000 {
            timers.add("start", source, timer.clone()).unwrap();
        }
        let mut master = Master::new();
        master.add(Box::new(timers));
        master.advance_to(0);
        let wakes = master.wakes();
        master.advance_to(60 * SECOND - 1);
        assert_eq!(master.wakes(), wakes);
        assert_eq!(master.next_due(), Some(60 * SECOND));
    }

    /// How a [`Stopper`] ends the advance that crosses `at`.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Ends {
        /// Stops at `at` with an event, once, and reports it as an early return.
        EarlyAt(Time),
        /// Claims an early return where it already stood.
        Stuck(Time),
        /// Claims an early return at the very point it was asked for.
        Overshoot(Time),
        /// Its worker is lost on the advance that crosses `at`.
        LostAt(Time),
        /// Ends short without setting earlyReturn or advertising pending work.
        SilentAt(Time),
        /// Simulates a broken restore despite a successful initial capture.
        RefuseRestore,
    }

    /// A co-simulated model in miniature: it integrates its input over time and ends one advance
    /// the way [`Ends`] says. Its output is the integral; its second output counts the events it
    /// processed.
    struct Stopper {
        ports: Vec<Port>,
        ends: Ends,
        now: Time,
        input: f64,
        integral: f64,
        events: i64,
        early: Option<Time>,
        lost: Option<String>,
    }

    impl Stopper {
        fn new(ends: Ends) -> Stopper {
            use lince_wire::stepping::{Dim, Ty};
            Stopper {
                ports: vec![
                    Port::input("in", Ty::real(Dim::NONE)),
                    Port::output("integral", Ty::real(Dim::NONE)),
                    Port::output("events", Ty::Int),
                ],
                ends,
                now: 0,
                input: 0.0,
                integral: 0.0,
                events: 0,
                early: None,
                lost: None,
            }
        }

        fn hash(&self) -> u64 {
            let mut h = lince_wire::stepping::StateHasher::new();
            h.u64(self.now);
            h.f64(self.input);
            h.f64(self.integral);
            h.i64(self.events);
            h.finish()
        }
    }

    impl lince_wire::stepping::Stepping for Stopper {
        fn name(&self) -> &str {
            "stopper"
        }
        fn clock(&self) -> Clock {
            Clock::EVENTS
        }
        fn ports(&self) -> &[Port] {
            &self.ports
        }
        fn feedthrough(&self) -> Vec<(PortId, PortId)> {
            Vec::new()
        }
        fn now(&self) -> Time {
            self.now
        }
        fn next_due(&self) -> Option<Time> {
            None
        }
        fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
            match (port, value) {
                (0, Value::Real(v)) => {
                    self.input = v;
                    Ok(())
                }
                _ => Err(StepError::NotAnInput(port)),
            }
        }
        fn output(&self, port: PortId) -> Option<Value> {
            match port {
                1 => Some(Value::Real(self.integral)),
                2 => Some(Value::Int(self.events)),
                _ => None,
            }
        }
        fn advance_to(&mut self, t: Time) -> Advanced {
            self.early = None;
            if self.lost.is_some() || t <= self.now {
                return Advanced {
                    reached: self.now,
                    work: 0,
                };
            }
            let mut stop = t;
            match self.ends {
                Ends::EarlyAt(at) if self.events == 0 && self.now < at && at < t => {
                    stop = at;
                    self.events += 1;
                    self.early = Some(at);
                }
                Ends::Stuck(at) if self.now == at => {
                    self.early = Some(self.now);
                    return Advanced {
                        reached: self.now,
                        work: 1,
                    };
                }
                Ends::Overshoot(at) if self.now < at && at < t => self.early = Some(t),
                Ends::SilentAt(at) if self.now < at && at < t => stop = at,
                Ends::LostAt(at) if self.now < at && at <= t => {
                    self.lost = Some("the worker ended on signal 6".to_string());
                    return Advanced {
                        reached: self.now,
                        work: 0,
                    };
                }
                _ => {}
            }
            self.integral += self.input * (stop - self.now) as f64;
            self.now = stop;
            Advanced {
                reached: stop,
                work: 1,
            }
        }
        fn requires_checked_advance(&self) -> bool { true }
        fn early_return(&self) -> Option<Time> {
            self.early
        }
        fn advance_failure(&self) -> Option<String> {
            self.lost.clone()
        }
        fn get_state(&self) -> Snapshot {
            Snapshot {
                time: self.now,
                hash: self.hash(),
                state: Box::new((self.now, self.input, self.integral, self.events)),
            }
        }
        fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
            if self.ends == Ends::RefuseRestore { return Err(StepError::ForeignSnapshot); }
            let Some(&(now, input, integral, events)) =
                snapshot.state.downcast_ref::<(Time, f64, f64, i64)>()
            else {
                return Err(StepError::ForeignSnapshot);
            };
            (self.now, self.input, self.integral, self.events) = (now, input, integral, events);
            self.early = None;
            Ok(())
        }
        fn state_hash(&self) -> u64 {
            self.hash()
        }
    }

    /// A peer on a fixed 100 ns clock that keeps every instant it reached.
    struct Ticker {
        ports: Vec<Port>,
        now: Time,
        reached: Vec<Time>,
    }

    impl Ticker {
        fn new() -> Ticker {
            use lince_wire::stepping::{Dim, Ty};
            Ticker {
                ports: vec![Port::output("level", Ty::real(Dim::NONE))],
                now: 0,
                reached: Vec::new(),
            }
        }

        fn hash(&self) -> u64 {
            let mut h = lince_wire::stepping::StateHasher::new();
            h.u64(self.now);
            for &t in &self.reached {
                h.u64(t);
            }
            h.finish()
        }
    }

    impl lince_wire::stepping::Stepping for Ticker {
        fn name(&self) -> &str {
            "ticker"
        }
        fn clock(&self) -> Clock {
            Clock::fixed(100)
        }
        fn ports(&self) -> &[Port] {
            &self.ports
        }
        fn feedthrough(&self) -> Vec<(PortId, PortId)> {
            Vec::new()
        }
        fn now(&self) -> Time {
            self.now
        }
        fn next_due(&self) -> Option<Time> {
            self.clock().next_after(self.now)
        }
        fn set_input(&mut self, port: PortId, _: Value) -> Result<(), StepError> {
            Err(StepError::NotAnInput(port))
        }
        fn output(&self, port: PortId) -> Option<Value> {
            // A level of 1 from 200 ns on, so the stopper integrates something.
            (port == 0).then_some(Value::Real(if self.now >= 200 { 1.0 } else { 0.0 }))
        }
        fn advance_to(&mut self, t: Time) -> Advanced {
            if t <= self.now {
                return Advanced {
                    reached: self.now,
                    work: 0,
                };
            }
            self.now = t;
            self.reached.push(t);
            Advanced {
                reached: t,
                work: 1,
            }
        }
        fn get_state(&self) -> Snapshot {
            Snapshot {
                time: self.now,
                hash: self.hash(),
                state: Box::new((self.now, self.reached.clone())),
            }
        }
        fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
            let Some((now, reached)) = snapshot.state.downcast_ref::<(Time, Vec<Time>)>() else {
                return Err(StepError::ForeignSnapshot);
            };
            self.now = *now;
            self.reached.clone_from(reached);
            Ok(())
        }
        fn state_hash(&self) -> u64 {
            self.hash()
        }
    }

    fn early_run(ends: Ends) -> (Master, DomainId, DomainId) {
        let mut master = Master::new();
        let ticker = master.add(Box::new(Ticker::new()));
        let stopper = master.add(Box::new(Stopper::new(ends)));
        master.connect((ticker, 0), (stopper, 0)).unwrap();
        (master, ticker, stopper)
    }

    fn reached(master: &Master, ticker: DomainId) -> Vec<Time> {
        let snapshot = master.domain(ticker).unwrap().get_state();
        snapshot
            .state
            .downcast_ref::<(Time, Vec<Time>)>()
            .unwrap()
            .1
            .clone()
    }

    #[test]
    fn an_early_return_rolls_the_peers_back_to_the_earlier_boundary_and_processes_the_event_once()
    {
        let (mut master, ticker, stopper) = early_run(Ends::EarlyAt(350));
        let done = master.try_advance_to(1_000).unwrap();
        assert_eq!(done.reached, 1_000);
        assert_eq!(master.now(), 1_000);
        // The ticker had reached 400 when the stopper came back at 350: it went back to 300,
        // reached 350 with everyone, and only then 400 again. 400 is reached once.
        assert_eq!(
            reached(&master, ticker),
            [100, 200, 300, 350, 400, 500, 600, 700, 800, 900, 1_000]
        );
        // One event, processed once, at the agreed boundary.
        let stopper_domain = master.domain(stopper).unwrap();
        assert_eq!(stopper_domain.output(2), Some(Value::Int(1)));
        // By hand: the level is 1 from the exchange at 200 ns, so the stopper integrates 1 over
        // 200..1000 ns — 800 — split at 350 and never counted twice across the boundary.
        assert_eq!(stopper_domain.output(1), Some(Value::Real(800.0)));
        assert_eq!(master.take_early(), [(stopper, 350)]);
    }

    #[test]
    fn an_early_return_with_no_progress_or_at_the_point_is_refused_at_the_last_complete_point() {
        for (ends, why) in [
            (Ends::Stuck(300), "it made no progress"),
            (
                Ends::Overshoot(350),
                "it did not stop before the point it was asked for",
            ),
        ] {
            let (mut master, ticker, stopper) = early_run(ends);
            master.try_advance_to(300).unwrap();
            let before = master.state_hashes();
            let error = master.try_advance_to(1_000).unwrap_err();
            let SettleError::EarlyRefused {
                domain, why: said, ..
            } = error
            else {
                panic!("expected a refused early return, got {error:?}");
            };
            assert_eq!((domain, said), (stopper, why));
            assert_eq!(master.now(), 300);
            assert_eq!(master.state_hashes(), before);
            assert_eq!(reached(&master, ticker), [100, 200, 300]);
            assert!(master.take_early().is_empty());
        }
    }

    #[test]
    fn a_lost_worker_is_a_failure_and_never_a_reached_point() {
        let (mut master, ticker, stopper) = early_run(Ends::LostAt(450));
        let error = master.try_advance_to(1_000).unwrap_err();
        assert_eq!(
            error,
            SettleError::Failed {
                domain: stopper,
                at: 500,
                reason: "the worker ended on signal 6".to_string(),
            }
        );
        // The last complete point stays inspectable.
        assert_eq!(master.now(), 400);
        assert_eq!(reached(&master, ticker), [100, 200, 300, 400]);
    }

    #[test]
    fn an_earlier_peer_supersedes_the_provisional_boundary_without_publishing_it() {
        let (mut master, ticker, later) = early_run(Ends::EarlyAt(380));
        let earlier = master.add(Box::new(Stopper::new(Ends::EarlyAt(350))));
        master.try_advance_to(400).unwrap();
        assert_eq!(reached(&master, ticker), [100, 200, 300, 350, 380, 400]);
        assert_eq!(master.take_early(), [(earlier, 350), (later, 380)]);
        for domain in [earlier, later] {
            assert_eq!(master.domain(domain).unwrap().output(2), Some(Value::Int(1)));
        }
    }

    #[test]
    fn cancel_while_agreeing_on_a_point_then_retry_from_the_last_whole_point() {
        let (mut master, ticker, stopper) = early_run(Ends::EarlyAt(350));
        master.try_advance_to(300).unwrap();
        let before = master.state_hashes();
        let wakes = master.wake_sources();
        // The first three polls enter the point and run the two domains.
        // Cancel on the first peer of the retry at the earlier target.
        let mut polls = 0;
        let result = master.try_advance_until(400, || {
            polls += 1;
            polls >= 4
        });
        assert!(matches!(result, Err(SettleError::Cancelled { at: 350 })));
        assert_eq!(master.now(), 300);
        assert_eq!(master.wake_sources(), wakes);
        assert_eq!(master.state_hashes(), before);
        assert!(master.take_early().is_empty());
        assert_eq!(reached(&master, ticker), [100, 200, 300]);
        master.try_advance_to(400).unwrap();
        assert_eq!(master.take_early(), [(stopper, 350)]);
        assert_eq!(master.domain(stopper).unwrap().output(2), Some(Value::Int(1)));
    }

    #[test]
    fn restore_refusal_does_not_leave_later_peers_in_the_future() {
        let mut master = Master::new();
        let bad = master.add(Box::new(Stopper::new(Ends::RefuseRestore)));
        let ticker = master.add(Box::new(Ticker::new()));
        let early = master.add(Box::new(Stopper::new(Ends::EarlyAt(350))));
        assert_eq!(master.try_advance_to(500), Err(SettleError::Restore(bad)));
        assert_eq!(master.now(), 300);
        assert_eq!(reached(&master, ticker), [100, 200, 300]);
        assert_eq!(master.domain(early).unwrap().now(), 300);
        assert_eq!(master.domain(early).unwrap().output(2), Some(Value::Int(0)));
        assert!(master.take_early().is_empty());
    }

    #[test]
    fn no_unchecked_entry_point_reports_a_silent_short_step_as_reached() {
        let (mut master, ticker, stopper) = early_run(Ends::SilentAt(350));
        assert_eq!(master.advance_to(400).reached, 300);
        assert!(matches!(master.try_advance_to(400),
            Err(SettleError::Stalled { domain, at: 400 }) if domain == stopper));
        assert!(matches!(master.advance_batched(Stamp::new(400, 0, 0), crate::master::Batch::default()),
            Err(Refusal::Unsettled { at: 400, .. })));
        assert_eq!(reached(&master, ticker), [100, 200, 300]);
    }

    #[test]
    fn an_early_return_is_refused_on_a_path_that_does_not_accept_it() {
        let (mut master, _, stopper) = early_run(Ends::EarlyAt(350));
        master.try_advance_to(300).unwrap();
        let before = master.state_hashes();
        let at = Stamp::new(400, 0, 0);
        let mut switch = master.begin_handover(vec![stopper], Some(stopper)).unwrap();
        let Handover::KeptPrevious { .. } = switch.handover(at, stopper, None) else {
            panic!("an early return inside a switch is not a settled switch");
        };
        drop(switch);
        assert_eq!(master.now(), 300);
        assert_eq!(master.state_hashes(), before);
    }
}

/// A node represents one delivered wire. An edge says that delivery may
/// change the downstream output at this same communication point.
struct Feedthrough {
    downstream: Vec<Vec<usize>>,
    blocked: Vec<bool>,
    visited: Vec<bool>,
    pending: Vec<usize>,
}

impl Feedthrough {
    fn new(master: &Master) -> Option<Self> {
        use std::collections::BTreeMap;
        let n = master.wires.len();
        let mut outgoing = BTreeMap::<_, Vec<usize>>::new();
        for (i, w) in master.wires.iter().enumerate() {
            outgoing.entry(w.from).or_default().push(i);
        }
        let mut downstream = vec![Vec::new(); n];
        let mut count = 0usize;
        let mut dependencies = BTreeMap::new();
        for (i, wire) in master.wires.iter().enumerate() {
            let (d, port) = wire.to;
            let pairs = dependencies.entry(d).or_insert_with(|| {
                master.entries[d as usize].domain.feedthrough()
            });
            for &(input, output) in pairs.iter() {
                if input == port && let Some(edges) = outgoing.get(&(d, output)) {
                    count = count.checked_add(edges.len())?;
                    if count > 1_048_576 {
                        return None;
                    }
                    downstream[i].extend_from_slice(edges);
                }
            }
        }
        Some(Self {
            downstream,
            blocked: vec![false; n],
            visited: vec![false; n],
            pending: Vec::with_capacity(n),
        })
    }

    fn defer(&mut self, staged: &mut Vec<(usize, Input)>) {
        self.blocked.fill(false);
        self.visited.fill(false);
        self.pending.clear();
        for &(i, _) in staged.iter() {
            self.visited[i] = true;
            self.pending.push(i);
        }
        while let Some(i) = self.pending.pop() {
            for &next in &self.downstream[i] {
                self.blocked[next] = true;
                if !self.visited[next] {
                    self.visited[next] = true;
                    self.pending.push(next);
                }
            }
        }
        staged.retain(|&(i, _)| !self.blocked[i]);
    }
}

struct Undo {
    slots: Vec<Snapshot>,
    delivered: Vec<Option<Value>>,
    staged: Vec<(usize, Input)>,
    graph: Feedthrough,
}

/// The exclusive borrow pins topology, modes and offsets. To edit any of
/// them, drop the boundary and prepare a new one. A checked fallback is
/// explicit and cannot be mistaken for admission to a bounded step.
pub struct PreparedBoundary<'a> {
    master: &'a mut Master,
    inputs: Vec<(DomainId, PortId)>,
    written: Vec<bool>,
    undo: Option<Undo>,
}

impl std::ops::Deref for PreparedBoundary<'_> {
    type Target = Master;
    fn deref(&self) -> &Master { self.master }
}

impl Master {
    pub fn prepare_boundary(
        &mut self,
        mut inputs: Vec<(DomainId, PortId)>,
    ) -> Result<PreparedBoundary<'_>, SettleError> {
        if inputs.len() > 4096 {
            return Err(SettleError::TooManyInputs);
        }
        self.one_writer(&[])?;
        self.require_rollback(self.now)?;
        inputs.sort_unstable();
        for (i, &(domain, port)) in inputs.iter().enumerate() {
            if i > 0 && inputs[i - 1] == (domain, port)
                || self.wires.iter().any(|w| w.to == (domain, port))
            {
                return Err(SettleError::DuplicateWriter(domain, port));
            }
            let p = self.entries.get(domain as usize)
                .and_then(|e| e.domain.ports().get(port as usize))
                .ok_or(SettleError::Delivery(domain, StepError::NoSuchPort(port)))?;
            if p.causality != Causality::Input {
                return Err(SettleError::Delivery(domain, StepError::NotAnInput(port)));
            }
        }
        let undo = (|| {
            if self.requires_checked_advance() { return None; }
            let mut slots = Vec::with_capacity(self.entries.len());
            for entry in &self.entries {
                let mut saved = entry.domain.get_state();
                if !entry.domain.save_into(&mut saved) {
                    return None;
                }
                slots.push(saved);
            }
            Some(Undo {
                slots,
                delivered: self.delivered.clone(),
                staged: Vec::with_capacity(self.wires.len()),
                graph: Feedthrough::new(self)?,
            })
        })();
        self.require_rollback(self.now)?;
        Ok(PreparedBoundary {
            master: self,
            written: vec![false; inputs.len()],
            inputs,
            undo,
        })
    }
}

impl PreparedBoundary<'_> {
    pub fn bounded(&self) -> bool { self.undo.is_some() }

    pub fn batch(&mut self, inputs: &[Input]) -> Result<Advanced, SettleError> {
        self.written.fill(false);
        for &input in inputs {
            let id = (input.domain, input.port);
            let i = self.inputs.binary_search(&id).map_err(|_| SettleError::Incompatible)?;
            if self.written[i] {
                return Err(SettleError::DuplicateWriter(id.0, id.1));
            }
            self.written[i] = true;
            self.master.validate_input(input)?;
        }
        self.point(self.master.now, inputs)
    }

    pub fn try_advance_to(&mut self, until: Time) -> Result<Advanced, SettleError> {
        if until < self.master.now {
            return Err(SettleError::Past);
        }
        let mut work = 0u32;
        loop {
            let due = self.master.next_due().filter(|&t| t <= until);
            let point = due.unwrap_or(until).max(self.master.now);
            let advanced = self.point(point, &[])?;
            if due.is_some() && advanced.reached == point {
                self.master.wakes = self.master.wakes.saturating_add(1);
                self.master.sources.deadlines =
                    self.master.sources.deadlines.saturating_add(1);
            }
            work = work.saturating_add(advanced.work);
            // The checked fallback may stop at an earlier, agreed boundary.
            if advanced.reached == until {
                return Ok(Advanced { reached: until, work });
            }
        }
    }

    fn point(&mut self, at: Time, inputs: &[Input]) -> Result<Advanced, SettleError> {
        let Some(undo) = &mut self.undo else {
            // The checked fallback: an advance accepts a validated early return there.
            if inputs.is_empty() {
                return self.master.checked_point(at);
            }
            return self.master.transaction(at, inputs);
        };
        for (entry, saved) in self.master.entries.iter().zip(&mut undo.slots) {
            if !entry.domain.save_into(saved) {
                return Err(SettleError::Incompatible);
            }
        }
        self.master.require_rollback(at)?;
        undo.delivered.copy_from_slice(&self.master.delivered);
        let sources = self.master.sources;
        let behind = self.master.behind.len();
        match self.master.settle(at, inputs, &mut undo.staged, Some(&mut undo.graph), &mut || false) {
            Ok(done) => {
                self.master.now = at;
                Ok(done)
            }
            Err(err) => {
                self.master.delivered.copy_from_slice(&undo.delivered);
                self.master.sources = sources;
                self.master.behind.truncate(behind);
                let mut error = None;
                for (i, (entry, saved)) in self.master.entries.iter_mut().zip(&undo.slots).enumerate() {
                    if !restore(entry, saved) && error.is_none() {
                        error = Some(SettleError::Restore(i as DomainId));
                    }
                }
                Err(error.unwrap_or(err))
            }
        }
    }
}

/// What an evaluator's state map is to the kernel: bytes it supplies and reads back. The kernel
/// deliberately cannot read it — it has no schema for these bytes, never inspects or rewrites
/// them and never decides from them. Phase, stored charge and energy are words only the
/// evaluator beside them knows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StateMap(pub Vec<u8>);

/// How a model switch ended. An outcome, not a flag: a refusal names itself, and says whether the
/// previous owner is still in place or the group had to stop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Handover {
    /// Ownership moved, once, at `at`. Every result from a generation before `generation` is a
    /// late result from an owner that no longer owns the work.
    Transferred { at: Stamp, generation: u64 },
    /// Nothing moved and the last valid owner is still running.
    KeptPrevious { reason: Refusal },
    /// Nothing moved and no valid owner was left, so every domain of the affected group is
    /// paused: its clock stands still and it is not due.
    Paused { reason: Refusal },
}

/// Inputs one switch may settle at its accepted time, and domains one group may hold.
pub const MAX_TRANSACTION_INPUTS: usize = 4_096;

/// One model switch over a group of domains, as a transaction (see the module's "A model switch
/// is one of them"). Hold it for the length of the switch: the exclusive borrow is what keeps
/// anything else from advancing the master between settling the due inputs and transferring
/// ownership.
pub struct Transaction<'a> {
    master: &'a mut Master,
    /// Every domain the switch affects, in the order given. These pause together.
    group: Vec<DomainId>,
    owner: Option<DomainId>,
    generation: u64,
    /// Due inputs staged for the accepted time, in the order they were staged.
    staged: Vec<Input>,
    state: Option<StateMap>,
    at: Option<Stamp>,
    settled: u32,
    rejected: u64,
}

impl std::fmt::Debug for Transaction<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transaction")
            .field("group", &self.group)
            .field("owner", &self.owner)
            .field("generation", &self.generation)
            .field("staged", &self.staged.len())
            .field("at", &self.at)
            .field("rejected", &self.rejected)
            .finish_non_exhaustive()
    }
}

impl Master {
    /// Begins a model switch over `group`, whose work `owner` holds now (`None`: nobody holds it
    /// yet, so there is no previous owner to fall back on). Refused: a group that is too large,
    /// a domain that is not the master's, and an owner outside its own group.
    pub fn begin_handover(
        &mut self,
        group: Vec<DomainId>,
        owner: Option<DomainId>,
    ) -> Result<Transaction<'_>, Refusal> {
        if group.len() > MAX_TRANSACTION_INPUTS {
            return Err(Refusal::Full {
                what: "domains in one handover group",
                limit: MAX_TRANSACTION_INPUTS,
            });
        }
        for &domain in &group {
            if self.entries.get(domain as usize).is_none() {
                return Err(Refusal::UnknownName(format!("domain {domain}")));
            }
        }
        if let Some(owner) = owner
            && !group.contains(&owner)
        {
            return Err(Refusal::UnknownName(format!(
                "domain {owner} of this group"
            )));
        }
        Ok(Transaction {
            master: self,
            group,
            owner,
            generation: 0,
            staged: Vec::new(),
            state: None,
            at: None,
            settled: 0,
            rejected: 0,
        })
    }
}

impl Transaction<'_> {
    /// The domain that holds the work now.
    pub fn owner(&self) -> Option<DomainId> {
        self.owner
    }

    /// The owner's generation. It rises by one at every transfer, so a result carrying an older
    /// one is late.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The state map the last transfer carried, unread.
    pub fn state(&self) -> Option<&StateMap> {
        self.state.as_ref()
    }

    /// Late results refused since the switch began.
    pub fn rejected(&self) -> u64 {
        self.rejected
    }

    /// Events the last transfer settled at its accepted time. An event exactly at the switch is
    /// among them, once.
    pub fn settled(&self) -> u32 {
        self.settled
    }

    /// The due inputs staged for the accepted time, in the order they were staged.
    pub fn staged(&self) -> &[Input] {
        &self.staged
    }

    /// Stages a due input to settle at the accepted time, before the swap. Refused: a full
    /// stage, a second writer of one port, and an input the master would not take.
    pub fn stage(&mut self, input: Input) -> Result<(), Refusal> {
        if self.staged.len() >= MAX_TRANSACTION_INPUTS {
            return Err(Refusal::Full {
                what: "inputs settled by one switch",
                limit: MAX_TRANSACTION_INPUTS,
            });
        }
        if self
            .staged
            .iter()
            .any(|s| (s.domain, s.port) == (input.domain, input.port))
        {
            return Err(Refusal::Duplicate {
                what: "an input staged for that domain and port",
            });
        }
        let now = self.master.now;
        self.master
            .validate_input(input)
            .map_err(|error| Refusal::Unsettled {
                at: now,
                what: format!("{error:?}"),
            })?;
        self.staged.push(input);
        Ok(())
    }

    /// Transfers the group's work to domain `to` at `at`, carrying `state` for the new owner's
    /// evaluator to read.
    ///
    /// Settles the staged inputs first, in one deterministic order (by domain, then port, then
    /// the order they were staged), so an event exactly at the switch is delivered once and
    /// before anything moves. Then ownership moves once: the previous owner is paused, which
    /// retires the jobs and timers it had pending, and its generation is spent, so
    /// [`Transaction::offer`] refuses anything it produces afterwards.
    pub fn handover(&mut self, at: Stamp, to: DomainId, state: Option<StateMap>) -> Handover {
        if !self.group.contains(&to) {
            return self.refuse(Refusal::UnknownName(format!("domain {to} of this group")));
        }
        if at.time < self.master.now {
            return self.refuse(Refusal::Past {
                now: self.master.now,
                asked: at.time,
            });
        }
        let mut due = self.staged.clone();
        due.sort_by_key(|input| (input.domain, input.port));
        let done = match self.master.transaction(at.time, &due) {
            Ok(done) => done,
            Err(error) => {
                return self.refuse(Refusal::Unsettled {
                    at: at.time,
                    what: format!("{error:?}"),
                });
            }
        };
        // The due inputs are settled; they are never staged, or delivered, a second time.
        self.staged.clear();
        self.settled = done.work;
        let previous = self.owner.replace(to);
        self.generation = self.generation.saturating_add(1);
        if let Some(previous) = previous.filter(|&previous| previous != to) {
            self.master.pause(previous);
        }
        self.master.run(to);
        self.state = state;
        self.at = Some(at);
        Handover::Transferred {
            at,
            generation: self.generation,
        }
    }

    /// Cancels a prepared switch. The last valid owner stays in place when there is one,
    /// otherwise the affected group pauses. The staged inputs are dropped unsettled.
    pub fn cancel(&mut self) -> Handover {
        self.staged.clear();
        let at = self.master.now;
        self.refuse(Refusal::Unsettled {
            at,
            what: "the switch was cancelled".to_owned(),
        })
    }

    /// A result the owner of the work produces, delivered to the master. Accepted only from the
    /// current owner at the current generation: a result from the model a switch replaced is
    /// late, refused by generation and counted in [`Transaction::rejected`].
    pub fn offer(
        &mut self,
        from: DomainId,
        generation: u64,
        input: Input,
    ) -> Result<(), Refusal> {
        if self.owner != Some(from) || generation != self.generation {
            self.rejected = self.rejected.saturating_add(1);
            return Err(Refusal::Retired {
                owner: from,
                generation,
            });
        }
        let now = self.master.now;
        self.master
            .set_input(input.domain, input.port, input.value)
            .map_err(|error| Refusal::Unsettled {
                at: now,
                what: format!("{error:?}"),
            })
    }

    /// Nothing moved: keep the last valid owner when it is still running, else stop the group.
    fn refuse(&mut self, reason: Refusal) -> Handover {
        if let Some(owner) = self.owner
            && self.master.mode(owner) == Some(Mode::Running)
        {
            return Handover::KeptPrevious { reason };
        }
        for &domain in &self.group {
            self.master.pause(domain);
        }
        Handover::Paused { reason }
    }
}
