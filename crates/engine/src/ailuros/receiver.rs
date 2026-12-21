// non-lean-yet
//! The enrolled device's receiver: its transport settings, and the receiver-side timing it puts
//! beside each reading (Ailuros 16 "Map device capture times into the receiver's monotonic
//! clock. Bound offset, drift and timestamp error").
//!
//! **The wire is unchanged.** `/ailuros/readings` still carries `audience, device, key_epoch,
//! signal, sequence, issued_at, value, signature`, unknown fields are still refused, the body is
//! still capped, and the signature is still ECDSA P-256 + SHA-256 over the same eight
//! newline-terminated lines (`crates/engine/src/signal_endpoints.rs`). Nothing here is signed and
//! nothing here is sent: [`Mapping`] derives the capture instant, its offset, its drift and its
//! error on this side of the wire alone, from the arrival the receiver already observes.
//!
//! What that costs is worth stating plainly: `issued_at` is Unix **seconds**, so a reading timed
//! only by it carries a 500 ms timestamp error ([`Mapping::READINGS_QUANTUM_NS`]) and can never
//! meet a 100 ms control window. A device that needs control freshness must stamp finer; the
//! camera wire's `captured_at` is milliseconds ([`Mapping::PICTURE_QUANTUM_NS`]) and does.

use crate::{Engine, EngineError, signal_streams::invalid};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const NAMESPACE: &str = "lince.ailuros";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub enabled: bool,
    pub iroh: bool,
    pub https: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            iroh: true,
            https: false,
        }
    }
}

impl Settings {
    pub fn parse(value: serde_json::Value) -> Result<Self, EngineError> {
        let settings: Self = serde_json::from_value(value)
            .map_err(|_| invalid("Invalid hardware receiver settings"))?;
        if settings.enabled && !settings.iroh && !settings.https {
            return Err(invalid("Choose a hardware receiver transport"));
        }
        Ok(settings)
    }
}

impl Engine {
    pub async fn ailuros_receiver_settings(&self) -> Result<Settings, EngineError> {
        match store::cells::config(&self.store.pool, NAMESPACE).await? {
            Some(value) => Settings::parse(value),
            None => Ok(Settings::default()),
        }
    }
}

/// One reading's capture instant on the receiver's monotonic clock, with its bounds. Receiver
/// metadata: not signed, not sent, and no part of the request format.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    /// The device's own stamp, nanoseconds (`issued_at` seconds scaled, or a finer stamp).
    pub device_ns: u64,
    /// The same instant on the receiver's monotonic clock.
    pub monotonic_ns: u64,
    /// The mapping applied: `monotonic_ns − device_ns` at the least observed delay.
    pub offset_ns: i64,
    /// The bound on how fast that offset moves, parts per million.
    pub drift_ppm: f64,
    /// The bound on the whole timestamp: half the device's timestamp quantum, the observed
    /// offset spread and accumulated drift, widened to include the wire
    /// timestamp's full causal interval on arrival.
    pub error_ns: u64,
}

impl Timing {
    /// The earliest the capture can have happened on the receiver's clock.
    pub fn earliest_ns(&self) -> u64 {
        self.monotonic_ns.saturating_sub(self.error_ns)
    }

    /// The latest the capture can have happened on the receiver's clock.
    pub fn latest_ns(&self) -> u64 {
        self.monotonic_ns.saturating_add(self.error_ns)
    }

    /// The oldest the reading can be at `now_ns`. A consumer compares **this** against its
    /// freshness limit, not the midpoint: a midpoint test would admit a reading up to
    /// `error_ns` older than the limit allows.
    pub fn oldest_age_ns(&self, now_ns: u64) -> u64 {
        now_ns
            .saturating_sub(self.monotonic_ns)
            .saturating_add(self.error_ns)
    }
}

/// The interval a reading is admissible in, on the receiver's monotonic clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub from_ns: u64,
    pub to_ns: u64,
}

/// Where a reading's sequence stands against the ones already received.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    /// Higher than every sequence seen: a new reading.
    Advanced,
    /// The most recent sequence again, with the original capture time.
    Repeated,
    /// Lower than a sequence already received: unusable for control.
    Reversed,
}

/// How many captures one device's mapping remembers, so a repeat can be answered from the
/// capture recorded for it.
pub const REMEMBERED: usize = 64;

/// One device's clock mapped into the receiver's monotonic clock.
///
/// The offset is fitted at the **least** observed delay, which is the only part of a one-way
/// delay that is not noise; the spread of the offsets around it bounds the rest. Drift is the
/// slope of the offset over the device time between the least-delay sample and the latest.
#[derive(Clone, Debug)]
pub struct Mapping {
    quantum_ns: u64,
    least: Option<(u64, i64)>,
    latest: Option<(u64, i64)>,
    spread_ns: u64,
    highest: Option<i64>,
    reset_sequence: Option<i64>,
    captures: BTreeMap<i64, Timing>,
    reset_seen: bool,
    resets: u64,
}

