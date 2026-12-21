//! Cameras (`05l` §3; DECISIONS.md MD-27, MD-28): one acquisition per camera, shared by every
//! viewer, released when its last consumer goes.
//!
//! ```text
//! Cameras::camera(index) ── Camera (a handle to the one acquisition of that camera)
//!     preview()  a stream of its frames, shown as any stream (a tile, a feed, a preview)
//!     frames()   a recogniser's copies: the newest frame at the size it asks for, on its own
//!                memory, taken when the recogniser is ready for one
//!
//! the acquisition's thread (`av-camera`), started with the first consumer:
//!     the device's next frame ──► every viewer that is shown and has a memory at home
//!                             └─► every recogniser's slot (the frame before, unread, is replaced)
//! ```
//!
//! The device is open only while a consumer needs frames: a recogniser, or a viewer that is
//! shown (or was within the last two seconds: the stream's rest). With every viewer at rest and
//! no recogniser the camera is released and its thread sleeps without a timer; with no consumer
//! left the thread ends. Recognition never holds the frame path: a recogniser reads its own copy
//! on its own thread (`05l` §3).
//!
//! Tests feed generated frames through [`NullCameras`]; the system's cameras are
//! [`system::System`], behind the `device` feature, and are never opened by a test.

use crate::exchange::{Layout, MediaClock, PixelFormat, StreamSource, StreamWriter, stream};
use lince_wire::sync::Wake;
use lince_wire::time::{Ns, now_ns};
use rustix::event::{PollFd, PollFlags, poll};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Weak, mpsc};
use std::time::Duration;

/// The picture asked of a camera, as the product did: 640 × 480 at 30 frames a second, or the
/// nearest it offers.
pub const WANT_SIZE: [u32; 2] = [640, 480];
pub const WANT_RATE: u32 = 30;
/// The most pixels a camera frame may have (the product's limit).
pub const MAX_PIXELS: u64 = 4_000_000;

/// A camera a chooser lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CameraInfo {
    pub index: u32,
    pub name: String,
}

/// Where cameras come from.
pub trait CameraBackend: Send + 'static {
    fn list(&mut self) -> Result<Vec<CameraInfo>, String>;
    /// Opens camera `index` as near `size` at `rate` frames a second as it offers. Called on
    /// the acquisition's thread, where the device then stays.
    fn open(
        &mut self,
        index: u32,
        size: [u32; 2],
        rate: u32,
    ) -> Result<Box<dyn CameraDevice>, String>;
}

/// An open camera. Dropped, it is released.
pub trait CameraDevice {
    fn size(&self) -> [u32; 2];
    fn name(&self) -> &str;
    /// Waits for the next frame and writes it into `out` as RGBx, top row first
    /// (`size()[0] * size()[1] * 4` bytes). `Ok(false)`: none came within about a frame's time.
    fn frame(&mut self, out: &mut [u8]) -> Result<bool, String>;

    /// Last successful frame's capture time and absolute uncertainty in
    /// monotonic nanoseconds. An image without this information is viewable.
    fn capture_time(&self) -> Result<(Ns, Ns), &'static str> {
        Err("the camera supplied no timestamp bound")
    }
}

/// What an acquisition tells the program. Called on the acquisition's thread: it must not block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CameraEvent {
    /// The camera opened and frames flow.
    Opened {
        index: u32,
        name: String,
        size: [u32; 2],
    },
    /// It was released: nothing needs its frames.
    Released { index: u32 },
    /// It could not open, or stopped: the text for the user. It is tried again when a consumer
    /// is added or [`Camera::retry`] is called.
    Failed { index: u32, why: String },
}

pub type CameraEvents = Box<dyn FnMut(CameraEvent) + Send>;

/// Where an acquisition stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CameraState {
    /// Released: nothing needs its frames.
    Off,
    Opening,
    Live {
        size: [u32; 2],
    },
    Failed(String),
}

