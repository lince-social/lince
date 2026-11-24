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
