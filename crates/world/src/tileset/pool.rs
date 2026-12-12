//! The one admitted pool of frame-adjacent jobs (M8.R3): decoding, building and staging uploads
//! of representations share a fixed set of workers, admitted in the order of R0503.
//!
//! - **Classes**, strictly in order: direct edits and selection, support near active bodies,
//!   visible coarse coverage, refinement, then science. The last worker is kept for the first two
//!   classes, so a long refinement or study never makes an edit wait for a worker.
//! - **Fair turns** inside a class: each kind of job (mesh, height, texture, upload, other) takes
//!   its turn, so a burst of texture decodes cannot starve mesh decodes of the same class; within
//!   a kind the highest priority goes first, then the oldest.
//! - **Separate caps** (R0503): workers, queued jobs, decoded bytes in flight and upload bytes a
//!   frame. An upload job is admitted only while its bytes fit what is left of the frame's upload
//!   budget ([`Pool::begin_frame`] refills it).
//! - **Work keys** (R0504) combine layer, tile, revision and purpose: an identical request is
//!   coalesced (keeping the higher class and priority), a cancelled queued job is removed, and a
//!   running one is marked so its result is dropped — a stale result never publishes.
//!
//! [`Pool`] is the admission alone (pure, for tests and for any runner); [`Workers`] runs it on
//! threads — the only threads this crate starts — and [`shared`] is the process's one pool.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::Instant;

/// Admission classes of R0503, most urgent first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Class {
    Edit,
    Support,
    Coarse,
    Refine,
    Science,
}

impl Class {
    pub const ALL: [Class; 5] = [
        Class::Edit,
        Class::Support,
        Class::Coarse,
        Class::Refine,
        Class::Science,
    ];

    const fn index(self) -> usize {
        self as usize
    }

    /// Whether the worker kept back may run it.
    const fn urgent(self) -> bool {
        matches!(self, Class::Edit | Class::Support)
    }
}

/// What a job does, for fair turns inside a class.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Mesh,
    Height,
    Texture,
    Upload,
    Other,
}

impl Kind {
    const COUNT: usize = 5;

    const fn index(self) -> usize {
        self as usize
    }
}

/// What a job is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Purpose {
    /// A product made from its source.
    Build,
    /// A product read from its byte form.
    Decode,
    /// A product staged for the GPU.
    Upload,
    Other,
}

/// The identity of a piece of work: identical requests are one job.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WorkKey {
    pub layer: u32,
    pub tile: u64,
    pub revision: u64,
    pub purpose: Purpose,
}

/// A request for admission.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ticket {
    pub key: WorkKey,
    pub class: Class,
    pub kind: Kind,
    /// Higher first within a class and kind (projected error in pixels, for refinement).
    pub priority: f32,
    /// Bytes the job's result holds while it is in flight.
    pub decoded_bytes: usize,
    /// Bytes it stages for upload (upload jobs).
    pub upload_bytes: usize,
}

/// The pool's caps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub workers: usize,
    pub queued: usize,
    pub decoded_bytes: usize,
    pub upload_bytes_per_frame: usize,
}

impl Default for Limits {
    /// Two workers (almost-free work beside the desktop), 512 queued jobs, 64 MiB decoded in
    /// flight and 8 MiB of uploads a frame.
    fn default() -> Limits {
        Limits {
            workers: 2,
            queued: 512,
            decoded_bytes: 64 << 20,
            upload_bytes_per_frame: 8 << 20,
        }
    }
}

/// What [`Pool::submit`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Submitted {
    Queued,
    /// The same key was queued or running: one job serves both.
    Coalesced,
    /// The queue is full.
    Refused,
}

/// Counters since the pool started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoolStats {
    pub submitted: u64,
    pub coalesced: u64,
    pub refused: u64,
    pub admitted: u64,
    pub finished: u64,
    /// Results dropped because their job was cancelled while it ran.
    pub dropped: u64,
    pub cancelled: u64,
    /// Admitted per class, in [`Class::ALL`] order.
    pub by_class: [u64; 5],
    /// Upload bytes admitted.
    pub upload_bytes: u64,
    /// The most jobs running at once.
    pub peak_running: usize,
    pub peak_decoded_bytes: usize,
    pub peak_upload_bytes: usize,
    pub pool_decodes: u64,
    pub pool_uploads: u64,
    pub support_jobs: u64,
}

