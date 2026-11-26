//! The staging ring: per-frame transient data (design: `04c` C2.1 `FrameCtx.staging`).
//!
//! One persistently mapped buffer of 16 MiB holds, for every frame in flight: view uniforms,
//! indirect draw commands, table payloads and texture payloads. A frame's allocations are
//! released together when the frame has completed on the GPU; frames complete in submission
//! order because there is one queue, so the ring is a plain FIFO.

use super::memory::{Buffer, MemoryKind};
use super::{Gpu, GpuError, GpuResult};
use ash::vk;
use bytemuck::Pod;
use std::collections::VecDeque;

/// Size of the staging buffer. DECISIONS.md D-05: one ring of 16 MiB rather than two halves of
/// 8 MiB.
pub const STAGING_BYTES: u64 = 16 << 20;
/// The buffer's tail, which the ring never hands out: the fixed regions of the fast path's
/// recorded command buffers (render's DR-58), each rewritten only while its command buffer is not
/// pending.
pub const FIXED_BYTES: u64 = 16 << 10;
/// What the ring hands out.
pub const RING_BYTES: u64 = STAGING_BYTES - FIXED_BYTES;

/// Ring arithmetic, separate from the memory so it can be tested without a device.
///
/// Positions are *virtual*: they only grow. The physical offset of a virtual position is
/// `v % cap`. An allocation never straddles the end of the buffer; the cursor skips to the next
/// multiple of `cap` instead. Invariant: `v_head - v_tail <= cap`.
#[derive(Clone, Debug)]
pub struct RingCursor {
    cap: u64,
    v_head: u64,
    v_tail: u64,
}

impl RingCursor {
    pub fn new(cap: u64) -> Self {
        RingCursor { cap, v_head: 0, v_tail: 0 }
    }

    /// Reserves `len` bytes aligned to `align` (a power of two). Returns the physical offset.
    pub fn alloc(&mut self, len: u64, align: u64) -> Option<u64> {
        debug_assert!(align.is_power_of_two());
        if len > self.cap {
            return None;
        }
        let mut v = (self.v_head + align - 1) & !(align - 1);
        let phys = v % self.cap;
        if phys + len > self.cap {
            v += self.cap - phys; // skip the tail end of the buffer
        }
        if v + len - self.v_tail > self.cap {
            return None; // would overwrite a frame that is still in flight
        }
        self.v_head = v + len;
        Some(v % self.cap)
    }

    pub fn head(&self) -> u64 {
        self.v_head
    }

    /// Releases everything before `v`.
    pub fn release_to(&mut self, v: u64) {
        debug_assert!(v >= self.v_tail && v <= self.v_head);
        self.v_tail = v.max(self.v_tail);
    }

    /// Drops allocations made after `v` (a frame that was not submitted).
    pub fn rewind_to(&mut self, v: u64) {
        debug_assert!(v >= self.v_tail && v <= self.v_head);
        self.v_head = v.clamp(self.v_tail, self.v_head);
    }

    pub fn in_use(&self) -> u64 {
        self.v_head - self.v_tail
    }
}

/// The mapped ring.
#[derive(Debug)]
pub struct StagingRing {
    pub(crate) buffer: Buffer,
    cursor: RingCursor,
    /// Frames in flight, oldest first: (frame serial, virtual end of its allocations).
    frames: VecDeque<(u64, u64)>,
    /// Virtual position where the frame being built started.
    frame_start: u64,
}

impl StagingRing {
    pub fn new(gpu: &Gpu) -> GpuResult<StagingRing> {
        let usage = vk::BufferUsageFlags::UNIFORM_BUFFER | vk::BufferUsageFlags::INDIRECT_BUFFER | vk::BufferUsageFlags::TRANSFER_SRC;
        let buffer = Buffer::with_owner(gpu, STAGING_BYTES, usage, MemoryKind::HostWrite, super::ledger::Owner::Staging)?;
        Ok(StagingRing { buffer, cursor: RingCursor::new(RING_BYTES), frames: VecDeque::with_capacity(16), frame_start: 0 })
    }

    /// `len` bytes at `at` in the fixed tail (past the ring): their offset in the buffer and the
    /// bytes. The caller makes sure no pending submission reads them.
    pub(crate) fn fixed(&mut self, at: u32, len: u32) -> GpuResult<(u32, &mut [u8])> {
        let start = RING_BYTES + at as u64;
        if at as u64 + len as u64 > FIXED_BYTES {
            return Err(GpuError::Exhausted("fixed staging region"));
        }
        let Some(base) = self.buffer.mapped() else {
            return Err(GpuError::Missing("staging ring is not mapped".into()));
        };
        // SAFETY: `[start, start + len)` lies in the fixed tail of the mapping (checked above),
        // which the ring never hands out; `&mut self` keeps this the only live borrow of it; the
        // caller makes sure no pending submission reads it.
        let bytes = unsafe { std::slice::from_raw_parts_mut(base.as_ptr().add(start as usize), len as usize) };
        Ok((start as u32, bytes))
    }

    /// Starts the slice of a new frame.
    pub fn begin_frame(&mut self) {
        self.frame_start = self.cursor.head();
    }

