//! The media thread of one source (`05n` §1: "Media: one per active source; owns that decoder;
//! sleeps on the decoder"; `05l` §2 and §11; `02f` §13 "Suspension").
//!
//! ```text
//! one turn:
//!   commands        play, pause, seek, close
//!   the end         the clock reached the media's length: it stops there
//!   shown?          nothing shows the stream: nothing is decoded; put to rest by its consumer
//!                   (2 s later), the decoder and the memory at home are given up
//!   a frame         while a memory is at home and frames are wanted: the decoder's next frame,
//!                   straight into the memory, published with its time. Up to two frames ahead
//!                   of the one shown (the memories in circulation are the bound)
//!   sleep           poll: the wake (a command, memory back, shown, hidden or at rest, the
//!                   displayed size), the decoder's pipe while its data is awaited, and one
//!                   deadline at most (the end, or a decoder that answers nothing)
//! ```
//!
//! **The displayed size** (MD-30). The consumer says how large the picture is drawn; a decoder
//! that follows it (`Engine::sized`) is told when that, or whether frames are flowing, changes.
//! Standing or hidden, it starts again at the new size where the source stands; flowing, it
//! changes over between two frames and says so (`Step::Layout`), and this thread then tells
//! the consumer the new layout. The frames queued before are still shown at their times.
//!
//! The thread never spins and has no periodic timer: a source that plays ahead of its consumer
//! sleeps until memory returns; a paused, ended or hidden one sleeps until told otherwise.
//!
//! **Time.** The frame shown is chosen by the source's clock at the consumer's latch, so this
//! thread only has to be ahead of it. With no sound, this thread sets the clock: a source
//! stands at its position until the first frame of that position is published, then runs (a
//! slow start loses nothing, and a source never shown has not begun). Once it runs it runs on
//! unseen; a source that fell behind (it was hidden, the machine was busy) repositions its
//! decoder at the clock's position rather than showing what is already over.
//!
//! **Sound** (MD-22). A source with sound and a mixer to play it through writes its sound into a
//! voice of the mixer: a second decoder, so the pictures can stop while the sound goes on. The
//! clock is then the sound's. While the source stands (opened, paused, sought, at its end) this
//! thread holds the clock at the position; when it runs, the mixer's device callback stores the
//! clock with every buffer it takes, so the pictures follow what is heard. It starts to run when
//! the first sound is in the voice and, where something shows it, the picture of its position
//! is out. Sound that fails leaves the source playing silent on this thread's clock.

use crate::audio::mixer::ROOM_FRAMES;
use crate::audio::{RATE, VoiceWriter};
use crate::error::Error;
use crate::exchange::{Layout, MediaClock, MediaNs, Memory, StreamWriter};
use crate::ffmpeg::{FfmpegEngine, FfmpegSound, Input, MAX_POSITION, Pumped};
use crate::gif::GifEngine;
use crate::player::{Command, Event, Events, Info, Media, Options, Shared, State};
use lince_wire::sync::{Receiver, Wake};
use lince_wire::time::{Ns, now_ns};
use rustix::event::{PollFd, PollFlags, poll};
use std::os::fd::BorrowedFd;
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// A decoder asked for a frame has given nothing for this long: the source fails (the
/// product's 10 s read timeout). `Options::stuck_after`.
pub const STUCK_NS: Ns = 10_000_000_000;

/// How long a decoder in the middle of writing a frame is left to fill its pipe (a megabyte is
/// copied in well under this).
pub const SOON_NS: Ns = 300_000;

/// Sound in its voice before a source with sound starts to run: a twentieth of a second.
pub const PRIME_FRAMES: usize = RATE as usize / 20;

/// What the sound waits for before more can be written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SoundWait {
    Nothing,
    /// Its decoder's pipe is empty.
    Pipe,
    /// Its voice is full.
    Room,
}

