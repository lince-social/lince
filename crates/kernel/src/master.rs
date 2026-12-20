//! The one master (M5.R6): it advances the domains of a workspace — activities, Dynamics worlds,
//! and later network solvers, emulators and external workers — through [`Stepping`] alone, and
//! carries values along the wires between their ports.
//!
//! - **Communication points.** [`Master::advance_to`] goes from due time to due time: the
//!   earliest [`Stepping::next_due`] of every running domain. At each point every running domain
//!   is advanced to it, in the order they were added, and then every wire whose source changed
//!   since it was wired or last delivered delivers its value; a domain an input woke is due at the same point and is advanced again.
//!   With nothing due nothing runs: a driver that sleeps until [`Master::next_due`] (and parks
//!   on `None`) makes no wake-ups (M5.R3).
//! - **Loops.** A wire that would close a loop with no delay through the domains' feedthrough is
//!   refused when it is made, as inside an activity (M5.R2). Rounds at one point are capped as a
//!   guard only.
//! - **Run, Pause, Step and Reset** per domain: a paused domain's clock stands still and it is
//!   not due; Step advances it to its own next due time; Reset sets the state it had when added.
//! - **Recording** (M5.R8): [`Master::snapshots`] and [`Master::restore`] are the periodic state
//!   snapshots beside a command log.
//!
//! # One clock authority (Ailuros 17)
//!
//! [`Authority`] owns one master for a coupled run: inputs are scheduled at stamped instants
//! (nanosecond, microstep, source) and journalled as delivered, and a checkpoint carries the
//! model and assembly digests it was taken on, so a changed one refuses it (`clock.rs`). It goes
//! point by point, records the outputs it is asked to watch with their stamps, and reports
//! overruns, failed settles, how each domain's cycles map to time and where a timing comparison
//! has no evidence.
//!
//! # Bounded batches and an honest clock (Fidelity, `detail_binding`)
//!
//! [`Master::advance_batched`] goes to an instant in batches of at most [`Batch::budget`] events.
//! A batch that ends early — the budget spent, or a domain that fell behind its own
//! [`crate::Budget::per_advance`] — resumes from the instant it actually reached and says how
//! much is left in [`Advanced::backlog`].
//!
//! **The invariant it exists to keep: the clock is never reported past an undelivered event.**
//! [`Master::advance_to`] moves [`Master::now`] only to a communication point whose events it has
//! just processed, and [`Advanced::reached`] is that point — never the instant asked for while
//! [`Advanced::backlog`] is not zero. Reporting the requested instant with events still queued is
//! the exact bug this exists to prevent.
//!
//! # What wakes a master (Blink)
//!
//! [`Master::wake_sources`] counts the three, and only the three: an input arriving from outside,
//! a deadline a domain declared through [`Stepping::next_due`], and an output change crossing a
//! wire. A view, a camera, a frame rate, a window size or a redraw is **not** among them: a
//! change of camera cannot schedule a solver job, and nothing a drawing does appears in these
//! counts. Between two deadlines, with its inputs unchanged, a timed activity therefore processes
//! zero events — [`Advanced::delivered`] and [`crate::Activity::processed`] say so.

// `master::Advanced` is what one *bounded* advance did, in the master's own terms; the
// `Stepping` one, which `advance_to` and `step` still return unchanged, is what one domain did.
use lince_wire::stepping::{
    Advanced as DomainAdvanced, Causality, Port, PortId, SOURCE_INPUT, Snapshot, Stamp, StepError,
    Stepping, Time, Value,
};

use crate::activity::{compatible, cycle_through, strongly_connected};
use crate::refusal::Refusal;

mod clock;
mod exchange;
mod frames;
pub use frames::FrameClock;
pub use exchange::Exchange;
mod transaction;
pub use clock::{
    Accepted, Authority, ClockCheckpoint, ClockError, DeviceTime, Divergence, Incident, Lacking,
    Reached, Sample, Scheduled, Timing, WallClock, first_divergence, settle_reason, wall_clock,
};
pub use transaction::{
    Checkpoint, Handover, Input, MAX_TRANSACTION_INPUTS, PreparedBoundary, SettleError, StateMap,
    Transaction,
};

/// A domain of the master, by index.
pub type DomainId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Running,
    Paused,
}

