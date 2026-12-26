pub mod arena;
pub mod backdrop;
pub mod bindings;
pub mod cache;
pub mod cache_file;
pub mod capture;
pub mod device;
pub mod driver_env;
#[cfg_attr(not(target_os = "linux"), path = "native_fence.rs")]
pub mod fence;
pub mod frame;
pub mod freq;
pub mod gradient;
pub(crate) mod heap;
pub mod ledger;
pub(crate) mod loader;
pub mod memory;
pub mod pipelines;
#[cfg(target_os = "linux")]
pub mod producer;
#[cfg(target_os = "linux")]
pub mod scanout;
pub mod shaders;
pub mod staging;
pub mod swapchain;
#[cfg(target_os = "linux")]
pub mod syncobj;
pub mod target;
pub mod textures;
pub mod world;
#[cfg_attr(not(target_os = "linux"), path = "native_wsi.rs")]
pub mod wsi;

use ash::vk;
use std::fmt;

pub use arena::{ArenaBlock, ArenaWriter, MappedTable};
pub use bindings::{Binding, MappedTables, SceneBindings, TableId};
pub use device::{DeviceConfig, DeviceInfo, DeviceShared, Gpu};
pub use frame::{
    AcquireWait, AtlasUpload, CopyRegion, FrameEncoder, FrameFence, FramePool, FrameTimes,
    GridParams, LevelCopy, LoadKind, PresentWait, SubmitInfo, Submitted, TexCopy,
};
pub use lince_wire::{BlockGrant, TableWriter};
pub use memory::{Buffer, Image};
pub use pipelines::PipelineSet;
pub use staging::{StagingRing, StagingSlice};
pub use target::{OffscreenTarget, TargetImage};
pub use textures::{IMAGE_FORMAT, ImageTexture, MAX_TEXTURES, TexKind, TextureSet, UploadBuffer};

#[derive(Debug)]
pub enum GpuError {
    Vk(vk::Result, &'static str),
    Missing(String),
    Shader(String),
    Exhausted(&'static str),
    Platform(String),
}

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GpuError::Vk(r, what) => write!(f, "{what}: {r:?}"),
            GpuError::Missing(s) => write!(f, "device lacks: {s}"),
            GpuError::Shader(s) => write!(f, "shader: {s}"),
            GpuError::Exhausted(s) => write!(f, "exhausted: {s}"),
            GpuError::Platform(s) => write!(f, "platform: {s}"),
        }
    }
}

impl std::error::Error for GpuError {}

impl From<lince_wire::MappedError> for GpuError {
    fn from(e: lince_wire::MappedError) -> Self {
        GpuError::Exhausted(match e {
            lince_wire::MappedError::NotOwned => "arena block not owned by this writer",
            lince_wire::MappedError::OutOfBounds => "write past the end of mapped memory",
            lince_wire::MappedError::NotInRange => "mapped table slot outside this writer's range",
            lince_wire::MappedError::Unmapped => "memory is not mapped",
        })
    }
}

pub type GpuResult<T> = Result<T, GpuError>;

pub(crate) trait VkCtx<T> {
    fn ctx(self, what: &'static str) -> GpuResult<T>;
}

impl<T> VkCtx<T> for Result<T, vk::Result> {
    #[inline]
    fn ctx(self, what: &'static str) -> GpuResult<T> {
        self.map_err(|e| GpuError::Vk(e, what))
    }
}
