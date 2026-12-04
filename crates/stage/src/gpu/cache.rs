//! The persisted pipeline cache and the start-up timings of the GPU layer (start-up: the Stage's
//! first frame waits for its pipelines, G6).
//!
//! Pipelines are compiled once per driver and kept in a `VkPipelineCache` whose contents are
//! saved to a file after creation and given back to the driver at the next start: a warm start
//! compiles nothing (DR-24). Since DR-74 the file is one per driver and device, in the Stage's
//! cache directory, and validated before the driver sees it (`gpu::cache_file`: where, the
//! names, our header and checksum, the blob's own Vulkan header). It is read and written only on
//! the Prep threads, at start-up (I1: the Stage thread does no file IO).

use super::cache_file::{self, CacheKey};
use super::device::{DeviceInfo, DeviceShared};
use super::{GpuResult, VkCtx};
use ash::vk;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// A file larger than this is not loaded (a cache of a few dozen pipelines is far smaller).
const MAX_BLOB: u64 = 64 << 20;

/// What a device's pipeline cache is for.
pub fn key_of(info: &DeviceInfo) -> CacheKey {
    CacheKey {
        vendor_id: info.vendor_id,
        device_id: info.device_id,
        driver_version: info.driver_version,
        uuid: info.pipeline_cache_uuid,
    }
}

/// The pipeline cache's file for a device, or `None` when disabled (`gpu::cache_file`).
pub fn pipeline_path(info: &DeviceInfo) -> Option<PathBuf> {
    cache_file::pipeline_file(None, &key_of(info))
}

/// A `VkPipelineCache`, loaded from its file and saved back when it has changed.
pub(crate) struct PipelineCache {
    shared: Arc<DeviceShared>,
    pub(crate) handle: vk::PipelineCache,
    path: Option<PathBuf>,
    key: CacheKey,
    /// Length and sum of the blob given to the driver: an unchanged cache is not written again.
    loaded: (usize, u64),
}

impl PipelineCache {
    /// Opens the cache: the file's blob when every check passes and the driver takes it, else an
    /// empty cache. `STARTUP.cache_status` says which (1: loaded; else `Rejected::code`).
    pub(crate) fn open(shared: &Arc<DeviceShared>) -> GpuResult<PipelineCache> {
        let t0 = std::time::Instant::now();
        let key = key_of(&shared.info);
        let path = cache_file::pipeline_file(None, &key);
        let file = path.as_ref().and_then(|p| {
            std::fs::metadata(p)
                .ok()
                .filter(|m| m.len() <= MAX_BLOB)
                .and_then(|_| std::fs::read(p).ok())
        });
        let (blob, status): (&[u8], u32) = match file.as_deref() {
            None => (&[], cache_file::Rejected::Missing.code()),
            Some(bytes) => match cache_file::decode(bytes, &key) {
                Ok(blob) => (blob, 1),
                Err(why) => (&[], why.code()),
            },
        };
        let dev = &shared.device;
        let info = vk::PipelineCacheCreateInfo::default().initial_data(blob);
        // SAFETY: valid create info; the blob passed every check of `cache_file::decode` (our
        // header and sum, and its own header naming this device and driver). Destroyed in Drop.
        let (handle, loaded) = match unsafe { dev.create_pipeline_cache(&info, None) } {
            Ok(h) => (h, (blob.len(), cache_file::fnv1a(blob))),
            Err(_) if !blob.is_empty() => {
                let empty = vk::PipelineCacheCreateInfo::default();
                // SAFETY: as above, with no initial data.
                (
                    unsafe { dev.create_pipeline_cache(&empty, None) }
                        .ctx("vkCreatePipelineCache")?,
                    (0, cache_file::fnv1a(&[])),
                )
            }
            Err(e) => return Err(super::GpuError::Vk(e, "vkCreatePipelineCache")),
        };
        STARTUP
            .cache_load_ns
            .store(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
        STARTUP
            .cache_bytes_loaded
            .store(loaded.0 as u64, Ordering::Relaxed);
        STARTUP.cache_status.store(status as u64, Ordering::Relaxed);
        Ok(PipelineCache {
            shared: shared.clone(),
            handle,
            path,
            key,
            loaded,
        })
    }

    /// Writes the cache's contents to its file when they differ from what was loaded (pipelines
    /// were compiled), with our header, atomically.
    pub(crate) fn save(&self) {
        let Some(path) = &self.path else {
            return;
        };
        let t0 = std::time::Instant::now();
        // SAFETY: a live cache of this device; no other thread uses it during this call.
        let Ok(data) = (unsafe { self.shared.device.get_pipeline_cache_data(self.handle) }) else {
            return;
        };
        if data.is_empty() || (data.len(), cache_file::fnv1a(&data)) == self.loaded {
            return;
        }
        if cache_file::write_atomically(path, &cache_file::encode(&self.key, &data)).is_ok() {
            STARTUP
                .cache_save_ns
                .store(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
            STARTUP
                .cache_bytes_saved
                .store(data.len() as u64, Ordering::Relaxed);
        }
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
    /// The pipeline cache file: 0 not looked at, 1 loaded, else why it was not
    /// (`cache_file::Rejected::code`: 2 missing, 3 too short, 4 not ours, 5 another device or
    /// driver, 6 a wrong length, 7 a wrong sum, 8 a wrong Vulkan header).
    pub cache_status: AtomicU64,
    /// The first frame's SPIR-V came from its cache file (no translation).
    pub shaders_cached: AtomicU64,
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
    cache_status: AtomicU64::new(0),
    shaders_cached: AtomicU64::new(0),
};
