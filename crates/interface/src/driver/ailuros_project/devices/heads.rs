//! `Watch live` for the two units to begin with (Ailuros 03, the shortest usable path), reusing
//! what Ailuros already has rather than a path of their own:
//!
//! - **The separate RISC-V scalar head** ([`readings`]): its binding resolves against this Cell's
//!   own enrolment every turn, the way a camera board's does, and its newest reading is the one
//!   the Cell's receiver accepted on `/ailuros/readings` for that enrolled device and Signal
//!   ([`engine::Engine::ailuros_latest_reading`]). A reading signed under another key epoch, or
//!   by another device, is refused as an observation of the unit.
//! - **A purchased USB camera** ([`usb`]): the camera is found by the name it was bound under,
//!   through the media adapter's own camera list and camera, which refuse where physical
//!   cameras are not allowed, and its frames are painted into the same live viewer a camera
//!   board's are.
//!
//! - **An inertial head** ([`inertial`]): six axes are no single Signal quantity, so they arrive
//!   on the device's authenticated stream as `text/inertial` samples, each timed by the Cell's
//!   receiver as a camera frame is, and are read through the same binding, resolution and source
//!   checks.
//!
//! Each session posts its newest observation ([`Observed`]) and its connection state beside the
//! viewer, and ends on `Stop live view` (its `stop` channel), on a refusal or when the unit stops
//! answering, with the reason in the viewer's status.
//!
//! **A head's decimal is an observation of the placement's quantity** (Ailuros 16): it is read
//! as the counts, temperature, airflow or inertial reading the placement measures, through the
//! unit's correction curve when it has one, and taken as an observation naming the placement,
//! the installation, the calibration revision, the sequence, its capture on the Cell receiver's
//! clock with its bound and its validity window ([`observed::scalar`]). A decimal that is no
//! reading of that quantity is refused by name and never held for `Keep sample`.
//!
//! Each also holds its newest observation in its [`Slot`], whole, for `Keep sample`: the scalar
//! head's signed reading, or the USB camera's newest frame at the size the camera is asked to
//! open at ([`WANT_SIZE`]) rather than the preview's. Nothing held is kept unless the operator
//! keeps it.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lince_ailuros::bench::{self as file, Binding, Enrolled, Interface, Measured};
use lince_av::camera::{Camera, CameraState, Frame, WANT_SIZE};
use lince_av::feed::observation::{Admission, Capture, Scope};
use lince_content::reactive::{RtExt, Signal};
use lince_content::runs::RunState;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_hand_input::HandTracker;
use lince_media_components::{Request, request};
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TryRecvError;

use super::observed::{self, Observed, Occurrence};
use crate::driver::camera_feeds::live::{PREVIEW, Panel};
use crate::driver::furnish_room::live::Setup;

/// How often a scalar head's newest reading is read again: half Karma's shortest cooldown.
const READING_TURN: Duration = Duration::from_millis(500);
/// How often a USB camera's newest frame is taken.
const FRAME_TURN: Duration = Duration::from_millis(40);

/// The newest observation a scalar head's or a USB camera's session holds for `Keep sample`.
#[derive(Clone, Debug)]
pub(crate) enum Held {
    /// A signed reading the Cell accepted from the bound head.
    Reading {
        device: String,
        key_epoch: i64,
        sequence: u64,
        value: String,
        /// When the Cell accepted it, Unix milliseconds: the instant its age is counted from.
        received_at_ms: i64,
        age_ns: u64,
        verdict: String,
        /// `text/decimal` for a reading, [`file::INERTIAL`] for an inertial head's sample.
        content_type: &'static str,
        /// Where the Cell's receiver placed its capture, when it did (Ailuros 16).
        timing: Option<file::Timing>,
        /// The decimal read as the placement's quantity: what a kept reading's raw block keeps.
        measured: Measured,
    },
    /// A frame of the bound USB camera, numbered on from the session's kept samples.
    Frame {
        frame: Frame,
        sequence: u64,
        /// When it was captured, Unix milliseconds on this computer's clock.
        captured_ms: i64,
        age_ns: u64,
        verdict: String,
    },
}

/// Where a session holds its newest observation, read by `Keep sample` on the view's thread.
pub(crate) type Slot = Arc<Mutex<Option<Held>>>;

/// Where a USB camera's session holds its newest frame, and the number its first frame takes.
pub(crate) struct Numbered {
    pub(crate) slot: Slot,
    pub(crate) first: u64,
}

/// Holds `held` in `slot`, handing back what it replaces.
fn hold(slot: &Slot, held: Held) -> Option<Held> {
    slot.lock().ok().and_then(|mut s| s.replace(held))
}

/// Unix milliseconds on this computer's clock.
fn wall_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Whether the view asked the session to stop, or left it.
fn stopped(rx: &mut mpsc::Receiver<()>) -> bool {
    !matches!(rx.try_recv(), Err(TryRecvError::Empty))
}

