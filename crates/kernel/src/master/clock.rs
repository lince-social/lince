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
//!
//! # What a run reports (Ailuros 17, "Order events by nanoseconds, microstep and source")
//!
//! - **Point by point.** The authority advances to the earliest of the next scheduled input and
//!   the next deadline any domain declared ([`Master::next_due`]), one communication point at a
//!   time. A domain's own deadline at a nanosecond runs before the inputs stamped at it; inputs
//!   of one nanosecond go by microstep, then by source.
//! - **Watched outputs.** [`Authority::watch`] names an output; after every point and every
//!   batch of inputs each watched output that changed is recorded with the stamp that changed it
//!   ([`Sample`]). A restore drops what was recorded after the checkpoint, so a replay records it
//!   again. [`first_divergence`] compares two recordings and names the first signal, and the
//!   stamp, where they disagree beyond a tolerance.
//! - **Overruns.** A domain that spent its own budget at a point before the point was complete
//!   is reported ([`Incident::Behind`]); one still behind when the rounds run out fails the point
//!   ([`SettleError::Behind`]), named as an overrun and not as a failure to converge. A run held
//!   to real time ([`Authority::real_time`]) reports where its clock fell behind the wall clock
//!   ([`Incident::Late`]).
//! - **Failed convergence.** Every failed settle is kept with its stamp and reason
//!   ([`Incident::Unsettled`], [`settle_reason`]) beside the error that stopped the advance.
//! - **Device cycles and time.** [`Authority::device_time`] maps a domain's cycles to the run's
//!   clock through its declared timebase ([`Clock::time_of`], [`Clock::ticks_at`]).
//! - **Timing evidence.** [`Authority::timing`] says where a comparison of two event times has
//!   no evidence: a domain driven by events alone declares no timebase, and a timebase whose step
//!   is no finer than the difference cannot tell the two instants apart.

use std::collections::BTreeMap;

use lince_wire::stepping::{
    Causality, Clock, PortId, SOURCE_INPUT, SourceId, Stamp, StepError, Stepping, Time, Value,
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
    fn scheduled(&self) -> Scheduled {
        Scheduled {
            domain: self.domain,
            port: self.port,
            value: self.value,
            occurrence: self.occurrence.clone(),
        }
    }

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

/// One recorded change of a watched output.
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    /// The stamp of the communication point or input batch that changed it.
    pub stamp: Stamp,
    /// The watched output's name, as [`Authority::watch`] was given it.
    pub signal: String,
    pub value: Value,
}

/// Where two recordings of watched outputs first disagree.
#[derive(Clone, Debug, PartialEq)]
pub struct Divergence {
    pub stamp: Stamp,
    pub signal: String,
    /// The signal's value there in the first and in the second recording; `None` where that
    /// recording has no value of it yet.
    pub a: Option<Value>,
    pub b: Option<Value>,
}

impl Divergence {
    /// One line: `load.value first differs at 0.000000150 s · µ0 · source 1: 2 against 1`.
    pub fn line(&self) -> String {
        let shown = |v: Option<Value>| v.map_or_else(|| "nothing".to_string(), |v| v.to_string());
        format!(
            "{} first differs at {}: {} against {}",
            self.signal,
            self.stamp,
            shown(self.a),
            shown(self.b)
        )
    }
}

/// The first signal at which recording `b` departs from recording `a`. Both are read as levels
/// that hold from one recorded change to the next; at each stamp, in stamp order, every signal
/// that changed there in either recording is compared. Reals agree within `tolerance` (absolute,
/// in the signal's SI unit); truth values and whole numbers agree only when equal; a value
/// against no value, or values of two kinds, disagree. `None`: the two agree throughout.
pub fn first_divergence(a: &[Sample], b: &[Sample], tolerance: f64) -> Option<Divergence> {
    // In stamp order; a stable sort keeps the recorded order within one stamp.
    fn order(side: &[Sample]) -> Vec<usize> {
        let mut index: Vec<usize> = (0..side.len()).collect();
        index.sort_by_key(|&i| side[i].stamp);
        index
    }
    let (in_a, in_b) = (order(a), order(b));
    let (mut next_a, mut next_b) = (0usize, 0usize);
    let mut now_a: BTreeMap<&str, Value> = BTreeMap::new();
    let mut now_b: BTreeMap<&str, Value> = BTreeMap::new();
    loop {
        let stamp = match (in_a.get(next_a), in_b.get(next_b)) {
            (None, None) => return None,
            (Some(&x), None) => a[x].stamp,
            (None, Some(&y)) => b[y].stamp,
            (Some(&x), Some(&y)) => a[x].stamp.min(b[y].stamp),
        };
        let mut touched: Vec<&str> = Vec::new();
        while let Some(&x) = in_a.get(next_a).filter(|&&x| a[x].stamp == stamp) {
            now_a.insert(a[x].signal.as_str(), a[x].value);
            if !touched.contains(&a[x].signal.as_str()) {
                touched.push(a[x].signal.as_str());
            }
            next_a += 1;
        }
        while let Some(&y) = in_b.get(next_b).filter(|&&y| b[y].stamp == stamp) {
            now_b.insert(b[y].signal.as_str(), b[y].value);
            if !touched.contains(&b[y].signal.as_str()) {
                touched.push(b[y].signal.as_str());
            }
            next_b += 1;
        }
        for signal in touched {
            let (va, vb) = (now_a.get(signal).copied(), now_b.get(signal).copied());
            if differs(va, vb, tolerance) {
                return Some(Divergence {
                    stamp,
                    signal: signal.to_string(),
                    a: va,
                    b: vb,
                });
            }
        }
    }
}

fn differs(a: Option<Value>, b: Option<Value>, tolerance: f64) -> bool {
    match (a, b) {
        (Some(Value::Real(x)), Some(Value::Real(y))) => {
            let within = (x - y).abs() <= tolerance.abs();
            !within
        }
        (Some(x), Some(y)) => x != y,
        (None, None) => false,
        _ => true,
    }
}

