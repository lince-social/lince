//! Leased observations with their identity, timing and validity (Ailuros 16 "A Workspace on the
//! table": `institute/trails/final/ailuros/16-sensing.lingua`, "Required for mobility"; the rehearsal
//! rows of Ailuros 03 `bench_replay`).
//!
//! ```text
//!  a sensor occurrence (a camera, a thermometer, an airflow probe, an inertial unit)
//!      │  device capture time, sequence, raw value
//!      ▼
//!  the receiver's clock mapping ── offset, drift and timestamp error bounded ──► Capture
//!      │
//!      ▼
//!  Observation<Reading> ── sensor, installation, calibration revision, sequence, validity ──►
//!      │                   admit(): the WHOLE age interval inside the consumer's window
//!      ├── Usable::Yes ──────────────► a control consumer
//!      └── Stale / Unbounded / ClockReset / SequenceReversed / Revoked ──► withheld, with a
//!                                                                         reason
//! ```
//!
//! Three rules this module exists to keep:
//!
//! 1. **The whole interval, not the midpoint.** [`admit`] compares `age + error_ns` against the
//!    consumer's limit. At a 100 ms limit a capture 90 ms old with a 5 ms bound is admitted
//!    (95 ≤ 100) and one 98 ms old with the same bound is withheld (103 > 100). Taking the
//!    midpoint would admit the second and hand a control loop a reading up to 103 ms old.
//! 2. **No bound is not freshness.** A capture whose timestamp error is
//!    [`Capture::UNBOUNDED`], whose drift bound is not a finite number, or that was never
//!    mapped into the receiver's clock is [`Usable::Unbounded`] — never assumed fresh.
//! 3. **A replayed observation acts on nothing.** [`ReplayConsumer`] implements [`Consumer`]
//!    with `Action = `[`NoAction`], an uninhabited type: no value of it exists, so a replay
//!    consumer cannot name a device action at all. [`consumers_reached`] is zero for
//!    [`Origin::Replay`].
//!
//! Leases here are not [`super::decode::Lease`], the pool surface a decoded frame lives on.
//! An [`Lease`] of this module is one authorized *use* of an observation in one [`Scope`]:
//! capture, viewing, recording, external inspection and input control are separate, and
//! [`revoke`] ends one scope without touching the others. Dropping a lease drops the transient
//! bytes it held and counts them in [`frames_dropped`]: a frame's last authorized use ending is
//! what discards it.
//!
//! Times are nanoseconds. The receiver's monotonic clock is this process's
//! ([`lince_wire::time::now_ns`]); a device clock is the device's own.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use super::FrameRef;

/// How many past sequences a consumer remembers, so that receiving an old frame again can be
/// answered with the capture time already recorded for it.
pub const REMEMBERED: usize = 64;

/// The sensor occurrence a reading comes from: the placement in the assembly (05) and, once the
/// device is identified (14–15), the unit standing in it. The occurrence is the thing observed;
/// the unit is replaceable, and a replacement never inherits its predecessor's calibration.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SensorRef {
    pub occurrence: String,
    pub unit: Option<String>,
}

impl SensorRef {
    /// An occurrence with no unit bound to it yet.
    pub fn occurrence(occurrence: &str) -> SensorRef {
        SensorRef {
            occurrence: occurrence.into(),
            unit: None,
        }
    }

    /// The same occurrence with `unit` standing in it.
    pub fn with_unit(mut self, unit: &str) -> SensorRef {
        self.unit = Some(unit.into());
        self
    }
}

/// The capture instant mapped into the receiver's monotonic clock, with its bounds.
///
/// `device_ns` is the device's own stamp, `monotonic_ns` the same instant on the receiver's
/// clock, `offset_ns` the mapping applied (`monotonic_ns − device_ns`), `drift_ppm` the bound on
/// how fast that offset moves and `error_ns` the bound on the whole timestamp: the device's
/// timestamp quantum, the one-way delay spread and the drift accumulated since the mapping was
/// fitted, together.
///
/// Receiving an old frame again leaves its capture time unchanged: a repeat is answered from
/// [`Admission::recorded`], never re-stamped with the arrival that repeated it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Capture {
    pub device_ns: u64,
    pub monotonic_ns: u64,
    pub offset_ns: i64,
    pub drift_ppm: f64,
    pub error_ns: u64,
}