/// A source's sound: its decoder and its voice in the mixer.
struct Sound {
    decoder: FfmpegSound,
    voice: VoiceWriter,
    /// The decoder must be positioned where the source stands before its next sample (the
    /// start, a seek).
    jump: bool,
    /// The sound from the position on is all in the voice.
    done: bool,
    wait: SoundWait,
    /// Since when the decoder has been asked for sound and given none.
    waiting_since: Option<Ns>,
}

/// What a turn did about the sound.
enum SoundTurn {
    Idle,
    /// Something was done: look again.
    Again,
    Failed(String),
}

/// What a decoder gave when asked for its next frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// The memory holds a whole frame, shown from `pts` on; `damage`: what differs from the frame
    /// given before (`None`: all of it).
    Frame { pts: MediaNs, damage: Option<[u32; 4]> },
    /// Nothing yet: more comes when the decoder's descriptor is readable.
    Wait,
    /// Part of a frame is in and the rest is being written: ask again in a moment
    /// ([`SOON_NS`]), not at its first byte.
    Soon,
    /// No frame is left: the media ends at `at`.
    End { at: MediaNs },
    /// The frames are of another layout from the next one on ([`Engine::layout`]): nothing was
    /// written to the memory. Ask again with a memory of the new layout.
    Layout,
}

/// What a decoder does when what shows it changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Resize {
    /// Nothing for this thread to do (the size is the one in use, or the decoder changes over
    /// by itself between two frames).
    Nothing,
    /// The decoder gave up what it had: it is positioned again where the source stands, and its
    /// next frame is whole, of its new layout.
    Jump,
}

/// What a decoder's work beside the frames waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Aside {
    Nothing,
    /// The second descriptor of [`Engine::fds`] to be readable.
    Wait,
    /// A moment ([`SOON_NS`]): data is being written.
    Soon,
}

/// A decoder, as the media thread drives it.
pub(crate) trait Engine {
    fn info(&self) -> Info;

    fn layout(&self) -> Layout;

    /// Positions the decoder: its next frame is the one shown at `at`, and it is whole.
    fn seek(&mut self, at: MediaNs) -> Result<(), Error>;

    /// The source is at `pos`. A decoder that would only give frames already over repositions
    /// itself there and says so (`true`: its next frame is the one shown at `pos`, whole).
    fn catch_up(&mut self, pos: MediaNs) -> Result<bool, Error>;

    /// The next frame, into `mem`. The source is at `pos`: a frame already over may be passed
    /// by, unless a still is `owed` (then the very next frame is given, whatever its time).
    fn frame(&mut self, mem: &mut [u8], pos: MediaNs, owed: bool) -> Result<Step, Error>;

