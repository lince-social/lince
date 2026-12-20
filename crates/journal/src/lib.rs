//! The journal of the saved scene: the journal file, snapshots and recovery (`02f` Part 15,
//! `05h` §1). The scene itself and its operations are `lince-scene`.
//!
//! The interaction threads never serialise the scene and never touch a file (J1): every change to
//! saved scene state is one small [`SceneOp`](lince_scene::SceneOp), pushed through a [`Sender`]
//! to the journal thread. That thread appends each op with a checksum, applies it to its own plain
//! copy of the scene, makes it durable within 50 ms, and writes a snapshot from its copy once
//! changes are older than the autosave interval (30 s). Recovery takes the newest readable
//! snapshot and replays the journal after it; a crash loses at most the last 50 ms of scene edits.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`codec`] | The explicit on-disk encoding of scene records and ops |
//! | [`frame`] | Checksummed frames, file headers |
//! | [`storage`] | The disk as the journal sees it; the directory implementation |
//! | [`snapshot`] | A whole scene as one file |
//! | [`recover`] | Snapshot plus journal tail |
//! | [`core`] | The journal as a state machine in caller-supplied time |
//! | [`service`] | The journal thread and its wait-free senders |
//! | [`model`] | Model documents on the one store: their log, receipts and content-addressed snapshots |
//!
//! Record and text edits are not saved here: they go to the backend's edit journal (`05f` §9).
//! Choices where the design leaves a gap are recorded in `crates/interface/DECISIONS.md`.

#![forbid(unsafe_code)]

pub mod codec;
pub mod codec3d;
pub mod core;
pub mod frame;
pub mod model;
pub mod recover;
pub mod service;
pub mod snapshot;
pub mod storage;
pub mod transfer;
pub mod writer;

#[cfg(test)]
pub(crate) mod testkit;

pub use crate::core::{Cleanup, Config, JournalCore, Nanos, SnapshotJob, Stats, SyncTask};
pub use lince_scene as scene;
pub use recover::{Recovered, recover};
pub use service::{Event, FlushError, FlushToken, Journal, Options, Sender, UndoLabels};
pub use storage::{DirStorage, Storage};
