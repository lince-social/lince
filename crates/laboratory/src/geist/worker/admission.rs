//! One process-wide pool for Laboratory studies, control and reconstruction.
//! A busy pool refuses the submission before packing the input. The caller
//! may retry its unchanged request. There is no backlog of uncharged tasks.
//! Releases, status reads and cancellation never need a worker permit.
use lince_worker::{
    Adopt, Budget, Cancel, Launcher, Lease, Limits, Report, Request, launcher::Cause,
};
use serde::Serialize;
use std::sync::{LazyLock, Mutex, PoisonError};

/// All current Laboratory methods run their simulation or optimizer on the
/// calling worker thread. Leave room for a second independent submission.
/// Two lab jobs or one reconstruction fit the aggregate ceiling, including
/// process slots. No choice of submission order changes these limits.
pub const LAB: Limits = Limits {
    cores: 1,
    processes: 4,
    ..Limits::LABORATORY
};
const CAPACITY: Limits = Limits::RECONSTRUCTION;

#[derive(Default, Clone, Copy, Debug, Serialize)]
pub struct Pressure {
    pub memory_capacity: u64,
    pub core_capacity: u32,
    pub task_capacity: u32,
    pub reserved_bytes: u64,
    pub reserved_cores: u32,
    pub reserved_tasks: u32,
    pub active: u32,
    pub peak_reserved_bytes: u64,
    pub peak_active: u32,
    pub admissions: u64,
    pub refused: u64,
    pub cancellations: u64,
    pub last_stop_ack_us: Option<u64>,
    pub last_worker_end_us: Option<u64>,
    /// Keep the unrounded durations for local timing comparisons. The public
    /// status report retains its existing microsecond fields.
    #[serde(skip)]
    pub last_cancellation: Option<lince_worker::launcher::Ending>,
    pub late_releases: u64,
    pub peak_worker_bytes: Option<u64>,
}

struct Pool {
    budget: Budget,
    stats: Mutex<Pressure>,
}

static POOL: LazyLock<Pool> = LazyLock::new(|| Pool {
    budget: Budget::new(CAPACITY.memory, CAPACITY.cores),
    stats: Mutex::new(Pressure {
        memory_capacity: CAPACITY.memory,
        core_capacity: CAPACITY.cores,
        task_capacity: CAPACITY.processes,
        ..Pressure::default()
    }),
});

pub fn pressure() -> Pressure {
    *POOL.stats.lock().unwrap_or_else(PoisonError::into_inner)
}

fn reserve(limits: Limits) -> Result<Lease, String> {
    let mut stats = POOL.stats.lock().unwrap_or_else(PoisonError::into_inner);
    let held = POOL.budget.reserve(&limits).map_err(|e| {
        stats.refused = stats.refused.saturating_add(1);
        e.to_string()
    })?;
    if limits.processes > CAPACITY.processes - stats.reserved_tasks {
        stats.refused = stats.refused.saturating_add(1);
        return Err("The worker process allowance is full".into());
    }
    stats.reserved_tasks += limits.processes;
    stats.reserved_bytes += limits.memory;
    stats.reserved_cores += limits.cores;
    stats.active += 1;
    stats.admissions = stats.admissions.saturating_add(1);
    stats.peak_active = stats.peak_active.max(stats.active);
    stats.peak_reserved_bytes = stats.peak_reserved_bytes.max(stats.reserved_bytes);
    Ok(Lease::new(limits.memory, limits.cores, move || {
        let mut stats = POOL.stats.lock().unwrap_or_else(PoisonError::into_inner);
        drop(held);
        stats.active -= 1;
        stats.reserved_bytes -= limits.memory;
        stats.reserved_cores -= limits.cores;
        stats.reserved_tasks -= limits.processes;
    }))
}

/// Available before reading sources on the reconstruction path.
pub fn reconstruction() -> Result<Lease, String> {
    reserve(CAPACITY)
}

/// Charge a native, single-threaded private trial without spawning a child.
/// The owner remains responsible for its solver step and input limits.
pub fn preview() -> Result<Lease, String> {
    reserve(Limits {
        processes: 1,
        ..LAB
    })
}

#[derive(Clone, Debug, Serialize)]
pub struct Usage {
    pub reserved_bytes: u64,
    pub reserved_cores: u32,
    pub task_limit: u32,
    pub wall_ms: u64,
    pub elapsed_us: u64,
    pub input_bytes: u64,
    pub worker_peak_bytes: Option<u64>,
}
fn micros(duration: std::time::Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

impl Usage {
    pub(super) fn record(report: &Report, limits: Limits) -> Self {
        let mut stats = POOL.stats.lock().unwrap_or_else(PoisonError::into_inner);
        let peak = report.counters.worker_memory_peak;
        stats.peak_worker_bytes = stats.peak_worker_bytes.max(peak);
        if let Some(end) = report.ending
            && end.cause == Cause::Cancelled
        {
            stats.cancellations = stats.cancellations.saturating_add(1);
            stats.last_stop_ack_us = Some(micros(end.acknowledged));
            stats.last_worker_end_us = Some(micros(end.worker_ended));
            stats.last_cancellation = Some(end);
            if !end.within_budget() {
                stats.late_releases = stats.late_releases.saturating_add(1);
            }
        }
        Self {
            reserved_bytes: limits.memory,
            reserved_cores: limits.cores,
            task_limit: limits.processes,
            wall_ms: limits.wall.as_millis() as u64,
            elapsed_us: micros(report.elapsed),
            input_bytes: report.counters.input_bytes,
            worker_peak_bytes: peak,
        }
    }
}

/// Only the mutable borrower can launch a worker. The parent holds the
/// reservation through packing, child exit, reply decoding and checkpoint
/// publication. Sequential tasks of a comparison reuse the same reservation.
pub(in crate::geist) struct Block<'a> {
    launcher: &'a Launcher,
    held: Lease,
}
impl<'a> Block<'a> {
    pub(in crate::geist) fn acquire(
        launcher: &'a Launcher,
        cancel: &Cancel,
    ) -> Result<Self, String> {
        if cancel.is_cancelled() {
            return Err("Cancelled before worker admission".into());
        }
        Ok(Self {
            launcher,
            held: reserve(LAB)?,
        })
    }

    pub(in crate::geist) fn run(
        &mut self,
        request: Request,
        cancel: &Cancel,
        store: &mut dyn Adopt,
    ) -> (Report, Usage) {
        let limits = request.limits;
        // The synchronous launcher must reap before this exclusive borrow
        // ends. Returning this sublease gives the block its whole share back.
        let sublease = Lease::new(self.held.memory(), self.held.cores(), || {});
        let report = self.launcher.run(request, sublease, cancel, store);
        let usage = Usage::record(&report, limits);
        (report, usage)
    }
}
