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

use lince_wire::stepping::{
    Advanced, Causality, Port, PortId, Snapshot, StepError, Stepping, Time, Value,
};

use crate::activity::{compatible, cycle_through, strongly_connected};
use crate::refusal::Refusal;

mod transaction;
pub use transaction::{Checkpoint, Input, PreparedBoundary, SettleError};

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
    /// Rounds at one point before the guard moves on.
    max_rounds: u32,
}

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
            max_rounds: 64,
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

    /// Runs every communication point up to and including `t`, then stands at `t`.
    pub fn advance_to(&mut self, t: Time) -> Advanced {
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
            }
            let point = due.max(self.now);
            work = work.saturating_add(self.point(point));
            self.now = point;
        }
        work = work.saturating_add(self.point(t.max(self.now)));
        self.now = self.now.max(t);
        Advanced {
            reached: self.now,
            work,
        }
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
    pub fn step(&mut self, id: DomainId) -> Advanced {
        let Some(e) = self.entries.get_mut(id as usize) else {
            return Advanced::default();
        };
        let done = match e.domain.next_due() {
            Some(t) => e.domain.advance_to(t),
            None => Advanced {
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
        e.domain.set_state(&e.initial)?;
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
        let before = self.checkpoint();
        for (i, s) in snapshots.iter().enumerate() {
            let e = &mut self.entries[i];
            if let Err(error) = e.domain.set_state(s) {
                self.rewind(&before)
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
        master.advance_to(due);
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
