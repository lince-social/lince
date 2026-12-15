//! The mixer: every sound of the process, mixed for one output (MD-20–MD-23).
//!
//! Two sides. [`Mixer`] is the control side, cloned to whoever plays sound; [`Renderer`] is the
//! device's side, called for every buffer. Between them only rings and atomic words: the render
//! call takes no lock, allocates nothing and frees nothing.
//!
//! ```text
//! a streamed voice (a file's sound)        VoiceWriter ── ring of frames ──► Renderer
//!   seek      frames written before it are passed over unheard; the next frame is at `at`
//!   playing   the Renderer takes frames and stores the voice's clock with every buffer:
//!             "the first frame of this buffer is at `media` and is heard at `sounds_at`"
//!   paused    nothing is taken, the clock stands (the writer pauses it)
//!   starved   nothing has arrived: silence, and the clock stands until sound arrives
//!   ended     the last frame was played: the clock runs on by itself
//! a clip (a cue, a recording, speech)      Mixer::play ──► Renderer, resampled as it plays
//! ```
//!
//! A voice that ends leaves the Renderer through a ring and is dropped by whoever next calls
//! [`Mixer::collect`] (the audio thread, woken for it), where a clip's `on_end` runs.

use super::{CHANNELS, Clip, RATE, sane};
use crate::exchange::{MediaClock, MediaNs};
use lince_wire::sync::Wake;
#[cfg(feature = "measure")]
use lince_wire::time::real_ns;
use lince_wire::time::{Ns, now_ns};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// Voices mixed at once; more wait their turn.
pub const MAX_VOICES: usize = 64;
/// Frames a streamed voice's ring holds: half a second.
pub const VOICE_FRAMES: usize = RATE as usize / 2;
/// A writer waiting for room is woken when this many frames are free.
pub const ROOM_FRAMES: usize = VOICE_FRAMES / 2;

/// Why a sound was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioError {
    /// Too many sounds are waiting to start.
    Busy,
    /// The clip cannot be played (`Display` says why).
    Clip(&'static str),
    /// No device of that kind, or the chosen one is gone.
    Unavailable(String),
    /// The device stopped or refused its format.
    Device(String),
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AudioError::Busy => f.write_str("Audio is busy: too many sounds are waiting"),
            AudioError::Clip(why) => f.write_str(why),
            AudioError::Unavailable(what) => f.write_str(what),
            AudioError::Device(why) => write!(f, "The audio device stopped: {why}"),
        }
    }
}

impl std::error::Error for AudioError {}

/// A live monitor reserves one output from admission until it is dropped or
/// revoked. The audio thread alone can admit it. Revocation is permanent.
#[derive(Clone, Debug, Default)]
pub(super) struct Monitor(Arc<AtomicU8>);

impl Monitor {
    const OPENING: u8 = 0;
    const READY: u8 = 1;
    const REVOKED: u8 = 2;

    pub(super) fn admit(&self) {
        // A writer dropped during open must never be reactivated.
        let _ = self.0.compare_exchange(
            Self::OPENING,
            Self::READY,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }

    pub(super) fn revoke(&self) {
        self.0.store(Self::REVOKED, Ordering::Release);
    }

    pub(super) fn revoked(&self) -> bool {
        self.0.load(Ordering::Acquire) == Self::REVOKED
    }

    fn ready(&self) -> bool {
        self.0.load(Ordering::Acquire) == Self::READY
    }
}

/// What a streamed voice's two sides share.
struct StreamCtl {
    monitor: Option<Monitor>,
    expires: AtomicU64,
    clock: Arc<MediaClock>,
    /// f32 bits; 0 mutes (the clock runs on).
    gain: AtomicU32,
    playing: AtomicBool,
    /// The writer is gone.
    closed: AtomicBool,
    /// Guards `cut` and `base`: odd while the writer changes them.
    epoch: AtomicU32,
    /// Frames written before the last seek: they are passed over.
    cut: AtomicU64,
    /// The media time of frame `cut`.
    base: AtomicI64,
    /// Frames written in all when the sound ended; `u64::MAX` while more may come.
    end: AtomicU64,
    /// Frames the Renderer has taken (played or passed over).
    taken: AtomicU64,
    /// Frames of silence played where sound had not arrived.
    starved: AtomicU64,
    /// The writer waits for room.
    want_room: AtomicBool,
    /// The Renderer started the clock: the writer tells whoever shows its pictures.
    started: AtomicBool,
    /// The writer's thread.
    wake: Arc<Wake>,
}

/// What a clip's handle and the Renderer share.
struct ClipCtl {
    gain: AtomicU32,
    stop: AtomicBool,
    /// 0: playing; 1: played to its end; 2: stopped.
    state: AtomicU8,
    on_end: Mutex<Option<OnEnd>>,
}

/// Called once when a clip is over, off the device's callback: `true` when it played to its end.
pub type OnEnd = Box<dyn FnOnce(bool) + Send>;

enum Kind {
    Stream {
        ring: rtrb::Consumer<f32>,
        ctl: Arc<StreamCtl>,
        epoch: u32,
        taken: u64,
        base: MediaNs,
        base_frame: u64,
        /// The clock was stopped because no sound had arrived.
        stalled: bool,
        /// The clock runs by this voice's last store.
        running: bool,
    },
    Clip {
        clip: Clip,
        /// Samples of the clip a mixed frame.
        step: f64,
        cursor: f64,
        ctl: Arc<ClipCtl>,
    },
}

/// A sound in the Renderer.
pub(crate) struct Voice(Kind);

/// How the audio thread is told to look again: a flag it clears before it looks, and its wake.
/// A raise that comes while it looks leaves the flag set, so it looks once more before it sleeps.
#[derive(Debug)]
pub(crate) struct Signal {
    dirty: AtomicBool,
    wake: Arc<Wake>,
}

impl Signal {
    pub fn new(wake: Arc<Wake>) -> Arc<Signal> {
        Arc::new(Signal {
            dirty: AtomicBool::new(true),
            wake,
        })
    }

