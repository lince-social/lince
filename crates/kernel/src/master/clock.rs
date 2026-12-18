//! The one clock authority of a coupled experiment (Ailuros 17, "Keep one clock authority,
//! journal the input sequence and invalidate checkpoints on changed model or assembly hashes").
//!
//! An [`Authority`] owns the one [`Master`] of a run. Every domain of the run — a circuit bench,
//! an activity, a Dynamics world, a mixed-signal bus, later an external worker — is added to it
//! and advanced by it alone; no domain keeps a clock of its own.
//!
//! - **Inputs are scheduled, never poked.** A control, a recorded input or an ideal load gives
//!   its value to [`Authority::schedule`] at an instant on the run's clock, from a named source
//!   ([`Authority::source`]). The authority stamps it with the nanosecond, a microstep and the
//!   source ([`Stamp`]) and delivers it at exactly that instant, even between two due times of
//!   every domain: the short pulse whose two edges fall between mechanical updates is delivered
//!   edge by edge. Two inputs to one port at one nanosecond take successive microsteps, so the
//!   second never hides the first; inputs at one stamp settle together, as one batch of the
//!   master's checked path.
//! - **The input sequence is journalled.** Each delivered input is one [`Accepted`] entry: the
//!   accepted time, microstep, source, occurrence (what the input belongs to, in words) and value,
//!   in the order delivered. The journal is the run's input record: it replays.
//! - **A checkpoint names what it was taken on.** [`Authority::checkpoint`] records the master's
//!   synchronized fork point with the model digest of every domain and the assembly digest of the
//!   run. [`Authority::restore`] refuses a checkpoint whose model or assembly digest differs from
//!   the run's ([`ClockError::Stale`]): a changed model or a changed assembly invalidates it, and
//!   a fresh run from the recipe is the way on. A restore that is admitted puts the inputs the
//!   journal delivered after the checkpoint back in the schedule, with their stamps, so the run
//!   from there replays the same input sequence.
//! - **Refusals come before anything moves.** An instant already passed, an unknown domain or
//!   port, a port that is not an input, an input a wire already writes, a value of the wrong
//!   kind or not finite: each is refused
//!   when scheduled. A settle that fails (a stalled domain, rounds that do not converge, a guard)
//!   leaves the master at its last complete communication point and names the stamp it failed at.

use std::collections::BTreeMap;

use lince_wire::stepping::{
    Causality, PortId, SOURCE_INPUT, SourceId, Stamp, StepError, Stepping, Time, Value,
};

use super::{Checkpoint, DomainId, Input, Master, SettleError};
use crate::refusal::Refusal;

/// An input waiting for its instant.
#[derive(Clone, Debug, PartialEq)]
pub struct Scheduled {
    pub domain: DomainId,
    pub port: PortId,
    pub value: Value,
    /// What the input belongs to, in words: a control's occurrence, a recording, an ideal load.
    pub occurrence: String,
}

/// One delivered input, as the journal holds it.
#[derive(Clone, Debug, PartialEq)]
pub struct Accepted {
    /// The accepted time, microstep and source.
    pub stamp: Stamp,
    /// The source's name, as [`Authority::source`] registered it.
    pub source: String,
    pub domain: DomainId,
    pub port: PortId,
    pub value: Value,
    pub occurrence: String,
}

impl Accepted {
    /// One line: `0.000000100 s · µ0 · source 1 · pulse → domain 1 port 0 = true`.
    pub fn line(&self) -> String {
        format!(
            "{} · {} · {} → domain {} port {} = {}",
            self.stamp, self.source, self.occurrence, self.domain, self.port, self.value
        )
    }
}

/// What one advance of the authority did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reached {
    /// The run's clock now.
    pub now: Time,
    /// The stamps of the inputs delivered on the way, in order.
    pub delivered: Vec<Stamp>,
    /// The work every domain reported.
    pub work: u32,
}