use super::leases::{Hands, Worker};

/// The receiver's timing in the form a kept sample's record keeps it.
fn kept_timing(t: &engine::ailuros::receiver::Timing) -> file::Timing {
    file::Timing {
        device_ns: t.device_ns,
        monotonic_ns: t.monotonic_ns,
        offset_ns: t.offset_ns,
        drift_ppm: t.drift_ppm,
        error_ns: t.error_ns,
    }
}

/// One decimal the Cell accepted from the bound head, shown as `seen`: read as the placement's
/// quantity and taken as an observation at `at` when the receiver timed it, then held for `Keep
/// sample`. A decimal that is no reading of the placement's quantity is shown refused and is not
/// held.
///
/// The session is the observation's consumer (Ailuros 16): its `admission` remembers what it
/// was offered, so a repeat is judged on the capture recorded the first time it came, a lower
/// sequence after a higher one is a reversal and a capture behind one already seen, or ahead of
/// the receiver's clock `now_ns`, is a clock reset, each unusable for control with its reason.
/// Its age is counted on the receiver's clock when the receiver placed it, and from the Cell's
/// receipt (`received_ns` ago) when it did not.
#[allow(clippy::too_many_arguments)]
fn take(
    seen: Observed,
    reading: &engine::ailuros::LatestReading,
    content_type: &'static str,
    at: &Occurrence,
    binding: &Binding,
    interface: &Interface,
    received_ns: u64,
    held: &Slot,
    admission: &mut Admission,
    now_ns: u64,
) -> Observed {
    let sequence = u64::try_from(reading.sequence).unwrap_or(0);
    let measured = match &reading.timing {
        Some(timing) => observed::scalar(at, binding, interface, sequence, &reading.value, timing)
            .map(|(measured, observation)| (measured.clone(), Some((measured, observation)))),
        None => file::measured(interface, binding, &reading.value).map(|m| (m, None)),
    };
    let (measured, taken) = match measured {
        Ok(found) => found,
        Err(why) => return seen.refused(&why),
    };
    let seen = match &taken {
        Some((measured, observation)) => {
            let mut seen = seen.taken(measured, observation);
            // A reason the receiver gave stands; otherwise this consumer's memory decides.
            if reading.unusable.is_none() {
                let usable = admission.admit(
                    observation,
                    now_ns,
                    &observation.validity,
                    interface.max_age_ms.saturating_mul(1_000_000),
                );
                if !usable.admitted() {
                    seen.verdict = usable.reason();
                }
            }
            seen
        }
        None => seen,
    };
    let age_ns = reading
        .timing
        .map_or(received_ns, |t| now_ns.saturating_sub(t.monotonic_ns));
    hold(
        held,
        Held::Reading {
            device: reading.device.clone(),
            key_epoch: reading.key_epoch,
            sequence,
            value: reading.value.clone(),
            received_at_ms: reading.received_at_ms,
            age_ns,
            verdict: seen.verdict.clone(),
            content_type,
            timing: reading.timing.as_ref().map(kept_timing),
            measured,
        },
    );
    seen
}

