//! A bounded triggered capture against simulation time, and its cursors (EWB.T02).
//!
//! - **Armed.** From the time it is armed the capture takes a sample every `period_ns` of
//!   simulation time and keeps the last `pre` of them in a ring. It waits at most `window_ns`
//!   for its trigger, then gives up ([`Phase::TimedOut`]).
//! - **Trigger.** An edge on a voltage measured against the group's reference is located by the
//!   solver's own threshold crossing, to the nanosecond, and the trigger sample is taken there.
//!   An edge on any other channel, and a level, are seen on the samples: the trigger sample is the
//!   first one past the level.
//! - **After.** `post` samples follow at the trigger time plus whole periods, then the capture
//!   is [`Phase::Done`] and nothing is due: a capture that is not recording wakes nothing.
//! - **Bounds.** Samples times channels are at most [`MAX_VALUES`]; the capture never grows past
//!   `pre + 1 + post` samples.
//!
//! Every value is a probe's reading of accepted solver state at the sample's time. The capture
//! never interpolates, and its time is the group's, which the master advances: it has no clock
//! of its own and is independent of rendering.
//!
//! **Solver data first, display reduction after.** The trigger, the events ([`Capture::events`]),
//! the cursors ([`Capture::readout`], [`Capture::measure`]) and every rating check
//! ([`crate::diagnosis::evaluate`]) read the recorded samples. Reduction for display
//! ([`Capture::drawn`]) is a separate, borrowing step that chooses which samples are drawn: it
//! cannot move a trigger, drop a recorded event or change a measured value, so two display rates
//! give the same readings and the same event order.
//!
//! **A mid-run restore.** [`Capture::checkpoint`] keeps the trigger, the channels, the record and
//! the circuit the record is of; [`Capture::restore`] puts them back and refuses a checkpoint
//! taken on another circuit ([`circuit_fingerprint`]).

use std::collections::VecDeque;

use lince_network_solver::{Error, Group, Model};
use lince_wire::stepping::StateHasher;

use crate::probe::ProbeId;

/// The most values (samples times channels) one capture holds.
pub const MAX_VALUES: usize = 1 << 20;

/// The direction of an edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Rising,
    Falling,
}

/// What starts the recording.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trigger {
    /// The source crosses `level` in the edge's direction.
    Edge { edge: Edge, level: f64 },
    /// The first sample at which the source is at or above `level` (`above`), or at or below it.
    Level { above: bool, level: f64 },
}

impl Trigger {
    fn level(self) -> f64 {
        match self {
            Trigger::Edge { level, .. } | Trigger::Level { level, .. } => level,
        }
    }

    /// Whether going from `before` to `now` fires the trigger. An edge needs a sample before.
    fn fires(self, before: Option<f64>, now: f64) -> bool {
        match self {
            Trigger::Edge {
                edge: Edge::Rising,
                level,
            } => before.is_some_and(|b| b < level && now >= level),
            Trigger::Edge {
                edge: Edge::Falling,
                level,
            } => before.is_some_and(|b| b > level && now <= level),
            Trigger::Level { above: true, level } => now >= level,
            Trigger::Level {
                above: false,
                level,
            } => now <= level,
        }
    }
}

/// How a capture records.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    /// The probes recorded, in this order in every sample.
    pub channels: Vec<ProbeId>,
    /// The probe the trigger watches; it need not be recorded.
    pub source: ProbeId,
    pub trigger: Trigger,
    /// Simulation time between samples, in nanoseconds.
    pub period_ns: u64,
    /// Samples kept before the trigger.
    pub pre: usize,
    /// Samples taken after the trigger sample.
    pub post: usize,
    /// Simulation time the capture waits armed for its trigger.
    pub window_ns: u64,
}

