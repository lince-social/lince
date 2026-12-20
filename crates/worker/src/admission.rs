//! Admission (E1, R0541): memory and cores are reserved before a worker is dispatched, and given
//! back when its lease is dropped — after the worker has ended, never before.
//!
//! [`Lease`] is the seam: the frame-adjacent pool of stage 018 mints leases with [`Lease::new`]
//! and its own release; [`Budget`] is a plain pool for callers outside it (the Laboratory, the
//! tests).

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use crate::limits::{Limits, MIB};

/// Memory and cores held for one worker.
pub struct Lease {
    memory: u64,
    cores: u32,
    release: Option<Box<dyn FnOnce() + Send>>,
}

impl Lease {
    /// A lease of `memory` bytes and `cores` cores; `release` runs once, when it is dropped.
    pub fn new(memory: u64, cores: u32, release: impl FnOnce() + Send + 'static) -> Lease {
        Lease {
            memory,
            cores,
            release: Some(Box::new(release)),
        }
    }

    pub fn memory(&self) -> u64 {
        self.memory
    }

    pub fn cores(&self) -> u32 {
        self.cores
    }

    /// Whether it holds at least what `limits` let a worker use.
    pub fn covers(&self, limits: &Limits) -> bool {
        self.memory >= limits.memory && self.cores >= limits.cores
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(release) = self.release.take() {
            release();
        }
    }
}

impl fmt::Debug for Lease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Lease")
            .field("memory", &self.memory)
            .field("cores", &self.cores)
            .field("held", &self.release.is_some())
            .finish()
    }
}

/// What is free in a pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Free {
    pub memory: u64,
    pub cores: u32,
}

/// A pool of memory and cores that leases are reserved from.
#[derive(Clone, Debug)]
pub struct Budget {
    free: Arc<Mutex<Free>>,
}

impl Budget {
    pub fn new(memory: u64, cores: u32) -> Budget {
        Budget {
            free: Arc::new(Mutex::new(Free { memory, cores })),
        }
    }

    /// A lease covering `limits`, or why not: the pool is not grown and nothing is evicted.
    pub fn reserve(&self, limits: &Limits) -> Result<Lease, Saturated> {
        let mut free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        if free.memory < limits.memory || free.cores < limits.cores {
            return Err(Saturated {
                wanted: Free {
                    memory: limits.memory,
                    cores: limits.cores,
                },
                free: *free,
            });
        }
        free.memory -= limits.memory;
        free.cores -= limits.cores;
        let pool = Arc::clone(&self.free);
        let (memory, cores) = (limits.memory, limits.cores);
        Ok(Lease::new(memory, cores, move || {
            let mut free = pool.lock().unwrap_or_else(PoisonError::into_inner);
            free.memory += memory;
            free.cores += cores;
        }))
    }

    pub fn free(&self) -> Free {
        *self.free.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A reservation the pool could not cover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Saturated {
    pub wanted: Free,
    pub free: Free,
}

impl fmt::Display for Saturated {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let resource = match (
            self.wanted.memory > self.free.memory,
            self.wanted.cores > self.free.cores,
        ) {
            (true, true) => "memory and core limits",
            (true, false) => "memory limit",
            (false, true) => "core limit",
            (false, false) => "reservation",
        };
        let size = |bytes: u64| {
            if bytes.is_multiple_of(MIB) {
                format!("{} MiB", bytes / MIB)
            } else {
                format!("{bytes} bytes")
            }
        };
        write!(
            f,
            "the worker pool is full ({resource}): {} and {} core(s) wanted, {} and {} core(s) free",
            size(self.wanted.memory),
            self.wanted.cores,
            size(self.free.memory),
            self.free.cores
        )
    }
}

impl std::error::Error for Saturated {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn admission_checks_both_edges_before_a_worker_can_start() {
        let cap = 64 * MIB;
        let pool = Budget::new(cap, 2);
        let before = pool.free();
        let limits = Limits {
            memory: cap,
            cores: 2,
            processes: 8,
            wall: std::time::Duration::from_secs(30),
        };
        let refused = pool.reserve(&Limits { memory: cap + 1, ..limits }).unwrap_err();
        assert!(refused.to_string().contains("memory limit"));
        assert!(refused.to_string().contains(&format!("{} bytes", cap + 1)));
        assert_eq!(pool.free(), before);
        let over = pool.reserve(&Limits { cores: 3, ..limits }).unwrap_err();
        assert!(over.to_string().contains("core limit"));
        assert_eq!(pool.free(), before);

        // An unrelated reservation stays usable while another is refused.
        let held = pool.reserve(&Limits { memory: cap - 1, cores: 1, ..limits }).unwrap();
        assert_eq!(pool.free(), Free { memory: 1, cores: 1 });
        let refused = pool.reserve(&limits).unwrap_err();
        assert!(refused.to_string().contains("memory and core limits"));
        let last = pool.reserve(&Limits { memory: 1, cores: 1, ..limits }).unwrap();
        assert_eq!(pool.free(), Free { memory: 0, cores: 0 });
        drop(last);
        assert_eq!(pool.free(), Free { memory: 1, cores: 1 });
        drop(held);
        assert_eq!(pool.free(), before);
        let exact = pool.reserve(&limits).unwrap();
        assert_eq!(pool.free(), Free { memory: 0, cores: 0 });
        drop(exact);
        assert_eq!(pool.free(), before);
    }

    #[test]
    fn a_lease_is_reserved_before_dispatch_and_given_back_when_dropped() {
        let budget = Budget::new(512 * MIB, 2);
        let limits = Limits {
            memory: 256 * MIB,
            cores: 1,
            processes: 4,
            wall: Duration::from_secs(1),
        };
        let a = budget.reserve(&limits).expect("first");
        let b = budget.reserve(&limits).expect("second");
        assert!(a.covers(&limits));
        let full = budget.reserve(&limits).expect_err("the pool is full");
        assert_eq!(
            full.free,
            Free {
                memory: 0,
                cores: 0
            }
        );
        drop(a);
        assert_eq!(
            budget.free(),
            Free {
                memory: 256 * MIB,
                cores: 1
            }
        );
        drop(b);
        assert_eq!(
            budget.free(),
            Free {
                memory: 512 * MIB,
                cores: 2
            }
        );
    }
}
