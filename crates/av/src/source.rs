use crate::audio::mixer::ROOM_FRAMES;
use crate::audio::{RATE, VoiceWriter};
use crate::error::Error;
use crate::exchange::{Layout, MediaClock, MediaNs, Memory, StreamWriter};
use crate::ffmpeg::{FfmpegEngine, FfmpegSound, Input, MAX_POSITION, Pumped};
use crate::gif::GifEngine;
use crate::player::{Command, Event, Events, Info, Media, Options, Shared, State};
use lince_wire::sync::{Receiver, Wake};
use lince_wire::time::{Ns, now_ns, real_ns};
#[cfg(target_os = "linux")]
use rustix::event::{PollFd, PollFlags, poll};
#[cfg(target_os = "linux")]
use std::os::fd::BorrowedFd;
use std::sync::Arc;
use std::sync::atomic::Ordering;

pub const STUCK_NS: Ns = 10_000_000_000;

pub const SOON_NS: Ns = 300_000;

pub const PRIME_FRAMES: usize = RATE as usize / 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SoundWait {
    Nothing,
    Pipe,
    Room,
}

struct Sound {
    decoder: FfmpegSound,
    voice: VoiceWriter,
    jump: bool,
    done: bool,
    wait: SoundWait,
    waiting_since: Option<Ns>,
}