/// Runs the scalar head bound by `binding` and answers its stop.
pub(super) fn readings(
    w: &mut World,
    post: Worker,
    panel: &Panel,
    observed: Signal<Option<Observed>>,
    held: Slot,
    binding: Binding,
    interface: Interface,
    at: Occurrence,
) -> Result<mpsc::Sender<()>, String> {
    let setup = w
        .ext::<Setup>()
        .ok_or("No Cell is open in this window, so no reading can be reached")?;
    let (Some(handle), Some(engine)) = (setup.0.runtime(), setup.0.engine()) else {
        return Err("Waiting for the Cell to open; try again once it has".into());
    };
    let Some(device) = binding.device.clone() else {
        return Err(format!("{} is no Karma device, so it sends no reading", binding.unit));
    };
    let (tx, mut rx) = mpsc::channel(1);
    w.set(panel.status, Arc::from("Attaching the bound scalar head…"));
    w.set(observed, None);
    std::thread::Builder::new()
        .name("bench-readings".into())
        .spawn(move || {
            // This session's memory as the readings' consumer, for the bench's control limit.
            let mut admission = Admission::new(Scope::Control);
            let ended = loop {
                if !post.current() || stopped(&mut rx) {
                    break "Capture stopped".to_owned();
                }
                // The binding resolves on this Cell every turn: a disabled, expired or moved
                // device ends the session.
                let found = match handle.block_on(engine.ailuros_enrolled(&device)) {
                    Ok(found) => found.map(|e| Enrolled {
                        device: e.device,
                        signal: e.signal,
                        key_epoch: e.key_epoch,
                        enabled: e.enabled,
                        expired: e.expired,
                    }),
                    Err(e) => break format!("The Cell could not read the enrolment: {e}"),
                };
                let epoch = match binding.resolve(found.as_ref()) {
                    Ok(epoch) => epoch,
                    Err(why) => break why,
                };
                let latest = match handle.block_on(engine.ailuros_latest_reading(&device)) {
                    Ok(latest) => latest,
                    Err(e) => break format!("The Cell could not read the head's readings: {e}"),
                };
                match latest {
                    Some(reading) => {
                        let signer = Some(reading.device.as_str());
                        match binding.source(signer, reading.key_epoch, epoch) {
                            Ok(()) => {
                                let now = wall_ms();
                                let receiver_now = engine.ailuros_receiver.now_ns();
                                let seen = observed::from_reading(
                                    &reading,
                                    &binding,
                                    &interface,
                                    now,
                                    receiver_now,
                                    "attached to the Cell's receiver · the head sends readings \
                                     itself",
                                );
                                let age_ms = now.saturating_sub(reading.received_at_ms);
                                let seen = take(
                                    seen,
                                    &reading,
                                    "text/decimal",
                                    &at,
                                    &binding,
                                    &interface,
                                    u64::try_from(age_ms).unwrap_or(0).saturating_mul(1_000_000),
                                    &held,
                                    &mut admission,
                                    receiver_now,
                                );
                                post.say(
                                    format!(
                                        "Watching {} · sequence {} · {}",
                                        binding.unit,
                                        reading.sequence,
                                        seen.freshness()
                                    ),
                                    Some(seen),
                                );
                            }
                            Err(why) => post.say(
                                format!(
                                    "Attached · the newest reading is not an observation of {}: \
                                     {why}",
                                    binding.unit
                                ),
                                None,
                            ),
                        }
                    }
                    None => post.say(
                        format!(
                            "Attached · the Cell has accepted no reading from {} yet",
                            binding.unit
                        ),
                        None,
                    ),
                }
                std::thread::sleep(READING_TURN);
            };
            post.say(ended, None);
        })
        .map_err(|e| format!("The reading session could not start: {e}"))?;
    Ok(tx)
}

