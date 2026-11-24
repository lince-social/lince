//! Time base shared by every thread: `CLOCK_MONOTONIC` in nanoseconds.

use rustix::time::{ClockId, clock_gettime};

/// Nanoseconds on `CLOCK_MONOTONIC`.
pub type Ns = u64;

/// Sequence number of a device event, given when the Stage reads it (`02f` Part 17).
pub type InputSeq = u64;

pub const NS_PER_MS: u64 = 1_000_000;
pub const NS_PER_SEC: u64 = 1_000_000_000;

/// Current time on `CLOCK_MONOTONIC`.
#[inline]
pub fn now_ns() -> Ns {
    let ts = clock_gettime(ClockId::Monotonic);
    ts.tv_sec as u64 * NS_PER_SEC + ts.tv_nsec as u64
}

/// CPU time consumed by the calling thread.
#[inline]
pub fn thread_cpu_ns() -> Ns {
    let ts = clock_gettime(ClockId::ThreadCPUTime);
    ts.tv_sec as u64 * NS_PER_SEC + ts.tv_nsec as u64
}
