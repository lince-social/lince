//! GPU data of the scene (design: `04c` C2–C4): primitives and tables, arena ranges, chunks,
//! Stage-encoded streams, the cached draw list and damage.
//!
//! Everything in this module is plain data and algorithms over it; nothing here touches the
//! GPU. The `gpu` module carries the bytes, the `stage` module drives both.

pub mod alloc;
pub mod chunk;
pub mod damage;
pub mod drawlist;
pub mod nodes;
pub mod overlay;
pub mod statics;
pub mod streams;
pub mod table;
pub mod types;

use crate::gpu::bindings::TableId;
use table::Table;
use types::{ClipGpu, InnerGpu, NONE, RasterEntry, RootGpu, SurfaceGpu};

/// Slots of `inners` below this belong to the Stage; Content allocates the rest (C2.3).
/// DECISIONS.md D-08.
pub const STAGE_INNER_SLOTS: u32 = lince_wire::slots::INNER;
/// Slots of `clips` below this belong to the Stage (placement-level clips, portals). Slot 0 is
/// "no clip".
pub const STAGE_CLIP_SLOTS: u32 = lince_wire::slots::CLIP;
/// Style ids below this belong to the Stage (streams); Content interns the rest.
pub const STAGE_STYLE_SLOTS: u32 = lince_wire::slots::STAGE_STYLES;
/// Surface slots below this belong to the Stage (program surfaces); Content allocates image
/// slots from here up.
pub const STAGE_SURFACE_SLOTS: u32 = lince_wire::slots::SURFACE;

/// The mutable tables: one copy each (C2.1 `Tables`).
#[derive(Debug)]
pub struct Tables {
    pub roots: Table<RootGpu>,
    pub inners: Table<InnerGpu>,
    pub clips: Table<ClipGpu>,
    pub surfaces: Table<SurfaceGpu>,
    pub exact_base: Table<u32>,
    pub ladder_base: Table<u32>,
    pub raster_entries: Table<RasterEntry>,
    /// Glyph slot → first word of its curves, or `NONE` (C6, the curve path).
    pub curve_base: Table<u32>,
    /// The curve words of every glyph that has them (`text::curves` layout). Append-only.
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
            // A root slot is a placement row; the Stage hands out no root slots itself yet.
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

    /// Every frame up to `completed` has finished: freed slots become reusable (G5).
    pub fn reclaim(&mut self, completed: u64) {
        self.roots.reclaim(completed);
        self.inners.reclaim(completed);
        self.clips.reclaim(completed);
        self.surfaces.reclaim(completed);
    }
}
