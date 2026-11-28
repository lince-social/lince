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
//!   sleep           poll: the wake (a command, memory back, shown, hidden or at rest), the
//!                   decoder's pipe while its data is awaited, and one deadline at most (the
//!                   end, or a decoder that answers nothing)
//! ```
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

use crate::error::Error;
use crate::exchange::{Layout, MediaClock, MediaNs, Memory, StreamWriter};
use crate::ffmpeg::{FfmpegEngine, Input, MAX_POSITION};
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

    /// Readable when [`Engine::frame`] can go on after [`Step::Wait`].
    fn fd(&self) -> Option<BorrowedFd<'_>>;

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
    Sleep { deadline: Option<Ns>, decoder: bool },
    Exit,
}

struct Run {
    engine: Option<Box<dyn Engine>>,
    writer: StreamWriter,
    commands: Receiver<Command>,
    wake: Arc<Wake>,
    shared: Arc<Shared>,
    events: Events,
    clock: Arc<MediaClock>,
    /// What the user asked for: playing, or standing still.
    playing: bool,
    /// The media's length on its own timeline, once known.
    length: Option<MediaNs>,
    /// The clock reached the length, stopped there, and the tool was told.
    ended: bool,
    /// The decoder gave its last frame (since the last seek).
    exhausted: bool,
    /// No frame of the position the source stands at has been published yet.
    still_owed: bool,
    /// The clock starts when the next frame is published.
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
        writer,
        commands,
        wake,
        shared,
        events,
        clock,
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
        shown_seen: false,
        rest_seen: false,
        gone_seen: false,
        wants_memory: false,
        turns: 0,
        stuck_after: options.stuck_after,
        settling: Vec::new(),
    };
    run.open(media, options);
    loop {
        match run.turn() {
            Flow::Again => {}
            Flow::Sleep { deadline, decoder } => run.sleep(deadline, decoder),
            Flow::Exit => break,
        }
    }
    run.engine = None;
    run.set_state(State::Closed);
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

    fn fail(&mut self, error: Error) {
        self.failed = true;
        self.engine = None;
        if let Some(mem) = self.have.take() {
            self.writer.put_back(mem);
        }
        let pos = self.clock.at(now_ns());
        self.clock.pause(pos);
        self.shared.state.store(State::Failed as u8, Ordering::Release);
        self.emit(Event::Failed(error));
    }

    fn open(&mut self, media: Media, options: Options) {
        let patience = std::time::Duration::from_nanos(options.stuck_after);
        let engine: Result<Box<dyn Engine>, Error> = match media {
            Media::Gif(path) => GifEngine::open(&path).map(|e| Box::new(e) as Box<dyn Engine>),
            Media::File(path) => FfmpegEngine::open(Input::File(path), options.max_size, patience).map(|e| Box::new(e) as Box<dyn Engine>),
            Media::Url(url) => FfmpegEngine::open(Input::Url(url), options.max_size, patience).map(|e| Box::new(e) as Box<dyn Engine>),
        };
        let engine = match engine {
            Ok(engine) => engine,
            Err(e) => return self.fail(e),
        };
        let info = engine.info();
        self.set_length(info.duration);
        self.writer.configure(engine.layout());
        self.engine = Some(engine);
        self.emit(Event::Ready(info));
        // It stands at its start position until its first frame is out.
        let at = self.hold(options.position);
        self.clock.pause(at);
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

    /// The source should run from where it stands: now when the frame of that position is out,
    /// else as soon as it is published.
    fn start_clock(&mut self) {
        self.rolling = self.playing && !self.ended && self.still_owed;
        if !self.playing || self.ended || self.still_owed {
            return;
        }
        let now = now_ns();
        self.clock.play(now, self.clock.at(now));
        self.writer.kick();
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
        let pos = self.clock.at(now_ns());
        self.clock.pause(pos);
        if !self.ended {
            self.set_state(State::Paused);
        }
    }

    fn seek(&mut self, to: MediaNs) {
        let to = self.hold(to);
        // What is queued is of the old position; the decoder moves when a frame is next wanted.
        self.writer.seek();
        (self.jump, self.ended, self.exhausted, self.still_owed, self.waiting_since) = (true, false, false, true, None);
        self.clock.pause(to);
        self.start_clock();
        self.set_state(self.running_state());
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
            return Flow::Sleep { deadline: None, decoder: false };
        }
        let now = now_ns();

        // 2. The end: the clock stops at the media's length. A decoder that has not given its
        // last frame yet (the stream was hidden) owes the picture of the end.
        if let Some(length) = self.length
            && self.playing
            && !self.ended
            && self.clock.at(now) >= length
        {
            self.clock.pause(length);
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

        // 4. A frame, while frames are wanted and a memory is at home.
        let want = shown && !self.exhausted && ((self.playing && !self.ended) || self.still_owed);
        if !want {
            self.soon = None;
        }
        if want && self.soon.is_none_or(|at| now >= at) {
            self.soon = None;
            match self.produce(now, self.clock.at(now)) {
                Ok(true) => return Flow::Again,
                Ok(false) => {}
                Err(e) => {
                    self.fail(e);
                    return Flow::Again;
                }
            }
        }

        // 5. Sleep until something changes, or one deadline.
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
        Flow::Sleep { deadline, decoder: want && self.have.is_some() && self.waiting_since.is_some() && self.soon.is_none() }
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
    }

    fn sleep(&mut self, deadline: Option<Ns>, decoder: bool) {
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
        let decoder_fd = if decoder { self.engine.as_ref().and_then(|e| e.fd()) } else { None };
        match (self.wake.fd(), decoder_fd) {
            (Some(wake), Some(decoder)) => {
                let _ = poll(&mut [PollFd::new(&wake, PollFlags::IN), PollFd::new(&decoder, PollFlags::IN)], timeout.as_ref());
            }
            (Some(wake), None) => {
                let _ = poll(&mut [PollFd::new(&wake, PollFlags::IN)], timeout.as_ref());
            }
            // A media thread's wake is an eventfd; without one there is nothing to sleep on.
            (None, _) => std::thread::yield_now(),
        }
        self.wake.disarm();
        self.wake.drain();
    }
}