/// A recogniser's copy of a camera frame: RGB, three bytes a pixel, top row first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub size: [u32; 2],
    pub rgb: Vec<u8>,
    /// Capture midpoint on the monotonic clock, or receipt time if unbounded.
    pub at: Ns,
    /// Timestamp uncertainty in ns. Receipt time alone cannot authorize control.
    pub error_ns: Result<Ns, &'static str>,
    /// Its number since the camera opened.
    pub index: u64,
}

#[derive(Default)]
struct TapSlot {
    fresh: Option<Frame>,
    /// A buffer to fill next, given back by the recogniser.
    spare: Option<Vec<u8>>,
}

struct Tap {
    size: [u32; 2],
    slot: Mutex<TapSlot>,
    closed: AtomicBool,
    wake: Option<Arc<Wake>>,
}

/// A recogniser's end of a camera: the newest frame, at the size it asked for. Frames it does
/// not take are replaced by newer ones, so a slow recogniser sees the present, late.
pub struct Frames {
    tap: Arc<Tap>,
    wake: Arc<Wake>,
}

impl std::fmt::Debug for Frames {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Frames")
            .field("size", &self.tap.size)
            .finish_non_exhaustive()
    }
}

impl Frames {
    /// The newest frame not yet taken.
    pub fn take(&self) -> Option<Frame> {
        self.tap.slot.lock().ok().and_then(|mut s| s.fresh.take())
    }

    /// Gives a frame's memory back to be filled again.
    pub fn give_back(&self, frame: Frame) {
        if let Ok(mut slot) = self.tap.slot.lock() {
            slot.spare = Some(frame.rgb);
        }
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        self.tap.closed.store(true, Ordering::Release);
        self.wake.notify();
    }
}

enum Consumer {
    Viewer(StreamWriter),
    Tap(Arc<Tap>),
}

struct Shared {
    index: u32,
    backend: Arc<Mutex<Box<dyn CameraBackend>>>,
    events: Arc<Mutex<CameraEvents>>,
    clock: Arc<MediaClock>,
    wake: Arc<Wake>,
    state: Mutex<CameraState>,
    /// Consumers added and not yet seen by the thread.
    added: Mutex<Vec<Consumer>>,
    /// The acquisition's thread runs.
    running: AtomicBool,
    retry: AtomicBool,
    /// Frames captured since the thread started.
    frames: AtomicU32,
}

impl Shared {
    fn tell(&self, event: CameraEvent) {
        if let Ok(mut events) = self.events.lock() {
            events(event);
        }
    }

    fn set_state(&self, state: CameraState) {
        if let Ok(mut s) = self.state.lock() {
            *s = state;
        }
    }

    fn has_added(&self) -> bool {
        self.added.lock().is_ok_and(|a| !a.is_empty())
    }
}

/// The one acquisition of a camera. Cheap to clone; every clone is the same camera.
#[derive(Clone)]
pub struct Camera {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for Camera {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Camera")
            .field("index", &self.shared.index)
            .field("state", &self.state())
            .finish()
    }
}

impl Camera {
    pub fn index(&self) -> u32 {
        self.shared.index
    }

    pub fn state(&self) -> CameraState {
        self.shared
            .state
            .lock()
            .map_or(CameraState::Off, |s| s.clone())
    }

    /// Frames captured since the acquisition's thread started. For tests and measurements.
    #[doc(hidden)]
    pub fn captured(&self) -> u32 {
        self.shared.frames.load(Ordering::Relaxed)
    }

    fn add(&self, consumer: Consumer) -> std::io::Result<()> {
        if let Ok(mut added) = self.shared.added.lock() {
            added.push(consumer);
        }
        if self.shared.running.swap(true, Ordering::AcqRel) {
            self.shared.wake.notify();
            return Ok(());
        }
        let shared = self.shared.clone();
        let clock = lince_wire::time::test_clock::current();
        let spawned = std::thread::Builder::new()
            .name("av-camera".into())
            .spawn(move || {
                lince_wire::time::test_clock::install(clock);
                run(&shared);
            });
        if let Err(e) = spawned {
            self.shared.running.store(false, Ordering::Release);
            return Err(e);
        }
        Ok(())
    }