    /// Readable when [`Engine::frame`] can go on after [`Step::Wait`], and when
    /// [`Engine::aside`] can after [`Aside::Wait`].
    fn fds(&self) -> [Option<BorrowedFd<'_>>; 2];

    /// Whether its frames' size follows the size they are shown at. Its layout is then told
    /// to the consumer when its decoder starts, not when it opens, so nothing is made for a
    /// size that is never decoded.
    fn sized(&self) -> bool {
        false
    }

    /// What shows the stream changed: the box its picture is drawn in (`None`: not known) or
    /// whether frames are flowing (`live`: shown, playing, with the frame of its position out).
    fn resize(&mut self, _shown: Option<[u32; 2]>, _live: bool, _now: Ns) -> Resize {
        Resize::Nothing
    }

    /// Work beside the frames (a decoder warming up at another size): what it waits for.
    fn aside(&mut self, _now: Ns) -> Aside {
        Aside::Nothing
    }

    /// Nothing shows the stream: what the decoder holds goes. A `seek` brings it back.
    fn release(&mut self);
}

/// The media thread's ends.
pub(crate) struct Ends {
    pub writer: StreamWriter,
    pub commands: Receiver<Command>,
    pub wake: Arc<Wake>,
    pub shared: Arc<Shared>,
    pub events: Events,
}

enum Flow {
    Again,
    /// Sleeps until the wake, the deadline, and — where it is waited for — the output of the
    /// picture decoder, of the one warming up beside it, or of the sound decoder.
    Sleep { deadline: Option<Ns>, decoder: bool, aside: bool, sound: bool },
    Exit,
}

struct Run {
    /// The pictures' decoder; `None`: the source has no picture (sound alone), or it failed.
    engine: Option<Box<dyn Engine>>,
    sound: Option<Sound>,
    writer: StreamWriter,
    commands: Receiver<Command>,
    wake: Arc<Wake>,
    shared: Arc<Shared>,
    events: Events,
    clock: Arc<MediaClock>,
    /// Where this thread stood the source (it opened, paused, sought, ended): the clock is
    /// this thread's and holds this. `None`: the source runs and the clock tells where it is.
    stand: Option<MediaNs>,
    volume: f32,
    muted: bool,
    /// What the user asked for: playing, or standing still.
    playing: bool,
    /// The media's length on its own timeline, once known.
    length: Option<MediaNs>,
    /// The clock reached the length, stopped there, and the component was told.
    ended: bool,
    /// The decoder gave its last frame (since the last seek).
    exhausted: bool,
    /// No frame of the position the source stands at has been published yet.
    still_owed: bool,
    /// The source runs as soon as what it starts with is ready (the frame of its position, the
    /// first sound).
    rolling: bool,
    /// The decoder must be positioned at the clock's position before its next frame (a seek).
    jump: bool,
    /// The decoder was given up (the stream is at rest, or nobody holds it): as `jump`, and
    /// what was queued before is over.
    released: bool,
    /// The memory being filled.
    have: Option<Memory>,
    /// Since when the decoder has been asked for a frame and given nothing.
    waiting_since: Option<Ns>,
    /// The decoder is in the middle of a frame: it is asked again at this time, not sooner.
    soon: Option<Ns>,
    failed: bool,
    /// The displayed size and whether frames were flowing, as the decoder was last told.
    size_seen: Option<[u32; 2]>,
    live_seen: bool,
    /// The decoder's work beside the frames is asked again at this time.
    aside_soon: Option<Ns>,
    /// What the last turn saw, for the re-check before sleeping.
    shown_seen: bool,
    rest_seen: bool,
    gone_seen: bool,
    wants_memory: bool,
    /// Turns of the loop so far (a thread at rest takes none).
    turns: u64,
    stuck_after: Ns,
    /// Who asked to be told when this thread next has nothing left to do.
    settling: Vec<std::sync::mpsc::Sender<()>>,
}

/// The body of a source's media thread: opens `media` and plays it until the handle closes it.
pub(crate) fn run(media: Media, options: Options, ends: Ends) {
    let Ends { writer, commands, wake, shared, events } = ends;
    let clock = shared.clock.clone();
    let mut run = Run {
        engine: None,
        sound: None,
        writer,
        commands,
        wake,
        shared,
        events,
        clock,
        stand: Some(0),
        volume: options.volume,
        muted: options.muted,
        playing: !options.paused,
        length: None,
        ended: false,
        exhausted: false,
        still_owed: true,
        rolling: false,
        jump: true,
        released: false,
        have: None,
        waiting_since: None,
        soon: None,
        failed: false,
        size_seen: None,
        live_seen: false,
        aside_soon: None,
        shown_seen: false,
        rest_seen: false,
        gone_seen: false,
        wants_memory: false,
        turns: 0,
        stuck_after: options.stuck_after,
        settling: Vec::new(),
    };
    run.open(media, &options);
    loop {
        match run.turn() {
            Flow::Again => {}
            Flow::Sleep { deadline, decoder, aside, sound } => run.sleep(deadline, decoder, aside, sound),
            Flow::Exit => break,
        }
    }
    (run.engine, run.sound) = (None, None);
    run.set_state(State::Closed);
}

/// What an input played through `ffmpeg` is: its pictures' decoder (if it has pictures), what
/// it is, and its sound's input when it has sound and there is a mixer to play it.
type Opened = (Option<Box<dyn Engine>>, Info, Option<Input>);

fn open_ffmpeg(input: Input, options: &Options) -> Result<Opened, Error> {
    let probe = crate::ffmpeg::probe(&input, std::time::Duration::from_nanos(options.stuck_after))?;
    let sound = (probe.sound && options.sound.is_some()).then(|| input.clone());
    let alone = Info { size: [0, 0], duration: probe.duration, frames: None, rate: None, sound: probe.sound };
    match FfmpegEngine::open(input, probe, options.max_size, options.stuck_after)? {
        Some(engine) => {
            let info = engine.info();
            Ok((Some(Box::new(engine)), info, sound))
        }
        None if sound.is_some() => Ok((None, alone, sound)),
        // No picture, and no sound that could be played.
        None => Err(Error::Empty),
    }
}

impl Run {
    fn emit(&mut self, event: Event) {
        (self.events)(event);
    }