/// Why a capture cannot be armed, drawn or restored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupError {
    /// No channel, a zero period or window, a level that is not a number, or a reduction to no
    /// point at all.
    Invalid,
    /// More than [`MAX_VALUES`] values.
    TooLarge,
    /// The capture does not record that channel.
    NoSuchChannel,
    /// The checkpoint was taken on another circuit: another reference, another element or
    /// another kind of model ([`circuit_fingerprint`]).
    OtherCircuit,
    /// The checkpoint was taken at another instant than the circuit stands at now.
    OtherTime,
}

/// One sample: the simulation time and each channel's reading.
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    pub time_ns: u64,
    pub values: Vec<f64>,
}

/// Where a capture stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Sampling into the ring, waiting for the trigger.
    Armed,
    /// Taking the samples after the trigger.
    Triggered,
    /// Every sample taken; nothing is due.
    Done,
    /// The window passed with no trigger; nothing is due.
    TimedOut,
    /// The solver refused to go on; nothing is due.
    Failed(Error),
}

/// Two cursors on a capture: the samples they rest on and the differences between them.
#[derive(Clone, Debug, PartialEq)]
pub struct Readout {
    pub a: Sample,
    pub b: Sample,
    /// `b`'s time minus `a`'s.
    pub dt_ns: i64,
    /// `b`'s values minus `a`'s, channel by channel.
    pub dv: Vec<f64>,
}

/// How a trace is reduced for display. Reduction never moves a trigger, never drops a recorded
/// event and never changes a measured value: it chooses which samples are drawn. Peaks are kept
/// when compressing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reduction {
    /// How many points the display asks for. Fewer samples than this are drawn one for one.
    pub target_points: usize,
}

/// One drawn point: the time of the first sample it covers and the extremes over all of them.
/// `min` and `max` are equal where no sample was compressed away.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub time_ns: u64,
    pub min: f64,
    pub max: f64,
}

/// A drawn trace: the samples to plot, with the peaks preserved over each bucket and the gaps
/// that carry no data marked rather than interpolated.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawn {
    pub points: Vec<Point>,
    /// Whether more than one sample went into some point.
    pub decimated: bool,
    /// Each span between two recorded samples wider than one sample period: no data was taken
    /// there and none is drawn there.
    pub gaps: Vec<(u64, u64)>,
    /// The points that cover a reading the instrument has no number for, by index.
    pub clipped: Vec<usize>,
    /// Simulation time between recorded samples. Reduction does not change it: the instrument's
    /// own resolution is what it was, whatever the display draws.
    pub sample_interval_ns: u64,
}

/// What happened in a record, in simulation time, found on the recorded samples alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Event {
    pub at_ns: u64,
    pub kind: EventKind,
}

/// The kinds of event a record carries.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EventKind {
    /// The instant the trigger fired.
    Trigger,
    /// A recorded channel went through the trigger's level in this direction. The level the
    /// instrument was set to is the level it reports.
    Crossing { level: f64, edge: Edge },
    /// A recorded reading the instrument has no number for (not finite). A display scale clips
    /// nothing: it is a view, and the solver's data is not a view.
    Clipped,
    /// The start of a span that carries no data.
    Gap,
}

/// What two cursors measure on the recorded samples of one channel.
///
/// `rise_ns` is the **30 % → 70 %** transition time: from the first sample at or above 30 % of
/// the window's own amplitude to the first later sample at or above 70 % of it, where 0 % is the
/// window's `min` and 100 % its `max`. That is the convention of `12-power.lingua`'s
/// `R·C·ln(7/3)` (84.73 ns for 1 kΩ and 100 pF). `fall_ns` is its mirror: from the first sample
/// at or below 70 % after the window's maximum to the first later sample at or below 30 %. No
/// other rise or fall figure is reported anywhere in this crate, so two definitions of a rise
/// time cannot be confused.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measurement {
    pub min: f64,
    pub max: f64,
    /// The unweighted mean of the samples in the window; on a uniform grid that is the time
    /// average.
    pub mean: f64,
    pub peak_to_peak: f64,
    pub rise_ns: Option<u64>,
    pub fall_ns: Option<u64>,
    /// The unit the channel's probe declared; empty when the capture was armed with no probe to
    /// ask.
    pub unit: &'static str,
}