/// A wire from a domain's output to another's input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wire {
    pub from: (DomainId, PortId),
    pub to: (DomainId, PortId),
}

/// How much one bounded advance may deliver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Batch {
    /// Events one call to [`Master::advance_batched`] may deliver. A budget of nothing is
    /// refused: a batch that can do nothing could never make progress.
    pub budget: u32,
}

impl Default for Batch {
    fn default() -> Self {
        Batch { budget: 1_024 }
    }
}

/// What one bounded advance did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Advanced {
    /// The communication point the master's clock now stands at, which is the last point whose
    /// events it delivered — never the instant asked for while `backlog` is not zero.
    ///
    /// It carries the master's own marks: `source` is [`SOURCE_INPUT`], because the master stands
    /// outside every domain, and `micro` is the round at that nanosecond (0 for the first), so
    /// that an event still due at a later microstep of the same nanosecond is plainly after it.
    pub reached: Stamp,
    /// Events delivered: the work every running domain reported.
    pub delivered: u32,
    /// Running domains that still have work due at or before the instant asked for. Zero is the
    /// only state in which the clock may be reported at that instant.
    pub backlog: u32,
    /// The budget was spent, a domain fell behind, or one point took more rounds than the guard
    /// allows, before the instant asked for was reached.
    pub ended_early: bool,
}

/// What woke a master, counted by kind. A view, a camera, a frame rate or a redraw is not among
/// them (see the module's "What wakes a master").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wakes {
    /// Inputs delivered from outside: a person's edit, a panel's field, a queued input.
    pub inputs: u32,
    /// Communication points run because a domain declared work due at them.
    pub deadlines: u32,
    /// Values a wire carried because its source output changed.
    pub output_changes: u32,
}

struct Entry {
    domain: Box<dyn Stepping + Send>,
    mode: Mode,
    /// Master time minus the domain's time.
    offset: Time,
    initial: Snapshot,
}

pub struct Master {
    entries: Vec<Entry>,
    wires: Vec<Wire>,
    /// The value each wire last delivered.
    delivered: Vec<Option<Value>>,
    now: Time,
    wakes: u64,
    /// What woke it, by kind; see [`Master::wake_sources`].
    sources: Wakes,
    /// Rounds at one point before the guard moves on.
    max_rounds: u32,
    /// Where a domain overran its own budget on the checked path: it did work at a point and
    /// still had work due there, so the point needed another round. At most [`MAX_BEHIND`] since
    /// last taken ([`Master::take_behind`]).
    behind: Vec<(DomainId, Time)>,
    /// Where a domain returned early on the checked path and the run agreed on that earlier
    /// boundary (FMI 3 `earlyReturn`), master time. At most [`MAX_BEHIND`] since last taken
    /// ([`Master::take_early`]).
    early: Vec<(DomainId, Time)>,
}

/// Budget overruns a master keeps until they are taken.
pub const MAX_BEHIND: usize = 256;

impl std::fmt::Debug for Master {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Master")
            .field("domains", &self.entries.len())
            .field("wires", &self.wires.len())
            .field("now", &self.now)
            .field("wakes", &self.wakes)
            .finish_non_exhaustive()
    }
}

impl Default for Master {
    fn default() -> Self {
        Master::new()
    }
}

impl Master {
    pub fn new() -> Master {
        Master {
            entries: Vec::new(),
            wires: Vec::new(),
            delivered: Vec::new(),
            now: 0,
            wakes: 0,
            sources: Wakes::default(),
            max_rounds: 64,
            behind: Vec::new(),
            early: Vec::new(),
        }
    }

    /// Adds a domain; its clock starts where the master stands. Its state now is what Reset goes
    /// back to.
    pub fn add(&mut self, domain: Box<dyn Stepping + Send>) -> DomainId {
        let initial = domain.get_state();
        let offset = self.now.saturating_sub(domain.now());
        self.entries.push(Entry {
            domain,
            mode: Mode::Running,
            offset,
            initial,
        });
        (self.entries.len() - 1) as DomainId
    }

    pub fn now(&self) -> Time {
        self.now
    }

    /// Communication points the master has run: the wake-ups a real-time driver would make.
    pub fn wakes(&self) -> u64 {
        self.wakes
    }

