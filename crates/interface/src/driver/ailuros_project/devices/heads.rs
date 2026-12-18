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
//! Each session posts its newest observation ([`Observed`]) and its connection state beside the
//! viewer, and ends on `Stop live view` (its `stop` channel), on a refusal or when the unit stops
//! answering, with the reason in the viewer's status.
//!
//! Each also holds its newest observation in its [`Slot`], whole, for `Keep sample`: the scalar
//! head's signed reading, or the USB camera's newest frame at the size the camera is asked to
//! open at ([`WANT_SIZE`]) rather than the preview's. Nothing held is kept unless the operator
//! keeps it.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lince_ailuros::bench::{Binding, Enrolled, Interface};
use lince_av::camera::{Camera, CameraState, Frame, WANT_SIZE};
use lince_av::feed::observation::Capture;
use lince_content::image::ImageKey;
use lince_content::jobs::Poster;
use lince_content::reactive::{RtExt, Signal};
use lince_content::runs::RunState;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_hand_input::HandTracker;
use lince_media_components::{Request, request};
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TryRecvError;

use super::observed::{self, Observed};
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

/// Where a session posts: the viewer's status, its image and the observation beside it.
#[derive(Clone)]
struct Post {
    poster: Poster,
    status: Signal<Arc<str>>,
    observed: Signal<Option<Observed>>,
}

impl Post {
    fn say(&self, status: String, observed: Option<Observed>) {
        let (s, o) = (self.status, self.observed);
        self.poster.post(move |w| {
            if w.peek(s).is_some() {
                w.set(s, Arc::from(status));
            }
            if w.peek(o).is_some() {
                w.set(o, observed);
            }
        });
    }

    fn picture(&self, key: ImageKey, size: [u32; 2], rgba: Vec<u8>) {
        let s = self.status;
        self.poster.post(move |w| {
            if w.peek(s).is_some() {
                w.set_image_pixels(key, size, rgba.into());
            }
        });
    }
}