    /// Something changed. Callable from a device's callback: two atomic words, and one write to
    /// an eventfd when the audio thread sleeps.
    pub fn raise(&self) {
        self.dirty.store(true, Ordering::SeqCst);
        self.wake.notify();
    }

    /// Takes the flag: whether anything was raised since it was last taken.
    pub fn take(&self) -> bool {
        self.dirty.swap(false, Ordering::SeqCst)
    }

    pub fn raised(&self) -> bool {
        self.dirty.load(Ordering::SeqCst)
    }

    pub fn wake(&self) -> &Arc<Wake> {
        &self.wake
    }
}

struct Shared {
    add: Mutex<rtrb::Producer<Voice>>,
    gone: Mutex<rtrb::Consumer<Voice>>,
    /// Sounds that need the device now: clips not over, and playing streams.
    wanted: AtomicU32,
    /// The audio thread's: something wants the device or no longer does, or a voice is over.
    signal: OnceLock<Arc<Signal>>,
    master: AtomicU32,
    #[cfg(feature = "measure")]
    buffers: AtomicU64,
    #[cfg(feature = "measure")]
    frames: AtomicU64,
    #[cfg(feature = "measure")]
    render_ns: AtomicU64,
    #[cfg(feature = "measure")]
    render_max_ns: AtomicU64,
    voices: AtomicU32,
}

impl Shared {
    /// One sound more, or one less, needs the device; the audio thread hears of the first and
    /// of the last.
    fn want(&self, more: bool) {
        let edge = if more {
            self.wanted.fetch_add(1, Ordering::AcqRel) == 0
        } else {
            self.wanted.fetch_sub(1, Ordering::AcqRel) == 1
        };
        if edge {
            self.tell();
        }
    }

    fn tell(&self) {
        if let Some(signal) = self.signal.get() {
            signal.raise();
        }
    }
}

/// Counters of the mixer, for tests and measurements.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MixStats {
    /// Buffers rendered, and their frames.
    #[cfg(feature = "measure")]
    pub buffers: u64,
    #[cfg(feature = "measure")]
    pub frames: u64,
    /// Time spent rendering, in all and in the slowest buffer.
    #[cfg(feature = "measure")]
    pub render_ns: u64,
    #[cfg(feature = "measure")]
    pub render_max_ns: u64,
    /// Voices in the Renderer after its last buffer.
    pub voices: u32,
    /// Sounds that need the device now.
    pub wanted: u32,
}

/// The control side of the mixer. Cheap to clone; any thread.
#[derive(Clone)]
pub struct Mixer(Arc<Shared>);

impl fmt::Debug for Mixer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mixer")
            .field("stats", &self.stats())
            .finish()
    }
}

impl Mixer {
    /// A mixer and the side its device calls.
    pub fn new() -> (Mixer, Renderer) {
        let (add, added) = rtrb::RingBuffer::new(MAX_VOICES);
        let (gone, collected) = rtrb::RingBuffer::new(MAX_VOICES * 2);
        let shared = Arc::new(Shared {
            add: Mutex::new(add),
            gone: Mutex::new(collected),
            wanted: AtomicU32::new(0),
            signal: OnceLock::new(),
            master: AtomicU32::new(1.0f32.to_bits()),
            #[cfg(feature = "measure")]
            buffers: AtomicU64::new(0),
            #[cfg(feature = "measure")]
            frames: AtomicU64::new(0),
            #[cfg(feature = "measure")]
            render_ns: AtomicU64::new(0),
            #[cfg(feature = "measure")]
            render_max_ns: AtomicU64::new(0),
            voices: AtomicU32::new(0),
        });
        (
            Mixer(shared.clone()),
            Renderer {
                shared,
                add: added,
                gone,
                voices: Vec::with_capacity(MAX_VOICES),
            },
        )
    }

    /// Who is told when a sound first needs the device, when none does any more, and when a
    /// voice is over (the audio thread). Once.
    pub(crate) fn bind(&self, signal: Arc<Signal>) {
        let _ = self.0.signal.set(signal);
    }

    fn push(&self, voice: Voice) -> Result<(), AudioError> {
        let Ok(mut add) = self.0.add.lock() else {
            return Err(AudioError::Busy);
        };
        add.push(voice).map_err(|_| AudioError::Busy)
    }