    fn set_state(&mut self, state: State) {
        if self.shared.state.swap(state as u8, Ordering::AcqRel) != state as u8 {
            self.emit(Event::State(state));
        }
    }

    /// The state a source that has not ended shows.
    fn running_state(&self) -> State {
        if self.playing { State::Playing } else { State::Paused }
    }

    /// Where the source is: where this thread stood it, else what its clock says.
    fn position(&self, now: Ns) -> MediaNs {
        self.stand.unwrap_or_else(|| self.clock.at(now))
    }

    /// Stands the source at `at`: its sound stops being taken, and the clock is this thread's
    /// until the source runs again.
    fn stand_at(&mut self, at: MediaNs) {
        if let Some(sound) = self.sound.as_mut() {
            sound.voice.set_playing(false);
        }
        self.clock.pause(at);
        self.stand = Some(at);
    }

    fn gain(&self) -> f32 {
        if self.muted { 0.0 } else { self.volume }
    }

    fn fail(&mut self, error: Error) {
        self.failed = true;
        (self.engine, self.sound) = (None, None);
        if let Some(mem) = self.have.take() {
            self.writer.put_back(mem);
        }
        let pos = self.position(now_ns());
        self.clock.pause(pos);
        self.stand = Some(pos);
        self.shared.state.store(State::Failed as u8, Ordering::Release);
        self.emit(Event::Failed(error));
    }

    fn open(&mut self, media: Media, options: &Options) {
        let opened: Result<Opened, Error> = match media {
            Media::Gif(path) => GifEngine::open(&path).map(|e| {
                let info = e.info();
                (Some(Box::new(e) as Box<dyn Engine>), info, None)
            }),
            Media::File(path) => open_ffmpeg(Input::File(path), options),
            Media::Url(url) => open_ffmpeg(Input::Url(url), options),
        };
        let (engine, info, sound) = match opened {
            Ok(opened) => opened,
            Err(e) => return self.fail(e),
        };
        self.set_length(info.duration);
        match &engine {
            // A decoder that follows the displayed size says its layout when it starts.
            Some(engine) if engine.sized() => {}
            Some(engine) => self.writer.configure(engine.layout()),
            // Sound alone: no picture is ever owed.
            None => (self.exhausted, self.still_owed) = (true, false),
        }
        self.engine = engine;
        if let (Some(input), Some(mixer)) = (sound, options.sound.as_ref()) {
            match mixer.voice(self.clock.clone(), self.wake.clone()) {
                Ok(voice) => {
                    voice.set_gain(self.gain());
                    self.sound = Some(Sound { decoder: FfmpegSound::new(input), voice, jump: true, done: false, wait: SoundWait::Nothing, waiting_since: None });
                }
                Err(e) => self.emit(Event::SoundFailed(e.to_string())),
            }
        }
        if self.engine.is_none() && self.sound.is_none() {
            return self.fail(Error::Empty);
        }
        self.emit(Event::Ready(info));
        // It stands at its start position until what it starts with is ready.
        let at = self.hold(options.position);
        if let Some(sound) = self.sound.as_mut() {
            sound.voice.seek(at);
        }
        self.stand_at(at);
        self.start_clock();
        self.set_state(self.running_state());
    }

    fn set_length(&mut self, length: Option<MediaNs>) {
        self.length = length;
        if let Some(d) = length {
            self.shared.duration.store(d, Ordering::Relaxed);
        }
    }