impl Mapping {
    /// `issued_at` is Unix seconds, so a reading timed by it alone is only placed to within half
    /// a second.
    pub const READINGS_QUANTUM_NS: u64 = 1_000_000_000;
    /// The camera wire's `captured_at` is milliseconds.
    pub const PICTURE_QUANTUM_NS: u64 = 1_000_000;
    /// How far a device stamp may fall behind one already seen before the mapping is treated as
    /// reset rather than as jitter: two quanta.
    pub const RESET_SLACK: u64 = 2;

    /// A mapping for a device whose stamps are quantized to `quantum_ns`.
    pub fn with_quantum(quantum_ns: u64) -> Mapping {
        Mapping {
            quantum_ns: quantum_ns.max(1),
            least: None,
            latest: None,
            spread_ns: 0,
            highest: None,
            reset_sequence: None,
            captures: BTreeMap::new(),
            reset_seen: false,
            resets: 0,
        }
    }

    /// A mapping for `/ailuros/readings`, whose `issued_at` is Unix seconds.
    pub fn readings() -> Mapping {
        Mapping::with_quantum(Mapping::READINGS_QUANTUM_NS)
    }

    /// A mapping for the camera wire, whose `captured_at` is milliseconds.
    pub fn pictures() -> Mapping {
        Mapping::with_quantum(Mapping::PICTURE_QUANTUM_NS)
    }

    /// Whether the device's clock has been seen to go backwards since this mapping opened.
    pub fn reset_seen(&self) -> bool {
        self.reset_seen
    }

    /// The capture already recorded for `sequence`, if the mapping has seen it.
    pub fn recorded(&self, sequence: i64) -> Option<Timing> {
        self.captures.get(&sequence).copied()
    }

    fn recall(&self, sequence: i64) -> Option<Received> {
        Some(Received {
            timing: self.recorded(sequence)?,
            order: if self.highest == Some(sequence) { Order::Repeated } else { Order::Reversed },
            clock_reset: self.reset_sequence == Some(sequence),
        })
    }

    /// Forgets the fit: the next arrival starts a new one. Called when the device's clock is
    /// seen to go backwards, and after a key epoch resets the request sequence.
    pub fn reset(&mut self) {
        self.least = None;
        self.latest = None;
        self.spread_ns = 0;
        self.highest = None;
        self.reset_sequence = None;
        self.captures.clear();
        self.reset_seen = true;
        self.resets = self.resets.saturating_add(1);
    }

    /// How many times the fit was restarted, so a caller can tell which arrival restarted it.
    pub fn resets(&self) -> u64 {
        self.resets
    }

    /// Folds one arrival into the fit and returns the capture instant it implies. Does not
    /// record it against a sequence; [`Mapping::capture`] does that.
    pub fn observe(&mut self, device_ns: u64, monotonic_ns: u64) -> Timing {
        if self
            .latest
            .is_some_and(|(seen, _)| device_ns.saturating_add(self.slack()) < seen)
        {
            self.reset();
        }
        let offset = i64::try_from(monotonic_ns)
            .unwrap_or(i64::MAX)
            .saturating_sub(i64::try_from(device_ns).unwrap_or(i64::MAX));
        // Moving the least-delay endpoint widens the interval by the
        // improvement. Keep the old upper endpoint in the new fit.
        match self.least {
            Some((_, best)) if offset >= best => {
                self.spread_ns = self.spread_ns.max(offset.abs_diff(best));
            }
            previous => {
                if let Some((_, best)) = previous {
                    self.spread_ns = self.spread_ns.saturating_add(best.abs_diff(offset));
                }
                self.least = Some((device_ns, offset));
            }
        }
        self.latest = Some((device_ns, offset));
        self.map(device_ns, monotonic_ns)
    }

    /// The capture instant `device_ns` maps to, under the fit as it stands. A capture is never
    /// placed after the arrival that carried it: the receiver's clock cannot run behind it.
    pub fn map(&self, device_ns: u64, monotonic_ns: u64) -> Timing {
        let (fitted_at, offset) = self.least.unwrap_or((device_ns, 0));
        let (drift_ppm, drift_ns) = self.drift(device_ns.abs_diff(fitted_at));
        let mapped = i64::try_from(device_ns)
            .unwrap_or(i64::MAX)
            .saturating_add(offset)
            .max(0);
        let mapped = u64::try_from(mapped).unwrap_or(0).min(monotonic_ns);
        Timing {
            device_ns,
            monotonic_ns: mapped,
            offset_ns: offset,
            drift_ppm,
            error_ns: self.quantum_ns.div_ceil(2)
                .saturating_add(self.spread_ns)
                .saturating_add(drift_ns),
        }
    }

