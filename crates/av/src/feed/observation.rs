use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use super::FrameRef;

pub const REMEMBERED: usize = 64;

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SensorRef {
    pub occurrence: String,
    pub unit: Option<String>,
}

impl SensorRef {
    pub fn occurrence(occurrence: &str) -> SensorRef {
        SensorRef {
            occurrence: occurrence.into(),
            unit: None,
        }
    }

    pub fn with_unit(mut self, unit: &str) -> SensorRef {
        self.unit = Some(unit.into());
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Capture {
    pub device_ns: u64,
    pub monotonic_ns: u64,
    pub offset_ns: i64,
    pub drift_ppm: f64,
    pub error_ns: u64,
}

impl Capture {
    pub const UNBOUNDED: u64 = u64::MAX;

    pub fn local(monotonic_ns: u64, error_ns: u64) -> Capture {
        Capture {
            device_ns: monotonic_ns,
            monotonic_ns,
            offset_ns: 0,
            drift_ppm: 0.0,
            error_ns,
        }
    }

    pub fn unbounded(device_ns: u64, monotonic_ns: u64) -> Capture {
        Capture {
            device_ns,
            monotonic_ns,
            offset_ns: i64::try_from(monotonic_ns)
                .unwrap_or(i64::MAX)
                .saturating_sub(i64::try_from(device_ns).unwrap_or(i64::MAX)),
            drift_ppm: 0.0,
            error_ns: Capture::UNBOUNDED,
        }
    }

    pub fn unbounded_because(&self) -> Option<&'static str> {
        if self.error_ns == Capture::UNBOUNDED {
            return Some("the device declares no bound on its timestamp error");
        }
        if !self.drift_ppm.is_finite() {
            return Some("the drift bound is not a finite number");
        }
        if self.monotonic_ns == 0 && self.device_ns != 0 {
            return Some("the capture was never mapped into the receiver's monotonic clock");
        }
        None
    }

    pub fn earliest_ns(&self) -> u64 {
        self.monotonic_ns.saturating_sub(self.error_ns)
    }

    pub fn latest_ns(&self) -> u64 {
        self.monotonic_ns.saturating_add(self.error_ns)
    }

    pub fn age_interval_ns(&self, now_ns: u64) -> (u64, u64) {
        let age = now_ns.saturating_sub(self.monotonic_ns);
        (
            age.saturating_sub(self.error_ns),
            age.saturating_add(self.error_ns),
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Validity {
    pub from_ns: u64,
    pub to_ns: u64,
}

impl Validity {
    pub fn spanning(from_ns: u64, span_ns: u64) -> Validity {
        Validity {
            from_ns,
            to_ns: from_ns.saturating_add(span_ns),
        }
    }

    pub fn holds(&self, lo: u64, hi: u64) -> bool {
        self.from_ns <= lo && hi <= self.to_ns && self.from_ns <= self.to_ns
    }

    pub fn for_capture(captured: &Capture, limit_ns: u64) -> Validity {
        Validity::spanning(
            captured.earliest_ns(),
            captured.error_ns.saturating_mul(2).saturating_add(limit_ns),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Usable {
    Yes,
    Stale { age_ns: u64, limit_ns: u64 },
    Unbounded(&'static str),
    ClockReset,
    SequenceReversed,
    Revoked,
}

impl Usable {
    pub fn admitted(&self) -> bool {
        matches!(self, Usable::Yes)
    }

    pub fn reason(&self) -> String {
        match self {
            Usable::Yes => "admitted: the whole age interval lies inside the window".into(),
            Usable::Stale { age_ns, limit_ns } => format!(
                "stale: up to {} ms old, past the {} ms limit",
                age_ns / 1_000_000,
                limit_ns / 1_000_000
            ),
            Usable::Unbounded(why) => format!("unusable for control: {why}"),
            Usable::ClockReset => {
                "unusable for control: the device clock mapping was reset".into()
            }
            Usable::SequenceReversed => {
                "unusable for control: the sequence went backwards".into()
            }
            Usable::Revoked => "unusable: the scope was revoked".into(),
        }
    }
}

pub fn admit(obs: &Capture, now_ns: u64, window: &Validity, limit_ns: u64) -> Usable {
    if let Some(why) = obs.unbounded_because() {
        return Usable::Unbounded(why);
    }
    if obs.monotonic_ns > now_ns {
        return Usable::ClockReset;
    }
    let (_, oldest) = obs.age_interval_ns(now_ns);
    if oldest > limit_ns {
        return Usable::Stale {
            age_ns: oldest,
            limit_ns,
        };
    }
    if !window.holds(obs.earliest_ns(), obs.latest_ns()) {
        return Usable::Stale {
            age_ns: oldest,
            limit_ns,
        };
    }
    Usable::Yes
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Origin {
    Live,
    Replay { recording: String },
    Simulated,
}

impl Origin {
    pub fn name(&self) -> &'static str {
        match self {
            Origin::Live => "live",
            Origin::Replay { .. } => "replay",
            Origin::Simulated => "simulated",
        }
    }
}

pub fn consumers_reached(origin: Origin) -> usize {
    match origin {
        Origin::Live => 1,
        Origin::Replay { .. } | Origin::Simulated => 0,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reading {
    Frame(FrameRef),
    Temperature(f64),
    Airflow(f64),
    Inertial([f64; 6]),
    Counts(f64),
}

impl Reading {
    pub fn unit(&self) -> &'static str {
        match self {
            Reading::Frame(_) => "frame",
            Reading::Temperature(_) => "K",
            Reading::Airflow(_) => "m³/s",
            Reading::Inertial(_) => "m/s², rad/s",
            Reading::Counts(_) => "counts",
        }
    }

    pub fn spatial(&self) -> bool {
        matches!(self, Reading::Frame(_) | Reading::Inertial(_))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Observation<T> {
    pub sensor: SensorRef,
    pub installation: String,
    pub calibration: String,
    pub sequence: u64,
    pub captured: Capture,
    pub validity: Validity,
    pub origin: Origin,
    pub value: T,
}

impl<T> Observation<T> {
    pub fn usable(&self, now_ns: u64, limit_ns: u64) -> Usable {
        admit(&self.captured, now_ns, &self.validity, limit_ns)
    }

    pub fn map<U>(self, value: U) -> Observation<U> {
        Observation {
            sensor: self.sensor,
            installation: self.installation,
            calibration: self.calibration,
            sequence: self.sequence,
            captured: self.captured,
            validity: self.validity,
            origin: self.origin,
            value,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Admission {
    scope: Scope,
    generation: u64,
    last_sequence: Option<u64>,
    highest_seen: Option<u64>,
    refusal: Option<Usable>,
    recorded: BTreeMap<u64, Capture>,
    reset_seen: bool,
}

impl Admission {
    pub fn new(scope: Scope) -> Admission {
        Admission {
            scope,
            generation: generation(scope),
            last_sequence: None,
            highest_seen: None,
            refusal: None,
            recorded: BTreeMap::new(),
            reset_seen: false,
        }
    }

    pub fn scope(&self) -> Scope {
        self.scope
    }

    pub fn reset_seen(&self) -> bool {
        self.reset_seen
    }

    pub fn last_sequence(&self) -> Option<u64> {
        self.last_sequence
    }

    pub fn recorded(&self, sequence: u64) -> Option<Capture> {
        self.recorded.get(&sequence).copied()
    }

    pub fn admit<T>(
        &mut self,
        obs: &Observation<T>,
        now_ns: u64,
        window: &Validity,
        limit_ns: u64,
    ) -> Usable {
        if self.generation != generation(self.scope) {
            return Usable::Revoked;
        }
        if self.highest_seen.is_some_and(|high| obs.sequence < high) {
            return Usable::SequenceReversed;
        }
        if self.highest_seen != Some(obs.sequence) {
            self.highest_seen = Some(obs.sequence);
            self.refusal = None;
        }
        if let Some(reason) = &self.refusal {
            return reason.clone();
        }
        if let Some(why) = obs.captured.unbounded_because() {
            if !self.recorded.contains_key(&obs.sequence) {
                self.refusal = Some(Usable::Unbounded(why));
            }
            return Usable::Unbounded(why);
        }
        if let Some(stored) = self.recorded.get(&obs.sequence).copied() {
            return admit(&stored, now_ns, window, limit_ns);
        }
        let behind = self
            .recorded
            .values()
            .any(|seen| obs.captured.monotonic_ns.saturating_add(1) < seen.monotonic_ns);
        if behind || obs.captured.monotonic_ns > now_ns {
            self.reset_seen = true;
            self.refusal = Some(Usable::ClockReset);
            return Usable::ClockReset;
        }
        let verdict = admit(&obs.captured, now_ns, window, limit_ns);
        self.record(obs.sequence, obs.captured);
        if verdict.admitted() {
            self.last_sequence = Some(obs.sequence);
        }
        verdict
    }

    fn record(&mut self, sequence: u64, capture: Capture) {
        self.recorded.insert(sequence, capture);
        while self.recorded.len() > REMEMBERED {
            let Some(oldest) = self.recorded.keys().next().copied() else {
                break;
            };
            self.recorded.remove(&oldest);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Scope {
    Capture,
    View,
    Record,
    Inspect,
    Control,
}

impl Scope {
    pub const ALL: [Scope; 5] = [
        Scope::Capture,
        Scope::View,
        Scope::Record,
        Scope::Inspect,
        Scope::Control,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Scope::Capture => "capture",
            Scope::View => "view",
            Scope::Record => "record",
            Scope::Inspect => "inspect",
            Scope::Control => "control",
        }
    }

    fn slot(self) -> usize {
        match self {
            Scope::Capture => 0,
            Scope::View => 1,
            Scope::Record => 2,
            Scope::Inspect => 3,
            Scope::Control => 4,
        }
    }
}

struct Counters {
    live: Mutex<usize>,
    generation: AtomicU64,
}

impl Counters {
    const NEW: Counters = Counters {
        live: Mutex::new(0),
        generation: AtomicU64::new(0),
    };

    fn live(&self) -> std::sync::MutexGuard<'_, usize> {
        self.live.lock().unwrap_or_else(|e| e.into_inner())
    }
}

static SCOPES: [Counters; 5] = [const { Counters::NEW }; 5];
static DROPPED: AtomicUsize = AtomicUsize::new(0);

fn generation(scope: Scope) -> u64 {
    SCOPES[scope.slot()].generation.load(Ordering::SeqCst)
}

#[derive(Debug)]
pub struct Lease {
    scope: Scope,
    generation: u64,
    sensor: SensorRef,
    buffer: Option<Arc<Vec<u8>>>,
}

impl Lease {
    pub fn take(scope: Scope, sensor: SensorRef, buffer: Option<Arc<Vec<u8>>>) -> Option<Lease> {
        let counters = &SCOPES[scope.slot()];
        let generation = counters.generation.load(Ordering::SeqCst);
        let mut live = counters.live();
        if counters.generation.load(Ordering::SeqCst) != generation {
            return None;
        }
        *live = live.checked_add(1)?;
        Some(Lease {
            scope,
            generation,
            sensor,
            buffer,
        })
    }

    pub fn scope(&self) -> Scope {
        self.scope
    }

    pub fn sensor(&self) -> &SensorRef {
        &self.sensor
    }

    pub fn current(&self) -> bool {
        self.generation == generation(self.scope)
    }

    pub fn bytes(&self) -> Option<&[u8]> {
        self.current()
            .then(|| self.buffer.as_deref().map(Vec::as_slice))
            .flatten()
    }

    pub fn release(self) {
        drop(self);
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let counters = &SCOPES[self.scope.slot()];
        {
            let mut live = counters.live();
            if self.generation == counters.generation.load(Ordering::SeqCst) {
                *live -= 1;
            }
        }
        if let Some(buffer) = self.buffer.take()
            && Arc::strong_count(&buffer) == 1
        {
            drop(buffer);
            DROPPED.fetch_add(1, Ordering::SeqCst);
        }
    }
}

pub fn outstanding() -> usize {
    Scope::ALL
        .into_iter()
        .map(outstanding_in)
        .fold(0usize, usize::saturating_add)
}

pub fn outstanding_in(scope: Scope) -> usize {
    *SCOPES[scope.slot()].live()
}

pub fn revoke(scope: Scope) {
    let counters = &SCOPES[scope.slot()];
    let mut live = counters.live();
    counters.generation.fetch_add(1, Ordering::SeqCst);
    *live = 0;
}

pub fn frames_dropped() -> usize {
    DROPPED.load(Ordering::SeqCst)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LensCalibration {
    pub camera: String,
    pub revision: String,
}

impl LensCalibration {
    pub fn owned_by(&self, camera: &str) -> bool {
        self.camera == camera
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MountPose {
    pub installation: String,
    pub transform: [[f64; 4]; 4],
    pub checked_against: Vec<[f64; 3]>,
    pub worst_m: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReferencePoint {
    pub base: [f64; 3],
    pub observed: [f64; 3],
}

fn minus(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn norm(a: [f64; 3]) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

impl MountPose {
    pub const MIN_POINTS: usize = 3;
    pub const MIN_SPAN_M2: f64 = 1e-6;

    pub fn unchecked(installation: &str, transform: [[f64; 4]; 4]) -> MountPose {
        MountPose {
            installation: installation.into(),
            transform,
            checked_against: Vec::new(),
            worst_m: None,
        }
    }

    pub fn owned_by(&self, installation: &str) -> bool {
        self.installation == installation
    }

    pub fn supplies_spatial(&self) -> bool {
        self.checked_against.len() >= Self::MIN_POINTS && self.worst_m.is_some()
    }

    pub fn to_base(&self, point: [f64; 3]) -> [f64; 3] {
        let t = &self.transform;
        std::array::from_fn(|row| {
            t[row][0] * point[0] + t[row][1] * point[1] + t[row][2] * point[2] + t[row][3]
        })
    }

    pub fn verify(&mut self, points: &[ReferencePoint], tolerance_m: f64) -> Result<f64, String> {
        self.invalidate();
        if !tolerance_m.is_finite() || tolerance_m <= 0.0 {
            return Err("A pose check needs a positive tolerance".into());
        }
        let t = &self.transform;
        if t[3] != [0.0, 0.0, 0.0, 1.0] || t.iter().flatten().any(|value| !value.is_finite()) {
            return Err("The camera-to-base pose is not a rigid transform".into());
        }
        for a in 0..3 {
            for b in 0..3 {
                let dot: f64 = (0..3).map(|k| t[k][a] * t[k][b]).sum();
                if (dot - if a == b { 1.0 } else { 0.0 }).abs() > 1e-6 {
                    return Err("The camera-to-base pose is not a rigid transform".into());
                }
            }
        }
        if points.len() < Self::MIN_POINTS {
            return Err(format!(
                "A pose check needs at least {} independent reference points; {} were measured",
                Self::MIN_POINTS,
                points.len()
            ));
        }
        let spans = points.iter().enumerate().any(|(i, a)| {
            points.iter().enumerate().skip(i + 1).any(|(j, b)| {
                points.iter().skip(j + 1).any(|c| {
                    norm(cross(minus(b.base, a.base), minus(c.base, a.base))) / 2.0
                        > Self::MIN_SPAN_M2
                })
            })
        });
        if !spans {
            return Err(
                "The reference points are collinear, so they cannot fix the rotation about their line"
                    .into(),
            );
        }
        let mut worst: f64 = 0.0;
        for (index, point) in points.iter().enumerate() {
            let miss = norm(minus(self.to_base(point.observed), point.base));
            if !miss.is_finite() || miss > tolerance_m {
                return Err(format!(
                    "Reference point {} lands {:.1} mm from its surveyed position; the limit is {:.1} mm",
                    index + 1,
                    miss * 1000.0,
                    tolerance_m * 1000.0
                ));
            }
            worst = worst.max(miss);
        }
        self.checked_against = points.iter().map(|point| point.base).collect();
        self.worst_m = Some(worst);
        Ok(worst)
    }

    pub fn invalidate(&mut self) {
        self.checked_against.clear();
        self.worst_m = None;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    MountMoved { installation: String },
    LensChanged { camera: String },
    CameraExchanged { camera: String },
    SurfaceMoved { installation: String },
}

pub fn invalidate_on(change: Change) -> Vec<&'static str> {
    match change {
        Change::MountMoved { .. } => vec![
            "camera-to-base",
            "camera-to-installation",
            "surface mapping",
            "spatial observations",
        ],
        Change::LensChanged { .. } => vec![
            "lens distortion",
            "camera intrinsics",
            "camera-to-base",
            "surface mapping",
        ],
        Change::CameraExchanged { .. } => vec![
            "lens calibration",
            "lens distortion",
            "camera intrinsics",
            "camera-to-base",
            "camera-to-installation",
            "surface mapping",
            "spatial observations",
        ],
        Change::SurfaceMoved { .. } => vec!["surface mapping"],
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Retention {
    pub authorized: bool,
    pub reason: String,
}

impl Retention {
    pub fn refused(reason: &str) -> Retention {
        Retention {
            authorized: false,
            reason: reason.into(),
        }
    }

    pub fn authorized(reason: &str) -> Retention {
        Retention {
            authorized: true,
            reason: reason.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Raw {
    pub samples: Vec<f64>,
    pub correction: Vec<(f64, f64)>,
    pub unit: String,
    pub uncertainty: f64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Withheld {
    pub reason: String,
}

pub fn preserve(raw: Raw, retention: &Retention) -> Result<Raw, Withheld> {
    if retention.authorized {
        Ok(raw)
    } else {
        Err(Withheld {
            reason: retention.reason.clone(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Requirement {
    pub unit: String,
    pub installation: String,
    pub max_age_ns: u64,
    pub origin: Origin,
    pub last_sequence: Option<u64>,
    pub now_ns: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Accept,
    Duplicate,
    Stale { age_ns: u64, limit_ns: u64 },
    WrongUnit { expected: String, found: String },
    UnboundSession { expected: String, found: String },
    NotLive { origin: Origin },
    Unusable(Usable),
}

impl Verdict {
    pub fn word(&self) -> &'static str {
        match self {
            Verdict::Accept => "accept",
            Verdict::Duplicate => "duplicate",
            Verdict::Stale { .. } => "stale",
            Verdict::WrongUnit { .. } => "wrong_unit",
            Verdict::UnboundSession { .. } => "unbound_session",
            Verdict::NotLive { .. } => "not_live",
            Verdict::Unusable(_) => "unusable",
        }
    }
}

pub fn verdict<T>(obs: &Observation<T>, need: &Requirement) -> Verdict {
    let found = obs.sensor.unit.clone().unwrap_or_default();
    if found != need.unit {
        return Verdict::WrongUnit {
            expected: need.unit.clone(),
            found,
        };
    }
    if obs.installation != need.installation {
        return Verdict::UnboundSession {
            expected: need.installation.clone(),
            found: obs.installation.clone(),
        };
    }
    if obs.origin != need.origin {
        return Verdict::NotLive {
            origin: obs.origin.clone(),
        };
    }
    if need.last_sequence.is_some_and(|last| obs.sequence <= last) {
        return Verdict::Duplicate;
    }
    match admit(&obs.captured, need.now_ns, &obs.validity, need.max_age_ns) {
        Usable::Yes => Verdict::Accept,
        Usable::Stale { age_ns, limit_ns } => Verdict::Stale { age_ns, limit_ns },
        other => Verdict::Unusable(other),
    }
}

pub fn qualifies<T>(obs: &Observation<T>, need: &Requirement) -> bool {
    matches!(verdict(obs, need), Verdict::Accept)
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeviceAction {
    pub device: String,
    pub sequence: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoAction {}

pub trait Consumer {
    type Action;

    fn act(&self, obs: &Observation<Reading>) -> Option<Self::Action>;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReplayConsumer;

impl Consumer for ReplayConsumer {
    type Action = NoAction;

    fn act(&self, _obs: &Observation<Reading>) -> Option<NoAction> {
        None
    }
}

impl ReplayConsumer {
    pub fn accept<T>(&self, obs: &Observation<T>) -> Replayed {
        Replayed {
            sequence: obs.sequence,
            consumers_reached: consumers_reached(obs.origin.clone()),
            device_actions: 0,
            karma_grants: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Replayed {
    pub sequence: u64,
    pub consumers_reached: usize,
    pub device_actions: usize,
    pub karma_grants: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveConsumer {
    pub device: String,
    pub requirement: Requirement,
}

impl Consumer for LiveConsumer {
    type Action = DeviceAction;

    fn act(&self, obs: &Observation<Reading>) -> Option<DeviceAction> {
        qualifies(obs, &self.requirement).then(|| DeviceAction {
            device: self.device.clone(),
            sequence: obs.sequence,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    fn capture(age_ms: u64, error_ms: u64, now_ns: u64) -> Capture {
        Capture::local(now_ns.saturating_sub(age_ms * MS), error_ms * MS)
    }

    #[test]
    fn the_whole_age_interval_decides_not_its_midpoint() {
        let now = 10_000 * MS;
        let window = Validity {
            from_ns: 0,
            to_ns: now,
        };
        assert_eq!(admit(&capture(90, 5, now), now, &window, 100 * MS), Usable::Yes);
        assert_eq!(
            admit(&capture(98, 5, now), now, &window, 100 * MS),
            Usable::Stale {
                age_ns: 103 * MS,
                limit_ns: 100 * MS,
            }
        );
    }

    #[test]
    fn a_capture_with_no_bound_is_never_assumed_fresh() {
        let now = 10_000 * MS;
        let window = Validity {
            from_ns: 0,
            to_ns: now,
        };
        let unbounded = Capture::unbounded(1_000, now - 10 * MS);
        assert!(matches!(
            admit(&unbounded, now, &window, 100 * MS),
            Usable::Unbounded(_)
        ));
    }

    #[test]
    fn revoking_one_scope_leaves_the_others_standing() {
        revoke(Scope::Inspect);
        let held = Lease::take(Scope::Inspect, SensorRef::occurrence("head"), None)
            .expect("a fresh scope grants a lease");
        assert_eq!(outstanding_in(Scope::Inspect), 1);
        revoke(Scope::Inspect);
        assert_eq!(outstanding_in(Scope::Inspect), 0);
        assert!(!held.current());
        let again = Lease::take(Scope::Inspect, SensorRef::occurrence("new head"), None).unwrap();
        held.release();
        assert_eq!(outstanding_in(Scope::Inspect), 1);
        again.release();
        assert_eq!(outstanding_in(Scope::Inspect), 0);
    }
}