impl Capture {
    /// The value `error_ns` takes when nothing bounds the timestamp error. A capture carrying it
    /// is never admitted for control: a reading with no bounds is unusable, never assumed fresh.
    pub const UNBOUNDED: u64 = u64::MAX;

    /// A capture already on the receiver's clock, with a symmetric bound: the simplest case,
    /// where the device and the receiver are the same machine.
    pub fn local(monotonic_ns: u64, error_ns: u64) -> Capture {
        Capture {
            device_ns: monotonic_ns,
            monotonic_ns,
            offset_ns: 0,
            drift_ppm: 0.0,
            error_ns,
        }
    }

    /// A capture with no bound on its timestamp error, for a device that declares none.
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

    /// Why this capture has no usable bounds, if it has none.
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

    /// The earliest the capture can have happened on the receiver's clock.
    pub fn earliest_ns(&self) -> u64 {
        self.monotonic_ns.saturating_sub(self.error_ns)
    }

    /// The latest the capture can have happened on the receiver's clock.
    pub fn latest_ns(&self) -> u64 {
        self.monotonic_ns.saturating_add(self.error_ns)
    }

    /// The estimated age interval at `now_ns`: `(youngest, oldest)` in nanoseconds. The oldest
    /// end is what a freshness limit is compared against.
    pub fn age_interval_ns(&self, now_ns: u64) -> (u64, u64) {
        let age = now_ns.saturating_sub(self.monotonic_ns);
        (
            age.saturating_sub(self.error_ns),
            age.saturating_add(self.error_ns),
        )
    }
}

/// The interval in which the observation is admissible, on the receiver's monotonic clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Validity {
    pub from_ns: u64,
    pub to_ns: u64,
}

impl Validity {
    /// A window opening at `from_ns` and lasting `span_ns`.
    pub fn spanning(from_ns: u64, span_ns: u64) -> Validity {
        Validity {
            from_ns,
            to_ns: from_ns.saturating_add(span_ns),
        }
    }

    /// Whether the closed interval `[lo, hi]` lies wholly inside this window.
    pub fn holds(&self, lo: u64, hi: u64) -> bool {
        self.from_ns <= lo && hi <= self.to_ns && self.from_ns <= self.to_ns
    }

    /// The window a capture is admissible in for a consumer whose freshness limit is
    /// `limit_ns`: from the earliest the capture can have happened, for the whole bound on
    /// either side and the limit after it. The rule [`super::Feeds::observe`] gives a frame, for
    /// any capture: a capture with no bound gets a window with no end, and is still refused by
    /// [`admit`] for having none.
    pub fn for_capture(captured: &Capture, limit_ns: u64) -> Validity {
        Validity::spanning(
            captured.earliest_ns(),
            captured.error_ns.saturating_mul(2).saturating_add(limit_ns),
        )
    }
}

/// Whether a consumer may use an observation, and when it may not, why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Usable {
    Yes,
    /// The oldest end of the age interval is past the consumer's limit.
    Stale { age_ns: u64, limit_ns: u64 },
    /// Nothing bounds the capture time, so nothing says the reading is fresh.
    Unbounded(&'static str),
    /// The capture stands ahead of the receiver's own monotonic clock, or behind a capture
    /// already received: the mapping was reset under it.
    ClockReset,
    /// The sequence went backwards: an older reading arrived after a newer one.
    SequenceReversed,
    /// The scope this observation would be used in was revoked.
    Revoked,
}

impl Usable {
    /// Whether a control consumer may act on it.
    pub fn admitted(&self) -> bool {
        matches!(self, Usable::Yes)
    }