    /// Folds one arrival in and records it against its sequence.
    ///
    /// A known sequence keeps its capture time. Only a repeat of the latest sequence
    /// is [`Order::Repeated`]. Anything lower is [`Order::Reversed`] even in the cache.
    pub fn capture(
        &mut self,
        sequence: i64,
        device_ns: u64,
        monotonic_ns: u64,
    ) -> (Order, Timing) {
        if let Some(received) = self.recall(sequence) {
            return (received.order, received.timing);
        }
        if self.highest.is_some_and(|highest| sequence < highest) {
            return (Order::Reversed, self.map(device_ns, monotonic_ns));
        }
        let before = self.resets;
        let timing = self.observe(device_ns, monotonic_ns);
        if self.resets != before {
            self.reset_sequence = Some(sequence);
        }
        self.captures.insert(sequence, timing);
        while self.captures.len() > REMEMBERED {
            let Some(oldest) = self.captures.keys().next().copied() else {
                break;
            };
            self.captures.remove(&oldest);
        }
        self.highest = Some(self.highest.map_or(sequence, |h| h.max(sequence)));
        (Order::Advanced, timing)
    }

    /// One-way fitting cannot distinguish a constant delay from clock
    /// offset. Include the interval implied by the device's Unix stamp as
    /// well as the fit. The stamp counts completed seconds or milliseconds,
    /// so its whole bucket, up to arrival, matters. This can only widen an
    /// error bound. Never refresh an old sequence with a later clock read.
    fn include_wire_time(
        &mut self,
        sequence: i64,
        timing: &mut Timing,
        before: u64,
        wall: Option<u64>,
        after: u64,
    ) {
        let bound = wall
            .filter(|_| before <= after && timing.device_ns > 0)
            .and_then(|now| now.checked_sub(timing.device_ns))
            .map(|age| {
                // Bracket the wall sample by two monotonic reads. Work in
                // ages so a frame can predate the start of this process.
                let oldest = age.saturating_sub(before.saturating_sub(timing.monotonic_ns));
                let youngest = after
                    .saturating_sub(timing.monotonic_ns)
                    .saturating_sub(age.saturating_sub(self.quantum_ns));
                oldest.max(youngest)
            })
            .unwrap_or(u64::MAX);
        timing.error_ns = timing.error_ns.max(bound);
        self.captures.insert(sequence, *timing);
    }

    /// The window a reading of `timing` is admissible in: it opens at the earliest the capture
    /// can have happened and lasts `span_ns` past the latest, so the bound is wholly inside it.
    pub fn window(&self, timing: &Timing, span_ns: u64) -> Window {
        Window {
            from_ns: timing.earliest_ns(),
            to_ns: timing.latest_ns().saturating_add(span_ns),
        }
    }

    fn slack(&self) -> u64 {
        self.quantum_ns.saturating_mul(Mapping::RESET_SLACK)
    }

    fn drift(&self, elapsed_ns: u64) -> (f64, u64) {
        let (Some((fitted_at, best)), Some((at, offset))) = (self.least, self.latest) else {
            return (0.0, 0);
        };
        let span = at.abs_diff(fitted_at);
        if span == 0 {
            return (0.0, 0);
        }
        let moved = offset.abs_diff(best);
        let bound = (u128::from(moved) * u128::from(elapsed_ns)).div_ceil(u128::from(span));
        (moved as f64 / span as f64 * 1e6, u64::try_from(bound).unwrap_or(u64::MAX))
    }
}

/// What the receiver puts beside one reading it accepted on `/ailuros/readings`. Receiver
/// metadata: not signed, not sent and no part of the request format.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Received {
    pub order: Order,
    pub timing: Timing,
    /// This arrival found the device clock behind one already seen and restarted the fit.
    pub clock_reset: bool,
}

