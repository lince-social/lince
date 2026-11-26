//! Time base. Every timestamp in the crate is `CLOCK_MONOTONIC` in nanoseconds, as a `u64`
//! (shared with the other threads through `lince-wire`).

pub use lince_wire::time::{NS_PER_MS, NS_PER_SEC, Ns, now_ns, real_ns, thread_cpu_ns, timer_ns};

/// Milliseconds as a float, for reports.
#[inline]
pub fn ms(ns: u64) -> f64 {
    ns as f64 / 1e6
}
