//! The audio service: the one thread that opens, holds and closes audio devices (MD-21,
//! MD-24–MD-26).
//!
//! ```text
//! Audio::start(backend, events)      the audio thread, asleep on its wake
//!   output    opened when the first sound needs it; closed two seconds after the last one.
//!             When it cannot open, or stops by itself, sound plays to the null device instead
//!             (voices still run, clips still end) and `AudioEvent::OutputFailed` says why
//!   input     one acquisition per microphone, opened for its first consumer and closed with
//!             its last. Every consumer has a ring of its own:
//!               Listener   read by its own thread (speech, a call)
//!               Take       gathered here into one recording, at most 120 s
//! ```
//!
//! At rest (nothing sounds, nobody listens) no device is open and this thread sleeps without a
//! timer. Its one deadline is the output's two seconds of silence.

use super::device::{Backend, CaptureFn, FailFn, Null, RenderFn, Stream};
use super::mixer::{AudioError, Mixer, Monitor, Renderer, Signal, VoiceWriter};
use super::{Clip, MAX_TAKE_SECONDS};
use lince_wire::media::MediaClock;
use lince_wire::sync::Wake;
use lince_wire::time::{Ns, now_ns};
use rustix::event::{PollFd, PollFlags, poll};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;

/// With nothing sounding for this long, the output closes.
pub const OUTPUT_IDLE_NS: Ns = 2_000_000_000;
/// Consumers of one microphone at once.
pub const MAX_TAPS: usize = 16;
/// A take's ring, in seconds of sound: the audio thread empties it when it is half full.
const TAKE_RING_SECONDS: f32 = 1.0;

/// What the service tells the program. Called on the audio thread: it must not block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioEvent {
    /// The output opened on the device of this name.
    OutputOpened { name: String },
    /// Nothing has sounded for two seconds: the output closed.
    OutputClosed,
    /// The output could not open, or stopped: the text for the user. Sound plays to nowhere
    /// until an output works (the next time one is needed, or chosen).
    OutputFailed(String),
    /// A microphone opened for its first consumer.
    InputOpened {
        device: Option<String>,
        name: String,
        rate: u32,
    },
    /// Its last consumer went.
    InputClosed { device: Option<String> },
    /// It could not open, or stopped: its consumers see the same text.
    InputFailed { device: Option<String>, why: String },
}

pub type AudioEvents = Box<dyn FnMut(AudioEvent) + Send>;

/// The devices a chooser lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Devices {
    pub outputs: Result<Vec<String>, String>,
    pub inputs: Result<Vec<String>, String>,
}

/// What a recording tells its component. Called on the audio thread: it must not block.
#[derive(Clone, Debug, PartialEq)]
pub enum TakeEvent {
    /// The microphone is open and the take records, at this rate.
    Started { rate: u32 },
    /// The take is over and this is what it recorded: by [`Take::finish`], or `full` because it
    /// reached its longest, or because its microphone stopped ([`TakeEvent::Failed`] follows).
    Done { clip: Clip, full: bool },
    /// The microphone could not open or stopped, or nothing was captured: the text for the user.
    /// After a `Done`, the take ended early with what it had.
    Failed(String),
}

pub type TakeEvents = Box<dyn FnMut(TakeEvent) + Send>;

/// How a consumer of the microphone is told that sound arrived.
enum TapWake {
    None,
    Wake(Arc<Wake>),
    Signal(Arc<Signal>),
}

/// What a consumer of the microphone, the capture function and the audio thread share.
struct TapCtl {
    /// The rate of what it hears; 0 until the microphone is open.
    rate: AtomicU32,
    error: Mutex<Option<String>>,
    /// The consumer's end, handed over when the microphone opens.
    ring: Mutex<Option<rtrb::Consumer<f32>>>,
    closed: AtomicBool,
    /// Samples dropped because the consumer had not read.
    lost: AtomicU64,
    /// The loudest sample of the newest buffer, f32 bits.
    peak: AtomicU32,
    wake: TapWake,
    /// The wake fires when this many samples can be read.
    notify_at: AtomicUsize,
    /// Seconds of sound the ring holds.
    seconds: f32,
}

impl TapCtl {
    fn new(wake: TapWake, seconds: f32) -> Arc<TapCtl> {
        Arc::new(TapCtl {
            rate: AtomicU32::new(0),
            error: Mutex::new(None),
            ring: Mutex::new(None),
            closed: AtomicBool::new(false),
            lost: AtomicU64::new(0),
            peak: AtomicU32::new(0),
            wake,
            notify_at: AtomicUsize::new(1),
            seconds: if seconds.is_finite() {
                seconds.clamp(0.05, 30.0)
            } else {
                2.0
            },
        })
    }

    fn fail(&self, why: &str) {
        if let Ok(mut error) = self.error.lock() {
            error.get_or_insert_with(|| why.to_owned());
        }
        match &self.wake {
            TapWake::None => {}
            TapWake::Wake(wake) => wake.notify(),
            TapWake::Signal(signal) => signal.raise(),
        }
    }
}

/// A consumer's ring in the capture function.
struct Tap {
    tx: rtrb::Producer<f32>,
    ctl: Arc<TapCtl>,
}

/// Where a [`Listener`] stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListenerState {
    /// The microphone is being opened.
    Opening,
    /// Sound arrives, one channel at `rate`.
    Live { rate: u32 },
    /// The microphone could not open, or stopped: the text for the user.
    Failed(String),
}

