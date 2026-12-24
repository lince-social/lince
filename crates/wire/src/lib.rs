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