    /// A new viewer: the camera's frames as a stream, for the image slot that shows it
    /// (`ShellRequest::Stream`, Content's media node). The newest frame at each latch; a viewer
    /// nothing shows gets none.
    pub fn preview(&self) -> std::io::Result<StreamSource> {
        let (writer, source) = stream(self.shared.clock.clone(), self.shared.wake.clone());
        self.add(Consumer::Viewer(writer))?;
        Ok(source)
    }

    /// A recogniser's copies, scaled to `size`. `wake` fires when a frame is there to take.
    pub fn frames(&self, size: [u32; 2], wake: Option<Arc<Wake>>) -> std::io::Result<Frames> {
        let tap = Arc::new(Tap {
            size: size.map(|v| v.clamp(1, 8192)),
            slot: Mutex::default(),
            closed: AtomicBool::new(false),
            wake,
        });
        self.add(Consumer::Tap(tap.clone()))?;
        Ok(Frames {
            tap,
            wake: self.shared.wake.clone(),
        })
    }

    /// Tries a camera that failed again, if a consumer still needs it.
    pub fn retry(&self) {
        self.shared.retry.store(true, Ordering::Release);
        self.shared.wake.notify();
    }
}

/// A program's cameras: the same index is always the same acquisition.
pub struct Cameras {
    backend: Arc<Mutex<Box<dyn CameraBackend>>>,
    events: Arc<Mutex<CameraEvents>>,
    open: Mutex<Vec<(u32, Weak<Shared>)>>,
}

impl std::fmt::Debug for Cameras {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cameras").finish_non_exhaustive()
    }
}

impl Cameras {
    /// `events` is called on the acquisitions' threads.
    pub fn new(backend: Box<dyn CameraBackend>, events: CameraEvents) -> Cameras {
        Cameras {
            backend: Arc::new(Mutex::new(backend)),
            events: Arc::new(Mutex::new(events)),
            open: Mutex::default(),
        }
    }

    /// The cameras there are. It asks the system: not for the Stage's or Content's thread.
    pub fn list(&self) -> Result<Vec<CameraInfo>, String> {
        self.backend
            .lock()
            .map_err(|_| "The cameras are unavailable".to_owned())?
            .list()
    }

    /// The acquisition of camera `index`. Nothing is opened until it has a consumer.
    pub fn camera(&self, index: u32) -> std::io::Result<Camera> {
        let mut open = self
            .open
            .lock()
            .map_err(|_| std::io::Error::other("the cameras are unavailable"))?;
        open.retain(|(_, c)| c.strong_count() > 0);
        if let Some(shared) = open
            .iter()
            .find(|(i, _)| *i == index)
            .and_then(|(_, c)| c.upgrade())
        {
            return Ok(Camera { shared });
        }
        let shared = Arc::new(Shared {
            index,
            backend: self.backend.clone(),
            events: self.events.clone(),
            clock: Arc::new(MediaClock::new()),
            wake: Wake::eventfd()?,
            state: Mutex::new(CameraState::Off),
            added: Mutex::default(),
            running: AtomicBool::new(false),
            retry: AtomicBool::new(false),
            frames: AtomicU32::new(0),
        });
        open.push((index, Arc::downgrade(&shared)));
        Ok(Camera { shared })
    }
}

/// Copies an RGBx frame of `from` into `rgb` (three bytes a pixel) at `to`, by the nearest
/// pixel.
fn scale_rgb(rgbx: &[u8], from: [u32; 2], rgb: &mut Vec<u8>, to: [u32; 2]) {
    let (fw, fh, tw, th) = (
        from[0] as usize,
        from[1] as usize,
        to[0] as usize,
        to[1] as usize,
    );
    rgb.clear();
    rgb.reserve(tw * th * 3);
    if fw == 0 || fh == 0 || rgbx.len() < fw * fh * 4 {
        rgb.resize(tw * th * 3, 0);
        return;
    }
    for y in 0..th {
        let row = &rgbx[(y * fh / th) * fw * 4..][..fw * 4];
        if tw == fw {
            for texel in row.as_chunks::<4>().0 {
                rgb.extend_from_slice(&texel[..3]);
            }
        } else {
            for x in 0..tw {
                let at = (x * fw / tw) * 4;
                rgb.extend_from_slice(&row[at..at + 3]);
            }
        }
    }
}

