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

use std::collections::VecDeque;

use lince_network_solver::Error;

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

/// Why a capture cannot be armed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupError {
    /// No channel, a zero period or window, or a level that is not a number.
    Invalid,
    /// More than [`MAX_VALUES`] values.
    TooLarge,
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
}
