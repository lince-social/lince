//! One output of the host: its KMS objects, mode, scan-out ring with buffer ages, the commit in
//! the kernel and the frame waiting for one, its cursor plane, and the vblank it last saw.

use crate::cursor::Cursor;
use crate::kms::assign::Assignment;
use crate::kms::commit::OutputProps;
use crate::kms::model::Mode;
use crate::scanout::ScanoutBuffer;
use lince_stage::time::Ns;
use std::os::fd::OwnedFd;

/// The cursor-only commit of an idle output goes out this long before the vblank it targets:
/// after the latch of any frame the Stage composes for that vblank (its lead is at least 1.5 ms),
/// so the two never compete for the CRTC, and early enough to make the vblank (DECISIONS.md H-08).
pub const CURSOR_LEAD_NS: u64 = 750_000;

/// After this long without a flip, the vblank phase is read from the kernel again (`02a` A14).
pub const REPHASE_AFTER_NS: u64 = 1_000_000_000;

/// A busy CRTC with nothing of ours pending is tried again this soon.
pub const RETRY_NS: u64 = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotState {
    /// Shows frames.
    Active,
    /// A mode set (job id) is on the helper thread.
    Modesetting { job: u64 },
    /// The session lost the displays (virtual-terminal switch).
    Paused,
    /// No connector behind it (unplugged or turned off); kept for the Stage's output index.
    Off,
}

/// What a commit in the kernel carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pending {
    /// Frame `serial` in ring buffer `buf`.
    Frame { serial: u64, buf: usize },
    /// Only the cursor plane, moved by the host's own pointer (H-08, until the Stage drives it).
    Cursor,
    /// A cursor-only commit the Stage asked for (`present_cursor`): its flip is reported like a
    /// frame's.
    CursorFrame { serial: u64 },
    /// A mode set; its flip gives the phase.
    Modeset,
    /// Frame `serial` whose primary plane shows a program's buffer (direct scan-out).
    Direct { serial: u64, buffer: u64 },
    /// Frame `serial` that changed only the overlay planes (`present_overlays`): the primary plane
    /// kept what it showed; its flip is reported like a frame's.
    Overlays { serial: u64 },
}

/// A program buffer on an overlay plane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverlayUse {
    pub plane: u32,
    pub buffer: u64,
    pub fb: u32,
    /// Buffer px shown: x, y, w, h.
    pub src: [u32; 4],
    /// Output device px it covers: x, y, w, h.
    pub dst: [i32; 4],
    /// Opaque wherever shown: the plane ignores the buffer's alpha (H-25).
    pub opaque: bool,
}

/// What the planes show besides the primary plane's own ring buffer (the plane step).
#[derive(Debug, Default)]
pub struct Planes {
    /// The plan for the next commit: a program buffer on the primary plane, and overlays.
    pub next_direct: Option<u64>,
    pub next_overlays: Vec<OverlayUse>,
    /// What the newest successful commit put there.
    pub committed_direct: Option<u64>,
    pub committed_overlays: Vec<OverlayUse>,
    /// Buffers the pending commit stops showing: given back when it flips.
    pub release_on_flip: Vec<u64>,
    /// Buffers no plane shows any more, for the Stage to give back to their programs.
    pub released: Vec<u64>,
    /// The planned direct buffer's program accepts tearing: it may be flipped asynchronously.
    pub next_tearing: bool,
    /// The driver refused an asynchronous flip of this plan: vsynced until composition resumes.
    pub async_refused: bool,
}

/// A frame the host holds before committing it: its GPU work must finish first (no fence was
/// given), or the CRTC is busy with an earlier commit.
#[derive(Debug)]
pub struct Waiting {
    pub serial: u64,
    pub buf: usize,
    /// The `FB_DAMAGE_CLIPS` payload (`None`: everything changed).
    pub damage: Option<Vec<u8>>,
    /// The render-finished sync file, when the Stage gave it.
    pub fence: Option<OwnedFd>,
    /// The GPU work is known to be done.
    pub completed: bool,
}

impl Waiting {
    /// It may be committed now (as far as the GPU is concerned).
    pub fn ready(&self) -> bool {
        self.fence.is_some() || self.completed
    }
}

