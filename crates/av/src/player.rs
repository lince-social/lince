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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Media {
    Gif(PathBuf),
    File(PathBuf),
    Url(Box<str>),
}

#[derive(Clone, Debug)]
pub struct Options {
    pub position: MediaNs,
    pub paused: bool,
    pub max_size: [u32; 2],
    pub stuck_after: Ns,
    pub sound: Option<Mixer>,
    pub volume: f32,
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub size: [u32; 2],
    pub duration: Option<MediaNs>,
    pub frames: Option<u32>,
    pub rate: Option<[u32; 2]>,
    pub sound: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum State {
    Opening = 0,
    Playing = 1,
    Paused = 2,
    Ended = 3,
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Ready(Info),
    State(State),
    Failed(Error),
    SoundFailed(String),
}

pub type Events = Box<dyn FnMut(Event) + Send>;

#[derive(Debug)]
pub(crate) enum Command {
    Play,
    Pause,
    Seek(MediaNs),
    Volume(f32),
    Mute(bool),
    Attach(StreamWriter),
    Settle(std::sync::mpsc::Sender<()>),
    Close,
}

pub(crate) struct Shared {
    pub clock: Arc<MediaClock>,
    pub state: AtomicU8,
    pub duration: AtomicI64,
    pub turns: AtomicU64,
    pub sound: AtomicU64,
}

pub struct Player {
    commands: Sender<Command>,
    shared: Arc<Shared>,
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

    pub fn stream(&mut self) -> StreamSource {
        let (writer, consumer) = stream(self.shared.clock.clone(), self.wake.clone());
        self.commands.send(Command::Attach(writer));
        consumer
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.commands.send(Command::Volume(volume));
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.commands.send(Command::Mute(muted));
    }

    pub fn play(&mut self) {
        self.commands.send(Command::Play);
    }

    pub fn pause(&mut self) {
        self.commands.send(Command::Pause);
    }

    pub fn seek(&mut self, to: MediaNs) {
        self.commands.send(Command::Seek(to));
    }

    pub fn position(&self) -> MediaNs {
        let at = self.shared.clock.at(now_ns()).max(0);
        match self.duration() {
            Some(d) => at.min(d),
            None => at,
        }
    }

    pub fn duration(&self) -> Option<MediaNs> {
        let d = self.shared.duration.load(Ordering::Relaxed);
        (d >= 0).then_some(d)
    }

    pub fn state(&self) -> State {
        State::from_u8(self.shared.state.load(Ordering::Acquire))
    }

    pub fn clock(&self) -> &Arc<MediaClock> {
        &self.shared.clock
    }

    #[doc(hidden)]
    pub fn turns(&self) -> u64 {
        self.shared.turns.load(Ordering::Relaxed)
    }

    #[doc(hidden)]
    pub fn sound_written(&self) -> u64 {
        self.shared.sound.load(Ordering::Relaxed)
    }

    #[doc(hidden)]
    pub fn settle(&mut self, timeout: std::time::Duration) -> bool {
        let (tx, rx) = std::sync::mpsc::channel();
        self.commands.send(Command::Settle(tx));
        rx.recv_timeout(timeout).is_ok()
    }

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
