use bytemuck::{Pod, Zeroable};
use std::sync::{Arc, atomic::AtomicU64};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub normal: u32,
    pub uv: [f32; 2],
    pub colour: u32,
}

#[derive(Debug, PartialEq)]
pub struct ScaleMesh {
    pub vertices: Arc<[Vertex]>,
    pub indices: Arc<[u32]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScaleInstance {
    pub texels: Arc<[u32]>,
    pub unlit: bool,
    pub frame: u64,
    pub index: u32,
    pub cell: [i32; 3],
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfacePose {
    pub position: [f64; 3],
    pub rotation: [f32; 4],
    pub fov: f32,
    pub travel: crate::screen::SpatialTravel,
    pub speed: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SurfaceAlignment {
    #[default]
    Upright,
    Ground,
    Free,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceContact {
    pub point: [f64; 3],
    pub normal: [f64; 3],
    pub up: [f64; 3],
    pub gravity: [f64; 3],
    pub revision: u64,
    pub alignment: SurfaceAlignment,
}

#[derive(Clone, Debug)]
pub struct WorkspaceSurface {
    pub view: Arc<ScaleView>,
    pub pose: SurfacePose,
    pub alignment: SurfaceAlignment,
    pub seek: bool,
    pub revision: u64,
    pub pitch: f64,
    pub samples: Arc<[f32]>,
    pub sensitivity: f32,
}

#[derive(Debug)]
pub struct ScaleDeadline {
    pub run: Option<Arc<ScaleRun>>,
    pub deadline: std::time::Instant,
    pub on_time: Arc<std::sync::atomic::AtomicU64>,
    pub counted: std::sync::atomic::AtomicBool,
}

#[derive(Debug)]
pub struct ScaleOrbit {
    pub start: std::time::Instant,
    pub cameras: Box<[Arc<ScaleView>]>,
    pub current: std::sync::atomic::AtomicU32,
    pub cancelled: std::sync::atomic::AtomicBool,
}

#[derive(Debug, Default)]
pub struct ScaleRun {
    pub orbit: Option<ScaleOrbit>,
    pub frames: u32,
    pub budget_ns: u64,
    pub submitted: AtomicU64,
    pub drawn_instances: AtomicU64,
    pub incomplete_draws: AtomicU64,
    pub gpu_frames: AtomicU64,
    pub max_gpu_ns: AtomicU64,
    pub gpu_over_budget: AtomicU64,
    pub presented: AtomicU64,
    pub discarded: AtomicU64,
    pub late: AtomicU64,
    pub unknown: AtomicU64,
    pub max_frame_ns: AtomicU64,
    pub over_budget: AtomicU64,
    pub max_interval_ns: AtomicU64,
    pub missed_intervals: AtomicU64,
}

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

#[derive(Clone, Debug, PartialEq)]
pub struct AtomCloud {
    pub submitted: Arc<std::sync::OnceLock<u64>>,
    pub rows: Arc<[[u32; 2]]>,
    pub origin: [f32; 3],
    pub extent: [f32; 3],
    pub selected: std::ops::Range<u32>,
    pub positioned: u32,
}

pub fn atom_radius(species: u8) -> f32 {
    match species {
        1 => 0.24,
        6 => 0.42,
        7 => 0.40,
        8 => 0.38,
        _ => 0.48,
    }
}
