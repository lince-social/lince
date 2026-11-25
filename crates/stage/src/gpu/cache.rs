//! The persisted pipeline cache and the start-up timings of the GPU layer (start-up: the Stage's
//! first frame waits for its pipelines, G6).
//!
//! Pipelines are compiled once per driver and kept in a `VkPipelineCache` whose contents are
//! saved to a file after creation and given back to the driver at the next start: a warm start
//! then compiles nothing. The driver checks the blob's header (vendor, device, driver build) and
//! ignores a blob that is not its own, so a stale or foreign file only costs a cold start.
//!
//! The file is `$LINCE_STAGE_PIPELINE_CACHE` when that is set (empty or `off` disables it), else
//! `$XDG_CACHE_HOME/lince/stage-pipelines.bin` (`~/.cache/lince/...`). It is read and written only
//! on the Prep thread, at start-up (I1: the Stage thread does no file IO).

use super::device::DeviceShared;
use super::{GpuResult, VkCtx};
use ash::vk;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// A blob larger than this is not loaded (a cache of a handful of pipelines is far smaller).
const MAX_BLOB: u64 = 64 << 20;

/// Where the cache lives, or `None` when it is disabled or no cache directory is known.
pub fn default_path() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("LINCE_STAGE_PIPELINE_CACHE") {
        if v.is_empty() || v == "off" {
            return None;
        }
        return Some(PathBuf::from(v));
    }
    let base = std::env::var_os("XDG_CACHE_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("lince").join("stage-pipelines.bin"))
}

/// A `VkPipelineCache`, loaded from its file and saved back when it has grown.
pub(crate) struct PipelineCache {
    shared: Arc<DeviceShared>,
    pub(crate) handle: vk::PipelineCache,
    path: Option<PathBuf>,
    loaded_bytes: usize,
}

impl PipelineCache {
    /// Opens the cache: the file's blob if there is one the driver takes, else an empty cache.
    pub(crate) fn open(shared: &Arc<DeviceShared>, path: Option<PathBuf>) -> GpuResult<PipelineCache> {
        let t0 = std::time::Instant::now();
        let blob = path.as_ref().and_then(|p| std::fs::metadata(p).ok().filter(|m| m.len() <= MAX_BLOB).and_then(|_| std::fs::read(p).ok())).unwrap_or_default();
        let dev = &shared.device;
        let info = vk::PipelineCacheCreateInfo::default().initial_data(&blob);
        // SAFETY: valid create info; the driver validates the blob's header and ignores data that
        // is not its own. Destroyed in Drop.
        let handle = match unsafe { dev.create_pipeline_cache(&info, None) } {
            Ok(h) => h,
            Err(_) if !blob.is_empty() => {
                // A blob the driver rejects outright: start empty.
                let empty = vk::PipelineCacheCreateInfo::default();
                // SAFETY: as above, with no initial data.
                unsafe { dev.create_pipeline_cache(&empty, None) }.ctx("vkCreatePipelineCache")?
            }
            Err(e) => return Err(super::GpuError::Vk(e, "vkCreatePipelineCache")),
        };
        STARTUP.cache_load_ns.store(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
        STARTUP.cache_bytes_loaded.store(blob.len() as u64, Ordering::Relaxed);
        Ok(PipelineCache { shared: shared.clone(), handle, path, loaded_bytes: blob.len() })
    }

    /// Writes the cache's contents to its file when they differ in size from what was loaded
    /// (new pipelines were compiled), atomically: a temporary file renamed over the old one.
    pub(crate) fn save(&self) {
        let Some(path) = &self.path else {
            return;
        };
        let t0 = std::time::Instant::now();
        // SAFETY: a live cache of this device; no other thread uses it during this call.
        let Ok(data) = (unsafe { self.shared.device.get_pipeline_cache_data(self.handle) }) else {
            return;
        };
        if data.len() == self.loaded_bytes || data.is_empty() {
            return;
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = path.with_extension(format!("tmp{}", std::process::id()));
        if std::fs::write(&tmp, &data).is_ok() && std::fs::rename(&tmp, path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        STARTUP.cache_save_ns.store(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
        STARTUP.cache_bytes_saved.store(data.len() as u64, Ordering::Relaxed);
    }
}

impl Drop for PipelineCache {
    fn drop(&mut self) {
        // SAFETY: pipelines created from the cache do not depend on it; nothing else uses it.
        unsafe { self.shared.device.destroy_pipeline_cache(self.handle, None) };
    }
}

/// What the GPU layer spent at start-up, for the proof's `startup` scenario. Written once by the
/// Prep thread; each field is the last value.
#[derive(Debug)]
pub struct StartupTimes {
    /// WGSL → SPIR-V of every shader (naga).
    pub translate_ns: AtomicU64,
    /// Creating the first frame's pipelines, the cache's load included.
    pub pipelines_ns: AtomicU64,
    pub pipeline_count: AtomicU64,
    /// The late Prep step: translating and creating the rest, the cache's save included (it
    /// runs while the first frames are drawn).
    pub late_ns: AtomicU64,
    pub cache_load_ns: AtomicU64,
    pub cache_bytes_loaded: AtomicU64,
    pub cache_save_ns: AtomicU64,
    pub cache_bytes_saved: AtomicU64,
}

/// The start-up timings of this process.
pub static STARTUP: StartupTimes = StartupTimes {
    translate_ns: AtomicU64::new(0),
    pipelines_ns: AtomicU64::new(0),
    pipeline_count: AtomicU64::new(0),
    late_ns: AtomicU64::new(0),
    cache_load_ns: AtomicU64::new(0),
    cache_bytes_loaded: AtomicU64::new(0),
    cache_save_ns: AtomicU64::new(0),
    cache_bytes_saved: AtomicU64::new(0),
};
