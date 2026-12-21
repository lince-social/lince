//! What the bench shows beside an observation (Ailuros 03, the shortest usable path): its source,
//! its units or frame dimensions, its sequence, its time, its freshness against the placement's
//! limit and the state of the connection it came through, in one line ([`Observed::line`]).
//!
//! **Three origins are never confused** ([`Origin`]). A *live reading* is taken now from the bound
//! unit through a running session; a *recorded sample* is read back from a kept sample or a
//! replayed recording; a *generated value* is a model's or a simulation's. The line opens with
//! the origin, and only a live reading may be kept as a new sample.
//!
//! One builder per source: a camera board's frame through the Cell's receiver ([`from_seen`]), a
//! scalar head's signed reading ([`from_reading`]), a frame of a USB camera of the computer
//! running the Workspace ([`from_frame`]), a replayed row ([`from_row`]) and a kept sample read
//! back ([`from_kept`]).
//!
//! **Every live observation through the Cell's receiver names what it is** (Ailuros 16): a camera
//! board's frame and a head's counts, temperature, airflow or inertial reading alike carry the
//! sensor occurrence and unit, the installation, the calibration revision, the sequence, the
//! capture on the receiver's clock with its bound, and the window it is valid in
//! ([`observation_words`]). A head's decimal becomes a `Reading` of the placement's quantity
//! through [`scalar`], on the same rule a camera frame's observation is built by
//! ([`live::observation`]).

use lince_ailuros::bench::{self as file, Binding, Interface, KeptSample, Measured, Quantity};
use lince_av::feed::observation::{Observation, Reading, SensorRef, Usable, Validity, admit};
use lince_av::feed::recording::{Rehearsal, Row};
use lince_life::karma::ailuros::rfc3339_utc;

use crate::driver::camera_feeds::live::{self, Seen};

/// Where a head's observations are taken, as a camera board's are: the placement as the sensor
/// occurrence, the placement under its session as the installation, and the calibration revision
/// the session observes the unit under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Occurrence {
    pub(crate) occurrence: String,
    pub(crate) installation: String,
    pub(crate) calibration: String,
}

/// A head's decimal `value`, sequence `sequence`, as a live observation of `binding`'s unit at
/// `at`: the decimal read as the quantity `interface` measures ([`file::measured`]), and its
/// capture where the Cell's receiver placed it (`timing`), valid from the earliest it can have
/// been captured for the whole bound on either side and the placement's limit after it. Refused,
/// with the reason, when the decimal is not a reading of that quantity.
pub(crate) fn scalar(
    at: &Occurrence,
    binding: &Binding,
    interface: &Interface,
    sequence: u64,
    value: &str,
    timing: &engine::ailuros::receiver::Timing,
) -> Result<(Measured, Observation<Reading>), String> {
    let measured = file::measured(interface, binding, value)?;
    let reading = reading(&measured)?;
    let bound = live::Bound {
        binding: binding.clone(),
        content_type: interface.content_type.clone(),
        limit_ns: interface.max_age_ms.saturating_mul(1_000_000),
        calibration: at.calibration.clone(),
    };
    let observation = live::observation(
        SensorRef::occurrence(&at.occurrence).with_unit(&binding.unit),
        &at.installation,
        &bound,
        sequence,
        timing,
    )
    .map(reading);
    Ok((measured, observation))
}

/// The reading a measured decimal is, in the unit `lince_av` keeps it in.
pub(crate) fn reading(measured: &Measured) -> Result<Reading, String> {
    match (measured.quantity, measured.values.as_slice()) {
        (Quantity::Counts, [value]) => Ok(Reading::Counts(*value)),
        (Quantity::Temperature, [kelvin]) => Ok(Reading::Temperature(*kelvin)),
        (Quantity::Airflow, [flow]) => Ok(Reading::Airflow(*flow)),
        (Quantity::Inertial, [ax, ay, az, gx, gy, gz]) => {
            Ok(Reading::Inertial([*ax, *ay, *az, *gx, *gy, *gz]))
        }
        (quantity, values) => Err(format!(
            "{} value(s) are no {} reading",
            values.len(),
            quantity.name()
        )),
    }
}