/// The body of an acquisition's thread.
fn run(shared: &Arc<Shared>) {
    let mut viewers: Vec<StreamWriter> = Vec::new();
    let mut taps: Vec<Arc<Tap>> = Vec::new();
    let mut device: Option<Box<dyn CameraDevice>> = None;
    let mut layout: Option<Layout> = None;
    let mut rgbx: Vec<u8> = Vec::new();
    let mut failed = false;
    let mut index = 0u64;
    loop {
        let added = shared
            .added
            .lock()
            .map(|mut a| std::mem::take(&mut *a))
            .unwrap_or_default();
        failed &= added.is_empty() && !shared.retry.swap(false, Ordering::AcqRel);
        for consumer in added {
            match consumer {
                Consumer::Viewer(mut writer) => {
                    if let Some(layout) = layout {
                        writer.configure(layout);
                    }
                    viewers.push(writer);
                }
                Consumer::Tap(tap) => taps.push(tap),
            }
        }
        viewers.retain(|w| !w.consumer_gone());
        taps.retain(|t| !t.closed.load(Ordering::Acquire));
        let release = |device: &mut Option<Box<dyn CameraDevice>>| {
            if device.take().is_some() {
                shared.set_state(CameraState::Off);
                shared.tell(CameraEvent::Released {
                    index: shared.index,
                });
            }
        };
        if viewers.is_empty() && taps.is_empty() {
            release(&mut device);
            shared.running.store(false, Ordering::Release);
            if !shared.has_added() || shared.running.swap(true, Ordering::AcqRel) {
                return;
            }
            continue;
        }
        for writer in &mut viewers {
            if writer.resting() && writer.has_memory() {
                writer.surrender();
            }
        }
        let live = !failed && (!taps.is_empty() || viewers.iter().any(|w| !w.resting()));
        if !live {
            release(&mut device);
            shared.wake.arm();
            let changed = shared.has_added()
                || shared.retry.load(Ordering::Acquire)
                || viewers
                    .iter()
                    .any(|w| w.consumer_gone() || (!failed && !w.resting()))
                || taps.iter().any(|t| t.closed.load(Ordering::Acquire));
            if !changed && let Some(fd) = shared.wake.fd() {
                let _ = poll(&mut [PollFd::new(&fd, PollFlags::IN)], None);
            }
            shared.wake.disarm();
            shared.wake.drain();
            continue;
        }
        if device.is_none() {
            shared.set_state(CameraState::Opening);
            let opened = match shared.backend.lock() {
                Ok(mut backend) => backend.open(shared.index, WANT_SIZE, WANT_RATE),
                Err(_) => Err("The cameras are unavailable".to_owned()),
            };
            let opened = opened.and_then(|d| {
                let [w, h] = d.size();
                if u64::from(w) * u64::from(h) > MAX_PIXELS {
                    return Err("Camera resolution is too large".to_owned());
                }
                Layout::new(w, h, PixelFormat::Rgbx8)
                    .map(|l| (d, l))
                    .ok_or_else(|| "Camera resolution is too large".to_owned())
            });
            match opened {
                Ok((d, l)) => {
                    rgbx.clear();
                    rgbx.resize(l.bytes(), 0);
                    if layout != Some(l) {
                        layout = Some(l);
                        for writer in &mut viewers {
                            writer.configure(l);
                        }
                    }
                    let now = now_ns();
                    shared.clock.play(now, shared.clock.at(now));
                    shared.set_state(CameraState::Live { size: d.size() });
                    shared.tell(CameraEvent::Opened {
                        index: shared.index,
                        name: d.name().to_owned(),
                        size: d.size(),
                    });
                    device = Some(d);
                }
                Err(why) => {
                    failed = true;
                    shared.set_state(CameraState::Failed(why.clone()));
                    shared.tell(CameraEvent::Failed {
                        index: shared.index,
                        why,
                    });
                    continue;
                }
            }
        }
        let (Some(open), Some(l)) = (device.as_mut(), layout) else {
            continue;
        };
        match open.frame(&mut rgbx) {
            Ok(true) => {
                let now = now_ns();
                let (at, error_ns) = match open.capture_time() {
                    Ok((at, error)) => (at, Ok(error)),
                    Err(why) => (now, Err(why)),
                };
                let pts = shared.clock.at(now);
                for writer in &mut viewers {
                    if writer.shown()
                        && let Some(mut mem) = writer.take()
                    {
                        match mem.bytes_mut().get_mut(..rgbx.len()) {
                            Some(to) => {
                                to.copy_from_slice(&rgbx);
                                writer.publish(mem, pts, None);
                            }
                            None => writer.put_back(mem),
                        }
                    }
                }
                for tap in &taps {
                    let mut rgb = tap
                        .slot
                        .lock()
                        .ok()
                        .and_then(|mut s| s.spare.take().or_else(|| s.fresh.take().map(|f| f.rgb)))
                        .unwrap_or_default();
                    scale_rgb(&rgbx, l.size(), &mut rgb, tap.size);
                    if let Ok(mut slot) = tap.slot.lock() {
                        slot.fresh = Some(Frame {
                            size: tap.size,
                            rgb,
                            at,
                            error_ns,
                            index,
                        });
                    }
                    if let Some(wake) = &tap.wake {
                        wake.notify();
                    }
                }
                index += 1;
                shared.frames.fetch_add(1, Ordering::Relaxed);
            }
            Ok(false) => {}
            Err(why) => {
                device = None;
                failed = true;
                shared.set_state(CameraState::Failed(why.clone()));
                shared.tell(CameraEvent::Failed {
                    index: shared.index,
                    why,
                });
            }
        }
    }
}

