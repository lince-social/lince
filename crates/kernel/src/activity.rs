//! An activity: a network of nodes (instances of checked forms) on one clock of events, its state
//! in arrays (M5.R5), its agenda, its causal trace, and the stepping interface (M5.R6).
//!
//! # What "the same time" means (EVT.T01)
//!
//! - **Timers.** A timer due at `t` fires at `(t, 0, owner)`: before anything its firing causes,
//!   and among the timers of the same instant in the order of their owners' source ids.
//! - **Outputs.** An output a node emits while handling an event at `(t, µ)` is delivered over a
//!   connection with no delay at `(t, µ + 1, emitter)`, and after `d` ns at `(t + d, 0,
//!   emitter)`. A master reads an output at `t` once the activity has handled every event at or
//!   before `t`.
//! - **Inputs.** An input from outside that arrives while the activity stands at `t` takes `(t,
//!   0, 0)` when nothing at `t` has been handled yet, else the microstep after the last one
//!   handled: it is never ordered before an event already handled, and source 0 puts it before
//!   every node's event of its microstep.
//! - **Known future inputs.** [`Activity::set_input`] can only ever say "now", so it cannot
//!   deliver an input at an instant the activity has not reached. [`Activity::queue_input`] does:
//!   it takes a [`QueuedInput`] at a future instant, bounded at [`MAX_QUEUED_INPUTS`] per
//!   activity, and refuses an instant at or before the present one rather than applying it late.
//!   A queued input at microstep 0 of the instant a timer is due is settled **before** that edge
//!   (`crate::agenda::Rank::External`), so it can retire the timer's generation and the edge
//!   never fires.
//!
//! # Loops (M5.R2)
//!
//! A connection with no delay that would close a loop with no delay is refused when it is made:
//! the ports and connections form a graph — a connection with no delay is an edge from an output
//! to an input, a node's feedthrough an edge from an input to an output — whose strongly connected
//! components (Tarjan's algorithm) must each be a single port. The refusal names the loop, port
//! by port. The run-time cap on microsteps per instant ([`Budget::per_instant`]) stays only as a
//! guard for loops through timers armed with no delay.
//!
//! # Run, Pause, Step, Reset and the budget (EVT.T03)
//!
//! An activity wakes only for a due event or an input. [`Activity::run_to`] handles every event
//! due up to a time, at most [`Budget::per_advance`] of them (the rest at the next advance: the
//! activity falls behind rather than holding its thread); [`Activity::step`] handles the next
//! instant alone; [`Activity::reset`] goes back to time 0 with every node as it started. Pausing
//! is the master's ([`crate::master::Master::pause`]): a paused activity's clock does not move.
//! [`Activity::processed`] counts the events handled, so a test can require that between two
//! deadlines, with its inputs unchanged, a timed activity handles **none**.
//!
//! # Cancelling an edge (Blink)
//!
//! Cutting a timed activity's power cancels its next edge and darkens its output;
//! [`crate::form::Effect::Cancel`] retires that generation in the agenda, so
//! [`Activity::generations`] counts it as cancelled and no longer as live. Enabling the activity
//! again arms the timer afresh, at a full interval rather than the remainder of the one it lost.

use std::sync::Arc;

use lince_wire::stepping::{
    Advanced, Causality, Clock, Port, PortId, SECOND, SOURCE_INPUT, Snapshot, SourceId, Stamp,
    StateHasher, StepError, Stepping, Time, Ty, Value,
};

use crate::agenda::{Agenda, Generations, Job, Pending};
use crate::form::{Checked, Effect, Trigger, duration};
use crate::refusal::Refusal;
use crate::trace::{Entry, TraceRing, What};

/// A node of an activity, by index.
pub type NodeId = u32;

/// A port of a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct End {
    pub node: NodeId,
    pub port: PortId,
}

/// A connection from an output to an input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    pub from: End,
    pub to: End,
    pub delay: Time,
}

/// The outside channel a queued input belongs to: a stable id its caller keeps across runs (a
/// panel's field, a recorded input history, a case). The kernel stamps every external input with
/// [`SOURCE_INPUT`], which is what puts it before the scheduled edges of its microstep; this id
/// only tells two queued inputs apart, so that one channel cannot queue the same input twice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Source(pub SourceId);

/// An external input known in advance, delivered at a future instant.
///
/// Bounded: an activity holds at most [`MAX_QUEUED_INPUTS`] of them, and a queued input at or
/// before the present instant is refused rather than applied late.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QueuedInput {
    /// When it is delivered. Its nanosecond must be after the activity's present one; its
    /// microstep is the caller's, and microstep 0 precedes every edge scheduled for that instant.
    pub at: Stamp,
    /// The activity's own port, as [`Activity::expose`] numbered it.
    pub port: PortId,
    pub value: Value,
    pub source: Source,
}

/// Queued inputs one activity may hold at once.
pub const MAX_QUEUED_INPUTS: usize = 64;

/// How much an activity may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    /// Microsteps at one instant before the guard stops that instant's events.
    pub per_instant: u32,
    /// Events handled by one advance.
    pub per_advance: u32,
}