/// A reading's value in its unit, in a builder's words.
pub(crate) fn reading_words(reading: &Reading) -> String {
    match reading {
        Reading::Frame(_) => "a frame".to_owned(),
        Reading::Counts(v) => format!("counts {v}"),
        Reading::Temperature(k) => format!("temperature {k:.3} K"),
        Reading::Airflow(q) => format!("airflow {q:.6} m³/s"),
        Reading::Inertial([ax, ay, az, gx, gy, gz]) => format!(
            "inertial ({ax:.3}, {ay:.3}, {az:.3}) m/s² · ({gx:.4}, {gy:.4}, {gz:.4}) rad/s"
        ),
    }
}

/// What an observation is, in a builder's words: its sensor occurrence and unit, installation,
/// calibration revision, sequence, capture on the receiver's clock with the clock mapping's
/// offset, drift and bound, and its validity window, seconds on that clock.
pub(crate) fn observation_words<T>(o: &Observation<T>) -> String {
    let c = &o.captured;
    format!(
        "occurrence {} · unit {} · installation {} · calibration {} · sequence {} · captured \
         {:.3} s ± {:.3} ms on the receiver's clock (offset {} ns, drift {} ppm) · valid {:.3} s \
         to {:.3} s",
        o.sensor.occurrence,
        o.sensor.unit.as_deref().unwrap_or("none"),
        o.installation,
        o.calibration,
        o.sequence,
        c.monotonic_ns as f64 / 1e9,
        c.error_ns as f64 / 1e6,
        c.offset_ns,
        c.drift_ppm,
        o.validity.from_ns as f64 / 1e9,
        o.validity.to_ns as f64 / 1e9
    )
}

/// Where an observation came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    /// Taken now from the bound unit through a running session.
    Live,
    /// Kept or recorded earlier and read back: `from` names the record or the recording.
    Recorded { from: String },
    /// Made by a model or a simulation, not by the unit.
    Generated,
}

impl Origin {
    /// The origin in a builder's words: the first words of every observation line.
    pub(crate) fn words(&self) -> String {
        match self {
            Origin::Live => "live reading".to_owned(),
            Origin::Recorded { from } => format!("recorded sample · read back from {from}"),
            Origin::Generated => "generated value · not an observation of the unit".to_owned(),
        }
    }
}

/// What one observation measures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Measure {
    /// A frame, width and height in pixels.
    Frame([u32; 2]),
    /// A decimal reading in its unit.
    Reading { value: String, unit: String },
    /// Neither is stated, with why.
    Unstated(String),
}

impl Measure {
    fn words(&self) -> String {
        match self {
            Measure::Frame([width, height]) => format!("frame {width}×{height} px"),
            Measure::Reading { value, unit } => format!("reading {value} · unit: {unit}"),
            Measure::Unstated(why) => why.clone(),
        }
    }
}

/// Retain the original local timestamp through delivery to the view.
/// The human-readable age in milliseconds cannot be used for decisions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LocalFrame {
    pub(crate) placement: String,
    pub(crate) unit: String,
    pub(crate) session: u32,
    pub(crate) at: u64,
    pub(crate) error_ns: Result<u64, &'static str>,
}

impl LocalFrame {
    pub(crate) fn new(binding: &Binding, at: u64, error_ns: Result<u64, &'static str>) -> Self {
        Self {
            placement: binding.placement.clone(),
            unit: binding.unit.clone(),
            session: binding.session,
            at,
            error_ns,
        }
    }

    pub(crate) fn verdict(&self, now: u64, limit_ms: u64) -> String {
        let Some(age) = now.checked_sub(self.at) else {
            return "unusable for control: local camera clock went backwards".into();
        };
        match self.error_ns {
            Err(why) => format!("unusable for control: {why}"),
            Ok(error) if age.saturating_add(error) > limit_ms.saturating_mul(1_000_000) => {
                "stale".into()
            }
            Ok(_) => "fresh".into(),
        }
    }
}