/// Runs the inertial head bound by `binding` and answers its stop: its samples arrive on the
/// Signal it is enrolled for, as the Cell's authenticated stream ingress admits them
/// (`text/inertial`, six decimals each within the endpoint's range), each with the device that
/// signed the stream and its capture placed on the receiver's clock.
pub(super) fn inertial(
    w: &mut World,
    post: Worker,
    panel: &Panel,
    observed: Signal<Option<Observed>>,
    held: Slot,
    binding: Binding,
    interface: Interface,
    at: Occurrence,
) -> Result<mpsc::Sender<()>, String> {
    let setup = w
        .ext::<Setup>()
        .ok_or("No Cell is open in this window, so no sample can be reached")?;
    let (Some(handle), Some(engine)) = (setup.0.runtime(), setup.0.engine()) else {
        return Err("Waiting for the Cell to open; try again once it has".into());
    };
    let (Some(device), Some(signal)) = (binding.device.clone(), binding.signal.clone()) else {
        return Err(format!("{} is no Karma device, so it streams no sample", binding.unit));
    };
    let (tx, mut rx) = mpsc::channel(1);
    w.set(panel.status, Arc::from("Attaching the bound inertial head…"));
    w.set(observed, None);
    std::thread::Builder::new()
        .name("bench-inertial".into())
        .spawn(move || {
            let channel = match handle.block_on(engine.stream_channel(&signal, None)) {
                Ok(channel) => channel,
                Err(e) => {
                    return post.say(
                        format!(
                            "{} streams no samples here: {e}. An inertial head streams its six \
                             axes on a memory-only Signal; give the device one in Karma Castle",
                            binding.unit
                        ),
                        None,
                    );
                }
            };
            // Held for the session: a stream keeps its newest sample only while it has demand.
            let _demand = match channel.subscribe() {
                Ok(subscription) => subscription,
                Err(e) => return post.say(format!("The stream refused this view: {e}"), None),
            };
            // This session's memory as the samples' consumer, for the bench's control limit.
            let mut admission = Admission::new(Scope::Control);
            let ended = loop {
                if !post.current() || stopped(&mut rx) {
                    break "Capture stopped".to_owned();
                }
                if channel.is_closed() {
                    break "The Signal's stream configuration changed; watch the placement again"
                        .to_owned();
                }
                let found = match handle.block_on(engine.ailuros_enrolled(&device)) {
                    Ok(found) => found.map(|e| Enrolled {
                        device: e.device,
                        signal: e.signal,
                        key_epoch: e.key_epoch,
                        enabled: e.enabled,
                        expired: e.expired,
                    }),
                    Err(e) => break format!("The Cell could not read the enrolment: {e}"),
                };
                let epoch = match binding.resolve(found.as_ref()) {
                    Ok(epoch) => epoch,
                    Err(why) => break why,
                };
                match channel.snapshot().value {
                    None => post.say(
                        format!("Attached · {} has streamed no sample yet", binding.unit),
                        None,
                    ),
                    Some(value) => {
                        let source = value.source.as_ref();
                        let signed = binding.source(
                            source.map(|s| s.device.as_str()),
                            source.map_or(0, |s| s.key_epoch),
                            epoch,
                        );
                        let text = std::str::from_utf8(&value.bytes).ok();
                        match (signed, source, text) {
                            (Err(why), ..) => post.say(
                                format!(
                                    "Attached · the newest sample is not an observation of {}: \
                                     {why}",
                                    binding.unit
                                ),
                                None,
                            ),
                            (Ok(()), Some(source), Some(text))
                                if value.metadata.content_type == file::INERTIAL =>
                            {
                                let now = wall_ms();
                                let age_ms = i64::try_from(value.received.elapsed().as_millis())
                                    .unwrap_or(i64::MAX);
                                let reading = engine::ailuros::LatestReading {
                                    device: source.device.clone(),
                                    signal: signal.clone(),
                                    key_epoch: source.key_epoch,
                                    sequence: i64::try_from(value.metadata.sequence)
                                        .unwrap_or(i64::MAX),
                                    value: text.trim().to_owned(),
                                    issued_at: None,
                                    received_at_ms: now.saturating_sub(age_ms),
                                    timing: Some(source.received.timing),
                                    unusable: source
                                        .received
                                        .unusable_for_control()
                                        .map(str::to_owned),
                                };
                                let receiver_now = engine.ailuros_receiver.now_ns();
                                let mut seen = observed::from_reading(
                                    &reading,
                                    &binding,
                                    &interface,
                                    now,
                                    receiver_now,
                                    "attached to the device's authenticated stream through the \
                                     Cell's receiver",
                                );
                                seen.time = format!(
                                    "captured {} on the device's clock · accepted {} on the \
                                     Cell's clock",
                                    observed::stamp(value.metadata.captured_at),
                                    observed::stamp(reading.received_at_ms)
                                );
                                let seen = take(
                                    seen,
                                    &reading,
                                    file::INERTIAL,
                                    &at,
                                    &binding,
                                    &interface,
                                    u64::try_from(age_ms).unwrap_or(0).saturating_mul(1_000_000),
                                    &held,
                                    &mut admission,
                                    receiver_now,
                                );
                                post.say(
                                    format!(
                                        "Watching {} · sequence {} · {}",
                                        binding.unit,
                                        value.metadata.sequence,
                                        seen.freshness()
                                    ),
                                    Some(seen),
                                );
                            }
                            (Ok(()), ..) => post.say(
                                format!(
                                    "Attached · the newest sample is {}, and an inertial \
                                     placement takes {} samples timed by the Cell's receiver",
                                    value.metadata.content_type,
                                    file::INERTIAL
                                ),
                                None,
                            ),
                        }
                    }
                }
                std::thread::sleep(READING_TURN);
            };
            post.say(ended, None);
        })
        .map_err(|e| format!("The inertial session could not start: {e}"))?;
    Ok(tx)
}

/// Runs the USB camera bound by `binding` for the view `item` and answers its stop. The camera
/// is found by name through the media adapter; the session starts once it answers. Its frames
/// are held in `held.slot` and numbered from `held.first`, past every sample of the session
/// already kept, so a frame kept after the camera reopens never takes an earlier one's number.
pub(super) fn usb(
    w: &mut World,
    post: Worker,
    item: ItemId,
    panel: &Panel,
    observed: Signal<Option<Observed>>,
    held: Numbered,
    binding: Binding,
    interface: Interface,
    hands: Hands,
) -> Result<mpsc::Sender<()>, String> {
    let Some(name) = binding.camera.clone() else {
        return Err(format!(
            "{} is no camera of the computer running the Workspace",
            binding.unit
        ));
    };
    let (tx, rx) = mpsc::channel(1);
    // Held until the camera answers; dropped with a reason when it does not, which ends the
    // session for the view.
    let waiting = Rc::new(RefCell::new(Some(rx)));
    w.set(panel.status, Arc::from("Looking for the bound camera on this computer…"));
    w.set(observed, None);
    let panel_status = panel.status;
    let listing = request(w, item, Request::Cameras);
    w.on_run_end(listing, move |w, end| {
        w.forget_run(listing);
        if !post.current() { return; }
        let refuse = |_w: &mut World, why: String| {
            waiting.borrow_mut().take();
            post.say(why, None);
        };
        let list = match end {
            RunState::Done(Some(reply)) => reply.get::<Vec<(u32, String)>>().cloned(),
            RunState::Failed(why) => {
                return refuse(w, format!("The cameras could not be listed: {why}"));
            }
            _ => None,
        };
        let Some(list) = list else {
            return refuse(w, "The camera list ended without an answer".to_owned());
        };
        let Some(index) = list.iter().find(|(_, n)| *n == name).map(|(i, _)| *i) else {
            return refuse(
                w,
                format!(
                    "This computer lists no camera named {name:?}; connect it, or bind the camera \
                     it lists"
                ),
            );
        };
        let opening = request(w, item, Request::Camera(index));
        w.on_run_end(opening, move |w, end| {
            w.forget_run(opening);
            if !post.current() { return; }
            let camera = match end {
                RunState::Done(Some(reply)) => reply.get::<Camera>().cloned(),
                RunState::Failed(why) => {
                    waiting.borrow_mut().take();
                    return post.say(format!("The camera could not be reached: {why}"), None);
                }
                _ => None,
            };
            let (Some(camera), Some(rx)) = (camera, waiting.borrow_mut().take()) else {
                return post.say("The camera did not answer".into(), None);
            };
            post.say("Opening the camera…".to_owned(), None);
            let status = panel_status;
            let thread = std::thread::Builder::new()
                .name("bench-usb-camera".into())
                .spawn(move || {
                    let into = Sink {
                        post,
                        held: held.slot,
                        first: held.first,
                        hands,
                    };
                    frames(&camera, rx, &into, &binding, &interface);
                });
            if let Err(e) = thread && w.peek(status).is_some() {
                w.set(status, Arc::from(format!("The camera session could not start: {e}")));
            }
        });
    });
    Ok(tx)
}

