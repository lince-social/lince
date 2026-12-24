use crate::cursor::Cursor;
use crate::kms::assign::Assignment;
use crate::kms::commit::OutputProps;
use crate::kms::model::Mode;
use crate::scanout::ScanoutBuffer;
use lince_stage::time::Ns;
use std::os::fd::OwnedFd;

pub const CURSOR_LEAD_NS: u64 = 750_000;

pub const REPHASE_AFTER_NS: u64 = 1_000_000_000;

pub const RETRY_NS: u64 = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotState {
    Active,
    Modesetting { job: u64 },
    Paused,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pending {
    Frame { serial: u64, buf: usize },
    Cursor,
    CursorFrame { serial: u64 },
    Modeset,
    Direct { serial: u64, buffer: u64 },
    Overlays { serial: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverlayUse {
    pub plane: u32,
    pub buffer: u64,
    pub fb: u32,
    pub src: [u32; 4],
    pub dst: [i32; 4],
    pub opaque: bool,
}

#[derive(Debug, Default)]
pub struct Planes {
    pub next_direct: Option<u64>,
    pub next_overlays: Vec<OverlayUse>,
    pub committed_direct: Option<u64>,
    pub committed_overlays: Vec<OverlayUse>,
    pub release_on_flip: Vec<u64>,
    pub released: Vec<u64>,
    pub next_tearing: bool,
    pub async_refused: bool,
}

#[derive(Debug)]
pub struct Waiting {
    pub serial: u64,
    pub buf: usize,
    pub damage: Option<Vec<u8>>,
    pub fence: Option<OwnedFd>,
    pub completed: bool,
}

impl Waiting {
    pub fn ready(&self) -> bool {
        self.fence.is_some() || self.completed
    }
}

#[derive(Debug)]
pub struct RingBuf {
    pub buf: ScanoutBuffer,
    pub last_frame: u64,
    pub last_serial: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct SlotStats {
    pub frames: u64,
    pub flips: u64,
    pub fenced: u64,
    pub after_completion: u64,
    pub busy: u64,
    pub failed: u64,
    pub discarded: u64,
    pub cursor_commits: u64,
    pub modesets: u64,
    pub stray_events: u64,
    pub direct_frames: u64,
    pub overlay_frames: u64,
    pub overlay_only_frames: u64,
    pub plane_tests: u64,
}

#[derive(Debug)]
pub struct Slot {
    pub connector: u32,
    pub name: String,
    pub state: SlotState,
    pub asg: Assignment,
    pub props: OutputProps,
    pub mode: Mode,
    pub mode_label: String,
    pub vrr: bool,
    pub scale: f32,
    pub position: Option<[i32; 2]>,
    pub ring: Vec<RingBuf>,
    pub frame_no: u64,
    pub front: Option<usize>,
    pub acquired: Option<usize>,
    pub pending: Option<Pending>,
    pub waiting: Option<Waiting>,
    pub cursor: Cursor,
    pub magnify: Option<super::magnify::Magnify>,
    pub asked: super::arrange::Asked,
    pub planes: Planes,
    pub cursor_due: Option<Ns>,
    pub retry_due: Option<Ns>,
    pub last_vblank: Ns,
    pub period_ns: u64,
    pub completed: u64,
    pub stats: SlotStats,
}

impl Slot {
    pub fn free_buffers(&self) -> impl Iterator<Item = usize> + '_ {
        let pending_buf = match self.pending {
            Some(Pending::Frame { buf, .. }) => Some(buf),
            _ => None,
        };
        let waiting_buf = self.waiting.as_ref().map(|w| w.buf);
        (0..self.ring.len()).filter(move |&i| {
            Some(i) != self.front
                && Some(i) != pending_buf
                && Some(i) != waiting_buf
                && Some(i) != self.acquired
        })
    }

    pub fn pick_buffer(&self) -> Option<(usize, u8)> {
        let i = self
            .free_buffers()
            .max_by_key(|&i| (self.ring[i].last_frame, std::cmp::Reverse(i)))?;
        let last = self.ring[i].last_frame;
        let age = if last == 0 {
            0
        } else {
            self.frame_no + 1 - last
        };
        Some((
            i,
            if age > u64::from(u8::MAX) {
                0
            } else {
                age as u8
            },
        ))
    }

    pub fn forget_contents(&mut self) {
        for b in &mut self.ring {
            b.last_frame = 0;
        }
    }

    pub fn crtc_free(&self) -> bool {
        self.pending.is_none()
    }

    pub fn size(&self) -> (u32, u32) {
        self.mode.size()
    }

    pub fn picture(&self) -> (u32, u32) {
        let (w, h) = self.mode.size();
        if self.asked.quarter.is_some() {
            (h, w)
        } else {
            (w, h)
        }
    }
}

pub fn next_vblank(last: Ns, period: u64, now: Ns) -> Ns {
    if period == 0 {
        return now;
    }
    if now < last {
        return last;
    }
    last + ((now - last) / period + 1) * period
}

pub fn cursor_commit_at(last_vblank: Ns, period: u64, now: Ns) -> Ns {
    let v = next_vblank(last_vblank, period, now);
    let at = v.saturating_sub(CURSOR_LEAD_NS);
    if at >= now {
        at
    } else {
        v + period - CURSOR_LEAD_NS.min(period)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_vblank_is_strictly_after_now() {
        assert_eq!(next_vblank(1_000, 100, 1_000), 1_100);
        assert_eq!(next_vblank(1_000, 100, 1_050), 1_100);
        assert_eq!(next_vblank(1_000, 100, 1_100), 1_200);
        assert_eq!(next_vblank(1_000, 100, 900), 1_000);
    }

    #[test]
    fn a_cursor_commit_waits_until_after_any_latch_for_its_vblank() {
        let p = 16_666_667;
        assert_eq!(cursor_commit_at(0, p, 10_000_000), p - CURSOR_LEAD_NS);
        assert_eq!(cursor_commit_at(0, p, p - 300_000), 2 * p - CURSOR_LEAD_NS);
    }
}