    /// A voice for sound that arrives as it is decoded (a file's): interleaved stereo frames at
    /// [`RATE`], written by one thread. `clock` is the source's: the Renderer stores it while
    /// the voice plays. `wake` is the writer's thread, notified when room returns
    /// ([`VoiceWriter::wait_room`]). The voice starts paused, at position 0.
    pub fn voice(
        &self,
        clock: Arc<MediaClock>,
        wake: Arc<Wake>,
    ) -> Result<VoiceWriter, AudioError> {
        self.stream(clock, wake, None)
    }

    pub(super) fn stream(
        &self,
        clock: Arc<MediaClock>,
        wake: Arc<Wake>,
        monitor: Option<Monitor>,
    ) -> Result<VoiceWriter, AudioError> {
        let (tx, rx) = rtrb::RingBuffer::new(VOICE_FRAMES * CHANNELS);
        let ctl = Arc::new(StreamCtl {
            monitor,
            expires: AtomicU64::new(u64::MAX),
            clock,
            gain: AtomicU32::new(1.0f32.to_bits()),
            playing: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            epoch: AtomicU32::new(0),
            cut: AtomicU64::new(0),
            base: AtomicI64::new(0),
            end: AtomicU64::new(u64::MAX),
            taken: AtomicU64::new(0),
            starved: AtomicU64::new(0),
            want_room: AtomicBool::new(false),
            started: AtomicBool::new(false),
            wake,
        });
        self.push(Voice(Kind::Stream {
            ring: rx,
            ctl: ctl.clone(),
            epoch: 0,
            taken: 0,
            base: 0,
            base_frame: 0,
            stalled: false,
            running: false,
        }))?;
        Ok(VoiceWriter {
            ring: tx,
            ctl,
            shared: self.0.clone(),
            written: 0,
            cut: 0,
        })
    }

    /// Plays `clip` once at `gain` (0–1), starting with the next buffer. `on_end` runs when it
    /// is over, off the device's callback: `true` when it played to its end, `false` when it was
    /// stopped. The handle stops it or changes its gain; dropping the handle changes nothing.
    pub fn play(
        &self,
        clip: Clip,
        gain: f32,
        on_end: Option<OnEnd>,
    ) -> Result<ClipHandle, AudioError> {
        if clip.samples.is_empty() {
            return Err(AudioError::Clip("The sound is empty"));
        }
        if !(8_000..=192_000).contains(&clip.rate) {
            return Err(AudioError::Clip("Use a sound of 8 to 192 kHz"));
        }
        let ctl = Arc::new(ClipCtl {
            gain: AtomicU32::new(gain_bits(gain)),
            stop: AtomicBool::new(false),
            state: AtomicU8::new(0),
            on_end: Mutex::new(on_end),
        });
        let step = f64::from(clip.rate) / f64::from(RATE);
        self.push(Voice(Kind::Clip {
            clip,
            step,
            cursor: 0.0,
            ctl: ctl.clone(),
        }))?;
        self.0.want(true);
        Ok(ClipHandle { ctl })
    }

    /// The gain of everything (0–1).
    pub fn set_master(&self, gain: f32) {
        self.0.master.store(gain_bits(gain), Ordering::Relaxed);
    }

    /// Whether any sound needs the device now.
    pub fn wanted(&self) -> bool {
        self.0.wanted.load(Ordering::Acquire) > 0
    }

    /// Drops the voices the Renderer let go, and runs the `on_end` of clips that are over.
    /// Called by the audio thread when it is woken; any thread may call it.
    pub fn collect(&self) {
        let mut over = Vec::new();
        if let Ok(mut gone) = self.0.gone.lock() {
            while let Ok(voice) = gone.pop() {
                over.push(voice);
            }
        }
        for Voice(kind) in over {
            if let Kind::Clip { ctl, .. } = kind {
                let done = ctl.on_end.lock().ok().and_then(|mut f| f.take());
                if let Some(done) = done {
                    done(ctl.state.load(Ordering::Acquire) == 1);
                }
            }
        }
    }

    pub fn stats(&self) -> MixStats {
        let s = &self.0;
        MixStats {
            #[cfg(feature = "measure")]
            buffers: s.buffers.load(Ordering::Relaxed),
            #[cfg(feature = "measure")]
            frames: s.frames.load(Ordering::Relaxed),
            #[cfg(feature = "measure")]
            render_ns: s.render_ns.load(Ordering::Relaxed),
            #[cfg(feature = "measure")]
            render_max_ns: s.render_max_ns.load(Ordering::Relaxed),
            voices: s.voices.load(Ordering::Relaxed),
            wanted: s.wanted.load(Ordering::Relaxed),
        }
    }
}

fn gain_bits(gain: f32) -> u32 {
    (if gain.is_finite() {
        gain.clamp(0.0, 1.0)
    } else {
        0.0
    })
    .to_bits()
}

/// A playing clip.
#[derive(Clone)]
pub struct ClipHandle {
    ctl: Arc<ClipCtl>,
}

impl fmt::Debug for ClipHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClipHandle")
            .field("playing", &self.playing())
            .finish()
    }
}

impl ClipHandle {
    /// Stops it with the next buffer.
    pub fn stop(&self) {
        self.ctl.stop.store(true, Ordering::Release);
    }

    pub fn set_gain(&self, gain: f32) {
        self.ctl.gain.store(gain_bits(gain), Ordering::Relaxed);
    }