impl Received {
    /// Why the reading may not feed a control decision whatever its age, or `None`.
    pub fn unusable_for_control(&self) -> Option<&'static str> {
        if self.clock_reset {
            Some(
                "unusable for control: the device clock went backwards, so its mapping into the \
                 receiver's clock was restarted",
            )
        } else if self.order == Order::Reversed {
            Some("unusable for control: its sequence is below one already received")
        } else if !self.timing.drift_ppm.is_finite() || self.timing.error_ns == u64::MAX {
            Some("unusable for control: no finite clock bound")
        } else {
            None
        }
    }

    /// Whether a consumer whose freshness limit is `limit_ns` may use the reading at `now_ns`:
    /// the whole estimated age interval must lie within the limit, not only its midpoint.
    pub fn fresh_for(&self, now_ns: u64, limit_ns: u64) -> Result<(), String> {
        if let Some(reason) = self.unusable_for_control() {
            return Err(reason.into());
        }
        if self.timing.monotonic_ns > now_ns {
            return Err("unusable for control: capture is ahead of the receiver clock".into());
        }
        let oldest = self.timing.oldest_age_ns(now_ns);
        if oldest > limit_ns {
            return Err(format!(
                "unusable for control: the reading may be {} ms old (± {} ms) and the limit is {} ms",
                oldest / 1_000_000,
                self.timing.error_ns / 1_000_000,
                limit_ns / 1_000_000
            ));
        }
        Ok(())
    }

    /// The timing [`Received::json`] keeps in a reading's fact payload, read back; `None` when
    /// the record holds no whole timing (a reading accepted before the receiver timed readings).
    pub fn timing_of(record: &serde_json::Value) -> Option<Timing> {
        Some(Timing {
            device_ns: record.get("device_ns")?.as_u64()?,
            monotonic_ns: record.get("captured_ns")?.as_u64()?,
            offset_ns: record.get("offset_ns")?.as_i64()?,
            drift_ppm: record.get("drift_ppm")?.as_f64()?,
            error_ns: record.get("error_ns")?.as_u64()?,
        })
    }

    /// The receiver's record of the reading, kept beside it in the fact payload.
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "order": match self.order {
                Order::Advanced => "advanced",
                Order::Repeated => "repeated",
                Order::Reversed => "reversed",
            },
            "device_ns": self.timing.device_ns,
            "captured_ns": self.timing.monotonic_ns,
            "offset_ns": self.timing.offset_ns,
            "drift_ppm": self.timing.drift_ppm,
            "error_ns": self.timing.error_ns,
            "control": self.unusable_for_control(),
        })
    }
}

/// Why a reading whose record holds no capture time may not feed a control decision.
pub const NO_CAPTURE: &str =
    "unusable for control: the receiver placed no capture time, so nothing bounds its age";

/// Why a reading timed by an earlier run of the receiver may not feed a control decision: its
/// capture lies on that run's monotonic clock, which this run's does not continue.
pub const ANOTHER_RUN: &str = "unusable for control: an earlier run of this Cell's receiver timed \
                               it, and this run's clock does not continue that one's";

/// The receiver's monotonic clock and one [`Mapping`] per enrolled endpoint, held for the
/// engine's life. A new key epoch starts a new mapping, because the device restarts its
/// sequence with it.
///
/// **Its clock is this run's alone.** A capture time kept in a reading's record is a point on
/// the clock of the run that placed it, so the record names that run ([`Receiver::record`]) and
/// a later run reads no capture time from it ([`Receiver::placed`]).
pub struct Receiver {
    origin: std::time::Instant,
    /// This run of the clock, named in every record it keeps.
    run: String,
    endpoints: std::sync::Mutex<BTreeMap<String, (i64, Mapping)>>,
}

impl Default for Receiver {
    fn default() -> Self {
        Self {
            origin: std::time::Instant::now(),
            run: nucleus::new_uid("clock"),
            endpoints: std::sync::Mutex::new(BTreeMap::new()),
        }
    }
}

impl Receiver {
    /// The receiver's record of `received`, kept beside the reading in its fact payload: the
    /// timing of [`Received::json`] and the run of the clock it lies on.
    pub fn record(&self, received: &Received) -> serde_json::Value {
        let mut record = received.json();
        record["clock"] = serde_json::Value::from(self.run.as_str());
        record
    }

