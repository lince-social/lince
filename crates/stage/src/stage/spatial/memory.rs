//! A World's GPU memory, made off the Stage thread (the 3D workstream's DW-26, on render's DR-76).
//!
//! ```text
//! the Stage asks (set_spatial, a frame's build)           a job queued with a ticket, held by
//!                                                         whoever waits for it (a World, a
//!                                                         view's layer, a cloud, an order buffer)
//! the turn's end (spatial_turn, after any frame it        the queued jobs go to the worker
//! submitted)
//! the `world-memory` worker                               buffers and images allocated, mapped
//!                                                         and given their pages (one byte a page),
//!                                                         nothing of it on the Stage thread
//! its result wakes the Stage (the turn's mail)            landed: samplers, descriptor sets and
//!                                                         texture slots made on the Stage thread
//! a spatial output composes once its views' World and     compose's DR-24 deferral, agreed with
//! layer have landed (`Stage::spatial_memory_ready`)       render: the first frame binds memory
//!                                                         that already has its pages
//! ```
//!
//! On i915 the first submission that names a new buffer object allocates and clears its pages
//! (and ANV names every allocation in every submission): a 3D workspace's first frame spent 10–11
//! ms in submit for the heavy room's 66 MB of fresh buffers and images. Here the worker's own page
//! faults take that time, between frames. A job is sent after the frame that asked for it was
//! submitted, so its pages are not being given while that frame's submission names it.

use crate::gpu::memory::Buffer;
use crate::gpu::world::{
    LayerMemory, ShadowImage, SplatBuffers, WorldMemory, grow_arrays, order_buffer,
};
use crate::gpu::{Gpu, GpuResult};
use crate::sync::{Receiver, Sender, Wake, mailbox};
use crate::time::{Ns, now_ns};
use std::sync::{Arc, mpsc};

/// How long a spatial view waits for its memory before its output composes anyway (and makes what
/// is missing on the Stage thread, as before DW-26): the worker never holds an output back longer.
pub(crate) const WAIT_MAX_NS: Ns = 100_000_000;
/// How long after the worker failed to make a World's buffers it is asked again.
pub(crate) const RETRY_NS: Ns = 1_000_000_000;

/// Whether the worker makes the memory. `LINCE_STAGE_WORLD_WORKER=off`: every job is made on the
/// Stage thread where it is asked — inside the frame that asks — and no output is held back, as
/// before DW-26 (before-and-after runs; with `LINCE_STAGE_WORLD_MAPPED=off`, in device-only
/// memory as before).
pub(crate) fn worker_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LINCE_STAGE_WORLD_WORKER").map_or(true, |v| v != "off"))
}

/// What the worker is asked to make.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Job {
    /// The staging ring's buffer at its 3D size (render's `gpu::staging::ring_buffer`): a World's
    /// descriptor sets name the ring, so it is pinned before any is made (DR-70).
    Ring(u64),
    /// A World's first buffers for at most these vertices, indices, objects and materials, its
    /// holes buffer and its shadow maps.
    World([u64; 4]),
    /// The buffers a growth replaces: those whose `capacity` exceeds `have` (DW-12, DW-20).
    Grow { have: [u64; 4], capacity: [u64; 4] },
    /// A shadow-map image of this many layers (DW-24's growth).
    Shadows(u32),
    /// A spatial view's layer images for a view of this size.
    Layer([u32; 2]),
    /// A splat cloud's arena, colour stream and chunk table, in 16-byte records.
    Cloud { records: u64, sh_records: u64 },
    /// A view's order buffer of this many keys for one cloud.
    Order(u32),
}

/// A job on its way, held by whoever waits for it: its result lands only where its ticket is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Wait {
    pub(crate) ticket: u64,
    pub(crate) job: Job,
    pub(crate) since: Ns,
}

/// What the worker made.
pub(crate) enum Made {
    Ring(Buffer),
    World(WorldMemory),
    Grow([Option<Buffer>; 4]),
    Shadows(ShadowImage),
    Layer(LayerMemory),
    Cloud(SplatBuffers),
    Order(Buffer),
}

impl Made {
    /// Bytes of GPU memory it holds, about (measurements).
    pub(crate) fn bytes(&self) -> u64 {
        match self {
            Made::Ring(b) => b.size(),
            Made::World(m) => m.bytes(),
            Made::Grow(b) => b.iter().flatten().map(Buffer::size).sum(),
            Made::Shadows(s) => s.bytes(),
            Made::Layer(l) => l.bytes(),
            Made::Cloud(c) => c.bytes(),
            Made::Order(b) => b.size(),
        }
    }
}

/// Makes what `job` asks for, on the calling thread: the worker's, or the Stage's when a view has
/// waited too long ([`WAIT_MAX_NS`]).
pub(crate) fn make(gpu: &Gpu, job: Job) -> GpuResult<Made> {
    Ok(match job {
        Job::Ring(bytes) => Made::Ring(crate::gpu::staging::ring_buffer(gpu, bytes)?),
        Job::World(capacity) => Made::World(WorldMemory::new(gpu, capacity)?),
        Job::Grow { have, capacity } => Made::Grow(grow_arrays(gpu, have, capacity)?),
        Job::Shadows(layers) => Made::Shadows(ShadowImage::new(gpu, layers)?),
        Job::Layer([w, h]) => Made::Layer(LayerMemory::new(gpu, w.max(1), h.max(1))?),
        Job::Cloud {
            records,
            sh_records,
        } => Made::Cloud(SplatBuffers::new(gpu, records, sh_records)?),
        Job::Order(capacity) => Made::Order(order_buffer(gpu, capacity)?),
    })
}

