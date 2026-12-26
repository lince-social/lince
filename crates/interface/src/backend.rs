use std::io;
use std::path::Path;

#[cfg(feature = "measure")]
#[derive(Debug)]
pub struct Load {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    runs: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

#[cfg(feature = "measure")]
impl Load {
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

pub struct Backend {
    runtime: Option<tokio::runtime::Runtime>,
    handle: tokio::runtime::Handle,
    cell: Option<cell::Cell>,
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
    pub fn lent(handle: tokio::runtime::Handle, cell: cell::CellRuntime) -> Backend {
        Backend {
            runtime: None,
            handle,
            cell: None,
            shared: cell,
        }
    }

    pub fn open(cell_dir: &Path, threads: usize) -> io::Result<Backend> {
        Backend::open_at(cell_dir, threads, None)
    }

    pub fn open_at(cell_dir: &Path, threads: usize, nice: Option<i32>) -> io::Result<Backend> {
        #[cfg(not(target_os = "linux"))]
        let _ = nice;
        let dir = cell_dir.to_path_buf();
        std::thread::Builder::new()
            .name("backend-open".into())
            .spawn(move || -> io::Result<Backend> {
                #[cfg(target_os = "linux")]
                if let Some(n) = nice {
                    rustix::process::setpriority_process(None, n)?;
                }
                let mut builder = tokio::runtime::Builder::new_multi_thread();
                builder
                    .worker_threads(threads)
                    .thread_name("backend")
                    .thread_stack_size(32 * 1024 * 1024)
                    .enable_all();
                #[cfg(target_os = "linux")]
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

    pub fn cell(&self) -> &cell::CellRuntime {
        &self.shared
    }

    pub fn handle(&self) -> tokio::runtime::Handle {
        self.handle.clone()
    }

    pub fn block_on<F: std::future::Future>(&self, future: F) -> F::Output {
        match &self.runtime {
            Some(runtime) => runtime.block_on(future),
            None => self.handle.block_on(future),
        }
    }

    pub fn shutdown(mut self) {
        if let Some(cell) = self.cell.take() {
            self.block_on(cell.shutdown());
        }
    }
}
