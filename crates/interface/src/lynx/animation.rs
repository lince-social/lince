use super::Animal;
use lince_components::lynx::Painter;
use lince_content::media::MediaSource;
use lince_wire::{
    Wake,
    media::{self, Layout, MediaClock, PixelFormat, StreamWriter},
};
use std::{
    sync::{Arc, atomic::Ordering, mpsc},
    thread,
    time::{Duration, Instant},
};

const EDGE: u32 = 512;

pub(super) struct Studio {
    tx: mpsc::Sender<Option<(StreamWriter, Arc<Animal>, bool)>>,
    pub wake: Arc<Wake>,
}

impl Drop for Studio {
    fn drop(&mut self) {
        let _ = self.tx.send(None);
        self.wake.notify();
    }
}

impl Studio {
    pub fn start() -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let wake = Wake::parked();
        let thread_wake = wake.clone();
        thread::Builder::new()
            .name("lynx".into())
            .spawn(move || paint(rx, thread_wake))?;
        Ok(Self { tx, wake })
    }

    pub fn video(&self, animal: Arc<Animal>, window: bool) -> MediaSource {
        let tx = self.tx.clone();
        let wake = self.wake.clone();
        MediaSource::new([EDGE; 2], move || {
            let (mut writer, source) = media::stream(Arc::new(MediaClock::new()), wake.clone());
            writer.configure(Layout::new(EDGE, EDGE, PixelFormat::Rgba8)?);
            writer.clock().play(lince_wire::now_ns(), 0);
            tx.send(Some((writer, animal.clone(), window))).ok()?;
            wake.notify();
            Some(source)
        })
        .transparent()
    }
}

struct Screen {
    writer: StreamWriter,
    animal: Arc<Animal>,
    edge: u32,
    presented: Option<u64>,
    due: Option<Instant>,
    window: bool,
    backdrop: Option<super::window::Window>,
}

impl Screen {
    fn update(&mut self, painter: &mut Painter) -> Option<Instant> {
        if !self.writer.shown() {
            if self.writer.resting() && self.writer.has_memory() {
                self.writer.surrender();
            }
            if self.presented.take().is_some() {
                self.animal.state.lock().unwrap().last = None;
            }
            return None;
        }
        let edge = match self
            .writer
            .shown_size()
            .map(|[x, y]| x.min(y))
            .unwrap_or(EDGE)
        {
            1..=144 => 144,
            145..=288 => 288,
            _ => EDGE,
        };
        if edge != self.edge {
            self.writer
                .configure(Layout::new(edge, edge, PixelFormat::Rgba8)?);
            self.edge = edge;
            self.presented = None;
        }
        let now = Instant::now();
        let revision = self.animal.revision.load(Ordering::Acquire);
        if self.presented == Some(revision) && self.due.is_none_or(|t| t > now) {
            return self.due;
        }
        let mut memory = self.writer.take()?;
        let mut state = self.animal.state.lock().unwrap();
        state.tick(now);
        state.last = Some(now);
        let frame = state.lynx.view();
        painter.palette = state.palette;
        self.due = state.lynx.wake_after().map(|delay| {
            let fps = if edge < EDGE { 30 } else { 60 };
            now + delay.max(Duration::from_nanos(1_000_000_000 / fps))
        });
        if let Some((start, ms)) = state.fade {
            let fraction = (now.saturating_duration_since(start).as_secs_f32() * 1000. / ms as f32)
                .clamp(0., 1.);
            if fraction >= 1. {
                if let Some(coat) = &mut state.coat {
                    coat.previous = None
                }
                state.fade = None;
            } else if let Some(coat) = &mut state.coat
                && let Some((_, mix)) = &mut coat.previous
            {
                *mix = (fraction * fraction * (3. - 2. * fraction) * 255.).round() as u8;
                let next = now + Duration::from_millis(if ms >= 3000 { 125 } else { 63 });
                self.due = Some(self.due.map_or(next, |time| time.min(next)));
            }
        }
        painter.coat = state.coat.clone();
        self.presented = Some(revision);
        drop(state);
        painter.draw(frame, edge as usize, memory.bytes_mut());
        if self.window {
            super::window::composite(
                &mut self.backdrop,
                painter.palette,
                edge as usize,
                memory.bytes_mut(),
            );
        }
        self.writer
            .publish(memory, self.writer.clock().at(lince_wire::now_ns()), None);
        self.due
    }
}

fn paint(rx: mpsc::Receiver<Option<(StreamWriter, Arc<Animal>, bool)>>, wake: Arc<Wake>) {
    let mut painter = Painter::default();
    let mut views = Vec::new();
    loop {
        wake.arm();
        for job in rx.try_iter() {
            let Some((writer, animal, window)) = job else {
                return;
            };
            views.push(Screen {
                writer,
                animal,
                edge: EDGE,
                presented: None,
                due: None,
                window,
                backdrop: None,
            });
        }
        views.retain(|v| !v.writer.consumer_gone());
        let due = views
            .iter_mut()
            .filter_map(|v| v.update(&mut painter))
            .min();
        match due {
            Some(t) => thread::park_timeout(t.saturating_duration_since(Instant::now())),
            None => thread::park(),
        }
        wake.disarm();
    }
}