    /// `at` held to the media's length and the product's longest position.
    fn hold(&self, at: MediaNs) -> MediaNs {
        at.clamp(0, self.length.unwrap_or(MAX_POSITION).min(MAX_POSITION))
    }

    /// Whether what the source starts with is there: the frame of its position, where it has
    /// pictures (a source with sound does not wait for a picture nothing shows), and the first
    /// sound in its voice.
    fn ready(&self) -> bool {
        let shown = self.writer.shown() && !self.writer.consumer_gone();
        let picture = !self.still_owed || self.engine.is_none() || (self.sound.is_some() && !shown);
        let sound = self.sound.as_ref().is_none_or(|s| s.done || s.voice.since_seek() >= PRIME_FRAMES as u64);
        picture && sound
    }

    /// The source should run from where it stands: now when what it starts with is ready, else
    /// as soon as it is.
    fn start_clock(&mut self) {
        let wants = self.playing && !self.ended;
        self.rolling = wants && !self.ready();
        if !wants || self.rolling {
            return;
        }
        match self.sound.as_mut() {
            // The mixer starts the clock with the first buffer it takes, and this thread is
            // told (`take_started`).
            Some(sound) => sound.voice.set_playing(true),
            None => {
                let now = now_ns();
                self.clock.play(now, self.position(now));
                self.writer.kick();
            }
        }
        self.stand = None;
    }

    fn play(&mut self) {
        if self.playing {
            return;
        }
        self.playing = true;
        self.start_clock();
        if !self.ended {
            self.set_state(State::Playing);
        }
    }

    fn pause(&mut self) {
        if !self.playing {
            return;
        }
        self.playing = false;
        self.rolling = false;
        let pos = self.position(now_ns());
        self.stand_at(pos);
        if !self.ended {
            self.set_state(State::Paused);
        }
    }

    fn seek(&mut self, to: MediaNs) {
        let to = self.hold(to);
        // What is queued is of the old position; the decoders move when they are next wanted.
        self.writer.seek();
        let pictures = self.engine.is_some();
        (self.jump, self.ended, self.exhausted, self.still_owed, self.waiting_since) = (true, false, !pictures, pictures, None);
        if let Some(sound) = self.sound.as_mut() {
            sound.voice.set_playing(false);
            sound.voice.seek(to);
            (sound.jump, sound.done, sound.waiting_since) = (true, false, None);
        }
        self.stand_at(to);
        self.start_clock();
        self.set_state(self.running_state());
    }

    /// Another consumer shows the pictures from now on: the next frame is whole, and of the
    /// position the source is at.
    fn attach(&mut self, writer: StreamWriter) {
        // The memory being filled was the consumer's before.
        self.have = None;
        self.writer = writer;
        // The new consumer has not said how large it shows the picture: the decoder keeps its
        // size until it does, rather than starting at its full size for a moment.
        (self.size_seen, self.live_seen) = (None, false);
        if let Some(engine) = self.engine.as_mut() {
            self.writer.configure(engine.layout());
            engine.release();
            (self.released, self.exhausted, self.still_owed, self.waiting_since, self.soon) = (true, false, true, None, None);
        }
    }

    /// The sound stopped or could not start: the source goes on silent, on this thread's clock.
    fn drop_sound(&mut self, why: String) {
        self.sound = None;
        if self.engine.is_none() {
            // Sound was all it had.
            return self.fail(Error::Decoder(why));
        }
        self.emit(Event::SoundFailed(why));
        if self.stand.is_none() {
            let now = now_ns();
            self.clock.play(now, self.clock.at(now));
            self.writer.kick();
        } else if self.rolling {
            self.start_clock();
        }
    }