    /// Whether it is still to be heard.
    pub fn playing(&self) -> bool {
        self.ctl.state.load(Ordering::Acquire) == 0 && !self.ctl.stop.load(Ordering::Acquire)
    }
}

/// The source's end of a streamed voice: one thread writes.
pub struct VoiceWriter {
    ring: rtrb::Producer<f32>,
    ctl: Arc<StreamCtl>,
    shared: Arc<Shared>,
    /// Frames written in all, and how many of them before the last seek.
    written: u64,
    cut: u64,
}

impl fmt::Debug for VoiceWriter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VoiceWriter")
            .field("written", &self.written)
            .field("buffered", &self.buffered())
            .field("playing", &self.playing())
            .finish()
    }
}

/// The granting thread can permanently silence a monitored stream even
/// while the producer is blocked. This handle cannot open or resume it.
pub struct OutputStop {
    monitor: Monitor,
    shared: Arc<Shared>,
}

impl fmt::Debug for OutputStop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OutputStop").field("live", &self.live()).finish()
    }
}

impl OutputStop {
    pub fn stop(&self) {
        self.monitor.revoke();
        self.shared.tell();
    }

    pub fn live(&self) -> bool { self.monitor.ready() }
}

impl VoiceWriter {
    /// Restrict a live output to a monotonic deadline. Never extend an
    /// earlier owner's grant, including when the renderer has queued PCM.
    pub fn restrict_output(&self, until_ns:u64) -> Option<OutputStop> {
        let monitor=self.ctl.monitor.clone()?;
        self.ctl.expires.fetch_min(until_ns,Ordering::Release);
        Some(OutputStop {monitor,shared:self.shared.clone()})
    }

    /// A monitor must wait for the output before acquiring microphone samples.
    /// A failed or changed output needs a new grant. Ordinary voices can move.
    pub fn output_ready(&self) -> Result<bool, AudioError> {
        match &self.ctl.monitor {
            None => Ok(true),
            Some(monitor) => match monitor.0.load(Ordering::Acquire) {
                Monitor::OPENING => Ok(false),
                Monitor::READY => Ok(true),
                _ => Err(AudioError::Unavailable(
                    "Monitored output changed or disconnected".into(),
                )),
            },
        }
    }

    /// Frames there is room for.
    pub fn room(&self) -> usize {
        self.ring.slots() / CHANNELS
    }

    /// Frames written and not yet taken by the Renderer (those a seek passes over among them,
    /// until the Renderer next looks).
    pub fn buffered(&self) -> usize {
        VOICE_FRAMES.saturating_sub(self.room())
    }

    /// Frames written since the last seek.
    pub fn since_seek(&self) -> u64 {
        self.written - self.cut
    }

    /// Writes interleaved stereo samples at [`RATE`]; returns the frames taken (whole frames
    /// only, as many as there is room for).
    pub fn write(&mut self, samples: &[f32]) -> usize {
        if self.ctl.monitor.as_ref().is_some_and(|m| !m.ready()) {
            return 0;
        }
        let frames = (samples.len() / CHANNELS).min(self.room());
        if frames == 0 {
            return 0;
        }
        let Ok(mut chunk) = self.ring.write_chunk(frames * CHANNELS) else {
            return 0;
        };
        let (a, b) = chunk.as_mut_slices();
        let (first, second) = samples[..frames * CHANNELS].split_at(a.len());
        for (to, from) in a.iter_mut().zip(first).chain(b.iter_mut().zip(second)) {
            *to = sane(*from);
        }
        chunk.commit_all();
        self.written += frames as u64;
        frames
    }

    /// Asks to be woken, through the wake the voice was made with, when [`ROOM_FRAMES`] are
    /// free. `true`: there is that much room already and no wake will come.
    pub fn wait_room(&self) -> bool {
        self.ctl.want_room.store(true, Ordering::Release);
        if self.room() >= ROOM_FRAMES {
            self.ctl.want_room.store(false, Ordering::Release);
            return true;
        }
        false
    }

    /// The sound written from now on begins at `at` on the source's timeline; what was written
    /// before is passed over unheard. The clock is the caller's to set.
    pub fn seek(&mut self, at: MediaNs) {
        let ctl = &self.ctl;
        self.cut = self.written;
        ctl.epoch.fetch_add(1, Ordering::AcqRel);
        ctl.cut.store(self.written, Ordering::Release);
        ctl.base.store(at, Ordering::Release);
        ctl.end.store(u64::MAX, Ordering::Release);
        ctl.epoch.fetch_add(1, Ordering::AcqRel);
    }

    /// Whether the Renderer started the clock since this was last asked (after a start, a seek,
    /// or sound that came late): the writer's thread is woken for it, and passes it on to
    /// whoever shows the source's pictures (`StreamWriter::kick`).
    pub fn take_started(&self) -> bool {
        self.ctl.started.swap(false, Ordering::AcqRel)
    }

    /// Whether [`VoiceWriter::take_started`] has something to take.
    pub fn started(&self) -> bool {
        self.ctl.started.load(Ordering::Acquire)
    }

