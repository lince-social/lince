//! The contract between the threads of the interface core.
//!
//! Every type that crosses from one thread to another, and every record a thread other than the
//! Stage writes into GPU memory, is defined here, together with the rings that carry them. The
//! Stage (`lince-stage`), Content (`lince-content`) and Dynamics (`lince-dynamics`) depend on this
//! crate and not on each other. Only the Stage workstream edits it; another workstream that needs
//! a change asks the coordinator, with the exact type and the reason.
//!
//! Design references: `04c-rendering-core.md` C2 (GPU data), C3 (demand), C10 (dynamics
//! sampling), C12 (input targeting); `02a` §1.1 (rings); `02b` §4.1 (transactions); `05n` §2.
//!
//! # The threads and what crosses between them
//!
//! ```text
//!            UiEvent ring (ordered)            ┌──────────┐   DynCmd           ┌──────────┐
//!   ┌──────────────────────────────────────────►│          ├───────────────────►│          │
//!   │        free ring (FreeMsg)                │  STAGE   │   PoseSnapshot,    │ DYNAMICS │
//! ┌─┴───────┐◄───────────────────────────────── │  epoll   │◄───────────────────┤  parks   │
//! │ CONTENT │  Txn ring                         │          │   DynEvent         │          │
//! │  parks  ├──────────────────────────────────►│          │                    └─┬────▲───┘
//! └──┬───▲──┘  prims written straight into      └──────────┘                      │    │
//!    │   │     mapped arena blocks (ArenaWriter)       DynContentEvent (Record writes)  │
//!    │   └───────────────────────────────────────────────────────────────────────────┘    │
//!    └────────────────────────────────────────── DynCmd (rules, receipts, links) ──────────┘
//! ```
//!
//! | Type | From → to | Role |
//! | --- | --- | --- |
//! | [`UiEvent`] | Stage → Content | Keys (with their text) and input-method events, pointer events on native controls (with the control's binding generation), focus changes, commands, Area crossings, demand per item, box sizes with their serial, scroll offsets, selection requests and pastes, assistive actions, arena blocks, spawned cards and their Areas' ids, one-shot frame callbacks, stop. Ordered; only scroll offsets are coalesced |
//! | [`FreeMsg`] | Stage → Content | Arena ranges, inner and clip slots, image slots, hit maps and emptied transactions whose last frame has completed (G5) |
//! | [`Txn`] | Content → Stage | One atomic change: per item ([`ItemUpdate`]) chunk swaps ([`ChunkPatch`]), inner nodes with parents, clips and Stage-owned scrollers ([`PropPatch`]), opaque region, hit map, size serial and natural size; shell requests ([`ShellRequest`]: edges, blocks, images, drags, selection, paste; cards for result rows with their arrangement and Areas, [`cards`]; frame callbacks); first-used font and glyph definitions; focus reports ([`FocusChange`]); input-method state ([`ImeState`]); the newest input it covers |
//! | [`Prim`], [`Style`], [`FontInstGpu`], [`GlyphInfo`] | Content → GPU | Written by Content into mapped memory through [`ArenaWriter`] and [`TableWriter`] before the transaction that names them |
//! | [`HitMap`], [`HitRegion`] | Content → Stage | Where an item's controls are, swapped with its chunks; the Stage hit-tests against them |
//! | [`PoseSnapshot`] | Dynamics → Stage | Poses and velocities of the bodies that changed, in ascending rows, through an exchange slot that always holds the newest ([`snapshot_slot`]); returned for reuse |
//! | [`DynCmd`] | Stage, Content → Dynamics | Wake, settle, held cards (Stage); worlds, bodies, Areas, links, batches, rules, receipts (Stage and Content, each its part) |
//! | [`DynEvent`], [`AreaChange`] | Dynamics → Stage | Leaving rest; Area crossings; Area scale; batches placed |
//! | [`DynContentEvent`] | Dynamics → Content | Record changes the triggers decide, suspensions and pauses, influence reports, batches |
//! | [`ContentGrants`] | Stage → Content, once | Content's first arena block and its parts of the append-only tables |
//! | [`Heartbeat`] | Content, Stage → watchdog | "Running since, in what": overrun records (`05n` §8) |
//! | [`FontDb`] | Program → Content and Stage, once | The font faces by [`FaceId`]: the same `Arc` on both sides |
//! | [`stepping`] | Kernel master ↔ every simulation domain | The stepping interface of the time and event kernel (M5): time and event order, ports with units and causality, advance to a time, get and set state |
//!
//! # Rules every user of this crate keeps
//!
//! - **G1** Published prims and styles are never modified: a change is a new range or a new id,
//!   then a swap. Content writes a range, then pushes the transaction that names it.
//! - **G5** A slot or range comes back (through [`FreeMsg`]) only after the last frame that could
//!   read it has completed. Content reuses only what came back.
//! - **N1** A hit map is published in the same [`ItemUpdate`] as the chunks it describes.
//! - **F1–F3** (C12) Every key, button and scroll has one [`InputSeq`] and acts on exactly one
//!   target; a press acts on the control that was displayed, or on nothing: Content drops a press
//!   whose node no longer exists with the event's `bind_gen`, and drops its release with it.
//! - Slot spaces are split at the fixed boundaries of [`gpu::slots`]: Content allocates inner,
//!   clip, style and image slots at or above them.
//! - No ring blocks. A full ring keeps the item on the producer's side ([`Sender::send`] spills);
//!   call [`Sender::flush`] at the start of each turn.
//!
//! # Making the rings
//!
//! [`links::channels`] creates every ring at once: the Stage's ends ([`StageEnds`]) wake an
//! eventfd for its `epoll` loop; Content's and Dynamics' ends park their thread, binding to it the
//! first time the thread arms its wake.

