//! The backend in process: today's Cell, opened as today's program opens it (`crates/lince`),
//! on the development data directory, with its network kept to this machine.

use std::io;
use std::path::Path;

/// The Cell and the runtime its tasks run on.
pub struct Backend {
    runtime: tokio::runtime::Runtime,
    cell: Option<cell::Cell>,
}

impl std::fmt::Debug for Backend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Backend").field("open", &self.cell.is_some()).finish()
    }
}

impl Backend {
    /// Opens the Cell whose data is in `cell_dir`. The process-wide data directory override must
    /// already name `cell_dir` (see `main`), so nothing resolves the owner's directory.
    ///
    /// Peers: `LINCE_DISCOVERY_INTERNET=0` (set by `main` before any thread exists) keeps the
    /// Cell off relays and LAN discovery; peer port 0 lets the system choose a free port, so the
    /// owner's running Cell keeps its own.
    pub fn open(cell_dir: &Path, threads: usize) -> io::Result<Backend> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(threads)
            .thread_name("backend")
            // As today's program: query planning recurses deeply.
            .thread_stack_size(32 * 1024 * 1024)
            .enable_all()
            .build()?;
        let cell = runtime.block_on(cell::Cell::open(cell::CellOptions {
            data_dir: Some(cell_dir.to_path_buf()),
            local_base_url: None,
            language: None,
            peer_port: Some(0),
        }))?;
        Ok(Backend { runtime, cell: Some(cell) })
    }

    /// The Cell's shared runtime state: engine, store, sessions.
    pub fn cell(&self) -> &cell::CellRuntime {
        match &self.cell {
            Some(cell) => cell.runtime(),
            None => unreachable!("the Cell is open until shutdown consumes the backend"),
        }
    }

    pub fn handle(&self) -> tokio::runtime::Handle {
        self.runtime.handle().clone()
    }

    /// Runs a future on the backend's runtime, from a thread that may wait.
    pub fn block_on<F: std::future::Future>(&self, future: F) -> F::Output {
        self.runtime.block_on(future)
    }

    /// Stops the Cell's tasks and closes its database.
    pub fn shutdown(mut self) {
        if let Some(cell) = self.cell.take() {
            self.runtime.block_on(cell.shutdown());
        }
    }
}
