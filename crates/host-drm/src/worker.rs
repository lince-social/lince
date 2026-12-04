//! The display helper thread: forced connector probes and mode sets, which the kernel can take
//! 50–300 ms over (design: `05m` §6 "setting a mode is handed to a helper thread … the other
//! outputs keep flipping meanwhile"; `02a` §1.2 "a mode-set is handed to a helper thread").
//!
//! The Stage thread sends a job and goes on; the result comes back through a channel, with an
//! eventfd in the host's epoll set. Page-flip events of a mode set still arrive on the DRM fd,
//! which only the Stage thread reads. In tests the worker runs jobs inline, in order.

use crate::kms::commit::{AtomicRequest, CommitFlags};
use crate::kms::device::KmsDevice;
use crate::kms::model::KmsSnapshot;
use rustix::event::{EventfdFlags, eventfd};
use std::collections::VecDeque;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

/// A job for the helper.
#[derive(Debug)]
pub enum Job {
    /// Read every resource; `force` re-detects connectors (EDID).
    Probe { id: u64, force: bool },
    /// A blocking commit (a mode set).
    Commit {
        id: u64,
        req: AtomicRequest,
        flags: CommitFlags,
    },
}

/// What a job gave.
#[derive(Debug)]
pub enum Done {
    Probed {
        id: u64,
        result: io::Result<KmsSnapshot>,
    },
    Committed {
        id: u64,
        result: io::Result<()>,
    },
}

impl Done {
    pub fn id(&self) -> u64 {
        match self {
            Done::Probed { id, .. } | Done::Committed { id, .. } => *id,
        }
    }
}

fn run(dev: &dyn KmsDevice, job: Job) -> Done {
    match job {
        Job::Probe { id, force } => Done::Probed {
            id,
            result: dev.snapshot(force),
        },
        Job::Commit { id, req, flags } => Done::Committed {
            id,
            result: dev.commit(&req, flags),
        },
    }
}

enum Mode {
    Thread {
        tx: Option<Sender<Job>>,
        rx: Receiver<Done>,
        join: Option<JoinHandle<()>>,
    },
    Inline {
        dev: Arc<dyn KmsDevice>,
        done: VecDeque<Done>,
    },
}

/// The helper and its wake-up fd.
pub struct Worker {
    mode: Mode,
    wake: Arc<OwnedFd>,
    next_id: u64,
}

impl std::fmt::Debug for Worker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Worker")
            .field("inline", &matches!(self.mode, Mode::Inline { .. }))
            .finish()
    }
}

fn signal(fd: &OwnedFd) {
    let _ = rustix::io::write(fd, &1u64.to_ne_bytes());
}

impl Worker {
    /// A helper thread over `dev`.
    pub fn spawn(dev: Arc<dyn KmsDevice>) -> io::Result<Worker> {
        let wake = Arc::new(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?);
        let (tx, jobs) = channel::<Job>();
        let (done_tx, rx) = channel::<Done>();
        let w = wake.clone();
        let join = std::thread::Builder::new()
            .name("drm-display".into())
            .spawn(move || {
                while let Ok(job) = jobs.recv() {
                    let done = run(dev.as_ref(), job);
                    if done_tx.send(done).is_err() {
                        return;
                    }
                    signal(&w);
                }
            })?;
        Ok(Worker {
            mode: Mode::Thread {
                tx: Some(tx),
                rx,
                join: Some(join),
            },
            wake,
            next_id: 1,
        })
    }

    /// Runs every job at once, in `send` (tests).
    pub fn inline(dev: Arc<dyn KmsDevice>) -> io::Result<Worker> {
        let wake = Arc::new(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?);
        Ok(Worker {
            mode: Mode::Inline {
                dev,
                done: VecDeque::new(),
            },
            wake,
            next_id: 1,
        })
    }

    /// A fresh job id.
    pub fn id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn send(&mut self, job: Job) {
        match &mut self.mode {
            Mode::Thread { tx, .. } => {
                if let Some(tx) = tx {
                    let _ = tx.send(job);
                }
            }
            Mode::Inline { dev, done } => {
                done.push_back(run(dev.as_ref(), job));
                signal(&self.wake);
            }
        }
    }

    pub fn try_recv(&mut self) -> Option<Done> {
        match &mut self.mode {
            Mode::Thread { rx, .. } => rx.try_recv().ok(),
            Mode::Inline { done, .. } => done.pop_front(),
        }
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.wake.as_fd()
    }

    /// Clears the wake-up count.
    pub fn drain_wake(&self) {
        let mut b = [0u8; 8];
        let _ = rustix::io::read(self.wake.as_ref(), &mut b);
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Mode::Thread { tx, join, .. } = &mut self.mode {
            drop(tx.take());
            if let Some(j) = join.take() {
                let _ = j.join();
            }
        }
    }
}