/// Why the authority refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClockError {
    /// The instant has already passed on the run's clock.
    Past { now: Time, asked: Time },
    /// No domain of that number.
    UnknownDomain(DomainId),
    /// The port is not an input of the domain, does not exist, or does not take the value.
    Port { domain: DomainId, error: StepError },
    /// A wire already writes that input: one writer per input.
    Wired { domain: DomainId, port: PortId },
    /// A connection the master refused.
    Connect(Refusal),
    /// The settle at `at` failed; the master stands at its last complete communication point.
    Settle { at: Stamp, error: SettleError },
    /// A checkpoint taken on another model or assembly.
    Stale {
        what: &'static str,
        expected: String,
        found: String,
    },
}

impl std::fmt::Display for ClockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClockError::Past { now, asked } => write!(
                f,
                "{asked} ns has already passed: the run's clock stands at {now} ns."
            ),
            ClockError::UnknownDomain(d) => write!(f, "The run has no domain {d}."),
            ClockError::Port { domain, error } => write!(f, "Domain {domain}: {error}"),
            ClockError::Wired { domain, port } => write!(
                f,
                "Domain {domain} port {port} is written by a wire; an input has one writer."
            ),
            ClockError::Connect(refusal) => write!(f, "{refusal}"),
            ClockError::Settle { at, error } => write!(f, "At {at}: {}", settle_reason(error)),
            ClockError::Stale {
                what,
                expected,
                found,
            } => write!(
                f,
                "The checkpoint was taken on {what} {found}; the run is now {what} {expected}. \
                 Run the recipe afresh."
            ),
        }
    }
}

impl std::error::Error for ClockError {}

/// A failed settle, in words.
pub fn settle_reason(error: &SettleError) -> String {
    match error {
        SettleError::Past => "the instant has already passed".to_string(),
        SettleError::TooManyInputs => "too many inputs at one instant".to_string(),
        SettleError::DuplicateWriter(d, p) => {
            format!("domain {d} port {p} has more than one writer")
        }
        SettleError::Delivery(d, e) => format!("domain {d} refused an input: {e}"),
        SettleError::Stalled { domain, at } => {
            format!("domain {domain} made no progress at {at} ns")
        }
        SettleError::Rounds { at, last } => match last {
            Some(w) => format!(
                "the exchange did not converge at {at} ns; the last value crossed domain {} \
                 port {} → domain {} port {}",
                w.from.0, w.from.1, w.to.0, w.to.1
            ),
            None => format!("the exchange did not converge at {at} ns"),
        },
        SettleError::Guard { domain, at, .. } => {
            format!("domain {domain} tripped its guard at {at} ns")
        }
        SettleError::MissingOutput(d, p) => format!("domain {d} port {p} gave no value"),
        SettleError::Incompatible => "the checkpoint belongs to another run".to_string(),
        SettleError::Restore(d) => format!("domain {d} could not take its saved state back"),
    }
}

/// A checkpoint of the whole run: the master's fork point, the schedule, the journal's length and
/// the digests it was taken on.
#[derive(Debug)]
pub struct ClockCheckpoint {
    master: Checkpoint,
    pending: BTreeMap<(Stamp, u64), Scheduled>,
    journal: usize,
    model: String,
    assembly: String,
}

impl ClockCheckpoint {
    /// The instant it holds.
    pub fn now(&self) -> Time {
        self.master.now()
    }

    /// The model digest it was taken on.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// The assembly digest it was taken on.
    pub fn assembly(&self) -> &str {
        &self.assembly
    }
}

/// The one clock authority: the master of a run, its schedule of inputs and their journal.
pub struct Authority {
    master: Master,
    /// The model digest of each domain, by [`DomainId`].
    models: Vec<String>,
    assembly: String,
    /// Source names by id; id `n` is `sources[n - 1]`. [`SOURCE_INPUT`] is never handed out.
    sources: Vec<String>,
    /// Inputs waiting for their stamp; the second key is the order they were scheduled in.
    pending: BTreeMap<(Stamp, u64), Scheduled>,
    journal: Vec<(u64, Accepted)>,
    next: u64,
}

impl std::fmt::Debug for Authority {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Authority")
            .field("master", &self.master)
            .field("pending", &self.pending.len())
            .field("journal", &self.journal.len())
            .finish_non_exhaustive()
    }
}

impl Authority {
    /// A run of the assembly whose digest is `assembly`, its clock at 0.
    pub fn new(assembly: &str) -> Authority {
        Authority {
            master: Master::new(),
            models: Vec::new(),
            assembly: assembly.to_string(),
            sources: Vec::new(),
            pending: BTreeMap::new(),
            journal: Vec::new(),
            next: 0,
        }
    }