    /// Each domain and communication point at which the domain overran its own budget on the
    /// checked path, in order, since last taken; then the list starts empty again. A domain that
    /// is still behind when the rounds at a point run out fails the point instead
    /// ([`SettleError::Behind`]).
    pub fn take_behind(&mut self) -> Vec<(DomainId, Time)> {
        std::mem::take(&mut self.behind)
    }

    /// The early returns the checked path accepted since last asked: the domain and the earlier
    /// boundary (master time) the run agreed on, each event once.
    pub fn take_early(&mut self) -> Vec<(DomainId, Time)> {
        std::mem::take(&mut self.early)
    }

    /// What woke it, by kind. The three kinds are the whole list: an input, a deadline, an output
    /// change. A view, a camera or a frame rate is not a wake source, so a change of camera
    /// cannot schedule a solver job.
    pub fn wake_sources(&self) -> Wakes {
        self.sources
    }

    pub fn domain(&self, id: DomainId) -> Option<&(dyn Stepping + Send)> {
        self.entries.get(id as usize).map(|e| &*e.domain)
    }

    pub fn mode(&self, id: DomainId) -> Option<Mode> {
        self.entries.get(id as usize).map(|e| e.mode)
    }

    fn port(&self, (d, p): (DomainId, PortId)) -> Result<&Port, Refusal> {
        self.entries
            .get(d as usize)
            .and_then(|e| e.domain.ports().get(p as usize))
            .ok_or(Refusal::UnknownPort { port: p })
    }

    fn port_name(&self, (d, p): (DomainId, PortId)) -> String {
        match (self.entries.get(d as usize), self.port((d, p))) {
            (Some(e), Ok(port)) => format!("{}.{}", e.domain.name(), port.name),
            _ => format!("domain {d} port {p}"),
        }
    }

    /// Wires output `from` to input `to`.
    pub fn connect(
        &mut self,
        from: (DomainId, PortId),
        to: (DomainId, PortId),
    ) -> Result<(), Refusal> {
        let (out, inp) = (self.port(from)?.clone(), self.port(to)?.clone());
        if out.causality != Causality::Output {
            return Err(Refusal::Causality {
                port: self.port_name(from),
                expected: Causality::Output,
                found: out.causality,
            });
        }
        if inp.causality != Causality::Input {
            return Err(Refusal::Causality {
                port: self.port_name(to),
                expected: Causality::Input,
                found: inp.causality,
            });
        }
        compatible(out.ty, inp.ty)?;
        let wire = Wire { from, to };
        if let Some(path) = self.zero_delay_loop(wire) {
            return Err(Refusal::ZeroDelayLoop { path });
        }
        // Only changes cross a wire: the value the source shows now counts as delivered.
        let shown = self.entries[from.0 as usize].domain.output(from.1);
        self.wires.push(wire);
        self.delivered.push(shown);
        Ok(())
    }

    /// The loop with no delay that `extra` would close, by port name.
    fn zero_delay_loop(&self, extra: Wire) -> Option<Vec<String>> {
        let mut base = Vec::with_capacity(self.entries.len());
        let mut n = 0usize;
        for e in &self.entries {
            base.push(n);
            n += e.domain.ports().len();
        }
        let vertex = |(d, p): (DomainId, PortId)| base[d as usize] + p as usize;
        let mut adj: Vec<Vec<u32>> = vec![Vec::new(); n];
        for (d, e) in self.entries.iter().enumerate() {
            for (i, o) in e.domain.feedthrough() {
                adj[base[d] + i as usize].push((base[d] + o as usize) as u32);
            }
        }
        for w in self.wires.iter().chain(std::iter::once(&extra)) {
            adj[vertex(w.from)].push(vertex(w.to) as u32);
        }
        let comps = strongly_connected(&adj);
        let mut in_comp = vec![u32::MAX; n];
        for (c, comp) in comps.iter().enumerate() {
            for &v in comp {
                in_comp[v as usize] = c as u32;
            }
        }
        let start = vertex(extra.from);
        let comp = &comps[in_comp[start] as usize];
        if comp.len() < 2 && !adj[start].contains(&(start as u32)) {
            return None;
        }
        let path = cycle_through(&adj, &in_comp, start)?;
        let owner = |v: usize| -> (DomainId, PortId) {
            let d = base
                .iter()
                .rposition(|&b| b <= v)
                .expect("every port has a domain");
            (d as DomainId, (v - base[d]) as PortId)
        };
        Some(path.into_iter().map(|v| self.port_name(owner(v))).collect())
    }

