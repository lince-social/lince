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

pub type DomainId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Running,
    Paused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wire {
    pub from: (DomainId, PortId),
    pub to: (DomainId, PortId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Batch {
    pub budget: u32,
}

impl Default for Batch {
    fn default() -> Self {
        Batch { budget: 1_024 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Advanced {
    pub reached: Stamp,
    pub delivered: u32,
    pub backlog: u32,
    pub ended_early: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wakes {
    pub inputs: u32,
    pub deadlines: u32,
    pub output_changes: u32,
}

struct Entry {
    domain: Box<dyn Stepping + Send>,
    mode: Mode,
    offset: Time,
    initial: Snapshot,
}

pub struct Master {
    entries: Vec<Entry>,
    wires: Vec<Wire>,
    delivered: Vec<Option<Value>>,
    now: Time,
    wakes: u64,
    sources: Wakes,
    max_rounds: u32,
    behind: Vec<(DomainId, Time)>,
    early: Vec<(DomainId, Time)>,
}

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

    pub fn wakes(&self) -> u64 {
        self.wakes
    }

    pub fn take_behind(&mut self) -> Vec<(DomainId, Time)> {
        std::mem::take(&mut self.behind)
    }

    pub fn take_early(&mut self) -> Vec<(DomainId, Time)> {
        std::mem::take(&mut self.early)
    }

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
        let shown = self.entries[from.0 as usize].domain.output(from.1);
        self.wires.push(wire);
        self.delivered.push(shown);
        Ok(())
    }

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
            self.now = point;
            if due.is_none() {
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
            let _ = self.entries[w.to.0 as usize].domain.set_input(w.to.1, v);
        }
    }

    pub fn set_input(&mut self, id: DomainId, port: PortId, value: Value) -> Result<(), StepError> {
        let Some(e) = self.entries.get_mut(id as usize) else {
            return Err(StepError::NoSuchPort(port));
        };
        e.domain.set_input(port, value)?;
        self.sources.inputs = self.sources.inputs.saturating_add(1);
        self.exchange();
        Ok(())
    }

    pub fn pause(&mut self, id: DomainId) {
        if let Some(e) = self.entries.get_mut(id as usize) {
            e.mode = Mode::Paused;
        }
    }

    pub fn run(&mut self, id: DomainId) {
        let now = self.now;
        if let Some(e) = self.entries.get_mut(id as usize)
            && e.mode == Mode::Paused
        {
            e.mode = Mode::Running;
            e.offset = now.saturating_sub(e.domain.now());
        }
    }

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

    pub fn snapshots(&self) -> Vec<Snapshot> {
        self.entries.iter().map(|e| e.domain.get_state()).collect()
    }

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

    pub fn state_hashes(&self) -> Vec<u64> {
        self.entries.iter().map(|e| e.domain.state_hash()).collect()
    }
}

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