#[derive(Clone, Copy, Debug)]
struct Queued {
    ticket: Ticket,
    seq: u64,
}

#[derive(Clone, Copy, Debug)]
struct Running {
    decoded_bytes: usize,
    cancelled: bool,
}

/// An admitted job.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Admitted {
    pub key: WorkKey,
    pub class: Class,
    pub kind: Kind,
}

/// Admission: queues per class and kind, the running set and the caps.
#[derive(Clone, Debug)]
pub struct Pool {
    limits: Limits,
    queues: Vec<Vec<Queued>>,
    turn: [usize; 5],
    queued: HashMap<WorkKey, (Class, Kind)>,
    running: HashMap<WorkKey, Running>,
    in_flight_bytes: usize,
    upload_left: usize,
    seq: u64,
    pub stats: PoolStats,
}

impl Pool {
    pub fn new(limits: Limits) -> Pool {
        let limits = Limits {
            workers: limits.workers.max(1),
            ..limits
        };
        Pool {
            limits,
            queues: vec![Vec::new(); Class::ALL.len() * Kind::COUNT],
            turn: [0; 5],
            queued: HashMap::new(),
            running: HashMap::new(),
            in_flight_bytes: 0,
            upload_left: limits.upload_bytes_per_frame,
            seq: 0,
            stats: PoolStats::default(),
        }
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    fn slot(class: Class, kind: Kind) -> usize {
        class.index() * Kind::COUNT + kind.index()
    }

    /// Asks for a job.
    pub fn submit(&mut self, ticket: Ticket) -> Submitted {
        self.stats.submitted += 1;
        if ticket.upload_bytes > self.limits.upload_bytes_per_frame {
            self.stats.refused += 1;
            return Submitted::Refused;
        }
        if let Some(r) = self.running.get_mut(&ticket.key) {
            // Asked again while it runs: one job serves both, even one cancelled a moment ago.
            r.cancelled = false;
            self.stats.coalesced += 1;
            return Submitted::Coalesced;
        }
        if let Some(&(class, kind)) = self.queued.get(&ticket.key) {
            self.stats.coalesced += 1;
            let q = &mut self.queues[Pool::slot(class, kind)];
            let Some(at) = q.iter().position(|e| e.ticket.key == ticket.key) else {
                return Submitted::Coalesced;
            };
            if ticket.class < class {
                // Move it to the more urgent class, keeping its age.
                let mut e = q.swap_remove(at);
                e.ticket.class = ticket.class;
                e.ticket.priority = e.ticket.priority.max(ticket.priority);
                self.queues[Pool::slot(ticket.class, kind)].push(e);
                self.queued.insert(ticket.key, (ticket.class, kind));
            } else {
                q[at].ticket.priority = q[at].ticket.priority.max(ticket.priority);
            }
            return Submitted::Coalesced;
        }
        if self.queued.len() >= self.limits.queued {
            self.stats.refused += 1;
            return Submitted::Refused;
        }
        self.seq += 1;
        self.queues[Pool::slot(ticket.class, ticket.kind)].push(Queued {
            ticket,
            seq: self.seq,
        });
        self.queued.insert(ticket.key, (ticket.class, ticket.kind));
        Submitted::Queued
    }

    /// Cancels a job: removed if queued, its result dropped if running. Whether it was known.
    pub fn cancel(&mut self, key: &WorkKey) -> bool {
        if let Some((class, kind)) = self.queued.remove(key) {
            self.queues[Pool::slot(class, kind)].retain(|e| e.ticket.key != *key);
            self.stats.cancelled += 1;
            return true;
        }
        if let Some(r) = self.running.get_mut(key)
            && !r.cancelled
        {
            r.cancelled = true;
            self.stats.cancelled += 1;
            return true;
        }
        false
    }

    /// Cancels every queued or running job whose key `keep` refuses. How many.
    pub fn retain(&mut self, mut keep: impl FnMut(&WorkKey) -> bool) -> usize {
        let doomed: Vec<WorkKey> = self
            .queued
            .keys()
            .chain(self.running.keys())
            .copied()
            .filter(|k| !keep(k))
            .collect();
        doomed.iter().filter(|k| self.cancel(k)).count()
    }

    /// Refills the frame's upload budget.
    pub fn begin_frame(&mut self) {
        self.upload_left = self.limits.upload_bytes_per_frame;
    }

    pub fn running(&self) -> usize {
        self.running.len()
    }

    pub fn queued(&self) -> usize {
        self.queued.len()
    }

    /// Nothing queued and nothing running.
    pub fn idle(&self) -> bool {
        self.queued.is_empty() && self.running.is_empty()
    }

    /// Whether `key` is queued or running (and not cancelled).
    pub fn pending(&self, key: &WorkKey) -> bool {
        self.queued.contains_key(key) || self.running.get(key).is_some_and(|r| !r.cancelled)
    }

    /// Decoded bytes of the running jobs.
    pub fn in_flight_bytes(&self) -> usize {
        self.in_flight_bytes
    }

    /// The next job to run, if a worker and the caps allow one.
    pub fn admit(&mut self) -> Option<Admitted> {
        let busy = self.running.len();
        if busy >= self.limits.workers {
            return None;
        }
        let last_worker = busy + 1 == self.limits.workers && self.limits.workers > 1;
        for class in Class::ALL {
            if last_worker && !class.urgent() {
                return None;
            }
            for step in 0..Kind::COUNT {
                let k = (self.turn[class.index()] + step) % Kind::COUNT;
                let slot = class.index() * Kind::COUNT + k;
                let Some(at) = self.pick(slot) else {
                    continue;
                };
                let t = self.queues[slot][at].ticket;
                let bytes_ok = self.in_flight_bytes == 0
                    || self.in_flight_bytes + t.decoded_bytes <= self.limits.decoded_bytes;
                let upload_ok = t.upload_bytes <= self.upload_left;
                if !bytes_ok || !upload_ok {
                    continue;
                }
                self.queues[slot].swap_remove(at);
                self.queued.remove(&t.key);
                self.turn[class.index()] = (k + 1) % Kind::COUNT;
                self.upload_left = self.upload_left.saturating_sub(t.upload_bytes);
                self.in_flight_bytes += t.decoded_bytes;
                self.running.insert(
                    t.key,
                    Running {
                        decoded_bytes: t.decoded_bytes,
                        cancelled: false,
                    },
                );
                self.stats.peak_decoded_bytes =
                    self.stats.peak_decoded_bytes.max(self.in_flight_bytes);
                self.stats.peak_upload_bytes = self
                    .stats
                    .peak_upload_bytes
                    .max(self.limits.upload_bytes_per_frame - self.upload_left);
                self.stats.admitted += 1;
                self.stats.by_class[t.class.index()] += 1;
                self.stats.upload_bytes += t.upload_bytes as u64;
                self.stats.peak_running = self.stats.peak_running.max(self.running.len());
                return Some(Admitted {
                    key: t.key,
                    class: t.class,
                    kind: t.kind,
                });
            }
        }
        None
    }

    /// The highest priority, then oldest, entry of a queue.
    fn pick(&self, slot: usize) -> Option<usize> {
        let q = &self.queues[slot];
        let mut best: Option<(usize, f32, u64)> = None;
        for (i, e) in q.iter().enumerate() {
            let better = match best {
                None => true,
                Some((_, p, s)) => e.ticket.priority > p || (e.ticket.priority == p && e.seq < s),
            };
            if better {
                best = Some((i, e.ticket.priority, e.seq));
            }
        }
        best.map(|b| b.0)
    }

    /// A running job ended. Whether its result may publish (false once it was cancelled).
    pub fn finish(&mut self, key: &WorkKey) -> bool {
        let Some(r) = self.running.remove(key) else {
            return false;
        };
        self.in_flight_bytes = self.in_flight_bytes.saturating_sub(r.decoded_bytes);
        self.stats.finished += 1;
        if r.cancelled {
            self.stats.dropped += 1;
        }
        !r.cancelled
    }
}

/// A running job's view of its own cancellation.
#[derive(Clone, Debug)]
pub struct Job {
    pub key: WorkKey,
    pub class: Class,
    cancelled: Arc<AtomicBool>,
}

impl Job {
    /// Whether the job was cancelled while it ran: it should stop early and send nothing.
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

/// The work of a job: it runs on a worker and delivers its own result (through a channel of the
/// submitter's), unless [`Job::cancelled`] says not to.
pub type Work = Box<dyn FnOnce(&Job) + Send>;

struct State {
    pool: Pool,
    work: HashMap<WorkKey, Work>,
    flags: HashMap<WorkKey, Arc<AtomicBool>>,
    stop: bool,
    busy_ns: u64,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

/// The pool's workers.
pub struct Workers {
    shared: Arc<Shared>,
    joins: Vec<JoinHandle<()>>,
}

impl std::fmt::Debug for Workers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Workers")
            .field("threads", &self.joins.len())
            .finish_non_exhaustive()
    }
}

impl Workers {
    /// Starts `limits.workers` threads named `lince-pool-N`. A thread that cannot start is
    /// skipped; with none, jobs wait (and [`Workers::run_here`] runs them).
    pub fn start(limits: Limits) -> Workers {
        let pool = Pool::new(limits);
        let n = pool.limits().workers;
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                pool,
                work: HashMap::new(),
                flags: HashMap::new(),
                stop: false,
                busy_ns: 0,
            }),
            wake: Condvar::new(),
        });
        let mut joins = Vec::with_capacity(n);
        for i in 0..n {
            let s = shared.clone();
            if let Ok(j) = std::thread::Builder::new()
                .name(format!("lince-pool-{i}"))
                .spawn(move || worker(&s))
            {
                joins.push(j);
            }
        }
        Workers { shared, joins }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.shared
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Submits a job; its work is dropped unrun when coalesced or refused.
    pub fn submit(&self, ticket: Ticket, work: Work) -> Submitted {
        let mut st = self.lock();
        let r = st.pool.submit(ticket);
        match r {
            Submitted::Queued => {
                st.work.insert(ticket.key, work);
                drop(st);
                self.shared.wake.notify_one();
            }
            Submitted::Coalesced => {
                if let Some(f) = st.flags.get(&ticket.key) {
                    f.store(false, Ordering::Release);
                }
            }
            Submitted::Refused => {}
        }
        r
    }

    /// Cancels a job (see [`Pool::cancel`]).
    pub fn cancel(&self, key: &WorkKey) -> bool {
        let mut st = self.lock();
        st.work.remove(key);
        if let Some(f) = st.flags.get(key) {
            f.store(true, Ordering::Release);
        }
        st.pool.cancel(key)
    }

    /// Cancels every job whose key `keep` refuses. How many.
    pub fn retain(&self, keep: impl FnMut(&WorkKey) -> bool) -> usize {
        let mut st = self.lock();
        let n = st.pool.retain(keep);
        let State {
            pool, work, flags, ..
        } = &mut *st;
        work.retain(|k, _| pool.pending(k));
        for (k, f) in flags.iter() {
            if !pool.pending(k) {
                f.store(true, Ordering::Release);
            }
        }
        n
    }

    /// Refills the frame's upload budget and wakes workers waiting on it.
    pub fn begin_frame(&self) {
        self.lock().pool.begin_frame();
        self.shared.wake.notify_all();
    }

    /// Whether `key` is queued or running.
    pub fn pending(&self, key: &WorkKey) -> bool {
        self.lock().pool.pending(key)
    }

    /// Nothing queued and nothing running.
    pub fn idle(&self) -> bool {
        self.lock().pool.idle()
    }

    pub fn stats(&self) -> PoolStats {
        self.lock().pool.stats
    }

    pub fn limits(&self) -> Limits {
        self.lock().pool.limits()
    }

    /// Worker threads running.
    pub fn threads(&self) -> usize {
        self.joins.len()
    }

    /// Nanoseconds workers spent running jobs.
    pub fn busy_ns(&self) -> u64 {
        self.lock().busy_ns
    }

    /// Runs admitted jobs on the calling thread until none is admitted (a pool without threads).
    pub fn run_here(&self) -> usize {
        let mut n = 0;
        while let Some((job, work)) = take(&self.shared, false) {
            run(&self.shared, job, work);
            n += 1;
        }
        n
    }
}

