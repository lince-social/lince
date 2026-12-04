mod process;
use super::*;
use lince_content::{media::MediaSource, reactive::Signal};
use lince_spaces::freedoom::{Game, Player};
use lince_wire::{
    Wake,
    media::{self, Layout, MediaClock, PixelFormat, StreamWriter},
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

enum Input {
    Key(bool, u8),
    Pause(bool),
    Screen(StreamWriter),
}
struct Worker {
    tx: mpsc::Sender<Input>,
    wake: Arc<Wake>,
    closed: Arc<AtomicBool>,
    video: MediaSource,
}
impl Worker {
    fn send(&self, input: Input) {
        if self.tx.send(input).is_ok() {
            self.wake.notify();
        }
    }
}
impl Player for Worker {
    fn key(&self, down: bool, key: u8) {
        self.send(Input::Key(down, key));
    }
    fn pause(&self, paused: bool) {
        self.send(Input::Pause(paused));
    }
    fn video(&self) -> &MediaSource {
        &self.video
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        self.wake.notify();
    }
}
fn start(w: &mut World, status: Signal<Arc<str>>) -> Result<Box<dyn Player>, String> {
    let (tx, rx) = mpsc::channel();
    let wake = Wake::parked();
    let closed = Arc::new(AtomicBool::new(false));
    let attach = tx.clone();
    let notify = wake.clone();
    let video = MediaSource::new([320, 200], move || {
        let (writer, source) = media::stream(Arc::new(MediaClock::new()), notify.clone());
        attach.send(Input::Screen(writer)).ok()?;
        notify.notify();
        Some(source)
    });
    let worker = Worker {
        tx,
        wake: wake.clone(),
        closed: closed.clone(),
        video,
    };
    let poster = w.poster();
    thread::Builder::new()
        .name("freedoom-session".into())
        .spawn(move || {
            let tell = |msg: String| {
                let live = closed.clone();
                poster.post(move |w| {
                    if !live.load(Ordering::Acquire) {
                        w.set(status, msg.into());
                    }
                });
            };
            let game = match process::Game::start(wake.clone()) {
                Ok(p) => p,
                Err(e) => {
                    tell(e);
                    return;
                }
            };
            let mut screen: Option<StreamWriter> = None;
            let mut paused = false;
            tell("Playing".into());
            loop {
                wake.arm();
                if closed.load(Ordering::Acquire) {
                    return;
                }
                while let Ok(input) = rx.try_recv() {
                    match input {
                        Input::Key(down, k) => game.send([u8::from(down), k]),
                        Input::Pause(p) => paused = p,
                        Input::Screen(mut w) => {
                            if let Some(l) = Layout::new(320, 200, PixelFormat::Rgba8) {
                                w.configure(l);
                            }
                            screen = Some(w);
                        }
                    }
                }
                if let Some(end) = game.finished() {
                    tell(end.into());
                    return;
                }
                if screen.as_ref().is_some_and(StreamWriter::consumer_gone) {
                    screen = None;
                }
                let visible = screen.as_ref().is_some_and(StreamWriter::shown);
                game.suspend(paused || !visible);
                if let Some(w) = screen.as_mut() {
                    if !visible {
                        w.surrender();
                    } else if w.has_memory()
                        && let Some(pixels) = game.frame()
                        && let Some(mut mem) = w.take()
                    {
                        mem.bytes_mut()[..pixels.len()].copy_from_slice(&pixels);
                        w.publish(mem, w.clock().at(lince_wire::now_ns()), None);
                    }
                }
                thread::park();
                wake.disarm();
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(Box::new(worker))
}
pub(super) fn declare(w: &mut World, item: ItemId, title: &str) {
    let kept = w.kept_scope(item);
    let state = w.within(kept, |w| {
        Game::new(
            w,
            start,
            &[
                (
                    "Freedoom Phase 1",
                    include_str!("../../../freedoom/vendor/CREDITS.txt"),
                    include_str!("../../../freedoom/vendor/COPYING.txt"),
                ),
                (
                    "Doomgeneric",
                    include_str!("../../../freedoom/vendor/engine/UPSTREAM.txt"),
                    include_str!("../../../freedoom/vendor/engine/LICENSE.txt"),
                ),
            ],
        )
    });
    w.add_item(item, title, state.builder());
}
