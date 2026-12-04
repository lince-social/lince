//! The process's memory by what holds it (the memory audit, P-57), and freed heap memory given
//! back to the system after a burst of releases (P-58).
//!
//! [`audit`] (`--features measure`) samples from inside the process: the kernel's totals (`/proc/self/status`), resident
//! memory by mapping (`/proc/self/smaps`: the binary, the GPU driver, the other libraries, font
//! files, the allocator's main heap and its thread arenas, thread stacks, GPU buffers mapped,
//! shared memory, other anonymous mappings), the allocator's own count (glibc's `mallinfo2`: what
//! live allocations hold and what it keeps free in its arenas), the GPU memory by owner (the
//! Stage's ledger, render's DR-66) and by DRM client, what Content holds, and with
//! `--features heap-audit` the live heap by the thread that allocated it ([`crate::heap_audit`]).
//!
//! [`Trimmer`] is a thread that sleeps until told that a burst of memory was released (Content let
//! go of a hidden workspace's built items), waits for the burst to end, and asks the allocator to
//! give its free pages back to the system (`malloc_trim`): without it, what Content frees stays
//! resident in the allocator's arenas for reuse (P-56).

#[cfg(feature = "measure")]
mod audit;

use std::cell::Cell;
use std::rc::Rc;
#[cfg(feature = "measure")]
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
#[cfg(feature = "measure")]
use std::sync::{Arc, Mutex};
use std::time::Duration;
#[cfg(feature = "measure")]
use std::time::Instant;

use lince_content::world::{ShellEvent, World};

#[cfg(feature = "measure")]
pub use audit::{audit, brief, code_residency, rss_kib};

#[allow(
    unsafe_code,
    reason = "glibc's allocator, declared for its one call below (07 §3: FFI)"
)]
unsafe extern "C" {
    /// glibc: gives the free memory of every arena back to the system (the top of each heap, and
    /// the whole free pages inside it); 1 if it gave any.
    fn malloc_trim(pad: usize) -> i32;
}

/// One trim: when (ns since the epoch of `lince_wire::now_ns`), how long it took, resident memory
/// before and after (KiB).
#[cfg(feature = "measure")]
#[derive(Clone, Copy, Debug)]
pub struct Trim {
    pub at_ns: u64,
    pub took_us: u64,
    pub rss_before_kib: u64,
    pub rss_after_kib: u64,
}

#[cfg(feature = "measure")]
impl Trim {
    pub fn record(&self, t0_ns: u64) -> serde_json::Value {
        serde_json::json!({
            "at_ms": self.at_ns.saturating_sub(t0_ns) as f64 / 1e6,
            "took_ms": self.took_us as f64 / 1e3,
            "rss_before_kib": self.rss_before_kib,
            "rss_after_kib": self.rss_after_kib,
            "returned_kib": self.rss_before_kib.saturating_sub(self.rss_after_kib),
        })
    }
}

/// Asks the allocator to give its free pages back to the system, on the calling thread.
#[allow(
    unsafe_code,
    reason = "a plain FFI call into glibc's allocator (07 §3: unsafe only in the GPU layer and FFI)"
)]
fn give_back() {
    // SAFETY: glibc's `malloc_trim` takes a pad size, takes each arena's lock itself while it
    // trims that arena, and touches no memory a live allocation holds.
    let _ = unsafe { malloc_trim(0) };
}

/// [`give_back`] on the calling thread, timed, with resident memory before and after.
#[cfg(feature = "measure")]
pub fn trim_now() -> Trim {
    let at_ns = lince_wire::now_ns();
    let rss_before_kib = rss_kib();
    let t = Instant::now();
    give_back();
    let took_us = t.elapsed().as_micros() as u64;
    Trim {
        at_ns,
        took_us,
        rss_before_kib,
        rss_after_kib: rss_kib(),
    }
}

/// How long the pokes must have stopped before the trim runs: a few switches in a row (the user
/// flipping through workspaces) give one trim, which walks every arena once for all of them.
const QUIET: Duration = Duration::from_millis(250);

/// When Content's releases are checked after the canvas shows another workspace: once the items
/// it hid have outlived Content's grace (`RELEASE_GRACE_NS`) and been released.
const CHECK_AFTER_NS: u64 = lince_content::content::RELEASE_GRACE_NS + 300_000_000;

/// Items Content released since the last trim that make a burst worth a trim: a hidden
/// workspace's built items go by the dozen, while scrolling releases one card at a time.
pub const RELEASE_BURST: u64 = 16;

/// The trim thread: it sleeps until poked, waits until the pokes have stopped for [`QUIET`], then
/// trims once (P-58).
#[derive(Clone)]
pub struct Trimmer {
    tx: mpsc::Sender<()>,
    #[cfg(feature = "measure")]
    log: Arc<Mutex<Vec<Trim>>>,
    #[cfg(feature = "measure")]
    pokes: Arc<AtomicU64>,
}