/// One observation as the bench shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Observed {
    pub(crate) origin: Origin,
    pub(crate) local_frame: Option<LocalFrame>,
    pub(crate) source: String,
    pub(crate) measure: Measure,
    pub(crate) sequence: Option<u64>,
    /// When it was captured, and on which clock.
    pub(crate) time: String,
    /// Its age in milliseconds and the bound on that age, when a clock places it.
    pub(crate) age_ms: Option<(u64, Option<u64>)>,
    pub(crate) limit_ms: u64,
    /// Whether a consumer of the placement would take it, in words.
    pub(crate) verdict: String,
    pub(crate) connection: String,
    /// What a live observation through the Cell's receiver is (Ailuros 16): its sensor,
    /// installation, calibration, sequence, capture ± bound, validity and value
    /// ([`observation_words`]); `None` where no receiver timed it.
    pub(crate) observation: Option<String>,
}

impl Observed {
    /// Republish a stale transition when the live camera falls silent.
    /// Re-evaluate the original timestamp, never the last UI refresh.
    pub(crate) fn expire_local(&mut self, now: u64) -> bool {
        let Some(local) = &self.local_frame else { return false };
        if self.verdict != "fresh" {
            return false;
        }
        let next = local.verdict(now, self.limit_ms);
        if next == "fresh" {
            return false;
        }
        self.verdict = next;
        self.age_ms = Some((
            now.saturating_sub(local.at).div_ceil(1_000_000),
            local.error_ns.ok().map(|e| e.div_ceil(1_000_000)),
        ));
        true
    }

    /// The line shown beside the observation.
    pub(crate) fn line(&self) -> String {
        let mut line = format!(
            "{} · source: {} · {} · sequence {} · {} · {} · connection: {}",
            self.origin.words(),
            self.source,
            self.measure.words(),
            self.sequence
                .map_or_else(|| "not stated".to_owned(), |s| s.to_string()),
            self.time,
            self.freshness(),
            self.connection
        );
        if let Some(observation) = &self.observation {
            line.push_str(" · ");
            line.push_str(observation);
        }
        line
    }

    /// Its age against the placement's limit.
    pub(crate) fn freshness(&self) -> String {
        match self.age_ms {
            Some((age, Some(error))) => format!(
                "{age} ms old ± {error} ms · at most {} ms accepted · {}",
                self.limit_ms, self.verdict
            ),
            Some((age, None)) => format!(
                "{age} ms old · at most {} ms accepted · {}",
                self.limit_ms, self.verdict
            ),
            None => format!(
                "age unknown · at most {} ms accepted · {}",
                self.limit_ms, self.verdict
            ),
        }
    }

    /// Whether it may be kept as a new sample: a live reading alone.
    pub(crate) fn keepable(&self) -> bool {
        self.origin == Origin::Live
    }
}

/// `ms` as a UTC instant to the millisecond.
pub(crate) fn stamp(ms: i64) -> String {
    let at = rfc3339_utc(ms);
    at.replacen(
        "+00:00",
        &format!(".{:03}+00:00", ms.rem_euclid(1000)),
        1,
    )
}

/// The width and height a baseline or progressive JPEG states in its frame header, or `None`
/// when `bytes` holds no frame header.
pub(crate) fn jpeg_size(bytes: &[u8]) -> Option<[u32; 2]> {
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    let mut at = 2;
    loop {
        // Markers may be padded with any number of 0xff bytes.
        while *bytes.get(at)? == 0xff && *bytes.get(at + 1)? == 0xff {
            at += 1;
        }
        if *bytes.get(at)? != 0xff {
            return None;
        }
        let marker = *bytes.get(at + 1)?;
        if marker == 0xd9 || marker == 0xda {
            return None;
        }
        let length = usize::from(u16::from_be_bytes([*bytes.get(at + 2)?, *bytes.get(at + 3)?]));
        // SOF0–SOF15, except DHT (C4), JPG (C8) and DAC (CC).
        if (0xc0..=0xcf).contains(&marker) && ![0xc4, 0xc8, 0xcc].contains(&marker) {
            let height = u16::from_be_bytes([*bytes.get(at + 5)?, *bytes.get(at + 6)?]);
            let width = u16::from_be_bytes([*bytes.get(at + 7)?, *bytes.get(at + 8)?]);
            return Some([u32::from(width), u32::from(height)]);
        }
        if length < 2 {
            return None;
        }
        at = at.checked_add(2 + length)?;
    }
}