impl Drop for Workers {
    fn drop(&mut self) {
        self.lock().stop = true;
        self.shared.wake.notify_all();
        for j in self.joins.drain(..) {
            let _ = j.join();
        }
    }
}

/// The next admitted job and its work; waits for one when `wait`. `None` once stopped (or, not
/// waiting, when nothing is admitted).
fn take(shared: &Shared, wait: bool) -> Option<(Job, Work)> {
    let mut st = shared.state.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        if st.stop {
            return None;
        }
        if let Some(a) = st.pool.admit() {
            match st.work.remove(&a.key) {
                Some(work) => {
                    let flag = Arc::new(AtomicBool::new(false));
                    st.flags.insert(a.key, flag.clone());
                    return Some((
                        Job {
                            key: a.key,
                            class: a.class,
                            cancelled: flag,
                        },
                        work,
                    ));
                }
                None => {
                    st.pool.finish(&a.key);
                    continue;
                }
            }
        }
        if !wait {
            return None;
        }
        st = shared.wake.wait(st).unwrap_or_else(PoisonError::into_inner);
    }
}

fn run(shared: &Shared, job: Job, work: Work) {
    let t0 = Instant::now();
    work(&job);
    let ns = t0.elapsed().as_nanos() as u64;
    let mut st = shared.state.lock().unwrap_or_else(PoisonError::into_inner);
    if std::thread::current()
        .name()
        .is_some_and(|n| n.starts_with("lince-pool-"))
    {
        match job.key.purpose {
            Purpose::Decode => st.pool.stats.pool_decodes += 1,
            Purpose::Upload => st.pool.stats.pool_uploads += 1,
            Purpose::Other if job.class == Class::Support => st.pool.stats.support_jobs += 1,
            _ => {}
        }
    }
    st.flags.remove(&job.key);
    st.pool.finish(&job.key);
    st.busy_ns += ns;
    drop(st);
    shared.wake.notify_all();
}

