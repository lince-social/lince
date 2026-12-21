//! Consume only frames admitted by the Ailuros iroh receiver. Its Signal
//! subscription controls demand, authenticates the device and retains just
//! the newest encoded picture. Reframe those bytes for the ESP wire parser.
//!
//! Each turn also takes one leased observation of the head (Ailuros 16): its sensor occurrence,
//! installation, calibration revision, sequence, and the capture the Cell's receiver placed on
//! its own monotonic clock when the frame arrived, with the clock mapping's offset, drift and
//! bound ([`engine::ailuros::receiver::Receiver::picture_timing`]). The verdict shown beside the
//! feed is the whole-interval one — the age on the receiver's clock plus its bound against the
//! freshness limit, never the midpoint — so a frame the receiver did not time, from a camera
//! that declares no clock uncertainty, reads as unusable for control instead of fresh. The
//! session remembers what it was offered (`lince_av`'s `Admission`): a frame seen again keeps
//! the capture time it first came with, and a reversed sequence or a capture behind one already
//! seen is unusable for control, with its reason.
//!
//! The stop control is a button of this ordinary panel and the `stop` channel it writes to
//! ([`local_stop`]): it needs no projected view, so losing the projection does not take the stop
//! away.
//!
//! The same session serves a bound placement of an Ailuros project (Ailuros 03 **Bind device**):
//! [`panel`] draws the preview and the status, and [`start`] runs the session for the placement's
//! [`Target`] — its Signal, occurrence, unit and session — posting each observation's measured age
//! as a [`Seen`] beside the feed.
mod inspection;
#[cfg(test)]
mod offline_tests;
#[cfg(lince_vaapi)]
mod va;
#[cfg(not(lince_vaapi))]
mod va {
    pub(super) fn open() -> Result<Box<dyn lince_av::feed::decode::Decoder>, String> {
        Err("This build has no VA-API adapter. Linux requires libavcodec, libavutil and libva development files.".into())
    }
}
use super::{DOORWAY, FULL_HD, SURFACES};
use crate::driver::furnish_room::live::Setup;
use engine::signal_streams::{Channel, Snapshot};
use lince_av::feed::{
    Access, Binding, Clock, Descriptor, Encoding, Feeds, Image, Known, Motion, Transport, Viewer,
    decode::{Decoder, Pool},
    ingress::{EspWire, MAX_DATA, esp_picture},
    observation::{
        Admission, Capture, Lease, Observation, Origin, Reading, Scope, SensorRef, Validity,
    },
};
use lince_content::{
    image::{ImageFit, ImageKey},
    jobs::Poster,
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    style::{LayoutStyle, Sizing, Visual},
    world::World,
};
use lince_controls::look;
use std::{
    io::{self, Cursor, Read},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

struct Reader<S> {
    snapshot: S,
    chunk: Cursor<Vec<u8>>,
    last: Option<(String, u64)>,
}
impl<S: FnMut() -> Snapshot> Read for Reader<S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.chunk.read(buf)?;
        if n > 0 {
            return Ok(n);
        }
        let snapshot = (self.snapshot)();
        if snapshot.status == "Configuration changed" {
            return Err(io::Error::other("Camera configuration changed"));
        }
        let Some(value) = snapshot.value else {
            return Err(io::ErrorKind::WouldBlock.into());
        };
        let meta = &value.metadata;
        let id = (meta.epoch.clone(), meta.sequence);
        if self.last.as_ref() == Some(&id)
            || value.received.elapsed() >= Duration::from_nanos(lince_av::feed::vision::REF_TTL_NS)
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        if !value.authenticated_iroh
            || meta.content_type != "image/jpeg"
            || value.bytes.len() > MAX_DATA
        {
            return Err(io::Error::other("Expected an authenticated ESP iroh JPEG"));
        }
        self.last = Some(id);
        self.chunk = Cursor::new(esp_picture(
            &meta.epoch,
            meta.sequence,
            meta.captured_at,
            &meta.content_type,
            &value.bytes,
        ));
        self.chunk.read(buf)
    }
}

use crate::driver::ailuros_project::devices::leases::Worker;

struct Ui {
    poster: Poster,
    status: Signal<Arc<str>>,
    key: ImageKey,
    /// Where a bound placement's view takes each observation's measured age, when one asked.
    worker: Option<Worker>,
}

