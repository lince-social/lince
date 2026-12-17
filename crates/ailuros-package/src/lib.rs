//! Portable bytes for the `.ailuros` project package, version 1.
//!
//! One file, one accepted revision. A ZIP container named `<project>.ailuros` holds a UTF-8
//! `manifest.json` at its root and one regular member per payload. The manifest names the container
//! contract, the durable project identity, the immutable revision, the primary design and every
//! member with its role and its SHA-256 over the original bytes. The same logical paths describe an
//! unpacked working directory, so KiCad, Cargo and any other tool can open the project normally.
//!
//! This crate is the whole of that contract and nothing else. It takes bounded input and output
//! handles and has no dependency on the interface, devices, solvers or the project session: opening
//! a package runs no program, energizes nothing and grants no access. Digests check content
//! integrity; trust in a publisher requires separate evidence.
//!
//! **What a reader enforces.** The published JSON Schema ([`manifest::MANIFEST_SCHEMA`]) checks
//! structure only. [`Package::load`] resolves the rest: every path is relative, usable and unique,
//! before and after case folding; the inventory and the regular payload members agree one for one,
//! with a missing member and an undeclared member reported as distinct refusals; `entry` names a
//! member whose role is `source`; every `derived` entry names inputs that exist, and the input
//! graph is acyclic; and every bound in [`Limits`] holds against the bytes actually streamed, never
//! against a size the container claims. [`Package::verify`] then streams each member and compares
//! its digest, naming the member that disagrees. An unsupported encoding, compression method or
//! incompatible version never leads to a silently rewritten file: an unrecognized version is
//! reported by [`read::inspect_version`] and stays available for inspection.
//!
//! **What a writer guarantees.** [`write::write_snapshot`] stages the container beside its
//! destination, syncs it, reopens and validates it with this crate's own reader, rechecks the
//! destination identity against the [`write::Expectation`] the caller stated, replaces it with a
//! same-directory rename and syncs the directory. A refusal at any step publishes nothing. After an
//! interrupted write [`write::recover`] names the complete surviving snapshot by digest and deletes
//! nothing.

pub mod dependencies;
pub mod error;
pub mod limits;
pub mod manifest;
pub mod path;
pub mod read;
pub mod write;

pub use dependencies::{Inventory, Item};
pub use error::{Error, Result};
pub use limits::Limits;
pub use manifest::{FileEntry, MANIFEST_NAME, MANIFEST_SCHEMA, Manifest, Role};
pub use path::{PackagePath, case_fold, collides};
pub use read::{Archive, Directory, Package, Source, inspect_version};
pub use write::{
    Expectation, Interrupt, Member, Outcome, Receipt, Recovery, Snapshot, discard_temporaries,
    recover, write_snapshot, write_snapshot_interrupted,
};