/// A consumer of a microphone: one channel of sound in the order captured, from the moment the
/// microphone opened for it. The acquisition is shared with every other consumer of the same
/// microphone and ends when the last one is dropped.
pub struct Listener {
    ctl: Arc<TapCtl>,
    ring: Option<rtrb::Consumer<f32>>,
    queue: Queue,
}

impl std::fmt::Debug for Listener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Listener")
            .field("state", &self.state())
            .field("lost", &self.lost())
            .finish_non_exhaustive()
    }
}

impl Listener {
    pub fn state(&self) -> ListenerState {
        if let Ok(error) = self.ctl.error.lock()
            && let Some(why) = error.as_ref()
        {
            return ListenerState::Failed(why.clone());
        }
        match self.ctl.rate.load(Ordering::Acquire) {
            0 => ListenerState::Opening,
            rate => ListenerState::Live { rate },
        }
    }

    fn ring(&mut self) -> Option<&mut rtrb::Consumer<f32>> {
        if self.ring.is_none() && self.ctl.rate.load(Ordering::Acquire) != 0 {
            self.ring = self.ctl.ring.lock().ok().and_then(|mut r| r.take());
        }
        self.ring.as_mut()
    }

    /// Samples that can be read now.
    pub fn available(&mut self) -> usize {
        self.ring().map_or(0, |r| r.slots())
    }

    /// Reads up to `out.len()` samples; returns how many.
    pub fn read(&mut self, out: &mut [f32]) -> usize {
        match self.ring() {
            Some(ring) => ring.pop_partial_slice(out).0.len(),
            None => 0,
        }
    }

    /// The wake given at [`Audio::listen`] fires when at least this many samples can be read
    /// (1 at first: with every buffer captured).
    pub fn notify_at(&self, samples: usize) {
        self.ctl.notify_at.store(samples.max(1), Ordering::Relaxed);
    }

    /// Samples dropped because this consumer had not read them in time.
    pub fn lost(&self) -> u64 {
        self.ctl.lost.load(Ordering::Relaxed)
    }

    /// The loudest sample of the newest buffer captured (0–1), for a meter.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.ctl.peak.load(Ordering::Relaxed))
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.ctl.closed.store(true, Ordering::Release);
        self.queue.send(Command::Look);
    }
}

struct TakeShared {
    samples: AtomicU64,
    rate: AtomicU32,
}

/// A recording under way: one channel from a microphone, gathered by the audio thread.
pub struct Take {
    id: u64,
    ctl: Arc<TapCtl>,
    shared: Arc<TakeShared>,
    queue: Queue,
    over: bool,
}

impl std::fmt::Debug for Take {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Take")
            .field("seconds", &self.seconds())
            .finish_non_exhaustive()
    }
}

impl Take {
    /// Ends the take and keeps it: [`TakeEvent::Done`] follows with the recording.
    pub fn finish(mut self) {
        self.over = true;
        self.queue.send(Command::Finish {
            id: self.id,
            keep: true,
        });
    }

    /// Ends the take and drops what was recorded; no event follows.
    pub fn cancel(mut self) {
        self.over = true;
        self.queue.send(Command::Finish {
            id: self.id,
            keep: false,
        });
    }

    /// Seconds recorded so far.
    pub fn seconds(&self) -> f64 {
        match self.shared.rate.load(Ordering::Relaxed) {
            0 => 0.0,
            rate => self.shared.samples.load(Ordering::Relaxed) as f64 / f64::from(rate),
        }
    }

    /// The loudest sample of the newest buffer captured (0–1), for a meter.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.ctl.peak.load(Ordering::Relaxed))
    }
}

impl Drop for Take {
    fn drop(&mut self) {
        if !self.over {
            self.queue.send(Command::Finish {
                id: self.id,
                keep: false,
            });
        }
    }
}

enum Command {
    Monitor(Monitor),
    SetOutput(Option<String>),
    List(Box<dyn FnOnce(Devices) + Send>),
    Listen {
        device: Option<String>,
        ctl: Arc<TapCtl>,
    },
    Record {
        id: u64,
        device: Option<String>,
        max_seconds: u32,
        ctl: Arc<TapCtl>,
        shared: Arc<TakeShared>,
        events: TakeEvents,
    },
    Finish {
        id: u64,
        keep: bool,
    },
    /// Something the thread should look at (a consumer closed).
    Look,
    Settle(mpsc::Sender<()>),
    Close,
}

/// The audio thread's inbox: any thread may send.
#[derive(Clone)]
struct Queue {
    commands: Arc<Mutex<VecDeque<Command>>>,
    signal: Arc<Signal>,
}

impl Queue {
    fn send(&self, command: Command) {
        if let Ok(mut commands) = self.commands.lock() {
            commands.push_back(command);
        }
        self.signal.raise();
    }
}

/// The audio of a program: the mixer every sound goes through, and its microphones.
pub struct Audio {
    mixer: Mixer,
    queue: Queue,
    next_take: AtomicU64,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for Audio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Audio")
            .field("mixer", &self.mixer)
            .finish_non_exhaustive()
    }
}