/// The newest frame the Cell's receiver accepted for a bound placement, as the session beside the
/// feed takes it: who signed it and where its capture lies on the receiver's clock (both from
/// the receiver, never from the frame), its age on that clock now with the whole bound, and why
/// the session refuses it as an observation of the bound unit, if it does.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Seen {
    pub(crate) sequence: u64,
    /// The device's own capture stamp, Unix milliseconds.
    pub(crate) captured_at_ms: i64,
    pub(crate) content_type: String,
    /// `None` when the producer is not an authenticated device.
    pub(crate) source: Option<engine::ailuros::receiver::Sourced>,
    pub(crate) age_ns: u64,
    /// Local observation instant. The Cell receiver has its own clock origin.
    pub(crate) measured_at_ns: u64,
    /// The bound on the capture time; `None` without receiver timing.
    pub(crate) error_ns: Option<u64>,
    /// The whole-interval verdict against the placement's limit, in words.
    pub(crate) verdict: String,
    /// Why the frame is not an observation of the bound unit, if it is not.
    pub(crate) refused: Option<String>,
    /// The frame as it arrived, for a sample the operator consents to keep.
    pub(crate) bytes: Arc<[u8]>,
    /// The frame as an observation of the bound unit (Ailuros 16): its sensor occurrence and
    /// unit, its installation, the calibration revision it was taken under, its sequence, its
    /// capture on the receiver's clock with that clock mapping's offset, drift and bound, and
    /// its validity window. `None` when the receiver placed no capture time.
    pub(crate) observation: Option<Observation<()>>,
}

/// A frame of the unit `bound` at `sensor` as a live observation: its installation, the
/// calibration revision it is observed under, its sequence, its capture where the Cell's
/// receiver placed it on this process's monotonic clock (`timing`: the clock mapping's offset,
/// drift and bound), and the window it is valid for: from the earliest it can have been
/// captured, for the whole bound on either side and the placement's limit after it.
pub(crate) fn observation(
    sensor: SensorRef,
    installation: &str,
    bound: &Bound,
    sequence: u64,
    timing: &engine::ailuros::receiver::Timing,
) -> Observation<()> {
    let captured = capture(timing);
    Observation {
        sensor,
        installation: installation.to_owned(),
        calibration: bound.calibration.clone(),
        sequence,
        captured,
        validity: Validity::for_capture(&captured, bound.limit_ns),
        origin: Origin::Live,
        value: (),
    }
}

/// The receiver's placement of a capture, as an observation carries it.
pub(crate) fn capture(timing: &engine::ailuros::receiver::Timing) -> Capture {
    Capture {
        device_ns: timing.device_ns,
        monotonic_ns: timing.monotonic_ns,
        offset_ns: timing.offset_ns,
        drift_ppm: timing.drift_ppm,
        error_ns: timing.error_ns,
    }
}

/// What a bound placement's session admits: its binding, resolved on this Cell before the first
/// frame and every second after, and the interface it expects.
#[derive(Clone)]
pub(crate) struct Bound {
    pub(crate) binding: lince_ailuros::bench::Binding,
    pub(crate) content_type: String,
    pub(crate) limit_ns: u64,
    /// The calibration revision the unit is observed under (`lince_ailuros::sensing::revision`).
    pub(crate) calibration: String,
}
pub(crate) const PREVIEW: [u32; 2] = [192, 108];
const VIEWERS: [Viewer; 3] = [Viewer(1), Viewer(2), Viewer(3)];
/// The freshness limit a control consumer takes an observation under (Ailuros 16's synthetic
/// 100 ms).
const FRESH_NS: u64 = 100_000_000;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// The local stop, reachable without the projected view: it writes to the session's stop channel
/// and reads nothing of the display. `false` when the session has already ended.
pub(crate) fn local_stop(stop: &mpsc::Sender<()>) -> bool {
    stop.try_send(()).is_ok()
}
impl Ui {
    fn update(&self, report: String, preview: Option<Vec<u8>>) {
        if let Some(worker) = &self.worker {
            return worker.camera(report, preview);
        }
        let (key, status) = (self.key, self.status);
        self.poster.post(move |w| {
            if w.peek(status).is_some() {
                if let Some(samples) = preview {
                    let rgba: Vec<u8> = samples.into_iter().flat_map(|y| [y, y, y, 255]).collect();
                    w.set_image_pixels(key, PREVIEW, rgba.into());
                }
                w.set(status, report.into());
            }
        });
    }