/// Something a run reports beside its values: an overrun or a failed settle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Incident {
    /// The domain spent its own budget at the communication point `at` before the point was
    /// complete, and needed another round there.
    Behind {
        domain: DomainId,
        name: String,
        at: Time,
    },
    /// A run held to real time fell behind the wall clock: from `from` to `to` on the run's
    /// clock the wall clock was ahead of it, by at most `lag_ns`.
    Late { from: Time, to: Time, lag_ns: u64 },
    /// The domain stopped at `at` with an event of its own, before the point asked for; the peers
    /// went back, the run agreed on `at` and processed the event there once.
    Early {
        domain: DomainId,
        name: String,
        at: Time,
    },
    /// The settle at `at` failed: the exchange did not converge, a domain stalled or overran its
    /// budget, a guard tripped. The run stands at its last complete communication point.
    Unsettled { at: Stamp, error: SettleError },
}

impl Incident {
    /// Whether it is an overrun — of a domain's budget or of real time — rather than a model
    /// that failed to settle.
    pub fn is_overrun(&self) -> bool {
        matches!(
            self,
            Incident::Behind { .. }
                | Incident::Late { .. }
                | Incident::Unsettled {
                    error: SettleError::Behind { .. },
                    ..
                }
        )
    }

    /// One line, for the run's report.
    pub fn line(&self) -> String {
        match self {
            Incident::Behind { domain, name, at } => format!(
                "Overrun: {name} (domain {domain}) spent its budget at {at} ns before the point \
                 was complete and needed another round."
            ),
            Incident::Early { domain, name, at } => format!(
                "Early return: {name} (domain {domain}) stopped at {at} ns with an event; the \
                 run agreed on that boundary and processed the event once."
            ),
            Incident::Late { from, to, lag_ns } => format!(
                "Overrun: from {from} ns to {to} ns of the run the wall clock was ahead, by up \
                 to {lag_ns} ns."
            ),
            Incident::Unsettled { at, error } => {
                format!("Not settled at {at}: {}.", settle_reason(error))
            }
        }
    }
}

/// How a domain's cycles map to the run's clock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceTime {
    pub domain: DomainId,
    pub name: String,
    /// The timebase the domain declares; a period of 0 is a domain driven by events alone.
    pub clock: Clock,
    /// The run's time minus the domain's own time: where its cycle 0 stands on the run's clock.
    pub offset: Time,
    /// The cycles the domain has completed by its own time now.
    pub cycles: u64,
}

impl DeviceTime {
    /// The run's time of cycle `cycle`; `None` for a domain driven by events alone.
    pub fn time_of(&self, cycle: u64) -> Option<Time> {
        (self.clock.period > 0).then(|| self.offset.saturating_add(self.clock.time_of(cycle)))
    }

    /// The cycles completed by the run's time `t`; `None` for a domain driven by events alone.
    pub fn cycle_at(&self, t: Time) -> Option<u64> {
        (self.clock.period > 0).then(|| self.clock.ticks_at(t.saturating_sub(self.offset)))
    }

    /// One line: `sampler: one cycle every 25 ns; cycle n is at 0 ns + n × 25 ns on the run's
    /// clock; 40 cycles so far`.
    pub fn line(&self) -> String {
        if self.clock.period == 0 {
            format!(
                "{}: driven by events alone; it has no cycles, and its times are the stamps of \
                 its events",
                self.name
            )
        } else {
            format!(
                "{}: one cycle every {} ns; cycle n is at {} ns + n × {} ns on the run's clock; \
                 {} cycles so far",
                self.name, self.clock.period, self.offset, self.clock.period, self.cycles
            )
        }
    }
}

/// Why a timing comparison has no evidence from one domain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lacking {
    /// The domain is driven by events alone: it declares no timebase, so its event times say
    /// nothing of the device's own timing.
    NoTimebase { domain: DomainId, name: String },
    /// The domain steps every `period` ns, no finer than the difference compared: both instants
    /// can fall within one step.
    Coarse {
        domain: DomainId,
        name: String,
        period: Time,
    },
}

/// Whether the domains of a timing comparison can support a difference of `difference` ns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Timing {
    pub difference: Time,
    /// The coarsest step among the domains with a timebase; 0 when none has one.
    pub resolution: Time,
    /// Each domain that gives the comparison no evidence, and why. Empty: it has evidence.
    pub lacking: Vec<Lacking>,
}

impl Timing {
    /// The comparison has evidence from every domain it rests on.
    pub fn evidenced(&self) -> bool {
        self.lacking.is_empty()
    }

    /// One line per domain lacking evidence, or one saying the difference is resolved.
    pub fn lines(&self) -> Vec<String> {
        if self.lacking.is_empty() {
            return vec![format!(
                "A difference of {} ns is resolved: the coarsest timebase compared steps every \
                 {} ns.",
                self.difference, self.resolution
            )];
        }
        self.lacking
            .iter()
            .map(|lacking| match lacking {
                Lacking::NoTimebase { name, .. } => format!(
                    "No evidence from {name}: it is driven by events alone and declares no \
                     timebase, so its event times say nothing of the device's timing at {} ns.",
                    self.difference
                ),
                Lacking::Coarse { name, period, .. } => format!(
                    "No evidence from {name}: it steps every {period} ns, no finer than the {} ns \
                     compared, so both instants can fall within one step.",
                    self.difference
                ),
            })
            .collect()
    }
}