enum SoundTurn {
    Idle,
    Again,
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Frame {
        pts: MediaNs,
        damage: Option<[u32; 4]>,
    },
    Wait,
    Soon,
    End { at: MediaNs },
    Layout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Resize {
    Nothing,
    Jump,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Aside {
    Nothing,
    Wait,
    Soon,
}

pub(crate) trait Engine {
    fn info(&self) -> Info;

    fn layout(&self) -> Layout;

    fn seek(&mut self, at: MediaNs) -> Result<(), Error>;

    fn catch_up(&mut self, pos: MediaNs) -> Result<bool, Error>;

    fn frame(&mut self, mem: &mut [u8], pos: MediaNs, owed: bool) -> Result<Step, Error>;

    #[cfg(target_os = "linux")]
    fn fds(&self) -> [Option<BorrowedFd<'_>>; 2];

    fn sized(&self) -> bool {
        false
    }

    fn resize(&mut self, _shown: Option<[u32; 2]>, _live: bool, _now: Ns) -> Resize {
        Resize::Nothing
    }

    fn aside(&mut self, _now: Ns) -> Aside {
        Aside::Nothing
    }

    fn release(&mut self);
}

pub(crate) struct Ends {
    pub writer: StreamWriter,
    pub commands: Receiver<Command>,
    pub wake: Arc<Wake>,
    pub shared: Arc<Shared>,
    pub events: Events,
}

enum Flow {
    Again,
    Sleep {
        deadline: Option<Ns>,
        decoder: bool,
        aside: bool,
        sound: bool,
    },
    Exit,
}

struct Run {
    engine: Option<Box<dyn Engine>>,
    sound: Option<Sound>,
    writer: StreamWriter,
    commands: Receiver<Command>,
    wake: Arc<Wake>,
    shared: Arc<Shared>,
    events: Events,
    clock: Arc<MediaClock>,
    stand: Option<MediaNs>,
    volume: f32,
    muted: bool,
    playing: bool,
    length: Option<MediaNs>,
    ended: bool,
    exhausted: bool,
    still_owed: bool,
    rolling: bool,
    jump: bool,
    released: bool,
    have: Option<Memory>,
    waiting_since: Option<Ns>,
    soon: Option<Ns>,
    failed: bool,
    size_seen: Option<[u32; 2]>,
    live_seen: bool,
    aside_soon: Option<Ns>,
    shown_seen: bool,
    rest_seen: bool,
    gone_seen: bool,
    wants_memory: bool,
    turns: u64,
    stuck_after: Ns,
    settling: Vec<std::sync::mpsc::Sender<()>>,
}

pub(crate) fn run(media: Media, options: Options, ends: Ends) {
    let Ends {
        writer,
        commands,
        wake,
        shared,
        events,
    } = ends;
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
            Flow::Sleep {
                deadline,
                decoder,
                aside,
                sound,
            } => run.sleep(deadline, decoder, aside, sound),
            Flow::Exit => break,
        }
    }
    (run.engine, run.sound) = (None, None);
    run.set_state(State::Closed);
}

type Opened = (Option<Box<dyn Engine>>, Info, Option<Input>);

fn open_ffmpeg(input: Input, options: &Options) -> Result<Opened, Error> {
    let probe = crate::ffmpeg::probe(&input, std::time::Duration::from_nanos(options.stuck_after))?;
    let sound = (probe.sound && options.sound.is_some()).then(|| input.clone());
    let alone = Info {
        size: [0, 0],
        duration: probe.duration,
        frames: None,
        rate: None,
        sound: probe.sound,
    };
    match FfmpegEngine::open(input, probe, options.max_size, options.stuck_after)? {
        Some(engine) => {
            let info = engine.info();
            Ok((Some(Box::new(engine)), info, sound))
        }
        None if sound.is_some() => Ok((None, alone, sound)),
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

    fn running_state(&self) -> State {
        if self.playing {
            State::Playing
        } else {
            State::Paused
        }
    }

    fn position(&self, now: Ns) -> MediaNs {
        self.stand.unwrap_or_else(|| self.clock.at(now))
    }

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
        self.shared
            .state
            .store(State::Failed as u8, Ordering::Release);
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
            Some(engine) if engine.sized() => {}
            Some(engine) => self.writer.configure(engine.layout()),
            None => (self.exhausted, self.still_owed) = (true, false),
        }
        self.engine = engine;
        if let (Some(input), Some(mixer)) = (sound, options.sound.as_ref()) {
            match mixer.voice(self.clock.clone(), self.wake.clone()) {
                Ok(voice) => {
                    voice.set_gain(self.gain());
                    self.sound = Some(Sound {
                        decoder: FfmpegSound::new(input),
                        voice,
                        jump: true,
                        done: false,
                        wait: SoundWait::Nothing,
                        waiting_since: None,
                    });
                }
                Err(e) => self.emit(Event::SoundFailed(e.to_string())),
            }
        }
        if self.engine.is_none() && self.sound.is_none() {
            return self.fail(Error::Empty);
        }
        self.emit(Event::Ready(info));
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

    fn hold(&self, at: MediaNs) -> MediaNs {
        at.clamp(0, self.length.unwrap_or(MAX_POSITION).min(MAX_POSITION))
    }

    fn ready(&self) -> bool {
        let shown = self.writer.shown() && !self.writer.consumer_gone();
        let picture = !self.still_owed || self.engine.is_none() || (self.sound.is_some() && !shown);
        let sound = self
            .sound
            .as_ref()
            .is_none_or(|s| s.done || s.voice.since_seek() >= PRIME_FRAMES as u64);
        picture && sound
    }

    fn start_clock(&mut self) {
        let wants = self.playing && !self.ended;
        self.rolling = wants && !self.ready();
        if !wants || self.rolling {
            return;
        }
        match self.sound.as_mut() {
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
        self.writer.seek();
        let pictures = self.engine.is_some();
        (
            self.jump,
            self.ended,
            self.exhausted,
            self.still_owed,
            self.waiting_since,
        ) = (true, false, !pictures, pictures, None);
        if let Some(sound) = self.sound.as_mut() {
            sound.voice.set_playing(false);
            sound.voice.seek(to);
            (sound.jump, sound.done, sound.waiting_since) = (true, false, None);
        }
        self.stand_at(to);
        self.start_clock();
        self.set_state(self.running_state());
    }

    fn attach(&mut self, writer: StreamWriter) {
        self.have = None;
        self.writer = writer;
        (self.size_seen, self.live_seen) = (None, false);
        if let Some(engine) = self.engine.as_mut() {
            self.writer.configure(engine.layout());
            engine.release();
            (
                self.released,
                self.exhausted,
                self.still_owed,
                self.waiting_since,
                self.soon,
            ) = (true, false, true, None, None);
        }
    }

    fn drop_sound(&mut self, why: String) {
        self.sound = None;
        if self.engine.is_none() {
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

    fn pump_sound(&mut self, now: Ns) -> SoundTurn {
        let (pos, wanted, patience) = (
            self.position(now),
            self.playing && !self.ended,
            self.stuck_after,
        );
        let Some(sound) = self.sound.as_mut() else {
            return SoundTurn::Idle;
        };
        if sound.voice.take_started() {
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
        self.shared
            .sound
            .store(sound.voice.since_seek(), Ordering::Relaxed);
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
                    self.set_length(Some(self.length.map_or(at, |l| l.max(at))));
                }
                SoundTurn::Idle
            }
            Err(e) => SoundTurn::Failed(e.to_string()),
        }
    }

    fn turn(&mut self) -> Flow {
        while let Some(command) = self.commands.recv() {
            match command {
                Command::Close => return Flow::Exit,
                Command::Settle(reply) => self.settling.push(reply),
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
        (
            self.shown_seen,
            self.rest_seen,
            self.gone_seen,
            self.wants_memory,
        ) = (shown, resting, gone, false);
        self.turns += 1;
        self.shared.turns.store(self.turns, Ordering::Relaxed);
        if self.failed {
            return Flow::Sleep {
                deadline: None,
                decoder: false,
                aside: false,
                sound: false,
            };
        }
        let now = now_ns();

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

        if (resting || gone) && !self.released {
            if let Some(engine) = self.engine.as_mut() {
                engine.release();
            }
            (
                self.released,
                self.exhausted,
                self.still_owed,
                self.waiting_since,
            ) = (true, false, true, None);
            if let Some(mem) = self.have.take() {
                self.writer.put_back(mem);
            }
        }
        if (resting || gone) && self.writer.has_memory() {
            self.writer.surrender();
        }

        let live = shown
            && self.playing
            && !self.ended
            && !self.jump
            && !self.released
            && !self.still_owed;
        let size = self.writer.shown_size();
        if (size, live) != (self.size_seen, self.live_seen) {
            (self.size_seen, self.live_seen) = (size, live);
            if let Some(engine) = self.engine.as_mut()
                && engine.resize(size, live, now) == Resize::Jump
            {
                if !self.jump && !self.released {
                    self.writer.seek();
                }
                (
                    self.jump,
                    self.exhausted,
                    self.still_owed,
                    self.waiting_since,
                    self.soon,
                ) = (true, false, true, None, None);
                if let Some(mem) = self.have.take() {
                    self.writer.put_back(mem);
                }
            }
        }

        let want = shown && !self.exhausted && ((self.playing && !self.ended) || self.still_owed);
        if !want {
            self.soon = None;
        }
        let real = real_ns();
        if want && self.soon.is_none_or(|at| real >= at) {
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

        self.aside_soon = None;
        let aside = match self
            .engine
            .as_mut()
            .map_or(Aside::Nothing, |e| e.aside(now))
        {
            Aside::Nothing => false,
            Aside::Wait => true,
            Aside::Soon => {
                self.aside_soon = Some(real_ns().saturating_add(SOON_NS));
                false
            }
        };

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
        let real = real_ns();
        if let Some(at) = self.soon {
            by(now.saturating_add(at.saturating_sub(real)));
        }
        if let Some(at) = self.aside_soon {
            by(now.saturating_add(at.saturating_sub(real)));
        }
        if let Some(since) = self.sound.as_ref().and_then(|s| s.waiting_since) {
            by(since.saturating_add(self.stuck_after));
        }
        let sound = self
            .sound
            .as_ref()
            .is_some_and(|s| s.wait == SoundWait::Pipe);
        Flow::Sleep {
            deadline,
            decoder: want
                && self.have.is_some()
                && self.waiting_since.is_some()
                && self.soon.is_none(),
            aside,
            sound,
        }
    }

    fn produce(&mut self, now: Ns, pos: MediaNs) -> Result<bool, Error> {
        let Some(engine) = self.engine.as_mut() else {
            return Ok(false);
        };
        if self.jump || self.released {
            if self.released {
                self.writer.seek();
            }
            engine.seek(pos)?;
            (
                self.jump,
                self.released,
                self.still_owed,
                self.waiting_since,
            ) = (false, false, true, None);
            let layout = engine.layout();
            if self.writer.layout() != Some(layout) {
                if let Some(mem) = self.have.take() {
                    self.writer.put_back(mem);
                }
                self.writer.configure(layout);
            }
        } else if engine.catch_up(pos)? {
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
                    self.soon = Some(real_ns().saturating_add(SOON_NS));
                }
                Ok(false)
            }
            Step::Layout => {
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
                self.still_owed = false;
                if self.rolling {
                    self.start_clock();
                }
                Ok(true)
            }
        }
    }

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
            || self.sound.as_ref().is_some_and(|s| {
                s.voice.started() || (s.wait == SoundWait::Room && s.voice.room() >= ROOM_FRAMES)
            })
    }

    fn sleep(&mut self, deadline: Option<Ns>, decoder: bool, aside: bool, sound: bool) {
        self.wake.arm();
        if self.pending() {
            self.wake.disarm();
            return;
        }
        for reply in self.settling.drain(..) {
            let _ = reply.send(());
        }
        #[cfg(target_os = "linux")]
        {
            let timeout = deadline.map(|d| {
                let left = d.saturating_sub(now_ns());
                rustix::time::Timespec {
                    tv_sec: (left / 1_000_000_000) as i64,
                    tv_nsec: (left % 1_000_000_000) as i64,
                }
            });
            let pictures = self.engine.as_ref().map_or([None, None], |e| e.fds());
            let sound_fd = if sound {
                self.sound.as_ref().and_then(|s| s.decoder.fd())
            } else {
                None
            };
            match self.wake.fd() {
                Some(wake) => {
                    let waited = [
                        if decoder { pictures[0] } else { None },
                        if aside { pictures[1] } else { None },
                        sound_fd,
                    ]
                    .map(|fd| fd.unwrap_or(wake));
                    let ready = PollFlags::IN;
                    let _ = poll(
                        &mut [
                            PollFd::new(&wake, ready),
                            PollFd::new(&waited[0], ready),
                            PollFd::new(&waited[1], ready),
                            PollFd::new(&waited[2], ready),
                        ],
                        timeout.as_ref(),
                    );
                }
                None => std::thread::yield_now(),
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (decoder, aside, sound);
            if let Some(at) = deadline {
                std::thread::park_timeout(std::time::Duration::from_nanos(
                    at.saturating_sub(now_ns()),
                ));
            } else {
                std::thread::park();
            }
        }
        self.wake.disarm();
        self.wake.drain();
    }
}