    /// Adds a domain running the model whose digest is `model`. Its clock starts where the run
    /// stands. Adding one changes the run's model digest.
    pub fn add(&mut self, domain: Box<dyn Stepping + Send>, model: &str) -> DomainId {
        let id = self.master.add(domain);
        self.models.push(model.to_string());
        id
    }

    /// Wires an output to an input, through the master's own check (causality, types, loops with
    /// no delay).
    pub fn connect(
        &mut self,
        from: (DomainId, PortId),
        to: (DomainId, PortId),
    ) -> Result<(), ClockError> {
        self.master.connect(from, to).map_err(ClockError::Connect)
    }

    /// The source called `name`: the same id every time it is asked for, in the order first
    /// asked, so equal runs order their simultaneous inputs the same way.
    pub fn source(&mut self, name: &str) -> SourceId {
        let index = match self.sources.iter().position(|s| s == name) {
            Some(i) => i,
            None => {
                self.sources.push(name.to_string());
                self.sources.len() - 1
            }
        };
        SourceId::try_from(index + 1).unwrap_or(SourceId::MAX)
    }

    fn source_name(&self, id: SourceId) -> String {
        if id == SOURCE_INPUT {
            return "outside".to_string();
        }
        self.sources
            .get(id as usize - 1)
            .cloned()
            .unwrap_or_else(|| format!("source {id}"))
    }

    /// The run's clock.
    pub fn now(&self) -> Time {
        self.master.now()
    }

    /// The master, for reading outputs, states and wake counts.
    pub fn master(&self) -> &Master {
        &self.master
    }

    /// The delivered inputs, in the order delivered.
    pub fn journal(&self) -> impl Iterator<Item = &Accepted> {
        self.journal.iter().map(|(_, a)| a)
    }

    /// The inputs still waiting, in the order they will be delivered.
    pub fn pending(&self) -> impl Iterator<Item = (Stamp, &Scheduled)> {
        self.pending.iter().map(|((stamp, _), s)| (*stamp, s))
    }

    /// The digest of every domain's model, in the order they were added.
    pub fn model(&self) -> String {
        let mut h = blake3::Hasher::new();
        for model in &self.models {
            h.update(model.as_bytes());
            h.update(&[0]);
        }
        h.finalize().to_hex().to_string()
    }

    /// The assembly digest of the run.
    pub fn assembly(&self) -> &str {
        &self.assembly
    }

    /// The domain now runs the model whose digest is `model`: a checkpoint taken before is no
    /// longer admitted.
    pub fn changed_model(&mut self, domain: DomainId, model: &str) -> Result<(), ClockError> {
        let slot = self
            .models
            .get_mut(domain as usize)
            .ok_or(ClockError::UnknownDomain(domain))?;
        *slot = model.to_string();
        Ok(())
    }

    /// The run is now of the assembly whose digest is `assembly`: a checkpoint taken before is no
    /// longer admitted.
    pub fn changed_assembly(&mut self, assembly: &str) {
        self.assembly = assembly.to_string();
    }