/// Why the authority refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClockError {
    /// The instant has already passed on the run's clock.
    Past { now: Time, asked: Time },
    /// No distinct input stamp or schedule index remains.
    Exhausted { at: Time },
    /// No domain of that number.
    UnknownDomain(DomainId),
    /// The port is not an input of the domain, does not exist, or does not take the value.
    Port { domain: DomainId, error: StepError },
    /// Only an output can be watched.
    NotAnOutput { domain: DomainId, port: PortId },
    /// A watched output of that name already exists: a name is one signal.
    Watched(String),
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
            ClockError::Exhausted { at } => write!(f, "Input sequence exhausted at {at} ns."),
            ClockError::UnknownDomain(d) => write!(f, "The run has no domain {d}."),
            ClockError::Port { domain, error } => write!(f, "Domain {domain}: {error}"),
            ClockError::NotAnOutput { domain, port } => write!(
                f,
                "Domain {domain} port {port} is not an output; only an output can be watched."
            ),
            ClockError::Watched(name) => {
                write!(f, "An output is already watched as {name}; a name is one signal.")
            }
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
        SettleError::Cancelled { at } => format!("the advance to {at} ns was cancelled"),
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
        SettleError::Behind { domain, at } => format!(
            "domain {domain} overran its budget at {at} ns: work was still due there when the \
             rounds ran out"
        ),
        SettleError::Guard { domain, at, .. } => {
            format!("domain {domain} tripped its guard at {at} ns")
        }
        SettleError::MissingOutput(d, p) => format!("domain {d} port {p} gave no value"),
        SettleError::Incompatible => "the checkpoint belongs to another run".to_string(),
        SettleError::Restore(d) => format!("domain {d} could not take its saved state back"),
        SettleError::Early { domain, at, stop } => format!(
            "domain {domain} returned early at {stop} ns, before the point at {at} ns, on a path \
             that does not accept an early return"
        ),
        SettleError::EarlyRefused {
            domain,
            at,
            stop,
            why,
        } => format!(
            "domain {domain} claimed an early return at {stop} ns on the way to {at} ns, which is \
             refused: {why}"
        ),
        SettleError::Failed { domain, at, reason } => {
            format!("domain {domain} failed on the way to {at} ns: {reason}")
        }
    }
}

/// Keep the actual journal and watched history with the fork point. An
/// independently rebuilt authority has no local history to truncate.
#[derive(Debug)]
pub struct ClockCheckpoint {
    master: Checkpoint,
    pending: BTreeMap<(Stamp, u64), Scheduled>,
    journal: Vec<(u64, Accepted)>,
    next: u64,
    sources: Vec<String>,
    watches: Vec<Watch>,
    samples: Vec<Sample>,
    settled: Stamp,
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

/// A wall clock in nanoseconds from any fixed origin, for a run held to real time.
pub type WallClock = Box<dyn FnMut() -> u64 + Send>;

/// The machine's monotonic clock as a [`WallClock`].
pub fn wall_clock() -> WallClock {
    let origin = std::time::Instant::now();
    Box::new(move || u64::try_from(origin.elapsed().as_nanos()).unwrap_or(u64::MAX))
}

/// A watched output.
#[derive(Clone, Debug)]
struct Watch {
    domain: DomainId,
    port: PortId,
    name: String,
    last: Option<Value>,
}

/// The wall clock a run is held to, and where the two clocks were set side by side.
struct Pace {
    read: WallClock,
    wall_origin: u64,
    run_origin: Time,
    /// The [`Incident::Late`] still open: the run has not caught up since it fell behind.
    late: Option<usize>,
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
    watches: Vec<Watch>,
    samples: Vec<Sample>,
    /// The stamp of the last settled point or batch: recording never goes back before it.
    settled: Stamp,
    incidents: Vec<Incident>,
    pace: Option<Pace>,
}

impl std::fmt::Debug for Authority {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Authority")
            .field("master", &self.master)
            .field("pending", &self.pending.len())
            .field("journal", &self.journal.len())
            .field("samples", &self.samples.len())
            .field("incidents", &self.incidents.len())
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
            watches: Vec::new(),
            samples: Vec::new(),
            settled: Stamp::default(),
            incidents: Vec::new(),
            pace: None,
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

    /// Start selected continuous levels at the receiving ports. Event
    /// wires keep change-only semantics. Call once after connecting all
    /// domains, before the first batch or checkpoint.
    pub fn initialize_levels(&mut self, outputs: &std::collections::BTreeSet<(DomainId, PortId)>) -> Result<(), ClockError> {
        if self.master.now() != 0 || !self.journal.is_empty() {
            return Err(ClockError::Past { now: self.master.now(), asked: 0 });
        }
        let before = self.master.delivered.clone();
        for (i,wire) in self.master.wires.iter().enumerate() {
            if outputs.contains(&wire.from) {
                self.master.delivered[i] = None;
            }
        }
        if let Err(error) = self.reach(0) {
            self.master.delivered=before;
            return Err(error);
        }
        Ok(())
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
        let exhausted = || ClockError::Exhausted { at };
        let next = self.next.checked_add(1).ok_or_else(exhausted)?;
        let latest = self
            .pending
            // Only events at this instant can consume a microstep. Scanning
            // the whole recording per input makes long CSV replay quadratic.
            .range((Stamp::new(at, 0, 0), 0)..=(Stamp::new(at, u32::MAX, u32::MAX), u64::MAX))
            .filter(|(_, s)| s.domain == domain && s.port == port)
            .map(|((stamp, _), _)| stamp.micro)
            // A delivered batch has closed for every port. Another input
            // at that instant must follow it even from a lower source ID.
            .chain(self.journal.last().and_then(|(_, a)| {
                (a.stamp.time == at).then_some(a.stamp.micro)
            }))
            .max();
        let micro = match latest {
            Some(prior) => prior.checked_add(1).ok_or_else(exhausted)?,
            None => 0,
        };
        let stamp = Stamp::new(at, micro, source);
        self.pending.insert(
            (stamp, self.next),
            Scheduled {
                domain,
                port,
                value,
                occurrence: occurrence.to_string(),
            },
        );
        self.next = next;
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
    /// order of their stamps, then stands at `t`. It goes point by point, to the earliest of the
    /// next scheduled input and the next deadline a domain declared: a domain's own deadline at a
    /// nanosecond runs before the inputs stamped at it. An input's instant is a communication
    /// point of its own: the domains reach it, the inputs of that stamp settle together, and the
    /// wires carry what they changed. After every point and batch the watched outputs that
    /// changed are recorded with its stamp; overruns and a failed settle are kept as incidents.
    pub fn advance_to(&mut self, t: Time) -> Result<Reached, ClockError> {
        let now = self.master.now();
        if t < now {
            return Err(ClockError::Past { now, asked: t });
        }
        let result = self.run_to(t);
        self.keep_time(now);
        result
    }

    fn run_to(&mut self, t: Time) -> Result<Reached, ClockError> {
        let mut reached = Reached::default();
        loop {
            let input = self
                .pending
                .keys()
                .next()
                .map(|&(stamp, _)| stamp)
                .filter(|stamp| stamp.time <= t);
            let due = self.master.next_due().filter(|&due| due <= t);
            let stamp = match (input, due) {
                (None, None) => break,
                (Some(stamp), Some(due)) if stamp.time < due => stamp,
                (Some(stamp), None) => stamp,
                (_, Some(due)) => {
                    // A domain's own deadline: before every input stamped at its nanosecond.
                    let work = self.reach(due)?;
                    reached.work = reached.work.saturating_add(work);
                    continue;
                }
            };
            let work = self.reach(stamp.time)?;
            reached.work = reached.work.saturating_add(work);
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
            let settled = self.master.batch(&inputs);
            self.note_behind();
            let settled = match settled {
                Ok(settled) => settled,
                Err(error) => {
                    for key in &keys {
                        self.pending.remove(key);
                    }
                    return Err(self.unsettled(stamp, error));
                }
            };
            reached.work = reached.work.saturating_add(settled.work);
            let mut last = stamp;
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
                last = last.max(key.0);
            }
            self.record(last);
        }
        let work = self.reach(t)?;
        reached.work = reached.work.saturating_add(work);
        reached.now = self.master.now();
        Ok(reached)
    }