    /// The capture a kept record places on this run's clock, or why it places none: the record
    /// holds no whole timing ([`NO_CAPTURE`]), or another run of the clock placed it
    /// ([`ANOTHER_RUN`]), so its capture time means nothing on this one.
    pub fn placed(&self, record: &serde_json::Value) -> Result<Timing, &'static str> {
        if record.get("clock").and_then(serde_json::Value::as_str) != Some(self.run.as_str()) {
            return Err(ANOTHER_RUN);
        }
        Received::timing_of(record).ok_or(NO_CAPTURE)
    }

    /// The receiver's monotonic clock, nanoseconds. Under a deterministic execution (a
    /// simulation or a test) it is that execution's clock, so a replayed run maps the same way.
    pub fn now_ns(&self) -> u64 {
        match nucleus::execution::current() {
            Some(execution) => {
                u64::try_from(execution.now().timestamp_millis()).unwrap_or(0).saturating_mul(1_000_000)
            }
            None => u64::try_from(self.origin.elapsed().as_nanos()).unwrap_or(u64::MAX),
        }
    }

    /// Map one arrival of `endpoint`'s reading `sequence`, stamped `issued_at` Unix seconds,
    /// into the receiver's clock now.
    pub fn receive(&self, endpoint: &str, epoch: i64, sequence: i64, issued_at: i64) -> Received {
        let device_ns = u64::try_from(issued_at)
            .unwrap_or(0)
            .saturating_mul(Mapping::READINGS_QUANTUM_NS);
        self.arrive(endpoint.to_owned(), Mapping::readings, epoch, sequence, device_ns)
    }

    /// Map one arrival of `device`'s camera frame `sequence`, stamped `captured_at` Unix
    /// milliseconds on the device, into the receiver's clock now (Ailuros 03: the receiver
    /// supplies the session with the frame's timing). Pictures keep a mapping of their own,
    /// because their stamps are a thousand times finer than a reading's.
    pub fn receive_picture(
        &self,
        device: &str,
        epoch: i64,
        sequence: u64,
        captured_at: i64,
    ) -> Received {
        let device_ns = u64::try_from(captured_at)
            .unwrap_or(0)
            .saturating_mul(Mapping::PICTURE_QUANTUM_NS);
        self.arrive(
            format!("picture:{device}"),
            Mapping::pictures,
            epoch,
            i64::try_from(sequence).unwrap_or(i64::MAX),
            device_ns,
        )
    }

    /// The capture already recorded for `device`'s camera frame `sequence` under key epoch
    /// `epoch`, as [`Receiver::receive_picture`] placed it on arrival, or `None` when this
    /// receiver has not timed it (or no longer remembers it, past [`REMEMBERED`]). Asking leaves
    /// the mapping as it is: a frame read again keeps the capture time it arrived with.
    pub fn recorded_picture(&self, device: &str, epoch: i64, sequence: u64) -> Option<Received> {
        let endpoints = self
            .endpoints
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (fitted, mapping) = endpoints.get(&format!("picture:{device}"))?;
        if *fitted != epoch {
            return None;
        }
        mapping.recall(i64::try_from(sequence).ok()?)
    }

    fn arrive(
        &self,
        key: String,
        fresh: fn() -> Mapping,
        epoch: i64,
        sequence: i64,
        device_ns: u64,
    ) -> Received {
        let arrival_ns = self.now_ns();
        let wall_ns = nucleus::execution::now()
            .timestamp_nanos_opt()
            .and_then(|t| u64::try_from(t).ok());
        let after_ns = self.now_ns();
        let mut endpoints = self
            .endpoints
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = endpoints.entry(key).or_insert_with(|| (epoch, fresh()));
        if entry.0 != epoch {
            *entry = (epoch, fresh());
        }
        let (order, mut timing) = entry.1.capture(sequence, device_ns, arrival_ns);
        if order == Order::Advanced {
            entry.1.include_wire_time(sequence, &mut timing, arrival_ns, wall_ns, after_ns);
        }
        Received {
            order,
            timing,
            clock_reset: entry.1.reset_sequence == Some(sequence),
        }
    }
}

/// Who sent one camera frame and where its capture lies on the receiver's clock: what the
/// authenticated Ailuros ingress puts beside the frame for the session that shows it (Ailuros
/// 03). Set by the receiver alone, never read from the frame's own metadata.
#[derive(Clone, Debug, PartialEq)]
pub struct Sourced {
    /// The enrolled device whose key signed the stream.
    pub device: String,
    /// The key epoch it signed under.
    pub key_epoch: i64,
    pub received: Received,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// One receiver, its own clock under a deterministic execution: a key epoch starts a fresh
    /// mapping, a backwards stamp is named as a clock reset for that arrival only, and a repeat
    /// keeps the capture recorded for it.
    #[test]
    fn the_receiver_keeps_one_mapping_per_endpoint_and_names_the_arrival_that_reset_it() {
        let clock = nucleus::execution::Execution::new([3; 32], 1_900_000_000_250).unwrap();
        clock.with(|| {
            let receiver = Receiver::default();
            assert_eq!(receiver.now_ns(), 1_900_000_000_250 * 1_000_000);
            let first = receiver.receive("a", 1, 1, 1_900_000_000);
            assert_eq!(first.order, Order::Advanced);
            assert_eq!(first.timing.offset_ns, 250_000_000);
            assert_eq!(first.timing.error_ns, 500_000_000);
            assert_eq!(first.unusable_for_control(), None);
            assert!(
                first
                    .fresh_for(receiver.now_ns(), 100_000_000)
                    .unwrap_err()
                    .contains("the limit is 100 ms")
            );
            first.fresh_for(receiver.now_ns(), 1_000_000_000).unwrap();

            clock.set_time(1_900_000_002_250).unwrap();
            let repeat = receiver.receive("a", 1, 1, 1_900_000_000);
            assert_eq!(repeat.order, Order::Repeated);
            assert_eq!(repeat.timing, first.timing, "a repeat keeps its capture time");
            clock.set_time(1_900_000_004_250).unwrap();
            let back = receiver.receive("a", 1, 2, 1_899_999_990);
            assert!(back.clock_reset);
            assert!(back.unusable_for_control().unwrap().contains("went backwards"));
            clock.set_time(1_900_000_006_250).unwrap();
            let next = receiver.receive("a", 1, 3, 1_899_999_992);
            assert!(!next.clock_reset, "only the arrival that reset the fit is marked");
            let again = receiver.receive("a", 1, 2, 1_899_999_992);
            assert_eq!(again.order, Order::Reversed, "sequence 2 arrived after sequence 3");
            assert_eq!(again.timing, back.timing, "the reset frame keeps its original time");
            assert!(again.clock_reset && again.unusable_for_control().is_some());
            let lower = receiver.receive("a", 1, 1, 1_899_999_992);
            assert_eq!(lower.order, Order::Reversed);
            assert!(lower.unusable_for_control().unwrap().contains("sequence"));

            // A new key epoch restarts the sequence with a fresh fit, which is not a reset.
            let epoch = receiver.receive("a", 2, 1, 1_900_000_006);
            assert_eq!(epoch.order, Order::Advanced);
            assert!(!epoch.clock_reset);
            // Another endpoint has its own mapping.
            assert_eq!(receiver.receive("b", 1, 1, 1_900_000_006).order, Order::Advanced);
            assert_eq!(epoch.json()["control"], json!(null));
            assert_eq!(back.json()["order"], json!("advanced"));
        });
    }