/// One buffer of the ring.
#[derive(Debug)]
pub struct RingBuf {
    pub buf: ScanoutBuffer,
    /// The slot's frame count when it last received a complete frame (0: never, or contents
    /// lost).
    pub last_frame: u64,
    /// The Stage's serial of the newest frame rendered into it.
    pub last_serial: u64,
}

/// Counters of one output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct SlotStats {
    pub frames: u64,
    pub flips: u64,
    /// Frames committed with the render-finished fence (`IN_FENCE_FD`).
    pub fenced: u64,
    /// Frames committed when their GPU work had completed (no fence given).
    pub after_completion: u64,
    /// Commits refused because the CRTC was busy (retried at its flip).
    pub busy: u64,
    pub failed: u64,
    pub discarded: u64,
    pub cursor_commits: u64,
    pub modesets: u64,
    /// Flip events that matched nothing pending (after a pause, or a stale mode set).
    pub stray_events: u64,
    /// Frames whose primary plane showed a program's buffer: nothing was composed.
    pub direct_frames: u64,
    /// Commits that carried at least one overlay plane.
    pub overlay_frames: u64,
    /// Commits of the overlay planes alone (a video frame with nothing composed).
    pub overlay_only_frames: u64,
    /// Plane plans checked by the kernel (`TEST_ONLY`); repeated shapes come from the cache.
    pub plane_tests: u64,
}

/// An output.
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
    /// The buffer on screen.
    pub front: Option<usize>,
    /// The buffer handed to the Stage and not presented yet.
    pub acquired: Option<usize>,
    pub pending: Option<Pending>,
    pub waiting: Option<Waiting>,
    pub cursor: Cursor,
    /// The magnification the output was given (H-27, `host/magnify.rs`); `None`: never given
    /// one. A slot made again (a display plugged in again, another mode) starts with none.
    pub magnify: Option<super::magnify::Magnify>,
    /// Adaptive sync, a half turn and a quarter turn asked while running (H-29, H-30,
    /// `host/arrange.rs`); nothing until asked. A slot made again starts with nothing asked.
    pub asked: super::arrange::Asked,
    pub planes: Planes,
    /// When the cursor-only commit goes out.
    pub cursor_due: Option<Ns>,
    /// When a refused commit is tried again.
    pub retry_due: Option<Ns>,
    pub last_vblank: Ns,
    pub period_ns: u64,
    /// The newest serial whose GPU work completed.
    pub completed: u64,
    pub stats: SlotStats,
}

impl Slot {
    /// The buffers neither shown, nor in a commit, nor waiting for one, nor acquired.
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

    /// The free buffer with the newest contents (the smallest age), and its age: frames composed
    /// since it last received a complete frame; 0 when its contents are lost.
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

    /// Every buffer's contents are void (a mode set, a resume): the next frames redraw fully.
    pub fn forget_contents(&mut self) {
        for b in &mut self.ring {
            b.last_frame = 0;
        }
    }

    /// Whether the CRTC is free for a commit of ours.
    pub fn crtc_free(&self) -> bool {
        self.pending.is_none()
    }

    /// The mode's size: what the display shows, in its own px.
    pub fn size(&self) -> (u32, u32) {
        self.mode.size()
    }

    /// The picture's size: what the Stage draws and the ring's buffers hold. The mode's, with
    /// its sides exchanged while the picture shows turned a quarter turn (H-30).
    pub fn picture(&self) -> (u32, u32) {
        let (w, h) = self.mode.size();
        if self.asked.quarter.is_some() {
            (h, w)
        } else {
            (w, h)
        }
    }
}

/// The first vblank strictly after `now` on the grid `last + k · period`.
pub fn next_vblank(last: Ns, period: u64, now: Ns) -> Ns {
    if period == 0 {
        return now;
    }
    if now < last {
        return last;
    }
    last + ((now - last) / period + 1) * period
}

/// When an idle output's cursor-only commit goes out: [`CURSOR_LEAD_NS`] before the next
/// vblank, or before the one after when that moment has passed.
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
