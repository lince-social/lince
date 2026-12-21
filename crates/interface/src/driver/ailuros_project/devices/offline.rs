//! The disconnected rehearsal (Ailuros 03, the shortest usable path): `Rehearse kept samples`
//! replays the observations kept for a placement, in every session, against the unit and session
//! bound there now and the freshness its interface expects ([`rehearse`]).
//!
//! **It reads the project alone.** The kept samples are evidence members of the project
//! (`evidence/bench/`), each with its timing record; nothing reaches a Cell, a credential, a
//! Karma grant or a camera, so a reopened project on a computer with no device rehearses the same
//! way. Each sample is a row on its own recorded clock, its receipt being its capture plus the
//! age it was kept at, and the rows are decided by [`recording::rehearse_timed`], whose consumer can
//! act on nothing.
//!
//! **A sample is refused by name, never skipped**: a timing record that does not read, or whose
//! kept body is missing or changed ([`KeptSample::check`]), refuses the whole rehearsal, so it can
//! never report an acceptance the project does not hold.

use lince_ailuros::bench::{self as file, Bindings, KeptSample};
use lince_ailuros_project::session::Session;
use lince_av::feed::recording::{self, Rehearsal, Row};

use super::observed::{self, Observed};
use crate::driver::camera_feeds::live::PREVIEW;

/// One kept sample as the rehearsal reads it: its timing record's path, the record and the
/// kept body.
pub(crate) struct Kept {
    pub(crate) path: String,
    pub(crate) record: KeptSample,
    pub(crate) body: Vec<u8>,
}

/// A rehearsal of a placement's kept samples.
pub(crate) struct Offline {
    pub(crate) rehearsal: Rehearsal,
    /// The samples, in the order they were decided: row `n` is `kept[n - 1]`.
    pub(crate) kept: Vec<Kept>,
    /// The newest accepted sample as the bench shows it: a recorded sample, never live.
    pub(crate) shown: Option<Observed>,
}

impl Offline {
    /// The newest accepted sample: what a consumer would hold at the end of the rehearsal.
    pub(crate) fn latest(&self) -> Option<&Kept> {
        let line = self.rehearsal.latest()?.line;
        self.kept.get(line.checked_sub(1)?)
    }
}

/// The folder every session's kept samples of `placement` are under.
pub(crate) fn root(placement: &str) -> String {
    let first = KeptSample::folder(placement, 0);
    format!("{}/", first.trim_end_matches("/session-0"))
}

/// Every sample kept for `placement`, in any session, ordered by capture, then session, then
/// sequence: the same project always gives the same order.
pub(crate) fn kept(session: &Session, placement: &str) -> Result<Vec<Kept>, String> {
    let root = root(placement);
    let mut all = Vec::new();
    for path in session.sources().keys() {
        if !path.starts_with(&root) || !path.ends_with(".json") {
            continue;
        }
        let bytes = session
            .bytes_of(path)
            .ok_or_else(|| format!("{path} could not be read"))?;
        let record = KeptSample::read(bytes).map_err(|why| format!("{path}: {why}"))?;
        let folder = KeptSample::folder(placement, record.session);
        if record.placement != placement || !path.starts_with(&format!("{folder}/")) {
            return Err(format!(
                "{path} is kept under {root} and names placement {} in session {}",
                record.placement, record.session
            ));
        }
        let member = format!("{folder}/{}", record.file);
        let body = session
            .bytes_of(&member)
            .ok_or_else(|| format!("{path} keeps {member}, which the project does not hold"))?;
        record.check(body).map_err(|why| format!("{member}: {why}"))?;
        all.push(Kept {
            path: path.clone(),
            body: body.to_vec(),
            record,
        });
    }
    all.sort_by_key(|k| (k.record.captured_at_ms, k.record.session, k.record.sequence));
    Ok(all)
}

