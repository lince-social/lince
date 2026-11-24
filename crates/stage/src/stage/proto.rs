//! Messages between the Stage and the other threads (design: `02b` §4.1 `Txn`, `02e` §10.1
//! `UiEvent`, `04c` C2.3, C10).
//!
//! No serialisation: plain values through wait-free rings. A transaction is applied whole,
//! between two frames; an item is never shown with chunks from one layout and tables from
//! another. Everything that crosses to Content or Dynamics is defined in `lince-wire`; what
//! remains here is the proof driver's control of the Stage.

use crate::time::Ns;

/// The messages between the Stage, Content and Dynamics are the contract of `lince-wire`.
pub use lince_wire::{
    AreaChange, ChunkPatch, DynCmd, DynEvent, EdgeSpec, FocusChange, FocusRequest, FreeMsg, ItemId, ItemUpdate, PropPatch, ShellRequest, Txn, UiEvent, WindowId,
};

/// What a view draws, as the Stage holds it: for tests on any host (DECISIONS.md D-60).
#[derive(Clone, Debug, Default)]
pub struct ViewProbe {
    pub view: u32,
    pub output: usize,
    /// Frames composed on the view's output so far.
    pub frames: u64,
    /// The view's visible rows, bottom to top, with their level of detail.
    pub visible: Vec<(crate::shell::placements::Row, lince_wire::Lod)>,
    /// The draw list.
    pub commands: Vec<crate::scene::types::DrawCmd>,
    /// Every prim the list draws, in draw order, read back from the arena.
    pub prims: Vec<lince_wire::Prim>,
    pub centre: [f64; 2],
    pub zoom: f64,
}

/// Driver → Stage: what the proof's scenarios do to the Stage. Stands in for device input and
/// shell commands.
#[derive(Clone, Debug)]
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
    /// Answer with what a view draws.
    Probe { view: u32, reply: std::sync::mpsc::Sender<ViewProbe> },
    Stop,
}