    /// Schedules `value` for input `port` of `domain` at `at` on the run's clock, from `source`.
    /// Returns the stamp it will be delivered with. Refused before anything is queued: an instant
    /// already passed, an unknown domain or port, an output or parameter, a value of the wrong
    /// kind or a real that is not finite.
    pub fn schedule(
        &mut self,
        at: Time,
        source: SourceId,
        domain: DomainId,
        port: PortId,
        value: Value,
        occurrence: &str,
    ) -> Result<Stamp, ClockError> {
        let now = self.master.now();
        if at < now {
            return Err(ClockError::Past { now, asked: at });
        }
        let d = self
            .master
            .domain(domain)
            .ok_or(ClockError::UnknownDomain(domain))?;
        let endpoint = d.ports().get(port as usize).ok_or(ClockError::Port {
            domain,
            error: StepError::NoSuchPort(port),
        })?;
        if endpoint.causality != Causality::Input {
            return Err(ClockError::Port {
                domain,
                error: StepError::NotAnInput(port),
            });
        }
        if !value.fits(endpoint.ty) || value.as_real().is_some_and(|v| !v.is_finite()) {
            return Err(ClockError::Port {
                domain,
                error: StepError::WrongType {
                    port,
                    expected: endpoint.ty,
                },
            });
        }
        if self.master.wires.iter().any(|w| w.to == (domain, port)) {
            return Err(ClockError::Wired { domain, port });
        }
        // One port, one nanosecond: each further input takes the next microstep, so a pulse of
        // no width still delivers both of its edges, in the order they were scheduled.
        let same = |d: DomainId, p: PortId, t: Time| d == domain && p == port && t == at;
        let earlier = self
            .pending
            .iter()
            .filter(|((stamp, _), s)| same(s.domain, s.port, stamp.time))
            .map(|((stamp, _), _)| stamp.micro + 1)
            .chain(
                self.journal
                    .iter()
                    .filter(|(_, a)| same(a.domain, a.port, a.stamp.time))
                    .map(|(_, a)| a.stamp.micro + 1),
            )
            .max()
            .unwrap_or(0);
        let stamp = Stamp::new(at, earlier, source);
        self.pending.insert(
            (stamp, self.next),
            Scheduled {
                domain,
                port,
                value,
                occurrence: occurrence.to_string(),
            },
        );
        self.next += 1;
        Ok(stamp)
    }

    /// Schedules the input at the run's clock and delivers it: what a control accepted now does.
    pub fn apply(
        &mut self,
        source: SourceId,
        domain: DomainId,
        port: PortId,
        value: Value,
        occurrence: &str,
    ) -> Result<Accepted, ClockError> {
        let now = self.master.now();
        let stamp = self.schedule(now, source, domain, port, value, occurrence)?;
        self.advance_to(now)?;
        self.journal
            .iter()
            .rev()
            .map(|(_, a)| a)
            .find(|a| a.stamp == stamp && a.domain == domain && a.port == port)
            .cloned()
            .ok_or(ClockError::Settle {
                at: stamp,
                error: SettleError::Delivery(domain, StepError::NotAnInput(port)),
            })
    }

    /// Runs every communication point and every scheduled input up to and including `t`, in the
    /// order of their stamps, then stands at `t`. An input's instant is a communication point of
    /// its own: the domains reach it, the inputs of that stamp settle together, and the wires
    /// carry what they changed.
    pub fn advance_to(&mut self, t: Time) -> Result<Reached, ClockError> {
        let now = self.master.now();
        if t < now {
            return Err(ClockError::Past { now, asked: t });
        }
        let mut reached = Reached::default();
        loop {
            let Some(&(stamp, _)) = self
                .pending
                .keys()
                .next()
                .filter(|(stamp, _)| stamp.time <= t)
            else {
                break;
            };
            let to_point = self
                .master
                .try_advance_to(stamp.time)
                .map_err(|error| ClockError::Settle {
                    at: Stamp::new(stamp.time, 0, SOURCE_INPUT),
                    error,
                })?;
            reached.work = reached.work.saturating_add(to_point.work);
            // Every input of this nanosecond and microstep, whatever its source, settles in one
            // batch: they are simultaneous, and the stamps' order is the journal's.
            let keys: Vec<(Stamp, u64)> = self
                .pending
                .keys()
                .take_while(|(s, _)| s.time == stamp.time && s.micro == stamp.micro)
                .copied()
                .collect();
            let inputs: Vec<Input> = keys
                .iter()
                .map(|key| {
                    let s = &self.pending[key];
                    Input {
                        domain: s.domain,
                        port: s.port,
                        value: s.value,
                    }
                })
                .collect();
            // A refused stamp is dropped from the schedule: the master is back at its last
            // complete point, and the same inputs would only be refused again.
            let settled = match self.master.batch(&inputs) {
                Ok(settled) => settled,
                Err(error) => {
                    for key in &keys {
                        self.pending.remove(key);
                    }
                    return Err(ClockError::Settle { at: stamp, error });
                }
            };
            reached.work = reached.work.saturating_add(settled.work);
            for key in keys {
                let Some(s) = self.pending.remove(&key) else {
                    continue;
                };
                let accepted = Accepted {
                    stamp: key.0,
                    source: self.source_name(key.0.source),
                    domain: s.domain,
                    port: s.port,
                    value: s.value,
                    occurrence: s.occurrence,
                };
                reached.delivered.push(key.0);
                self.journal.push((key.1, accepted));
            }
        }
        let rest = self
            .master
            .try_advance_to(t)
            .map_err(|error| ClockError::Settle {
                at: Stamp::new(t, 0, SOURCE_INPUT),
                error,
            })?;
        reached.work = reached.work.saturating_add(rest.work);
        reached.now = self.master.now();
        Ok(reached)
    }