    /// Posts one observation's measured age, or `None` once the session ended.
    fn seen(&self, seen: Option<Seen>) {
        if let Some(worker) = &self.worker { worker.seen(seen); }
    }
}

#[derive(Clone)]
struct Camera {
    engine: Arc<engine::Engine>,
    handle: tokio::runtime::Handle,
    signal: String,
    place: u64,
    /// The sensor occurrence and unit each observation names, and the installation (placement
    /// and session) it is taken under.
    occurrence: String,
    unit: String,
    installation: String,
    /// The binding a bound placement's session admits frames for; `None` for the Laboratory's
    /// own camera panel.
    bound: Option<Bound>,
}
impl Camera {
    /// Resolves the bound placement's binding against this Cell's enrolment now, answering the
    /// key epoch its frames must be signed under.
    fn resolve(&self) -> Result<Option<i64>, String> {
        let Some(bound) = &self.bound else {
            return Ok(None);
        };
        // A camera of the computer running the Workspace has no enrolment: its own refusal.
        let Some(device) = bound.binding.device.as_deref() else {
            return bound.binding.resolve(None).map(Some);
        };
        let found = self
            .handle
            .block_on(self.engine.ailuros_enrolled(device))
            .map_err(err)?
            .map(|e| lince_ailuros::bench::Enrolled {
                device: e.device,
                signal: e.signal,
                key_epoch: e.key_epoch,
                enabled: e.enabled,
                expired: e.expired,
            });
        bound.binding.resolve(found.as_ref()).map(Some)
    }

    /// The newest accepted frame of `channel`, taken as an observation of the bound unit.
    fn seen(&self, channel: &Channel, resolved: Option<i64>) -> Option<Seen> {
        let (bound, resolved) = (self.bound.as_ref()?, resolved?);
        let value = channel.snapshot().value?;
        let measured_at_ns = lince_wire::time::now_ns();
        let now = self.engine.ailuros_receiver.now_ns();
        let source = value.source.clone();
        let mut refused = bound
            .binding
            .source(
                source.as_ref().map(|s| s.device.as_str()),
                source.as_ref().map_or(0, |s| s.key_epoch),
                resolved,
            )
            .err();
        if refused.is_none() && value.metadata.content_type != bound.content_type {
            refused = Some(format!(
                "the frame is {}, and the placement expects {}",
                value.metadata.content_type, bound.content_type
            ));
        }
        let (age_ns, error_ns, verdict) = match &source {
            Some(s) => (
                now.saturating_sub(s.received.timing.monotonic_ns),
                Some(s.received.timing.error_ns),
                match s.received.fresh_for(now, bound.limit_ns) {
                    Ok(()) => format!(
                        "admitted: the whole age interval lies within {} ms",
                        bound.limit_ns / 1_000_000
                    ),
                    Err(why) => why,
                },
            ),
            None => (
                u64::try_from(value.received.elapsed().as_nanos()).unwrap_or(u64::MAX),
                None,
                "unusable for control: the receiver placed no capture time".to_owned(),
            ),
        };
        let observation = source.as_ref().map(|s| {
            observation(
                SensorRef::occurrence(&self.occurrence).with_unit(&self.unit),
                &self.installation,
                bound,
                value.metadata.sequence,
                &s.received.timing,
            )
        });
        Some(Seen {
            sequence: value.metadata.sequence,
            captured_at_ms: value.metadata.captured_at,
            content_type: value.metadata.content_type.clone(),
            source,
            observation,
            age_ns,
            measured_at_ns,
            error_ns,
            verdict,
            refused,
            bytes: value.bytes.clone(),
        })
    }

    fn authorized_channel(&self) -> Result<Arc<Channel>, String> {
        self.handle.block_on(self.channel())
    }
    async fn channel(&self) -> Result<Arc<Channel>, String> {
        let settings = self.engine.ailuros_receiver_settings().await.map_err(err)?;
        if !settings.enabled || !settings.iroh {
            return Err("Enable the Cell’s iroh hardware receiver first".into());
        }
        let channel = self
            .engine
            .stream_channel(&self.signal, None)
            .await
            .map_err(err)?;
        if !channel.config.source_url.is_empty() || channel.config.value_type == "scalar" {
            return Err("Select a memory-only camera Signal without an upstream URL".into());
        }
        Ok(channel)
    }