    /// Plays, or stands still. Standing still, the clock is paused where the sound is and is the
    /// writer's to set; playing, the Renderer starts the clock with the first buffer it takes
    /// and keeps it from then on.
    pub fn set_playing(&mut self, on: bool) {
        if on && self.ctl.monitor.as_ref().is_some_and(|m| !m.ready()) {
            return;
        }
        if self.ctl.playing.swap(on, Ordering::AcqRel) == on {
            return;
        }
        // Monitors hold their own reservation even before the first samples.
        if self.ctl.monitor.is_none() {
            self.shared.want(on);
        }
        if !on {
            let at = self.ctl.clock.at(now_ns());
            self.ctl.clock.pause(at);
        }
    }

    pub fn playing(&self) -> bool {
        self.ctl.playing.load(Ordering::Acquire)
            && self.ctl.monitor.as_ref().is_none_or(Monitor::ready)
    }

    /// 0 mutes: the sound is still taken and the clock runs.
    pub fn set_gain(&self, gain: f32) {
        self.ctl.gain.store(gain_bits(gain), Ordering::Relaxed);
    }

    /// No more sound comes before the next seek: when the last frame has played, the clock runs
    /// on by itself.
    pub fn end(&mut self) {
        self.ctl.end.store(self.written, Ordering::Release);
    }

    /// Whether [`VoiceWriter::end`] was called since the last seek.
    pub fn ended(&self) -> bool {
        self.ctl.end.load(Ordering::Acquire) != u64::MAX
    }

    /// Frames of silence played where sound had not arrived in time.
    pub fn starved(&self) -> u64 {
        self.ctl.starved.load(Ordering::Relaxed)
    }
}

impl Drop for VoiceWriter {
    fn drop(&mut self) {
        let playing = self.ctl.playing.swap(false, Ordering::AcqRel);
        if let Some(monitor) = &self.ctl.monitor {
            monitor.revoke();
        } else if playing {
            self.shared.want(false);
        }
        self.ctl.closed.store(true, Ordering::Release);
        self.shared.tell();
    }
}

/// The device's side of the mixer. One: the device calls it for every buffer.
pub struct Renderer {
    shared: Arc<Shared>,
    add: rtrb::Consumer<Voice>,
    gone: rtrb::Producer<Voice>,
    voices: Vec<Voice>,
}

impl fmt::Debug for Renderer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Renderer")
            .field("voices", &self.voices.len())
            .finish_non_exhaustive()
    }
}

impl Renderer {
    /// Fills `out` (interleaved stereo at [`RATE`]) with the mix. `sounds_at`: the monotonic time
    /// at which its first frame is heard. No lock, no allocation; a few atomic words a voice.
    pub fn render(&mut self, out: &mut [f32], sounds_at: Ns) {
        #[cfg(feature = "measure")]
        let started = real_ns();
        out.fill(0.0);
        while self.voices.len() < MAX_VOICES {
            match self.add.pop() {
                Ok(voice) => self.voices.push(voice),
                Err(_) => break,
            }
        }
        let master = f32::from_bits(self.shared.master.load(Ordering::Relaxed));
        let (mut i, mut over) = (0, false);
        while i < self.voices.len() {
            if self.voices[i].mix(out, sounds_at, master, &self.shared) || self.gone.is_full() {
                i += 1;
                continue;
            }
            let _ = self.gone.push(self.voices.swap_remove(i));
            over = true;
        }
        if over {
            self.shared.tell();
        }
        for sample in out.iter_mut() {
            *sample = sample.clamp(-1.0, 1.0);
        }
        let s = &self.shared;
        #[cfg(feature = "measure")]
        {
            let took = real_ns().saturating_sub(started);
            s.buffers.fetch_add(1, Ordering::Relaxed);
            s.frames
                .fetch_add((out.len() / CHANNELS) as u64, Ordering::Relaxed);
            s.render_ns.fetch_add(took, Ordering::Relaxed);
            s.render_max_ns.fetch_max(took, Ordering::Relaxed);
        }
        s.voices.store(self.voices.len() as u32, Ordering::Relaxed);
    }

    /// Lets go of the voices that are over without rendering (no device runs): closed streams
    /// and stopped clips. Clips still to play wait for a device.
    pub fn sweep(&mut self) {
        let mut silence = [0.0f32; 0];
        while self.voices.len() < MAX_VOICES {
            match self.add.pop() {
                Ok(voice) => self.voices.push(voice),
                Err(_) => break,
            }
        }
        let mut i = 0;
        while i < self.voices.len() {
            let over = match &self.voices[i].0 {
                Kind::Stream { ctl, .. } => ctl.closed.load(Ordering::Acquire),
                Kind::Clip { ctl, .. } => ctl.stop.load(Ordering::Acquire),
            };
            if !over || self.gone.is_full() {
                i += 1;
                continue;
            }
            let _ = self.voices[i].mix(&mut silence, 0, 0.0, &self.shared);
            let _ = self.gone.push(self.voices.swap_remove(i));
        }
        self.shared
            .voices
            .store(self.voices.len() as u32, Ordering::Relaxed);
    }
}

