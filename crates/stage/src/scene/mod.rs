pub mod alloc;
pub mod chunk;
pub mod damage;
pub mod drawlist;
pub mod nodes;
pub mod overlay;
pub use lince_stage_scene::{statics, types};
pub mod streams;
pub(crate) mod summary;
pub mod table;

use crate::gpu::bindings::TableId;
use table::Table;
use types::{ClipGpu, InnerGpu, NONE, RasterEntry, RootGpu, SurfaceGpu};

pub const STAGE_INNER_SLOTS: u32 = lince_wire::slots::INNER;
pub const STAGE_CLIP_SLOTS: u32 = lince_wire::slots::CLIP;
pub const STAGE_STYLE_SLOTS: u32 = lince_wire::slots::STAGE_STYLES;
pub const STAGE_SURFACE_SLOTS: u32 = lince_wire::slots::SURFACE;

#[derive(Debug)]
pub struct Tables {
    pub roots: Table<RootGpu>,
    pub inners: Table<InnerGpu>,
    pub clips: Table<ClipGpu>,
    pub surfaces: Table<SurfaceGpu>,
    pub exact_base: Table<u32>,
    pub ladder_base: Table<u32>,
    pub raster_entries: Table<RasterEntry>,
    pub curve_base: Table<u32>,
    pub curves: Table<u32>,
}

impl Default for Tables {
    fn default() -> Self {
        Self::new()
    }
}

impl Tables {
    pub fn new() -> Self {
        Tables {
            roots: Table::new(TableId::Roots, RootGpu::default(), 0, 0),
            inners: Table::new(TableId::Inners, InnerGpu::default(), 0, STAGE_INNER_SLOTS),
            clips: Table::new(TableId::Clips, ClipGpu::default(), 1, STAGE_CLIP_SLOTS),
            surfaces: Table::new(TableId::Surfaces, SurfaceGpu::default(), 0, 0),
            exact_base: Table::new(TableId::ExactBase, NONE, 0, 0),
            ladder_base: Table::new(TableId::LadderBase, NONE, 0, 0),
            raster_entries: Table::new(TableId::RasterEntries, RasterEntry::default(), 0, 0),
            curve_base: Table::new(TableId::CurveBase, NONE, 0, 0),
            curves: Table::new(TableId::Curves, 0, 0, 0),
        }
    }

    pub fn reclaim(&mut self, completed: u64) {
        self.roots.reclaim(completed);
        self.inners.reclaim(completed);
        self.clips.reclaim(completed);
        self.surfaces.reclaim(completed);
    }
}