    /// The sound: its decoder's output into its voice, while the source plays or is about to.
    fn pump_sound(&mut self, now: Ns) -> SoundTurn {
        let (pos, wanted, patience) = (self.position(now), self.playing && !self.ended, self.stuck_after);
        let Some(sound) = self.sound.as_mut() else {
            return SoundTurn::Idle;
        };
        if sound.voice.take_started() {
            // The clock runs: whoever shows the pictures looks again.
            self.writer.kick();
        }
        sound.wait = SoundWait::Nothing;
        if !wanted || sound.done {
            sound.waiting_since = None;
            return SoundTurn::Idle;
        }
        if sound.jump {
            if let Err(e) = sound.decoder.start_at(pos) {
                return SoundTurn::Failed(e.to_string());
            }
            (sound.jump, sound.waiting_since) = (false, None);
        }
        let pumped = sound.decoder.pump(&mut sound.voice);
        self.shared.sound.store(sound.voice.since_seek(), Ordering::Relaxed);
        match pumped {
            Ok(Pumped::Wait { wrote }) => {
                if wrote {
                    sound.waiting_since = None;
                }
                let since = *sound.waiting_since.get_or_insert(now);
                if now.saturating_sub(since) >= patience {
                    return SoundTurn::Failed("The sound decoder stopped answering".into());
                }
                sound.wait = SoundWait::Pipe;
                SoundTurn::Idle
            }
            Ok(Pumped::Full) => {
                sound.waiting_since = None;
                if sound.voice.wait_room() {
                    return SoundTurn::Again;
                }
                sound.wait = SoundWait::Room;
                SoundTurn::Idle
            }
            Ok(Pumped::End { at }) => {
                (sound.done, sound.waiting_since) = (true, None);
                if self.engine.is_none() {
                    // Sound alone: it is as long as its sound.
                    self.set_length(Some(self.length.map_or(at, |l| l.max(at))));
                }
                SoundTurn::Idle
            }
            Err(e) => SoundTurn::Failed(e.to_string()),
        }
    }

