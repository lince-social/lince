//! Model documents on the one store (architecture M1, stage 005b): the documents of the Scene
//! document inspector, kept with the mechanics of this crate's journal.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`codec`] | The encoding of documents, edits and log records |
//! | [`tree`] | The document as content-addressed chunks; its revision |
//! | [`chunks`] | Where chunks are kept |
//! | [`store`] | The log, group commit, receipts, snapshots and recovery |
//! | [`query`] | Authorized spatial and semantic queries for principals with source grants |
//! | [`accept`] | Field-level acceptance and change sets (stage 005d) |
//! | [`overlay`] | Drafts, previews, trials and scenarios: unpublished edits over a held root |
//! | [`delegation`] | Delegated edits: an Actor edits under a named delegator's grant, through the native command path (stage 012); a room it furnishes with permitted assets (stage 041) |
//! | [`generation`] | Editable scene candidates a Fiote worker generates from a prompt: a validated recipe, laid out, settled, previewed and adopted through the delegation desk (stage 092) |
//! | [`selections`] | Named selections on supports, resolved through the incremental engine (stage 013) |
//! | [`observation`] | Model once: a vision model run over a bounded window of one camera gives an observed layer candidate, adopted under its calibration generation, attributed and kept without frames (stage 097) |
//! | [`share`] | A tiny document hosted for others: invitations, grants, projections, sync by ops and chunk hashes (stage 010); its cost before joining, caps and idempotent joins (stage 011); presence datagrams (stage 015) |
//! | [`sources`] | The source blobs of a revision: immutable, content-addressed files of every discipline, named by each accepted edit beside the scene (Ailuros Authoring) |
//! | [`context`] | Fiote's bounded, revisioned context of a selection, with continuations and deltas (stage 017) |
//!
//! The document and its ops are `lince_scene::doc`. The first model format (stages 002 to 005,
//! `store::workspace_scene`) is imported into a new store by `store::workspace_scene::import`
//! and never written here.

pub mod accept;
pub mod chunks;
pub mod codec;
pub mod context;
pub mod delegation;
pub mod generation;
pub mod observation;
pub mod overlay;
pub mod query;
pub mod selections;
pub mod share;
pub mod sources;
pub mod store;
pub mod tree;

pub use accept::{ChangeSet, Changed, Guard, Read};
pub use chunks::{Chunks, DirChunks};
pub use codec::Edit;
pub use delegation::{Delegation, Desk};
pub use overlay::{Kept, Kind, Overlay, Published, Queued, Why};
pub use selections::Selections;
pub use store::{Accepted, ModelStore, Opened, Receipt, Refusal, Submitted};
pub use tree::Revision;

#[cfg(test)]
mod tests;