    /// One communication point at `at` (or where the run stands, if later) on the checked path.
    fn reach(&mut self, at: Time) -> Result<u32, ClockError> {
        let at = at.max(self.master.now());
        let result = self.master.try_advance_to(at);
        self.note_behind();
        let stamp = Stamp::new(at, 0, SOURCE_INPUT);
        match result {
            Ok(done) => {
                self.record(stamp);
                Ok(done.work)
            }
            Err(error) => Err(self.unsettled(stamp, error)),
        }
    }

    /// Keeps a failed settle as an incident and returns it as the error that stops the advance.
    fn unsettled(&mut self, at: Stamp, error: SettleError) -> ClockError {
        self.incidents.push(Incident::Unsettled {
            at,
            error: error.clone(),
        });
        ClockError::Settle { at, error }
    }

    /// The master's budget overruns since last asked, as incidents.
    fn note_behind(&mut self) {
        for (domain, at) in self.master.take_behind() {
            let name = self
                .master
                .domain(domain)
                .map_or_else(|| format!("domain {domain}"), |d| d.name().to_string());
            self.incidents.push(Incident::Behind { domain, name, at });
        }
        for (domain, at) in self.master.take_early() {
            let name = self
                .master
                .domain(domain)
                .map_or_else(|| format!("domain {domain}"), |d| d.name().to_string());
            self.incidents.push(Incident::Early { domain, name, at });
        }
    }

    /// Records every watched output that changed, with `stamp` (never before the last one).
    fn record(&mut self, stamp: Stamp) {
        let stamp = stamp.max(self.settled);
        self.settled = stamp;
        for watch in &mut self.watches {
            let value = self
                .master
                .domain(watch.domain)
                .and_then(|d| d.output(watch.port));
            if value == watch.last {
                continue;
            }
            watch.last = value;
            if let Some(value) = value {
                self.samples.push(Sample {
                    stamp,
                    signal: watch.name.clone(),
                    value,
                });
            }
        }
    }

    /// For a run held to real time: after an advance that began at `from` on the run's clock,
    /// whether the wall clock has gone ahead of the run's.
    fn keep_time(&mut self, from: Time) {
        let now = self.master.now();
        let Some(pace) = self.pace.as_mut() else {
            return;
        };
        let wall = (pace.read)().saturating_sub(pace.wall_origin);
        let run = now.saturating_sub(pace.run_origin);
        if wall <= run {
            pace.late = None;
            return;
        }
        let lag = wall - run;
        match pace.late {
            Some(open) => {
                if let Some(Incident::Late { to, lag_ns, .. }) = self.incidents.get_mut(open) {
                    *to = now;
                    *lag_ns = (*lag_ns).max(lag);
                }
            }
            None => {
                pace.late = Some(self.incidents.len());
                self.incidents.push(Incident::Late {
                    from,
                    to: now,
                    lag_ns: lag,
                });
            }
        }
    }

    /// Holds the run to real time on `wall`, from here: an advance that leaves the run's clock
    /// behind the wall clock is reported as an overrun ([`Incident::Late`]), once per stretch
    /// it stays behind, with the largest lag. The authority never sleeps; whatever drives it
    /// paces it. [`wall_clock`] is the machine's clock.
    pub fn real_time(&mut self, wall: WallClock) {
        let mut read = wall;
        let wall_origin = read();
        self.pace = Some(Pace {
            read,
            wall_origin,
            run_origin: self.master.now(),
            late: None,
        });
    }

    /// Watches output `port` of `domain` as the signal `name`: its value now is recorded, then
    /// every change with the stamp that made it. Refused: an unknown domain or port, a port that
    /// is not an output, a name already watched.
    pub fn watch(&mut self, domain: DomainId, port: PortId, name: &str) -> Result<(), ClockError> {
        let d = self
            .master
            .domain(domain)
            .ok_or(ClockError::UnknownDomain(domain))?;
        let endpoint = d.ports().get(port as usize).ok_or(ClockError::Port {
            domain,
            error: StepError::NoSuchPort(port),
        })?;
        if endpoint.causality != Causality::Output {
            return Err(ClockError::NotAnOutput { domain, port });
        }
        if self.watches.iter().any(|w| w.name == name) {
            return Err(ClockError::Watched(name.to_string()));
        }
        let value = d.output(port);
        if let Some(value) = value {
            let stamp = self
                .settled
                .max(Stamp::new(self.master.now(), 0, SOURCE_INPUT));
            self.samples.push(Sample {
                stamp,
                signal: name.to_string(),
                value,
            });
        }
        self.watches.push(Watch {
            domain,
            port,
            name: name.to_string(),
            last: value,
        });
        Ok(())
    }