/// Runs the scalar head bound by `binding` and answers its stop.
pub(super) fn readings(
    w: &mut World,
    panel: &Panel,
    observed: Signal<Option<Observed>>,
    held: Slot,
    binding: Binding,
    interface: Interface,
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
    let post = Post {
        poster: w.poster(),
        status: panel.status,
        observed,
    };
    let (tx, mut rx) = mpsc::channel(1);
    w.set(panel.status, Arc::from("Attaching the bound scalar head…"));
    w.set(observed, None);
    std::thread::Builder::new()
        .name("bench-readings".into())
        .spawn(move || {
            let ended = loop {
                if stopped(&mut rx) {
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
                                let seen = observed::from_reading(
                                    &reading,
                                    &binding,
                                    &interface,
                                    now,
                                    "attached to the Cell's receiver · the head sends readings \
                                     itself",
                                );
                                let age_ms = now.saturating_sub(reading.received_at_ms);
                                hold(
                                    &held,
                                    Held::Reading {
                                        device: reading.device.clone(),
                                        key_epoch: reading.key_epoch,
                                        sequence: u64::try_from(reading.sequence).unwrap_or(0),
                                        value: reading.value.clone(),
                                        received_at_ms: reading.received_at_ms,
                                        age_ns: u64::try_from(age_ms)
                                            .unwrap_or(0)
                                            .saturating_mul(1_000_000),
                                        verdict: seen.verdict.clone(),
                                    },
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

/// Runs the USB camera bound by `binding` for the view `item` and answers its stop. The camera
/// is found by name through the media adapter; the session starts once it answers. Its frames
/// are held in `held.slot` and numbered from `held.first`, past every sample of the session
/// already kept, so a frame kept after the camera reopens never takes an earlier one's number.
pub(super) fn usb(
    w: &mut World,
    item: ItemId,
    panel: &Panel,
    observed: Signal<Option<Observed>>,
    held: Numbered,
    binding: Binding,
    interface: Interface,
    hands: Option<super::hand::Input>,
) -> Result<mpsc::Sender<()>, String> {
    let Some(name) = binding.camera.clone() else {
        return Err(format!(
            "{} is no camera of the computer running the Workspace",
            binding.unit
        ));
    };
    let post = Post {
        poster: w.poster(),
        status: panel.status,
        observed,
    };
    let key = panel.key;
    let (tx, rx) = mpsc::channel(1);
    // Held until the camera answers; dropped with a reason when it does not, which ends the
    // session for the view.
    let waiting = Rc::new(RefCell::new(Some(rx)));
    w.set(panel.status, Arc::from("Looking for the bound camera on this computer…"));
    w.set(observed, None);
    let listing = request(w, item, Request::Cameras);
    w.on_run_end(listing, move |w, end| {
        w.forget_run(listing);
        let refuse = |w: &mut World, why: String| {
            waiting.borrow_mut().take();
            w.set(post.status, Arc::from(why));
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
            let camera = match end {
                RunState::Done(Some(reply)) => reply.get::<Camera>().cloned(),
                RunState::Failed(why) => {
                    waiting.borrow_mut().take();
                    return w.set(
                        post.status,
                        Arc::from(format!("The camera could not be reached: {why}")),
                    );
                }
                _ => None,
            };
            let (Some(camera), Some(rx)) = (camera, waiting.borrow_mut().take()) else {
                return w.set(post.status, Arc::from("The camera did not answer"));
            };
            let status = post.status;
            w.set(status, Arc::from("Opening the camera…"));
            let thread = std::thread::Builder::new()
                .name("bench-usb-camera".into())
                .spawn(move || {
                    let into = Sink {
                        post,
                        key,
                        held: held.slot,
                        first: held.first,
                        hands,
                    };
                    frames(&camera, rx, &into, &binding, &interface);
                });
            if let Err(e) = thread {
                w.set(status, Arc::from(format!("The camera session could not start: {e}")));
            }
        });
    });
    Ok(tx)
}

/// Where a USB camera's session puts what it takes: the viewer, the observation beside it and
/// the slot `Keep sample` reads, with the number its first frame takes.
struct Sink {
    post: Post,
    key: ImageKey,
    held: Slot,
    first: u64,
    /// Where hands seen in the camera's frames go, through the view's input gate (Ailuros 16).
    hands: Option<super::hand::Input>,
}

/// Where the hand model is kept, as the Hand Camera loads it.
fn hand_model() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.cache-lince-hand")
}

/// Hands read from a camera's frames for the view's input gate, only while a registration is in
/// place: the tap and the model are opened on the first registered turn and let go after.
#[derive(Default)]
struct HandReader {
    tap: Option<lince_av::camera::Frames>,
    tracker: Option<HandTracker>,
    unavailable: Option<String>,
    /// When the tap's previous frame was stamped.
    previous: Option<u64>,
}

impl HandReader {
    /// One turn: offers the hands in the newest small frame to `input`'s gate.
    fn turn(&mut self, camera: &Camera, input: &super::hand::Input) {
        if !input.registered() {
            self.tap = None;
            self.previous = None;
            return;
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
            return;
        };
        // The camera stamps a frame when it has decoded it, and the tap keeps only the newest,
        // so the frame was captured after the previous one was stamped: that interval bounds its
        // capture time. The first frame has no such bound, and no hand is read from it.
        let captured = match self.previous.replace(frame.at) {
            Some(before) if before <= frame.at => {
                Capture::local(frame.at, frame.at - before)
            }
            _ => Capture::unbounded(frame.at, frame.at),
        };
        let pixels = std::mem::take(&mut frame.rgb);
        if let Some(rgb) = image::RgbImage::from_raw(frame.size[0], frame.size[1], pixels) {
            // A frame the model cannot read shows no usable hand: the gate cancels on it.
            let hands = tracker.observe_hands(&rgb).unwrap_or_default();
            frame.rgb = rgb.into_raw();
            input.offer(&captured, &hands);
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
    let (post, key) = (&into.post, into.key);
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
    let ended = loop {
        if stopped(&mut rx) {
            break "Capture stopped".to_owned();
        }
        if let Some(input) = &into.hands {
            reader.turn(camera, input);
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
            let age_ns = lince_wire::time::now_ns().saturating_sub(frame.at);
            let captured_ms =
                wall_ms().saturating_sub(i64::try_from(age_ns / 1_000_000).unwrap_or(i64::MAX));
            let rgba: Vec<u8> = frame
                .rgb
                .chunks_exact(3)
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect();
            let (shown, index) = (frame.size, frame.index);
            taps.give_back(frame);
            let seen = observed::from_frame(
                binding,
                interface,
                size,
                into.first.saturating_add(index),
                age_ns,
                captured_ms,
                "open on this computer · frames arrive as the camera takes them",
            );
            if let Some(full) = whole.take() {
                let age_ns = lince_wire::time::now_ns().saturating_sub(full.at);
                let captured_ms = wall_ms()
                    .saturating_sub(i64::try_from(age_ns / 1_000_000).unwrap_or(i64::MAX));
                let verdict = if age_ns / 1_000_000 <= interface.max_age_ms {
                    "fresh"
                } else {
                    "stale"
                };
                let sequence = into.first.saturating_add(full.index);
                let held = Held::Frame {
                    frame: full,
                    sequence,
                    captured_ms,
                    age_ns,
                    verdict: verdict.to_owned(),
                };
                if let Some(Held::Frame { frame, .. }) = hold(&into.held, held) {
                    whole.give_back(frame);
                }
            }
            post.picture(key, shown, rgba);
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
        }
        std::thread::sleep(FRAME_TURN);
    };
    let blank = vec![0; (PREVIEW[0] * PREVIEW[1] * 4) as usize];
    post.picture(key, PREVIEW, blank);
    post.say(ended, None);
}