impl Audio {
    /// Starts the audio thread. No device is opened until a sound needs the output or a consumer
    /// the microphone. `events` is called on the audio thread.
    pub fn start(backend: Box<dyn Backend>, events: AudioEvents) -> std::io::Result<Audio> {
        let wake = Wake::eventfd()?;
        let signal = Signal::new(wake);
        let (mixer, renderer) = Mixer::new();
        mixer.bind(signal.clone());
        let queue = Queue {
            commands: Arc::default(),
            signal: signal.clone(),
        };
        let (service_mixer, service_queue) = (mixer.clone(), queue.clone());
        let clock = lince_wire::time::test_clock::current();
        let thread = std::thread::Builder::new()
            .name("av-audio".into())
            .spawn(move || {
                lince_wire::time::test_clock::install(clock);
                let service = Service {
                    backend,
                    fallback: Null::paced(),
                    events,
                    mixer: service_mixer,
                    renderer: Arc::new(Mutex::new(renderer)),
                    signal,
                    queue: service_queue,
                    out: None,
                    out_name: None,
                    monitors: Vec::new(),
                    fallback_active: false,
                    out_failed: Arc::default(),
                    idle_since: None,
                    inputs: Vec::new(),
                    takes: Vec::new(),
                    settling: Vec::new(),
                };
                service.run();
            })?;
        Ok(Audio {
            mixer,
            queue,
            next_take: AtomicU64::new(1),
            thread: Some(thread),
        })
    }

    /// The mixer: voices for sources, clips for cues ([`Mixer::voice`], [`Mixer::play`]).
    pub fn mixer(&self) -> &Mixer {
        &self.mixer
    }

    /// Reserve the selected output for one live monitoring grant. Wait for
    /// [`VoiceWriter::output_ready`] before opening the microphone. Dropping
    /// the writer releases the reservation. Loss or replacement of the stream
    /// permanently silences the monitor, even if the new device has the same name.
    pub fn monitor_voice(
        &self,
        clock: Arc<MediaClock>,
        wake: Arc<Wake>,
    ) -> Result<VoiceWriter, AudioError> {
        let monitor = Monitor::default();
        let writer = self.mixer.stream(clock, wake, Some(monitor.clone()))?;
        self.queue.send(Command::Monitor(monitor));
        Ok(writer)
    }

    /// The output device by name (`None`: the system's default). An open output moves to it at
    /// once.
    pub fn set_output(&self, name: Option<String>) {
        self.queue.send(Command::SetOutput(name));
    }

    /// Lists the devices, on the audio thread; `reply` is called there.
    pub fn devices(&self, reply: impl FnOnce(Devices) + Send + 'static) {
        self.queue.send(Command::List(Box::new(reply)));
    }

    /// A consumer of microphone `device` (`None`: the system's default). Returns at once; the
    /// microphone opens on the audio thread, for its first consumer only. `seconds`: how much
    /// sound the consumer's ring holds before the oldest is dropped unread. `wake` fires when
    /// sound can be read ([`Listener::notify_at`]) and when the microphone fails.
    pub fn listen(
        &self,
        device: Option<String>,
        seconds: f32,
        wake: Option<Arc<Wake>>,
    ) -> Listener {
        let ctl = TapCtl::new(wake.map_or(TapWake::None, TapWake::Wake), seconds);
        self.queue.send(Command::Listen {
            device,
            ctl: ctl.clone(),
        });
        Listener {
            ctl,
            ring: None,
            queue: self.queue.clone(),
        }
    }

    /// Records from microphone `device` (`None`: the system's default) for at most `max_seconds`
    /// (held to [`MAX_TAKE_SECONDS`]). Returns at once; `events` hears how it goes.
    pub fn record(&self, device: Option<String>, max_seconds: u32, events: TakeEvents) -> Take {
        let id = self.next_take.fetch_add(1, Ordering::Relaxed);
        let ctl = TapCtl::new(
            TapWake::Signal(self.queue.signal.clone()),
            TAKE_RING_SECONDS,
        );
        let shared = Arc::new(TakeShared {
            samples: AtomicU64::new(0),
            rate: AtomicU32::new(0),
        });
        self.queue.send(Command::Record {
            id,
            device,
            max_seconds: max_seconds.clamp(1, MAX_TAKE_SECONDS),
            ctl: ctl.clone(),
            shared: shared.clone(),
            events,
        });
        Take {
            id,
            ctl,
            shared,
            queue: self.queue.clone(),
            over: false,
        }
    }