/// A camera board's newest frame as the live view took it through the Cell's receiver.
pub(crate) fn from_seen(
    seen: &Seen,
    binding: &Binding,
    interface: &Interface,
    connection: &str,
) -> Observed {
    let source = match &seen.source {
        Some(signed) => format!(
            "device {} on Signal {}, signed under key epoch {}, through the Cell's receiver",
            signed.device,
            binding.signal.as_deref().unwrap_or("none"),
            signed.key_epoch
        ),
        None => "no authenticated device".to_owned(),
    };
    let verdict = match &seen.refused {
        Some(why) => format!("refused: {why}"),
        None => seen.verdict.clone(),
    };
    Observed {
        local_frame: None,
        origin: Origin::Live,
        source,
        measure: jpeg_size(&seen.bytes).map_or_else(
            || Measure::Unstated(format!("a {} frame stating no size", seen.content_type)),
            Measure::Frame,
        ),
        sequence: Some(seen.sequence),
        time: format!("captured {} on the device's clock", stamp(seen.captured_at_ms)),
        age_ms: Some((
            seen.age_ns / 1_000_000,
            seen.error_ns.map(|e| e.div_ceil(1_000_000)),
        )),
        limit_ms: interface.max_age_ms,
        verdict,
        connection: connection.to_owned(),
        observation: seen
            .observation
            .as_ref()
            .map(|o| format!("{} · a frame", observation_words(o))),
    }
}

/// A scalar head's newest reading the Cell accepted, shown at `now_ms` on the Cell's wall clock
/// and `receiver_now_ns` on its receiver's monotonic clock (Ailuros 16).
///
/// **The whole estimated age interval decides** ([`whole_interval`]): a reading the receiver
/// placed is as old as its capture on the receiver's clock, give or take the mapping's bound,
/// and is fresh only when its oldest end lies within the placement's limit. A reading the
/// receiver marked (its clock reset under it, its sequence reversed, or an earlier run of the
/// receiver timed it) keeps that reason; one with no capture time is unusable for control,
/// never assumed fresh, and its age is counted from the Cell's receipt, with no bound.
pub(crate) fn from_reading(
    reading: &engine::ailuros::LatestReading,
    binding: &Binding,
    interface: &Interface,
    now_ms: i64,
    receiver_now_ns: u64,
    connection: &str,
) -> Observed {
    let limit_ns = interface.max_age_ms.saturating_mul(1_000_000);
    let received = u64::try_from(now_ms.saturating_sub(reading.received_at_ms)).unwrap_or(0);
    let (age_ms, verdict) = match &reading.timing {
        Some(t) => (
            (
                receiver_now_ns.saturating_sub(t.monotonic_ns) / 1_000_000,
                Some(t.error_ns.div_ceil(1_000_000)),
            ),
            reading
                .unusable
                .clone()
                .unwrap_or_else(|| whole_interval(t, receiver_now_ns, limit_ns)),
        ),
        None => (
            (received, None),
            reading
                .unusable
                .clone()
                .unwrap_or_else(|| engine::ailuros::receiver::NO_CAPTURE.to_owned()),
        ),
    };
    let issued = reading.issued_at.map_or_else(
        || "no device stamp".to_owned(),
        |s| format!("issued {} on the device's clock", stamp(s.saturating_mul(1000))),
    );
    Observed {
        local_frame: None,
        origin: Origin::Live,
        source: format!(
            "device {} on Signal {}, signed under key epoch {}, through the Cell's receiver",
            reading.device, reading.signal, reading.key_epoch
        ),
        measure: Measure::Reading {
            value: reading.value.clone(),
            unit: binding
                .profile
                .reading_unit()
                .unwrap_or("not stated")
                .to_owned(),
        },
        sequence: u64::try_from(reading.sequence).ok(),
        time: format!(
            "{issued} · accepted {} on the Cell's clock",
            stamp(reading.received_at_ms)
        ),
        age_ms: Some(age_ms),
        limit_ms: interface.max_age_ms,
        verdict,
        connection: connection.to_owned(),
        observation: None,
    }
}