    /// The run now: the master's fork point, the schedule and the digests it is taken on.
    pub fn checkpoint(&self) -> ClockCheckpoint {
        ClockCheckpoint {
            master: self.master.checkpoint(),
            pending: self.pending.clone(),
            journal: self.journal.len(),
            model: self.model(),
            assembly: self.assembly.clone(),
        }
    }

    /// Back to `checkpoint`, refused when the run's model or assembly digest is not the one it
    /// was taken on. The inputs the journal delivered after it, and those scheduled since, wait
    /// again with their stamps: advancing replays the same input sequence.
    pub fn restore(&mut self, checkpoint: &ClockCheckpoint) -> Result<(), ClockError> {
        let model = self.model();
        if checkpoint.model != model {
            return Err(ClockError::Stale {
                what: "model",
                expected: model,
                found: checkpoint.model.clone(),
            });
        }
        if checkpoint.assembly != self.assembly {
            return Err(ClockError::Stale {
                what: "assembly",
                expected: self.assembly.clone(),
                found: checkpoint.assembly.clone(),
            });
        }
        let at = Stamp::new(checkpoint.now(), 0, SOURCE_INPUT);
        self.master
            .rewind(&checkpoint.master)
            .map_err(|error| ClockError::Settle { at, error })?;
        let replay = self.journal.split_off(checkpoint.journal.min(self.journal.len()));
        for (order, accepted) in replay {
            self.pending.insert(
                (accepted.stamp, order),
                Scheduled {
                    domain: accepted.domain,
                    port: accepted.port,
                    value: accepted.value,
                    occurrence: accepted.occurrence,
                },
            );
        }
        for (key, scheduled) in &checkpoint.pending {
            self.pending.insert(*key, scheduled.clone());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::Activity;
    use crate::devices;
    use crate::form::Quantity;
    use std::sync::Arc;

    /// A Counter whose `count` input is exposed as port 0 and its `value` output as port 1.
    fn counter() -> Activity {
        let mut a = Activity::new("edges", 64);
        let node = a
            .add("counter", 1, Arc::new(devices::counter().expect("counter")))
            .expect("add the counter");
        let count = a.end(node, "count").expect("count");
        let value = a.end(node, "value").expect("value");
        a.expose(count, "count").expect("expose count");
        a.expose(value, "value").expect("expose value");
        a
    }

    /// A Timer that fires at 200 ns and every 200 ns after: the mechanical update.
    fn mechanics() -> Activity {
        let mut a = Activity::new("mechanics", 64);
        let every = Quantity::seconds(200e-9);
        let node = a
            .add(
                "update",
                1,
                Arc::new(devices::timer(every, Some(every)).expect("timer")),
            )
            .expect("add the timer");
        let fired = a.end(node, "fired").expect("fired");
        a.expose(fired, "fired").expect("expose fired");
        a
    }

    fn counted(run: &Authority, domain: DomainId) -> Option<Value> {
        run.master().domain(domain).and_then(|d| d.output(1))
    }

    #[test]
    fn both_edges_of_a_short_pulse_between_mechanical_updates_are_journalled_and_replayed() {
        let mut run = Authority::new("assembly-1");
        let edges = run.add(Box::new(counter()), "counter-1");
        let mechanics = run.add(Box::new(mechanics()), "timer-1");
        let pulse = run.source("pulse");
        run.advance_to(75).expect("to 75 ns");
        let before = run.checkpoint();
        // Both edges fall between the mechanical updates at 0 and 200 ns.
        let rise = run
            .schedule(100, pulse, edges, 0, Value::Int(1), "rise")
            .expect("rise");
        let fall = run
            .schedule(150, pulse, edges, 0, Value::Int(0), "fall")
            .expect("fall");
        assert_eq!(rise, Stamp::new(100, 0, 1));
        assert_eq!(fall, Stamp::new(150, 0, 1));
        let reached = run.advance_to(1_000).expect("to 1 µs");
        assert_eq!(reached.now, 1_000);
        assert_eq!(reached.delivered, vec![rise, fall]);
        // Counted by hand: two edges; the timer fires at 200, 400, 600, 800 and 1000 ns.
        assert_eq!(counted(&run, edges), Some(Value::Int(2)));
        assert_eq!(
            run.master().domain(mechanics).and_then(|d| d.output(0)),
            Some(Value::Int(5))
        );
        let first: Vec<Accepted> = run.journal().cloned().collect();
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].source, "pulse");
        assert_eq!(first[0].occurrence, "rise");
        let hashes = run.master().state_hashes();

        // Restore: the journal's inputs wait again with their stamps, and the replay delivers
        // the same sequence to the same states.
        run.restore(&before).expect("restore");
        assert_eq!(run.now(), 75);
        assert_eq!(run.journal().count(), 0);
        assert_eq!(run.pending().count(), 2);
        let again = run.advance_to(1_000).expect("replay");
        assert_eq!(again.delivered, vec![rise, fall]);
        assert_eq!(run.journal().cloned().collect::<Vec<_>>(), first);
        assert_eq!(run.master().state_hashes(), hashes);
    }

