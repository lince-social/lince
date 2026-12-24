use std::collections::VecDeque;

use lince_network_solver::{Error, Group, Model};
use lince_wire::stepping::StateHasher;

use crate::probe::ProbeId;

pub const MAX_VALUES: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Rising,
    Falling,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trigger {
    Edge { edge: Edge, level: f64 },
    Level { above: bool, level: f64 },
}

impl Trigger {
    fn level(self) -> f64 {
        match self {
            Trigger::Edge { level, .. } | Trigger::Level { level, .. } => level,
        }
    }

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

#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    pub channels: Vec<ProbeId>,
    pub source: ProbeId,
    pub trigger: Trigger,
    pub period_ns: u64,
    pub pre: usize,
    pub post: usize,
    pub window_ns: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupError {
    Invalid,
    TooLarge,
    NoSuchChannel,
    OtherCircuit,
    OtherTime,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    pub time_ns: u64,
    pub values: Vec<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Armed,
    Triggered,
    Done,
    TimedOut,
    Failed(Error),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Readout {
    pub a: Sample,
    pub b: Sample,
    pub dt_ns: i64,
    pub dv: Vec<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reduction {
    pub target_points: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub time_ns: u64,
    pub min: f64,
    pub max: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drawn {
    pub points: Vec<Point>,
    pub decimated: bool,
    pub gaps: Vec<(u64, u64)>,
    pub clipped: Vec<usize>,
    pub sample_interval_ns: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Event {
    pub at_ns: u64,
    pub kind: EventKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EventKind {
    Trigger,
    Crossing { level: f64, edge: Edge },
    Clipped,
    Gap,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measurement {
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub peak_to_peak: f64,
    pub rise_ns: Option<u64>,
    pub fall_ns: Option<u64>,
    pub unit: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CaptureCheckpoint(Capture);

impl CaptureCheckpoint {
    pub fn time_ns(&self) -> u64 {
        self.0.at_ns
    }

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

#[derive(Clone, Debug, PartialEq)]
pub struct Capture {
    setup: Setup,
    armed_ns: u64,
    phase: Phase,
    before: VecDeque<Sample>,
    after: Vec<Sample>,
    trigger_ns: Option<u64>,
    next_ns: u64,
    last_source: Option<f64>,
    units: Vec<&'static str>,
    circuit: Option<u64>,
    at_ns: u64,
}

impl Capture {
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

    pub fn circuit(&self) -> Option<u64> {
        self.circuit
    }

    pub fn at_ns(&self) -> u64 {
        self.at_ns
    }

    pub fn unit(&self, channel: ProbeId) -> &'static str {
        self.slot(channel)
            .and_then(|i| self.units.get(i).copied())
            .unwrap_or("")
    }

    fn slot(&self, channel: ProbeId) -> Option<usize> {
        self.setup.channels.iter().position(|&id| id == channel)
    }

    pub fn elapsed_ns(&self) -> Option<u64> {
        self.trigger_ns.map(|t| t - self.armed_ns)
    }

    pub fn recording(&self) -> bool {
        matches!(self.phase, Phase::Armed | Phase::Triggered)
    }

    pub fn next_due(&self) -> Option<u64> {
        self.recording().then_some(self.next_ns)
    }

    pub fn edge(&self) -> Option<(Edge, f64)> {
        match (self.phase, self.setup.trigger) {
            (Phase::Armed, Trigger::Edge { edge, level }) => Some((edge, level)),
            _ => None,
        }
    }

    pub fn samples(&self) -> Vec<&Sample> {
        self.before.iter().chain(self.after.iter()).collect()
    }

    pub fn len(&self) -> usize {
        self.before.len() + self.after.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn trigger_sample(&self) -> Option<&Sample> {
        self.trigger_ns.and_then(|_| self.after.first())
    }

    pub(crate) fn located(&mut self, time_ns: u64, values: Vec<f64>) {
        self.fire(time_ns, values);
    }

    pub(crate) fn label(&mut self, units: Vec<&'static str>) {
        self.units = units;
    }

    pub(crate) fn at(&mut self, time_ns: u64, circuit: u64) {
        self.at_ns = time_ns;
        self.circuit = Some(circuit);
    }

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

    fn gaps(&self) -> Vec<(u64, u64)> {
        let samples = self.samples();
        samples
            .windows(2)
            .filter(|pair| pair[1].time_ns.saturating_sub(pair[0].time_ns) > self.setup.period_ns)
            .map(|pair| (pair[0].time_ns, pair[1].time_ns))
            .collect()
    }

    pub fn events(&self) -> Vec<Event> {
        let level = self.setup.trigger.level();
        let samples = self.samples();
        let mut out = Vec::new();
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

    pub fn checkpoint(&self) -> CaptureCheckpoint {
        CaptureCheckpoint(self.clone())
    }

    pub fn restore(&mut self, checkpoint: &CaptureCheckpoint) -> Result<(), SetupError> {
        if checkpoint.0.circuit != self.circuit {
            return Err(SetupError::OtherCircuit);
        }
        *self = checkpoint.0.clone();
        Ok(())
    }
}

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
        assert!(coarse.points.iter().any(|p| p.max == 10.));
        assert!(fine.points.iter().any(|p| p.max == 10. && p.min == 10.));
        assert_eq!(coarse.sample_interval_ns, fine.sample_interval_ns);
        assert_eq!(coarse.gaps, fine.gaps);
        assert!(coarse.clipped.is_empty() && fine.clipped.is_empty());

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