    /// The master time of the earliest due work of a running domain; `None`: nothing is due.
    pub fn next_due(&self) -> Option<Time> {
        self.entries
            .iter()
            .filter(|e| e.mode == Mode::Running)
            .filter_map(|e| e.domain.next_due().map(|t| t.saturating_add(e.offset)))
            .min()
    }

    fn requires_checked_advance(&self) -> bool {
        self.entries.iter().any(|e| e.domain.requires_checked_advance())
    }

    /// Run through the last complete point. External domains always use
    /// the checked coordinator. Use try_advance_to to see a refusal.
    pub fn advance_to(&mut self, t: Time) -> DomainAdvanced {
        if self.requires_checked_advance() {
            return self.try_advance_to(t).unwrap_or_else(|_| DomainAdvanced {
                reached: self.now,
                work: 0,
            });
        }
        let mut work = 0u32;
        let mut rounds = 0u32;
        let mut last_point = None;
        while let Some(due) = self.next_due() {
            if due > t {
                break;
            }
            if last_point == Some(due) {
                rounds += 1;
                if rounds > self.max_rounds {
                    break;
                }
            } else {
                rounds = 0;
                last_point = Some(due);
                self.wakes += 1;
                self.sources.deadlines = self.sources.deadlines.saturating_add(1);
            }
            let point = due.max(self.now);
            work = work.saturating_add(self.point(point));
            self.now = point;
        }
        work = work.saturating_add(self.point(t.max(self.now)));
        self.now = self.now.max(t);
        DomainAdvanced {
            reached: self.now,
            work,
        }
    }

    /// Advances to `to` in bounded batches. One call stops as soon as it has delivered
    /// [`Batch::budget`] events; a communication point is never split, so the count may pass the
    /// budget by the work of its last point, and a domain's own [`crate::Budget::per_advance`] is
    /// the finer bound. A batch that ends early resumes from the instant it actually reached,
    /// which [`Advanced::reached`] names, and says what is left in [`Advanced::backlog`]: call it
    /// again with the same `to` to carry on. The event sequence is the same however it is split.
    ///
    /// The clock only ever moves to a point whose events were delivered, so it is never reported
    /// past an undelivered event. Refused: a budget of nothing, and an instant already passed.
    pub fn advance_batched(&mut self, to: Stamp, batch: Batch) -> Result<Advanced, Refusal> {
        if batch.budget == 0 {
            return Err(Refusal::Full {
                what: "events in one batch",
                limit: 0,
            });
        }
        if to.time < self.now {
            return Err(Refusal::Past {
                now: self.now,
                asked: to.time,
            });
        }
        if self.requires_checked_advance() {
            return self.advance_checked_batch(to, batch);
        }
        let mut delivered = 0u32;
        let mut ended_early = false;
        let mut last_point: Option<Time> = None;
        let mut micro = 0u32;
        let mut rounds = 0u32;
        loop {
            let due = self.next_due().filter(|&due| due <= to.time);
            if due.is_some() && delivered >= batch.budget {
                ended_early = true;
                break;
            }
            let point = due.unwrap_or(to.time).max(self.now);
            if last_point == Some(point) {
                rounds = rounds.saturating_add(1);
                micro = micro.saturating_add(1);
                if rounds > self.max_rounds {
                    ended_early = true;
                    break;
                }
            } else {
                rounds = 0;
                micro = 0;
                if due.is_some() {
                    self.wakes = self.wakes.saturating_add(1);
                    self.sources.deadlines = self.sources.deadlines.saturating_add(1);
                }
            }
            last_point = Some(point);
            delivered = delivered.saturating_add(self.point(point));
            // Only now, with this point's events delivered, may the clock stand at it.
            self.now = point;
            if due.is_none() {
                // Nothing was due at or before the instant asked for. Settling the point can
                // still make work due at it, and a domain that fell behind its own budget leaves
                // work at a point already run, so look again before calling the advance done.
                if self.next_due().is_some_and(|due| due <= to.time) {
                    continue;
                }
                break;
            }
        }
        Ok(Advanced {
            reached: Stamp::new(self.now, micro, SOURCE_INPUT),
            delivered,
            backlog: self.backlog(to.time),
            ended_early,
        })
    }

