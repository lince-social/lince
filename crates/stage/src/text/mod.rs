//! Text: the exact-atlas path (design: `04c` C6, exact path only in this package).
//!
//! | Module | Thread | Contents |
//! | --- | --- | --- |
//! | [`font`] | shared, immutable | Font data. |
//! | [`shape`] | Content | Parley shaping; the font-instance and glyph directories (append-only GPU tables). |
//! | [`raster`] | worker | Hinted rasters at the exact device size, four horizontal bins. |
//! | [`atlas`] | Stage | Shelf packing of atlas pages. |
//! | [`exact`] | Stage | Raster contexts and sets, `ensure_text`, uploads and entry writes. |
//!
//! The size ladder and the curve path arrive with the text package (prototype step P2); the
//! selection point in the vertex stage (`shaders/prim.wgsl`, `glyph_select`) already has their
//! branches.

pub mod atlas;
pub mod exact;
pub mod font;
pub mod raster;
pub mod shape;