    /// Every recorded change of a watched output, in the order recorded.
    pub fn samples(&self) -> &[Sample] {
        &self.samples
    }

    /// The overruns and failed settles of the run, in the order they happened. A restore keeps
    /// them: they are what happened, including on a branch that was rewound.
    pub fn incidents(&self) -> &[Incident] {
        &self.incidents
    }

    /// How the cycles of `domain` map to the run's clock.
    pub fn device_time(&self, domain: DomainId) -> Result<DeviceTime, ClockError> {
        let entry = self
            .master
            .entries
            .get(domain as usize)
            .ok_or(ClockError::UnknownDomain(domain))?;
        let clock = entry.domain.clock();
        Ok(DeviceTime {
            domain,
            name: entry.domain.name().to_string(),
            clock,
            offset: entry.offset,
            cycles: clock.ticks_at(entry.domain.now()),
        })
    }

    /// [`Authority::device_time`] of every domain, in the order they were added.
    pub fn device_times(&self) -> Vec<DeviceTime> {
        (0..self.master.entries.len())
            .filter_map(|d| self.device_time(d as DomainId).ok())
            .collect()
    }

    /// Whether a comparison of two event times `difference` ns apart, resting on `domains`, has
    /// evidence: each domain must declare a timebase, and its step must be finer than the
    /// difference.
    pub fn timing(&self, domains: &[DomainId], difference: Time) -> Result<Timing, ClockError> {
        let mut seen: Vec<DomainId> = Vec::new();
        let mut lacking = Vec::new();
        let mut resolution = 0;
        for &domain in domains {
            if seen.contains(&domain) {
                continue;
            }
            seen.push(domain);
            let time = self.device_time(domain)?;
            let period = time.clock.period;
            resolution = resolution.max(period);
            if period == 0 {
                lacking.push(Lacking::NoTimebase {
                    domain,
                    name: time.name,
                });
            } else if period >= difference {
                lacking.push(Lacking::Coarse {
                    domain,
                    name: time.name,
                    period,
                });
            }
        }
        Ok(Timing {
            difference,
            resolution,
            lacking,
        })
    }