impl Trimmer {
    /// Starts the thread; `lower` runs first on it (file and background work never compete with
    /// the frontend, `05n` §7).
    pub fn spawn(lower: Box<dyn FnOnce() + Send>) -> std::io::Result<Trimmer> {
        let (tx, rx) = mpsc::channel::<()>();
        #[cfg(feature = "measure")]
        let log: Arc<Mutex<Vec<Trim>>> = Arc::default();
        #[cfg(feature = "measure")]
        let kept = Arc::clone(&log);
        std::thread::Builder::new()
            .name("trim".into())
            .spawn(move || {
                lower();
                while rx.recv().is_ok() {
                    loop {
                        match rx.recv_timeout(QUIET) {
                            Ok(()) => continue,
                            Err(mpsc::RecvTimeoutError::Timeout) => break,
                            Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        }
                    }
                    #[cfg(feature = "measure")]
                    {
                        let t = trim_now();
                        if let Ok(mut log) = kept.lock() {
                            log.push(t);
                        }
                    }
                    #[cfg(not(feature = "measure"))]
                    give_back();
                }
            })?;
        Ok(Trimmer {
            tx,
            #[cfg(feature = "measure")]
            log,
            #[cfg(feature = "measure")]
            pokes: Arc::default(),
        })
    }

    /// A burst of memory was released: trim once it has ended.
    pub fn poke(&self) {
        #[cfg(feature = "measure")]
        self.pokes.fetch_add(1, Ordering::Relaxed);
        let _ = self.tx.send(());
    }

    /// The trims so far.
    #[cfg(feature = "measure")]
    pub fn log(&self) -> Vec<Trim> {
        self.log.lock().map(|l| l.clone()).unwrap_or_default()
    }

    /// How many times it was poked.
    #[cfg(feature = "measure")]
    pub fn pokes(&self) -> u64 {
        self.pokes.load(Ordering::Relaxed)
    }
}

/// When the start-up's own garbage is given back: once the saved scene is shown, the Cell has
/// answered and the layout has settled (about 3 s on the development scene), with room to spare.
const START_TRIM_NS: u64 = 8_000_000_000;

/// Pokes `trimmer` once after the start-up ([`START_TRIM_NS`]) and whenever [`RELEASE_BURST`]
/// items or more were released since the last poke (a hidden workspace's built items, P-56). The
/// releases are checked [`CHECK_AFTER_NS`] after the canvas shows another workspace (Content's
/// release turn may run no component code, so no turn-end hook sees it) and after a turn of component code
/// that released items (items removed) — always later, never in the turn itself: a trim during the
/// rebuild that follows a switch back made a frame late (P-58).
pub fn watch_releases(w: &mut World, trimmer: Trimmer) {
    let started = trimmer.clone();
    w.after(START_TRIM_NS, move |_: &mut World| started.poke());
    let seen = Rc::new(Cell::new(w.stats.items_released));
    let pending: Rc<Cell<Option<lince_content::world::TimerId>>> = Rc::new(Cell::new(None));
    let check = {
        let (seen, pending) = (Rc::clone(&seen), Rc::clone(&pending));
        Rc::new(move |w: &mut World| {
            pending.set(None);
            let n = w.stats.items_released;
            if n >= seen.get() + RELEASE_BURST {
                seen.set(n);
                trimmer.poke();
            }
        })
    };
    let schedule = {
        let pending = Rc::clone(&pending);
        Rc::new(move |w: &mut World| {
            if let Some(id) = pending.take() {
                w.cancel_timer(id);
            }
            let check = Rc::clone(&check);
            pending.set(Some(w.after(CHECK_AFTER_NS, move |w: &mut World| check(w))));
        })
    };
    let at_turn_end = Rc::clone(&schedule);
    w.on_turn_end(Rc::new(move |w: &mut World| {
        if w.stats.items_released >= seen.get() + RELEASE_BURST && pending.get().is_none() {
            at_turn_end(w);
        }
    }));
    w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| {
        if let ShellEvent::WorkspaceShown { .. } = ev {
            schedule(w);
        }
    }));
}

#[cfg(all(test, feature = "measure"))]
mod tests {
    use super::*;

    #[test]
    fn a_trim_runs_and_reports() {
        let blocks: Vec<Vec<u8>> = (0..256).map(|i| vec![i as u8; 16 << 10]).collect();
        drop(blocks);
        let t = trim_now();
        assert!(t.rss_before_kib > 0 && t.rss_after_kib > 0);
        assert!(t.at_ns > 0);
    }

    #[test]
    fn the_trimmer_waits_for_the_burst_to_end_and_trims_once() {
        let trimmer = Trimmer::spawn(Box::new(|| {})).expect("thread");
        for _ in 0..5 {
            trimmer.poke();
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(
            trimmer.log().is_empty(),
            "no trim while the pokes keep coming"
        );
        std::thread::sleep(QUIET + Duration::from_millis(600));
        assert_eq!(trimmer.log().len(), 1, "one trim for the whole burst");
        assert_eq!(trimmer.pokes(), 5);
    }
}