    fn run(
        self,
        ui: &Ui,
        mut stop: mpsc::Receiver<()>,
        mut inspection: inspection::Session,
    ) -> Result<String, String> {
        let sensor = SensorRef::occurrence(&self.occurrence).with_unit(&self.unit);
        let standalone = if ui.worker.is_none() {
            Some((
                Lease::take(Scope::Capture, sensor.clone(), None).ok_or("Capture revoked")?,
                Lease::take(Scope::View, sensor, None).ok_or("Viewing revoked")?,
            ))
        } else { None };
        // A shared Signal can already hold a frame when we subscribe.
        let mut authority = self.engine.watch_query_changes();
        // A bound placement's binding resolves on this Cell before anything is attached.
        let resolved = self.resolve()?;
        let channel = self.authorized_channel()?;
        let decoder = va::open()?;
        let name = decoder.name().to_owned();
        let upstream = channel.clone();
        let provider = EspWire::new(move || {
            let mut stream = upstream.subscribe().map_err(err)?;
            Ok(Box::new(Reader {
                snapshot: move || stream.updates.borrow_and_update().clone(),
                chunk: Cursor::default(),
                last: None,
            }))
        });
        let input = Arc::new(std::sync::Mutex::new(
            attach(self.place, self.signal.clone(), provider, decoder)?
        ));
        // Advertise the existing receiver without granting another viewer.
        // A separate local consent is required in the selected Square.
        let publication=crate::geist::media::shared::publish(&ui.poster,input.clone(),DOORWAY);
        let started = Instant::now();
        // This session's memory as the frames' control consumer (Ailuros 16): a frame offered
        // again is judged on the capture recorded the first time, a lower sequence after a higher
        // one is a reversal, and a capture behind one already seen is a clock reset.
        let mut admission = Admission::new(Scope::Control);
        let mut recheck = started;
        let mut last_ui = None;
        let mut tick = Instant::now();
        while matches!(stop.try_recv(), Err(mpsc::error::TryRecvError::Empty)) {
            if standalone.as_ref().is_some_and(|(capture,view)| !capture.current() || !view.current())
                || ui.worker.as_ref().is_some_and(|worker| !worker.current()) {
                return Err("Camera access ended".into());
            }
            if recheck.elapsed() >= Duration::from_secs(1)
                || authority.has_changed().unwrap_or(true)
            {
                authority.borrow_and_update();
                if self.resolve()? != resolved {
                    return Err(
                        "The bound unit's key epoch changed; watch the placement again".into(),
                    );
                }
                let current = self.authorized_channel()?;
                if !Arc::ptr_eq(&current, &channel) {
                    return Err("Camera access changed".into());
                }
                recheck = Instant::now();
            }
            let mut feeds=input.lock().map_err(|_|"The camera session stopped")?;
            let now = lince_wire::now_ns();
            feeds.pump(now);
            inspection.pump(&self, &channel, &mut feeds, now);
            let state = feeds.status(DOORWAY).ok_or("No camera status")?.clone();
            if let lince_av::feed::Status::Failed(reason) = &state {
                return Err(reason.clone());
            }
            if last_ui.as_ref() != Some(&state) || tick.elapsed() >= Duration::from_millis(160) {
                tick = Instant::now();
                last_ui = Some(state.clone());
                let views = VIEWERS
                    .into_iter()
                    .map(|v| feeds.view(DOORWAY, v, now).map_err(err))
                    .collect::<Result<Vec<_>, _>>()?;
                let stats = feeds.stats(DOORWAY).ok_or("Missing camera counters")?;
                let mut report = format!(
                    "{name} · place {} · {state:?}\n{} decoded · {} malformed · {} unsupported · {} dropped",
                    self.place, stats.decoded, stats.malformed, stats.unsupported, stats.dropped
                );
                // One leased observation of the head: identity, calibration revision, sequence,
                // and the capture the Cell's receiver placed on its own clock when the frame
                // arrived, found by the frame's sequence under the device and key epoch that
                // signed the stream. The reference goes straight back: the verdict needs its
                // metadata, not its pixels.
                let signer = channel
                    .snapshot()
                    .value
                    .and_then(|v| v.source.as_ref().map(|s| (s.device.clone(), s.key_epoch)));
                let receiver = &self.engine.ailuros_receiver;
                let mut restriction = None;
                if let Ok(seen) = feeds.observe_timed(
                    DOORWAY,
                    VIEWERS[0],
                    now,
                    SensorRef::occurrence(&self.occurrence).with_unit(&self.unit),
                    &self.installation,
                    FRESH_NS,
                    |sequence| {
                        let (device, epoch) = signer.as_ref()?;
                        let Some(recorded) = receiver.recorded_picture(device, *epoch, sequence) else {
                            restriction = Some("unusable for control: no capture for this camera session");
                            return Some(Capture::unbounded(0, 0));
                        };
                        restriction = recorded.unusable_for_control();
                        Some(capture(&recorded.timing))
                    },
                ) {
                    // A capture the receiver placed is judged on the receiver's clock, by this
                    // session's memory of what it was offered.
                    let verdict = match restriction {
                        Some(why) => why.to_owned(),
                        None => admission.admit(&seen, receiver.now_ns(), &seen.validity, FRESH_NS).reason(),
                    };
                    report.push_str(&format!(
                        "\nObservation · {} · calibration {} · sequence {} · captured {:.3} s ± \
                         {} · {}",
                        seen.sensor.occurrence,
                        seen.calibration,
                        seen.sequence,
                        seen.captured.monotonic_ns as f64 / 1e9,
                        match seen.captured.error_ns {
                            Capture::UNBOUNDED => "unbounded".to_owned(),
                            error => format!("{:.3} ms", error as f64 / 1e6),
                        },
                        verdict
                    ));
                    if let Reading::Frame(reference) = &seen.value {
                        feeds.release_ref(reference);
                    }
                }
                // All bound panels share the same accepted frame and capture authority.
                if let Some(observed) = self.seen(&channel, resolved) {
                    ui.seen(Some(observed));
                }
                let mut preview = None;
                if let Some(lease) = views[0].pixels.as_ref() {
                    let shared = views
                        .iter()
                        .filter(|v| v.pixels.as_ref().is_some_and(|p| p.same(lease)))
                        .count();
                    let buffer = lease.dma_buf().ok_or("No hardware surface")?;
                    report.push_str(&format!("\n{:?} · generation {} · {shared} viewers on surface {} · linear NV12 dma-buf · pitch {} · offsets {:?}",lease.size(),feeds.generation(DOORWAY).unwrap_or_default(),lease.id(),lease.layout().pitch,buffer.offsets()));
                    preview = lease.luma_sampled(PREVIEW);
                    if preview.is_none() {
                        report.push_str("\nDriver does not allow CPU preview mapping");
                    }
                }
                ui.update(report, preview);
            }
            drop(feeds);
            std::thread::sleep(Duration::from_millis(16));
        }
        drop(publication);
        let mut feeds=input.lock().map_err(|_|"The camera session stopped")?;
        revoke(&mut feeds)
    }
}

