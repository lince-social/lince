//! A source being played: what its component holds (`05l` §2: the Video Castle's controls — open,
//! pause and resume, seek to a position; mute comes with the sound).
//!
//! [`Player::open`] returns at once with the handle and the stream's consumer end, which goes to
//! the Stage for the image slot that shows it. Everything else happens on the source's own
//! media thread: opening and probing, decoding, the end. What the component needs to show arrives as
//! [`Event`]s through a callback the Program gives (it must not block: the Program posts them
//! to Content); the position is read whenever the component wants it, never pushed per frame.

use crate::audio::Mixer;
use crate::error::Error;
use crate::exchange::{MediaClock, MediaNs, StreamSource, StreamWriter, stream};
use crate::source;
use lince_wire::sync::{Sender, Wake, mailbox};
use lince_wire::time::{Ns, now_ns};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU8, AtomicU64, Ordering};
use std::thread::JoinHandle;

/// What to play.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Media {
    /// A GIF file, decoded in this process.
    Gif(PathBuf),
    /// Any other file, through the external FFmpeg.
    File(PathBuf),
    /// An address the external FFmpeg opens.
    Url(Box<str>),
}

/// How a source starts.
#[derive(Clone, Debug)]
pub struct Options {
    /// Where it starts on its own timeline.
    pub position: MediaNs,
    pub paused: bool,
    /// The largest frame decoded; the product's limits apply besides.
    pub max_size: [u32; 2],
    /// A decoder asked for a frame, or asked what a file is, has given nothing for this long:
    /// the source fails.
    pub stuck_after: Ns,
    /// Where its sound goes (`Audio::mixer`). With one, a source that has sound plays it, and
    /// its clock is the sound's: the pictures follow what is heard. Without, it plays silent.
    pub sound: Option<Mixer>,
    /// The sound's gain, 0–1.
    pub volume: f32,
    /// Muted, the sound is decoded and the clock runs by it, unheard.
    pub muted: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            position: 0,
            paused: false,
            max_size: crate::ffmpeg::MAX_SIZE,
            stuck_after: source::STUCK_NS,
            sound: None,
            volume: 1.0,
            muted: false,
        }
    }
}

/// What a source is, known once it has been opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    /// The size of its frames; `[0, 0]`: it has no picture (sound alone).
    pub size: [u32; 2],
    pub duration: Option<MediaNs>,
    /// How many frames it has, where that is known (a GIF).
    pub frames: Option<u32>,
    /// Frames per second as a fraction, where the rate is fixed.
    pub rate: Option<[u32; 2]>,
    pub sound: bool,
}

/// Where a source stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum State {
    Opening = 0,
    Playing = 1,
    Paused = 2,
    /// It reached its end; a seek plays it again.
    Ended = 3,
    /// It stopped with an error ([`Event::Failed`] says which); it shows its last picture.
    Failed = 4,
    Closed = 5,
}

impl State {
    fn from_u8(v: u8) -> State {
        [
            State::Opening,
            State::Playing,
            State::Paused,
            State::Ended,
            State::Failed,
            State::Closed,
        ]
        .get(v as usize)
        .copied()
        .unwrap_or(State::Closed)
    }
}

/// What a source tells its component. Sent from the media thread, on changes only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// It was opened: what it is.
    Ready(Info),
    State(State),
    Failed(Error),
    /// Its sound could not be played, or stopped: the text for the user. The source goes on
    /// without sound, on its own clock.
    SoundFailed(String),
}

/// Where a source's events go. Called on its media thread: it must not block.
pub type Events = Box<dyn FnMut(Event) + Send>;

#[derive(Debug)]
pub(crate) enum Command {
    Play,
    Pause,
    Seek(MediaNs),
    Volume(f32),
    Mute(bool),
    /// Another consumer shows the pictures from now on.
    Attach(StreamWriter),
    /// Answered when the media thread next has nothing left to do.
    Settle(std::sync::mpsc::Sender<()>),
    Close,
}

pub(crate) struct Shared {
    pub clock: Arc<MediaClock>,
    pub state: AtomicU8,
    /// The end of the media on its timeline; negative while unknown.
    pub duration: AtomicI64,
    /// Turns the media thread's loop has taken.
    pub turns: AtomicU64,
    /// Frames of sound written to the voice since the last seek.
    pub sound: AtomicU64,
}

/// A source being played. Dropping it closes the source: its thread ends, its decoder with it.
pub struct Player {
    commands: Sender<Command>,
    shared: Arc<Shared>,
    /// The media thread's wake.
    wake: Arc<Wake>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for Player {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Player")
            .field("state", &self.state())
            .field("position", &self.position())
            .finish_non_exhaustive()
    }
}