#![forbid(unsafe_code)]
#![warn(missing_debug_implementations)]

pub mod cards;
pub mod container;
pub mod drag;
pub mod dynamics;
pub mod effect_inputs;
pub mod effects;
pub mod event;
pub mod files;
pub mod fonts;
pub mod geom;
pub mod gpu;
pub mod hit;
pub mod input;
pub mod links;
pub mod magnify;
pub mod mapped;
pub mod media;
pub mod overlay;
pub mod scale;
pub mod screen;
pub mod stepping;
pub mod sync;
pub mod time;
pub mod txn;
pub mod unvalidated;
pub mod watchdog;

pub use cards::{
    AnchoredLayout, AreaDef, Arrangement, CardPoint, DrawnArea, NO_GROUP, SpawnMode, SpawnRow,
    TargetAnchor, TargetBinding,
};
pub use drag::{DragActions, DragBytes, DragData, DropAction, DropAt, PreviewAt};
pub use dynamics::{
    AreaAcceleration, AreaChange, AreaId, AreaRules, AreaSpec, Axis, BatchId, BodyChange, BodyKind,
    BodySpec, Change, Conflict, DT, Decimal, DynCmd, DynContentEvent, DynEvent, Edge, Force,
    ForceKind, ForceLaw, GraphLayout, GroupId, Immunity, Influence, InfluenceLine, PauseReason,
    Pose, PoseSnapshot, QuantityOp, Reach, RecordKey, RecordSet, Row, Rule, Shape, Sort, StaticId,
    StaticShape, TICK_HZ, TICK_NS, Vel, WorldId, WorldSettings, body_flags,
};
pub use effects::{EffectDiagnostic, source_revision};
pub use event::{
    AccessAction, FreeMsg, ImeEvent, ItemId, Keysym, Lod, Mods, PenSample, Placed, PointerKind,
    PointerSource, SwitchEntry, SwitcherEvent, UiEvent, ValuePhase, WindowId, button,
};
pub use files::{FileGrant, FileMode, FileScope};
pub use fonts::{Face, FontDb};
pub use geom::Rect;
pub use gpu::{
    ArenaRange, FontInstGpu, GlyphInfo, GlyphUses, Kind, Prim, Style, StyleId, chunk_flags,
    inner_flags, premul_rgba8, prim_flags, slots,
};
pub use hit::{CursorShape, HitMap, HitRegion, HitShape, NodeRef, ValueTrack, hit_flags};
pub use links::{ContentEnds, ContentGrants, DynamicsEnds, StageEnds, channels};
pub use mapped::{
    ArenaWriter, BlockGrant, BlockMemory, MappedError, PlainBlock, PlainTable, TableMemory,
    TableWriter,
};
pub use overlay::{OverlayAt, OverlayShape};
pub use sync::{
    LossySender, Receiver, Sender, SnapshotPublisher, SnapshotReader, ThreadStats, Wake,
    lossy_ring, mailbox, merge_unread, snapshot_slot,
};
pub use time::{InputSeq, Ns, now_ns};
pub use txn::{
    ChunkPatch, EdgeSpec, FaceId, FocusChange, FocusRequest, FontDef, GlyphDef, ImeState,
    ItemUpdate, PropPatch, ShellRequest, TabOut, Txn,
};
pub use watchdog::{Heartbeat, Label};
