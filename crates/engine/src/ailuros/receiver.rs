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
    /// offset spread, and the drift accumulated since the mapping was fitted.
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
    /// A sequence already received: the capture time recorded then is returned unchanged.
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
    captures: BTreeMap<i64, Timing>,
    reset_seen: bool,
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
            captures: BTreeMap::new(),
            reset_seen: false,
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

    /// Forgets the fit: the next arrival starts a new one. Called when the device's clock is
    /// seen to go backwards, and after a key epoch resets the request sequence.
    pub fn reset(&mut self) {
        self.least = None;
        self.latest = None;
        self.spread_ns = 0;
        self.highest = None;
        self.captures.clear();
        self.reset_seen = true;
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
        let least = match self.least {
            Some((_, best)) if best <= offset => self.least,
            _ => Some((device_ns, offset)),
        };
        self.least = least;
        self.latest = Some((device_ns, offset));
        if let Some((_, best)) = least {
            self.spread_ns = self
                .spread_ns
                .max(offset.saturating_sub(best).unsigned_abs());
        }
        self.map(device_ns, monotonic_ns)
    }

    /// The capture instant `device_ns` maps to, under the fit as it stands. A capture is never
    /// placed after the arrival that carried it: the receiver's clock cannot run behind it.
    pub fn map(&self, device_ns: u64, monotonic_ns: u64) -> Timing {
        let (fitted_at, offset) = self.least.unwrap_or((device_ns, 0));
        let drift_ppm = self.drift_ppm();
        let elapsed_ns = device_ns.saturating_sub(fitted_at);
        let drift = (elapsed_ns as f64) * drift_ppm.abs() / 1e6;
        let drift_ns = if drift.is_finite() { drift.round() } else { 0.0 };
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
            error_ns: (self.quantum_ns / 2)
                .saturating_add(self.spread_ns)
                .saturating_add(drift_ns as u64),
        }
    }

    /// Folds one arrival in and records it against its sequence.
    ///
    /// A sequence already received comes back [`Order::Repeated`] with the capture recorded for
    /// it: **receiving an old reading again leaves its capture time unchanged**. A sequence
    /// below one already received comes back [`Order::Reversed`] and is not recorded.
    pub fn capture(
        &mut self,
        sequence: i64,
        device_ns: u64,
        monotonic_ns: u64,
    ) -> (Order, Timing) {
        if let Some(stored) = self.captures.get(&sequence).copied() {
            return (Order::Repeated, stored);
        }
        if self.highest.is_some_and(|highest| sequence < highest) {
            return (Order::Reversed, self.map(device_ns, monotonic_ns));
        }
        let timing = self.observe(device_ns, monotonic_ns);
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

    fn drift_ppm(&self) -> f64 {
        let (Some((fitted_at, best)), Some((at, offset))) = (self.least, self.latest) else {
            return 0.0;
        };
        let span = at.saturating_sub(fitted_at);
        if span == 0 {
            return 0.0;
        }
        let moved = offset.saturating_sub(best) as f64;
        moved / span as f64 * 1e6
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
}
