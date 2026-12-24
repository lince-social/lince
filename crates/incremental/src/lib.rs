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
