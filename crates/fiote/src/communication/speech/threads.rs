//! Compute threads for speech that exist only around their use (the owner's decision of 27
//! November: no idle threads the desktop does not need at rest).
//!
//! A recognizer used to build its rayon pool when it was made: four `fiote-recognition` threads
//! and four `fiote-speech` threads at every Cell open, for a Cell that may never hear a word.
//! [`Threads`] builds the pool on its first use and drops it again:
//!
//! - when the recognizer unloads ([`Threads::release`]);
//! - after [`IDLE`] without a use, by a one-shot timer armed when a use ends. At most one timer is
//!   pending, and it goes on only while there is a pool to watch, so nothing is timed at rest.
//!
//! Only the threads go. A loaded model stays loaded: its own unloading is unchanged (it is a
//! separate choice, since the next use would pay the cold load again), and a model does not
//! depend on which threads run it. The next use builds new threads, which costs about what
//! starting four threads costs, against a recognition of hundreds of milliseconds.
//!
//! A pool in use is never dropped. A [`Lease`] holds the pool for as long as work runs on it;
//! what the timer and `release` drop is the recognizer's own handle, and rayon ends a pool's
//! threads when its last handle is gone and their current work is done.

use std::{
    ops::Deref,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// How long a pool's threads stay after their last use.
const IDLE: Duration = Duration::from_secs(30);

/// A rayon pool that is built when first used and dropped when idle.
#[derive(Clone)]
pub(super) struct Threads {
    count: usize,
    name: &'static str,
    /// The runtime the recognizer was made on, to time the idle period when a use ends on a
    /// thread that belongs to no runtime (a rayon thread). `None` when it was made outside a
    /// runtime: a use that also ends outside one arms no timer, and the pool then stays until
    /// [`Threads::release`], as it did before.
    timer: Option<tokio::runtime::Handle>,
    slot: Arc<Mutex<Slot>>,
}

#[derive(Default)]
struct Slot {
    pool: Option<Arc<rayon::ThreadPool>>,
    /// When a use last began or ended.
    used: Option<Instant>,
    /// Whether an idle timer is pending.
    armed: bool,
}

/// Nothing runs under this lock but the few lines of this file, so a poisoned lock still holds a
/// whole value.
fn lock(slot: &Mutex<Slot>) -> MutexGuard<'_, Slot> {
    slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Threads {
    /// `count` threads named `{name}-{index}`, none of them started yet.
    pub(super) fn new(count: usize, name: &'static str) -> Self {
        Self {
            count,
            name,
            timer: tokio::runtime::Handle::try_current().ok(),
            slot: Arc::default(),
        }
    }

    /// The pool for one use, built now when there is none. It fails only when the system refuses
    /// a thread.
    pub(super) fn lease(&self) -> Result<Lease, String> {
        let mut slot = lock(&self.slot);
        let pool = match &slot.pool {
            Some(pool) => Arc::clone(pool),
            None => {
                let name = self.name;
                let pool = Arc::new(
                    rayon::ThreadPoolBuilder::new()
                        .num_threads(self.count)
                        .thread_name(move |index| format!("{name}-{index}"))
                        .build()
                        .map_err(|error| error.to_string())?,
                );
                slot.pool = Some(Arc::clone(&pool));
                pool
            }
        };
        slot.used = Some(Instant::now());
        drop(slot);
        Ok(Lease {
            pool,
            threads: self.clone(),
        })
    }

    /// Drops the pool now. Its threads end when the work they run is done (a [`Lease`] in use
    /// keeps them until then), and the next use builds new ones.
    pub(super) fn release(&self) {
        lock(&self.slot).pool = None;
    }

    /// A use ended: the idle period starts again, and its timer is armed unless one is pending.
    fn used(&self) {
        let handle = tokio::runtime::Handle::try_current()
            .ok()
            .or_else(|| self.timer.clone());
        {
            let mut slot = lock(&self.slot);
            slot.used = Some(Instant::now());
            // No timer without a pool to watch (it was released meanwhile), never a second one,
            // and none without a runtime to time it.
            if slot.pool.is_none() || slot.armed || handle.is_none() {
                return;
            }
            slot.armed = true;
        }
        let Some(handle) = handle else { return };
        // The timer holds the pool's slot weakly, so it never keeps a recognizer alive. If its
        // runtime ends before it does, `armed` stays set and no later timer starts: the pool
        // then stays until `release`, as it did before this file.
        let slot = Arc::downgrade(&self.slot);
        handle.spawn(async move {
            let mut wait = IDLE;
            loop {
                tokio::time::sleep(wait).await;
                let next = slot.upgrade().and_then(|slot| idle_check(&slot));
                match next {
                    Some(next) => wait = next,
                    None => return,
                }
            }
        });
    }
}

/// The idle timer's look at the pool: how long to wait before the next look, or `None` when the
/// timer is done (the pool was dropped here or elsewhere), in which case it is no longer armed.
fn idle_check(slot: &Mutex<Slot>) -> Option<Duration> {
    let mut slot = lock(slot);
    let Some(pool) = &slot.pool else {
        slot.armed = false;
        return None;
    };
    // A lease holds a second handle: work is running, so look again a whole period later.
    if Arc::strong_count(pool) > 1 {
        return Some(IDLE);
    }
    let idle_for = slot.used.map_or(IDLE, |at| at.elapsed());
    if idle_for < IDLE {
        return Some(IDLE - idle_for);
    }
    // Idle for the whole period: the threads go. Dropping a rayon pool only tells its threads to
    // end; it waits for none of them.
    slot.pool = None;
    slot.armed = false;
    None
}

/// A pool held for one use. Dropping it ends the use.
pub(super) struct Lease {
    pool: Arc<rayon::ThreadPool>,
    threads: Threads,
}

impl Deref for Lease {
    type Target = rayon::ThreadPool;

    fn deref(&self) -> &rayon::ThreadPool {
        &self.pool
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.threads.used();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool(threads: &Threads) -> Option<Arc<rayon::ThreadPool>> {
        lock(&threads.slot).pool.clone()
    }

    #[test]
    fn threads_are_built_by_the_first_use_and_dropped_by_release() {
        let threads = Threads::new(2, "fiote-threads-test");
        assert!(pool(&threads).is_none(), "none before a use");
        let lease = threads.lease().unwrap();
        assert_eq!(lease.current_num_threads(), 2);
        let ran_on = lease.install(|| std::thread::current().name().map(str::to_owned));
        assert!(
            ran_on
                .as_deref()
                .is_some_and(|name| name.starts_with("fiote-threads-test-")),
            "work runs on the pool's named threads: {ran_on:?}"
        );
        let first = pool(&threads).expect("built by the use");
        drop(lease);
        // A second use takes the same pool.
        let again = threads.lease().unwrap();
        assert!(Arc::ptr_eq(&first, &pool(&threads).unwrap()));
        // Released while in use: the lease still works, and the next use builds a new pool.
        threads.release();
        assert!(pool(&threads).is_none());
        assert_eq!(again.install(|| 7), 7);
        drop(again);
        let rebuilt = threads.lease().unwrap();
        assert!(!Arc::ptr_eq(&first, &pool(&threads).unwrap()));
        assert_eq!(rebuilt.install(|| 8), 8);
    }

    #[test]
    fn the_idle_look_keeps_a_pool_in_use_and_drops_one_idle_for_the_period() {
        let threads = Threads::new(1, "fiote-threads-idle-test");
        let lease = threads.lease().unwrap();
        // In use: a whole period more, whatever the last use's time says.
        lock(&threads.slot).used = Instant::now().checked_sub(IDLE * 2);
        assert_eq!(idle_check(&threads.slot), Some(IDLE));
        drop(lease);
        // Just used: what is left of the period.
        let left = idle_check(&threads.slot).expect("still waiting");
        assert!(left <= IDLE && left > IDLE - Duration::from_secs(5), "{left:?}");
        assert!(pool(&threads).is_some());
        // Idle for the period: dropped, and the timer is done and no longer armed.
        {
            let mut slot = lock(&threads.slot);
            slot.used = Instant::now().checked_sub(IDLE);
            slot.armed = true;
        }
        assert_eq!(idle_check(&threads.slot), None);
        assert!(pool(&threads).is_none());
        assert!(!lock(&threads.slot).armed);
        // A timer that wakes after a release is done too.
        lock(&threads.slot).armed = true;
        assert_eq!(idle_check(&threads.slot), None);
        assert!(!lock(&threads.slot).armed);
    }
}
