//! The GPU layer: Vulkan 1.3 through `ash`. One device, one queue (design: `04c` C1, C2).
//!
//! **Every `unsafe` block of the crate is in this module tree**, and each carries its safety
//! argument. The rest of the crate sees only the safe types exported here.
//!
//! Ownership model: every GPU object is owned by a Rust value whose `Drop` destroys it, and every
//! such value holds an `Arc<DeviceShared>`, so the device outlives everything created from it.
//! Persistently mapped memory (arena blocks, the staging ring, append-only tables) is reference
//! counted separately, so a writer on another thread keeps its mapping alive by itself.
//!
//! Frame-path rule: nothing in `frame`, `staging`, `arena` or `tables` panics on a fallible
//! Vulkan call. They return [`GpuError`] and the caller skips the frame.

pub mod arena;
pub mod backdrop;
pub mod bindings;
pub mod cache;
pub mod cache_file;
pub mod capture;
pub mod device;
pub mod driver_env;
pub mod fence;
pub mod frame;
pub mod freq;
pub mod gradient;
pub(crate) mod heap;
pub mod ledger;
pub(crate) mod loader;
pub mod memory;
pub mod pipelines;
pub mod producer;
pub mod scanout;
pub mod shaders;
pub mod staging;
pub mod swapchain;
pub mod syncobj;
pub mod target;
pub mod textures;
pub mod world;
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

/// Error of the GPU layer.
#[derive(Debug)]
pub enum GpuError {
    /// A Vulkan call failed; the string names the call.
    Vk(vk::Result, &'static str),
    /// The device lacks something the design requires.
    Missing(String),
    /// Shader translation or validation failed.
    Shader(String),
    /// A fixed-size resource is exhausted (staging ring, frame slots, arena blocks, table capacity).
    Exhausted(&'static str),
    /// The loader or a window-system object could not be obtained.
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

/// Attaches the name of the failing call to a `VkResult`.
pub(crate) trait VkCtx<T> {
    fn ctx(self, what: &'static str) -> GpuResult<T>;
}

impl<T> VkCtx<T> for Result<T, vk::Result> {
    #[inline]
    fn ctx(self, what: &'static str) -> GpuResult<T> {
        self.map_err(|e| GpuError::Vk(e, what))
    }
}