    /// Why, in one line, for the viewer beside the feed.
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

/// Decides whether a capture may be used at `now_ns` by a consumer whose window is `window` and
/// whose freshness limit is `limit_ns`.
///
/// **The whole estimated age interval must lie within the window**, not its midpoint: the test
/// is `age + error_ns ≤ limit_ns` and `window.holds(earliest, latest)`. At `limit_ns` of 100 ms,
/// 90 ± 5 ms is admitted because 95 ≤ 100 and 98 ± 5 ms is withheld because 103 > 100.
///
/// This function is stateless, so it answers [`Usable::Yes`], [`Usable::Stale`],
/// [`Usable::Unbounded`] and [`Usable::ClockReset`]. [`Usable::SequenceReversed`] and
/// [`Usable::Revoked`] need the per-consumer memory of [`Admission`], which wraps this.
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

/// Where an observation came from. On every observation, because a live reading, a recorded
/// sample and a generated one are different things and must stay different (03).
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

/// How many live consumers an observation of this origin may reach.
///
/// Zero for [`Origin::Replay`]: a replayed observation reaches no live consumer and performs no
/// device action. Replay is routed to [`ReplayConsumer`], which has no action path at all.
pub fn consumers_reached(origin: Origin) -> usize {
    match origin {
        Origin::Live => 1,
        Origin::Replay { .. } | Origin::Simulated => 0,
    }
}

/// One reading, whatever the sensor is: a camera alongside temperature, airflow and inertial
/// readings on the same path (16 "Support a camera alongside temperature, airflow and inertial
/// readings").
#[derive(Clone, Debug, PartialEq)]
pub enum Reading {
    /// A permitted, expiring reference to one decoded frame; never its pixels.
    Frame(FrameRef),
    /// Kelvin.
    Temperature(f64),
    /// Cubic metres a second.
    Airflow(f64),
    /// Three accelerations (m/s²) then three rates (rad/s), in the sensor's frame.
    Inertial([f64; 6]),
    /// A decimal with no physical unit, as a head sends it before any correction gives it one:
    /// the ESP32-C3 head's raw ADC counts.
    Counts(f64),
}

impl Reading {
    /// The unit a consumer reads it in.
    pub fn unit(&self) -> &'static str {
        match self {
            Reading::Frame(_) => "frame",
            Reading::Temperature(_) => "K",
            Reading::Airflow(_) => "m³/s",
            Reading::Inertial(_) => "m/s², rad/s",
            Reading::Counts(_) => "counts",
        }
    }

    /// Whether the reading is spatial, so that a mount pose must be checked before it is
    /// supplied ([`MountPose::supplies_spatial`]).
    pub fn spatial(&self) -> bool {
        matches!(self, Reading::Frame(_) | Reading::Inertial(_))
    }
}

/// One observation and everything needed to decide whether a consumer may use it. A reading with
/// no bounds is unusable for control, never assumed fresh.
#[derive(Clone, Debug, PartialEq)]
pub struct Observation<T> {
    pub sensor: SensorRef,
    /// The installation the sensor is mounted on, whose pose the spatial transforms belong to,
    /// and the session the unit is bound to it under. Rebinding to a new session changes it, so
    /// a delayed message from the old session is refused rather than accepted late.
    pub installation: String,
    /// The calibration revision the reading was taken under.
    pub calibration: String,
    pub sequence: u64,
    pub captured: Capture,
    pub validity: Validity,
    /// Live, replayed or generated. A replayed observation reaches no live consumer.
    pub origin: Origin,
    pub value: T,
}

impl<T> Observation<T> {
    /// Whether this observation may be used at `now_ns` under `limit_ns`, by the stateless rule.
    pub fn usable(&self, now_ns: u64, limit_ns: u64) -> Usable {
        admit(&self.captured, now_ns, &self.validity, limit_ns)
    }

    /// The observation with its value replaced, keeping all of its identity and timing.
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

/// The per-consumer memory the stateless [`admit`] cannot hold: the last sequence and capture
/// seen, so a clock reset, a reversed sequence and a repeated frame are recognised, and whether
/// the consumer's scope is still granted.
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
    /// A consumer admitting observations in `scope`, having seen nothing.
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

    /// Whether a clock reset has been seen since this consumer opened.
    pub fn reset_seen(&self) -> bool {
        self.reset_seen
    }

    /// The highest sequence admitted so far.
    pub fn last_sequence(&self) -> Option<u64> {
        self.last_sequence
    }

    /// The capture time already recorded for `sequence`. **Receiving an old frame again leaves
    /// its capture time unchanged**: the stored capture comes back, never the arrival that
    /// repeated it.
    pub fn recorded(&self, sequence: u64) -> Option<Capture> {
        self.recorded.get(&sequence).copied()
    }