/// The colour every pixel of generated frame `n` has: a frame names itself.
pub fn pattern(n: u32) -> [u8; 4] {
    [
        (n * 37 % 256) as u8,
        (n * 91 % 256) as u8,
        (255 - n * 11 % 256) as u8,
        255,
    ]
}

/// Which generated frame a texel of that colour is, among the first `frames`.
pub fn frame_of(texel: [u8; 4], frames: u32) -> Option<u32> {
    (0..frames).find(|&n| pattern(n)[..3] == texel[..3])
}

/// Cameras that are not there: generated frames, each of one colour that names it.
///
/// - [`NullCameras::paced`]: frames at the rate asked for, by themselves.
/// - [`NullCameras::manual`]: a frame when the test's [`CameraPump`] gives one.
pub struct NullCameras {
    size: [u32; 2],
    pump: Option<Arc<PumpShared>>,
}

impl std::fmt::Debug for NullCameras {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NullCameras")
            .field("size", &self.size)
            .field("manual", &self.pump.is_some())
            .finish()
    }
}

/// What a pumped camera is given: the number of the frame to capture, or why it stops.
type Fed = Result<u32, String>;

struct PumpShared {
    /// Where the open device takes its frames from.
    feed: Mutex<Option<mpsc::Sender<Fed>>>,
    /// Devices opened so far, and open now.
    opened: AtomicU32,
    open: AtomicU32,
}

/// A test's hand on manual null cameras.
#[derive(Clone)]
pub struct CameraPump {
    shared: Arc<PumpShared>,
}

impl std::fmt::Debug for CameraPump {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CameraPump")
            .field("open", &self.open())
            .finish()
    }
}

