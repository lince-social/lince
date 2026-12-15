//! Process-wide counters for an isolated, single-workload measurement build.
//! No identities, arguments, weights, effects or paths leave the host.
use std::{sync::atomic::{AtomicU64, Ordering}, time::Instant};

static WRITES: AtomicU64 = AtomicU64::new(0);
static HITS: AtomicU64 = AtomicU64::new(0);
static LOADS: AtomicU64 = AtomicU64::new(0);
static CALLS: AtomicU64 = AtomicU64::new(0);
static QUEUE: AtomicU64 = AtomicU64::new(0);
static LEASE: AtomicU64 = AtomicU64::new(0);
static INFER: AtomicU64 = AtomicU64::new(0);
static COPIED: AtomicU64 = AtomicU64::new(0);

fn add(clock:&AtomicU64, start:Instant) {
    clock.fetch_add(start.elapsed().as_nanos().min(u64::MAX as u128) as u64, Ordering::Relaxed);
}

pub(super) fn persisted() {
    WRITES.fetch_add(1,Ordering::Relaxed);
}

pub(super) fn dequeued(start:Instant) {
    add(&QUEUE,start);
}

pub(super) fn leased(start:Instant,hit:bool) {
    add(&LEASE,start);
    (if hit { &HITS } else { &LOADS }).fetch_add(1,Ordering::Relaxed);
}

pub(super) fn inferred(start:Instant,copied:usize) {
    add(&INFER,start);
    CALLS.fetch_add(1,Ordering::Relaxed);
    COPIED.fetch_add(copied as u64,Ordering::Relaxed);
}

pub fn snapshot() -> [u64;8] {
    [&WRITES,&HITS,&LOADS,&CALLS,&QUEUE,&LEASE,&INFER,&COPIED].map(|n|n.load(Ordering::Relaxed))
}

pub fn since(before:[u64;8])->serde_json::Value {
    let mut delta=snapshot();
    for (x,b) in delta.iter_mut().zip(before) { *x=x.wrapping_sub(b); }
    let [writes,hits,loads,calls,queue,lease,infer,copied]=delta;
    serde_json::json!({
        "durable_archive_writes":writes,"model_cache_hits":hits,"model_loads":loads,
        "numerical_calls":calls,"blocking_queue_ns":queue,"lease_ns":lease,
        "inference_ns":infer,"explicit_memory_copy_bytes":copied
    })
}