/// Kept sample `n` (from 1) as a row on its recorded clock: captured at its capture stamp and
/// received the age it was kept at later, rounded up to the millisecond.
pub(crate) fn row(n: usize, kept: &Kept) -> Result<Row, String> {
    let k = &kept.record;
    let capture_ms = u64::try_from(k.captured_at_ms)
        .map_err(|_| format!("{} was captured before 1970, on no clock", kept.path))?;
    Ok(Row {
        line: n,
        unit: k.unit.clone(),
        session: k.session,
        sequence: k.sequence,
        capture_ms,
        receive_ms: capture_ms.saturating_add(k.age_ns.div_ceil(1_000_000)),
        expected: None,
    })
}

/// Rehearses the samples kept for `placement` of `session`, described as `described`, against
/// its binding now: the whole of what `Rehearse kept samples` decides. It reads the project
/// alone, stages nothing and reaches nothing live.
pub(crate) fn rehearse(
    session: &Session,
    placement: &str,
    described: &str,
) -> Result<Offline, String> {
    let all = Bindings::read(session.bytes_of(file::PATH))?;
    let Some(binding) = all.of(placement) else {
        return Err(format!(
            "Bind a unit to {described} first: a rehearsal is decided against its unit and session"
        ));
    };
    let interface = all
        .interface(placement)
        .ok_or_else(|| format!("{described} states no interface it expects"))?;
    let kept = kept(session, placement)?;
    if kept.is_empty() {
        return Err(format!(
            "No sample of {described} is kept yet: watch it live, retain consented samples and \
             keep the observations to rehearse"
        ));
    }
    let rows = kept
        .iter()
        .enumerate()
        .map(|(at, k)| row(at + 1, k))
        .collect::<Result<Vec<_>, _>>()?;
    let bound = recording::Bound {
        placement: placement.to_owned(),
        unit: binding.unit.clone(),
        session: binding.session,
        limit_ms: interface.max_age_ms,
    };
    let rehearsal = recording::rehearse_timed(
        &format!("the samples kept under {}", root(placement)),
        &rows,
        &bound,
        |index, row| {
            use lince_av::feed::observation::Capture;
            let sample = &kept[index].record;
            let at = row.capture_ms.saturating_mul(1_000_000);
            let capture = match sample.receiver {
                _ if sample.verdict.starts_with("unusable for control")
                    || sample.verdict.starts_with("refused: ") => Capture::unbounded(at, at),
                Some(t) => Capture {
                    device_ns: t.device_ns,
                    monotonic_ns: t.monotonic_ns,
                    offset_ns: t.offset_ns,
                    drift_ppm: t.drift_ppm,
                    error_ns: t.error_ns,
                },
                None if sample.camera.is_some() || sample.content_type == "image/jpeg" => {
                    Capture::unbounded(at, at)
                }
                // A scalar without a device clock records Cell receipt time.
                None => Capture::local(at, 0),
            };
            let now = capture.monotonic_ns.saturating_add(sample.age_ns);
            (capture, now)
        },
    );
    let mut offline = Offline {
        rehearsal,
        kept,
        shown: None,
    };
    offline.shown = offline.latest().map(|k| {
        observed::from_kept(
            &k.record,
            &k.path,
            Some(&k.body),
            binding.profile.reading_unit(),
        )
    });
    Ok(offline)
}

/// A kept JPEG frame as the viewer's RGBA picture, at the preview's size.
pub(crate) fn picture(kept: &Kept) -> Option<([u32; 2], Vec<u8>)> {
    if kept.record.content_type != "image/jpeg" {
        return None;
    }
    let decoded =
        image::load_from_memory_with_format(&kept.body, image::ImageFormat::Jpeg).ok()?;
    let rgba = image::imageops::resize(
        &decoded.to_rgba8(),
        PREVIEW[0],
        PREVIEW[1],
        image::imageops::FilterType::Triangle,
    );
    Some((PREVIEW, rgba.into_raw()))
}
