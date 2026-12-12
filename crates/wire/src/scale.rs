//! Independent World cameras rendered into image slots. All transforms are already
//! relative to the root chosen by this view. No conversion to the workspace origin.
use bytemuck::{Pod, Zeroable};
use std::sync::{Arc, atomic::AtomicU64};

/// One vertex of the shared arena, pulled by `vertex_index`. 28 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Vertex {
    pub pos: [f32; 3],
    /// Octahedral unit normal (World octahedral encoding).
    pub normal: u32,
    pub uv: [f32; 2],
    /// sRGB8 RGBA vertex colour.
    pub colour: u32,
}

#[derive(Debug, PartialEq)]
pub struct ScaleMesh {
    pub vertices: Arc<[Vertex]>,
    pub indices: Arc<[u32]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScaleInstance {
    pub frame: u64,
    pub index: u32,
    pub cell: [i32; 3],
    /// Three affine rows. Translation is the residual from the cell origin.
    pub model: [f32; 12],
    pub tint: u32,
    pub mesh: Arc<ScaleMesh>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScaleView {
    pub atoms: Option<AtomCloud>,
    pub tiles: Arc<[TileDraw]>,
    pub root: u64,
    pub metres_per_unit: f64,
    pub cell: [i32; 3],
    pub off: [f32; 3],
    pub projection: [[f32; 4]; 4],
    pub near: f32,
    pub size: [u32; 2],
    pub instances: Arc<[ScaleInstance]>,
}

/// An optional route deadline. Replaced or abandoned frames cannot score.
#[derive(Debug)]
pub struct ScaleDeadline {
    /// Optional bounded replay, measured independently of the first submission deadline.
    pub run: Option<Arc<ScaleRun>>,
    pub deadline: std::time::Instant,
    pub on_time: Arc<std::sync::atomic::AtomicU64>,
    pub counted: std::sync::atomic::AtomicBool,
}

/// A timed sequence for a single packed cloud. Each precomputed camera
/// shares the atom rows and has its own first-submission receipt. Camera
/// n (one-based) is due by start + n × the run's frame budget.
#[derive(Debug)]
pub struct ScaleOrbit {
    pub start: std::time::Instant,
    pub cameras: Box<[Arc<ScaleView>]>,
    /// Latest submitted camera number, or zero until the first submission.
    pub current: std::sync::atomic::AtomicU32,
    pub cancelled: std::sync::atomic::AtomicBool,
}

/// One run of an immutable scene. Stage redraws the layer at each
/// output flip, then matches presentations to submitted frame serials.
/// Missing callbacks leave a short count, never an assumed presentation.
#[derive(Debug, Default)]
pub struct ScaleRun {
    /// When set, sample a camera at record time. The deadline's on-time
    /// counter scores each camera once. Expired slots cannot be recovered.
    pub orbit: Option<ScaleOrbit>,
    /// Requested frame count, capped at 600 by Stage.
    pub frames: u32,
    pub budget_ns: u64,
    pub submitted: AtomicU64,
    pub drawn_instances: AtomicU64,
    pub incomplete_draws: AtomicU64,
    /// Successful timestamp queries spanning the entire Vulkan command buffer.
    pub gpu_frames: AtomicU64,
    pub max_gpu_ns: AtomicU64,
    pub gpu_over_budget: AtomicU64,
    pub presented: AtomicU64,
    pub discarded: AtomicU64,
    pub late: AtomicU64,
    pub unknown: AtomicU64,
    /// Latch to presentation, including the GPU and final composition.
    pub max_frame_ns: AtomicU64,
    pub over_budget: AtomicU64,
    /// Also catch vblanks skipped before a frame was latched.
    pub max_interval_ns: AtomicU64,
    pub missed_intervals: AtomicU64,
}

/// Immutable worker-prepared quantised geometry. Three words per vertex,
/// optionally followed by a 32² mode-6 BC7 colour and a 32² BC5 normal map.
#[derive(Clone, Debug, PartialEq)]
pub struct TileGeometry {
    pub words: Arc<[u32]>,
    pub vertices: u32,
    pub indices: Arc<[u32]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TileDraw {
    pub layer: u32,
    pub tile: u64,
    pub revision: u64,
    pub cell: [i32; 3],
    pub off: [f32; 3],
    pub extent: [f32; 3],
    pub ranges: Vec<std::ops::Range<u32>>,
    pub geometry: Arc<TileGeometry>,
}

/// Å positions as three box-relative u16s, species and flags as two u8s.
/// Source identity and annotations remain on the owner side of the wire.
#[derive(Clone, Debug, PartialEq)]
pub struct AtomCloud {
    /// A fresh receipt for this camera, filled only after its first successful
    /// Stage submission. Shared geometry may outlive many camera receipts.
    pub submitted: Arc<std::sync::OnceLock<u64>>,
    pub rows: Arc<[[u32; 2]]>,
    pub origin: [f32; 3],
    pub extent: [f32; 3],
    pub selected: std::ops::Range<u32>,
    pub positioned: u32,
}

/// Display radius in Å for the structural view. The shader uses this same
/// compact palette for the quad and fragment depth.
pub fn atom_radius(species: u8) -> f32 {
    match species {
        1 => 0.24,
        6 => 0.42,
        7 => 0.40,
        8 => 0.38,
        _ => 0.48,
    }
}