/// Everything a capture is at one instant: its trigger, its channels, its record and the circuit
/// the record is of.
#[derive(Clone, Debug, PartialEq)]
pub struct CaptureCheckpoint(Capture);

impl CaptureCheckpoint {
    /// The instant the circuit stood at when it was taken.
    pub fn time_ns(&self) -> u64 {
        self.0.at_ns
    }

    /// The circuit it was taken on; `None` for a capture no bench armed.
    pub fn circuit(&self) -> Option<u64> {
        self.0.circuit
    }

    pub fn trigger(&self) -> Trigger {
        self.0.setup.trigger
    }

    pub fn setup(&self) -> &Setup {
        &self.0.setup
    }

    pub fn channels(&self) -> &[ProbeId] {
        &self.0.setup.channels
    }

    pub fn phase(&self) -> Phase {
        self.0.phase
    }

    pub fn trigger_ns(&self) -> Option<u64> {
        self.0.trigger_ns
    }
}

/// The circuit a capture is of: its reference net and every element's id, terminals and kind of
/// model.
///
/// Parameter values are left out on purpose. An input timeline changes a source's volts during a
/// run and the record stays the same record; attaching a meter, moving a lead or swapping a part
/// for another kind makes it a record of another circuit, and a checkpoint of the first one is
/// then refused rather than quietly accepted.
pub fn circuit_fingerprint(group: &Group) -> u64 {
    let mut h = StateHasher::new();
    h.u64(group.reference());
    for e in group.elements() {
        h.u64(e.id);
        h.u64(e.a);
        h.u64(e.b);
        h.u64(kind_of(e.model));
    }
    h.finish()
}

/// The kind of a model, without its values.
fn kind_of(model: Model) -> u64 {
    match model {
        Model::Resistor { .. } => 0,
        Model::Voltage { .. } => 1,
        Model::Current { .. } => 2,
        Model::Capacitor { .. } => 3,
        Model::Inductor { .. } => 4,
        Model::Diode { .. } => 5,
        Model::Switch { .. } => 6,
        Model::Heat { source } => 7 ^ source.rotate_left(8),
        Model::Controlled { source, .. } => 8 ^ source.rotate_left(8),
        Model::Regulator { input, .. } => 9 ^ input.rotate_left(8),
    }
}

/// A capture in progress or finished.
#[derive(Clone, Debug, PartialEq)]
pub struct Capture {
    setup: Setup,
    armed_ns: u64,
    phase: Phase,
    /// The last `pre` samples before the trigger.
    before: VecDeque<Sample>,
    /// The trigger sample, then the samples after it.
    after: Vec<Sample>,
    trigger_ns: Option<u64>,
    /// The time of the next sample.
    next_ns: u64,
    /// The source's reading at the last sample, for an edge seen on the samples.
    last_source: Option<f64>,
    /// Each channel's unit, as its probe declared it; empty when nothing told the capture.
    units: Vec<&'static str>,
    /// The circuit the record is of ([`circuit_fingerprint`]); `None` until a bench says.
    circuit: Option<u64>,
    /// The last instant the capture knows the circuit stood at.
    at_ns: u64,
}

impl Capture {
    /// A capture armed at `now`; its first sample is due at once.
    pub fn arm(setup: Setup, now: u64) -> Result<Capture, SetupError> {
        if setup.channels.is_empty()
            || setup.period_ns == 0
            || setup.window_ns == 0
            || !setup.trigger.level().is_finite()
        {
            return Err(SetupError::Invalid);
        }
        let values = setup
            .pre
            .checked_add(setup.post)
            .and_then(|n| n.checked_add(1))
            .and_then(|n| n.checked_mul(setup.channels.len()));
        if values.is_none_or(|v| v > MAX_VALUES) {
            return Err(SetupError::TooLarge);
        }
        Ok(Capture {
            before: VecDeque::with_capacity(setup.pre),
            after: Vec::with_capacity(setup.post + 1),
            setup,
            armed_ns: now,
            phase: Phase::Armed,
            trigger_ns: None,
            next_ns: now,
            last_source: None,
            units: Vec::new(),
            circuit: None,
            at_ns: now,
        })
    }

