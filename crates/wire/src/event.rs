//! Stage → Content: input, demand and resources, in order (design: `02e` §10.1 `UiEvent`,
//! `04c` C12.1, C3 "demand"; `05n` §2), and the free ring.

use crate::dynamics::AreaChange;
use crate::gpu::{ArenaRange, GlyphUses};
use crate::hit::{HitMap, NodeRef};
use crate::mapped::BlockGrant;
use crate::time::{InputSeq, Ns};
use crate::txn::Txn;
use std::sync::Arc;

/// Slot of a native item in the Stage's item table. Allocated by the Stage when a placement with
/// native content is created; stable for the item's life.
pub type ItemId = u32;

/// Slot of a program window on the Stage.
pub type WindowId = u32;

/// XKB keysym.
pub type Keysym = u32;

/// Modifier state at the time of an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Mods(pub u32);

impl Mods {
    pub const SHIFT: u32 = 1;
    pub const CTRL: u32 = 2;
    pub const ALT: u32 = 4;
    /// The logo key (`Mod` in the default bindings).
    pub const SUPER: u32 = 8;
    pub const CAPS_LOCK: u32 = 16;
    pub const NUM_LOCK: u32 = 32;

    #[inline]
    pub fn has(self, bits: u32) -> bool {
        self.0 & bits == bits
    }
}

/// Which pointer an event comes from (R15: every source is first-class for native content).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum PointerSource {
    #[default]
    Mouse,
    /// A touch point, by its slot.
    Touch(u32),
    /// A tablet tool, by its serial.
    Tablet(u32),
    /// The synthetic pointer of hand tracking.
    Hand,
}

/// Mouse buttons (evdev codes).
pub mod button {
    pub const LEFT: u32 = 0x110;
    pub const RIGHT: u32 = 0x111;
    pub const MIDDLE: u32 = 0x112;
}

/// What happened to a pointer over a native control.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointerKind {
    Enter,
    Leave,
    /// Only inside regions that asked for it ([`crate::hit::hit_flags::WANTS_MOTION`]).
    Motion,
    /// `clicks`: 1, 2 or 3 (counted on the Stage: ≤ 400 ms and ≤ 4 px apart).
    Press { button: u32, clicks: u8 },
    Release { button: u32 },
    /// A wheel or touchpad scroll over a region that scrolls: `delta` in logical px, `steps` in
    /// wheel steps (fractional for fine steps).
    Wheel { delta: [f32; 2], steps: [f32; 2] },
    /// The press was taken over by a shell gesture (a drag that moves the item): forget it.
    Cancel,
}

/// One sample of a pen or touch point.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct PenSample {
    /// In the node space of the region.
    pub pos: [f32; 2],
    pub pressure: f32,
    pub tilt: [f32; 2],
    pub rotation: f32,
    pub time: Ns,
}

/// Level of detail of a placement in a view (C3).
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Lod {
    #[default]
    Hidden = 0,
    /// No room for a label: one flat quad from the placement row.
    Proxy = 1,
    /// Frame plus the title at a constant device size.
    Summary = 2,
    /// Full content.
    Live = 3,
}

impl Lod {
    #[inline]
    pub fn from_u8(v: u8) -> Lod {
        match v {
            1 => Lod::Proxy,
            2 => Lod::Summary,
            3 => Lod::Live,
            _ => Lod::Hidden,
        }
    }
}

/// Stage → Content, through one ordered ring.
///
/// Keys, buttons, scrolls and focus changes are never merged or dropped and arrive in device
/// order (N2); every variant that stems from a device event carries its [`InputSeq`]. Content
/// states the newest sequence whose effects a transaction contains in [`Txn::covers_input`].
#[derive(Debug)]
#[non_exhaustive]
pub enum UiEvent {
    /// A key for native content. Addressed to an item (a focus scope); Content delivers it to its
    /// own current focus inside native content, whatever item it is addressed to (C12.2).
    Key { seq: InputSeq, item: ItemId, keysym: Keysym, code: u32, pressed: bool, repeat: bool, mods: Mods, time: Ns },
    /// A pointer event on a native control. For a press, `node` and `bind_gen` are those of the
    /// region the user saw: Content acts only if the node exists with that generation, else drops
    /// the press and its release (C12.3). `local` is in the region's node space.
    Pointer { seq: InputSeq, source: PointerSource, item: ItemId, node: NodeRef, bind_gen: u32, kind: PointerKind, local: [f32; 2], mods: Mods, pen: Option<PenSample>, time: Ns },
    /// Pen or touch samples inside a [`crate::hit::hit_flags::WANTS_SAMPLES`] region: not
    /// coalesced, one batch per Content turn.
    PenSamples { item: ItemId, node: NodeRef, samples: Vec<PenSample> },
    /// The Stage moved keyboard focus onto (`gained`) or away from a native item (a click, a
    /// binding, a workspace switch).
    Focus { item: ItemId, gained: bool, by_keyboard: bool },
    /// A binding whose command Content runs.
    Command { seq: InputSeq, item: Option<ItemId>, command: u32 },
    /// A placement crossed Areas of Influence (from Dynamics, translated to the item).
    Area { item: ItemId, change: AreaChange },
    /// What the views ask of an item's content: the maximum level over all views.
    Demand { item: ItemId, level: Lod, scale: f32 },
    /// The box an item is laid out for, in logical px.
    Configure { item: ItemId, size: [f32; 2], px_per_logical: f32 },
    /// A further arena block for Content's allocator (answer to [`crate::ShellRequest::NeedBlock`]).
    Block { index: u16, grant: BlockGrant },
    /// Shut down: finish the turn and exit.
    Stop,
}

/// Stage → Content, through the free ring: things whose last frame has completed (G5). Not a
/// wake-up source; Content picks them up at the start of its next turn. The Stage frees no
/// memory of Content's on its own thread: lists and maps come back here to be dropped.
#[derive(Debug)]
#[non_exhaustive]
pub enum FreeMsg {
    /// An arena range no frame draws any more, with the glyph list of its chunk.
    Chunk { range: ArenaRange, glyph_uses: Option<GlyphUses> },
    /// An inner-node slot no frame reads any more.
    Inner(u32),
    /// A clip slot no frame reads any more.
    Clip(u32),
    /// An image surface slot no frame samples any more; its texture is gone.
    Surface(u32),
    /// A hit map that was replaced and that no output still tests against.
    Hit(Arc<HitMap>),
    /// An applied transaction, emptied, for reuse.
    Txn(Box<Txn>),
}
