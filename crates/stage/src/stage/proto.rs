//! Messages between the Stage and the other threads (design: `02b` §4.1 `Txn`, `02e` §10.1
//! `UiEvent`, `04c` C2.3, C10).
//!
//! No serialisation: plain values through wait-free rings. A transaction is applied whole,
//! between two frames; an item is never shown with chunks from one layout and tables from
//! another.

use crate::geom::Rect;
use crate::gpu::BlockGrant;
use crate::measure::InputSeq;
use crate::scene::alloc::ArenaRange;
use crate::scene::chunk::GlyphUses;
use crate::shell::EdgeRec;
use crate::shell::view::Lod;
use crate::text::shape::{FontDef, GlyphDef};
use crate::time::Ns;

/// Slot of an item in the scene's item table.
pub type ItemId = u32;

/// Stage → Content.
#[derive(Debug)]
pub enum UiEvent {
    /// A key for the focused item. Never merged; delivered in device order (N2).
    Key { seq: InputSeq, item: ItemId, code: u32, pressed: bool, time_ns: Ns },
    /// What the views ask of an item's content: the maximum level over all views.
    Demand { item: ItemId, level: Lod, scale: f32 },
    /// The box an item is laid out for.
    Configure { item: ItemId, size: [f32; 2], px_per_logical: f32 },
    /// A further arena block for Content's allocator.
    Block { index: u16, grant: BlockGrant },
    /// Shut down: finish the turn and exit.
    Stop,
}

/// Stage → Content, through the free ring: things whose last frame has completed (G5). Not a
/// wake-up source; Content picks them up on its next turn.
#[derive(Debug)]
pub enum FreeMsg {
    /// An arena range no frame draws any more, with the glyph list of its chunk (dropped by
    /// Content, so the Stage frees no memory on its own thread).
    Chunk { range: ArenaRange, glyph_uses: Option<GlyphUses> },
    /// An inner slot no frame reads any more.
    Inner(u32),
    /// A clip slot no frame reads any more.
    Clip(u32),
    /// An applied transaction, emptied, for reuse.
    Txn(Box<Txn>),
}

/// Content → Stage: one atomic change of content.
#[derive(Debug, Default)]
pub struct Txn {
    pub turn: u64,
    /// Newest input whose effects are included.
    pub covers_input: InputSeq,
    pub items: Vec<ItemUpdate>,
    pub shell: Vec<ShellRequest>,
    /// Append-only table entries first used by this transaction.
    pub font_defs: Vec<FontDef>,
    pub glyph_defs: Vec<GlyphDef>,
}

impl Txn {
    pub fn clear(&mut self) {
        self.turn = 0;
        self.covers_input = 0;
        self.items.clear();
        self.shell.clear();
        self.font_defs.clear();
        self.glyph_defs.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.shell.is_empty() && self.font_defs.is_empty() && self.glyph_defs.is_empty()
    }
}

/// Changes to one item.
#[derive(Debug)]
pub struct ItemUpdate {
    pub item: ItemId,
    pub chunks: Vec<ChunkPatch>,
    pub props: Vec<PropPatch>,
    /// `Some(x)` replaces the item's opaque rectangle by `x`.
    pub opaque: Option<Option<Rect>>,
}

/// A change to an item's chunk list.
#[derive(Debug)]
pub enum ChunkPatch {
    /// Sets or replaces the summary chunk (frame plus title).
    Summary { range: ArenaRange, bounds: Rect, flags: u32, glyph_uses: Option<GlyphUses> },
    /// Replaces Live chunk `slot`; the chunk count is unchanged.
    Replace { slot: u32, range: ArenaRange, bounds: Rect, flags: u32, glyph_uses: Option<GlyphUses> },
    /// Inserts a Live chunk at `at`.
    Insert { at: u32, range: ArenaRange, bounds: Rect, flags: u32, glyph_uses: Option<GlyphUses> },
    /// Removes Live chunk `slot`.
    Remove { slot: u32 },
}

/// A change to an item's inner nodes. Content allocates the slot (above the fixed boundary),
/// writes that number into the prims it encodes, and describes the node; the Stage composes
/// the transform, sets `InnerGpu.root` and writes the value (C2.3).
#[derive(Clone, Copy, Debug)]
pub enum PropPatch {
    Add { slot: u32, xf: [f32; 6], flags: u32, opacity: f32 },
    SetLocal { slot: u32, xf: [f32; 6] },
    Remove { slot: u32 },
    /// An item-level clip: a slot Content picked, a rectangle in the space of inner node `node`.
    AddClip { slot: u32, node: u32, rect: [f32; 4], radii: [f32; 4] },
    RemoveClip { slot: u32 },
}

/// Requests to the shell.
#[derive(Debug)]
pub enum ShellRequest {
    /// Edge list of a data-bound view.
    SetEdges { workspace: u8, edges: Vec<EdgeRec> },
    /// Content's arena is full.
    NeedBlock,
}

/// Stage → Dynamics.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DynCmd {
    /// Start stepping.
    Wake,
    /// Come to rest: publish a final snapshot with `settled` and park.
    Settle,
    Stop,
}

/// Dynamics → Stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DynEvent {
    /// The world left rest: snapshots are being published again.
    Awake,
}

/// Driver → Stage: what the proof's scenarios do to the Stage. Stands in for device input and
/// shell commands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StageCtl {
    /// A key press from a device, with its device timestamp.
    Key { code: u32, t_dev: Ns },
    /// Keyboard focus to an item.
    Focus { item: ItemId },
    /// Camera of a view.
    Camera { view: u32, centre: [f64; 2], zoom: f64 },
    /// Continuous pan: the centre moves back and forth along x between `x0` and `x1` at
    /// `speed` units per second. Stage-driven, like held navigation keys.
    Sweep { view: u32, x0: f64, x1: f64, speed: f64 },
    SweepStop { view: u32 },
    /// Wake or settle the workspace's dynamics.
    Dynamics { awake: bool },
    /// Mark an output fully damaged (a forced redraw).
    Redraw { output: u8 },
    /// Move an authored placement: the Stage writes one root and damages old ∪ new.
    Move { item: ItemId, x: f64, y: f64 },
    /// Read an output's image back into the shared status. Blocks the Stage until the GPU is
    /// idle: tests and image dumps only.
    Snapshot { output: u8 },
    Stop,
}
