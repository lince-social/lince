// non-lean-yet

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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    pub device_ns: u64,
    pub monotonic_ns: u64,
    pub offset_ns: i64,
    pub drift_ppm: f64,
    pub error_ns: u64,
}

impl Timing {
    pub fn earliest_ns(&self) -> u64 {
        self.monotonic_ns.saturating_sub(self.error_ns)
    }

    pub fn latest_ns(&self) -> u64 {
        self.monotonic_ns.saturating_add(self.error_ns)
    }

    pub fn oldest_age_ns(&self, now_ns: u64) -> u64 {
        now_ns
            .saturating_sub(self.monotonic_ns)
            .saturating_add(self.error_ns)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub from_ns: u64,
    pub to_ns: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Advanced,
    Repeated,
    Reversed,
}

pub const REMEMBERED: usize = 64;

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
    pub const READINGS_QUANTUM_NS: u64 = 1_000_000_000;
    pub const PICTURE_QUANTUM_NS: u64 = 1_000_000;
    pub const RESET_SLACK: u64 = 2;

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

    pub fn readings() -> Mapping {
        Mapping::with_quantum(Mapping::READINGS_QUANTUM_NS)
    }

    pub fn pictures() -> Mapping {
        Mapping::with_quantum(Mapping::PICTURE_QUANTUM_NS)
    }

    pub fn reset_seen(&self) -> bool {
        self.reset_seen
    }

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

    pub fn resets(&self) -> u64 {
        self.resets
    }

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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Received {
    pub order: Order,
    pub timing: Timing,
    pub clock_reset: bool,
}

impl Received {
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

    pub fn timing_of(record: &serde_json::Value) -> Option<Timing> {
        Some(Timing {
            device_ns: record.get("device_ns")?.as_u64()?,
            monotonic_ns: record.get("captured_ns")?.as_u64()?,
            offset_ns: record.get("offset_ns")?.as_i64()?,
            drift_ppm: record.get("drift_ppm")?.as_f64()?,
            error_ns: record.get("error_ns")?.as_u64()?,
        })
    }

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

pub const NO_CAPTURE: &str =
    "unusable for control: the receiver placed no capture time, so nothing bounds its age";

pub const ANOTHER_RUN: &str = "unusable for control: an earlier run of this Cell's receiver timed \
                               it, and this run's clock does not continue that one's";

pub struct Receiver {
    origin: std::time::Instant,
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
    pub fn record(&self, received: &Received) -> serde_json::Value {
        let mut record = received.json();
        record["clock"] = serde_json::Value::from(self.run.as_str());
        record
    }

    pub fn placed(&self, record: &serde_json::Value) -> Result<Timing, &'static str> {
        if record.get("clock").and_then(serde_json::Value::as_str) != Some(self.run.as_str()) {
            return Err(ANOTHER_RUN);
        }
        Received::timing_of(record).ok_or(NO_CAPTURE)
    }

    pub fn now_ns(&self) -> u64 {
        match nucleus::execution::current() {
            Some(execution) => {
                u64::try_from(execution.now().timestamp_millis()).unwrap_or(0).saturating_mul(1_000_000)
            }
            None => u64::try_from(self.origin.elapsed().as_nanos()).unwrap_or(u64::MAX),
        }
    }

    pub fn receive(&self, endpoint: &str, epoch: i64, sequence: i64, issued_at: i64) -> Received {
        let device_ns = u64::try_from(issued_at)
            .unwrap_or(0)
            .saturating_mul(Mapping::READINGS_QUANTUM_NS);
        self.arrive(endpoint.to_owned(), Mapping::readings, epoch, sequence, device_ns)
    }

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

#[derive(Clone, Debug, PartialEq)]
pub struct Sourced {
    pub device: String,
    pub key_epoch: i64,
    pub received: Received,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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

            let epoch = receiver.receive("a", 2, 1, 1_900_000_006);
            assert_eq!(epoch.order, Order::Advanced);
            assert!(!epoch.clock_reset);
            assert_eq!(receiver.receive("b", 1, 1, 1_900_000_006).order, Order::Advanced);
            assert_eq!(epoch.json()["control"], json!(null));
            assert_eq!(back.json()["order"], json!("advanced"));
        });
    }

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

    #[test]
    fn device_captures_map_into_the_receivers_monotonic_clock_with_bounds() {
        let mut mapping = Mapping::pictures();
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
        assert_eq!(
            third.oldest_age_ns(1_211 * MS),
            MS + third.error_ns,
            "age plus the whole bound"
        );
    }

    #[test]
    fn a_second_resolution_stamp_cannot_meet_a_hundred_millisecond_window() {
        let mut mapping = Mapping::readings();
        let timing = mapping.observe(1_900_000_000 * 1_000_000_000, 5_000 * MS);
        assert!(timing.error_ns >= 500 * MS, "{}", timing.error_ns);
        assert!(timing.oldest_age_ns(5_000 * MS) > 100 * MS);
    }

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

    #[test]
    fn a_picture_is_placed_to_half_a_millisecond_and_keeps_its_own_mapping() {
        let clock = nucleus::execution::Execution::new([4; 32], 1_900_000_000_250).unwrap();
        clock.with(|| {
            let receiver = Receiver::default();
            let first = receiver.receive_picture("r_cam", 1, 1, 1_900_000_000_210);
            assert_eq!(first.order, Order::Advanced);
            assert_eq!(first.timing.offset_ns, 40_000_000);
            assert_eq!(first.timing.error_ns, 40 * MS, "include the initial delay");
            let prompt = receiver.receive_picture("prompt", 1, 1, 1_900_000_000_250);
            assert_eq!(prompt.timing.error_ns, 500_000, "half of one millisecond");
            assert!(first.fresh_for(receiver.now_ns(), 100_000_000).is_ok());
            let reading = receiver.receive("r_cam", 1, 1, 1_900_000_000);
            assert_eq!(reading.timing.error_ns, 500_000_000);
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
