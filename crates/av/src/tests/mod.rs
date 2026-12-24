mod gif_player;
mod video_player;

use crate::exchange::double::Screen;
use crate::exchange::{MediaNs, Stats};
use crate::player::{Event, Info, Media, Options, Player, State};
use lince_wire::time::Ns;
use lince_wire::time::test_clock::{self, VirtualClock};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(crate) const MS: MediaNs = 1_000_000;

pub(crate) struct Scratch(PathBuf);

impl Scratch {
    pub fn new(name: &str) -> Scratch {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let index = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("lince-av-{name}-{}-{index}", std::process::id()));
            match std::fs::create_dir(&dir) {
                Ok(()) => return Scratch(dir),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("creating {}: {error}", dir.display()),
            }
        }
    }

    pub fn path(&self, file: &str) -> PathBuf {
        self.0.join(file)
    }

    pub fn write(&self, file: &str, bytes: &[u8]) -> PathBuf {
        let path = self.path(file);
        std::fs::write(&path, bytes).expect("a test file");
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn overlapping_video_fixtures_never_share_or_remove_each_others_files() {
    let first = Scratch::new("video-size");
    let path = first.write("size.mkv", b"one");
    {
        let second = Scratch::new("video-size");
        assert_ne!(path, second.write("size.mkv", b"two"));
    }
    assert_eq!(std::fs::read(path).unwrap(), b"one");
}

pub(crate) struct Rig {
    pub player: Player,
    pub screen: Screen,
    pub clock: Arc<VirtualClock>,
    events: Arc<Mutex<Vec<Event>>>,
}

impl Rig {
    pub fn open(media: Media, options: Options) -> Rig {
        let clock = VirtualClock::new();
        test_clock::install(Some(clock.clone()));
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let (player, source) = Player::open(
            media,
            options,
            Box::new(move |e| sink.lock().expect("the events").push(e)),
        )
        .expect("a media thread");
        Rig {
            player,
            screen: Screen::new(source).expect("a screen"),
            clock,
            events,
        }
    }

    pub fn now(&self) -> Ns {
        self.clock.now()
    }

    pub fn events(&self) -> Vec<Event> {
        self.events.lock().expect("the events").clone()
    }

    pub fn stats(&self) -> Stats {
        self.screen.source.stats()
    }

    pub fn settle(&mut self) {
        assert!(
            self.player.settle(Duration::from_secs(60)),
            "the media thread settles"
        );
    }

    pub fn frame(&mut self) -> Option<MediaNs> {
        let pts = self.screen.frame(self.clock.now());
        self.settle();
        pts
    }

    pub fn next(&mut self) -> Option<MediaNs> {
        (0..4).find_map(|_| self.frame())
    }

    pub fn step(&mut self, ms: i64) -> Option<MediaNs> {
        self.clock.advance((ms * MS) as u64);
        self.frame()
    }

    pub fn until(&mut self, what: &str, mut done: impl FnMut(&mut Rig) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    pub fn ready(&mut self) -> Info {
        let mut info = None;
        self.until("the source to open", |rig| {
            info = rig.events().into_iter().find_map(|e| match e {
                Event::Ready(info) => Some(info),
                Event::Failed(e) => panic!("the source failed: {e}"),
                _ => None,
            });
            info.is_some()
        });
        self.settle();
        info.expect("the source's description")
    }

    pub fn failed(&mut self) -> crate::Error {
        let mut error = None;
        self.until("the source to fail", |rig| {
            error = rig.events().into_iter().find_map(|e| match e {
                Event::Failed(e) => Some(e),
                _ => None,
            });
            error.is_some()
        });
        assert_eq!(self.player.state(), State::Failed);
        error.expect("the error")
    }
}
