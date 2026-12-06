//! The incremental engine of the Workspace plan (mechanism M4, stage 012a): recompute only what
//! a change affects.
//!
//! - Cheap derived facts are memoised queries over the store's versioned fields, with early
//!   cutoff and recall of earlier results ([`query`]); the first queries are bounds, effective
//!   values and named selections over a scene of placements ([`placements`]).
//! - Heavy derivations are products keyed by the BLAKE3 hash of operator, version, inputs and
//!   parameters, stored as content and served by key under their own grant ([`products`]).
//! - Counts are multiplicity propagated over a document's definition graph, and areas and
//!   volumes are measured from closed meshes, as queries of the same engine ([`counts`], stage
//!   030a); exact lengths, areas and volumes join the same rows from the kernel, and takeoffs are
//!   kept by revision ([`counts::exact`], stage 063).
//! - Geometry operators return the map from old elements to new ones; named selections are
//!   bitmaps of stable ids carried through it ([`mesh`], [`correspond`], [`bitmap`]).
//!
//! The crate opens no store of its own beyond the product directory and starts no thread. The
//! one store (stage 005b) feeds [`query::Engine::set`] from its change sets and keeps products
//! as its content; until then the tests drive it directly.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`digest`] | Content identity: BLAKE3 of bytes and of values |
//! | [`bitmap`] | Compressed bitmaps over 32-bit stable ids |
//! | [`query`] | Memoised queries, early cutoff, recall, the log of what ran |
//! | [`placements`] | The first queries over a scene of placements |
//! | [`counts`] | Counts by definition and mesh-measured quantities of a model document |
//! | [`products`] | The derived-product cache, grants and generations |
//! | [`mesh`] | A mesh with stable face ids and its first operators |
//! | [`correspond`] | Element maps, the seven change kinds, named selections |

#![forbid(unsafe_code)]

pub mod bitmap;
pub mod correspond;
pub mod counts;
pub mod digest;
pub mod mesh;
pub mod placements;
pub mod products;
pub mod query;

pub use bitmap::Bitmap;
pub use correspond::{Change, ElementMap, NamedSelection, OnSplit};
pub use digest::{Content, ContentHasher, Digest};
pub use query::{Cx, Engine, Entry, Outcome, Rules, Stats};