    /// Ailuros 16, "Map device capture times into the receiver's monotonic clock ... On clock
    /// reset, missing bounds or sequence reversal mark the observation unusable for control and
    /// explain why": a kept record places its capture only on the run of the clock that made it.
    /// Another run (the Cell started again) reads no capture time from it, and a record with no
    /// whole timing places none, each with its reason.
    #[test]
    fn a_kept_capture_time_is_read_only_on_the_run_of_the_clock_that_placed_it() {
        let clock = nucleus::execution::Execution::new([4; 32], 1_900_000_000_250).unwrap();
        clock.with(|| {
            let this = Receiver::default();
            let earlier = Receiver::default();
            assert_ne!(this.run, earlier.run, "every run names its own clock");
            let received = this.receive("a", 1, 1, 1_900_000_000);
            let record = this.record(&received);
            assert_eq!(record["clock"], json!(this.run));
            assert_eq!(record["captured_ns"], json!(1_900_000_000_250_u64 * 1_000_000));
            assert_eq!(this.placed(&record), Ok(received.timing));

            assert_eq!(earlier.placed(&record), Err(ANOTHER_RUN));
            // A record kept before records named their run is on no clock this run knows.
            assert_eq!(this.placed(&received.json()), Err(ANOTHER_RUN));
            let mut partial = record.clone();
            partial.as_object_mut().unwrap().remove("error_ns");
            assert_eq!(this.placed(&partial), Err(NO_CAPTURE));
            assert!(ANOTHER_RUN.starts_with("unusable for control"));
            assert!(NO_CAPTURE.starts_with("unusable for control"));
        });
    }

    #[test]
    fn receiver_settings_default_disabled_and_refuse_unknown_or_unusable_options() {
        assert!(!Settings::default().enabled);
        assert_eq!(Settings::parse(json!({})).unwrap(), Settings::default());
        assert!(Settings::parse(json!({"enabled":true})).unwrap().iroh);
        for value in [
            json!({"enabled":"true"}),
            json!({"shell":"anything"}),
            json!({"enabled":true,"iroh":false,"https":false}),
            json!(null),
        ] {
            assert!(Settings::parse(value).is_err());
        }
    }

    const MS: u64 = 1_000_000;

    #[test]
    fn a_better_clock_fit_keeps_the_full_spread_of_earlier_arrivals() {
        // Reference extrema come from the three offsets, independently of
        // the order in which the receiver fitted them.
        for delays in [[14, 10, 11], [11, 14, 10], [10, 11, 14], [14, 11, 10]] {
            let mut fit = Mapping::pictures();
            for (i, delay) in delays.into_iter().enumerate() {
                let at = (1000 + i as u64 * 100) * MS;
                fit.observe(at, at + delay * MS);
            }
            assert_eq!(fit.spread_ns, 4 * MS);
            let t = fit.map(1300 * MS, 1315 * MS);
            assert_eq!(t.offset_ns, 10 * MS as i64);
            assert!(t.error_ns >= 4_500_000);
            let live = Received { order: Order::Advanced, timing: t, clock_reset: false };
            assert!(live.fresh_for(t.monotonic_ns + 96 * MS, 100 * MS).is_err());
            assert!(live.fresh_for(t.monotonic_ns - 1, 100 * MS).is_err());
            fit.reset();
            assert_eq!(fit.observe(10 * MS, 11 * MS).error_ns, 500_000);
        }
        // A fractional nanosecond of drift or quantisation rounds outward.
        let mut fine = Mapping::with_quantum(3);
        assert_eq!(fine.observe(30, 32).error_ns, 2);
        fine.observe(33, 36);
        assert_eq!(fine.map(34, 40).error_ns, 2 + 1 + 2);
        let mut bad = Received {
            order: Order::Advanced, timing: fine.map(34, 40), clock_reset: false,
        };
        bad.timing.drift_ppm = f64::NAN;
        assert!(bad.fresh_for(40, 100 * MS).is_err());
    }

