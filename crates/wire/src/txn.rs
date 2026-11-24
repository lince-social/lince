//! Content → Stage: transactions (design: `02b` §4.1 `Txn`, `04c` C2.3, C3, C12.1–C12.2;
//! DECISIONS.md D-31, D-45 of the Stage).
//!
//! A transaction is applied whole, between two frames: an item is never shown with chunks from
//! one layout and tables from another, and a hit map is swapped with the chunks it describes
//! (N1).

use crate::event::{ItemId, WindowId};
use crate::geom::Rect;
use crate::gpu::{ArenaRange, GlyphUses, StyleId};
use crate::hit::HitMap;
use crate::time::InputSeq;
use std::sync::Arc;

/// Index of a font face in the process's font database.
pub type FaceId = u16;

/// One atomic change of content.
#[derive(Debug, Default)]
pub struct Txn {
    /// Content's turn counter.
    pub turn: u64,
    /// Newest input whose effects are included. Input that changed nothing is still acknowledged
    /// by a transaction that only raises this.
    pub covers_input: InputSeq,
    pub items: Vec<ItemUpdate>,
    pub shell: Vec<ShellRequest>,
    /// Append-only table entries this transaction is the first to use, so the Stage can ask
    /// workers for rasters without touching font data.
    pub font_defs: Vec<FontDef>,
    pub glyph_defs: Vec<GlyphDef>,
    /// Content's native keyboard focus changed inside native content: the item that now holds
    /// it (`Some(None)`: no native item). The Stage's focus record follows (C12.2).
    pub focused: Option<Option<ItemId>>,
    /// Focus leaves native content (a program window, the previous target). See
    /// [`FocusChange`].
    pub focus_change: Option<FocusChange>,
}

impl Txn {
    /// Empties the transaction for reuse, keeping its allocations.
    pub fn clear(&mut self) {
        self.turn = 0;
        self.covers_input = 0;
        self.items.clear();
        self.shell.clear();
        self.font_defs.clear();
        self.glyph_defs.clear();
        self.focused = None;
        self.focus_change = None;
    }

    /// Whether the transaction changes nothing (it may still acknowledge input).
    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.shell.is_empty() && self.font_defs.is_empty() && self.glyph_defs.is_empty() && self.focused.is_none() && self.focus_change.is_none()
    }
}

/// Focus leaving native content, decided by Content (C12.2). `at_seq` is the last input Content
/// handled under the old focus; Content acts on no native key, button or scroll after it until
/// focus returns. The Stage re-delivers the input it had already sent with a later sequence to the
/// new target, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusChange {
    pub to: FocusRequest,
    pub at_seq: InputSeq,
}

/// Where focus goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusRequest {
    Item(ItemId),
    Window(WindowId),
    /// The target that had focus before the current native item took it.
    Previous,
    None,
}

/// Changes to one item.
#[derive(Debug, Default)]
pub struct ItemUpdate {
    pub item: ItemId,
    pub chunks: Vec<ChunkPatch>,
    pub props: Vec<PropPatch>,
    /// `Some(x)` replaces the item's opaque rectangle (item-local) by `x`.
    pub opaque: Option<Option<Rect>>,
    /// `Some(map)` replaces the item's hit regions; swapped together with the chunks of this
    /// update. The Stage keeps the two newest maps and tests a press against the one whose
    /// content has reached that screen (C12.3).
    pub hit: Option<Arc<HitMap>>,
}

/// A change to an item's chunk list. Ranges are in Content's arena blocks, fully written before
/// the transaction is pushed; the replaced range comes back through the free ring.
#[derive(Debug)]
pub enum ChunkPatch {
    /// Sets or replaces the summary chunk (frame plus title, C3).
    Summary { range: ArenaRange, bounds: Rect, flags: u32, glyph_uses: Option<GlyphUses> },
    /// Replaces Live chunk `slot`; the chunk count is unchanged (the Stage patches one command).
    Replace { slot: u32, range: ArenaRange, bounds: Rect, flags: u32, glyph_uses: Option<GlyphUses> },
    /// Inserts a Live chunk at `at`.
    Insert { at: u32, range: ArenaRange, bounds: Rect, flags: u32, glyph_uses: Option<GlyphUses> },
    /// Removes Live chunk `slot`.
    Remove { slot: u32 },
}

/// A change to an item's inner nodes and clips. Content allocates the slot (at or above the
/// fixed boundary of [`crate::gpu::slots`]), writes that number into the prims it encodes, and
/// describes the node here; the Stage composes the transform, sets the owning root and writes the
/// table entry (C2.3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PropPatch {
    /// A new inner node: `xf` is the 2×3 affine node-local → item-local, column major
    /// `[c0.x, c0.y, c1.x, c1.y, t.x, t.y]`; `flags` from [`crate::gpu::inner_flags`].
    Add { slot: u32, xf: [f32; 6], flags: u32, opacity: f32 },
    /// New local transform of an existing node.
    SetLocal { slot: u32, xf: [f32; 6] },
    /// New opacity of an existing node.
    SetOpacity { slot: u32, opacity: f32 },
    Remove { slot: u32 },
    /// An item-level clip: a rectangle (x, y, w, h) in the space of inner node `node`, with
    /// corner radii (top-left, top-right, bottom-right, bottom-left).
    AddClip { slot: u32, node: u32, rect: [f32; 4], radii: [f32; 4] },
    RemoveClip { slot: u32 },
}

/// A relation arrow of a data-bound view: one `Edge` prim between the boxes of two items.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeSpec {
    pub a: ItemId,
    pub b: ItemId,
    pub style: StyleId,
    /// Premultiplied literal.
    pub colour: u32,
    /// `prim_flags::ARROW_A | ARROW_B`.
    pub flags: u32,
}

/// Requests to the Stage's shell.
#[derive(Debug)]
#[non_exhaustive]
pub enum ShellRequest {
    /// Replaces the edge set owned by item `owner` (a relation view). The edges are drawn in
    /// the owner's workspace, under the items.
    SetEdges { owner: ItemId, edges: Vec<EdgeSpec> },
    /// Content's arena is full: answered by [`crate::UiEvent::Block`].
    NeedBlock,
    /// A picture for image slot `slot` (at or above `slots::SURFACE`): premultiplied RGBA8,
    /// sRGB-encoded, rows of `width × 4` bytes, `height` rows. `Image` prims that name the slot
    /// draw nothing until the texture is ready, then the Stage damages them.
    Image { slot: u32, width: u32, height: u32, pixels: Arc<[u8]> },
    /// The image of `slot` is no longer used; the slot comes back as [`crate::FreeMsg::Surface`].
    DropImage { slot: u32 },
    /// Content decided that a press on `node` became a drag (5 px of travel): the item follows
    /// the pointer until the release (`Grab::ContentDrag`).
    StartDrag { item: ItemId },
}

/// A font instance the Stage must learn about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontDef {
    pub font_inst: u32,
    pub face: FaceId,
    /// Logical px per em.
    pub size: f32,
}

/// A glyph slot the Stage must learn about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlyphDef {
    pub slot: u32,
    pub face: FaceId,
    /// Glyph id in its face.
    pub gid: u16,
    /// Dense index among the used glyphs of the face.
    pub g_local: u32,
}