impl CameraPump {
    /// The open camera captures frame `n`. `false`: no camera is open.
    pub fn frame(&self, n: u32) -> bool {
        self.shared
            .feed
            .lock()
            .is_ok_and(|f| f.as_ref().is_some_and(|f| f.send(Ok(n)).is_ok()))
    }

    /// The open camera stops by itself.
    pub fn fail(&self, why: &str) -> bool {
        self.shared.feed.lock().is_ok_and(|f| {
            f.as_ref()
                .is_some_and(|f| f.send(Err(why.to_owned())).is_ok())
        })
    }

    /// Cameras open now.
    pub fn open(&self) -> u32 {
        self.shared.open.load(Ordering::Acquire)
    }

    /// Cameras opened so far.
    pub fn opened(&self) -> u32 {
        self.shared.opened.load(Ordering::Acquire)
    }
}

impl NullCameras {
    pub fn paced(size: [u32; 2]) -> NullCameras {
        NullCameras { size, pump: None }
    }

    pub fn manual(size: [u32; 2]) -> (NullCameras, CameraPump) {
        let shared = Arc::new(PumpShared {
            feed: Mutex::new(None),
            opened: AtomicU32::new(0),
            open: AtomicU32::new(0),
        });
        (
            NullCameras {
                size,
                pump: Some(shared.clone()),
            },
            CameraPump { shared },
        )
    }
}

struct NullCamera {
    size: [u32; 2],
    rate: u32,
    n: u32,
    next: std::time::Instant,
    feed: Option<(mpsc::Receiver<Fed>, Arc<PumpShared>)>,
}

impl CameraDevice for NullCamera {
    fn size(&self) -> [u32; 2] {
        self.size
    }

    fn name(&self) -> &str {
        "Null camera"
    }

    fn frame(&mut self, out: &mut [u8]) -> Result<bool, String> {
        let n = match &self.feed {
            Some((feed, _)) => match feed.recv_timeout(Duration::from_millis(20)) {
                Ok(n) => n?,
                Err(mpsc::RecvTimeoutError::Timeout) => return Ok(false),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("The camera is gone".into());
                }
            },
            None => {
                if let Some(wait) = self.next.checked_duration_since(std::time::Instant::now()) {
                    std::thread::sleep(wait);
                }
                self.next += Duration::from_nanos(1_000_000_000 / u64::from(self.rate.max(1)));
                self.n += 1;
                self.n - 1
            }
        };
        let colour = pattern(n);
        for texel in out.as_chunks_mut::<4>().0 {
            *texel = colour;
        }
        Ok(true)
    }
}

impl Drop for NullCamera {
    fn drop(&mut self) {
        if let Some((_, shared)) = &self.feed {
            shared.open.fetch_sub(1, Ordering::AcqRel);
            if let Ok(mut feed) = shared.feed.lock() {
                *feed = None;
            }
        }
    }
}

impl CameraBackend for NullCameras {
    fn list(&mut self) -> Result<Vec<CameraInfo>, String> {
        Ok(vec![CameraInfo {
            index: 0,
            name: "Null camera".into(),
        }])
    }

    fn open(
        &mut self,
        _index: u32,
        _size: [u32; 2],
        rate: u32,
    ) -> Result<Box<dyn CameraDevice>, String> {
        let feed = match &self.pump {
            Some(shared) => {
                let (tx, rx) = mpsc::channel();
                *shared
                    .feed
                    .lock()
                    .map_err(|_| "The camera is unavailable".to_owned())? = Some(tx);
                shared.opened.fetch_add(1, Ordering::AcqRel);
                shared.open.fetch_add(1, Ordering::AcqRel);
                Some((rx, shared.clone()))
            }
            None => None,
        };
        Ok(Box::new(NullCamera {
            size: self.size,
            rate,
            n: 0,
            next: std::time::Instant::now(),
            feed,
        }))
    }
}

#[cfg(any(test, all(feature = "device", target_os = "linux")))]
mod stamp;