fn attach(
    place: u64,
    signal: String,
    provider: EspWire,
    decoder: Box<dyn Decoder>,
) -> Result<Feeds, String> {
    let pool = Pool::new(SURFACES, FULL_HD).ok_or("Invalid camera pool")?;
    let mut feeds = Feeds::new(pool, vec![decoder]);
    let descriptor = Descriptor {
        source: DOORWAY,
        provider: "ailuros.wire".into(),
        camera: "ESP camera".into(),
        view: 0,
        revision: 1,
        binding: Binding {
            place,
            component: None,
            frame: "room".into(),
        },
        pose: Known::Unknown,
        motion: Motion::Static,
        image: Image {
            advertised: FULL_HD,
            delivered: None,
            encoding: Encoding::Jpeg,
            still: false,
            rate: Known::Unknown,
        },
        intrinsics: Known::Unknown,
        shutter: Known::Unknown,
        clock: Clock {
            domain: "ESP wall clock".into(),
            uncertainty_ns: Known::Unknown,
        },
    };
    feeds
        .attach(
            descriptor,
            Transport {
                endpoint: signal,
                credential: None,
            },
            Box::new(provider),
        )
        .map_err(err)?;
    for viewer in VIEWERS {
        feeds.grant(DOORWAY, viewer, Access::Pixels).map_err(err)?;
    }
    Ok(feeds)
}

fn revoke(feeds: &mut Feeds) -> Result<String, String> {
    for viewer in VIEWERS {
        feeds.revoke(DOORWAY, viewer).map_err(err)?;
    }
    Ok(format!(
        "Revoked · {} held surfaces · {} frame references",
        feeds.pool().held(),
        feeds.refs_held(DOORWAY)
    ))
}

