//! The allocator belongs only to this instrumented test executable.
mod measurement;
use lince_laboratory::geist::learning::performance;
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
    thread_local! {
        static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
    }
    struct Meter;
    #[global_allocator]
    static SYSTEM: Meter = Meter;
    pub fn read() -> Option<u64> {
        ALLOCATIONS.try_with(Cell::get).ok()
    }
    // SAFETY: unchanged pointer and layout go to System on both allocation
    // and release. GlobalAlloc defaults also route realloc and zeroed via alloc.
    unsafe impl GlobalAlloc for Meter {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let _ = ALLOCATIONS.try_with(|n| n.set(n.get().saturating_add(1)));
            // SAFETY: the caller supplies the nonzero, valid layout.
            unsafe { System.alloc(layout) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            // SAFETY: alloc forwards this same block and layout unchanged.
            unsafe { System.dealloc(ptr, layout) }
        }
    }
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
    let shared = performance::owner_batches(&measurement::frozen(), schedule, meter::read, || false).unwrap();
    let within = batches.iter().all(|b| b.allocation_count == Some(0))
        && shared.iter().filter(|b| b.route == performance::Path::Prepared).all(|b|
            b.allocations == Some(0) && b.release_allocations == Some(0) && b.interruption_allocations == Some(0));
    measurement::record(
        &json!({"profile":"release-allocations","policy":"frozen-angle-rate-target",
        "seed":measurement::SEED,"schedule":schedule,"batches":batches,"owners":shared,"allocation_budget_met":within}),
    );
    assert!(
        within,
        "one or more warm decisions allocated or lacked a meter"
    );
}
