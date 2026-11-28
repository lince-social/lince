//! A consumer that plays the Stage for one stream, with plain memory: tests and measurements of
//! producers run against it with no Stage and no GPU.
//!
//! It does what the Stage's side does, in the same order: it sees a new layout and grants
//! [`MEMORIES`] memories, latches at a presentation time, copies the frame's damaged rectangle
//! (and nothing else) into its picture, and gives the memory back when the next frame begins, as
//! a frame in flight does when it completes.

use super::{Layout, MEMORIES, MediaNs, Memory, StreamSource, fits};
use lince_wire::sync::Wake;
use lince_wire::time::Ns;
use rustix::event::{PollFd, PollFlags, poll};
use std::sync::Arc;
use std::time::Duration;

/// One frame the screen showed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    pub t_present: Ns,
    pub pts: MediaNs,
    pub damage: [u32; 4],
}

/// The Stage's side of one stream, in plain memory.
pub struct Screen {
    pub source: StreamSource,
    wake: Arc<Wake>,
    picture: Vec<u8>,
    layout: Option<Layout>,
    /// Bytes of each memory granted last.
    granted: usize,
    /// The memory the last frame read: it goes back when the next frame begins.
    in_flight: Option<Memory>,
    /// Every frame shown, oldest first.
    pub shown: Vec<Shown>,
    /// Bytes copied into the picture so far.
    pub copied: u64,
    /// Memories that stopped serving the stream and were released.
    pub released: usize,
    /// Memories granted so far.
    pub grants: usize,
}

impl std::fmt::Debug for Screen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Screen").field("layout", &self.layout).field("shown", &self.shown.len()).field("copied", &self.copied).finish_non_exhaustive()
    }
}

impl Screen {
    /// A screen showing `source`, awake to it from now on.
    pub fn new(mut source: StreamSource) -> std::io::Result<Screen> {
        let wake = Wake::eventfd()?;
        source.bind(wake.clone());
        Ok(Screen { source, wake, picture: Vec::new(), layout: None, granted: 0, in_flight: None, shown: Vec::new(), copied: 0, released: 0, grants: 0 })
    }

    /// One frame presented at `t_present`: what arrived is taken, the frame due is latched and
    /// its damage copied. Returns the time of the frame latched, if one was.
    pub fn frame(&mut self, t_present: Ns) -> Option<MediaNs> {
        let mut released = 0;
        // The frame before has completed: what it read is free again.
        if let Some(mem) = self.in_flight.take()
            && self.source.give_back(mem).is_err()
        {
            released += 1;
        }
        if let Some(layout) = self.source.poll(&mut |_| released += 1) {
            self.layout = Some(layout);
            self.picture.clear();
            self.picture.resize(layout.bytes(), 0);
            if !fits(self.granted, layout.bytes()) {
                self.granted = layout.bytes();
                for _ in 0..MEMORIES {
                    self.source.grant(Box::new(vec![0u8; layout.bytes()]));
                    self.grants += 1;
                }
            }
        }
        let latched = self.source.latch(t_present, &mut |_| released += 1);
        self.released += released;
        let mut frame = latched?;
        let layout = self.layout?;
        let [x, y, w, h] = layout.clip(frame.damage).unwrap_or([0; 4]);
        let (row, bpt) = (layout.row_bytes(), layout.format().bytes_per_texel());
        let bytes = frame.mem.bytes_mut();
        for line in y as usize..(y + h) as usize {
            let at = line * row + x as usize * bpt;
            let n = w as usize * bpt;
            self.picture[at..at + n].copy_from_slice(&bytes[at..at + n]);
        }
        self.copied += u64::from(w) * u64::from(h) * bpt as u64;
        self.shown.push(Shown { t_present, pts: frame.pts, damage: frame.damage });
        self.in_flight = Some(frame.mem);
        Some(frame.pts)
    }

    /// When the next queued frame is due (`StreamSource::next_due`).
    pub fn next_due(&mut self) -> Option<Ns> {
        let mut released = 0;
        let due = self.source.next_due(&mut |_| released += 1);
        self.released += released;
        due
    }

    /// Sleeps as the Stage does, until the producer has something for it or `timeout` passes.
    /// Returns whether it has.
    pub fn wait(&self, timeout: Duration) -> bool {
        self.wake.arm();
        if self.source.has_mail() {
            self.wake.disarm();
            return true;
        }
        if let Some(fd) = self.wake.fd() {
            let mut fds = [PollFd::new(&fd, PollFlags::IN)];
            let t = rustix::time::Timespec { tv_sec: timeout.as_secs() as i64, tv_nsec: i64::from(timeout.subsec_nanos()) };
            let _ = poll(&mut fds, Some(&t));
        }
        self.wake.disarm();
        self.wake.drain();
        self.source.has_mail()
    }

    /// The layout of the picture.
    pub fn layout(&self) -> Option<Layout> {
        self.layout
    }

    /// The picture as the screen shows it: every damaged rectangle copied so far.
    pub fn picture(&self) -> &[u8] {
        &self.picture
    }

    /// The texel at `(x, y)` of the picture.
    pub fn texel(&self, x: u32, y: u32) -> [u8; 4] {
        let Some(layout) = self.layout else {
            return [0; 4];
        };
        let at = y as usize * layout.row_bytes() + x as usize * 4;
        self.picture.get(at..at + 4).map_or([0; 4], |t| [t[0], t[1], t[2], t[3]])
    }
}