    /// Admits one observation, or says why it may not be used. A repeat of a sequence already
    /// seen is answered against the capture recorded then, so a delayed duplicate cannot make an
    /// old reading look fresh.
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
        // A repeated display of the newest sample keeps the original age.
        // A delayed older sample is a reversal even while still cached.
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

/// What an authorized use of an observation is for. Capture, viewing, recording, external
/// inspection and input control are separate scopes: revoking one leaves the others standing, so
/// input can be withdrawn while viewing continues (16 "Revoke input while viewing continues").
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Scope {
    /// Opening the sensor and taking frames from it.
    Capture,
    /// Showing them on the ordinary display.
    View,
    /// Keeping them under `evidence/`.
    Record,
    /// Handing them to something outside the Cell.
    Inspect,
    /// Driving Workspace input from them.
    Control,
}

impl Scope {
    /// Every scope, in order.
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

/// One scope's process-wide counters: how many leases of the current generation are out, and
/// which generation that is. Revoking bumps the generation and zeroes the count at once, so a
/// lease issued before it is no longer current and no longer counted.
struct Counters {
    // Serialize generation changes with every count update. Reads of the
    // generation on the frame path still need just the atomic load.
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
/// Transient buffers discarded because their last authorized use ended.
static DROPPED: AtomicUsize = AtomicUsize::new(0);

fn generation(scope: Scope) -> u64 {
    SCOPES[scope.slot()].generation.load(Ordering::SeqCst)
}

/// One authorized use of an observation, in one [`Scope`]. While it is held the transient bytes
/// it names are kept; releasing it, dropping it, or revoking its scope ends that authorization,
/// and the bytes go with the last one ([`frames_dropped`]).
///
/// Not [`super::decode::Lease`]: that one holds a surface in the decode pool. This one holds the
/// *permission*, and the two are released independently.
#[derive(Debug)]
pub struct Lease {
    scope: Scope,
    generation: u64,
    sensor: SensorRef,
    /// The transient bytes this use authorizes, dropped with the lease.
    buffer: Option<Arc<Vec<u8>>>,
}

impl Lease {
    /// Takes a lease in `scope` for `sensor`, holding `buffer` until its last authorized use
    /// ends. A concurrent revocation can invalidate the request before it takes effect.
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

    /// Whether this lease is still of its scope's current generation. A revoked lease is not,
    /// and nothing may be read through it.
    pub fn current(&self) -> bool {
        self.generation == generation(self.scope)
    }

    /// The bytes this use authorizes, while it is still current.
    pub fn bytes(&self) -> Option<&[u8]> {
        self.current()
            .then(|| self.buffer.as_deref().map(Vec::as_slice))
            .flatten()
    }

    /// Gives the lease back. The transient bytes go with it.
    pub fn release(self) {
        drop(self);
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let counters = &SCOPES[self.scope.slot()];
        // Only a lease of the current generation is counted; a revoked one was already
        // discounted by `revoke`, and must not take the count below zero.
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

/// Leases of every scope still outstanding in this process.
pub fn outstanding() -> usize {
    Scope::ALL
        .into_iter()
        .map(outstanding_in)
        .fold(0usize, usize::saturating_add)
}

/// Leases of `scope` still outstanding in this process.
pub fn outstanding_in(scope: Scope) -> usize {
    *SCOPES[scope.slot()].live()
}

/// Ends every authorized use in `scope`. Afterwards [`outstanding_in`] is zero for it,
/// [`Lease::current`] is false for every lease issued before, and nothing can be read through
/// one; the other scopes are untouched.
pub fn revoke(scope: Scope) {
    let counters = &SCOPES[scope.slot()];
    let mut live = counters.live();
    counters.generation.fetch_add(1, Ordering::SeqCst);
    *live = 0;
}

/// Transient buffers discarded in this process because their last authorized use ended.
pub fn frames_dropped() -> usize {
    DROPPED.load(Ordering::SeqCst)
}

/// A lens calibration, which stays with its camera: the unit, not the mounting. Exchanging the
/// camera invalidates it, and the replacement never inherits it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LensCalibration {
    pub camera: String,
    pub revision: String,
}

impl LensCalibration {
    /// Whether this calibration belongs to `camera`.
    pub fn owned_by(&self, camera: &str) -> bool {
        self.camera == camera
    }
}

/// A mounting pose, which stays with the observed installation: the frame from 05, not the
/// camera. `transform` is camera-to-base, row-major, metres; `checked_against` holds the surveyed
/// base-frame positions of the independent reference points it was last verified at, and
/// `worst_m` the largest distance one of them landed from its survey.
///
/// **No spatial observation is supplied until the new camera-to-base pose is verified**:
/// [`supplies_spatial`](MountPose::supplies_spatial) is false until [`verify`](MountPose::verify)
/// has carried at least three non-collinear observed points through the transform onto their
/// surveyed positions within tolerance.
#[derive(Clone, Debug, PartialEq)]
pub struct MountPose {
    pub installation: String,
    pub transform: [[f64; 4]; 4],
    pub checked_against: Vec<[f64; 3]>,
    pub worst_m: Option<f64>,
}

/// One independent reference point: where it was surveyed in the base frame and where the camera
/// observed it, in the camera frame.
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
    /// Reference points a verification needs: three non-collinear points fix all six degrees of
    /// freedom of a rigid pose.
    pub const MIN_POINTS: usize = 3;
    /// The least area, in square metres, three points must span to count as non-collinear.
    pub const MIN_SPAN_M2: f64 = 1e-6;

