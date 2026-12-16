//! The allocator belongs only to this instrumented test executable.
mod measurement;
use lince_laboratory::geist::learning::performance;
use serde::Serialize;
use serde_json::json;

#[allow(
    unsafe_code,
    reason = "count calls while forwarding every allocation to System"
)]
mod meter {
    use std::{
        alloc::{GlobalAlloc, Layout, System},
        cell::Cell,
    };
    #[derive(Clone, Copy, Default)]
    pub struct Counts {
        pub calls: u64,
        pub requested: u64,
        pub live: i64,
        pub peak: i64,
    }
    thread_local! {
        static TOTAL: Cell<Counts> = const {
            Cell::new(Counts { calls: 0, requested: 0, live: 0, peak: 0 })
        };
    }
    struct Meter;
    #[global_allocator]
    static SYSTEM: Meter = Meter;
    pub fn read() -> Option<u64> {
        TOTAL.try_with(|n| n.get().calls).ok()
    }
    pub fn snapshot() -> Counts {
        TOTAL.with(Cell::get)
    }
    pub fn start() -> Counts {
        TOTAL.with(|n| {
            let mut before = n.get();
            before.peak = before.live;
            n.set(before);
            before
        })
    }
    // SAFETY: unchanged pointer and layout go to System on both allocation
    // and release. GlobalAlloc defaults also route realloc and zeroed via alloc.
    unsafe impl GlobalAlloc for Meter {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            // SAFETY: the caller supplies the nonzero, valid layout.
            let ptr = unsafe { System.alloc(layout) };
            if !ptr.is_null() {
                let _ = TOTAL.try_with(|n| {
                    let mut counts = n.get();
                    counts.calls = counts.calls.saturating_add(1);
                    counts.requested = counts.requested.saturating_add(layout.size() as u64);
                    counts.live = counts.live.saturating_add(layout.size() as i64);
                    counts.peak = counts.peak.max(counts.live);
                    n.set(counts);
                });
            }
            ptr
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            let _ = TOTAL.try_with(|n| {
                let mut counts = n.get();
                counts.live = counts.live.saturating_sub(layout.size() as i64);
                n.set(counts);
            });
            // SAFETY: alloc forwards this same block and layout unchanged.
            unsafe { System.dealloc(ptr, layout) }
        }
    }
}

#[derive(Serialize)]
struct Cycle {
    roles: usize,
    repetition: u8,
    fds_before: usize,
    fds_after: usize,
    allocations: u64,
    requested_bytes: u64,
    peak_growth_bytes: i64,
    states: performance::Lifecycle,
}

fn cycle(bytes: &[u8], roles: usize, repetition: u8) -> Cycle {
    let descriptors = || std::fs::read_dir("/proc/self/fd").unwrap().count();
    // Read /proc and retain the sample outside the metered interval.
    let fds_before = descriptors();
    let before = meter::start();
    let states =
        performance::owner_lifecycle(bytes, roles, || meter::snapshot().live - before.live)
            .unwrap();
    let after = meter::snapshot();
    Cycle {
        roles,
        repetition,
        fds_before,
        fds_after: descriptors(),
        allocations: after.calls - before.calls,
        requested_bytes: after.requested - before.requested,
        peak_growth_bytes: after.peak - before.live,
        states,
    }
}

fn complete(
    baseline: &[performance::Batch],
    owners: &[performance::OwnerBatch],
    schedule: performance::Schedule,
) -> bool {
    use performance::Path;
    let repetitions = usize::from(schedule.repetitions);
    if baseline.len() != 6 * repetitions || owners.len() != 12 * repetitions {
        return false;
    }
    for roles in [1, 10, 100] {
        for enabled in [false, true] {
            let n = baseline
                .iter()
                .filter(|r| {
                    r.instances == roles
                        && r.enabled == enabled
                        && r.samples == schedule.samples
                        && !r.wall_paced
                        && r.refusals == 0
                })
                .count();
            if n != repetitions {
                return false;
            }
        }
        let mut expected = None;
        for repetition in 0..schedule.repetitions {
            for route in [
                Path::Passive,
                Path::Reference,
                Path::Prepared,
                Path::Checked,
            ] {
                let Some(row) = owners
                    .iter()
                    .find(|r| r.roles == roles && r.repetition == repetition && r.route == route)
                else {
                    return false;
                };
                if row.samples != schedule.samples
                    || row.wall_paced
                    || row.skipped != 0
                    || row.duplicate != 0
                    || row.refusals != 0
                    || row.hot_model_loads != 0
                {
                    return false;
                }
                if route != Path::Passive
                    && (row.model_loads == 0
                        || row.shared_instances != roles
                        || row.owner_calls == 0
                        || expected.replace(row.trace).is_some_and(|d| d != row.trace))
                {
                    return false;
                }
            }
        }
    }
    true
}

#[test]
#[ignore = "requires the release measurement suite"]
fn decision_thread_uses_reserved_storage() {
    assert!(
        !cfg!(debug_assertions),
        "use the instrumented release binary"
    );
    let policy = measurement::policy();
    let schedule = performance::Schedule {
        wall_paced: false,
        ..Default::default()
    };
    let batches = performance::batches(&policy, schedule, meter::read, || false).unwrap();
    let bytes = measurement::frozen();
    let shared = performance::owner_batches(&bytes, schedule, meter::read, || false).unwrap();
    let coverage = complete(&batches, &shared, schedule);
    let mut cycles = Vec::with_capacity(3 * usize::from(schedule.repetitions));
    for roles in [1, 10, 100] {
        for repetition in 0..schedule.repetitions {
            cycles.push(cycle(&bytes, roles, repetition));
        }
    }
    let released = cycles.iter().all(|r| {
        let s = r.states;
        r.fds_before == r.fds_after
            && s.retired.live_bytes == 0
            && s.activated.deadlines == r.roles
            && s.replaced.deadlines == r.roles
            && s.activated.held_outputs > 0
            && s.replaced.held_outputs > 0
            && s.released.deadlines == 0
            && s.released.held_outputs == 0
            && s.activated.live_bytes > 0
            && s.replaced.live_bytes > 0
            && r.peak_growth_bytes >= s.prepared_replacement.live_bytes
    });
    let within = coverage
        && released
        && batches.iter().all(|b| b.allocation_count == Some(0))
        && shared
            .iter()
            .filter(|b| b.route == performance::Path::Prepared)
            .all(|b| {
                b.allocations == Some(0)
                    && b.release_allocations == Some(0)
                    && b.interruption_allocations == Some(0)
            });
    measurement::record(
        &json!({"profile":"release-allocations","policy":"frozen-angle-rate-target",
        "seed":measurement::SEED,"schedule":schedule,"batches":batches,"owners":shared,
        "schedule_and_traces_verified":coverage,"lifecycle_released":released,
        "lifecycle_scope":"Synchronous allocator payload deltas on the decision thread, separate from sample storage and process RSS. Deadlines count live schedules. Held outputs count nonzero torque.",
        "lifecycle":cycles,"allocation_budget_met":within}),
    );
    assert!(
        within,
        "one or more warm decisions allocated or lacked a meter"
    );
}