    /// A millisecond-stamped device: the capture lands on the receiver's clock at the least
    /// observed delay, bounded by half the millisecond quantum plus the delay spread.
    #[test]
    fn device_captures_map_into_the_receivers_monotonic_clock_with_bounds() {
        let mut mapping = Mapping::pictures();
        // Arrivals 10 ms, 14 ms and 11 ms after each stamp: the least delay is 10 ms.
        let first = mapping.observe(1_000 * MS, 1_010 * MS);
        assert_eq!(first.offset_ns, 10 * MS as i64);
        mapping.observe(1_100 * MS, 1_114 * MS);
        let third = mapping.observe(1_200 * MS, 1_211 * MS);
        assert_eq!(third.monotonic_ns, 1_210 * MS, "the least-delay mapping");
        assert!(
            third.error_ns >= 4 * MS,
            "the 4 ms spread is inside the bound: {}",
            third.error_ns
        );
        // The oldest the reading can be, not the midpoint.
        assert_eq!(
            third.oldest_age_ns(1_211 * MS),
            MS + third.error_ns,
            "age plus the whole bound"
        );
    }

    /// `issued_at` is Unix seconds, so a reading timed only by it carries a 500 ms bound and
    /// cannot meet a 100 ms control window.
    #[test]
    fn a_second_resolution_stamp_cannot_meet_a_hundred_millisecond_window() {
        let mut mapping = Mapping::readings();
        let timing = mapping.observe(1_900_000_000 * 1_000_000_000, 5_000 * MS);
        assert!(timing.error_ns >= 500 * MS, "{}", timing.error_ns);
        assert!(timing.oldest_age_ns(5_000 * MS) > 100 * MS);
    }

    /// Receiving an old reading again leaves its capture time unchanged, and a sequence below
    /// one already received is reversed, not recorded.
    #[test]
    fn a_repeat_keeps_its_capture_time_and_a_reversal_is_named() {
        let mut mapping = Mapping::pictures();
        let (order, first) = mapping.capture(40, 1_000 * MS, 1_090 * MS);
        assert_eq!(order, Order::Advanced);
        let (again, repeated) = mapping.capture(40, 1_000 * MS, 1_095 * MS);
        assert_eq!(again, Order::Repeated);
        assert_eq!(repeated, first, "the arrival that repeated it changes nothing");
        assert_eq!(mapping.recorded(40), Some(first));
        let (back, _) = mapping.capture(39, 900 * MS, 1_100 * MS);
        assert_eq!(back, Order::Reversed);
        assert_eq!(mapping.recorded(39), None);
    }

    /// A device stamp falling well behind one already seen is a reset of its clock, not jitter.
    #[test]
    fn a_backwards_device_stamp_resets_the_fit() {
        let mut mapping = Mapping::pictures();
        mapping.observe(10_000 * MS, 10_010 * MS);
        assert!(!mapping.reset_seen());
        mapping.observe(5_000 * MS, 10_020 * MS);
        assert!(mapping.reset_seen());
    }

    #[test]
    fn a_cached_picture_keeps_its_capture_and_cannot_erase_a_reversal_or_clock_reset() {
        let clock = nucleus::execution::Execution::new([5; 32], 1_900_000_000_250).unwrap();
        clock.with(|| {
            let receiver = Receiver::default();
            let now = receiver.now_ns();
            let receive = |seq, stamp| receiver.receive_picture("cam", 1, seq, stamp);
            let first = receive(1, 1_900_000_000_210);
            let next = receive(2, 1_900_000_000_211);
            next.fresh_for(now, 100 * MS).unwrap();
            let late = receive(1, 1_900_000_000_250);
            assert_eq!(late.order, Order::Reversed);
            assert_eq!(late.timing, first.timing);
            assert!(late.fresh_for(now, 100 * MS).unwrap_err().contains("sequence"));
            let saved = receiver.recorded_picture("cam", 1, 1).unwrap();
            assert_eq!(saved.timing, first.timing);
            assert_eq!(saved.order, Order::Reversed);
            assert!(receiver.recorded_picture("cam", 2, 1).is_none());
            let reset = receive(3, 1_899_999_990_000);
            let duplicate = receive(3, 1_900_000_000_240);
            assert_eq!(duplicate.order, Order::Repeated);
            for sample in [duplicate, receiver.recorded_picture("cam", 1, 3).unwrap()] {
                assert_eq!(sample.timing, reset.timing);
                assert!(sample.clock_reset);
                assert!(sample.fresh_for(now, 100 * MS).unwrap_err().contains("went backwards"));
            }
            let old = receive(4, 1_899_999_990_001);
            assert!(!old.clock_reset);
            assert!(old.fresh_for(now, 100 * MS).unwrap_err().contains("10249 ms"));
            receiver.receive_picture("cam", 2, 1, 1_900_000_000_250)
                .fresh_for(now, 100 * MS).unwrap();
        });
    }