    /// The run now: the master's fork point, the schedule and the digests it is taken on.
    pub fn checkpoint(&self) -> ClockCheckpoint {
        ClockCheckpoint {
            master: self.master.checkpoint(),
            pending: self.pending.clone(),
            journal: self.journal.clone(),
            next: self.next,
            sources: self.sources.clone(),
            watches: self.watches.clone(),
            samples: self.samples.clone(),
            settled: self.settled,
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
        if self.sources.iter().zip(&checkpoint.sources).any(|(a, b)| a != b) {
            return Err(ClockError::Stale {
                what: "source order",
                expected: format!("{:?}", self.sources),
                found: format!("{:?}", checkpoint.sources),
            });
        }
        let mut watches = checkpoint.watches.clone();
        for w in &self.watches {
            if let Some(saved) = watches.iter().find(|s| s.name == w.name) {
                if (w.domain, w.port) != (saved.domain, saved.port) {
                    return Err(ClockError::Watched(w.name.clone()));
                }
            } else {
                watches.push(w.clone());
            }
        }
        // Keep later inputs, including ones delivered after the saved
        // boundary. Reusing an order number with different input bytes
        // would silently splice incompatible histories together.
        let past: BTreeMap<_, _> = checkpoint.journal.iter()
            .map(|(order, entry)| (*order, entry)).collect();
        let mut pending = checkpoint.pending.clone();
        let delivered = self.journal.iter().map(|(order, e)| ((e.stamp, *order), e.scheduled()));
        let waiting = self.pending.iter().map(|(k, s)| (*k, s.clone()));
        for ((stamp, order), event) in delivered.chain(waiting) {
            if order < checkpoint.next {
                if let Some(saved) = past.get(&order) {
                    if saved.stamp == stamp && saved.scheduled() == event {
                        continue;
                    }
                } else if checkpoint.pending.get(&(stamp, order)) == Some(&event) {
                    continue;
                }
            } else if stamp.time >= checkpoint.now()
                && !checkpoint.journal.last().is_some_and(|(_, last)| {
                    stamp.time == last.stamp.time && stamp.micro <= last.stamp.micro
                })
            {
                pending.insert((stamp, order), event);
                continue;
            }
            return Err(ClockError::Stale {
                what: "input journal",
                expected: format!("a compatible event at index {order}"),
                found: format!("a different schedule at {stamp}"),
            });
        }
        let at = Stamp::new(checkpoint.now(), 0, SOURCE_INPUT);
        self.master
            .rewind(&checkpoint.master)
            .map_err(|error| ClockError::Settle { at, error })?;
        self.pending = pending;
        self.next = self.next.max(checkpoint.next);
        if self.sources.len() < checkpoint.sources.len() {
            self.sources.clone_from(&checkpoint.sources);
        }
        self.journal.clone_from(&checkpoint.journal);
        self.watches = watches;
        self.samples.clone_from(&checkpoint.samples);
        self.settled = checkpoint.settled;
        for watch in &mut self.watches {
            watch.last = self
                .master
                .domain(watch.domain)
                .and_then(|d| d.output(watch.port));
            if let Some(value) = watch.last
                && !self.samples.iter().any(|s| s.signal == watch.name)
            {
                self.samples.push(Sample {
                    stamp: self.settled,
                    signal: watch.name.clone(),
                    value,
                });
            }
        }
        // Real time starts again from the restored instant.
        let now = self.master.now();
        if let Some(pace) = self.pace.as_mut() {
            pace.wall_origin = (pace.read)();
            pace.run_origin = now;
            pace.late = None;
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

    use crate::activity::Budget;
    use crate::master::Wire;
    use lince_wire::stepping::{Advanced, Port, Snapshot, StateHasher, Ty};
    use std::sync::atomic::{AtomicU64, Ordering};

    /// A device on a fixed timebase: at each cycle it samples its input `in` and shows it at its
    /// output `out` until the next cycle. Its output follows its input one cycle late at most,
    /// never at the same instant, so it declares no feedthrough.
    struct Sampler {
        name: String,
        period: Time,
        ports: Vec<Port>,
        now: Time,
        input: bool,
        shown: bool,
    }

    impl Sampler {
        fn new(name: &str, period: Time) -> Sampler {
            Sampler {
                name: name.to_string(),
                period,
                ports: vec![Port::input("in", Ty::Bool), Port::output("out", Ty::Bool)],
                now: 0,
                input: false,
                shown: false,
            }
        }
    }

    impl Stepping for Sampler {
        fn name(&self) -> &str {
            &self.name
        }
        fn clock(&self) -> Clock {
            Clock::fixed(self.period)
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
        fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
            match (port, value) {
                (0, Value::Bool(b)) => {
                    self.input = b;
                    Ok(())
                }
                (0, _) => Err(StepError::WrongType {
                    port,
                    expected: Ty::Bool,
                }),
                (1, _) => Err(StepError::NotAnInput(port)),
                _ => Err(StepError::NoSuchPort(port)),
            }
        }
        fn output(&self, port: PortId) -> Option<Value> {
            (port == 1).then_some(Value::Bool(self.shown))
        }
        fn advance_to(&mut self, t: Time) -> Advanced {
            let mut work = 0;
            while let Some(tick) = self.clock().next_after(self.now).filter(|&tick| tick <= t) {
                self.now = tick;
                self.shown = self.input;
                work += 1;
            }
            self.now = self.now.max(t);
            Advanced {
                reached: self.now,
                work,
            }
        }
        fn get_state(&self) -> Snapshot {
            Snapshot {
                time: self.now,
                hash: self.state_hash(),
                state: Box::new((self.now, self.input, self.shown)),
            }
        }
        fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
            let &(now, input, shown) = snapshot
                .state
                .downcast_ref::<(Time, bool, bool)>()
                .ok_or(StepError::ForeignSnapshot)?;
            (self.now, self.input, self.shown) = (now, input, shown);
            Ok(())
        }
        fn state_hash(&self) -> u64 {
            let mut h = StateHasher::new();
            h.u64(self.now);
            h.value(Value::Bool(self.input));
            h.value(Value::Bool(self.shown));
            h.finish()
        }
    }

    /// A device that hides an instantaneous path: `out = kick && !back`, set the moment an input
    /// arrives, while declaring no feedthrough. Wired from `out` to `back` it can never settle.
    struct Flip {
        ports: Vec<Port>,
        now: Time,
        kick: bool,
        back: bool,
    }

    impl Flip {
        fn new() -> Flip {
            Flip {
                ports: vec![
                    Port::input("kick", Ty::Bool),
                    Port::input("back", Ty::Bool),
                    Port::output("out", Ty::Bool),
                ],
                now: 0,
                kick: false,
                back: false,
            }
        }
    }

    impl Stepping for Flip {
        fn name(&self) -> &str {
            "flip"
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
                (0, Value::Bool(b)) => self.kick = b,
                (1, Value::Bool(b)) => self.back = b,
                (0 | 1, _) => {
                    return Err(StepError::WrongType {
                        port,
                        expected: Ty::Bool,
                    });
                }
                (2, _) => return Err(StepError::NotAnInput(port)),
                _ => return Err(StepError::NoSuchPort(port)),
            }
            Ok(())
        }
        fn output(&self, port: PortId) -> Option<Value> {
            (port == 2).then_some(Value::Bool(self.kick && !self.back))
        }
        fn advance_to(&mut self, t: Time) -> Advanced {
            self.now = self.now.max(t);
            Advanced {
                reached: self.now,
                work: 0,
            }
        }
        fn get_state(&self) -> Snapshot {
            Snapshot {
                time: self.now,
                hash: self.state_hash(),
                state: Box::new((self.now, self.kick, self.back)),
            }
        }
        fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
            let &(now, kick, back) = snapshot
                .state
                .downcast_ref::<(Time, bool, bool)>()
                .ok_or(StepError::ForeignSnapshot)?;
            (self.now, self.kick, self.back) = (now, kick, back);
            Ok(())
        }
        fn state_hash(&self) -> u64 {
            let mut h = StateHasher::new();
            h.u64(self.now);
            h.value(Value::Bool(self.kick));
            h.value(Value::Bool(self.back));
            h.finish()
        }
    }

    /// `n` Timers armed at 200 ns in one activity that may handle one event per advance.
    fn busy(n: u32) -> Activity {
        let mut a = Activity::new("busy", 256);
        let at = Arc::new(devices::timer(Quantity::seconds(200e-9), None).expect("timer"));
        for i in 0..n {
            a.add(&format!("Timer {i}"), i + 1, at.clone())
                .expect("add a timer");
        }
        a.set_budget(Budget {
            per_instant: 1_000,
            per_advance: 1,
        });
        a
    }

    #[test]
    fn a_fresh_authority_recovers_the_journal_sources_and_watched_changes() {
        let build = || {
            let mut clock = Authority::new("same assembly");
            let left = clock.add(Box::new(counter()), "left");
            let right = clock.add(Box::new(counter()), "right");
            (clock, left, right)
        };
        let (mut clock, left, right) = build();
        let first = clock.source("first");
        let second = clock.source("second");
        clock.watch(right, 1, "right").unwrap();
        clock.advance_to(10).unwrap();
        clock.apply(second, left, 0, Value::Int(1), "left").unwrap();
        let event = clock.apply(first, right, 0, Value::Int(1), "right").unwrap();
        assert_eq!(event.stamp, Stamp::new(10, 1, first));
        clock.schedule(20, second, right, 0, Value::Int(0), "return").unwrap();
        let saved = clock.checkpoint();
        let (mut copy, _, _) = build();
        copy.restore(&saved).unwrap();
        assert_eq!(copy.source("second"), second);
        assert_eq!(copy.source("third"), second + 1);
        clock.advance_to(20).unwrap();
        copy.advance_to(20).unwrap();
        assert_eq!(clock.samples(), copy.samples());
        assert!(clock.journal().eq(copy.journal()));
        assert_eq!(counted(&copy, right), Some(Value::Int(2)));

        let (mut different, _, _) = build();
        different.schedule(15, first, left, 0, Value::Int(2), "other").unwrap();
        assert!(matches!(different.restore(&saved),
            Err(ClockError::Stale { what: "input journal", .. })));
        assert_eq!(different.now(), 0);
        assert_eq!(different.pending().count(), 1);
    }