/// The system's cameras, through `nokhwa` (the `device` feature). Never opened by a test.
#[cfg(feature = "device")]
pub mod system {
    use super::{CameraBackend, CameraDevice, CameraInfo};
    use nokhwa::pixel_format::RgbAFormat;
    use nokhwa::utils::{
        ApiBackend, CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType,
        Resolution,
    };

    /// The system's cameras.
    #[derive(Clone, Copy, Debug, Default)]
    pub struct System;

    struct Open {
        camera: nokhwa::Camera,
        name: String,
        #[cfg(target_os = "linux")]
        mapping: super::stamp::Mapping,
        time: Result<(u64, u64), &'static str>,
    }

    impl CameraDevice for Open {
        fn size(&self) -> [u32; 2] {
            let r = self.camera.resolution();
            [r.width(), r.height()]
        }

        fn name(&self) -> &str {
            &self.name
        }

        fn frame(&mut self, out: &mut [u8]) -> Result<bool, String> {
            #[cfg(target_os = "linux")]
            let before = super::stamp::Clocks::read();
            let frame = self.camera.frame().map_err(|e| e.to_string())?;
            #[cfg(target_os = "linux")]
            {
                let after = super::stamp::Clocks::read();
                let wall = frame.capture_timestamp().and_then(|t| t.as_nanos().try_into().ok());
                self.time = self.mapping.map(before, wall, after);
            }
            frame
                .decode_image_to_buffer::<RgbAFormat>(out)
                .map_err(|e| e.to_string())?;
            Ok(true)
        }