impl Default for Budget {
    fn default() -> Self {
        Budget {
            per_instant: 1_000,
            per_advance: 100_000,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Node {
    form: Arc<Checked>,
    name: String,
    source: SourceId,
    /// Where its slots, ports and timer generations start in the activity's arrays.
    state: usize,
    ports: usize,
    timers: usize,
}

/// Everything that changes as an activity runs: what a snapshot holds.
#[derive(Clone, Debug, Default)]
struct Run {
    now: Time,
    /// The last event handled.
    last: Option<Stamp>,
    state: Vec<Value>,
    ports: Vec<Value>,
    generations: Vec<u32>,
    agenda: Agenda,
    guard_trips: u64,
    /// Events handled since the activity began or was reset.
    processed: u64,
    /// Known future inputs not yet delivered, oldest first, and the agenda ids that carry them.
    /// The two run together: `queued_ids[i]` delivers `queued[i]`.
    queued: Vec<QueuedInput>,
    queued_ids: Vec<u64>,
}

/// An activity's state, inside a [`Snapshot`].
#[derive(Clone, Debug)]
struct Saved {
    run: Run,
    trace: TraceRing,
    topology: Arc<Topology>,
}

/// Equal vector lengths alone cannot establish that two activities have
/// compatible reactions, wiring or exposed ports. Share the immutable layout
/// across all snapshots until the next structural edit.
#[derive(Debug, PartialEq)]
struct Topology {
    nodes: Vec<Node>,
    links: Vec<Link>,
    exposed: Vec<Port>,
    behind: Vec<End>,
    trace_capacity: usize,
    budget: Budget,
}

#[derive(Debug)]
pub struct Activity {
    name: String,
    nodes: Vec<Node>,
    links: Vec<Link>,
    /// Per port of the activity (all nodes' ports in a row): the connections leaving it.
    fanout: Vec<Vec<u32>>,
    /// The ports the activity shows its master, and the node ports behind them.
    exposed: Vec<Port>,
    behind: Vec<End>,
    run: Run,
    trace: TraceRing,
    budget: Budget,
    scratch: Vec<Value>,
    topology: std::sync::OnceLock<Arc<Topology>>,
}

impl Activity {
    /// An empty activity whose trace keeps `trace` entries.
    pub fn new(name: &str, trace: usize) -> Activity {
        Activity {
            name: name.to_string(),
            nodes: Vec::new(),
            links: Vec::new(),
            fanout: Vec::new(),
            exposed: Vec::new(),
            behind: Vec::new(),
            run: Run::default(),
            trace: TraceRing::new(trace),
            budget: Budget::default(),
            scratch: Vec::new(),
            topology: std::sync::OnceLock::new(),
        }
    }

    pub fn set_budget(&mut self, budget: Budget) {
        let _ = self.topology.take();
        self.budget = budget;
    }

    pub fn budget(&self) -> Budget {
        self.budget
    }

    /// Adds a node of form `form`, named `name`, whose events carry source id `source` (unique in
    /// the activity, never [`SOURCE_INPUT`]). Its start reactions run at the activity's time.
    pub fn add(
        &mut self,
        name: &str,
        source: SourceId,
        form: Arc<Checked>,
    ) -> Result<NodeId, Refusal> {
        if source == SOURCE_INPUT || self.nodes.iter().any(|n| n.source == source) {
            return Err(Refusal::Source(source));
        }
        let f = form.form();
        let node = Node {
            name: name.to_string(),
            source,
            state: self.run.state.len(),
            ports: self.run.ports.len(),
            timers: self.run.generations.len(),
            form: form.clone(),
        };
        self.run.state.extend(f.state.iter().map(|s| s.init));
        self.run
            .ports
            .extend(f.ports.iter().map(|p| Value::zero(p.ty)));
        self.run
            .generations
            .extend(std::iter::repeat_n(0, f.timers as usize));
        self.fanout.extend(f.ports.iter().map(|_| Vec::new()));
        let id = self.nodes.len() as NodeId;
        let _ = self.topology.take();
        self.nodes.push(node);
        self.schedule_start(id);
        Ok(id)
    }

    fn schedule_start(&mut self, id: NodeId) {
        let node = &self.nodes[id as usize];
        let has_start = node
            .form
            .form()
            .reactions
            .iter()
            .any(|r| r.trigger == Trigger::Start);
        if has_start {
            let stamp = self.arrival(node.source);
            self.run.agenda.push(stamp, id, Job::Start, None);
        }
    }

    /// The stamp of something arriving now from `source` (see the module's "the same time").
    fn arrival(&self, source: SourceId) -> Stamp {
        match self.run.last {
            Some(l) if l.time == self.run.now => {
                Stamp::new(self.run.now, l.micro.saturating_add(1), source)
            }
            _ => Stamp::new(self.run.now, 0, source),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The node called `name`.
    pub fn node(&self, name: &str) -> Option<NodeId> {
        self.nodes
            .iter()
            .position(|n| n.name == name)
            .map(|i| i as NodeId)
    }

    pub fn node_name(&self, node: NodeId) -> Option<&str> {
        self.nodes.get(node as usize).map(|n| n.name.as_str())
    }

    /// Port `port` of node `node`, by name.
    pub fn end(&self, node: NodeId, port: &str) -> Result<End, Refusal> {
        let n = self
            .nodes
            .get(node as usize)
            .ok_or_else(|| Refusal::UnknownName(format!("node {node}")))?;
        let p = n
            .form
            .form()
            .port_named(port)
            .ok_or_else(|| Refusal::UnknownName(format!("{}.{port}", n.name)))?;
        Ok(End { node, port: p })
    }

    fn port_of(&self, end: End) -> Result<&Port, Refusal> {
        self.nodes
            .get(end.node as usize)
            .and_then(|n| n.form.form().ports.get(end.port as usize))
            .ok_or(Refusal::UnknownPort { port: end.port })
    }

    /// "Node.port".
    pub fn end_name(&self, end: End) -> String {
        match (self.nodes.get(end.node as usize), self.port_of(end)) {
            (Some(n), Ok(p)) => format!("{}.{}", n.name, p.name),
            _ => format!("node {} port {}", end.node, end.port),
        }
    }

    fn global(&self, end: End) -> usize {
        self.nodes[end.node as usize].ports + end.port as usize
    }

    /// Connects output `from` to input `to`, delivering after `delay` ns. Refused: an end that is
    /// not an output or not an input, different types or units, a loop with no delay.
    pub fn connect(&mut self, from: End, to: End, delay: Time) -> Result<(), Refusal> {
        let (out, inp) = (self.port_of(from)?.clone(), self.port_of(to)?.clone());
        if out.causality != Causality::Output {
            return Err(Refusal::Causality {
                port: self.end_name(from),
                expected: Causality::Output,
                found: out.causality,
            });
        }
        if inp.causality != Causality::Input {
            return Err(Refusal::Causality {
                port: self.end_name(to),
                expected: Causality::Input,
                found: inp.causality,
            });
        }
        compatible(out.ty, inp.ty)?;
        let link = Link { from, to, delay };
        if delay == 0
            && let Some(path) = self.zero_delay_loop(Some(link))
        {
            return Err(Refusal::ZeroDelayLoop { path });
        }
        let g = self.global(from);
        self.fanout[g].push(self.links.len() as u32);
        let _ = self.topology.take();
        self.links.push(link);
        Ok(())
    }

    /// Removes the connections from `from` to `to`; whether there were any.
    pub fn disconnect(&mut self, from: End, to: End) -> bool {
        let _ = self.topology.take();
        let before = self.links.len();
        self.links.retain(|l| !(l.from == from && l.to == to));
        for f in &mut self.fanout {
            f.clear();
        }
        let froms: Vec<usize> = self.links.iter().map(|l| self.global(l.from)).collect();
        for (i, g) in froms.into_iter().enumerate() {
            self.fanout[g].push(i as u32);
        }
        self.links.len() != before
    }

    pub fn links(&self) -> &[Link] {
        &self.links
    }

    /// The edges with no delay between the activity's ports, with `extra` as if it were made.
    fn zero_delay_graph(&self, extra: Option<Link>) -> Vec<Vec<u32>> {
        let mut adj: Vec<Vec<u32>> = vec![Vec::new(); self.run.ports.len()];
        for node in &self.nodes {
            for &(i, o) in node.form.feedthrough() {
                adj[node.ports + i as usize].push((node.ports + o as usize) as u32);
            }
        }
        for l in self.links.iter().chain(extra.iter()) {
            if l.delay == 0 {
                adj[self.global(l.from)].push(self.global(l.to) as u32);
            }
        }
        adj
    }

    /// A loop with no delay, if the connections (with `extra`) hold one: its ports by name, the
    /// first repeated at the end; the loop through `extra` when there is one.
    fn zero_delay_loop(&self, extra: Option<Link>) -> Option<Vec<String>> {
        let adj = self.zero_delay_graph(extra);
        let comps = strongly_connected(&adj);
        let mut in_comp = vec![u32::MAX; adj.len()];
        for (c, comp) in comps.iter().enumerate() {
            for &v in comp {
                in_comp[v as usize] = c as u32;
            }
        }
        let cyclic =
            |c: usize| comps[c].len() > 1 || adj[comps[c][0] as usize].contains(&comps[c][0]);
        let start = extra
            .map(|l| self.global(l.from))
            .filter(|&v| cyclic(in_comp[v] as usize))
            .or_else(|| {
                (0..comps.len())
                    .find(|&c| cyclic(c))
                    .map(|c| comps[c][0] as usize)
            })?;
        let path = cycle_through(&adj, &in_comp, start)?;
        let owner = |g: usize| -> End {
            let node = self
                .nodes
                .iter()
                .rposition(|n| n.ports <= g)
                .expect("every port has a node");
            End {
                node: node as NodeId,
                port: (g - self.nodes[node].ports) as PortId,
            }
        };
        Some(path.into_iter().map(|g| self.end_name(owner(g))).collect())
    }

    /// Shows port `end` to the activity's master as port `name`, of the same type and causality.
    pub fn expose(&mut self, end: End, name: &str) -> Result<PortId, Refusal> {
        let port = self.port_of(end)?.clone();
        let _ = self.topology.take();
        self.exposed.push(Port {
            name: name.to_string(),
            ..port
        });
        self.behind.push(end);
        Ok((self.exposed.len() - 1) as PortId)
    }

    pub fn trace(&self) -> &TraceRing {
        &self.trace
    }

    /// A port's last value.
    pub fn value(&self, end: End) -> Option<Value> {
        self.port_of(end).ok()?;
        self.run.ports.get(self.global(end)).copied()
    }

    /// A parameter is fixed for the duration of a run. It can be initialized
    /// before the first event, including after Reset, and never by set_input.
    pub fn initialize_parameter(&mut self, end: End, value: Value) -> Result<(), String> {
        let port = self.port_of(end).map_err(|e| e.to_string())?;
        if self.now() != 0 || self.run.last.is_some() || self.trace.written() != 0
            || port.causality != Causality::Parameter || !value.fits(port.ty)
            || value.as_real().is_some_and(|n|!n.is_finite()) {
            return Err("Choose a typed, finite parameter before starting the activity".into());
        }
        let index = self.global(end);
        self.run.ports[index] = value;
        Ok(())
    }

    /// A node's state slots.
    pub fn state_of(&self, node: NodeId) -> &[Value] {
        match self.nodes.get(node as usize) {
            Some(n) => &self.run.state[n.state..n.state + n.form.form().state.len()],
            None => &[],
        }
    }

    pub fn now(&self) -> Time {
        self.run.now
    }

    /// The time of the next due event; `None` when nothing is due.
    pub fn next_due(&self) -> Option<Time> {
        self.run.agenda.peek().map(|p| p.stamp.time)
    }

    /// Times the guard stopped an instant's events.
    pub fn guard_trips(&self) -> u64 {
        self.run.guard_trips
    }

    /// Events handled since the activity began or was reset. Between two deadlines, with its
    /// inputs unchanged, a timed activity adds nothing to it.
    pub fn processed(&self) -> u64 {
        self.run.processed
    }

    /// Live timers and cancelled generations of the agenda, counted apart.
    pub fn generations(&self) -> Generations {
        self.run.agenda.generations()
    }

    /// Queues a known future input; its id, which [`Activity::cancel_queued`] takes.
    ///
    /// Refused: an instant at or before the present one (it would be applied late), a full queue,
    /// a duplicate of a queued input's instant, port and source, a port that is not an input of
    /// this activity, and a value of the wrong kind.
    pub fn queue_input(&mut self, input: QueuedInput) -> Result<u64, Refusal> {
        if input.at.time <= self.run.now {
            return Err(Refusal::Past {
                now: self.run.now,
                asked: input.at.time,
            });
        }
        if self.run.queued.len() >= MAX_QUEUED_INPUTS {
            return Err(Refusal::Full {
                what: "queued inputs of one activity",
                limit: MAX_QUEUED_INPUTS,
            });
        }
        if self.run.queued.iter().any(|q| {
            (q.at, q.port, q.source) == (input.at, input.port, input.source)
        }) {
            return Err(Refusal::Duplicate {
                what: "a queued input of that instant, port and source",
            });
        }
        let port = self
            .exposed
            .get(input.port as usize)
            .ok_or(Refusal::UnknownPort { port: input.port })?;
        if port.causality != Causality::Input {
            return Err(Refusal::Causality {
                port: port.name.clone(),
                expected: Causality::Input,
                found: port.causality,
            });
        }
        if !input.value.fits(port.ty) {
            return Err(Refusal::Expected {
                what: "a value of the port's type",
                found: port.ty,
            });
        }
        let end = self.behind[input.port as usize];
        // Always [`SOURCE_INPUT`]: that is what settles it before the edges of its microstep.
        let stamp = Stamp::new(input.at.time, input.at.micro, SOURCE_INPUT);
        let id = self.run.agenda.push(
            stamp,
            end.node,
            Job::Deliver {
                port: end.port,
                value: input.value,
            },
            None,
        );
        self.run.queued.push(input);
        self.run.queued_ids.push(id);
        Ok(id)
    }

    /// Withdraws the queued input `id` before its instant; whether it was still queued.
    pub fn cancel_queued(&mut self, id: u64) -> bool {
        let Some(i) = self.run.queued_ids.iter().position(|&q| q == id) else {
            return false;
        };
        self.run.queued.remove(i);
        self.run.queued_ids.remove(i);
        self.run.agenda.withdraw(id)
    }

    /// The known future inputs still to be delivered, in the order they were queued.
    pub fn queued(&self) -> &[QueuedInput] {
        &self.run.queued
    }

    /// One queued input was delivered: it is no longer to come.
    fn delivered_queued(&mut self, id: u64) {
        if let Some(i) = self.run.queued_ids.iter().position(|&q| q == id) {
            self.run.queued.remove(i);
            self.run.queued_ids.remove(i);
        }
    }

    /// Handles every event due up to and including `t`, within the budget.
    pub fn run_to(&mut self, t: Time) -> Advanced {
        self.process::<false>(t, false)
    }

    /// For a private proposal that will be discarded on refusal. The normal
    /// machine deliberately wraps integer arithmetic. A numerical decision
    /// cannot accept such a wrap, division by zero or a hidden non-finite
    /// intermediate, even if it is overwritten later in the same run.
    pub fn try_run_to(&mut self, t: Time) -> Result<Advanced, String> {
        let result = self.process::<true>(t, false);
        if self.guard_trips() != 0 {
            return Err("Activity exceeded its microstep or numeric limits".into());
        }
        Ok(result)
    }

    /// Handles the events of the next due instant alone (Step).
    pub fn step(&mut self) -> Advanced {
        match self.next_due() {
            Some(t) => self.process::<false>(t, true),
            None => Advanced {
                reached: self.run.now,
                work: 0,
            },
        }
    }

    /// Back to time 0 with every node as it started; the connections stay, the trace is
    /// cleared.
    pub fn reset(&mut self) {
        let mut run = Run::default();
        for node in &self.nodes {
            let f = node.form.form();
            run.state.extend(f.state.iter().map(|s| s.init));
            run.ports.extend(f.ports.iter().map(|p| Value::zero(p.ty)));
            run.generations
                .extend(std::iter::repeat_n(0, f.timers as usize));
        }
        self.run = run;
        self.trace.clear();
        for id in 0..self.nodes.len() as NodeId {
            self.schedule_start(id);
        }
    }

    /// One line of the trace strip: "1.000000000 s · µ1 · Counter: count ← 1 from Timer A".
    pub fn describe(&self, e: &Entry) -> String {
        let name = self.node_name(e.node).unwrap_or("?");
        let what = match e.what {
            What::Start => "started".to_string(),
            What::Timer { .. } => "timer fired".to_string(),
            What::Input { port, value } => {
                let port = self
                    .port_of(End { node: e.node, port })
                    .map_or("?", |p| p.name.as_str());
                let from = if e.stamp.source == SOURCE_INPUT {
                    "outside"
                } else {
                    self.nodes
                        .iter()
                        .find(|n| n.source == e.stamp.source)
                        .map_or("?", |n| n.name.as_str())
                };
                format!("{port} ← {value} from {from}")
            }
            What::Guard => "stopped: too many steps at one instant".to_string(),
        };
        format!(
            "{}.{:09} s · µ{} · {name}: {what}",
            e.stamp.time / SECOND,
            e.stamp.time % SECOND,
            e.stamp.micro
        )
    }

    fn process<const STRICT: bool>(&mut self, t: Time, one_instant: bool) -> Advanced {
        let mut work = 0u32;
        let mut instant: Option<Time> = None;
        let mut guarded: Option<Time> = None;
        let mut behind = false;
        while let Some(head) = self.run.agenda.peek().copied() {
            if head.stamp.time > t || (one_instant && instant.is_some_and(|i| i != head.stamp.time))
            {
                break;
            }
            if work >= self.budget.per_advance {
                behind = true;
                break;
            }
            self.run.agenda.pop();
            if !self.run.queued_ids.is_empty() {
                self.delivered_queued(head.id);
            }
            self.run.now = self.run.now.max(head.stamp.time);
            instant = Some(head.stamp.time);
            if head.stamp.micro > self.budget.per_instant {
                self.run.guard_trips += 1;
                if guarded != Some(head.stamp.time) {
                    guarded = Some(head.stamp.time);
                    self.trace.push(Entry {
                        id: head.id,
                        stamp: head.stamp,
                        node: head.node,
                        what: What::Guard,
                        cause: head.cause,
                    });
                }
                continue;
            }
            if self.dispatch::<STRICT>(head) {
                self.run.last = Some(head.stamp);
                work += 1;
                self.run.processed = self.run.processed.saturating_add(1);
            }
            self.purge();
        }
        self.purge();
        if !behind && !one_instant {
            self.run.now = self.run.now.max(t);
        }
        Advanced {
            reached: self.run.now,
            work,
        }
    }

    /// Drops timer entries that were armed again or cancelled from the head of the agenda, so
    /// that the head is real work.
    fn purge(&mut self) {
        while let Some(head) = self.run.agenda.peek() {
            let Job::Fire { timer, generation } = head.job else {
                break;
            };
            let g = self.nodes[head.node as usize].timers + timer as usize;
            if self.run.generations[g] == generation {
                break;
            }
            self.run.agenda.pop();
        }
    }

    /// Handles one event; false for a timer entry that went stale.
    fn dispatch<const STRICT: bool>(&mut self, p: Pending) -> bool {
        let ni = p.node as usize;
        let (form, source, sb, pb, tb) = {
            let n = &self.nodes[ni];
            (n.form.clone(), n.source, n.state, n.ports, n.timers)
        };
        let f = form.form();
        let (trigger, what) = match p.job {
            Job::Start => (Trigger::Start, What::Start),
            Job::Deliver { port, value } => {
                self.run.ports[pb + port as usize] = value;
                (Trigger::Input(port), What::Input { port, value })
            }
            Job::Fire { timer, generation } => {
                if self.run.generations[tb + timer as usize] != generation {
                    return false;
                }
                (Trigger::Timer(timer), What::Timer { timer })
            }
        };
        self.trace.push(Entry {
            id: p.id,
            stamp: p.stamp,
            node: p.node,
            what,
            cause: p.cause,
        });
        form.evaluate(
            &self.run.ports[pb..pb + f.ports.len()],
            &self.run.state[sb..sb + f.state.len()],
            &mut self.scratch,
        );
        if STRICT && !form.numeric_result_valid(&self.scratch) {
            self.run.guard_trips += 1;
            return false;
        }
        for reaction in f.reactions.iter().filter(|r| r.trigger == trigger) {
            if let Some(g) = reaction.guard
                && self.scratch[g as usize].as_bool() != Some(true)
            {
                continue;
            }
            for effect in &reaction.effects {
                match *effect {
                    Effect::Set(s, n) => self.run.state[sb + s as usize] = self.scratch[n as usize],
                    Effect::Emit { port, value, delay } => {
                        let v = self.scratch[value as usize];
                        let g = pb + port as usize;
                        self.run.ports[g] = v;
                        let fan = std::mem::take(&mut self.fanout[g]);
                        for &li in &fan {
                            let link = self.links[li as usize];
                            self.run.agenda.push(
                                p.stamp.after(delay.saturating_add(link.delay), source),
                                link.to.node,
                                Job::Deliver {
                                    port: link.to.port,
                                    value: v,
                                },
                                Some(p.id),
                            );
                        }
                        self.fanout[g] = fan;
                    }
                    Effect::Arm { timer, after } => {
                        let g = tb + timer as usize;
                        self.run.generations[g] = self.run.generations[g].wrapping_add(1);
                        self.run.agenda.push(
                            p.stamp
                                .after(duration(self.scratch[after as usize]), source),
                            p.node,
                            Job::Fire {
                                timer,
                                generation: self.run.generations[g],
                            },
                            Some(p.id),
                        );
                    }
                    Effect::Cancel(timer) => {
                        let g = tb + timer as usize;
                        let retired = self.run.generations[g];
                        self.run.generations[g] = retired.wrapping_add(1);
                        // Retired, not dropped silently: the agenda counts the cancelled
                        // generation apart from its live timers, and the entry leaves the heap
                        // when `purge` reaches it.
                        self.run.agenda.retire_timer(p.node, timer, retired);
                    }
                }
            }
        }
        true
    }

    fn topology(&self) -> &Arc<Topology> {
        self.topology.get_or_init(|| {
            Arc::new(Topology {
                nodes: self.nodes.clone(),
                links: self.links.clone(),
                exposed: self.exposed.clone(),
                behind: self.behind.clone(),
                trace_capacity: self.trace.capacity(),
                budget: self.budget,
            })
        })
    }

    fn hash(&self) -> u64 {
        let mut h = StateHasher::new();
        h.u64(self.run.now);
        match self.run.last {
            Some(s) => h.stamp(s),
            None => h.bytes(&[0xff]),
        }
        for &v in self.run.state.iter().chain(self.run.ports.iter()) {
            h.value(v);
        }
        for &g in &self.run.generations {
            h.u32(g);
        }
        h.u64(self.run.agenda.next_id());
        for p in self.run.agenda.sorted() {
            h.stamp(p.stamp);
            h.u64(p.id);
            h.u32(p.node);
            match p.job {
                Job::Start => h.bytes(&[0]),
                Job::Deliver { port, value } => {
                    h.bytes(&[1]);
                    h.u32(port as u32);
                    h.value(value);
                }
                Job::Fire { timer, generation } => {
                    h.bytes(&[2]);
                    h.u32(timer as u32);
                    h.u32(generation);
                }
            }
        }
        h.u64(self.run.guard_trips);
        h.u64(self.run.processed);
        let generations = self.run.agenda.generations();
        h.u64(generations.live);
        h.u64(generations.cancelled);
        for q in &self.run.queued {
            h.stamp(q.at);
            h.u32(u32::from(q.port));
            h.value(q.value);
            h.u32(q.source.0);
        }
        h.finish()
    }
}

/// Whether an output of type `out` may feed an input of type `inp`.
pub(crate) fn compatible(out: Ty, inp: Ty) -> Result<(), Refusal> {
    match (out, inp) {
        (Ty::Real { dim: a, .. }, Ty::Real { dim: b, .. }) if a != b => {
            Err(Refusal::UnitMismatch {
                op: "→",
                left: a,
                right: b,
            })
        }
        (Ty::Real { frame: a, .. }, Ty::Real { frame: b, .. }) if a != b => {
            Err(Refusal::FrameMismatch {
                op: "→",
                left: a,
                right: b,
            })
        }
        _ if out != inp => Err(Refusal::TypeMismatch {
            op: "→",
            left: out,
            right: inp,
        }),
        _ => Ok(()),
    }
}

/// Tarjan's strongly connected components, without recursion.
pub(crate) fn strongly_connected(adj: &[Vec<u32>]) -> Vec<Vec<u32>> {
    const UNSEEN: u32 = u32::MAX;
    let n = adj.len();
    let mut index = vec![UNSEEN; n];
    let mut low = vec![0u32; n];
    let mut on_stack = vec![false; n];
    let mut stack: Vec<u32> = Vec::new();
    let mut call: Vec<(u32, usize)> = Vec::new();
    let mut comps = Vec::new();
    let mut next = 0u32;
    for start in 0..n as u32 {
        let root = start as usize;
        if index[root] != UNSEEN {
            continue;
        }
        index[root] = next;
        low[root] = next;
        next += 1;
        stack.push(start);
        on_stack[root] = true;
        call.push((start, 0));
        while let Some(&(v, i)) = call.last() {
            let vu = v as usize;
            if i < adj[vu].len() {
                if let Some(top) = call.last_mut() {
                    top.1 += 1;
                }
                let w = adj[vu][i] as usize;
                if index[w] == UNSEEN {
                    index[w] = next;
                    low[w] = next;
                    next += 1;
                    stack.push(w as u32);
                    on_stack[w] = true;
                    call.push((w as u32, 0));
                } else if on_stack[w] {
                    low[vu] = low[vu].min(index[w]);
                }
            } else {
                call.pop();
                if let Some(&(parent, _)) = call.last() {
                    let pu = parent as usize;
                    low[pu] = low[pu].min(low[vu]);
                }
                if low[vu] == index[vu] {
                    let mut comp = Vec::new();
                    while let Some(w) = stack.pop() {
                        on_stack[w as usize] = false;
                        comp.push(w);
                        if w == v {
                            break;
                        }
                    }
                    comps.push(comp);
                }
            }
        }
    }
    comps
}

/// A cycle from `start` back to it inside `start`'s component, by breadth-first search: the
/// vertices in order, `start` repeated at the end.
pub(crate) fn cycle_through(adj: &[Vec<u32>], comp: &[u32], start: usize) -> Option<Vec<usize>> {
    let mut parent = vec![usize::MAX; adj.len()];
    let mut queue = std::collections::VecDeque::new();
    queue.push_back(start);
    parent[start] = start;
    while let Some(u) = queue.pop_front() {
        for &w in &adj[u] {
            let w = w as usize;
            if comp[w] != comp[start] {
                continue;
            }
            if w == start {
                let mut middle = Vec::new();
                let mut at = u;
                while at != start {
                    middle.push(at);
                    at = parent[at];
                }
                middle.reverse();
                let mut path = vec![start];
                path.extend(middle);
                path.push(start);
                return Some(path);
            }
            if parent[w] == usize::MAX {
                parent[w] = u;
                queue.push_back(w);
            }
        }
    }
    None
}

impl Stepping for Activity {
    fn name(&self) -> &str {
        &self.name
    }

    fn clock(&self) -> Clock {
        Clock::EVENTS
    }

    fn ports(&self) -> &[Port] {
        &self.exposed
    }

    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        let adj = self.zero_delay_graph(None);
        let mut pairs = Vec::new();
        for (i, &inp) in self.behind.iter().enumerate() {
            if self.exposed[i].causality != Causality::Input {
                continue;
            }
            let mut seen = vec![false; adj.len()];
            let mut todo = vec![self.global(inp)];
            while let Some(v) = todo.pop() {
                if std::mem::replace(&mut seen[v], true) {
                    continue;
                }
                todo.extend(adj[v].iter().map(|&w| w as usize));
            }
            for (o, &out) in self.behind.iter().enumerate() {
                if self.exposed[o].causality == Causality::Output && seen[self.global(out)] {
                    pairs.push((i as PortId, o as PortId));
                }
            }
        }
        pairs
    }

    fn now(&self) -> Time {
        self.run.now
    }

    fn next_due(&self) -> Option<Time> {
        Activity::next_due(self)
    }

    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
        let p = self
            .exposed
            .get(port as usize)
            .ok_or(StepError::NoSuchPort(port))?;
        if p.causality != Causality::Input {
            return Err(StepError::NotAnInput(port));
        }
        if !value.fits(p.ty) {
            return Err(StepError::WrongType {
                port,
                expected: p.ty,
            });
        }
        let end = self.behind[port as usize];
        let stamp = self.arrival(SOURCE_INPUT);
        self.run.agenda.push(
            stamp,
            end.node,
            Job::Deliver {
                port: end.port,
                value,
            },
            None,
        );
        Ok(())
    }

    fn output(&self, port: PortId) -> Option<Value> {
        let end = *self.behind.get(port as usize)?;
        self.value(end)
    }

    fn advance_to(&mut self, t: Time) -> Advanced {
        self.run_to(t)
    }

    fn guard_trips(&self) -> u64 {
        Activity::guard_trips(self)
    }

    fn guard_path(&self) -> Vec<Stamp> {
        let mut path = Vec::new();
        let mut next = self.trace.iter().filter(|e| e.what == What::Guard).last();
        while let Some(entry) = next {
            path.push(entry.stamp);
            // Keep diagnostic work bounded even on a very long runaway.
            if path.len() == 64 {
                break;
            }
            next = entry.cause.and_then(|id| self.trace.find(id));
        }
        path.reverse();
        path
    }

    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.run.now,
            hash: self.hash(),
            state: Box::new(Saved {
                run: self.run.clone(),
                trace: self.trace.clone(),
                topology: self.topology().clone(),
            }),
        }
    }

    fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
        let saved = snapshot
            .state
            .downcast_ref::<Saved>()
            .ok_or(StepError::ForeignSnapshot)?;
        if !Arc::ptr_eq(&saved.topology, self.topology()) && &saved.topology != self.topology() {
            return Err(StepError::ForeignSnapshot);
        }
        self.run.clone_from(&saved.run);
        self.trace.clone_from(&saved.trace);
        Ok(())
    }