impl Voice {
    /// Adds the voice to `out`. `false`: it is over and leaves the Renderer.
    fn mix(&mut self, out: &mut [f32], sounds_at: Ns, master: f32, shared: &Shared) -> bool {
        match &mut self.0 {
            Kind::Clip {
                clip,
                step,
                cursor,
                ctl,
            } => {
                if ctl.state.load(Ordering::Relaxed) != 0 {
                    return false;
                }
                if ctl.stop.load(Ordering::Acquire) {
                    ctl.state.store(2, Ordering::Release);
                    shared.want(false);
                    return false;
                }
                let gain = f32::from_bits(ctl.gain.load(Ordering::Relaxed)) * master;
                let samples = &clip.samples;
                for frame in out.as_chunks_mut::<CHANNELS>().0 {
                    let at = *cursor as usize;
                    let Some(&a) = samples.get(at) else {
                        break;
                    };
                    let b = samples.get(at + 1).copied().unwrap_or(a);
                    let value = sane(a + (b - a) * cursor.fract() as f32) * gain;
                    for sample in frame {
                        *sample += value;
                    }
                    *cursor += *step;
                }
                if (*cursor as usize) < samples.len() {
                    return true;
                }
                ctl.state.store(1, Ordering::Release);
                shared.want(false);
                false
            }
            Kind::Stream {
                ring,
                ctl,
                epoch,
                taken,
                base,
                base_frame,
                stalled,
                running,
            } => {
                if ctl.closed.load(Ordering::Acquire) {
                    return false;
                }
                // Guard the consumer too. A queued microphone buffer (or a write
                // racing a device failure) must never cross to another output.
                if let Some(monitor)=&ctl.monitor {
                    let expires=ctl.expires.load(Ordering::Acquire);
                    if expires!=u64::MAX && sounds_at.saturating_add(
                        (out.len()/CHANNELS) as u64 * 1_000_000_000 / u64::from(RATE))>=expires {
                        monitor.revoke();
                    }
                    if !monitor.ready() {return true;}
                }
                let now = ctl.epoch.load(Ordering::Acquire);
                if now & 1 == 1 {
                    return true;
                }
                if now != *epoch {
                    let (cut, at) = (
                        ctl.cut.load(Ordering::Acquire),
                        ctl.base.load(Ordering::Acquire),
                    );
                    if ctl.epoch.load(Ordering::Acquire) != now {
                        return true;
                    }
                    let old = cut
                        .saturating_sub(*taken)
                        .min((ring.slots() / CHANNELS) as u64);
                    if let Ok(chunk) = ring.read_chunk(old as usize * CHANNELS) {
                        chunk.commit_all();
                    }
                    *taken += old;
                    ctl.taken.store(*taken, Ordering::Relaxed);
                    if *taken < cut {
                        return true;
                    }
                    (*epoch, *base, *base_frame, *stalled, *running) = (now, at, cut, false, false);
                }
                if !ctl.playing.load(Ordering::Acquire) {
                    *running = false;
                    return true;
                }
                let seen = ctl.clock.word();
                let frames = out.len() / CHANNELS;
                let media = *base
                    + ((*taken - *base_frame) as u128 * 1_000_000_000 / u128::from(RATE))
                        as MediaNs;
                let have = (ring.slots() / CHANNELS).min(frames);
                if have == 0 {
                    let end = ctl.end.load(Ordering::Acquire);
                    if end != u64::MAX && *taken >= end {
                        if *stalled && set_clock(ctl, seen, Some(sounds_at), media) {
                            *stalled = false;
                        }
                    } else {
                        if !*stalled && set_clock(ctl, seen, None, media) {
                            *stalled = true;
                        }
                        *running = false;
                        ctl.starved.fetch_add(frames as u64, Ordering::Relaxed);
                    }
                    wake_writer(ctl, ring.slots());
                    return true;
                }
                let gain = f32::from_bits(ctl.gain.load(Ordering::Relaxed)) * master;
                if let Ok(chunk) = ring.read_chunk(have * CHANNELS) {
                    let (a, b) = chunk.as_slices();
                    if gain != 0.0 {
                        for (to, from) in out.iter_mut().zip(a.iter().chain(b)) {
                            *to += *from * gain;
                        }
                    }
                    chunk.commit_all();
                }
                *taken += have as u64;
                ctl.taken.store(*taken, Ordering::Relaxed);
                if set_clock(ctl, seen, Some(sounds_at), media) {
                    *stalled = false;
                    if !*running {
                        *running = true;
                        ctl.started.store(true, Ordering::Release);
                        ctl.wake.notify();
                    }
                }
                if have < frames && ctl.end.load(Ordering::Acquire) == u64::MAX {
                    ctl.starved
                        .fetch_add((frames - have) as u64, Ordering::Relaxed);
                }
                wake_writer(ctl, ring.slots());
                true
            }
        }
    }
}

/// Stores a playing voice's clock: running from `media` at `play`, or standing at `media`.
/// `seen`: the clock's word read at the start of the buffer. `false`: the writer's thread set the
/// clock meanwhile and its value stands. A pause that came while the buffer was mixed, before
/// the clock was read, gets the clock back as it set it.
fn set_clock(ctl: &StreamCtl, seen: i64, play: Option<Ns>, media: MediaNs) -> bool {
    let stored = match play {
        Some(sounds_at) => ctl.clock.play_if(seen, sounds_at, media),
        None => ctl.clock.pause_if(seen, media),
    };
    match stored {
        Ok(word) if !ctl.playing.load(Ordering::Acquire) => {
            ctl.clock.restore_if(word, seen);
            false
        }
        Ok(_) => true,
        Err(_) => false,
    }
}