    fn turn(&mut self) -> Flow {
        // 1. Commands.
        while let Some(command) = self.commands.recv() {
            match command {
                Command::Close => return Flow::Exit,
                Command::Settle(reply) => self.settling.push(reply),
                // A source that failed stays as it failed.
                _ if self.failed => {}
                Command::Play => self.play(),
                Command::Pause => self.pause(),
                Command::Seek(to) => self.seek(to),
                Command::Volume(volume) => {
                    self.volume = volume;
                    if let Some(sound) = &self.sound {
                        sound.voice.set_gain(self.gain());
                    }
                }
                Command::Mute(muted) => {
                    self.muted = muted;
                    if let Some(sound) = &self.sound {
                        sound.voice.set_gain(self.gain());
                    }
                }
                Command::Attach(writer) => self.attach(writer),
            }
        }
        if self.commands.is_abandoned() {
            return Flow::Exit;
        }
        let gone = self.writer.consumer_gone();
        let shown = self.writer.shown() && !gone;
        let resting = self.writer.resting();
        (self.shown_seen, self.rest_seen, self.gone_seen, self.wants_memory) = (shown, resting, gone, false);
        self.turns += 1;
        self.shared.turns.store(self.turns, Ordering::Relaxed);
        if self.failed {
            return Flow::Sleep { deadline: None, decoder: false, aside: false, sound: false };
        }
        let now = now_ns();

        // 2. The end: the source stands at the media's length. A decoder that has not given its
        // last frame yet (the stream was hidden) owes the picture of the end.
        if let Some(length) = self.length
            && self.playing
            && !self.ended
            && self.position(now) >= length
        {
            self.stand_at(length);
            (self.ended, self.rolling) = (true, false);
            self.still_owed |= !self.exhausted;
            self.set_state(State::Ended);
        }

        // 3. Nothing shows the stream: nothing is decoded. At rest (or with nobody holding the
        // stream), the decoder goes and the memory at home is surrendered; the picture is owed
        // again when it is next shown.
        if (resting || gone) && !self.released {
            if let Some(engine) = self.engine.as_mut() {
                engine.release();
            }
            (self.released, self.exhausted, self.still_owed, self.waiting_since) = (true, false, true, None);
            if let Some(mem) = self.have.take() {
                self.writer.put_back(mem);
            }
        }
        if (resting || gone) && self.writer.has_memory() {
            self.writer.surrender();
        }

        // 4. What shows the stream, and how large: the decoder follows (MD-30).
        let live = shown && self.playing && !self.ended && !self.jump && !self.released && !self.still_owed;
        let size = self.writer.shown_size();
        if (size, live) != (self.size_seen, self.live_seen) {
            (self.size_seen, self.live_seen) = (size, live);
            if let Some(engine) = self.engine.as_mut()
                && engine.resize(size, live, now) == Resize::Jump
            {
                // The decoder starts again at the new size where the source stands: what is
                // queued and not latched is of the old run.
                if !self.jump && !self.released {
                    self.writer.seek();
                }
                (self.jump, self.exhausted, self.still_owed, self.waiting_since, self.soon) = (true, false, true, None, None);
                if let Some(mem) = self.have.take() {
                    self.writer.put_back(mem);
                }
            }
        }

        // 5. A frame, while frames are wanted and a memory is at home.
        let want = shown && !self.exhausted && ((self.playing && !self.ended) || self.still_owed);
        if !want {
            self.soon = None;
        }
        if want && self.soon.is_none_or(|at| now >= at) {
            self.soon = None;
            match self.produce(now, self.position(now)) {
                Ok(true) => return Flow::Again,
                Ok(false) => {}
                Err(e) => {
                    self.fail(e);
                    return Flow::Again;
                }
            }
        }

        // 6. The decoder's work beside the frames (one warming up at another size).
        self.aside_soon = None;
        let aside = match self.engine.as_mut().map_or(Aside::Nothing, |e| e.aside(now)) {
            Aside::Nothing => false,
            Aside::Wait => true,
            Aside::Soon => {
                self.aside_soon = Some(now.saturating_add(SOON_NS));
                false
            }
        };

        // 7. The sound, and the start it may have been waited for.
        match self.pump_sound(now) {
            SoundTurn::Idle => {}
            SoundTurn::Again => return Flow::Again,
            SoundTurn::Failed(why) => {
                self.drop_sound(why);
                return Flow::Again;
            }
        }
        if self.rolling {
            self.start_clock();
        }

        // 8. Sleep until something changes, or one deadline.
        let mut deadline: Option<Ns> = None;
        let mut by = |t: Ns| deadline = Some(deadline.map_or(t, |d: Ns| d.min(t)));
        if let Some(length) = self.length
            && self.playing
            && !self.ended
            && let Some(t) = self.clock.when(length)
        {
            by(t);
        }
        if want && let Some(since) = self.waiting_since {
            by(since.saturating_add(self.stuck_after));
        }
        if let Some(at) = self.soon {
            by(at);
        }
        if let Some(at) = self.aside_soon {
            by(at);
        }
        if let Some(since) = self.sound.as_ref().and_then(|s| s.waiting_since) {
            by(since.saturating_add(self.stuck_after));
        }
        let sound = self.sound.as_ref().is_some_and(|s| s.wait == SoundWait::Pipe);
        Flow::Sleep { deadline, decoder: want && self.have.is_some() && self.waiting_since.is_some() && self.soon.is_none(), aside, sound }
    }

