pub use lince_wire::time::{NS_PER_MS, NS_PER_SEC, Ns, now_ns, real_ns, thread_cpu_ns, timer_ns};

#[inline]
pub fn ms(ns: u64) -> f64 {
    ns as f64 / 1e6
}