/// Wakes a writer that waits for room once enough is free. `readable`: the samples still in
/// the ring, as its reader sees them. A writer not yet asleep looks at the room again after it
/// arms its wake, so nothing is lost.
fn wake_writer(ctl: &StreamCtl, readable: usize) {
    let free = (VOICE_FRAMES * CHANNELS).saturating_sub(readable) / CHANNELS;
    if free >= ROOM_FRAMES && ctl.want_room.swap(false, Ordering::AcqRel) {
        ctl.wake.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock() -> Arc<MediaClock> {
        Arc::new(MediaClock::new())
    }

    /// One period of mixed sound at `sounds_at`.
    fn buffer(r: &mut Renderer, frames: usize, sounds_at: Ns) -> Vec<f32> {
        let mut out = vec![1.0; frames * CHANNELS];
        r.render(&mut out, sounds_at);
        out
    }

    const MS: i64 = 1_000_000;

    #[test]
    fn a_clip_is_resampled_played_once_and_reported_off_the_callback() {
        let (mixer, mut r) = Mixer::new();
        let clip = Clip {
            samples: Arc::from(vec![0.0, 0.5, 1.0, 0.5]),
            rate: RATE / 2,
        };
        let ended = Arc::new(Mutex::new(None));
        let sink = ended.clone();
        let handle = mixer
            .play(
                clip,
                0.5,
                Some(Box::new(move |whole| {
                    *sink.lock().expect("lock") = Some(whole)
                })),
            )
            .expect("room");
        assert!(mixer.wanted() && handle.playing());
        let out = buffer(&mut r, 6, 0);
        assert_eq!(
            out,
            vec![
                0.0, 0.0, 0.125, 0.125, 0.25, 0.25, 0.375, 0.375, 0.5, 0.5, 0.375, 0.375
            ]
        );
        assert!(mixer.wanted(), "two frames of the clip are left");
        let out = buffer(&mut r, 6, 0);
        assert_eq!(
            &out[..4],
            &[0.25, 0.25, 0.25, 0.25],
            "the last sample is held to the end of its time"
        );
        assert!(out[4..].iter().all(|s| *s == 0.0), "then silence");
        assert!(!mixer.wanted() && !handle.playing());
        assert_eq!(
            *ended.lock().expect("lock"),
            None,
            "nothing runs in the callback"
        );
        mixer.collect();
        assert_eq!(*ended.lock().expect("lock"), Some(true));
        assert_eq!(mixer.stats().voices, 0);
    }

    #[test]
    fn a_stopped_clip_ends_with_the_next_buffer_and_says_it_was_stopped() {
        let (mixer, mut r) = Mixer::new();
        let ended = Arc::new(Mutex::new(None));
        let sink = ended.clone();
        let handle = mixer
            .play(
                Clip {
                    samples: Arc::from(vec![1.0; 48_000]),
                    rate: RATE,
                },
                1.0,
                Some(Box::new(move |whole| {
                    *sink.lock().expect("lock") = Some(whole)
                })),
            )
            .expect("room");
        assert_eq!(buffer(&mut r, 4, 0), vec![1.0; 8]);
        handle.stop();
        assert!(buffer(&mut r, 4, 0).iter().all(|s| *s == 0.0));
        mixer.collect();
        assert_eq!(*ended.lock().expect("lock"), Some(false));
        assert!(!mixer.wanted());
        assert_eq!(
            mixer
                .play(
                    Clip {
                        samples: Arc::from(Vec::new()),
                        rate: RATE
                    },
                    1.0,
                    None
                )
                .err(),
            Some(AudioError::Clip("The sound is empty"))
        );
        assert!(
            mixer
                .play(
                    Clip {
                        samples: Arc::from(vec![0.0]),
                        rate: 10
                    },
                    1.0,
                    None
                )
                .is_err()
        );
    }

    #[test]
    fn a_live_grant_can_only_shorten_and_mute_queued_audio() {
        for stop in [false,true] {
            let (mixer,mut renderer)=Mixer::new();
            let monitor=Monitor::default();
            monitor.admit();
            let mut voice=mixer.stream(clock(),Wake::parked(),Some(monitor)).unwrap();
            let grant=voice.restrict_output(20_000_000).unwrap();
            let second=voice.restrict_output(1_000_000_000).unwrap();
            assert_eq!(voice.write(&[0.25;2880]),1440);
            voice.set_playing(true);
            assert_eq!(buffer(&mut renderer,480,0),vec![0.25;960]);
            if stop {grant.stop();}
            let time=if stop {1_000_000} else {15_000_000};
            assert_eq!(buffer(&mut renderer,480,time),vec![0.;960]);
            assert!(!second.live());
            assert_eq!(voice.write(&[0.5;20]),0);
            assert!(mixer.voice(clock(),Wake::parked()).unwrap().restrict_output(100).is_none());
        }
    }

    #[test]
    fn a_playing_voice_sets_its_clock_with_every_buffer() {
        let (mixer, mut r) = Mixer::new();
        let (c, wake) = (clock(), Wake::eventfd().expect("eventfd"));
        let mut voice = mixer.voice(c.clone(), wake).expect("room");
        voice.seek(5_000 * MS);
        c.pause(5_000 * MS);
        assert_eq!(voice.write(&vec![0.25; 960 * CHANNELS]), 960);
        assert!(buffer(&mut r, 480, 1_000_000_000).iter().all(|s| *s == 0.0));
        assert!(c.is_paused() && voice.buffered() == 960 && !mixer.wanted());
        voice.set_playing(true);
        assert!(mixer.wanted());
        assert_eq!(buffer(&mut r, 480, 2_000_000_000), vec![0.25; 960]);
        assert_eq!(c.at(2_000_000_000), 5_000 * MS);
        assert_eq!(c.at(2_010_000_000), 5_010 * MS);
        buffer(&mut r, 480, 2_011_000_000);
        assert_eq!(c.at(2_011_000_000), 5_010 * MS);
        assert!(buffer(&mut r, 480, 2_021_000_000).iter().all(|s| *s == 0.0));
        assert!(c.is_paused());
        assert_eq!((c.at(9_000_000_000), voice.starved()), (5_020 * MS, 480));
        voice.write(&vec![0.5; 480 * CHANNELS]);
        buffer(&mut r, 480, 3_000_000_000);
        assert_eq!(c.at(3_000_000_000), 5_020 * MS);
        voice.set_gain(0.0);
        voice.write(&vec![0.5; 480 * CHANNELS]);
        assert!(buffer(&mut r, 480, 3_010_000_000).iter().all(|s| *s == 0.0));
        assert_eq!(c.at(3_010_000_000), 5_030 * MS);
    }

    #[test]
    fn a_seek_passes_over_what_was_written_before_it() {
        let (mixer, mut r) = Mixer::new();
        let (c, wake) = (clock(), Wake::eventfd().expect("eventfd"));
        let mut voice = mixer.voice(c.clone(), wake).expect("room");
        voice.set_playing(true);
        voice.write(&vec![0.1; 2_000 * CHANNELS]);
        assert_eq!(buffer(&mut r, 480, 0)[0], 0.1);
        voice.seek(60_000 * MS);
        voice.write(&vec![0.9; 480 * CHANNELS]);
        assert_eq!(buffer(&mut r, 480, 1_000_000_000), vec![0.9; 960]);
        assert_eq!(c.at(1_000_000_000), 60_000 * MS);
        assert_eq!(voice.buffered(), 0);
    }

    #[test]
    fn after_the_last_frame_the_clock_runs_on_and_a_pause_stops_it() {
        let (mixer, mut r) = Mixer::new();
        let (c, wake) = (clock(), Wake::eventfd().expect("eventfd"));
        let mut voice = mixer.voice(c.clone(), wake).expect("room");
        voice.set_playing(true);
        voice.write(&vec![0.5; 240 * CHANNELS]);
        voice.end();
        let out = buffer(&mut r, 480, 1_000_000_000);
        assert!(out[..480].iter().all(|s| *s == 0.5) && out[480..].iter().all(|s| *s == 0.0));
        buffer(&mut r, 480, 1_010_000_000);
        assert!(!c.is_paused(), "the sound is over, the pictures go on");
        assert_eq!((c.at(1_020_000_000), voice.starved()), (20 * MS, 0));
        voice.set_playing(false);
        assert!(c.is_paused() && !mixer.wanted());
        drop(voice);
        buffer(&mut r, 480, 2_000_000_000);
        mixer.collect();
        assert_eq!(mixer.stats().voices, 0);
    }

    #[test]
    fn a_writer_waiting_for_room_is_woken_once_when_half_the_ring_is_free() {
        let (mixer, mut r) = Mixer::new();
        let wake = Wake::eventfd().expect("eventfd");
        let mut voice = mixer.voice(clock(), wake.clone()).expect("room");
        voice.set_playing(true);
        assert_eq!(
            voice.write(&vec![0.0; (VOICE_FRAMES + 100) * CHANNELS]),
            VOICE_FRAMES,
            "the ring's length and no more"
        );
        // The first frame played starts the clock, which wakes the writer too (`take_started`):
        // that wake comes first, so the ones counted below are the room's alone.
        buffer(&mut r, 1, 0);
        assert!(voice.take_started());
        assert!(!voice.wait_room());
        wake.arm();
        let before = wake.wakes_sent();
        buffer(&mut r, ROOM_FRAMES - 2, 0);
        assert_eq!(wake.wakes_sent(), before, "not yet half");
        buffer(&mut r, 1, 0);
        assert_eq!(wake.wakes_sent(), before + 1);
        buffer(&mut r, 480, 0);
        assert_eq!(wake.wakes_sent(), before + 1, "once for each wait");
        assert!(voice.wait_room(), "room at once: no wake is owed");
    }

    #[test]
    fn the_master_gain_scales_everything_and_the_mix_is_held_to_full_scale() {
        let (mixer, mut r) = Mixer::new();
        for _ in 0..3 {
            mixer
                .play(
                    Clip {
                        samples: Arc::from(vec![0.75; 8]),
                        rate: RATE,
                    },
                    1.0,
                    None,
                )
                .expect("room");
        }
        assert_eq!(
            buffer(&mut r, 2, 0),
            vec![1.0; 4],
            "three voices of 0.75 are held to 1"
        );
        mixer.set_master(0.25);
        let out = buffer(&mut r, 2, 0);
        assert!(out.iter().all(|s| (*s - 0.5625).abs() < 1e-6), "{out:?}");
    }
}