    /// Running domains with work still due at or before `to`.
    fn backlog(&self, to: Time) -> u32 {
        let count = self
            .entries
            .iter()
            .filter(|e| e.mode == Mode::Running)
            .filter(|e| {
                e.domain
                    .next_due()
                    .is_some_and(|due| due.saturating_add(e.offset) <= to)
            })
            .count();
        u32::try_from(count).unwrap_or(u32::MAX)
    }

    /// Every running domain advanced to master time `t`, then the wires.
    fn point(&mut self, t: Time) -> u32 {
        let mut work = 0u32;
        for e in &mut self.entries {
            if e.mode == Mode::Running {
                let done = e.domain.advance_to(t.saturating_sub(e.offset));
                work = work.saturating_add(done.work);
            }
        }
        self.exchange();
        work
    }

    /// Every wire whose source changed since it last delivered delivers its value.
    fn exchange(&mut self) {
        for (w, delivered) in self.wires.iter().zip(self.delivered.iter_mut()) {
            let Some(v) = self.entries[w.from.0 as usize].domain.output(w.from.1) else {
                continue;
            };
            if *delivered == Some(v) {
                continue;
            }
            *delivered = Some(v);
            self.sources.output_changes = self.sources.output_changes.saturating_add(1);
            // Checked when wired: the ports exist, the types agree.
            let _ = self.entries[w.to.0 as usize].domain.set_input(w.to.1, v);
        }
    }

    /// An input from outside arrives at domain `id` at the domain's own time, running or paused
    /// (a person's edit, a panel's field); what it changes crosses the wires at once.
    pub fn set_input(&mut self, id: DomainId, port: PortId, value: Value) -> Result<(), StepError> {
        let Some(e) = self.entries.get_mut(id as usize) else {
            return Err(StepError::NoSuchPort(port));
        };
        e.domain.set_input(port, value)?;
        self.sources.inputs = self.sources.inputs.saturating_add(1);
        self.exchange();
        Ok(())
    }

    /// Pause: the domain's clock stands still and it is not due.
    pub fn pause(&mut self, id: DomainId) {
        if let Some(e) = self.entries.get_mut(id as usize) {
            e.mode = Mode::Paused;
        }
    }

    /// Run: the domain's clock goes on from where it stood.
    pub fn run(&mut self, id: DomainId) {
        let now = self.now;
        if let Some(e) = self.entries.get_mut(id as usize)
            && e.mode == Mode::Paused
        {
            e.mode = Mode::Running;
            e.offset = now.saturating_sub(e.domain.now());
        }
    }

    /// Step: the domain advances to its own next due time, running or paused; then the wires.
    pub fn step(&mut self, id: DomainId) -> DomainAdvanced {
        let Some(e) = self.entries.get_mut(id as usize) else {
            return DomainAdvanced::default();
        };
        if e.domain.requires_checked_advance() {
            let local = e.domain.now();
            let offset = e.offset;
            let next = e.domain.next_due().and_then(|t| t.checked_add(offset));
            if e.mode != Mode::Running || next.is_none() {
                return DomainAdvanced { reached: local, work: 0 };
            }
            let done = self.advance_to(next.expect("checked next boundary"));
            return DomainAdvanced {
                reached: done.reached.saturating_sub(offset),
                work: done.work,
            };
        }
        let done = match e.domain.next_due() {
            Some(t) => e.domain.advance_to(t),
            None => DomainAdvanced {
                reached: e.domain.now(),
                work: 0,
            },
        };
        if e.mode == Mode::Running {
            e.offset = self.now.saturating_sub(e.domain.now());
        }
        self.exchange();
        done
    }

    /// Reset: the domain's state when it was added; its clock goes on from where the master
    /// stands.
    pub fn reset(&mut self, id: DomainId) -> Result<(), StepError> {
        let now = self.now;
        let Some(e) = self.entries.get_mut(id as usize) else {
            return Ok(());
        };
        if e.domain.rollback_unavailable().is_some() || e.domain.advance_failure().is_some() {
            return Err(StepError::Unavailable);
        }
        let before = e.domain.get_state();
        if e.domain.advance_failure().is_some() {
            return Err(StepError::Unavailable);
        }
        if let Err(error) = e.domain.set_state(&e.initial) {
            e.domain.recover_failed_point(&before)?;
            return Err(error);
        }
        if e.domain.now() != e.initial.time || e.domain.state_hash() != e.initial.hash {
            e.domain.recover_failed_point(&before)?;
            return Err(StepError::ForeignSnapshot);
        }
        e.offset = now.saturating_sub(e.domain.now());
        Ok(())
    }