    fn state_hash(&self) -> u64 {
        self.hash()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices;
    use crate::form::Quantity;

    fn bench(order: [(&str, SourceId); 2]) -> (Activity, NodeId) {
        let mut a = Activity::new("bench", 64);
        let timer = Arc::new(devices::timer(Quantity::seconds(1.0), None).expect("timer"));
        let mut timers = Vec::new();
        for (name, source) in order {
            timers.push(a.add(name, source, timer.clone()).expect("add"));
        }
        let counter = a
            .add("Counter", 3, Arc::new(devices::counter().expect("counter")))
            .expect("add");
        for t in timers {
            let from = a.end(t, "fired").expect("fired");
            let to = a.end(counter, "count").expect("count");
            a.connect(from, to, 0).expect("connect");
        }
        (a, counter)
    }

    fn lines(a: &Activity) -> Vec<String> {
        a.trace().iter().map(|e| a.describe(e)).collect()
    }

    #[test]
    fn two_timers_at_one_instant_fire_in_the_order_of_their_sources() {
        let (mut a, counter) = bench([("Timer A", 1), ("Timer B", 2)]);
        a.run_to(2 * SECOND);
        let fired: Vec<String> = lines(&a)
            .into_iter()
            .filter(|l| l.starts_with("1.000000000 s"))
            .collect();
        assert_eq!(
            fired,
            [
                "1.000000000 s · µ0 · Timer A: timer fired",
                "1.000000000 s · µ0 · Timer B: timer fired",
                "1.000000000 s · µ1 · Counter: count ← 1 from Timer A",
                "1.000000000 s · µ1 · Counter: count ← 1 from Timer B",
            ]
        );
        assert_eq!(a.state_of(counter), &[Value::Int(2)]);
        let out = a.end(counter, "value").expect("value");
        assert_eq!(a.value(out), Some(Value::Int(2)));
        // Added in the other order, the same sources: the same order.
        let (mut b, _) = bench([("Timer B", 2), ("Timer A", 1)]);
        b.run_to(2 * SECOND);
        let again: Vec<String> = lines(&b)
            .into_iter()
            .filter(|l| l.starts_with("1.000000000 s"))
            .collect();
        assert_eq!(fired, again);
    }

    #[test]
    fn a_loop_with_no_delay_is_refused_by_name_and_one_with_a_delay_is_not() {
        let (mut a, counter) = bench([("Timer A", 1), ("Timer B", 2)]);
        let from = a.end(counter, "value").expect("value");
        let to = a.end(counter, "count").expect("count");
        let refused = a.connect(from, to, 0).expect_err("a loop");
        assert_eq!(
            refused,
            Refusal::ZeroDelayLoop {
                path: vec![
                    "Counter.value".into(),
                    "Counter.count".into(),
                    "Counter.value".into()
                ]
            }
        );
        assert_eq!(
            refused.to_string(),
            "A zero-delay loop: Counter.value → Counter.count → Counter.value"
        );
        assert_eq!(a.links().len(), 2, "nothing was connected");
        a.connect(from, to, SECOND)
            .expect("a delay breaks the loop");
    }

    #[test]
    fn a_connection_checks_causality_and_units() {
        let (mut a, counter) = bench([("Timer A", 1), ("Timer B", 2)]);
        let count = a.end(counter, "count").expect("count");
        let value = a.end(counter, "value").expect("value");
        assert!(matches!(
            a.connect(count, value, 0),
            Err(Refusal::Causality { .. })
        ));
        assert_eq!(
            a.add("Again", 3, Arc::new(devices::counter().expect("counter"))),
            Err(Refusal::Source(3))
        );
    }

    #[test]
    fn step_reset_and_a_snapshot_restore_the_same_state() {
        let (mut a, counter) = bench([("Timer A", 1), ("Timer B", 2)]);
        a.step();
        assert_eq!(a.now(), 0, "the start reactions at time 0");
        assert_eq!(a.next_due(), Some(SECOND));
        let snap = a.get_state();
        a.run_to(2 * SECOND);
        let after = a.state_hash();
        a.set_state(&snap).expect("restore");
        assert_eq!(a.state_hash(), snap.hash);
        a.run_to(2 * SECOND);
        assert_eq!(a.state_hash(), after);
        a.reset();
        assert_eq!(a.state_of(counter), &[Value::Int(0)]);
        a.run_to(2 * SECOND);
        assert_eq!(a.state_hash(), after);
    }

    #[test]
    fn the_guard_stops_a_timer_that_re_arms_with_no_delay() {
        use crate::form::{Form, check};
        let mut f = Form::new("Spinner");
        let t = f.timer();
        let zero = f.push(Quantity::seconds(0.0).op());
        f.react(
            Trigger::Start,
            None,
            vec![Effect::Arm {
                timer: t,
                after: zero,
            }],
        );
        f.react(
            Trigger::Timer(t),
            None,
            vec![Effect::Arm {
                timer: t,
                after: zero,
            }],
        );
        let mut a = Activity::new("spin", 8);
        a.set_budget(Budget {
            per_instant: 50,
            per_advance: 10_000,
        });
        a.add("Spinner", 1, Arc::new(check(f).expect("checked")))
            .expect("add");
        let done = a.run_to(SECOND);
        assert_eq!(done.reached, SECOND);
        assert!(a.guard_trips() >= 1);
        assert_eq!(a.next_due(), None, "the guard dropped the loop");
        assert!(a.trace().iter().any(|e| e.what == What::Guard));
    }
}