    /// Tries to publish the decoder's next frame. `Ok(true)`: something was done, look again.
    fn produce(&mut self, now: Ns, pos: MediaNs) -> Result<bool, Error> {
        let Some(engine) = self.engine.as_mut() else {
            return Ok(false);
        };
        // The decoder's place: where the clock is, after a seek or a release; a decoder that
        // fell behind says so itself.
        if self.jump || self.released {
            if self.released {
                // What was queued before the stream went to rest is over.
                self.writer.seek();
            }
            engine.seek(pos)?;
            (self.jump, self.released, self.still_owed, self.waiting_since) = (false, false, true, None);
            // The decoder runs: its frames' layout, if the consumer does not have it yet. A
            // memory taken for another layout goes back.
            let layout = engine.layout();
            if self.writer.layout() != Some(layout) {
                if let Some(mem) = self.have.take() {
                    self.writer.put_back(mem);
                }
                self.writer.configure(layout);
            }
        } else if engine.catch_up(pos)? {
            // What is queued is over as well.
            self.writer.seek();
            (self.still_owed, self.waiting_since) = (true, None);
        }
        if self.have.is_none() {
            self.have = self.writer.take();
        }
        let Some(mem) = self.have.as_mut() else {
            self.wants_memory = true;
            return Ok(false);
        };
        match engine.frame(mem.bytes_mut(), pos, self.still_owed)? {
            Step::Frame { pts, damage } => {
                self.waiting_since = None;
                if let Some(mem) = self.have.take() {
                    self.writer.publish(mem, pts, damage);
                }
                self.still_owed = false;
                if self.rolling {
                    self.start_clock();
                }
                Ok(true)
            }
            step @ (Step::Wait | Step::Soon) => {
                let since = *self.waiting_since.get_or_insert(now);
                if now.saturating_sub(since) >= self.stuck_after {
                    return Err(Error::Stuck);
                }
                if step == Step::Soon {
                    self.soon = Some(now.saturating_add(SOON_NS));
                }
                Ok(false)
            }
            Step::Layout => {
                // A decoder at another size took over between two frames: the consumer makes
                // what the new layout needs, and the frame comes with a memory of it.
                self.waiting_since = None;
                if let Some(mem) = self.have.take() {
                    self.writer.put_back(mem);
                }
                self.writer.configure(engine.layout());
                Ok(true)
            }
            Step::End { at } => {
                (self.waiting_since, self.exhausted) = (None, true);
                self.set_length(Some(at));
                if let Some(mem) = self.have.take() {
                    self.writer.put_back(mem);
                }
                // A position with no frame has no picture to wait for.
                self.still_owed = false;
                if self.rolling {
                    self.start_clock();
                }
                Ok(true)
            }
        }
    }

    /// Whether anything happened since the turn that decided to sleep: checked after the wake is
    /// armed, so nothing sent in between is missed.
    fn pending(&self) -> bool {
        let gone = self.writer.consumer_gone();
        let resting = self.writer.resting();
        !self.commands.is_empty()
            || self.commands.is_abandoned()
            || gone != self.gone_seen
            || resting != self.rest_seen
            || (self.writer.shown() && !gone) != self.shown_seen
            || ((self.wants_memory || resting || gone) && self.writer.has_memory())
            || self.writer.shown_size() != self.size_seen
            || self.sound.as_ref().is_some_and(|s| s.voice.started() || (s.wait == SoundWait::Room && s.voice.room() >= ROOM_FRAMES))
    }

    fn sleep(&mut self, deadline: Option<Ns>, decoder: bool, aside: bool, sound: bool) {
        self.wake.arm();
        if self.pending() {
            self.wake.disarm();
            return;
        }
        // Nothing left to do: whoever waits to hear that hears it now.
        for reply in self.settling.drain(..) {
            let _ = reply.send(());
        }
        let timeout = deadline.map(|d| {
            let left = d.saturating_sub(now_ns());
            rustix::time::Timespec { tv_sec: (left / 1_000_000_000) as i64, tv_nsec: (left % 1_000_000_000) as i64 }
        });
        let pictures = self.engine.as_ref().map_or([None, None], |e| e.fds());
        let sound_fd = if sound { self.sound.as_ref().and_then(|s| s.decoder.fd()) } else { None };
        match self.wake.fd() {
            Some(wake) => {
                // The descriptors waited for, the wake standing in for those that are not.
                let waited = [if decoder { pictures[0] } else { None }, if aside { pictures[1] } else { None }, sound_fd].map(|fd| fd.unwrap_or(wake));
                let ready = PollFlags::IN;
                let _ = poll(&mut [PollFd::new(&wake, ready), PollFd::new(&waited[0], ready), PollFd::new(&waited[1], ready), PollFd::new(&waited[2], ready)], timeout.as_ref());
            }
            // A media thread's wake is an eventfd; without one there is nothing to sleep on.
            None => std::thread::yield_now(),
        }
        self.wake.disarm();
        self.wake.drain();
    }
}
