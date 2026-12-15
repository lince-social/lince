//! The staging ring: per-frame transient data (design: `04c` C2.1 `FrameCtx.staging`).
//!
//! One persistently mapped buffer holds, for every frame in flight: view uniforms, indirect draw
//! commands, table payloads and texture payloads. **Its size follows its use (render's DR-70):**
//! 2 MiB at rest (a frame of H1 used 0.03 MiB of the 16 it had), a larger ring when a frame needs
//! more than the free part, a smaller one again once ten seconds have used less than an eighth. A
//! replaced ring is kept until the last frame that used it completes; the scene set names the new
//! one from the next frame (`StagingRing::fit`). A frame's allocations are
//! released together when the frame has completed on the GPU; frames complete in submission
//! order because there is one queue, so the ring is a plain FIFO.

use super::memory::{Buffer, MemoryKind};
use super::{Gpu, GpuError, GpuResult};
use ash::vk;
use bytemuck::Pod;
use std::collections::VecDeque;

/// Size of the staging buffer at rest (DR-70; D-05's one ring of 16 MiB before). Above ANV's slab
/// sizes, so the driver gives it exactly this much.
pub const MIN_STAGING_BYTES: u64 = 2 << 20;
/// The largest ring: a spatial view's 4 MiB of world uploads and a text burst, frames in flight.
pub const MAX_STAGING_BYTES: u64 = 64 << 20;
/// A ring that has held less than an eighth of itself for this long is replaced by a smaller one.
const SHRINK_AFTER_NS: u64 = 10_000_000_000;
/// The buffer's tail, which the ring never hands out: the fixed regions of the fast path's
/// recorded command buffers (render's DR-58), each rewritten only while its command buffer is not
/// pending. Sixteen 1 KiB entries for program windows and four 32 KiB entries for dense views.
pub const FIXED_BYTES: u64 = (16 + 4 * 32) << 10;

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
        RingCursor {
            cap,
            v_head: 0,
            v_tail: 0,
        }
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
            v += self.cap - phys;
        }
        if v + len - self.v_tail > self.cap {
            return None;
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

/// The size a ring of `size` bytes with `free` bytes free should have for a frame needing `need`
/// (DR-70): twice its size or more when the need does not fit; when a shrink window is over with
/// `peak` the most held in it, a smaller ring if that was under an eighth. `None`: no ring holds
/// the need.
fn ring_size(size: u64, free: u64, need: u64, peak: Option<u64>) -> Option<u64> {
    if need.saturating_add(FIXED_BYTES) > MAX_STAGING_BYTES {
        return None;
    }
    if need > free {
        return Some(
            need.saturating_add(FIXED_BYTES)
                .max(size.saturating_mul(2))
                .next_power_of_two()
                .min(MAX_STAGING_BYTES),
        );
    }
    match peak {
        Some(peak) if size > MIN_STAGING_BYTES && peak < size / 8 => Some(
            peak.saturating_mul(4)
                .next_power_of_two()
                .max(MIN_STAGING_BYTES),
        ),
        _ => Some(size),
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
    gpu: Gpu,
    /// Rings a larger or smaller one replaced, each with the newest serial that used it: dropped
    /// once that frame has completed (G5).
    retired: Vec<(u64, Buffer)>,
    /// The newest serial committed into the current ring.
    last_serial: u64,
    /// The most the frames in flight have held since `window_ns` (the shrink rule).
    window_peak: u64,
    window_ns: u64,
    /// The ring is never replaced again: the 3D world's descriptor sets name its buffer
    /// (`StagingRing::pin`).
    pinned: bool,
}

fn new_ring(gpu: &Gpu, bytes: u64) -> GpuResult<Buffer> {
    let usage = vk::BufferUsageFlags::UNIFORM_BUFFER
        | vk::BufferUsageFlags::INDIRECT_BUFFER
        | vk::BufferUsageFlags::TRANSFER_SRC;
    Buffer::with_owner(
        gpu,
        bytes,
        usage,
        MemoryKind::HostWrite,
        super::ledger::Owner::Staging,
    )
}

/// The size a ring pinned at `bytes` has: within the ring's limits, a power of two.
fn pinned_size(bytes: u64) -> u64 {
    bytes
        .clamp(MIN_STAGING_BYTES, MAX_STAGING_BYTES)
        .next_power_of_two()
}

/// Keep the existing ring movable until the full replacement is available.
/// The worker may still have one on the way after a failed fallback.
fn prepare_pin<T>(
    pinned: &mut bool,
    capacity: u64,
    bytes: u64,
    allocate: impl FnOnce(u64) -> GpuResult<T>,
) -> GpuResult<Option<T>> {
    if *pinned {
        return Ok(None);
    }
    let want = pinned_size(bytes);
    let replacement = (want > capacity).then(|| allocate(want)).transpose()?;
    *pinned = true;
    Ok(replacement)
}

/// A buffer made to become the staging ring pinned at `bytes` ([`StagingRing::pin_with`]), on any
/// thread: mapped, so its pages are given where it is made (render's DR-76). The 3D workstream's
/// memory worker makes it before a World's sets name the ring (its DW-26), so neither the
/// allocation nor the pre-faulting of 16 MiB falls on the Stage thread.
pub fn ring_buffer(gpu: &Gpu, bytes: u64) -> GpuResult<Buffer> {
    new_ring(gpu, pinned_size(bytes))
}

impl StagingRing {
    pub fn new(gpu: &Gpu) -> GpuResult<StagingRing> {
        let buffer = new_ring(gpu, MIN_STAGING_BYTES)?;
        Ok(StagingRing {
            buffer,
            cursor: RingCursor::new(MIN_STAGING_BYTES - FIXED_BYTES),
            frames: VecDeque::with_capacity(16),
            frame_start: 0,
            gpu: gpu.clone(),
            retired: Vec::new(),
            last_serial: 0,
            window_peak: 0,
            window_ns: 0,
            pinned: false,
        })
    }

    /// Makes the ring at least `bytes` large and keeps it from then on: the 3D world's descriptor
    /// sets are about to name its buffer, and they are not rewritten when it changes (render's
    /// DR-70; a spatial session keeps the 16 MiB ring it always had). Returns whether the buffer
    /// changed.
    pub fn pin(&mut self, bytes: u64) -> GpuResult<bool> {
        let Some(buffer) = prepare_pin(&mut self.pinned, self.buffer.size(), bytes, |size| {
            new_ring(&self.gpu, size)
        })? else {
            return Ok(false);
        };
        self.put(buffer);
        Ok(true)
    }

    /// [`StagingRing::pin`] with a buffer made ahead ([`ring_buffer`], on a worker): it takes the
    /// current ring's place, and the ring is kept from then on. A ring already pinned, or already
    /// as large, keeps its buffer and drops this one. Returns whether the buffer changed.
    pub fn pin_with(&mut self, buffer: Buffer) -> bool {
        if self.pinned {
            return false;
        }
        self.pinned = true;
        if buffer.size() <= self.buffer.size() {
            return false;
        }
        self.put(buffer);
        true
    }

    /// Puts a ring of `bytes` in place of the current one, which is kept until its last frame
    /// has completed.
    fn replace(&mut self, bytes: u64) -> GpuResult<()> {
        let buffer = new_ring(&self.gpu, bytes)?;
        self.put(buffer);
        Ok(())
    }

    /// Puts `buffer` in place of the current ring, which is kept until its last frame has
    /// completed.
    fn put(&mut self, buffer: Buffer) {
        let bytes = buffer.size();
        let old = std::mem::replace(&mut self.buffer, buffer);
        self.retired.push((self.last_serial, old));
        self.cursor = RingCursor::new(bytes - FIXED_BYTES);
        self.frames.clear();
        self.frame_start = 0;
        self.window_peak = 0;
        #[cfg(feature = "measure")]
        super::ledger::STAGING_RESIZES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// What the current ring hands out: its buffer less the fixed tail.
    pub fn ring_bytes(&self) -> u64 {
        self.buffer.size() - FIXED_BYTES
    }

    /// Bytes of the current ring not held by frames in flight.
    pub fn free(&self) -> u64 {
        self.ring_bytes() - self.cursor.in_use()
    }

    /// Makes room for a frame that needs at most `need` bytes, before it begins (render's DR-70):
    /// a ring twice as large (or as large as the need asks) when the free part is too small; a
    /// smaller one when the ring has held less than an eighth of itself for ten seconds. Returns
    /// whether the buffer changed, so the scene set must name the new one. `now_ns` is the frame's
    /// time.
    pub fn fit(&mut self, need: u64, now_ns: u64) -> GpuResult<bool> {
        if self.window_ns == 0 {
            self.window_ns = now_ns;
        }
        let size = self.buffer.size();
        if self.pinned {
            return if need > self.free() {
                Err(GpuError::Exhausted("staging ring"))
            } else {
                Ok(false)
            };
        }
        let window_over = now_ns.saturating_sub(self.window_ns) >= SHRINK_AFTER_NS;
        let peak = self.window_peak.max(self.cursor.in_use()).max(need);
        let want = ring_size(size, self.free(), need, window_over.then_some(peak))
            .ok_or(GpuError::Exhausted("staging ring"))?;
        if window_over {
            self.window_ns = now_ns;
            self.window_peak = 0;
        }
        if want == size {
            return Ok(false);
        }
        self.replace(want)?;
        self.window_ns = now_ns;
        Ok(true)
    }

    /// `len` bytes at `at` in the fixed tail (past the ring): their offset in the buffer and the
    /// bytes. The caller makes sure no pending submission reads them.
    pub(crate) fn fixed(&mut self, at: u32, len: u32) -> GpuResult<(u32, &mut [u8])> {
        let start = self.ring_bytes() + at as u64;
        if at as u64 + len as u64 > FIXED_BYTES {
            return Err(GpuError::Exhausted("fixed staging region"));
        }
        let Some(base) = self.buffer.mapped() else {
            return Err(GpuError::Missing("staging ring is not mapped".into()));
        };
        // SAFETY: `[start, start + len)` lies in the fixed tail of the mapping (checked above),
        // which the ring never hands out; `&mut self` keeps this the only live borrow of it; the
        // caller makes sure no pending submission reads it.
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(base.as_ptr().add(start as usize), len as usize)
        };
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
        self.last_serial = serial;
        self.window_peak = self.window_peak.max(self.cursor.in_use());
        #[cfg(feature = "measure")]
        {
            super::ledger::STAGING_PEAK
                .fetch_max(self.cursor.in_use(), std::sync::atomic::Ordering::Relaxed);
            super::ledger::STAGING_FRAME_PEAK
                .fetch_max(self.frame_bytes(), std::sync::atomic::Ordering::Relaxed);
        }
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
        self.retired.retain(|(last, _)| *last > serial);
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
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(base.as_ptr().add(phys as usize), len as usize)
        };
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
    fn a_failed_staging_pin_stays_retryable() {
        let mut pinned = false;
        let want = 15 << 20;
        let failed = prepare_pin::<u64>(&mut pinned, MIN_STAGING_BYTES, want, |_| {
            Err(GpuError::Exhausted("staging ring"))
        });
        assert!(failed.is_err());
        assert!(!pinned);
        let buffer = prepare_pin(&mut pinned, MIN_STAGING_BYTES, want, Ok).unwrap();
        assert_eq!(buffer, Some(16 << 20));
        assert!(pinned);
        let again = prepare_pin::<u64>(&mut pinned, MIN_STAGING_BYTES, want, |_| unreachable!());
        assert!(again.unwrap().is_none());
        let mut enough = false;
        let kept = prepare_pin::<u64>(&mut enough, 16 << 20, want, |_| unreachable!());
        assert!(kept.unwrap().is_none() && enough);
    }

    /// A device's ring pinned with a buffer made on another thread (the 3D workstream's DW-26):
    /// the buffer takes the ring's place and serves a frame; a second buffer, or a later `pin`,
    /// changes nothing. Ignored: it needs a device (lavapipe with validation, then the GPU under
    /// the hang watcher: `--ignored a_ring_made_on_a_worker`).
    #[test]
    #[ignore = "needs a Vulkan device"]
    fn a_ring_made_on_a_worker_is_pinned_in_its_place() {
        let gpu = Gpu::new(super::super::DeviceConfig::default()).expect("a device");
        let mut ring = StagingRing::new(&gpu).expect("ring");
        assert_eq!(ring.ring_bytes(), MIN_STAGING_BYTES - FIXED_BYTES);
        let worker = gpu.clone();
        let made = std::thread::spawn(move || ring_buffer(&worker, 15 << 20))
            .join()
            .expect("worker")
            .expect("buffer");
        assert_eq!(made.size(), 16 << 20, "rounded as pin rounds");
        assert!(ring.pin_with(made), "put in place");
        assert_eq!(ring.ring_bytes(), (16 << 20) - FIXED_BYTES);
        let again = ring_buffer(&gpu, 32 << 20).expect("buffer");
        assert!(!ring.pin_with(again), "a pinned ring keeps its buffer");
        assert!(
            !ring.pin(32 << 20).expect("pin"),
            "and is never replaced again"
        );
        assert!(
            ring.fit(40 << 20, 0).is_err(),
            "nor grown: a need past it is refused"
        );
        assert!(
            !ring.fit(1 << 20, 0).expect("fit"),
            "a need it holds changes nothing"
        );
        ring.begin_frame();
        let at = ring.slice().push_pod(&[7u32; 1024], 64).expect("push");
        assert!(u64::from(at) + 4096 <= ring.ring_bytes());
        ring.commit_frame(1);
        ring.complete_through(1);
        assert_eq!(ring.in_use(), 0);
    }

    #[test]
    fn the_ring_grows_with_a_need_and_shrinks_after_a_quiet_window() {
        let mib = 1u64 << 20;
        assert_eq!(
            ring_size(2 * mib, 2 * mib - FIXED_BYTES, 64 << 10, None),
            Some(2 * mib),
            "a frame that fits"
        );
        assert_eq!(
            ring_size(2 * mib, mib, 3 * mib / 2, None),
            Some(4 * mib),
            "twice the size"
        );
        assert_eq!(
            ring_size(2 * mib, mib, 9 * mib, None),
            Some(16 * mib),
            "as large as the need asks"
        );
        assert_eq!(ring_size(32 * mib, 0, 63 * mib, None), Some(64 * mib));
        assert_eq!(
            ring_size(32 * mib, 0, 64 * mib, None),
            None,
            "no ring holds it"
        );
        assert_eq!(
            ring_size(16 * mib, 16 * mib, 1 << 10, Some(100 << 10)),
            Some(2 * mib),
            "back to the size at rest"
        );
        assert_eq!(
            ring_size(16 * mib, 16 * mib, 1 << 10, Some(mib)),
            Some(4 * mib),
            "four times the window's most"
        );
        assert_eq!(
            ring_size(16 * mib, 16 * mib, 1 << 10, Some(3 * mib)),
            Some(16 * mib),
            "an eighth or more keeps it"
        );
        assert_eq!(
            ring_size(2 * mib, 2 * mib, 1 << 10, Some(0)),
            Some(2 * mib),
            "never below the size at rest"
        );
    }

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
        c.release_to(c.head());
        assert_eq!(c.alloc(200, 1), Some(0));
        assert_eq!(c.in_use(), 124 + 200);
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