        fn capture_time(&self) -> Result<(u64, u64), &'static str> {
            self.time
        }
    }

    impl Drop for Open {
        fn drop(&mut self) {
            let _ = self.camera.stop_stream();
        }
    }

    impl CameraBackend for System {
        fn list(&mut self) -> Result<Vec<CameraInfo>, String> {
            let found = nokhwa::query(ApiBackend::Auto).map_err(|e| e.to_string())?;
            Ok(found
                .iter()
                .filter_map(|c| match c.index() {
                    CameraIndex::Index(index) => Some(CameraInfo {
                        index: *index,
                        name: c.human_name(),
                    }),
                    CameraIndex::String(_) => None,
                })
                .take(32)
                .collect())
        }

        fn open(
            &mut self,
            index: u32,
            size: [u32; 2],
            rate: u32,
        ) -> Result<Box<dyn CameraDevice>, String> {
            let format = RequestedFormat::new::<RgbAFormat>(RequestedFormatType::Closest(
                CameraFormat::new(Resolution::new(size[0], size[1]), FrameFormat::YUYV, rate),
            ));
            let mut camera = nokhwa::Camera::new(CameraIndex::Index(index), format)
                .map_err(|e| e.to_string())?;
            camera.open_stream().map_err(|e| e.to_string())?;
            let name = camera.info().human_name();
            Ok(Box::new(Open {
                camera,
                name,
                #[cfg(target_os = "linux")]
                mapping: super::stamp::Mapping::default(),
                time: Err("no bounded camera timestamp"),
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exchange::double::Screen;

    const WAIT: Duration = Duration::from_secs(10);

    /// Waits, in real time, for what the acquisition's thread does.
    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + WAIT;
        while !done() {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for {what}"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn cameras(size: [u32; 2]) -> (Cameras, CameraPump, Arc<Mutex<Vec<CameraEvent>>>) {
        let (null, pump) = NullCameras::manual(size);
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        (
            Cameras::new(
                Box::new(null),
                Box::new(move |e| sink.lock().expect("events").push(e)),
            ),
            pump,
            events,
        )
    }

    #[test]
    fn frames_are_scaled_by_the_nearest_pixel() {
        let rgbx = [
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ];
        let mut rgb = Vec::new();
        scale_rgb(&rgbx, [2, 2], &mut rgb, [2, 2]);
        assert_eq!(rgb, vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
        scale_rgb(&rgbx, [2, 2], &mut rgb, [1, 1]);
        assert_eq!(rgb, vec![255, 0, 0]);
        scale_rgb(&rgbx, [2, 2], &mut rgb, [4, 2]);
        assert_eq!(&rgb[..12], &[255, 0, 0, 255, 0, 0, 0, 255, 0, 0, 255, 0]);
        scale_rgb(&rgbx[..8], [2, 2], &mut rgb, [1, 1]);
        assert_eq!(rgb, vec![0, 0, 0]);
    }

    #[test]
    fn one_acquisition_serves_a_preview_and_a_recogniser_and_ends_with_the_last() {
        let (cameras, pump, events) = cameras([8, 6]);
        assert_eq!(
            cameras.list().expect("the list"),
            vec![CameraInfo {
                index: 0,
                name: "Null camera".into()
            }]
        );
        let camera = cameras.camera(0).expect("a camera");
        assert_eq!(
            (camera.state(), pump.opened()),
            (CameraState::Off, 0),
            "nothing opens without a consumer"
        );
        let again = cameras.camera(0).expect("a camera");
        let wake = Wake::eventfd().expect("eventfd");
        let recogniser = again
            .frames([4, 3], Some(wake.clone()))
            .expect("a recogniser");
        let mut screen = Screen::new(camera.preview().expect("a preview")).expect("a screen");
        screen.show(true, None);
        until("the camera to open", || {
            camera.state() == CameraState::Live { size: [8, 6] }
        });
        assert_eq!((pump.opened(), pump.open()), (1, 1), "one device for both");
        assert_eq!(
            events.lock().expect("events").first(),
            Some(&CameraEvent::Opened {
                index: 0,
                name: "Null camera".into(),
                size: [8, 6]
            })
        );
        until("the layout", || {
            screen.frame(now_ns());
            screen.source.layout().is_some()
        });
        wake.arm();
        assert!(pump.frame(3));
        until("the recogniser's copy", || wake.wakes_sent() >= 1);
        let copy = recogniser.take().expect("a copy");
        assert_eq!((copy.size, copy.rgb.len(), copy.index), ([4, 3], 36, 0));
        assert_eq!(
            frame_of([copy.rgb[0], copy.rgb[1], copy.rgb[2], 255], 8),
            Some(3)
        );
        recogniser.give_back(copy);
        until("the frame on the screen", || {
            screen.frame(now_ns()).is_some()
        });
        assert_eq!(frame_of(screen.texel(7, 5), 8), Some(3));
        assert!(pump.frame(4));
        assert!(pump.frame(5));
        until("both frames", || camera.captured() >= 3);
        assert_eq!(recogniser.take().map(|f| f.index), Some(2));
        assert_eq!(recogniser.take(), None);
        drop(screen);
        assert!(pump.frame(6));
        until("the frame after the preview went", || {
            recogniser.take().is_some()
        });
        assert_eq!(pump.open(), 1);
        drop(recogniser);
        until("the camera to be released", || pump.open() == 0);
        assert_eq!(
            events.lock().expect("events").last(),
            Some(&CameraEvent::Released { index: 0 })
        );
        let _recogniser = camera.frames([8, 6], None).expect("a recogniser");
        until("the camera to open again", || pump.opened() == 2);
    }

    #[test]
    fn a_camera_that_stops_says_why_and_is_tried_again_when_asked() {
        let (cameras, pump, events) = cameras([8, 6]);
        let camera = cameras.camera(0).expect("a camera");
        let recogniser = camera.frames([8, 6], None).expect("a recogniser");
        until("the camera to open", || pump.open() == 1);
        assert!(pump.fail("unplugged"));
        until("the failure", || {
            camera.state() == CameraState::Failed("unplugged".into())
        });
        assert_eq!(
            (pump.open(), events.lock().expect("events").last().cloned()),
            (
                0,
                Some(CameraEvent::Failed {
                    index: 0,
                    why: "unplugged".into()
                })
            )
        );
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(pump.opened(), 1);
        camera.retry();
        until("the camera to open again", || {
            pump.opened() == 2 && pump.open() == 1
        });
        drop(recogniser);
    }
}