    /// Every domain's state now, in the order they were added.
    pub fn snapshots(&self) -> Vec<Snapshot> {
        self.entries.iter().map(|e| e.domain.get_state()).collect()
    }

    /// Sets every domain's state from [`Master::snapshots`]; the clocks go on from where the
    /// master stands.
    pub fn restore(&mut self, snapshots: &[Snapshot]) -> Result<(), StepError> {
        if snapshots.len() != self.entries.len() {
            return Err(StepError::ForeignSnapshot);
        }
        let now = self.now;
        let before = self.rollback_point(now).map_err(|_| StepError::Unavailable)?;
        for (i, s) in snapshots.iter().enumerate() {
            let e = &mut self.entries[i];
            let restored = e.domain.set_state(s).and_then(|()| {
                (e.domain.now() == s.time && e.domain.state_hash() == s.hash
                    && e.domain.advance_failure().is_none())
                    .then_some(())
                    .ok_or(StepError::ForeignSnapshot)
            });
            if let Err(error) = restored {
                self.load_point(&before)
                    .map_err(|_| StepError::ForeignSnapshot)?;
                return Err(error);
            }
            e.offset = now.saturating_sub(e.domain.now());
        }
        for (w, d) in self.wires.iter().zip(self.delivered.iter_mut()) {
            *d = self.entries[w.from.0 as usize].domain.output(w.from.1);
        }
        Ok(())
    }

    /// The hashes of every domain's state.
    pub fn state_hashes(&self) -> Vec<u64> {
        self.entries.iter().map(|e| e.domain.state_hash()).collect()
    }
}

/// What a real-time driver does with a master: sleep until the next due time (park when there is
/// none), advance to it, again, until `until`. Returns the wake-ups.
pub fn drive(master: &mut Master, until: Time) -> u64 {
    let before = master.wakes();
    while let Some(due) = master.next_due() {
        if due > until {
            break;
        }
        let at = master.now();
        let result = master.advance_to(due);
        if result.reached < due || result.reached == at && master.next_due() == Some(due) {
            break;
        }
    }
    master.wakes() - before
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::Activity;
    use crate::devices;
    use crate::form::Quantity;
    use lince_wire::stepping::SECOND;
    use std::sync::Arc;

    /// An activity of `n` Timers armed at `at`.
    fn timers(n: u32, at: f64) -> Activity {
        let mut a = Activity::new("timers", 16);
        let t = Arc::new(devices::timer(Quantity::seconds(at), None).expect("timer"));
        for i in 0..n {
            a.add(&format!("Timer {i}"), i + 1, t.clone()).expect("add");
        }
        a
    }

    #[test]
    fn a_thousand_timers_armed_far_ahead_make_no_wake_ups_for_a_minute() {
        let mut m = Master::new();
        m.add(Box::new(timers(1_000, 3_600.0)));
        assert_eq!(drive(&mut m, 0), 1, "the timers are armed at time 0");
        assert_eq!(m.next_due(), Some(3_600 * SECOND));
        assert_eq!(drive(&mut m, 60 * SECOND), 0, "no wake-up in a minute");
        assert_eq!(
            drive(&mut m, 3_600 * SECOND),
            1,
            "one wake-up when they are due"
        );
        assert_eq!(m.next_due(), None, "then nothing is due");
    }

    #[test]
    fn a_paused_domain_is_not_due_and_goes_on_from_where_it_stood() {
        let mut m = Master::new();
        let d = m.add(Box::new(timers(2, 1.0)));
        m.advance_to(0);
        m.pause(d);
        assert_eq!(m.next_due(), None);
        m.advance_to(10 * SECOND);
        m.run(d);
        assert_eq!(
            m.next_due(),
            Some(11 * SECOND),
            "one second of its own clock later"
        );
        m.step(d);
        assert_eq!(m.domain(d).and_then(|x| x.next_due()), None);
        m.reset(d).expect("reset");
        assert_eq!(m.domain(d).map(|x| x.now()), Some(0));
    }
}