/// Where a USB camera's session puts what it takes: the viewer, the observation beside it and
/// the slot `Keep sample` reads, with the number its first frame takes.
struct Sink {
    post: Worker,
    held: Slot,
    first: u64,
    /// Where hands seen in the camera's frames go, through the view's input gate (Ailuros 16).
    hands: Hands,
}

/// Where the hand model is kept, as the Hand Camera loads it.
fn hand_model() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.cache-lince-hand")
}

fn control_capture(last: &mut Option<u64>, frame: &Frame) -> Capture {
    if let Ok(error) = frame.error_ns
        && last.is_none_or(|previous| frame.at > previous)
    {
        *last = Some(frame.at);
        Capture::local(frame.at, error)
    } else {
        Capture::unbounded(frame.at, frame.at)
    }
}

/// Hands read from a camera's frames for the view's input gate, only while a registration is in
/// place: the tap and the model are opened on the first registered turn and let go after.
#[derive(Default)]
struct HandReader {
    tap: Option<lince_av::camera::Frames>,
    tracker: Option<HandTracker>,
    unavailable: Option<String>,
    /// Last frame admitted to this input stream. A repeat cannot complete a pinch.
    previous: Option<u64>,
    grant: Option<(ItemId, lince_hand_input::registration::LeaseToken)>,
    last: Option<u64>,
    pointer: Option<[f32; 2]>,
}

impl HandReader {
    /// One turn: offers the hands in the newest small frame to `input`'s gate.
    fn turn(&mut self, camera: &Camera, input: &super::hand::Input, first: u64) {
        if !input.registered() {
            *self = Self::default();
            return;
        }
        let grant = (input.item, input.token);
        if self.grant != Some(grant) {
            // A buffered tap, tracking history and pointer belong to one grant.
            *self = Self { grant: Some(grant), ..Self::default() };
        }
        if self.tap.is_none() {
            match camera.frames([320, 240], None) {
                Ok(tap) => self.tap = Some(tap),
                Err(e) => {
                    self.unavailable = Some(format!("the camera gave no frames for hands: {e}"));
                    return;
                }
            }
        }
        if self.tracker.is_none() && self.unavailable.is_none() {
            match HandTracker::load(&hand_model()) {
                Ok(tracker) => self.tracker = Some(tracker),
                Err(e) => self.unavailable = Some(format!("the hand model is unavailable: {e}")),
            }
        }
        let (Some(tap), Some(tracker)) = (&self.tap, &self.tracker) else {
            return;
        };
        let Some(mut frame) = tap.take() else {
            if self.last.is_some_and(|at| {
                lince_wire::time::now_ns().checked_sub(at)
                    .is_none_or(|age| age > lince_hand_input::registration::STALE_NS)
            }) {
                input.stalled();
                self.last = None;
                self.pointer = None;
            }
            return;
        };
        // The spacing of two decoded frames says nothing about the time they
        // spent in the driver queue. Only the acquisition can supply a bound.
        let captured = control_capture(&mut self.previous, &frame);
        self.last = captured.unbounded_because().is_none().then(|| captured.earliest_ns());
        let pixels = std::mem::take(&mut frame.rgb);
        if let Some(rgb) = image::RgbImage::from_raw(frame.size[0], frame.size[1], pixels) {
            // A frame the model cannot read shows no usable hand: the gate cancels on it.
            let (hands, confidence) = tracker.scored_hands(&rgb).unwrap_or_default();
            frame.rgb = rgb.into_raw();
            self.pointer = input.offer(first.saturating_add(frame.index), &captured, &hands, confidence);
        } else {
            input.stalled();
            self.pointer = None;
            self.last = None;
        }
        tap.give_back(frame);
    }
}

