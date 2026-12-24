use crate::gpu::memory::Buffer;
use crate::gpu::world::{
    LayerMemory, ShadowImage, SplatBuffers, WorldMemory, grow_arrays, order_buffer,
};
use crate::gpu::{Gpu, GpuResult};
use crate::sync::{Receiver, Sender, Wake, mailbox};
use crate::time::{Ns, now_ns};
use std::sync::{Arc, mpsc};

pub(crate) const WAIT_MAX_NS: Ns = 100_000_000;
pub(crate) const RETRY_NS: Ns = 1_000_000_000;

pub(crate) fn worker_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LINCE_STAGE_WORLD_WORKER").map_or(true, |v| v != "off"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Job {
    Ring(u64),
    World([u64; 4]),
    Grow { have: [u64; 4], capacity: [u64; 4] },
    Shadows(u32),
    Layer([u32; 2]),
    Cloud { records: u64, sh_records: u64 },
    Order(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Wait {
    pub(crate) ticket: u64,
    pub(crate) job: Job,
    pub(crate) since: Ns,
}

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

struct Ask {
    ticket: u64,
    job: Job,
}

pub(crate) struct Done {
    pub(crate) ticket: u64,
    pub(crate) job: Job,
    pub(crate) made: GpuResult<Made>,
    pub(crate) ns: u64,
}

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryStats {
    pub jobs: u64,
    pub longest_ns: u64,
    pub bytes: u64,
    pub failed: u64,
    pub deferred: u64,
    pub waited_ns_max: u64,
    pub fallbacks: u64,
    pub stale: u64,
}

#[derive(Default)]
pub(crate) struct Memory {
    worker: Option<Worker>,
    queue: Vec<Ask>,
    next: u64,
    ring_asked: bool,
    pub(crate) parked: Vec<Done>,
    pub(crate) stats: MemoryStats,
}

impl Memory {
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

    pub(crate) fn take_queue(&mut self) -> Vec<(u64, Job)> {
        self.queue.drain(..).map(|a| (a.ticket, a.job)).collect()
    }

    pub(crate) fn has_mail(&self) -> bool {
        self.worker.as_ref().is_some_and(|w| !w.rx.is_empty())
    }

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