    /// The slice of the frame started by the last `begin_frame`.
    pub fn slice(&mut self) -> StagingSlice<'_> {
        StagingSlice { ring: self }
    }

    /// The frame built since `begin_frame` was submitted with this serial.
    pub fn commit_frame(&mut self, serial: u64) {
        self.frames.push_back((serial, self.cursor.head()));
        // The most the frames in flight have held at once, and the most one frame took (render's
        // memory audit, DR-66).
        super::ledger::STAGING_PEAK.fetch_max(self.cursor.in_use(), std::sync::atomic::Ordering::Relaxed);
        super::ledger::STAGING_FRAME_PEAK.fetch_max(self.frame_bytes(), std::sync::atomic::Ordering::Relaxed);
    }

    /// The frame built since `begin_frame` was not submitted: its allocations are dropped.
    pub fn abort_frame(&mut self) {
        self.cursor.rewind_to(self.frame_start);
    }

    /// Every frame with a serial up to `serial` has completed on the GPU.
    pub fn complete_through(&mut self, serial: u64) {
        while let Some(&(s, end)) = self.frames.front() {
            if s > serial {
                break;
            }
            self.cursor.release_to(end);
            self.frames.pop_front();
        }
    }

    /// Bytes allocated by the frame being built.
    pub fn frame_bytes(&self) -> u64 {
        self.cursor.head() - self.frame_start
    }

    pub fn in_use(&self) -> u64 {
        self.cursor.in_use()
    }
}

/// The part of the ring that belongs to the frame being built.
#[derive(Debug)]
pub struct StagingSlice<'a> {
    ring: &'a mut StagingRing,
}

impl StagingSlice<'_> {
    /// Reserves `len` bytes; returns the offset in the staging buffer and the bytes to fill.
    pub fn alloc(&mut self, len: u32, align: u32) -> GpuResult<(u32, &mut [u8])> {
        let Some(phys) = self.ring.cursor.alloc(len as u64, align.max(1) as u64) else {
            return Err(GpuError::Exhausted("staging ring"));
        };
        let Some(base) = self.ring.buffer.mapped() else {
            return Err(GpuError::Missing("staging ring is not mapped".into()));
        };
        // SAFETY: `[phys, phys + len)` is inside the mapping (the cursor never returns a range
        // past `cap`, which is the buffer size). The cursor hands out each byte at most once
        // between `release_to` calls, and releases only ranges of completed frames, so the
        // range is neither aliased by another live slice nor read by the GPU: the GPU reads a
        // range only after the frame that owns it is submitted, which happens after this
        // borrow has ended (the borrow is tied to `&mut self`).
        let bytes = unsafe { std::slice::from_raw_parts_mut(base.as_ptr().add(phys as usize), len as usize) };
        Ok((phys as u32, bytes))
    }

    /// Reserves room for `count` values of `T`, aligned for `T` and at least to `align`.
    pub fn alloc_pod<T: Pod>(&mut self, count: u32, align: u32) -> GpuResult<(u32, &mut [T])> {
        let align = align.max(align_of::<T>() as u32);
        let (off, bytes) = self.alloc(count * size_of::<T>() as u32, align)?;
        match bytemuck::try_cast_slice_mut::<u8, T>(bytes) {
            Ok(s) => Ok((off, s)),
            Err(_) => Err(GpuError::Exhausted("staging alignment")),
        }
    }

    /// Copies `data` into the ring; returns its offset.
    pub fn push_pod<T: Pod>(&mut self, data: &[T], align: u32) -> GpuResult<u32> {
        let (off, dst) = self.alloc_pod::<T>(data.len() as u32, align)?;
        dst.copy_from_slice(data);
        Ok(off)
    }

    pub fn frame_bytes(&self) -> u64 {
        self.ring.frame_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocations_are_aligned_and_disjoint() {
        let mut c = RingCursor::new(1024);
        let a = c.alloc(10, 1).unwrap();
        let b = c.alloc(16, 16).unwrap();
        let d = c.alloc(256, 256).unwrap();
        assert_eq!(a, 0);
        assert_eq!(b, 16);
        assert_eq!(d, 256);
        assert_eq!(c.in_use(), 512);
    }

    #[test]
    fn never_straddles_the_end_and_wraps() {
        let mut c = RingCursor::new(1024);
        assert_eq!(c.alloc(900, 1), Some(0));
        c.release_to(c.head()); // the frame completed
        // 200 bytes do not fit before the end: the cursor skips to the start.
        assert_eq!(c.alloc(200, 1), Some(0));
        assert_eq!(c.in_use(), 124 + 200); // the skipped tail counts as in use until released
    }

    #[test]
    fn refuses_to_overwrite_frames_in_flight() {
        let mut c = RingCursor::new(1024);
        assert!(c.alloc(600, 1).is_some());
        let frame1_end = c.head();
        assert!(c.alloc(600, 1).is_none(), "would wrap onto frame 1");
        assert!(c.alloc(400, 1).is_some());
        assert!(c.alloc(100, 1).is_none());
        c.release_to(frame1_end);
        assert_eq!(c.alloc(100, 1), Some(0));
    }

    #[test]
    fn rewind_drops_an_unsubmitted_frame() {
        let mut c = RingCursor::new(1024);
        c.alloc(100, 1).unwrap();
        let mark = c.head();
        c.alloc(300, 1).unwrap();
        c.rewind_to(mark);
        assert_eq!(c.in_use(), 100);
        assert_eq!(c.alloc(8, 1), Some(100));
    }

    #[test]
    fn oversized_request_fails() {
        let mut c = RingCursor::new(1024);
        assert!(c.alloc(2048, 1).is_none());
    }
}