    #[test]
    fn simultaneous_inputs_go_by_microstep_then_source_after_the_deadline_at_their_nanosecond() {
        let mut run = Authority::new("a");
        let left = run.add(Box::new(counter()), "c");
        let right = run.add(Box::new(counter()), "c");
        let mechanics = run.add(Box::new(mechanics()), "t");
        let first = run.source("first");
        let second = run.source("second");
        run.watch(mechanics, 0, "mechanics.fired").expect("watch the timer");
        run.watch(right, 1, "right.value").expect("watch a counter");
        // Scheduled in the reverse of the order they are delivered in.
        let late = run
            .schedule(400, second, right, 0, Value::Int(1), "second")
            .expect("second");
        let early = run
            .schedule(400, first, left, 0, Value::Int(1), "first")
            .expect("first");
        let again = run
            .schedule(400, first, right, 0, Value::Int(1), "first again")
            .expect("first, again");
        assert_eq!(late, Stamp::new(400, 0, second));
        assert_eq!(early, Stamp::new(400, 0, first));
        assert_eq!(
            again,
            Stamp::new(400, 1, first),
            "one port, one nanosecond: the next microstep"
        );
        run.advance_to(400).expect("to 400 ns");
        let order: Vec<Stamp> = run.journal().map(|j| j.stamp).collect();
        // By microstep, then by source; the order they were scheduled in does not count.
        assert_eq!(order, vec![early, late, again]);
        // The timer's own deadline at 400 ns is recorded before the inputs stamped at 400 ns.
        let recorded: Vec<(Stamp, &str)> = run
            .samples()
            .iter()
            .map(|s| (s.stamp, s.signal.as_str()))
            .collect();
        assert_eq!(
            recorded,
            vec![
                (Stamp::new(0, 0, SOURCE_INPUT), "mechanics.fired"),
                (Stamp::new(0, 0, SOURCE_INPUT), "right.value"),
                (Stamp::new(200, 0, SOURCE_INPUT), "mechanics.fired"),
                (Stamp::new(400, 0, SOURCE_INPUT), "mechanics.fired"),
                (late, "right.value"),
                (again, "right.value"),
            ]
        );
        assert_eq!(run.samples()[5].value, Value::Int(2));
        // Only an output, once per name.
        assert_eq!(
            run.watch(right, 0, "count"),
            Err(ClockError::NotAnOutput {
                domain: right,
                port: 0
            })
        );
        assert_eq!(
            run.watch(left, 1, "right.value"),
            Err(ClockError::Watched("right.value".to_string()))
        );
    }

    #[test]
    fn a_watched_sampler_records_its_cycles_replays_after_restore_and_names_the_first_divergence()
    {
        let pulse_run = |fall_at: Time| {
            let mut run = Authority::new("bench");
            let sampler = run.add(Box::new(Sampler::new("sampler", 25)), "sampler-1");
            let pulse = run.source("pulse");
            run.watch(sampler, 1, "sampler.out").expect("watch");
            run.advance_to(75).expect("to 75 ns");
            let checkpoint = run.checkpoint();
            run.schedule(100, pulse, sampler, 0, Value::Bool(true), "rise")
                .expect("rise");
            run.schedule(fall_at, pulse, sampler, 0, Value::Bool(false), "fall")
                .expect("fall");
            run.advance_to(1_000).expect("to 1 µs");
            (run, sampler, checkpoint)
        };
        let (mut run, sampler, checkpoint) = pulse_run(150);
        // By hand: the sampler's own cycle at 100 ns runs before the rise stamped at 100 ns, so
        // it first shows the rise at its next cycle, 125 ns; likewise the fall at 175 ns.
        let shown: Vec<(Time, Value)> = run
            .samples()
            .iter()
            .map(|s| (s.stamp.time, s.value))
            .collect();
        assert_eq!(
            shown,
            vec![
                (0, Value::Bool(false)),
                (125, Value::Bool(true)),
                (175, Value::Bool(false))
            ]
        );
        // Device cycles and time: one cycle every 25 ns from 0, 40 cycles by 1 µs.
        let time = run.device_time(sampler).expect("device time");
        assert_eq!(time.cycles, 40);
        assert_eq!(time.time_of(5), Some(125));
        assert_eq!(time.cycle_at(150), Some(6));
        assert!(time.line().contains("one cycle every 25 ns"), "{}", time.line());

        // Replay from the checkpoint at 75 ns: the same changes at the same stamps.
        let first: Vec<Sample> = run.samples().to_vec();
        run.restore(&checkpoint).expect("restore");
        assert_eq!(run.samples().len(), 1, "only the value at the checkpoint is kept");
        run.advance_to(1_000).expect("replay");
        assert_eq!(run.samples(), first.as_slice());
        assert_eq!(first_divergence(&first, run.samples(), 0.0), None);

        // A fall 25 ns later: the first divergent signal is the sampler's output at 175 ns,
        // false in the first run and still true in the second.
        let (late, _, _) = pulse_run(175);
        let divergence = first_divergence(&first, late.samples(), 0.0).expect("they differ");
        assert_eq!(divergence.signal, "sampler.out");
        assert_eq!(divergence.stamp, Stamp::new(175, 0, SOURCE_INPUT));
        assert_eq!(
            (divergence.a, divergence.b),
            (Some(Value::Bool(false)), Some(Value::Bool(true)))
        );
        assert!(divergence.line().starts_with("sampler.out first differs at 0.000000175 s"));
    }