    /// A pose that has not been checked yet: it supplies no spatial observation.
    pub fn unchecked(installation: &str, transform: [[f64; 4]; 4]) -> MountPose {
        MountPose {
            installation: installation.into(),
            transform,
            checked_against: Vec::new(),
            worst_m: None,
        }
    }

    /// Whether this pose belongs to `installation`.
    pub fn owned_by(&self, installation: &str) -> bool {
        self.installation == installation
    }

    /// Whether spatial observations may be supplied through this pose. False until the pose has
    /// been verified at independent reference points.
    pub fn supplies_spatial(&self) -> bool {
        self.checked_against.len() >= Self::MIN_POINTS && self.worst_m.is_some()
    }

    /// Carries `point`, in the camera frame, into the base frame.
    pub fn to_base(&self, point: [f64; 3]) -> [f64; 3] {
        let t = &self.transform;
        std::array::from_fn(|row| {
            t[row][0] * point[0] + t[row][1] * point[1] + t[row][2] * point[2] + t[row][3]
        })
    }

    /// Verifies the camera-to-base pose at independent reference points. The transform must be
    /// rigid, the points at least [`MIN_POINTS`](Self::MIN_POINTS) and not collinear, and every
    /// observed point carried through the transform must land within `tolerance_m` of its
    /// survey. A failed verification leaves the pose unverified and names the point that failed.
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

    /// Drops every check: the pose must be verified again before spatial observations resume.
    pub fn invalidate(&mut self) {
        self.checked_against.clear();
        self.worst_m = None;
    }
}

/// What happened to the sensing chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// The mounting moved: the installation's pose no longer holds.
    MountMoved { installation: String },
    /// The lens or its configuration changed on the same camera.
    LensChanged { camera: String },
    /// The camera unit was exchanged for another.
    CameraExchanged { camera: String },
    /// The working surface the projection is registered to moved.
    SurfaceMoved { installation: String },
}

/// Which transforms a change invalidates, by name. Every name returned must be measured again
/// before the transforms that depend on it are used.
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

/// Whether raw readings, correction curves, units and uncertainty may be kept, and on whose
/// say-so. Retention is never implied by having the data: it is this decision, with its reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Retention {
    pub authorized: bool,
    pub reason: String,
}

impl Retention {
    /// Retention refused, with the reason to show.
    pub fn refused(reason: &str) -> Retention {
        Retention {
            authorized: false,
            reason: reason.into(),
        }
    }

    /// Retention authorized, with the consent it rests on.
    pub fn authorized(reason: &str) -> Retention {
        Retention {
            authorized: true,
            reason: reason.into(),
        }
    }
}

/// What a calibration keeps beside a reading: the samples as they came, the correction curve
/// applied, the unit and the uncertainty.
#[derive(Clone, Debug, PartialEq)]
pub struct Raw {
    pub samples: Vec<f64>,
    /// Correction curve as `(reading, corrected)` pairs, in `unit`.
    pub correction: Vec<(f64, f64)>,
    pub unit: String,
    /// One standard uncertainty, in `unit`.
    pub uncertainty: f64,
}

/// Why nothing was kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Withheld {
    pub reason: String,
}

/// Keeps `raw` only where retention is authorized. Unauthorized, nothing is kept and the
/// recorded reason comes back instead: the caller has no second path to the samples.
pub fn preserve(raw: Raw, retention: &Retention) -> Result<Raw, Withheld> {
    if retention.authorized {
        Ok(raw)
    } else {
        Err(Withheld {
            reason: retention.reason.clone(),
        })
    }
}

