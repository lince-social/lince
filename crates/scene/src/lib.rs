#![forbid(unsafe_code)]

pub mod doc;
pub mod ids;
pub mod lsq;
pub mod model;
pub mod op;
pub mod pid;
pub mod spatial;
pub mod undo;

#[cfg(any(test, feature = "testkit"))]
pub mod testkit;

pub use model::*;
pub use op::{
    ApplyError, Batch, BatchSink, Entity, Expect, Guarded, NewPlacement, NewWorkspace,
    PlacementValue, SceneOp, UndoGroup, VecSink, WorkspaceValue, ZAt,
};
pub use pid::Pid;
pub use spatial::{
    InstanceSpec, LightKind, LightSpec, Lighting, MaterialSpec, Spatial, TerrainEffectSpec,
    TerrainPreset, Texture,
};
pub use undo::{Conflict, SceneState, UndoHistory, UndoReceipt, Undone};