    #[test]
    fn reals_diverge_only_beyond_the_tolerance() {
        let at = |t: Time, v: f64| Sample {
            stamp: Stamp::new(t, 0, SOURCE_INPUT),
            signal: "rail_V".to_string(),
            value: Value::Real(v),
        };
        let a = vec![at(0, 5.0), at(100, 4.6)];
        let b = vec![at(0, 5.0), at(100, 4.6005)];
        assert_eq!(first_divergence(&a, &b, 0.001), None);
        let d = first_divergence(&a, &b, 0.0001).expect("0.5 mV past 0.1 mV");
        assert_eq!(d.stamp.time, 100);
        // A signal one recording lacks is a divergence where it first appears.
        let mut c = b.clone();
        c.push(Sample {
            stamp: Stamp::new(50, 0, SOURCE_INPUT),
            signal: "load_A".to_string(),
            value: Value::Real(2.0),
        });
        let d = first_divergence(&a, &c, 0.001).expect("a signal only one has");
        assert_eq!((d.stamp.time, d.signal.as_str(), d.a), (50, "load_A", None));
    }

    #[test]
    fn timing_comparisons_lack_evidence_without_a_timebase_or_on_a_coarse_one() {
        let mut run = Authority::new("a");
        let fine = run.add(Box::new(Sampler::new("lab", 25)), "s");
        let coarse = run.add(Box::new(Sampler::new("mechanical", 200)), "m");
        let events = run.add(Box::new(counter()), "c");
        // Edges 50 ns apart: 100 ns and 150 ns.
        let timing = run.timing(&[fine, fine], 50).expect("timing");
        assert!(timing.evidenced(), "{:?}", timing.lines());
        assert_eq!(timing.resolution, 25);
        let timing = run.timing(&[fine, coarse], 50).expect("timing");
        assert_eq!(
            timing.lacking,
            vec![Lacking::Coarse {
                domain: coarse,
                name: "mechanical".to_string(),
                period: 200
            }]
        );
        let timing = run.timing(&[fine, events], 50).expect("timing");
        assert_eq!(
            timing.lacking,
            vec![Lacking::NoTimebase {
                domain: events,
                name: "edges".to_string()
            }]
        );
        // A step equal to the difference cannot tell the two instants apart either.
        assert!(!run.timing(&[fine], 25).expect("timing").evidenced());
        assert_eq!(
            run.timing(&[9], 50),
            Err(ClockError::UnknownDomain(9))
        );
        let events_time = run.device_time(events).expect("device time");
        assert_eq!(events_time.time_of(3), None);
        assert!(events_time.line().contains("driven by events alone"));
    }

    #[test]
    fn a_domain_over_its_budget_is_reported_and_one_still_behind_fails_as_an_overrun() {
        // Three timers start at 0 ns and fire at 200 ns; one event per advance: each of the two
        // points needs three rounds.
        let mut run = Authority::new("a");
        let three = run.add(Box::new(busy(3)), "busy-3");
        run.advance_to(1_000).expect("three rounds are within the guard");
        let behind = |at: Time| Incident::Behind {
            domain: three,
            name: "busy".to_string(),
            at,
        };
        assert_eq!(run.incidents(), &[behind(0), behind(200)]);
        assert!(run.incidents()[0].is_overrun());

        // A hundred timers starting at 0 ns cannot all start in the 64 rounds a point allows.
        let mut run = Authority::new("a");
        let hundred = run.add(Box::new(busy(100)), "busy-100");
        let error = run.advance_to(1_000).expect_err("still behind");
        assert_eq!(
            error,
            ClockError::Settle {
                at: Stamp::new(0, 0, SOURCE_INPUT),
                error: SettleError::Behind {
                    domain: hundred,
                    at: 0
                }
            }
        );
        assert_eq!(run.now(), 0, "the run stands at its last complete point");
        let last = run.incidents().last().expect("an incident");
        assert!(last.is_overrun());
        assert!(
            last.line().contains("overran its budget at 0 ns"),
            "{}",
            last.line()
        );
    }

    #[test]
    fn an_exchange_that_never_settles_is_reported_as_failed_convergence() {
        let mut run = Authority::new("a");
        let flip = run.add(Box::new(Flip::new()), "flip");
        run.connect((flip, 2), (flip, 1)).expect("no declared feedthrough");
        let kick = run.source("kick");
        let stamp = run
            .schedule(300, kick, flip, 0, Value::Bool(true), "kick")
            .expect("kick");
        let error = run.advance_to(1_000).expect_err("it oscillates");
        let wire = Wire {
            from: (flip, 2),
            to: (flip, 1),
        };
        assert!(
            matches!(
                &error,
                ClockError::Settle { at, error: SettleError::Rounds { at: 300, last: Some(w) } }
                    if *at == stamp && *w == wire
            ),
            "{error:?}"
        );
        assert_eq!(run.now(), 300, "back at the last complete point");
        assert_eq!(run.pending().count(), 0, "the refused stamp is dropped");
        let incident = run.incidents().last().expect("kept");
        assert!(!incident.is_overrun());
        assert!(incident.line().contains("did not converge at 300 ns"), "{}", incident.line());
        assert_eq!(run.journal().count(), 0);
    }

    #[test]
    fn a_run_held_to_real_time_reports_each_stretch_behind_the_wall_clock() {
        let wall = Arc::new(AtomicU64::new(0));
        let read = Arc::clone(&wall);
        let mut run = Authority::new("a");
        run.add(Box::new(counter()), "c");
        run.real_time(Box::new(move || read.load(Ordering::SeqCst)));
        let set = |ns: u64| wall.store(ns, Ordering::SeqCst);
        set(500);
        run.advance_to(1_000).expect("ahead of the wall clock");
        assert!(run.incidents().is_empty());
        set(1_600);
        run.advance_to(1_200).expect("400 ns behind");
        set(1_900);
        run.advance_to(1_400).expect("500 ns behind");
        assert_eq!(
            run.incidents(),
            &[Incident::Late {
                from: 1_000,
                to: 1_400,
                lag_ns: 500
            }]
        );
        set(1_950);
        run.advance_to(2_000).expect("caught up");
        set(2_600);
        run.advance_to(2_100).expect("behind again");
        assert_eq!(
            run.incidents().last(),
            Some(&Incident::Late {
                from: 2_000,
                to: 2_100,
                lag_ns: 500
            })
        );
        assert_eq!(run.incidents().len(), 2);
        assert!(run.incidents().iter().all(Incident::is_overrun));
    }
}