/// One job on its way: its ticket and what it asks for.
struct Ask {
    ticket: u64,
    job: Job,
}

/// A job's result.
pub(crate) struct Done {
    pub(crate) ticket: u64,
    pub(crate) job: Job,
    pub(crate) made: GpuResult<Made>,
    /// Its time on the worker.
    pub(crate) ns: u64,
}

/// The worker thread: one job at a time, never awaited.
struct Worker {
    tx: Option<mpsc::Sender<Ask>>,
    rx: Receiver<Done>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        drop(self.tx.take());
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn worker_main(gpu: Gpu, rx: mpsc::Receiver<Ask>, mut tx: Sender<Done>) {
    while let Ok(Ask { ticket, job }) = rx.recv() {
        let t0 = now_ns();
        let made = make(&gpu, job);
        tx.send(Done {
            ticket,
            job,
            made,
            ns: now_ns().saturating_sub(t0),
        });
        tx.flush();
        while tx.spilled() > 0 {
            std::thread::sleep(std::time::Duration::from_millis(1));
            tx.flush();
        }
    }
}

/// What the worker has done (the probe's).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryStats {
    /// Jobs it made, the longest's time on the worker, the bytes they hold.
    pub jobs: u64,
    pub longest_ns: u64,
    pub bytes: u64,
    /// Jobs that failed.
    pub failed: u64,
    /// Composes of a spatial output held back for memory on its way, and the longest a view
    /// waited for it.
    pub deferred: u64,
    pub waited_ns_max: u64,
    /// Jobs made on the Stage thread after a view waited [`WAIT_MAX_NS`].
    pub fallbacks: u64,
    /// Results whose asker had gone (a World replaced, a view gone flat or resized again).
    pub stale: u64,
}

/// The Stage's side: jobs queued this turn, the worker, results waiting for the world pipelines.
#[derive(Default)]
pub(crate) struct Memory {
    worker: Option<Worker>,
    queue: Vec<Ask>,
    next: u64,
    /// The ring's job was queued (the first job ever asked carries it, ahead of the rest).
    ring_asked: bool,
    /// Results that arrived before the world pipelines existed (DR-24): landed once they do.
    pub(crate) parked: Vec<Done>,
    pub(crate) stats: MemoryStats,
}

impl Memory {
    /// Queues `job`, sent at the turn's end ([`Memory::flush`]): the wait that holds its ticket.
    /// The first job asked goes after the ring's, so the ring lands before any set names it.
    pub(crate) fn ask(&mut self, job: Job, now: Ns) -> Wait {
        self.want_ring();
        self.next += 1;
        self.queue.push(Ask {
            ticket: self.next,
            job,
        });
        Wait {
            ticket: self.next,
            job,
            since: now,
        }
    }

    /// Queues the ring's job unless it was (a flat splat layer asks it before it asks for any
    /// memory, so compose's own pin finds the ring pinned).
    pub(crate) fn want_ring(&mut self) {
        if !self.ring_asked && worker_on() {
            self.ring_asked = true;
            self.next += 1;
            self.queue.push(Ask {
                ticket: self.next,
                job: Job::Ring(crate::stage::compose::WORLD_STAGING_BYTES),
            });
        }
    }

    /// Sends the queued jobs, starting the worker at first use; its results wake the Stage.
    pub(crate) fn flush(&mut self, gpu: &Gpu, wake: &Arc<Wake>) {
        if self.queue.is_empty() || !worker_on() {
            return;
        }
        if self.worker.is_none() {
            let (job_tx, job_rx) = mpsc::channel::<Ask>();
            let (done_tx, done_rx) = mailbox::<Done>(16, Some(wake.clone()));
            let gpu = gpu.clone();
            if let Ok(join) = std::thread::Builder::new()
                .name("world-memory".into())
                .spawn(move || worker_main(gpu, job_rx, done_tx))
            {
                self.worker = Some(Worker {
                    tx: Some(job_tx),
                    rx: done_rx,
                    join: Some(join),
                });
            }
        }
        let Some(tx) = self.worker.as_ref().and_then(|w| w.tx.as_ref()) else {
            return;
        };
        for ask in self.queue.drain(..) {
            if tx.send(ask).is_err() {
                break;
            }
        }
    }

    /// The jobs queued and not sent (`LINCE_STAGE_WORLD_WORKER=off`: made where they are asked).
    pub(crate) fn take_queue(&mut self) -> Vec<(u64, Job)> {
        self.queue.drain(..).map(|a| (a.ticket, a.job)).collect()
    }

    /// The worker finished jobs the Stage has not taken yet.
    pub(crate) fn has_mail(&self) -> bool {
        self.worker.as_ref().is_some_and(|w| !w.rx.is_empty())
    }

    /// The results that arrived (each counted once, as it arrives), parked ones first.
    pub(crate) fn take_done(&mut self) -> Vec<Done> {
        let mut out = std::mem::take(&mut self.parked);
        if let Some(w) = self.worker.as_mut() {
            while let Some(d) = w.rx.recv() {
                let s = &mut self.stats;
                match &d.made {
                    Ok(m) => {
                        s.jobs += 1;
                        s.bytes += m.bytes();
                    }
                    Err(_) => s.failed += 1,
                }
                s.longest_ns = s.longest_ns.max(d.ns);
                out.push(d);
            }
        }
        out
    }
}