pub(crate) fn show(w: &mut World, page: NodeIdx) {
    use image::ImageEncoder;
    let Some(setup) = w.ext::<Setup>() else {
        return;
    };
    let fill = || LayoutStyle::default().w(Sizing::Fill(1.));
    let status = w.signal(Arc::<str>::from(
        "Waiting for an authenticated Ailuros camera.",
    ));
    look::paragraph(
        w,
        page,
        look::SMALL,
        look::MUTED,
        "Enable the Cell’s iroh hardware receiver and select an enrolled JPEG camera Signal. The three local viewers share one surface. The preview samples its luma plane.",
    );
    let signal = look::input(w, page, fill(), "Camera Signal UID", "", 64);
    let place = look::input(w, page, fill(), "Place number", "", 24);
    w.part_key(signal,"geist-authority");
    w.part_key(place,"geist-authority");
    let mut png = Vec::new();
    let blank = vec![0; PREVIEW[0] as usize * PREVIEW[1] as usize];
    if image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&blank, PREVIEW[0], PREVIEW[1], image::ExtendedColorType::L8)
        .is_err()
    {
        return;
    }
    let key = w.image_from_bytes(png.into());
    let [tw, th] = lince_av::feed::vision::THUMB;
    let mut preview = Vec::new();
    if image::codecs::png::PngEncoder::new(&mut preview)
        .write_image(
            &vec![0; (tw * th) as usize],
            tw,
            th,
            image::ExtendedColorType::L8,
        )
        .is_err()
    {
        return;
    }
    let image = w.image_from_bytes(preview.into());
    w.image(
        page,
        LayoutStyle::default().fixed(192., 108.),
        Visual::NONE,
        key,
        ImageFit::Contain,
    );
    let running = std::rc::Rc::new(std::cell::RefCell::new(None::<mpsc::Sender<()>>));
    let controls = inspection::show(w, page, setup.0.clone(), image);
    let inspect = controls.clone();
    let start = running.clone();
    let attach=look::button(w, page, "Attach camera and grant three views", move |w| {
        if start.borrow().as_ref().is_some_and(|tx| !tx.is_closed()) {
            return;
        }
        let (Some(handle), Some(engine)) = (setup.0.runtime(), setup.0.engine()) else {
            return;
        };
        let signal = look::field_text(w, signal);
        let Ok(place) = look::field_text(w, place).parse::<u64>() else {
            w.set(status, "Enter a numeric place ID".into());
            return;
        };
        if place == 0 || !nucleus::valid_uid(&signal, "r") {
            w.set(status, "Select a place and camera Signal UID".into());
            return;
        }
        let camera = Camera {
            engine,
            handle,
            unit: signal.clone(),
            signal,
            place,
            occurrence: "Ailuros head".into(),
            installation: "head".into(),
            bound: None,
        };
        let ui = Ui {
            poster: w.poster(),
            status,
            key,
            worker: None,
        };
        let (tx, rx) = mpsc::channel(1);
        *start.borrow_mut() = Some(tx);
        let (requests, queue) = mpsc::channel(1);
        *inspect.sender.borrow_mut() = Some(requests);
        let session = inspection::Session::new(queue);
        let blank = blank.clone();
        if std::thread::Builder::new()
            .name("camera-vaapi".into())
            .spawn(move || {
                let report = camera.run(&ui, rx, session).unwrap_or_else(|e| e);
                ui.update(report, Some(blank));
            })
            .is_err()
        {
            w.set(status, "Could not start the camera worker".into());
        }
    });
    w.part_key(attach,"geist-authority");
    look::paragraph(w,page,look::SMALL,look::MUTED,
        "You can grant one extra silent view in a Square’s Authorized video and sound editor. Revoking here also stops that view.");
    let revoke=look::button(w, page, "Revoke all three views", move |_| {
        controls.stop();
        if let Some(tx) = running.borrow().as_ref() {
            // The local stop: this panel's own channel, reached without the projected view.
            local_stop(tx);
        }
    });
    w.part_key(revoke,"geist-authority");
    look::value_label(
        w,
        page,
        fill(),
        look::BODY,
        look::INK,
        "Live camera",
        move |w| w.get(status),
    );
}

