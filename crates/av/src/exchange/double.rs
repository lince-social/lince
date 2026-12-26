use super::{Layout, MEMORIES, MediaNs, Memory, StreamSource, fits, next_shown_size};
use lince_wire::sync::Wake;
use lince_wire::time::Ns;
#[cfg(target_os = "linux")]
use rustix::event::{PollFd, PollFlags, poll};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    pub t_present: Ns,
    pub pts: MediaNs,
    pub damage: [u32; 4],
}

pub struct Screen {
    pub source: StreamSource,
    wake: Arc<Wake>,
    picture: Vec<u8>,
    layout: Option<Layout>,
    newest: Option<Layout>,
    sent: Option<[u32; 2]>,
    granted: usize,
    in_flight: Option<Memory>,
    pub shown: Vec<Shown>,
    pub copied: u64,
    pub released: usize,
    pub grants: usize,
    alive: usize,
    showing: bool,
}

impl std::fmt::Debug for Screen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Screen")
            .field("layout", &self.layout)
            .field("shown", &self.shown.len())
            .field("copied", &self.copied)
            .finish_non_exhaustive()
    }
}

impl Screen {
    pub fn new(mut source: StreamSource) -> std::io::Result<Screen> {
        let wake = Wake::eventfd()?;
        source.bind(wake.clone());
        Ok(Screen {
            source,
            wake,
            picture: Vec::new(),
            layout: None,
            newest: None,
            sent: None,
            granted: 0,
            in_flight: None,
            shown: Vec::new(),
            copied: 0,
            released: 0,
            grants: 0,
            alive: 0,
            showing: false,
        })
    }

    pub fn show(&mut self, shown: bool, drawn: Option<[u32; 2]>) {
        self.showing = shown;
        self.sent = next_shown_size(self.sent, drawn);
        self.source.set_shown(shown, self.sent);
    }

    pub fn sent(&self) -> Option<[u32; 2]> {
        self.sent
    }

    pub fn rest(&mut self) {
        let mut back: Vec<usize> = Vec::new();
        self.showing = false;
        self.source.rest(&mut |m| back.push(m.len()));
        if let Some(mem) = self.in_flight.take() {
            back.push(mem.len());
        }
        self.release(&back);
    }

    fn release(&mut self, lens: &[usize]) {
        for &len in lens {
            self.released += 1;
            if len == self.granted {
                self.alive = self.alive.saturating_sub(1);
            }
        }
    }

    pub fn frame(&mut self, t_present: Ns) -> Option<MediaNs> {
        let mut back: Vec<usize> = Vec::new();
        if let Some(mem) = self.in_flight.take()
            && let Err(mem) = self.source.give_back(mem)
        {
            back.push(mem.len());
        }
        let layout = self.source.poll(&mut |m| back.push(m.len()));
        self.release(&back);
        back.clear();
        if let Some(layout) = layout {
            self.newest = Some(layout);
            if !fits(self.granted, layout.bytes()) {
                (self.granted, self.alive) = (layout.bytes(), 0);
            }
        }
        if self.showing && self.newest.is_some() {
            while self.alive < MEMORIES {
                self.source.grant(Box::new(vec![0u8; self.granted]));
                (self.grants, self.alive) = (self.grants + 1, self.alive + 1);
            }
        }
        let latched = self.source.latch(t_present, &mut |m| back.push(m.len()));
        self.release(&back);
        let mut frame = latched?;
        let layout = frame.layout;
        if self.layout != Some(layout) {
            self.layout = Some(layout);
            self.picture.clear();
            self.picture.resize(layout.bytes(), 0);
        }
        let [x, y, w, h] = layout.clip(frame.damage).unwrap_or([0; 4]);
        let (row, bpt) = (layout.row_bytes(), layout.format().bytes_per_texel());
        let bytes = frame.mem.bytes_mut();
        for line in y as usize..(y + h) as usize {
            let at = line * row + x as usize * bpt;
            let n = w as usize * bpt;
            self.picture[at..at + n].copy_from_slice(&bytes[at..at + n]);
        }
        self.copied += u64::from(w) * u64::from(h) * bpt as u64;
        self.shown.push(Shown {
            t_present,
            pts: frame.pts,
            damage: frame.damage,
        });
        self.in_flight = Some(frame.mem);
        Some(frame.pts)
    }

    pub fn next_due(&mut self) -> Option<Ns> {
        let mut back: Vec<usize> = Vec::new();
        let due = self.source.next_due(&mut |m| back.push(m.len()));
        self.release(&back);
        due
    }

    pub fn wait(&self, timeout: Duration) -> bool {
        self.wake.arm();
        if self.source.has_mail() {
            self.wake.disarm();
            return true;
        }
        #[cfg(not(target_os = "linux"))]
        std::thread::park_timeout(timeout);
        #[cfg(target_os = "linux")]
        if let Some(fd) = self.wake.fd() {
            let mut fds = [PollFd::new(&fd, PollFlags::IN)];
            let t = rustix::time::Timespec {
                tv_sec: timeout.as_secs() as i64,
                tv_nsec: i64::from(timeout.subsec_nanos()),
            };
            let _ = poll(&mut fds, Some(&t));
        }
        self.wake.disarm();
        self.wake.drain();
        self.source.has_mail()
    }

    pub fn layout(&self) -> Option<Layout> {
        self.layout
    }

    pub fn picture(&self) -> &[u8] {
        &self.picture
    }

    pub fn texel(&self, x: u32, y: u32) -> [u8; 4] {
        let Some(layout) = self.layout else {
            return [0; 4];
        };
        let at = y as usize * layout.row_bytes() + x as usize * 4;
        self.picture
            .get(at..at + 4)
            .map_or([0; 4], |t| [t[0], t[1], t[2], t[3]])
    }
}
