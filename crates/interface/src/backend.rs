//! The backend in process: today's Cell, opened as today's program opens it (`crates/lince`),
//! on the development data directory, with its network kept to this machine.

use std::io;
use std::path::Path;

/// A running [`Backend::load`]: stopped when dropped.
#[cfg(feature = "measure")]
#[derive(Debug)]
pub struct Load {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    runs: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

#[cfg(feature = "measure")]
impl Load {
    /// Queries answered so far.
    pub fn runs(&self) -> u64 {
        self.runs.load(std::sync::atomic::Ordering::Relaxed)
    }
}

#[cfg(feature = "measure")]
impl Drop for Load {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The Cell and the runtime its tasks run on: opened here ([`Backend::open`]), or the product's,
/// which opened its Cell itself and lends it ([`Backend::lent`]).
pub struct Backend {
    /// The runtime, when it was made here: dropped with the backend.
    runtime: Option<tokio::runtime::Runtime>,
    handle: tokio::runtime::Handle,
    /// The Cell, when it was opened here: stopped by [`Backend::shutdown`].
    cell: Option<cell::Cell>,
    /// The Cell's shared runtime state.
    shared: cell::CellRuntime,
}

impl std::fmt::Debug for Backend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Backend")
            .field("open", &self.cell.is_some())
            .field("lent", &self.runtime.is_none())
            .finish()
    }
}

impl Backend {
    /// The product's open Cell, lent for a run: its shared state and the runtime its tasks run
    /// on. Nothing is opened, and [`Backend::shutdown`] stops nothing: the product opened its
    /// Cell once, and stops it once the run has returned.
    pub fn lent(handle: tokio::runtime::Handle, cell: cell::CellRuntime) -> Backend {
        Backend {
            runtime: None,
            handle,
            cell: None,
            shared: cell,
        }
    }

    /// Opens the Cell whose data is in `cell_dir`. The process-wide data directory override must
    /// already name `cell_dir` (see `main`), so nothing resolves the owner's directory.
    ///
    /// Peers: `LINCE_DISCOVERY_INTERNET=0` (set by `main` before any thread exists) keeps the
    /// Cell off relays and LAN discovery; peer port 0 lets the system choose a free port, so the
    /// owner's running Cell keeps its own.
    pub fn open(cell_dir: &Path, threads: usize) -> io::Result<Backend> {
        Backend::open_at(cell_dir, threads, None)
    }

    /// As [`Backend::open`], with every backend thread at nice value `nice` when given (P-28): the
    /// Cell is opened on a thread that takes it first, so every thread the Cell starts there
    /// inherits it, and the runtime's threads take it as they start.
    pub fn open_at(cell_dir: &Path, threads: usize, nice: Option<i32>) -> io::Result<Backend> {
        let dir = cell_dir.to_path_buf();
        std::thread::Builder::new()
            .name("backend-open".into())
            .spawn(move || -> io::Result<Backend> {
                if let Some(n) = nice {
                    rustix::process::setpriority_process(None, n)?;
                }
                let mut builder = tokio::runtime::Builder::new_multi_thread();
                builder
                    .worker_threads(threads)
                    .thread_name("backend")
                    .thread_stack_size(32 * 1024 * 1024)
                    .enable_all();
                if let Some(n) = nice {
                    builder.on_thread_start(move || {
                        let _ = rustix::process::setpriority_process(None, n);
                    });
                }
                let runtime = builder.build()?;
                let cell = runtime.block_on(cell::Cell::open(cell::CellOptions {
                    data_dir: Some(dir),
                    local_base_url: None,
                    language: None,
                    peer_port: Some(0),
                }))?;
                let (handle, shared) = (runtime.handle().clone(), cell.runtime().clone());
                Ok(Backend {
                    runtime: Some(runtime),
                    handle,
                    cell: Some(cell),
                    shared,
                })
            })?
            .join()
            .map_err(|_| io::Error::other("the backend's opening thread panicked"))?
    }

    /// Busy work for the backend, to measure the frontend under it: `tasks` tasks on its runtime
    /// each running `query` again and again until the load is stopped (`--features measure`).
    #[cfg(feature = "measure")]
    pub fn load(&self, tasks: usize, query: &str) -> Load {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let runs = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        for _ in 0..tasks {
            let (stop, runs, cell, query) = (
                stop.clone(),
                runs.clone(),
                self.cell().clone(),
                query.to_string(),
            );
            self.handle.spawn(async move {
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    if crate::fixtures::query_uids(&cell, &query).await.is_err() {
                        break;
                    }
                    runs.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            });
        }
        Load { stop, runs }
    }

    /// The Cell's shared runtime state: engine, store, sessions.
    pub fn cell(&self) -> &cell::CellRuntime {
        &self.shared
    }

    pub fn handle(&self) -> tokio::runtime::Handle {
        self.handle.clone()
    }

    /// Runs a future on the backend's runtime, from a thread that may wait.
    pub fn block_on<F: std::future::Future>(&self, future: F) -> F::Output {
        match &self.runtime {
            Some(runtime) => runtime.block_on(future),
            None => self.handle.block_on(future),
        }
    }

    /// Stops the Cell's tasks and closes its database, when the Cell was opened here; a lent
    /// Cell stays open for the product, which stops it.
    pub fn shutdown(mut self) {
        if let Some(cell) = self.cell.take() {
            self.block_on(cell.shutdown());
        }
    }
}