    #[test]
    fn a_changed_model_or_assembly_invalidates_the_checkpoint() {
        let mut run = Authority::new("assembly-1");
        let edges = run.add(Box::new(counter()), "counter-1");
        let checkpoint = run.checkpoint();
        run.changed_model(edges, "counter-2").expect("model");
        assert!(matches!(
            run.restore(&checkpoint),
            Err(ClockError::Stale { what: "model", .. })
        ));
        run.changed_model(edges, "counter-1").expect("model back");
        run.changed_assembly("assembly-2");
        assert!(matches!(
            run.restore(&checkpoint),
            Err(ClockError::Stale {
                what: "assembly",
                ..
            })
        ));
        run.changed_assembly("assembly-1");
        run.restore(&checkpoint).expect("the same model and assembly");
    }

    #[test]
    fn inputs_are_refused_before_anything_is_queued() {
        let mut run = Authority::new("a");
        let edges = run.add(Box::new(counter()), "c");
        let src = run.source("control");
        assert_eq!(run.source("control"), src, "one id per source name");
        run.advance_to(500).expect("to 500 ns");
        assert_eq!(
            run.schedule(400, src, edges, 0, Value::Int(1), "late"),
            Err(ClockError::Past {
                now: 500,
                asked: 400
            })
        );
        assert!(matches!(
            run.schedule(600, src, edges, 1, Value::Int(1), "output"),
            Err(ClockError::Port {
                error: StepError::NotAnInput(1),
                ..
            })
        ));
        assert!(matches!(
            run.schedule(600, src, edges, 0, Value::Bool(true), "kind"),
            Err(ClockError::Port {
                error: StepError::WrongType { .. },
                ..
            })
        ));
        assert_eq!(
            run.schedule(600, src, 9, 0, Value::Int(1), "nowhere"),
            Err(ClockError::UnknownDomain(9))
        );
        assert_eq!(run.pending().count(), 0);

        // Two inputs to one port at one nanosecond take successive microsteps; both count.
        let a = run
            .schedule(600, src, edges, 0, Value::Int(1), "on")
            .expect("on");
        let b = run
            .schedule(600, src, edges, 0, Value::Int(0), "off")
            .expect("off");
        assert_eq!((a.micro, b.micro), (0, 1));
        run.advance_to(600).expect("to 600 ns");
        assert_eq!(counted(&run, edges), Some(Value::Int(2)));
        // A control accepted now is journalled with the clock's time and the next microstep.
        let now = run
            .apply(src, edges, 0, Value::Int(1), "knob")
            .expect("apply");
        assert_eq!(now.stamp, Stamp::new(600, 2, src));
        assert_eq!(counted(&run, edges), Some(Value::Int(3)));
    }
}
