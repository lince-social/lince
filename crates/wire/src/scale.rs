//! Independent World cameras rendered into image slots. All transforms are already
//! relative to the root chosen by this view. No conversion to the workspace origin.
use bytemuck::{Pod, Zeroable};
use std::sync::Arc;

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
    pub deadline: std::time::Instant,
    pub on_time: Arc<std::sync::atomic::AtomicU64>,
    pub counted: std::sync::atomic::AtomicBool,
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
