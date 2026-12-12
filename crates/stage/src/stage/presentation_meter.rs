//! Process-wide frame deadline counters. These sample Stage presentation
//! callbacks across all outputs, independently of Content turns.
use std::sync::atomic::{AtomicU64, Ordering};
static ON_TIME: AtomicU64 = AtomicU64::new(0);
static LATE: AtomicU64 = AtomicU64::new(0);
static UNKNOWN: AtomicU64 = AtomicU64::new(0);

pub(super) fn presented(late: Option<bool>) {
    match late {
        Some(true) => &LATE,
        Some(false) => &ON_TIME,
        None => &UNKNOWN,
    }
    .fetch_add(1, Ordering::Relaxed);
}

#[derive(Clone, Copy, Debug)]
pub struct Deadlines {
    pub on_time: u64,
    pub late: u64,
    pub unknown: u64,
}
impl Deadlines {
    pub fn now() -> Self {
        Self {
            on_time: ON_TIME.load(Ordering::Relaxed),
            late: LATE.load(Ordering::Relaxed),
            unknown: UNKNOWN.load(Ordering::Relaxed),
        }
    }
    pub fn elapsed(self) -> Self {
        let end = Self::now();
        Self {
            on_time: end.on_time.wrapping_sub(self.on_time),
            late: end.late.wrapping_sub(self.late),
            unknown: end.unknown.wrapping_sub(self.unknown),
        }
    }
}