/// Whether a capture the receiver placed as `timing` may be used at `now_ns` on its clock by a
/// consumer whose limit is `limit_ns`, in words: the stateless rule of `lince_av`
/// ([`admit`]) over the whole age interval and the window the capture is valid for, the same
/// window its observation carries ([`live::observation`]).
pub(crate) fn whole_interval(
    timing: &engine::ailuros::receiver::Timing,
    now_ns: u64,
    limit_ns: u64,
) -> String {
    let captured = live::capture(timing);
    match admit(
        &captured,
        now_ns,
        &Validity::for_capture(&captured, limit_ns),
        limit_ns,
    ) {
        Usable::Yes => format!(
            "fresh: the whole age interval lies within {} ms",
            limit_ns / 1_000_000
        ),
        other => other.reason(),
    }
}

impl Observed {
    /// This line with the observation the head's decimal became ([`scalar`]): the decimal and
    /// the unit it was sent in, then what it is and its value in the unit it is kept in.
    pub(crate) fn taken(
        mut self,
        measured: &Measured,
        observation: &Observation<Reading>,
    ) -> Observed {
        if let Measure::Reading { unit, .. } = &mut self.measure {
            unit.clone_from(&measured.sent);
        }
        self.observation = Some(format!(
            "{} · {}",
            observation_words(observation),
            reading_words(&observation.value)
        ));
        self
    }

    /// This line, refused as an observation of the placement's quantity, with why.
    pub(crate) fn refused(mut self, why: &str) -> Observed {
        self.verdict = format!("refused: {why}");
        self
    }
}

/// The newest frame of a USB camera of the computer running the Workspace: `index` frames since
/// it opened. Its age is evaluated in ns before rounding the displayed quantities.
pub(crate) fn from_frame(
    binding: &Binding,
    interface: &Interface,
    size: [u32; 2],
    index: u64,
    frame: LocalFrame,
    now: u64,
    captured_ms: i64,
    connection: &str,
) -> Observed {
    let age = now.saturating_sub(frame.at) / 1_000_000;
    let bound = frame.error_ns.ok().map(|e| e.div_ceil(1_000_000));
    let event = if bound.is_some() { "captured" } else { "received" };
    let verdict = frame.verdict(now, interface.max_age_ms);
    Observed {
        local_frame: Some(frame),
        origin: Origin::Live,
        source: format!(
            "camera {:?} attached to the computer running the Workspace, no Karma device",
            binding.camera.as_deref().unwrap_or("unnamed")
        ),
        measure: Measure::Frame(size),
        sequence: Some(index),
        time: format!(
            "{event} {} on this computer's clock",
            stamp(captured_ms)
        ),
        age_ms: Some((age, bound)),
        limit_ms: interface.max_age_ms,
        verdict,
        connection: connection.to_owned(),
        observation: None,
    }
}

/// A row of a replayed recording, decided on the recording's own clock.
pub(crate) fn from_row(rehearsal: &Rehearsal, row: &Row) -> Observed {
    let verdict = rehearsal
        .decisions
        .iter()
        .find(|d| d.row.line == row.line)
        .map_or_else(|| "not decided".to_owned(), |d| d.verdict.word().to_owned());
    Observed {
        local_frame: None,
        origin: Origin::Recorded {
            from: format!("the recording {}, line {}", rehearsal.recording, row.line),
        },
        source: format!("unit {} in session {}, as the recording states", row.unit, row.session),
        measure: Measure::Unstated("a recorded row states no frame or value".to_owned()),
        sequence: Some(row.sequence),
        time: format!(
            "captured at {} ms, received at {} ms on the recording's clock",
            row.capture_ms, row.receive_ms
        ),
        age_ms: row.age_ms().map(|age| (age, None)),
        limit_ms: rehearsal.bound.limit_ms,
        verdict,
        connection: "none · read from a recording; nothing is connected".to_owned(),
        observation: None,
    }
}