/// Takes the camera's newest frame each turn, paints it in the viewer, posts it beside it and
/// holds it whole for `Keep sample`.
fn frames(
    camera: &Camera,
    mut rx: mpsc::Receiver<()>,
    into: &Sink,
    binding: &Binding,
    interface: &Interface,
) {
    let post = &into.post;
    let taps = match camera.frames(PREVIEW, None) {
        Ok(taps) => taps,
        Err(e) => return post.say(format!("The camera could not be opened: {e}"), None),
    };
    // The frame `Keep sample` keeps, at the size the camera is asked to open at.
    let whole = match camera.frames(WANT_SIZE, None) {
        Ok(whole) => whole,
        Err(e) => return post.say(format!("The camera could not be opened: {e}"), None),
    };
    let mut reader = HandReader::default();
    let mut displayed: Option<Observed> = None;
    let ended = loop {
        if !post.current() || stopped(&mut rx) {
            break "Capture stopped".to_owned();
        }
        let input = into.hands.lock().ok().and_then(|active| active.clone());
        if let Some(input) = input {
            reader.turn(camera, &input, into.first);
        } else {
            reader = HandReader::default();
        }
        let state = camera.state();
        if let CameraState::Failed(why) = &state {
            break format!("The camera stopped: {why}");
        }
        if let Some(frame) = taps.take() {
            let size = match state {
                CameraState::Live { size } => size,
                _ => frame.size,
            };
            let now = lince_wire::time::now_ns();
            let age_ns = now.saturating_sub(frame.at);
            let stamp = observed::LocalFrame::new(binding, frame.at, frame.error_ns);
            let captured_ms =
                wall_ms().saturating_sub(i64::try_from(age_ns / 1_000_000).unwrap_or(i64::MAX));
            let mut rgba: Vec<u8> = frame
                .rgb
                .chunks_exact(3)
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect();
            if let Some([u,v]) = reader.pointer {
                // Draw on the display copy alone. Never modify a retained frame.
                let [width,height] = frame.size.map(|v|v as i32);
                let (x,y) = ((u*width as f32) as i32,(v*height as f32) as i32);
                for dy in -6_i32..=6 { for dx in -6_i32..=6 {
                    let (a,b,r) = (x+dx,y+dy,dx*dx+dy*dy);
                    if (0..width).contains(&a) && (0..height).contains(&b) && ((12..=32).contains(&r)||r<=1) {
                        let at = (b*width+a) as usize*4;
                        if let Some(px)=rgba.get_mut(at..at+4) {
                            px.copy_from_slice(if (16..=25).contains(&r)||r<=1 { &[40,255,224,255] } else { &[0,0,0,255] });
                        }
                    }
                }}
            }
            let (shown, index) = (frame.size, frame.index);
            taps.give_back(frame);
            let seen = observed::from_frame(
                binding,
                interface,
                size,
                into.first.saturating_add(index),
                stamp,
                now,
                captured_ms,
                "open on this computer · frames arrive as the camera takes them",
            );
            if let Some(full) = whole.take() {
                let now = lince_wire::time::now_ns();
                let age_ns = now.saturating_sub(full.at);
                let captured_ms = wall_ms()
                    .saturating_sub(i64::try_from(age_ns / 1_000_000).unwrap_or(i64::MAX));
                let verdict = observed::LocalFrame::new(binding, full.at, full.error_ns)
                    .verdict(now, interface.max_age_ms);
                let sequence = into.first.saturating_add(full.index);
                let held = Held::Frame {
                    frame: full,
                    sequence,
                    captured_ms,
                    age_ns,
                    verdict,
                };
                if let Some(Held::Frame { frame, .. }) = hold(&into.held, held) {
                    whole.give_back(frame);
                }
            }
            post.picture(shown, rgba);
            displayed = (seen.verdict == "fresh").then(|| seen.clone());
            post.say(
                format!(
                    "Watching {} · frame {} · {}{}",
                    binding.unit,
                    into.first.saturating_add(index),
                    seen.freshness(),
                    reader
                        .unavailable
                        .as_deref()
                        .map(|why| format!(" · hand input unavailable: {why}"))
                        .unwrap_or_default()
                ),
                Some(seen),
            );
        } else if let Some(view) = &mut displayed
            && view.expire_local(lince_wire::now_ns())
        {
            post.say(
                format!("Watching {} · waiting for the next frame · {}", binding.unit, view.freshness()),
                displayed.take(),
            );
        }
        std::thread::sleep(FRAME_TURN);
    };
    let blank = vec![0; (PREVIEW[0] * PREVIEW[1] * 4) as usize];
    post.picture(PREVIEW, blank);
    post.say(ended, None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::ailuros::LatestReading;
    use engine::ailuros::receiver::{NO_CAPTURE, Received, Receiver, Timing};
    use lince_ailuros::bench::{Bindings, Candidate, Device, Profile};

    const MS: u64 = 1_000_000;
    #[test]
    fn a_repeated_or_unbounded_driver_time_cannot_supply_the_next_hand_frame() {
        let mut previous = None;
        let mut frame = Frame {
            size: [1, 1],
            rgb: vec![0; 3],
            at: 910 * MS,
            error_ns: Ok(5 * MS),
            index: 1,
        };
        let accepted = control_capture(&mut previous, &frame);
        assert_eq!(accepted.age_interval_ns(1000 * MS), (85 * MS, 95 * MS));
        frame.index += 1;
        assert!(control_capture(&mut previous, &frame).unbounded_because().is_some());
        frame.at -= MS;
        assert!(control_capture(&mut previous, &frame).unbounded_because().is_some());
        frame.at = 920 * MS;
        frame.error_ns = Err("no timestamp");
        assert!(control_capture(&mut previous, &frame).unbounded_because().is_some());
        assert_eq!(previous, Some(910 * MS));
        frame.error_ns = Ok(5 * MS);
        assert_eq!(control_capture(&mut previous, &frame).earliest_ns(), 915 * MS);
    }

    /// The test's clock: a whole second plus 250 ms, so a head's whole-second stamp is placed
    /// 250 ms before its arrival, with a 500 ms bound.
    const T0_MS: i64 = 1_900_000_000_250;
    const T0_S: i64 = 1_900_000_000;
    const T0: u64 = T0_MS as u64 * MS;

    /// Ailuros 16, "Map device capture times into the receiver's monotonic clock. Bound offset,
    /// drift and timestamp error. Require the full estimated age interval to lie within the
    /// consumer's validity window. On clock reset, missing bounds or sequence reversal mark the
    /// observation unusable for control and explain why. Receiving an old frame again leaves its
    /// capture time unchanged."
    ///
    /// One scalar head's session, turn by turn, as `Watch live` runs it: the Cell's receiver
    /// times each reading on a deterministic clock, and the session, the readings' consumer at
    /// the placement's 2000 ms limit, judges each. Every age is a hand subtraction on that clock:
    /// a reading captured at T0 and judged at T0 + 1500 ms is 1500 ± 500 ms old, up to 2000 ms,
    /// inside the limit; judged again at T0 + 1600 ms, after the head sent it again, it is still
    /// captured at T0 (not at the repeat's arrival) and up to 2100 ms old, past it. A reversal
    /// and a clock reset are named, whether the receiver saw them or only this consumer did,
    /// and a reading the receiver did not time is never assumed fresh.
    #[test]
    fn a_head_session_judges_the_whole_age_interval_and_names_each_unusable_reading() {
        let clock = nucleus::execution::Execution::new([13; 32], T0_MS).expect("a clock");
        let mut all = Bindings::default();
        let device = Candidate::Karma(Device {
            uid: "e_t".into(),
            name: "T".into(),
            signal: "r_t".into(),
            stream: None,
        });
        let binding = all
            .bind("p1", Profile::Esp32C3, &device, "A")
            .expect("the head binds")
            .clone();
        let interface = all.interface("p1").cloned().expect("its interface");
        assert_eq!(interface.max_age_ms, 2_000);
        let at = Occurrence {
            occurrence: "p1".into(),
            installation: "p1/1".into(),
            calibration: "A installed from 1 · no pose calibration".into(),
        };
        let held = Slot::default();
        let mut admission = Admission::new(Scope::Control);
        // A reading as the Cell keeps it: the receiver's timing and its reason, if any.
        let kept = |sequence: i64, received: &Received| LatestReading {
            device: "e_t".into(),
            signal: "r_t".into(),
            key_epoch: 1,
            sequence,
            value: "2048".into(),
            issued_at: None,
            received_at_ms: 0,
            timing: Some(received.timing),
            unusable: received.unusable_for_control().map(str::to_owned),
        };
        // One turn of the session at `now_ns` on the receiver's clock and `now_ms` on the wall:
        // the line's freshness, and the verdict and age the reading is held with.
        let mut turn = |reading: &LatestReading, now_ns: u64, now_ms: i64| {
            let seen = observed::from_reading(reading, &binding, &interface, now_ms, now_ns, "-");
            let received_ns = u64::try_from(now_ms - reading.received_at_ms).unwrap_or(0) * MS;
            let seen = take(
                seen,
                reading,
                "text/decimal",
                &at,
                &binding,
                &interface,
                received_ns,
                &held,
                &mut admission,
                now_ns,
            );
            let slot = held.lock().expect("the slot");
            let Some(Held::Reading {
                verdict, age_ns, ..
            }) = slot.as_ref()
            else {
                panic!("the reading is held")
            };
            assert_eq!(verdict, &seen.verdict, "it is held with the verdict shown");
            (seen.freshness(), *age_ns)
        };

        clock.with(|| {
            let receiver = Receiver::default();

            // Captured at T0 (offset 250 ms, bound 500 ms), judged 1500 ms later.
            let first = receiver.receive("e_t", 1, 41, T0_S);
            assert_eq!(
                (first.timing.monotonic_ns, first.timing.offset_ns, first.timing.error_ns),
                (T0, 250_000_000, 500 * MS)
            );
            assert_eq!(first.timing.drift_ppm, 0.0);
            assert_eq!(
                turn(&kept(41, &first), T0 + 1_500 * MS, 0),
                (
                    "1500 ms old ± 500 ms · at most 2000 ms accepted · fresh: the whole age \
                     interval lies within 2000 ms"
                        .to_owned(),
                    1_500 * MS
                )
            );

            // Sent again 1600 ms after its capture: the repeat keeps the capture time, so the
            // reading is 1600 ± 500 ms old, and its oldest end is past the limit.
            clock.set_time(T0_MS + 1_600).expect("the clock moves");
            let again = receiver.receive("e_t", 1, 41, T0_S);
            assert_eq!(again.timing, first.timing, "a repeat keeps its capture time");
            assert_eq!(
                turn(&kept(41, &again), receiver.now_ns(), 0),
                (
                    "1600 ms old ± 500 ms · at most 2000 ms accepted · stale: up to 2100 ms \
                     old, past the 2000 ms limit"
                        .to_owned(),
                    1_600 * MS
                )
            );

            // The next reading, stamped two seconds on and arriving 250 ms after its stamp.
            // T0_MS already includes the 250 ms receiver offset.
            clock.set_time(T0_MS + 2_000).expect("the clock moves");
            let next = receiver.receive("e_t", 1, 42, T0_S + 2);
            assert_eq!(next.timing.offset_ns, 250_000_000);
            assert_eq!(next.timing.monotonic_ns, T0 + 2_000 * MS);
            let (line, _) = turn(&kept(42, &next), T0 + 2_100 * MS, 0);
            assert!(line.starts_with("100 ms old ± 500 ms"), "{line}");
            assert!(line.ends_with("fresh: the whole age interval lies within 2000 ms"), "{line}");

            // A lower sequence after a higher one: named by the receiver when it saw it arrive,
            // and by this session when only the session saw it.
            clock.set_time(T0_MS + 2_350).expect("the clock moves");
            let lower = receiver.receive("e_t", 1, 40, T0_S + 1);
            let (line, _) = turn(&kept(40, &lower), receiver.now_ns(), 0);
            assert!(
                line.ends_with("unusable for control: its sequence is below one already received"),
                "{line}"
            );
            let unmarked = LatestReading {
                sequence: 40,
                timing: Some(next.timing),
                unusable: None,
                ..kept(40, &next)
            };
            let (line, _) = turn(&unmarked, receiver.now_ns(), 0);
            assert!(
                line.ends_with("unusable for control: the sequence went backwards"),
                "{line}"
            );

            // The head's clock jumps ten seconds back: the receiver restarts its mapping and says
            // so; a capture behind one this session already took is a reset here too.
            clock.set_time(T0_MS + 4_250).expect("the clock moves");
            let back = receiver.receive("e_t", 1, 43, T0_S - 10);
            assert!(back.clock_reset);
            let (line, _) = turn(&kept(43, &back), receiver.now_ns(), 0);
            assert!(
                line.ends_with(
                    "unusable for control: the device clock went backwards, so its mapping into \
                     the receiver's clock was restarted"
                ),
                "{line}"
            );
            let behind = LatestReading {
                timing: Some(Timing {
                    monotonic_ns: T0 - 1_000 * MS,
                    ..first.timing
                }),
                unusable: None,
                ..kept(44, &first)
            };
            let (line, _) = turn(&behind, receiver.now_ns(), 0);
            assert!(
                line.ends_with("unusable for control: the device clock mapping was reset"),
                "{line}"
            );

            // A reading the receiver did not time: its age is counted from the Cell's receipt,
            // with no bound, and nothing says it is fresh.
            let untimed = LatestReading {
                timing: None,
                unusable: None,
                ..kept(45, &first)
            };
            assert_eq!(
                turn(&untimed, receiver.now_ns(), 100),
                (
                    format!("100 ms old · at most 2000 ms accepted · {NO_CAPTURE}"),
                    100 * MS
                )
            );
        });
    }
}