    /// Waits until the audio thread has done everything asked of it before this call and
    /// sleeps; `false` after `timeout`. For tests and measurements.
    #[doc(hidden)]
    pub fn settle(&self, timeout: std::time::Duration) -> bool {
        let (tx, rx) = mpsc::channel();
        self.queue.send(Command::Settle(tx));
        rx.recv_timeout(timeout).is_ok()
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        self.queue.send(Command::Close);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// One microphone being captured.
struct Acquisition {
    device: Option<String>,
    /// Kept for its life: dropped, the microphone closes.
    _stream: Box<dyn Stream>,
    rate: u32,
    add: rtrb::Producer<Tap>,
    gone: rtrb::Consumer<Tap>,
    failed: Arc<Mutex<Option<String>>>,
    consumers: Vec<Arc<TapCtl>>,
}

struct TakeState {
    id: u64,
    ctl: Arc<TapCtl>,
    shared: Arc<TakeShared>,
    events: TakeEvents,
    ring: Option<rtrb::Consumer<f32>>,
    samples: Vec<f32>,
    max_seconds: u32,
    started: bool,
}

impl TakeState {
    /// Moves what was captured into the take; `true` when it reached its longest.
    fn gather(&mut self) -> bool {
        let rate = self.ctl.rate.load(Ordering::Acquire);
        if rate == 0 {
            return false;
        }
        if !self.started {
            self.started = true;
            self.shared.rate.store(rate, Ordering::Relaxed);
            (self.events)(TakeEvent::Started { rate });
        }
        if self.ring.is_none() {
            self.ring = self.ctl.ring.lock().ok().and_then(|mut r| r.take());
        }
        let limit = rate as usize * self.max_seconds as usize;
        if let Some(ring) = self.ring.as_mut() {
            let take = ring.slots().min(limit.saturating_sub(self.samples.len()));
            if let Ok(chunk) = ring.read_chunk(take) {
                let (a, b) = chunk.as_slices();
                self.samples.extend_from_slice(a);
                self.samples.extend_from_slice(b);
                chunk.commit_all();
            }
        }
        self.shared
            .samples
            .store(self.samples.len() as u64, Ordering::Relaxed);
        self.samples.len() >= limit
    }

    /// Ends the take: its consumer closes. Kept, what it recorded goes out as
    /// [`TakeEvent::Done`]; a microphone that failed, or a take with nothing in it, is told
    /// after it as [`TakeEvent::Failed`].
    fn end(mut self, keep: bool, full: bool) {
        self.ctl.closed.store(true, Ordering::Release);
        if !keep {
            return;
        }
        let rate = self.ctl.rate.load(Ordering::Acquire);
        let error = self.ctl.error.lock().ok().and_then(|e| e.clone());
        let empty = self.samples.is_empty() || rate == 0;
        if !empty {
            let samples = std::mem::take(&mut self.samples);
            (self.events)(TakeEvent::Done {
                clip: Clip {
                    samples: Arc::from(samples),
                    rate,
                },
                full,
            });
        }
        match error {
            Some(why) => (self.events)(TakeEvent::Failed(why)),
            None if empty => (self.events)(TakeEvent::Failed(
                "No microphone samples were captured".into(),
            )),
            None => {}
        }
    }
}

struct Service {
    backend: Box<dyn Backend>,
    /// Where sound plays when no output works.
    fallback: Null,
    events: AudioEvents,
    mixer: Mixer,
    renderer: Arc<Mutex<Renderer>>,
    signal: Arc<Signal>,
    queue: Queue,
    out: Option<Box<dyn Stream>>,
    out_name: Option<String>,
    monitors: Vec<Monitor>,
    fallback_active: bool,
    out_failed: Arc<Mutex<Option<String>>>,
    /// Since when nothing has needed the open output.
    idle_since: Option<Ns>,
    inputs: Vec<Acquisition>,
    takes: Vec<TakeState>,
    settling: Vec<mpsc::Sender<()>>,
}

impl Service {
    fn run(mut self) {
        loop {
            self.signal.take();
            if !self.turn() {
                break;
            }
            let wake = self.signal.wake().clone();
            wake.arm();
            if self.signal.raised() {
                wake.disarm();
                continue;
            }
            for reply in self.settling.drain(..) {
                let _ = reply.send(());
            }
            let timeout = self.deadline().map(|d| {
                let left = d.saturating_sub(now_ns());
                rustix::time::Timespec {
                    tv_sec: (left / 1_000_000_000) as i64,
                    tv_nsec: (left % 1_000_000_000) as i64,
                }
            });
            match wake.fd() {
                Some(fd) => {
                    let _ = poll(&mut [PollFd::new(&fd, PollFlags::IN)], timeout.as_ref());
                }
                None => std::thread::yield_now(),
            }
            wake.disarm();
            wake.drain();
        }
        self.revoke_monitors();
        self.out = None;
        self.inputs.clear();
    }

    /// The one deadline: the open output's two seconds of silence.
    fn deadline(&self) -> Option<Ns> {
        match (&self.out, self.idle_since) {
            (Some(_), Some(since)) => Some(since.saturating_add(OUTPUT_IDLE_NS)),
            _ => None,
        }
    }

    fn fail_fn(slot: &Arc<Mutex<Option<String>>>, signal: &Arc<Signal>) -> FailFn {
        let (slot, signal) = (slot.clone(), signal.clone());
        Box::new(move |why| {
            if let Ok(mut failed) = slot.lock() {
                *failed = Some(why);
            }
            signal.raise();
        })
    }

    fn render_fn(&self) -> RenderFn {
        let renderer = self.renderer.clone();
        Box::new(move |out, sounds_at| match renderer.try_lock() {
            Ok(mut renderer) => renderer.render(out, sounds_at),
            Err(_) => out.fill(0.0),
        })
    }

    fn revoke_monitors(&mut self) {
        for monitor in self.monitors.drain(..) {
            monitor.revoke();
        }
    }

    fn open_output(&mut self) {
        let (render, failed) = (
            self.render_fn(),
            Self::fail_fn(&self.out_failed, &self.signal),
        );
        match self
            .backend
            .open_output(self.out_name.as_deref(), render, failed)
        {
            Ok(stream) => {
                self.fallback_active = false;
                (self.events)(AudioEvent::OutputOpened {
                    name: stream.name().to_owned(),
                });
                self.out = Some(stream);
            }
            Err(e) => {
                (self.events)(AudioEvent::OutputFailed(e.to_string()));
                self.revoke_monitors();
                if !self.mixer.wanted() {
                    return;
                }
                self.fallback_active = true;
                self.out = self
                    .fallback
                    .open_output(None, self.render_fn(), Box::new(|_| {}))
                    .ok();
            }
        }
    }

    /// One turn: `false` when the service closes.
    fn turn(&mut self) -> bool {
        loop {
            let command = self
                .queue
                .commands
                .lock()
                .ok()
                .and_then(|mut c| c.pop_front());
            let Some(command) = command else {
                break;
            };
            match command {
                Command::Close => return false,
                Command::Settle(reply) => self.settling.push(reply),
                Command::Look => {}
                Command::Monitor(monitor) => self.monitors.push(monitor),
                Command::SetOutput(name) => {
                    if name != self.out_name {
                        self.revoke_monitors();
                        self.out_name = name;
                        if self.out.take().is_some() {
                            (self.events)(AudioEvent::OutputClosed);
                        }
                    }
                }
                Command::List(reply) => {
                    let outputs = self.backend.outputs().map_err(|e| e.to_string());
                    let inputs = self.backend.inputs().map_err(|e| e.to_string());
                    reply(Devices { outputs, inputs });
                }
                Command::Listen { device, ctl } => self.attach(device, ctl),
                Command::Record {
                    id,
                    device,
                    max_seconds,
                    ctl,
                    shared,
                    events,
                } => {
                    self.attach(device, ctl.clone());
                    self.takes.push(TakeState {
                        id,
                        ctl,
                        shared,
                        events,
                        ring: None,
                        samples: Vec::new(),
                        max_seconds,
                        started: false,
                    });
                }
                Command::Finish { id, keep } => {
                    if let Some(at) = self.takes.iter().position(|t| t.id == id) {
                        let mut take = self.takes.swap_remove(at);
                        let full = take.gather();
                        take.end(keep, full);
                    }
                }
            }
        }
        self.output();
        self.input();
        true
    }

    fn output(&mut self) {
        let now = now_ns();
        let failed = self.out_failed.lock().ok().and_then(|mut f| f.take());
        if let Some(why) = failed
            && self.out.take().is_some()
        {
            (self.events)(AudioEvent::OutputFailed(
                AudioError::Device(why).to_string(),
            ));
            // Drop monitoring demand before deciding whether to reopen for
            // other sounds. A replacement can call render inside open_output.
            self.revoke_monitors();
        }
        self.monitors.retain(|monitor| !monitor.revoked());
        if self.out.is_some() && self.fallback_active {
            self.revoke_monitors();
        }
        if self.mixer.wanted() || !self.monitors.is_empty() {
            self.idle_since = None;
            if self.out.is_none() {
                self.open_output();
            }
            // A backend can signal failure during open, before returning its stream.
            if !self.monitors.is_empty()
                && self.out_failed.lock().is_ok_and(|failure| failure.is_none())
            {
                for monitor in &self.monitors {
                    monitor.admit();
                }
            }
        } else if self.out.is_some() {
            match self.idle_since {
                None => self.idle_since = Some(now),
                Some(since) if now >= since.saturating_add(OUTPUT_IDLE_NS) => {
                    (self.out, self.idle_since) = (None, None);
                    (self.events)(AudioEvent::OutputClosed);
                }
                Some(_) => {}
            }
        }
        if self.out.is_none()
            && let Ok(mut renderer) = self.renderer.lock()
        {
            renderer.sweep();
        }
        self.mixer.collect();
    }

    /// Gives `ctl` its ring on microphone `device`, opening the microphone for its first
    /// consumer.
    fn attach(&mut self, device: Option<String>, ctl: Arc<TapCtl>) {
        let at = match self.inputs.iter().position(|a| a.device == device) {
            Some(at) => at,
            None => {
                let (add, added) = rtrb::RingBuffer::new(MAX_TAPS);
                let (gone, collected) = rtrb::RingBuffer::new(MAX_TAPS * 2);
                let failed: Arc<Mutex<Option<String>>> = Arc::default();
                let capture = capture_fn(added, gone, self.signal.clone());
                match self.backend.open_input(
                    device.as_deref(),
                    capture,
                    Self::fail_fn(&failed, &self.signal),
                ) {
                    Ok(stream) => {
                        let rate = stream.rate();
                        (self.events)(AudioEvent::InputOpened {
                            device: device.clone(),
                            name: stream.name().to_owned(),
                            rate,
                        });
                        self.inputs.push(Acquisition {
                            device,
                            _stream: stream,
                            rate,
                            add,
                            gone: collected,
                            failed,
                            consumers: Vec::new(),
                        });
                        self.inputs.len() - 1
                    }
                    Err(e) => {
                        let why = e.to_string();
                        ctl.fail(&why);
                        (self.events)(AudioEvent::InputFailed { device, why });
                        return;
                    }
                }
            }
        };
        let acquisition = &mut self.inputs[at];
        let samples = ((acquisition.rate as f32 * ctl.seconds) as usize).max(1024);
        let (tx, rx) = rtrb::RingBuffer::new(samples);
        if let Ok(mut ring) = ctl.ring.lock() {
            *ring = Some(rx);
        }
        if matches!(ctl.wake, TapWake::Signal(_)) {
            ctl.notify_at.store(samples / 2, Ordering::Relaxed);
        }
        if acquisition
            .add
            .push(Tap {
                tx,
                ctl: ctl.clone(),
            })
            .is_err()
        {
            ctl.fail("Too many listeners on this microphone");
            return;
        }
        ctl.rate.store(acquisition.rate, Ordering::Release);
        acquisition.consumers.push(ctl);
    }

    fn input(&mut self) {
        let mut at = 0;
        while at < self.takes.len() {
            let full = self.takes[at].gather();
            let failed = self.takes[at].ctl.error.lock().is_ok_and(|e| e.is_some());
            if full || failed {
                self.takes.swap_remove(at).end(true, full);
            } else {
                at += 1;
            }
        }
        let mut at = 0;
        while at < self.inputs.len() {
            let acquisition = &mut self.inputs[at];
            while acquisition.gone.pop().is_ok() {}
            let failed = acquisition.failed.lock().ok().and_then(|mut f| f.take());
            if let Some(why) = failed {
                let why = format!("Microphone stopped: {why}");
                for ctl in &acquisition.consumers {
                    ctl.fail(&why);
                }
                let device = self.inputs.swap_remove(at).device;
                (self.events)(AudioEvent::InputFailed { device, why });
                self.signal.raise();
                continue;
            }
            acquisition
                .consumers
                .retain(|c| !c.closed.load(Ordering::Acquire));
            if acquisition.consumers.is_empty() {
                let device = self.inputs.swap_remove(at).device;
                (self.events)(AudioEvent::InputClosed { device });
                continue;
            }
            at += 1;
        }
    }
}

/// The function a microphone's stream calls with what it captured: every consumer's ring gets
/// it. No lock, no allocation.
fn capture_fn(
    mut added: rtrb::Consumer<Tap>,
    mut gone: rtrb::Producer<Tap>,
    signal: Arc<Signal>,
) -> CaptureFn {
    let mut taps: Vec<Tap> = Vec::with_capacity(MAX_TAPS);
    Box::new(move |mono| {
        while taps.len() < MAX_TAPS {
            match added.pop() {
                Ok(tap) => taps.push(tap),
                Err(_) => break,
            }
        }
        let peak = mono
            .iter()
            .fold(0.0f32, |peak, s| peak.max(s.abs()))
            .min(1.0);
        let mut at = 0;
        while at < taps.len() {
            if taps[at].ctl.closed.load(Ordering::Acquire) {
                if gone.is_full() {
                    at += 1;
                } else {
                    let _ = gone.push(taps.swap_remove(at));
                    signal.raise();
                }
                continue;
            }
            let tap = &mut taps[at];
            let (_, left) = tap.tx.push_partial_slice(mono);
            if !left.is_empty() {
                tap.ctl.lost.fetch_add(left.len() as u64, Ordering::Relaxed);
            }
            tap.ctl.peak.store(peak.to_bits(), Ordering::Relaxed);
            let readable = tap.tx.buffer().capacity() - tap.tx.slots();
            if readable >= tap.ctl.notify_at.load(Ordering::Relaxed) {
                match &tap.ctl.wake {
                    TapWake::None => {}
                    TapWake::Wake(wake) => wake.notify(),
                    TapWake::Signal(signal) => signal.raise(),
                }
            }
            at += 1;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::super::device::{NULL_PERIOD_FRAMES, Pump, tone};
    use super::super::{CHANNELS, RATE};
    use super::*;
    use std::time::Duration;

    const WAIT: Duration = Duration::from_secs(5);

    fn service(input_rate: u32) -> (Audio, Pump, Arc<Mutex<Vec<AudioEvent>>>) {
        let (null, pump) = Null::manual(input_rate);
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let audio = Audio::start(
            Box::new(null),
            Box::new(move |e| sink.lock().expect("events").push(e)),
        )
        .expect("an audio thread");
        (audio, pump, events)
    }

    fn taken(events: &Arc<Mutex<Vec<AudioEvent>>>) -> Vec<AudioEvent> {
        std::mem::take(&mut *events.lock().expect("events"))
    }

    #[test]
    fn the_output_opens_for_the_first_sound_and_closes_two_seconds_after_the_last() {
        let clock = lince_wire::time::test_clock::VirtualClock::new();
        lince_wire::time::test_clock::install(Some(clock.clone()));
        let (audio, pump, events) = service(RATE);
        assert!(audio.settle(WAIT));
        assert_eq!(
            (pump.outputs(), taken(&events)),
            (0, Vec::new()),
            "at rest no device is open"
        );
        let ended = Arc::new(Mutex::new(None));
        let sink = ended.clone();
        audio
            .mixer()
            .play(
                Clip {
                    samples: Arc::from(vec![0.5; NULL_PERIOD_FRAMES]),
                    rate: RATE,
                },
                1.0,
                Some(Box::new(move |whole| {
                    *sink.lock().expect("lock") = Some(whole)
                })),
            )
            .expect("room");
        assert!(audio.settle(WAIT));
        assert_eq!(
            (pump.outputs(), taken(&events)),
            (
                1,
                vec![AudioEvent::OutputOpened {
                    name: "Null device".into()
                }]
            )
        );
        let heard = pump.render(NULL_PERIOD_FRAMES);
        assert_eq!(heard, vec![0.5; NULL_PERIOD_FRAMES * CHANNELS]);
        assert!(audio.settle(WAIT));
        assert_eq!(
            (*ended.lock().expect("lock"), pump.outputs()),
            (Some(true), 1)
        );
        clock.advance(OUTPUT_IDLE_NS - 1);
        audio.devices(|_| {});
        assert!(audio.settle(WAIT));
        assert_eq!(pump.outputs(), 1, "not yet two seconds");
        clock.advance(1);
        audio.devices(|_| {});
        assert!(audio.settle(WAIT));
        assert_eq!(
            (pump.outputs(), taken(&events)),
            (0, vec![AudioEvent::OutputClosed])
        );
        lince_wire::time::test_clock::install(None);
    }

    #[test]
    fn an_output_that_stops_is_reported_and_opened_again_while_sound_needs_it() {
        let (audio, pump, events) = service(RATE);
        let handle = audio
            .mixer()
            .play(
                Clip {
                    samples: Arc::from(vec![0.5; RATE as usize]),
                    rate: RATE,
                },
                1.0,
                None,
            )
            .expect("room");
        assert!(audio.settle(WAIT));
        assert_eq!(pump.outputs(), 1);
        taken(&events);
        pump.fail_output("unplugged");
        assert!(audio.settle(WAIT));
        assert_eq!(
            taken(&events),
            vec![
                AudioEvent::OutputFailed("The audio device stopped: unplugged".into()),
                AudioEvent::OutputOpened {
                    name: "Null device".into()
                }
            ]
        );
        assert_eq!(
            pump.outputs(),
            1,
            "the sound goes on through the output opened again"
        );
        assert_eq!(pump.render(4), vec![0.5; 8]);
        handle.stop();
    }

    fn monitor(audio: &Audio) -> VoiceWriter {
        audio
            .monitor_voice(Arc::new(MediaClock::new()), Wake::eventfd().unwrap())
            .unwrap()
    }

    #[test]
    fn monitor_does_not_follow_ordinary_audio_to_a_reopened_output() {
        let (audio, pump, events) = service(RATE);
        let mut live = monitor(&audio);
        assert!(audio.settle(WAIT));
        assert!(live.output_ready().unwrap());
        let mut ordinary = audio
            .mixer()
            .voice(Arc::new(MediaClock::new()), Wake::eventfd().unwrap())
            .unwrap();
        assert_eq!(ordinary.write(&[0.125; 32]), 16);
        ordinary.set_playing(true);
        assert_eq!(live.write(&[0.5; 32]), 16);
        live.set_playing(true);
        assert_eq!(pump.render(2), vec![0.625; 4]);
        assert_eq!(live.buffered(), 14);
        taken(&events);

        // Keep both writers alive. Even the first buffer on the new stream
        // must contain only ordinary playback, before the monitor polls again.
        pump.fail_output("unplugged");
        assert!(audio.settle(WAIT));
        assert_eq!(pump.render(4), vec![0.125; 8]);
        assert_eq!(live.buffered(), 14);
        assert_eq!(
            taken(&events),
            vec![
                AudioEvent::OutputFailed("The audio device stopped: unplugged".into()),
                AudioEvent::OutputOpened {
                    name: "Null device".into()
                }
            ]
        );
        assert!(live.output_ready().is_err());
        assert_eq!(live.write(&[0.5; 4]), 0);
        live.set_playing(false);
        live.set_playing(true);
        assert!(!live.playing());
        assert_eq!(pump.render(2), vec![0.125; 4]);
    }

    #[test]
    fn monitor_alone_cannot_reopen_the_default_or_move_on_user_selection() {
        let (audio, pump, events) = service(RATE);
        let mut old = monitor(&audio);
        assert!(audio.settle(WAIT));
        assert!(old.output_ready().unwrap());
        assert_eq!(old.write(&[0.25; 16]), 8);
        old.set_playing(true);
        taken(&events);
        pump.fail_output("removed");
        assert!(audio.settle(WAIT));
        assert_eq!(pump.outputs(), 0);
        assert!(matches!(taken(&events).as_slice(), [AudioEvent::OutputFailed(_)]));
        assert!(old.output_ready().is_err());

        let mut fresh = monitor(&audio);
        assert!(audio.settle(WAIT));
        assert!(fresh.output_ready().unwrap());
        assert_eq!(pump.render(2), vec![0.; 4]);
        assert_eq!(fresh.write(&[0.5; 16]), 8);
        fresh.set_playing(true);
        assert_eq!(pump.render(2), vec![0.5; 4]);
        audio.set_output(Some("Different output".into()));
        assert!(audio.settle(WAIT));
        assert!(fresh.output_ready().is_err());
        assert_eq!(pump.outputs(), 0);
    }

    #[test]
    fn monitor_waits_for_open_and_refuses_failure_during_startup() {
        let (backend, pump) = Null::manual(RATE);
        let fail = pump.clone();
        let (opened, opening) = mpsc::channel();
        let (release, resume) = mpsc::channel();
        let audio = Audio::start(
            Box::new(backend),
            Box::new(move |event| {
                if matches!(event, AudioEvent::OutputOpened { .. }) {
                    opened.send(()).unwrap();
                    resume.recv_timeout(WAIT).unwrap();
                    fail.fail_output("removed during startup");
                }
            }),
        )
        .unwrap();
        let mut live = monitor(&audio);
        opening.recv_timeout(WAIT).unwrap();
        assert!(!live.output_ready().unwrap());
        assert_eq!(live.write(&[0.5; 8]), 0);
        live.set_playing(true);
        assert_eq!(pump.render(2), vec![0.; 4]);
        release.send(()).unwrap();
        assert!(audio.settle(WAIT));
        assert!(live.output_ready().is_err());
        assert_eq!(pump.outputs(), 0);
    }

    #[test]
    fn one_microphone_serves_every_consumer_and_closes_with_the_last() {
        let (audio, pump, events) = service(16_000);
        let wake = Wake::eventfd().expect("eventfd");
        let mut speech = audio.listen(None, 1.0, Some(wake.clone()));
        let mut call = audio.listen(None, 0.1, None);
        assert!(audio.settle(WAIT));
        assert_eq!(
            (pump.inputs(), taken(&events)),
            (
                1,
                vec![AudioEvent::InputOpened {
                    device: None,
                    name: "Null device".into(),
                    rate: 16_000
                }]
            ),
            "one acquisition for both"
        );
        assert_eq!(speech.state(), ListenerState::Live { rate: 16_000 });
        wake.arm();
        let sound = tone(440.0, 16_000, 0, 1_600);
        pump.capture(&sound);
        assert_eq!(
            wake.wakes_sent(),
            1,
            "the listener's thread is woken for what arrived"
        );
        let mut heard = vec![0.0; 4_000];
        assert_eq!(speech.read(&mut heard), 1_600);
        assert_eq!(&heard[..1_600], &sound[..]);
        assert!((speech.level() - 0.5).abs() < 0.01);
        pump.capture(&sound);
        assert_eq!(
            (
                call.available(),
                call.lost(),
                speech.available(),
                speech.lost()
            ),
            (1_600, 1_600, 1_600, 0)
        );
        drop(speech);
        assert!(audio.settle(WAIT));
        assert_eq!(
            pump.inputs(),
            1,
            "the microphone stays for the consumer that is left"
        );
        drop(call);
        assert!(audio.settle(WAIT));
        assert_eq!(
            (pump.inputs(), taken(&events)),
            (0, vec![AudioEvent::InputClosed { device: None }])
        );
    }

    #[test]
    fn a_take_gathers_what_the_microphone_hears_and_stops_at_its_longest() {
        let (audio, pump, _events) = service(8_000);
        let heard = Arc::new(Mutex::new(Vec::new()));
        let sink = heard.clone();
        let take = audio.record(
            None,
            1,
            Box::new(move |e| sink.lock().expect("lock").push(e)),
        );
        assert!(audio.settle(WAIT));
        assert_eq!(
            *heard.lock().expect("lock"),
            vec![TakeEvent::Started { rate: 8_000 }]
        );
        for piece in 0..15 {
            pump.capture(&tone(440.0, 8_000, piece * 400, 400));
            assert!(audio.settle(WAIT));
        }
        assert!((take.seconds() - 0.75).abs() < 0.06, "{}", take.seconds());
        for piece in 15..25 {
            pump.capture(&tone(440.0, 8_000, piece * 400, 400));
            assert!(audio.settle(WAIT));
        }
        let events = std::mem::take(&mut *heard.lock().expect("lock"));
        let [
            TakeEvent::Started { .. },
            TakeEvent::Done { clip, full: true },
        ] = &events[..]
        else {
            panic!("{events:?}");
        };
        assert_eq!((clip.rate, clip.samples.len()), (8_000, 8_000));
        assert_eq!(&clip.samples[..800], &tone(440.0, 8_000, 0, 800)[..]);
        assert!(audio.settle(WAIT));
        assert_eq!(pump.inputs(), 0, "the microphone closed with the take");
        drop(take);
    }

    #[test]
    fn a_finished_take_is_kept_a_cancelled_one_is_not_and_a_failed_microphone_says_why() {
        let (audio, pump, _events) = service(8_000);
        let heard = Arc::new(Mutex::new(Vec::new()));
        let sink = heard.clone();
        let take = audio.record(
            None,
            120,
            Box::new(move |e| sink.lock().expect("lock").push(e)),
        );
        assert!(audio.settle(WAIT));
        pump.capture(&tone(440.0, 8_000, 0, 800));
        take.finish();
        assert!(audio.settle(WAIT));
        let events = std::mem::take(&mut *heard.lock().expect("lock"));
        assert!(
            matches!(&events[..], [TakeEvent::Started { rate: 8_000 }, TakeEvent::Done { clip, full: false }] if clip.samples.len() == 800),
            "{events:?}"
        );
        let sink = heard.clone();
        let take = audio.record(
            None,
            120,
            Box::new(move |e| sink.lock().expect("lock").push(e)),
        );
        assert!(audio.settle(WAIT));
        pump.capture(&tone(440.0, 8_000, 0, 800));
        take.cancel();
        assert!(audio.settle(WAIT));
        assert_eq!(
            std::mem::take(&mut *heard.lock().expect("lock")),
            vec![TakeEvent::Started { rate: 8_000 }]
        );
        let sink = heard.clone();
        let _take = audio.record(
            None,
            120,
            Box::new(move |e| sink.lock().expect("lock").push(e)),
        );
        assert!(audio.settle(WAIT));
        pump.capture(&tone(440.0, 8_000, 0, 800));
        pump.fail_input("unplugged");
        assert!(audio.settle(WAIT));
        let events = std::mem::take(&mut *heard.lock().expect("lock"));
        assert!(
            matches!(&events[..], [TakeEvent::Started { .. }, TakeEvent::Done { clip, full: false }, TakeEvent::Failed(why)] if clip.samples.len() == 800 && why == "Microphone stopped: unplugged"),
            "{events:?}"
        );
        let none =
            Audio::start(Box::new(Null::paced()), Box::new(|_| {})).expect("an audio thread");
        let sink = heard.clone();
        let _take = none.record(
            None,
            120,
            Box::new(move |e| sink.lock().expect("lock").push(e)),
        );
        assert!(none.settle(WAIT));
        assert_eq!(
            std::mem::take(&mut *heard.lock().expect("lock")),
            vec![TakeEvent::Failed("No microphone available".into())]
        );
    }
}
