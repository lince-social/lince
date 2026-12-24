use std::{
    ops::Deref,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

const IDLE: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub(super) struct Threads {
    count: usize,
    name: &'static str,
    timer: Option<tokio::runtime::Handle>,
    slot: Arc<Mutex<Slot>>,
}

#[derive(Default)]
struct Slot {
    pool: Option<Arc<rayon::ThreadPool>>,
    used: Option<Instant>,
    armed: bool,
}

fn lock(slot: &Mutex<Slot>) -> MutexGuard<'_, Slot> {
    slot.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Threads {
    pub(super) fn new(count: usize, name: &'static str) -> Self {
        Self {
            count,
            name,
            timer: tokio::runtime::Handle::try_current().ok(),
            slot: Arc::default(),
        }
    }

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

    pub(super) fn release(&self) {
        lock(&self.slot).pool = None;
    }

    fn used(&self) {
        let handle = tokio::runtime::Handle::try_current()
            .ok()
            .or_else(|| self.timer.clone());
        {
            let mut slot = lock(&self.slot);
            slot.used = Some(Instant::now());
            if slot.pool.is_none() || slot.armed || handle.is_none() {
                return;
            }
            slot.armed = true;
        }
        let Some(handle) = handle else { return };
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

fn idle_check(slot: &Mutex<Slot>) -> Option<Duration> {
    let mut slot = lock(slot);
    let Some(pool) = &slot.pool else {
        slot.armed = false;
        return None;
    };
    if Arc::strong_count(pool) > 1 {
        return Some(IDLE);
    }
    let idle_for = slot.used.map_or(IDLE, |at| at.elapsed());
    if idle_for < IDLE {
        return Some(IDLE - idle_for);
    }
    slot.pool = None;
    slot.armed = false;
    None
}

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
        let again = threads.lease().unwrap();
        assert!(Arc::ptr_eq(&first, &pool(&threads).unwrap()));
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
        lock(&threads.slot).used = Instant::now().checked_sub(IDLE * 2);
        assert_eq!(idle_check(&threads.slot), Some(IDLE));
        drop(lease);
        let left = idle_check(&threads.slot).expect("still waiting");
        assert!(
            left <= IDLE && left > IDLE - Duration::from_secs(5),
            "{left:?}"
        );
        assert!(pool(&threads).is_some());
        {
            let mut slot = lock(&threads.slot);
            slot.used = Instant::now().checked_sub(IDLE);
            slot.armed = true;
        }
        assert_eq!(idle_check(&threads.slot), None);
        assert!(pool(&threads).is_none());
        assert!(!lock(&threads.slot).armed);
        lock(&threads.slot).armed = true;
        assert_eq!(idle_check(&threads.slot), None);
        assert!(!lock(&threads.slot).armed);
    }
}