/// A sample kept as evidence, read back from its timing record at `path` with its kept `body`,
/// a reading in `unit`: a camera board's or a USB camera's frame, or a scalar head's reading.
pub(crate) fn from_kept(
    kept: &KeptSample,
    path: &str,
    body: Option<&[u8]>,
    unit: Option<&str>,
) -> Observed {
    let source = match (&kept.device, &kept.signal, kept.key_epoch, &kept.camera) {
        (Some(device), Some(signal), Some(epoch), _) => {
            format!("device {device} on Signal {signal}, signed under key epoch {epoch}, as kept")
        }
        (_, _, _, Some(camera)) => format!(
            "camera {camera:?} attached to the computer running the Workspace, no Karma device, \
             as kept"
        ),
        _ => "no source stated".to_owned(),
    };
    let unstated = || Measure::Unstated(format!("{} bytes of {}", kept.bytes, kept.content_type));
    // A reading kept with its raw block names the unit it was sent in; an older one, the unit
    // its profile sends.
    let unit = kept.raw.as_ref().map(|r| r.unit.as_str()).or(unit);
    let measure = match (kept.content_type.as_str(), body) {
        ("image/jpeg", Some(body)) => jpeg_size(body).map_or_else(unstated, Measure::Frame),
        ("text/decimal" | file::INERTIAL, Some(body)) => match std::str::from_utf8(body) {
            Ok(value) => Measure::Reading {
                value: value.trim().to_owned(),
                unit: unit.unwrap_or("not stated").to_owned(),
            },
            Err(_) => unstated(),
        },
        _ => unstated(),
    };
    // A camera board's capture is the device's own stamp; a scalar head's is the Cell's
    // acceptance; a USB camera's is this computer's.
    let clock = match (&kept.receiver, &kept.device) {
        (Some(_), Some(_)) => "the device's clock",
        (None, Some(_)) => "the Cell's clock, where it was accepted",
        (_, None) => "this computer's clock",
    };
    Observed {
        local_frame: None,
        origin: Origin::Recorded {
            from: path.to_owned(),
        },
        source,
        measure,
        sequence: Some(kept.sequence),
        time: format!("captured {} on {clock}", stamp(kept.captured_at_ms)),
        age_ms: Some((
            kept.age_ns / 1_000_000,
            kept.receiver.map(|r| r.error_ns.div_ceil(1_000_000)),
        )),
        limit_ms: kept.max_age_ms,
        verdict: format!("{} when kept", kept.verdict),
        connection: "none · read back from the project; nothing is connected".to_owned(),
        observation: kept.raw.as_ref().map(|r| {
            format!(
                "kept raw: samples {:?} {} · standard uncertainty {} {} · correction {}",
                r.samples,
                r.unit,
                r.uncertainty,
                r.unit,
                if r.correction.is_empty() {
                    "none".to_owned()
                } else {
                    format!("{:?}", r.correction)
                }
            )
        }),
    }
}