fn worker(shared: &Shared) {
    while let Some((job, work)) = take(shared, true) {
        run(shared, job, work);
    }
}

/// The process's one admitted pool, started on first use with [`Limits::default`] and at most one
/// worker fewer than the machine's threads.
pub fn shared() -> &'static Workers {
    static POOL: OnceLock<Workers> = OnceLock::new();
    POOL.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let defaults = Limits::default();
        Workers::start(Limits {
            workers: defaults.workers.min(cores.saturating_sub(1).max(1)),
            ..defaults
        })
    })
}

/// Dispatch a Stage terrain or splat job from its mailbox thread. Only the
/// mailbox waits. The Stage thread never runs the sort or waits on the pool.
pub fn support<T: Send + 'static>(
    kind: Kind,
    bytes: usize,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    use std::sync::atomic::AtomicU64;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let pool = shared();
    let ticket = Ticket {
        key: WorkKey {
            layer: u32::MAX,
            tile: NEXT.fetch_add(1, Ordering::Relaxed),
            revision: 0,
            purpose: Purpose::Other,
        },
        class: Class::Support,
        kind,
        priority: 1.,
        decoded_bytes: bytes,
        upload_bytes: 0,
    };
    let work = Arc::new(Mutex::new(Some(work)));
    loop {
        let (send, recv) = std::sync::mpsc::channel();
        let f = work.clone();
        let submitted = pool.submit(
            ticket,
            Box::new(move |_| {
                let run = f.lock().unwrap_or_else(PoisonError::into_inner).take();
                if let Some(run) = run {
                    let _ = send.send(run());
                }
            }),
        );
        if submitted == Submitted::Queued {
            if pool.threads() == 0 {
                pool.run_here();
            }
            return recv.recv().ok();
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(tile: u64, purpose: Purpose) -> WorkKey {
        WorkKey {
            layer: 0,
            tile,
            revision: 1,
            purpose,
        }
    }

    fn ticket(tile: u64, class: Class, kind: Kind, priority: f32) -> Ticket {
        Ticket {
            key: key(tile, Purpose::Decode),
            class,
            kind,
            priority,
            decoded_bytes: 1000,
            upload_bytes: 0,
        }
    }

    #[test]
    fn classes_go_in_order_and_the_last_worker_waits_for_an_edit() {
        let mut p = Pool::new(Limits {
            workers: 2,
            ..Limits::default()
        });
        p.submit(ticket(1, Class::Refine, Kind::Mesh, 5.0));
        p.submit(ticket(2, Class::Coarse, Kind::Mesh, 1.0));
        p.submit(ticket(3, Class::Science, Kind::Other, 9.0));
        let first = p.admit().unwrap();
        assert_eq!(first.class, Class::Coarse);
        // One worker left: only an edit or support job may take it.
        assert!(p.admit().is_none());
        p.submit(ticket(4, Class::Edit, Kind::Other, 0.0));
        assert_eq!(p.admit().unwrap().class, Class::Edit);
        assert!(p.admit().is_none());
        assert!(p.finish(&first.key));
        assert!(p.finish(&key(4, Purpose::Decode)));
        assert_eq!(p.admit().unwrap().class, Class::Refine);
        assert_eq!(p.stats.by_class[Class::Edit as usize], 1);
    }

    #[test]
    fn kinds_take_turns_and_priority_then_age_orders_a_kind() {
        let mut p = Pool::new(Limits {
            workers: 1,
            ..Limits::default()
        });
        p.submit(ticket(1, Class::Refine, Kind::Texture, 1.0));
        p.submit(ticket(2, Class::Refine, Kind::Texture, 3.0));
        p.submit(ticket(3, Class::Refine, Kind::Texture, 3.0));
        p.submit(ticket(4, Class::Refine, Kind::Mesh, 0.5));
        let mut order = Vec::new();
        while let Some(a) = p.admit() {
            order.push(a.key.tile);
            p.finish(&a.key);
        }
        // Mesh comes first in kind order, then texture by priority and age, mesh again would
        // follow if queued.
        assert_eq!(order, vec![4, 2, 3, 1]);
    }

    #[test]
    fn identical_keys_coalesce_and_cancelled_results_are_dropped() {
        let mut p = Pool::new(Limits {
            workers: 1,
            ..Limits::default()
        });
        assert_eq!(
            p.submit(ticket(1, Class::Refine, Kind::Mesh, 1.0)),
            Submitted::Queued
        );
        assert_eq!(
            p.submit(ticket(1, Class::Coarse, Kind::Mesh, 2.0)),
            Submitted::Coalesced
        );
        assert_eq!(p.queued(), 1);
        let a = p.admit().unwrap();
        assert_eq!(a.class, Class::Coarse);
        assert_eq!(
            p.submit(ticket(1, Class::Coarse, Kind::Mesh, 2.0)),
            Submitted::Coalesced
        );
        assert!(p.cancel(&a.key));
        assert!(!p.finish(&a.key));
        assert_eq!(p.stats.dropped, 1);
        p.submit(ticket(2, Class::Refine, Kind::Mesh, 1.0));
        p.submit(ticket(3, Class::Refine, Kind::Mesh, 1.0));
        assert_eq!(p.retain(|k| k.tile != 2), 1);
        assert_eq!(p.queued(), 1);
        assert!(!p.idle());
    }

    #[test]
    fn uploads_wait_for_the_next_frames_budget_and_decoded_bytes_are_capped() {
        let mut p = Pool::new(Limits {
            workers: 8,
            queued: 16,
            decoded_bytes: 2500,
            upload_bytes_per_frame: 100,
        });
        let up = |tile: u64, bytes: usize| Ticket {
            key: key(tile, Purpose::Upload),
            class: Class::Refine,
            kind: Kind::Upload,
            priority: 1.0,
            decoded_bytes: 0,
            upload_bytes: bytes,
        };
        p.submit(up(1, 80));
        p.submit(up(2, 80));
        assert!(p.admit().is_some());
        assert!(p.admit().is_none());
        p.begin_frame();
        assert!(p.admit().is_some());
        for t in 10..13 {
            p.submit(ticket(t, Class::Refine, Kind::Mesh, 1.0));
        }
        assert!(p.admit().is_some());
        assert!(p.admit().is_some());
        // A third 1000-byte job would pass the 2500-byte cap.
        assert!(p.admit().is_none());
        for _ in 0..16 {
            p.submit(ticket(
                100 + p.stats.submitted,
                Class::Science,
                Kind::Other,
                0.0,
            ));
        }
        assert!(p.stats.refused > 0);
    }

    #[test]
    fn workers_run_jobs_on_their_threads_and_drop_cancelled_results() {
        let w = Workers::start(Limits {
            workers: 2,
            ..Limits::default()
        });
        let (tx, rx) = std::sync::mpsc::channel();
        for t in 0..20u64 {
            let tx = tx.clone();
            w.submit(
                ticket(t, Class::Refine, Kind::Mesh, t as f32),
                Box::new(move |job: &Job| {
                    if !job.cancelled() {
                        let name = std::thread::current().name().map(str::to_owned);
                        let _ = tx.send((job.key.tile, name));
                    }
                }),
            );
        }
        drop(tx);
        let got: Vec<(u64, Option<String>)> = rx.iter().collect();
        assert_eq!(got.len(), 20);
        // A job's sender goes with its work, a moment before the pool counts it finished.
        for _ in 0..2000 {
            if w.idle() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(
            got.iter()
                .all(|(_, n)| n.as_deref().is_some_and(|n| n.starts_with("lince-pool-")))
        );
        assert_eq!(w.stats().finished, 20);
        assert!(w.idle());
    }
}
