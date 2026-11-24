//! The saved scene of the new interface core: its data, the operations that change it, the
//! journal file, snapshots and recovery (`02f` Part 15, `05h` §1, `02a` §2.1).
//!
//! The interaction threads never serialise the scene and never touch a file (J1): every change to
//! saved scene state is one small [`SceneOp`], pushed through a [`Sender`] to the journal thread.
//! That thread appends each op with a checksum, applies it to its own plain copy of the scene,
//! makes it durable within 50 ms, and writes a snapshot from its copy once changes are older than
//! the autosave interval (30 s). Recovery takes the newest readable snapshot and replays the
//! journal after it; a crash loses at most the last 50 ms of scene edits.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`pid`] | Persistent ids |
//! | [`model`] | The saved scene: placements, workspaces with cameras and arrangement, Areas, groups, rooms, outputs, settings |
//! | [`op`] | Scene operations, how they apply, their guarded inverses |
//! | [`undo`] | Undo receipts: the inverses of the last 16 user actions, checked before they apply |
//! | [`codec`] | The explicit on-disk encoding |
//! | [`frame`] | Checksummed frames, file headers |
//! | [`storage`] | The disk as the journal sees it; the directory implementation |
//! | [`snapshot`] | A whole scene as one file |
//! | [`recover`] | Snapshot plus journal tail |
//! | [`core`] | The journal as a state machine in caller-supplied time |
//! | [`service`] | The journal thread and its wait-free senders |
//!
//! Record and text edits are not saved here: they go to the backend's edit journal (`05f` §9).
//! Choices where the design leaves a gap are recorded in `crates/next/DECISIONS.md`.

#![forbid(unsafe_code)]

pub mod codec;
pub mod core;
pub mod frame;
pub mod model;
pub mod op;
pub mod pid;
pub mod recover;
pub mod service;
pub mod snapshot;
pub mod storage;
pub mod undo;

#[cfg(test)]
pub(crate) mod testkit;

pub use crate::core::{Config, JournalCore, Nanos, SnapshotJob, Stats};
pub use model::*;
pub use op::{ApplyError, Batch, Entity, Expect, Guarded, NewPlacement, NewWorkspace, PlacementValue, SceneOp, UndoGroup, WorkspaceValue, ZAt};
pub use pid::Pid;
pub use recover::{Recovered, recover};
pub use service::{Event, FlushError, FlushToken, Journal, Options, Sender};
pub use storage::{DirStorage, Storage};
pub use undo::{Conflict, SceneState, UndoHistory, Undone};