    #[test]
    fn the_first_delayed_frame_and_a_constant_delay_cannot_calibrate_themselves_away() {
        const UTC: i64 = 1_900_000_000_250;
        let clock = nucleus::execution::Execution::new([17; 32], UTC).unwrap();
        clock.with(|| {
            let receiver = Receiver::default();
            let first = receiver.receive_picture("delayed", 1, 1, UTC - 101);
            let now = receiver.now_ns();
            assert_eq!(first.timing.oldest_age_ns(now), 101 * MS);
            assert!(first.fresh_for(now, 100 * MS).unwrap_err().contains("101 ms"));
            let edge = receiver.receive_picture("edge", 1, 1, UTC - 100);
            edge.fresh_for(now, 100 * MS).unwrap();
            assert!(edge.fresh_for(now + 1, 100 * MS).is_err());
            let scalar = receiver.receive("scalar", 1, 1, UTC / 1000 - 3);
            assert_eq!(scalar.timing.oldest_age_ns(now), 3_250 * MS);
            assert!(scalar.fresh_for(now, 2_000 * MS).is_err());
            for stamp in [0, UTC + 1] {
                let invalid = receiver.receive_picture("invalid", stamp, 1, stamp);
                assert!(invalid.unusable_for_control().unwrap().contains("no finite clock bound"));
            }

            clock.set_time(UTC + 20).unwrap();
            let repeated = receiver.receive_picture("delayed", 1, 1, UTC + 20);
            assert_eq!(repeated.timing, first.timing);
            assert_eq!(receiver.recorded_picture("delayed", 1, 1).unwrap().timing, first.timing);
            assert_eq!(repeated.timing.oldest_age_ns(receiver.now_ns()), 121 * MS);
            let next = receiver.receive_picture("delayed", 1, 2, UTC + 20 - 101);
            assert_eq!(next.timing.oldest_age_ns(receiver.now_ns()), 101 * MS);
            assert!(next.fresh_for(receiver.now_ns(), 100 * MS).is_err());
            let current = receiver.receive_picture("delayed", 2, 1, UTC + 20);
            assert_eq!(current.timing.error_ns, MS / 2);
            current.fresh_for(receiver.now_ns(), 100 * MS).unwrap();
        });
    }

    /// Ailuros 03: a camera frame's capture is mapped at millisecond resolution, so its bound is
    /// half a millisecond on a quiet link rather than the half second of a reading, and pictures
    /// keep their own mapping beside the same device's readings.
    #[test]
    fn a_picture_is_placed_to_half_a_millisecond_and_keeps_its_own_mapping() {
        let clock = nucleus::execution::Execution::new([4; 32], 1_900_000_000_250).unwrap();
        clock.with(|| {
            let receiver = Receiver::default();
            // Captured 40 ms before it arrived.
            let first = receiver.receive_picture("r_cam", 1, 1, 1_900_000_000_210);
            assert_eq!(first.order, Order::Advanced);
            assert_eq!(first.timing.offset_ns, 40_000_000);
            assert_eq!(first.timing.error_ns, 40 * MS, "include the initial delay");
            let prompt = receiver.receive_picture("prompt", 1, 1, 1_900_000_000_250);
            assert_eq!(prompt.timing.error_ns, 500_000, "half of one millisecond");
            assert!(first.fresh_for(receiver.now_ns(), 100_000_000).is_ok());
            // The same device's reading is fitted apart, at its own one-second quantum.
            let reading = receiver.receive("r_cam", 1, 1, 1_900_000_000);
            assert_eq!(reading.timing.error_ns, 500_000_000);
            // 60 ms later the next frame, captured 30 ms after the first and 70 ms before it
            // arrived: the least delay is still 40 ms, so it is placed 30 ms after the first.
            clock.set_time(1_900_000_000_310).unwrap();
            let second = receiver.receive_picture("r_cam", 1, 2, 1_900_000_000_240);
            assert_eq!(second.order, Order::Advanced);
            assert_eq!(
                second.timing.monotonic_ns - first.timing.monotonic_ns,
                30_000_000
            );
        });
    }
}