impl Player {
    /// Starts playing `media`. Returns at once: the source is opened on its own thread, and
    /// [`Event::Ready`] or [`Event::Failed`] follows. The second value is the stream's consumer
    /// end, for the Stage.
    pub fn open(
        media: Media,
        options: Options,
        events: Events,
    ) -> std::io::Result<(Player, StreamSource)> {
        let wake = Wake::eventfd()?;
        let clock = Arc::new(MediaClock::new());
        let (writer, consumer) = stream(clock.clone(), wake.clone());
        let (commands, commands_rx) = mailbox::<Command>(16, Some(wake.clone()));
        let shared = Arc::new(Shared {
            clock,
            state: AtomicU8::new(State::Opening as u8),
            duration: AtomicI64::new(-1),
            turns: AtomicU64::new(0),
            sound: AtomicU64::new(0),
        });
        let name = match media {
            Media::Gif(_) => "av-gif",
            Media::File(_) | Media::Url(_) => "av-video",
        };
        let wake_kept = wake.clone();
        let ends = source::Ends {
            writer,
            commands: commands_rx,
            wake,
            shared: shared.clone(),
            events,
        };
        let clock = lince_wire::time::test_clock::current();
        let thread = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                lince_wire::time::test_clock::install(clock);
                source::run(media, options, ends);
            })?;
        Ok((
            Player {
                commands,
                shared,
                wake: wake_kept,
                thread: Some(thread),
            },
            consumer,
        ))
    }

    /// A new consumer end for the pictures: what shows the source from now on (the one before
    /// shows nothing more). For a component whose picture is built again — an item released and
    /// shown again — while the source plays on: the sound never stops for it.
    pub fn stream(&mut self) -> StreamSource {
        let (writer, consumer) = stream(self.shared.clock.clone(), self.wake.clone());
        self.commands.send(Command::Attach(writer));
        consumer
    }

    /// The sound's gain, 0–1.
    pub fn set_volume(&mut self, volume: f32) {
        self.commands.send(Command::Volume(volume));
    }

    /// Muted, the sound is unheard and everything else goes on.
    pub fn set_muted(&mut self, muted: bool) {
        self.commands.send(Command::Mute(muted));
    }

    /// Runs on from where it stands. At its end it stays there until a seek.
    pub fn play(&mut self) {
        self.commands.send(Command::Play);
    }

    pub fn pause(&mut self) {
        self.commands.send(Command::Pause);
    }

    /// Jumps to `to` on the source's timeline (held to its length).
    pub fn seek(&mut self, to: MediaNs) {
        self.commands.send(Command::Seek(to));
    }

    /// Where the source is now, from 0 to its length.
    pub fn position(&self) -> MediaNs {
        let at = self.shared.clock.at(now_ns()).max(0);
        match self.duration() {
            Some(d) => at.min(d),
            None => at,
        }
    }

    /// The source's length, once known.
    pub fn duration(&self) -> Option<MediaNs> {
        let d = self.shared.duration.load(Ordering::Relaxed);
        (d >= 0).then_some(d)
    }

    pub fn state(&self) -> State {
        State::from_u8(self.shared.state.load(Ordering::Acquire))
    }

    /// The source's clock: what its frames are latched by.
    pub fn clock(&self) -> &Arc<MediaClock> {
        &self.shared.clock
    }

    /// Turns the media thread's loop has taken: a source at rest takes none. For tests and
    /// measurements.
    #[doc(hidden)]
    pub fn turns(&self) -> u64 {
        self.shared.turns.load(Ordering::Relaxed)
    }

    /// Frames of sound decoded into the mixer's voice since the last seek. For tests and
    /// measurements.
    #[doc(hidden)]
    pub fn sound_written(&self) -> u64 {
        self.shared.sound.load(Ordering::Relaxed)
    }

    /// Waits until the media thread has done everything that what happened before this call
    /// asks of it and sleeps (a frame decoded into every memory at home, a command carried
    /// out); `false` after `timeout`. A decoder in another process may still be working. For
    /// tests and measurements: nothing in the product waits on a media thread.
    #[doc(hidden)]
    pub fn settle(&mut self, timeout: std::time::Duration) -> bool {
        let (tx, rx) = std::sync::mpsc::channel();
        self.commands.send(Command::Settle(tx));
        rx.recv_timeout(timeout).is_ok()
    }

    /// Closes the source and waits until its thread has ended (tests, shutdown). Dropping the
    /// handle closes it without waiting.
    pub fn join(mut self) {
        self.commands.send(Command::Close);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        if self.thread.is_some() {
            self.commands.send(Command::Close);
        }
    }
}