/// The live view of a bound placement: the preview the session paints, the lines it reports and
/// the measured age of its latest observation.
pub(crate) struct Panel {
    /// The preview image, which a bound USB camera's session paints too.
    pub(crate) key: ImageKey,
    /// The preview's node, where `Calibrate sensor` marks a reference point (Ailuros 16). Every
    /// session paints the whole frame scaled into it, so a press at a fraction of its width and
    /// height is that fraction of the frame's.
    pub(crate) preview: NodeIdx,
    blank: Vec<u8>,
    pub(crate) status: Signal<Arc<str>>,
    pub(crate) seen: Signal<Option<Seen>>,
}

/// Which camera a bound placement watches, and the identity its observations are taken under.
pub(crate) struct Target {
    /// The placement, as the observations name their sensor occurrence.
    pub(crate) occurrence: String,
    /// The placement under its current session.
    pub(crate) installation: String,
    /// The binding and the interface the session admits frames for.
    pub(crate) bound: Bound,
}

/// Draws the preview and the `Live camera` line under `parent`, for [`start`] to fill.
pub(crate) fn panel(w: &mut World, parent: NodeIdx) -> Option<Panel> {
    use image::ImageEncoder;
    let mut png = Vec::new();
    let blank = vec![0; PREVIEW[0] as usize * PREVIEW[1] as usize];
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&blank, PREVIEW[0], PREVIEW[1], image::ExtendedColorType::L8)
        .ok()?;
    let key = w.image_from_bytes(png.into());
    let preview = w.image(
        parent,
        LayoutStyle::default().fixed(192., 108.),
        Visual::NONE,
        key,
        ImageFit::Contain,
    );
    // A named picture: what it shows is said in words by `Live camera` under it.
    w.semantics(
        preview,
        lince_content::rows::Semantics {
            role: lince_content::rows::Role::Image,
            name: Some("Live camera preview".into()),
            ..Default::default()
        },
    );
    let status = w.signal(Arc::<str>::from(
        "Not watching · press Watch live on a placement bound to a camera",
    ));
    let seen = w.signal(None::<Seen>);
    look::value_label(
        w,
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::BODY,
        look::INK,
        "Live camera",
        move |w| w.get(status),
    );
    Some(Panel {
        key,
        preview,
        blank,
        status,
        seen,
    })
}

/// Runs the camera session for `target`, painting into `panel`, and answers its local stop
/// ([`local_stop`]). Nothing is enabled here: the Cell's receiver and the device's own access
/// decide, every second, whether frames still arrive ([`Camera::run`]).
pub(in crate::driver) fn start(
    w: &mut World,
    panel: &Panel,
    target: Target,
    worker: Worker,
) -> Result<mpsc::Sender<()>, String> {
    let setup = w
        .ext::<Setup>()
        .ok_or("No Cell is open in this window, so no camera can be reached")?;
    let (Some(handle), Some(engine)) = (setup.0.runtime(), setup.0.engine()) else {
        return Err("Waiting for the Cell to open; try again once it has".into());
    };
    let binding = &target.bound.binding;
    let Some(signal) = binding.signal.as_deref() else {
        return Err(format!(
            "{} publishes to no Signal: it is {}",
            binding.unit,
            binding.host().describe()
        ));
    };
    if !nucleus::valid_uid(signal, "r") {
        return Err(format!("{signal} is not a Signal UID"));
    }
    let camera = Camera {
        engine,
        handle,
        signal: signal.to_owned(),
        // A project placement is no Workspace place: the descriptor names none.
        place: 0,
        occurrence: target.occurrence,
        unit: binding.unit.clone(),
        installation: target.installation,
        bound: Some(target.bound),
    };
    let ui = Ui {
        poster: w.poster(),
        status: panel.status,
        key: panel.key,
        worker: Some(worker),
    };
    let (tx, rx) = mpsc::channel(1);
    // No inspection is offered from a bound placement: its request channel closes at once.
    let (_, queue) = mpsc::channel(1);
    let session = inspection::Session::new(queue);
    let blank = panel.blank.clone();
    w.set(panel.status, Arc::from("Attaching the bound camera…"));
    std::thread::Builder::new()
        .name("camera-bench".into())
        .spawn(move || {
            let report = camera.run(&ui, rx, session).unwrap_or_else(|e| e);
            ui.seen(None);
            ui.update(report, Some(blank));
        })
        .map_err(|_| "Could not start the camera worker".to_string())?;
    Ok(tx)
}