/// What a consumer needs of an observation before it will use it (the `bench_replay` rehearsal
/// of Ailuros 03: unit, session, sequence and freshness, on one exact clock).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Requirement {
    /// The bound unit. An observation from another unit is the wrong unit.
    pub unit: String,
    /// The placement and its session binding, as [`Observation::installation`] carries it.
    /// Rebinding the placement to a new session changes it, which is how a delayed message from
    /// the old session is refused rather than accepted late.
    pub installation: String,
    /// The freshness limit, nanoseconds.
    pub max_age_ns: u64,
    /// The origin the consumer takes. A live consumer takes [`Origin::Live`] alone.
    pub origin: Origin,
    /// The highest sequence accepted so far, `None` before the first. A sequence at or below it
    /// is a duplicate.
    pub last_sequence: Option<u64>,
    /// When the consumer is asking, on the receiver's monotonic clock.
    pub now_ns: u64,
}

/// Why an observation does or does not meet a [`Requirement`], in the words the rehearsal uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Accept,
    /// A sequence already accepted.
    Duplicate,
    Stale { age_ns: u64, limit_ns: u64 },
    WrongUnit { expected: String, found: String },
    UnboundSession { expected: String, found: String },
    /// The origin is not the one this consumer takes.
    NotLive { origin: Origin },
    /// Admissible in identity, but its timing cannot be used.
    Unusable(Usable),
}

impl Verdict {
    /// The rehearsal's word for it.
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

/// Decides one observation against one requirement, naming the reason.
///
/// Identity first, then timing: a reading from the wrong unit or an unbound session is refused
/// on identity alone, so a stale reading from the wrong unit is still reported as the wrong
/// unit. The freshness test is the midpoint-free one of [`admit`].
///
/// Only the observation's identity and timing are read, never its value, so a recorded row with no
/// payload ([`super::recording`]) is decided by the same rule as a live frame.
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

/// Whether an observation meets a requirement. Exactly [`Verdict::Accept`], nothing else.
pub fn qualifies<T>(obs: &Observation<T>, need: &Requirement) -> bool {
    matches!(verdict(obs, need), Verdict::Accept)
}

/// An action a consumer may ask a device for. Reaching one requires a device grant, which only
/// the live consumer carries.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceAction {
    pub device: String,
    pub sequence: u64,
}

/// An action no value of which exists. It is the replay consumer's action type, so a replay
/// consumer cannot name a device action at all — not because a check refuses it, but because the
/// type is uninhabited and `Option<NoAction>` can only ever be `None`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoAction {}

/// What a consumer may do with an observation.
pub trait Consumer {
    /// The action this consumer can ask a device for. [`NoAction`] means none exists.
    type Action;

    /// Takes one observation. The returned action, if any, is the only thing that may reach a
    /// device.
    fn act(&self, obs: &Observation<Reading>) -> Option<Self::Action>;
}

/// The consumer a replay is routed to, with no device or Karma action grants (03 "Route replay
/// into a separate consumer with no device or Karma action grants").
///
/// A unit struct, so it holds no grant; its [`Consumer::Action`] is [`NoAction`], so it has no
/// method that can act. Replay can never enable a live output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReplayConsumer;

impl Consumer for ReplayConsumer {
    type Action = NoAction;

    /// Always `None`: `NoAction` is uninhabited, so no other answer can be written.
    fn act(&self, _obs: &Observation<Reading>) -> Option<NoAction> {
        None
    }
}

impl ReplayConsumer {
    /// Takes one replayed observation and records what it reached: nothing.
    pub fn accept<T>(&self, obs: &Observation<T>) -> Replayed {
        Replayed {
            sequence: obs.sequence,
            consumers_reached: consumers_reached(obs.origin.clone()),
            device_actions: 0,
            karma_grants: 0,
        }
    }
}

/// What a replayed observation reached. Every count is zero, and no field names a handle through
/// which anything could be reached later.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Replayed {
    pub sequence: u64,
    pub consumers_reached: usize,
    pub device_actions: usize,
    pub karma_grants: usize,
}

/// The consumer a live binding is resolved to: it carries a device grant, so it can act.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveConsumer {
    pub device: String,
    pub requirement: Requirement,
}

impl Consumer for LiveConsumer {
    type Action = DeviceAction;

    /// An action only for an observation that meets the requirement; a replayed or simulated one
    /// never does, because [`Requirement::origin`] of a live consumer is [`Origin::Live`].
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

    /// 16: "With a synthetic freshness limit of 100 ms, accept 90 ± 5 ms and withhold 98 ± 5 ms
    /// from the controller." The whole interval: 90 + 5 = 95 ≤ 100, 98 + 5 = 103 > 100.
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