    pub fn setup(&self) -> &Setup {
        &self.setup
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn armed_ns(&self) -> u64 {
        self.armed_ns
    }

    pub fn trigger_ns(&self) -> Option<u64> {
        self.trigger_ns
    }

    /// The circuit the record is of ([`circuit_fingerprint`]); `None` for a capture no bench
    /// armed.
    pub fn circuit(&self) -> Option<u64> {
        self.circuit
    }

    /// The last instant the capture knows the circuit stood at.
    pub fn at_ns(&self) -> u64 {
        self.at_ns
    }

    /// A recorded channel's unit, as its probe declared it; empty when nothing told the capture.
    pub fn unit(&self, channel: ProbeId) -> &'static str {
        self.slot(channel)
            .and_then(|i| self.units.get(i).copied())
            .unwrap_or("")
    }

    /// Where a channel's reading sits in every sample's values.
    fn slot(&self, channel: ProbeId) -> Option<usize> {
        self.setup.channels.iter().position(|&id| id == channel)
    }

    /// Simulation time from arming to the trigger.
    pub fn elapsed_ns(&self) -> Option<u64> {
        self.trigger_ns.map(|t| t - self.armed_ns)
    }

    /// Whether the capture still records.
    pub fn recording(&self) -> bool {
        matches!(self.phase, Phase::Armed | Phase::Triggered)
    }

    /// The time of the next sample; `None` once it no longer records.
    pub fn next_due(&self) -> Option<u64> {
        self.recording().then_some(self.next_ns)
    }

    /// The edge the solver should locate while armed.
    pub fn edge(&self) -> Option<(Edge, f64)> {
        match (self.phase, self.setup.trigger) {
            (Phase::Armed, Trigger::Edge { edge, level }) => Some((edge, level)),
            _ => None,
        }
    }

    /// Every sample, in time order: the ring, then the trigger sample and those after it.
    pub fn samples(&self) -> Vec<&Sample> {
        self.before.iter().chain(self.after.iter()).collect()
    }

