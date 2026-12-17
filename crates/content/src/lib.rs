//! The Content thread of the interface core (`04c` C11, `02b` Parts 4–5, `02c` Parts 6–7,
//! `02f` Part 16; examples `05e`, `05b`, `05f`, `05h` §8–9).
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`reactive`] | values that name their readers, computations, turns, scopes, named events |
//! | [`rows`], [`style`] | components as rows; interned styles |
//! | [`template`] | a definition compiled once, instanced many times |
//! | [`layout`], [`list`] | five passes with boundaries; Stage-owned scrolling; virtual lists |
//! | [`text`] | the word path, Parley paragraphs and fields, sessions, keys |
//! | [`markdown`] | a body cut into blocks with stable ids, shown as rows |
//! | [`term`] | the terminal: published screens, the history the Stage scrolls, rows from cells |
//! | [`encode`] | rows into primitives in granted arena blocks; chunks, props, hit maps |
//! | [`store`], [`bus`] | the Record store; the row changes it takes in |
//! | [`runs`] | long work the user can Stop: progress latest-only, data at its end |
//! | [`access`] | the accessibility tree and the name index of the test protocol |
//! | [`files`] | the interface's file picker as components ask for it; grants, never paths |
//! | [`drag`] | native content dragged out of the canvas into programs; native drops |
//! | [`place`] | placements of data-bound views (interim stand-in for `wire`) |
//! | [`previews`] | live previews of workspaces the Stage draws over a node (Overview's cards) |
//! | [`scroll`] | scroll containers of several elements sharing one offset, Content's |
//! | [`columns`] | columns another component adds to an Area's cards (Record extension columns) |
//! | [`content`] | the thread: events, turns, deferred units, the loop |
//! | [`harness`] | a stage double, the test protocol, the "readable" definition |
//! | [`world`] | all Content state and the API components build with |

pub mod access;
pub mod bus;
mod behavior;
pub use behavior::{NativeEvent, NativeEvents};
pub mod code;
pub mod columns;
pub mod content;
pub mod drag;
pub mod effect_preview;
pub mod encode;
pub mod explain;
pub mod field_rows;
pub mod files;
pub mod gate;
pub mod harness;
pub mod held;
pub mod image;
pub mod jobs;
pub mod lang;
pub mod late_face;
pub mod layout;
pub mod list;
pub mod markdown;
pub mod media;
pub mod over_effect;
pub mod place;
pub mod previews;
pub mod reactive;
pub mod remote_cursors;
pub mod rows;
pub mod runs;
mod save_feedback;
pub mod scroll;
pub mod store;
pub mod style;
pub mod template;
pub mod term;
pub mod text;
pub mod theme;
pub mod tint;
pub mod view_state;
pub mod world;

/// The plain data types components use, so that they depend on `content` alone (`05x`).
pub mod vocab {
    pub use lince_wire::cards::{AreaDestination, AreaNavigation, AreaVelocity};
    pub use lince_wire::drag::{DragActions, DragBytes, DragData, DropAt, PreviewAt};
    pub use lince_wire::dynamics::Pose;
    pub use lince_wire::dynamics::{
        AreaId, AreaRules, Conflict, Decimal, GraphLayout, Immunity, PauseReason, QuantityOp,
        RecordSet, Rule,
    };
    pub use lince_wire::effects::{EffectDiagnostic, source_revision};
    pub use lince_wire::files::{FileGrant, FileMode, FileScope};
    pub use lince_wire::overlay::{OverlayAt, OverlayShape};
    pub use lince_wire::screen::{
        CameraOp, CoverRect, PopupSide, ScreenPin, Visible, command, layer,
    };
    pub use lince_wire::{ItemId, Lod, Mods, WindowId};
    pub use lince_wire::{Placed, SwitchEntry, SwitcherEvent};
    pub use lince_wire::{container, unvalidated};
}