/// What is shown when nothing live or recorded stands for the placement.
pub(crate) fn nothing(object: &str, limit_ms: u64) -> String {
    format!(
        "no observation · nothing live or recorded at {object} · {} · never shown as one · the consumer requires at most {limit_ms} ms",
        Origin::Generated.words()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros::bench::{Bindings, Candidate, Device, Kind, LocalCamera, Profile, Stream};
    use lince_av::feed::recording;

    fn binding(profile: Profile, candidate: Candidate) -> (Binding, Interface) {
        let mut all = Bindings::default();
        let bound = all.bind("p1", profile, &candidate, "A").unwrap().clone();
        let interface = all.interface("p1").unwrap().clone();
        (bound, interface)
    }

    #[test]
    fn a_cached_camera_frame_cannot_calibrate_a_new_session_or_outlive_its_bound() {
        use super::super::calibrate::{Newest, capture};
        let (usb, interface) = binding(
            Profile::UsbCamera,
            Candidate::Workspace(LocalCamera { name: "Bench lens".into() }),
        );
        let make = |error| from_frame(
            &usb, &interface, [640, 480], 7, LocalFrame::new(&usb, 910_000_000, error),
            1_000_000_000, 910, "watching",
        );
        let mut posted = make(Ok(5_000_000));
        let mut points = Vec::new();
        let take = |points: &mut Vec<_>, frame: &Newest, x: f64| {
            capture(points, frame, "lens", [x, 0., 1.], [300., 240.])
        };
        assert!(!posted.expire_local(1_005_000_000));
        let edge = Newest::from_observed(&posted, &usb, 1_005_000_000).unwrap();
        assert_eq!(take(&mut points, &edge, 0.), Ok(1));
        let delayed = Newest::from_observed(&posted, &usb, 1_005_000_001).unwrap();
        assert!(take(&mut points, &delayed, 0.1).unwrap_err().contains("stale"));
        assert!(posted.expire_local(1_005_000_001));
        assert!(posted.line().contains("stale"));
        assert!(!posted.expire_local(1_010_000_000));
        assert!(Newest::from_observed(&posted, &usb, 909_999_999).is_err());
        let mut other = usb.clone();
        other.session += 1;
        assert!(Newest::from_observed(&posted, &other, 1_000_000_000).is_err());

        let missing = make(Err("no clock mapping"));
        assert!(missing.line().contains("unusable for control: no clock mapping"));
        let untimed = Newest::from_observed(&missing, &usb, 1_000_000_000).unwrap();
        assert!(untimed.clock().contains("capture time not bounded"));
        assert!(take(&mut points, &untimed, 0.2).unwrap_err().contains("no clock mapping"));
        assert_eq!(points.len(), 1);
        posted.origin = Origin::Recorded { from: "last session".into() };
        assert!(Newest::from_observed(&posted, &usb, 1_000_000_000).is_err());
    }

    /// A 2×2 baseline JPEG header, written out by hand: SOI, an APP0 of 16 bytes, then SOF0 with
    /// precision 8, height 480 and width 640.
    const JPEG: [u8; 31] = [
        0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 1, 0, 1, 0, 0,
        0xff, 0xc0, 0x00, 0x11, 0x08, 0x01, 0xe0, 0x02, 0x80, 0x03, 0x01,
    ];

    /// Ailuros 03: the line beside an observation states its source, units or frame size,
    /// sequence, time, freshness and connection, and opens with its origin, so a live reading, a
    /// recorded sample and a generated value read differently. Ages are checked against a hand
    /// subtraction; the frame size against the JPEG header written out by hand.
    #[test]
    fn bench_observation_line_keeps_live_recorded_and_generated_apart() {
        assert_eq!(jpeg_size(&JPEG), Some([640, 480]));
        assert_eq!(jpeg_size(&JPEG[..20]), None);
        assert_eq!(jpeg_size(b"not a jpeg"), None);
        assert_eq!(stamp(1_000_250), "1970-01-01T00:16:40.250+00:00");

        // The scalar head: received at 10 000 ms, shown at 11 500 ms: 1500 ms old, within 2000.
        let (head, head_interface) = binding(
            Profile::Esp32C3,
            Candidate::Karma(Device {
                uid: "e_t".into(),
                name: "T".into(),
                signal: "r_t".into(),
                stream: None,
            }),
        );
        assert_eq!(head.kind, Kind::Scalar);
        let reading = engine::ailuros::LatestReading {
            device: "e_t".into(),
            signal: "r_t".into(),
            key_epoch: 2,
            sequence: 41,
            value: "2048".into(),
            issued_at: Some(9),
            received_at_ms: 10_000,
            timing: Some(engine::ailuros::receiver::Timing {
                device_ns: 9_000_000_000,
                monotonic_ns: 5_000_000_000,
                offset_ns: -4_000_000_000,
                drift_ppm: 0.0,
                error_ns: 500_000_000,
            }),
            unusable: None,
        };
        // Shown 1500 ms after its capture on the receiver's clock: 1500 ± 500 ms, so up to
        // 2000 ms old, the limit itself.
        let live = from_reading(
            &reading,
            &head,
            &head_interface,
            11_500,
            6_500_000_000,
            "watching",
        );
        assert!(live.keepable());
        let line = live.line();
        for part in [
            "live reading",
            "device e_t on Signal r_t, signed under key epoch 2",
            "reading 2048 · unit: ADC counts (12-bit, 0–4095, uncalibrated)",
            "sequence 41",
            "issued 1970-01-01T00:00:09.000+00:00",
            "1500 ms old ± 500 ms · at most 2000 ms accepted · fresh: the whole age interval \
             lies within 2000 ms",
            "connection: watching",
        ] {
            assert!(line.contains(part), "{part:?} in {line}");
        }
        // One millisecond later its middle is 1501 ms, well within 2000 ms, and its oldest end
        // is 2001 ms: the whole interval decides, so it is stale.
        let late = from_reading(
            &reading,
            &head,
            &head_interface,
            11_501,
            6_501_000_000,
            "watching",
        );
        assert!(
            late.line().contains(
                "1501 ms old ± 500 ms · at most 2000 ms accepted · stale: up to 2001 ms old, \
                 past the 2000 ms limit"
            ),
            "{}",
            late.line()
        );
        // The receiver's own reasons come first: a reading it marked keeps the mark.
        let marked = engine::ailuros::LatestReading {
            unusable: Some(engine::ailuros::receiver::ANOTHER_RUN.to_owned()),
            timing: None,
            ..reading.clone()
        };
        let line = from_reading(&marked, &head, &head_interface, 10_100, 0, "watching").line();
        assert!(
            line.contains(
                "100 ms old · at most 2000 ms accepted · unusable for control: an earlier run"
            ),
            "{line}"
        );
        // A reading the receiver did not time is never assumed fresh, however recent.
        let untimed = engine::ailuros::LatestReading {
            timing: None,
            ..reading.clone()
        };
        let line = from_reading(&untimed, &head, &head_interface, 10_100, 0, "watching").line();
        assert!(
            line.contains(
                "100 ms old · at most 2000 ms accepted · unusable for control: the receiver \
                 placed no capture time"
            ),
            "{line}"
        );

        // The USB camera: 40 ms old within 100 ms, its frame size the camera's.
        let (usb, usb_interface) = binding(
            Profile::UsbCamera,
            Candidate::Workspace(LocalCamera {
                name: "USB Camera".into(),
            }),
        );
        let frame = from_frame(
            &usb,
            &usb_interface,
            [640, 480],
            7,
            LocalFrame::new(&usb, 960_000_000, Ok(5_000_000)),
            1_000_000_000,
            1_000,
            "watching",
        );
        let line = frame.line();
        for part in [
            "live reading",
            "camera \"USB Camera\" attached to the computer running the Workspace",
            "frame 640×480 px",
            "sequence 7",
            "40 ms old ± 5 ms · at most 100 ms accepted · fresh",
        ] {
            assert!(line.contains(part), "{part:?} in {line}");
        }

        // A replayed row is a recorded sample, never live, and reaches nothing.
        let (camera, _) = binding(
            Profile::GoouuuEsp32S3Cam,
            Candidate::Karma(Device {
                uid: "e_a".into(),
                name: "A".into(),
                signal: "r_a".into(),
                stream: Some(Stream {
                    value_type: "jpeg".into(),
                    upstream: false,
                }),
            }),
        );
        let rows = recording::parse(
            "unit,session,sequence,capture_ms,receive_ms\nA,1,40,1000,1090\n",
        )
        .unwrap();
        let rehearsal = recording::rehearse(
            "rehearsal.csv",
            &rows,
            &recording::Bound {
                placement: "p1".into(),
                unit: camera.unit.clone(),
                session: camera.session,
                limit_ms: 100,
            },
        );
        let replayed = from_row(&rehearsal, &rows[0]);
        assert!(!replayed.keepable());
        let line = replayed.line();
        assert!(line.starts_with("recorded sample · read back from the recording rehearsal.csv"));
        assert!(line.contains("90 ms old · at most 100 ms accepted · accept"), "{line}");
        assert!(line.contains("connection: none"), "{line}");

        // A generated value is named as one and never as an observation.
        let generated = Observed {
            origin: Origin::Generated,
            ..replayed
        };
        assert!(!generated.keepable());
        assert!(generated.line().starts_with("generated value · not an observation"));
        assert!(nothing("p1", 100).contains("never shown as one"));
    }
}