    /// How many samples it holds.
    pub fn len(&self) -> usize {
        self.before.len() + self.after.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The trigger sample.
    pub fn trigger_sample(&self) -> Option<&Sample> {
        self.trigger_ns.and_then(|_| self.after.first())
    }

    /// The solver located the edge at `time_ns`: the trigger sample is taken there.
    pub(crate) fn located(&mut self, time_ns: u64, values: Vec<f64>) {
        self.fire(time_ns, values);
    }

    /// The units of the channels, in their order, as the bench's probes declare them.
    pub(crate) fn label(&mut self, units: Vec<&'static str>) {
        self.units = units;
    }

    /// Where the circuit stands now: its instant and which circuit it is.
    pub(crate) fn at(&mut self, time_ns: u64, circuit: u64) {
        self.at_ns = time_ns;
        self.circuit = Some(circuit);
    }

    /// A sample due at `time_ns`, with the source's reading `source`.
    pub(crate) fn sample(&mut self, time_ns: u64, values: Vec<f64>, source: f64) {
        match self.phase {
            Phase::Armed => {
                let before = self.last_source.replace(source);
                if self.setup.trigger.fires(before, source) {
                    self.fire(time_ns, values);
                    return;
                }
                if self.setup.pre > 0 {
                    if self.before.len() == self.setup.pre {
                        self.before.pop_front();
                    }
                    self.before.push_back(Sample { time_ns, values });
                }
                self.next_ns = time_ns.saturating_add(self.setup.period_ns);
                if self.next_ns > self.armed_ns.saturating_add(self.setup.window_ns) {
                    self.phase = Phase::TimedOut;
                }
            }
            Phase::Triggered => {
                self.after.push(Sample { time_ns, values });
                self.advance_after(time_ns);
            }
            _ => {}
        }
    }

    pub(crate) fn fail(&mut self, error: Error) {
        if self.recording() {
            self.phase = Phase::Failed(error);
        }
    }

    fn fire(&mut self, time_ns: u64, values: Vec<f64>) {
        self.trigger_ns = Some(time_ns);
        self.phase = Phase::Triggered;
        self.after.push(Sample { time_ns, values });
        self.advance_after(time_ns);
    }

    fn advance_after(&mut self, time_ns: u64) {
        if self.after.len() > self.setup.post {
            self.phase = Phase::Done;
        } else {
            self.next_ns = time_ns.saturating_add(self.setup.period_ns);
        }
    }

    /// The sample nearest to `offset_ns` from the trigger (negative before it); of two as near,
    /// the earlier. `None` before the trigger.
    pub fn cursor(&self, offset_ns: i64) -> Option<&Sample> {
        let target = i128::from(self.trigger_ns?) + i128::from(offset_ns);
        let mut best: Option<(&Sample, i128)> = None;
        for s in self.before.iter().chain(self.after.iter()) {
            let d = (i128::from(s.time_ns) - target).abs();
            if best.is_none_or(|(_, b)| d < b) {
                best = Some((s, d));
            }
        }
        best.map(|(s, _)| s)
    }

    /// Cursors A and B at offsets from the trigger: the samples they rest on and the deltas.
    pub fn readout(&self, a_ns: i64, b_ns: i64) -> Option<Readout> {
        let (a, b) = (self.cursor(a_ns)?, self.cursor(b_ns)?);
        let dt_ns = i64::try_from(i128::from(b.time_ns) - i128::from(a.time_ns)).ok()?;
        let dv = a.values.iter().zip(&b.values).map(|(x, y)| y - x).collect();
        Some(Readout {
            a: a.clone(),
            b: b.clone(),
            dt_ns,
            dv,
        })
    }

    /// One channel's trace reduced for display: at most `target_points` points, each the
    /// extremes of the samples it covers, so a peak between two drawn points is still drawn.
    ///
    /// This is the only step that depends on the display, it takes the capture by reference and
    /// it writes nothing: the trigger, [`Capture::events`], [`Capture::readout`] and
    /// [`Capture::measure`] are the same at every `target_points`.
    pub fn drawn(&self, channel: ProbeId, reduction: Reduction) -> Result<Drawn, SetupError> {
        let target = reduction.target_points;
        if target == 0 {
            return Err(SetupError::Invalid);
        }
        let slot = self.slot(channel).ok_or(SetupError::NoSuchChannel)?;
        let samples = self.samples();
        let n = samples.len();
        let buckets = target.min(n);
        let mut points = Vec::with_capacity(buckets);
        let mut clipped = Vec::new();
        for k in 0..buckets {
            let start = k.saturating_mul(n) / buckets;
            let end = (k + 1).saturating_mul(n) / buckets;
            let mut min = f64::INFINITY;
            let mut max = f64::NEG_INFINITY;
            let mut outside = false;
            for s in &samples[start..end] {
                let v = s.values.get(slot).copied().unwrap_or(f64::NAN);
                if v.is_finite() {
                    min = min.min(v);
                    max = max.max(v);
                } else {
                    outside = true;
                }
            }
            if outside {
                clipped.push(points.len());
            }
            if min > max {
                // Nothing finite in this bucket: the reading itself is what there is to show.
                let v = samples[start].values.get(slot).copied().unwrap_or(f64::NAN);
                min = v;
                max = v;
            }
            points.push(Point {
                time_ns: samples[start].time_ns,
                min,
                max,
            });
        }
        Ok(Drawn {
            points,
            decimated: n > target,
            gaps: self.gaps(),
            clipped,
            sample_interval_ns: self.setup.period_ns,
        })
    }

    /// Each span between two recorded samples wider than one sample period.
    fn gaps(&self) -> Vec<(u64, u64)> {
        let samples = self.samples();
        samples
            .windows(2)
            .filter(|pair| pair[1].time_ns.saturating_sub(pair[0].time_ns) > self.setup.period_ns)
            .map(|pair| (pair[0].time_ns, pair[1].time_ns))
            .collect()
    }

    /// Everything the record says happened, in simulation time: the trigger, every crossing of
    /// the trigger's level on every recorded channel, every reading with no number and the start
    /// of every span that carries no data.
    ///
    /// It is computed from the recorded samples, so it is the same list however the trace is
    /// drawn. Events at one instant come in this order: a gap that ends there, the trigger, the
    /// crossings in channel order, then the clipping.
    pub fn events(&self) -> Vec<Event> {
        let level = self.setup.trigger.level();
        let samples = self.samples();
        let mut out = Vec::new();
        // The trigger sample is the first of those after the trigger.
        let triggered = self.trigger_ns.map(|_| self.before.len());
        let mut previous: Option<&Sample> = None;
        for (i, s) in samples.iter().enumerate() {
            if let Some(p) = previous
                && s.time_ns.saturating_sub(p.time_ns) > self.setup.period_ns
            {
                out.push(Event {
                    at_ns: p.time_ns,
                    kind: EventKind::Gap,
                });
            }
            if triggered == Some(i) {
                out.push(Event {
                    at_ns: s.time_ns,
                    kind: EventKind::Trigger,
                });
            }
            for (channel, &now) in s.values.iter().enumerate() {
                let before = previous.and_then(|p| p.values.get(channel)).copied();
                if let Some(edge) = crossing(before, now, level) {
                    out.push(Event {
                        at_ns: s.time_ns,
                        kind: EventKind::Crossing { level, edge },
                    });
                }
            }
            if s.values.iter().any(|v| !v.is_finite()) {
                out.push(Event {
                    at_ns: s.time_ns,
                    kind: EventKind::Clipped,
                });
            }
            previous = Some(s);
        }
        out
    }

    /// What the two cursors measure on one channel, from the recorded samples: the offsets are
    /// from the trigger, in either order, and the window takes every sample between them.
    ///
    /// `None` before the trigger, for a channel the capture does not record, for a window with
    /// no sample in it, and for a window holding a reading the instrument has no number for:
    /// [`Capture::events`] names that as [`EventKind::Clipped`] rather than averaging it away.
    pub fn measure(&self, channel: ProbeId, between: (i64, i64)) -> Option<Measurement> {
        let slot = self.slot(channel)?;
        let trigger = i128::from(self.trigger_ns?);
        let (from, to) = (
            trigger + i128::from(between.0.min(between.1)),
            trigger + i128::from(between.0.max(between.1)),
        );
        let mut window: Vec<(u64, f64)> = Vec::new();
        for s in self.samples() {
            let at = i128::from(s.time_ns);
            if at < from || at > to {
                continue;
            }
            let v = *s.values.get(slot)?;
            if !v.is_finite() {
                return None;
            }
            window.push((s.time_ns, v));
        }
        if window.is_empty() {
            return None;
        }
        let min = window.iter().map(|&(_, v)| v).fold(f64::INFINITY, f64::min);
        let max = window
            .iter()
            .map(|&(_, v)| v)
            .fold(f64::NEG_INFINITY, f64::max);
        let mean = window.iter().map(|&(_, v)| v).sum::<f64>() / window.len() as f64;
        let (low, high) = (min + 0.3 * (max - min), min + 0.7 * (max - min));
        let moved = max > min;
        Some(Measurement {
            min,
            max,
            mean,
            peak_to_peak: max - min,
            rise_ns: moved
                .then(|| transition(&window, low, high, true))
                .flatten(),
            fall_ns: moved
                .then(|| transition(&window, high, low, false))
                .flatten(),
            unit: self.unit(channel),
        })
    }

    /// Everything the capture is now: its trigger, its channels, its record and the circuit the
    /// record is of.
    pub fn checkpoint(&self) -> CaptureCheckpoint {
        CaptureCheckpoint(self.clone())
    }

    /// Back to a checkpoint exactly: the same trigger, the same channels, the same samples and
    /// the same phase.
    ///
    /// A checkpoint taken on another circuit is refused ([`SetupError::OtherCircuit`]): a record
    /// of one circuit is not evidence about another, and nothing here quietly adopts it. This
    /// restores the instrument alone; the circuit is restored by the bench
    /// (`Stepping::set_state`), which is what a mid-run restore does.
    pub fn restore(&mut self, checkpoint: &CaptureCheckpoint) -> Result<(), SetupError> {
        if checkpoint.0.circuit != self.circuit {
            return Err(SetupError::OtherCircuit);
        }
        *self = checkpoint.0.clone();
        Ok(())
    }
}

/// The direction in which `now` went through `level`, coming from `before`.
fn crossing(before: Option<f64>, now: f64, level: f64) -> Option<Edge> {
    let before = before.filter(|b| b.is_finite())?;
    if !now.is_finite() {
        return None;
    }
    if before < level && now >= level {
        Some(Edge::Rising)
    } else if before > level && now <= level {
        Some(Edge::Falling)
    } else {
        None
    }
}

/// The time from the first sample past `first` to the first later sample past `second`, where
/// "past" is at or above when `up`, at or below when not. A fall is looked for only after the
/// window's maximum, so a rise alone is not reported as a fall as well.
fn transition(window: &[(u64, f64)], first: f64, second: f64, up: bool) -> Option<u64> {
    let past = |v: f64, level: f64| if up { v >= level } else { v <= level };
    let start = if up {
        0
    } else {
        let mut peak = 0;
        for (i, &(_, v)) in window.iter().enumerate() {
            if v > window[peak].1 {
                peak = i;
            }
        }
        peak
    };
    let a = window[start..].iter().position(|&(_, v)| past(v, first))? + start;
    let b = window[a..].iter().position(|&(_, v)| past(v, second))? + a;
    Some(window[b].0.saturating_sub(window[a].0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A record whose fifth sample is a narrow spike above the trigger's level.
    fn spiked() -> Capture {
        let setup = Setup {
            channels: vec![0],
            source: 0,
            trigger: Trigger::Edge {
                edge: Edge::Rising,
                level: 5.,
            },
            period_ns: 1_000,
            pre: 4,
            post: 20,
            window_ns: 100_000,
        };
        let mut capture = Capture::arm(setup, 0).unwrap();
        for i in 0..27u64 {
            let v = if i == 5 { 10. } else { 1. };
            capture.sample(i * 1_000, vec![v], v);
        }
        assert_eq!(capture.phase(), Phase::Done);
        capture
    }

    #[test]
    fn decimation_keeps_the_peak_and_leaves_the_events_and_the_cursors_alone() {
        let capture = spiked();
        assert_eq!(capture.len(), 4 + 21);
        let coarse = capture.drawn(0, Reduction { target_points: 4 }).unwrap();
        let fine = capture.drawn(0, Reduction { target_points: 64 }).unwrap();
        assert!(coarse.decimated);
        assert!(!fine.decimated);
        assert_eq!(coarse.points.len(), 4);
        assert_eq!(fine.points.len(), capture.len());
        // The spike is compressed into one of four points and is still that point's peak.
        assert!(coarse.points.iter().any(|p| p.max == 10.));
        assert!(fine.points.iter().any(|p| p.max == 10. && p.min == 10.));
        assert_eq!(coarse.sample_interval_ns, fine.sample_interval_ns);
        assert_eq!(coarse.gaps, fine.gaps);
        assert!(coarse.clipped.is_empty() && fine.clipped.is_empty());

        // The display rate cannot move the trigger, lose the crossing or change a reading.
        assert_eq!(capture.trigger_ns(), Some(5_000));
        assert_eq!(
            capture.events(),
            [
                Event {
                    at_ns: 5_000,
                    kind: EventKind::Trigger
                },
                Event {
                    at_ns: 5_000,
                    kind: EventKind::Crossing {
                        level: 5.,
                        edge: Edge::Rising
                    }
                },
                Event {
                    at_ns: 6_000,
                    kind: EventKind::Crossing {
                        level: 5.,
                        edge: Edge::Falling
                    }
                },
            ]
        );
        assert_eq!(capture.readout(-1_000, 0).map(|r| r.dv), Some(vec![9.]));
        assert_eq!(capture.unit(0), "");
    }

    #[test]
    fn a_reading_with_no_number_is_clipped_and_a_skipped_sample_is_a_gap() {
        let setup = Setup {
            channels: vec![0],
            source: 0,
            trigger: Trigger::Level {
                above: true,
                level: 0.,
            },
            period_ns: 1_000,
            pre: 0,
            post: 4,
            window_ns: 10_000,
        };
        let mut capture = Capture::arm(setup, 0).unwrap();
        for (at, v) in [
            (0, 1.),
            (1_000, f64::INFINITY),
            (2_000, 2.),
            // 2 µs on: the sample due at 3 µs was never taken.
            (4_000, 3.),
            (5_000, 4.),
        ] {
            capture.sample(at, vec![v], v);
        }
        assert_eq!(capture.phase(), Phase::Done);
        assert_eq!(
            capture.events(),
            [
                Event {
                    at_ns: 0,
                    kind: EventKind::Trigger
                },
                Event {
                    at_ns: 1_000,
                    kind: EventKind::Clipped
                },
                Event {
                    at_ns: 2_000,
                    kind: EventKind::Gap
                },
            ]
        );
        let drawn = capture.drawn(0, Reduction { target_points: 5 }).unwrap();
        assert_eq!(drawn.clipped, [1]);
        assert_eq!(drawn.gaps, [(2_000, 4_000)]);
        assert_eq!(drawn.sample_interval_ns, 1_000);
        assert!(!drawn.decimated);
        // A window holding a reading with no number has no measurement; one past it has.
        assert_eq!(capture.measure(0, (0, 5_000)), None);
        let measured = capture.measure(0, (2_000, 5_000)).unwrap();
        assert_eq!((measured.min, measured.max, measured.mean), (2., 4., 3.));
        assert_eq!(measured.peak_to_peak, 2.);
        assert_eq!((measured.rise_ns, measured.fall_ns), (Some(1_000), None));
        assert_eq!(
            capture.drawn(0, Reduction { target_points: 0 }),
            Err(SetupError::Invalid)
        );
        assert_eq!(
            capture.drawn(7, Reduction { target_points: 8 }),
            Err(SetupError::NoSuchChannel)
        );
    }

    #[test]
    fn a_record_of_one_circuit_is_not_restored_onto_another() {
        let mut here = spiked();
        let mut elsewhere = spiked();
        here.at(27_000, 0xaaaa);
        elsewhere.at(27_000, 0xbbbb);
        let taken = elsewhere.checkpoint();
        assert_eq!(taken.circuit(), Some(0xbbbb));
        assert_eq!(here.restore(&taken), Err(SetupError::OtherCircuit));
        assert_eq!(here.circuit(), Some(0xaaaa));
        here.at(27_000, 0xbbbb);
        assert_eq!(here.restore(&taken), Ok(()));
        assert_eq!(here.trigger_ns(), Some(5_000));
    }
}
