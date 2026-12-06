//! The saved-scene model of the interface core and its operations: pure data, no I/O.
//!
//! What survives a restart of the canvas (`02a` §2.1, `02c` §6.1, `02f` Part 15): placements
//! with persistent ids, workspaces with their cameras, arrangement and stacking order, Areas,
//! groups, rooms, outputs and settings. Every change to it is one [`SceneOp`]; applying an op to
//! a [`Scene`] returns its guarded inverse, from which [`UndoHistory`] undoes user actions without
//! overwriting later changes (R20).
//!
//! The Stage emits these ops; the journal (`lince-journal`) stores them and keeps a copy of the
//! scene. This crate opens no file and starts no thread, so the Stage may depend on it (I1).
//! Owned by the Program workstream; decisions are in `crates/interface/DECISIONS.md` (J-*).
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`pid`] | Persistent ids |
//! | [`ids`] | The kinds of durable identity of model documents, typed over `Pid` |
//! | [`doc`] | Model documents: definitions with slots, placements with poses and frame parents, occurrences, Record bindings, mounts on supporting faces, and their ops |
//! | [`model`] | The saved scene |
//! | [`op`] | Scene operations, how they apply, their guarded inverses |
//! | [`undo`] | Receipts of the last 16 user actions, checked before they apply |
//! | [`spatial`] | A workspace's 3D records: materials, lights, terrain effects, models, lighting |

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
