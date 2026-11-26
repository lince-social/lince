//! Text: three paths chosen per glyph in the vertex stage (design: `04c` C6).
//!
//! | Module | Thread | Contents |
//! | --- | --- | --- |
//! | [`font`] | shared, immutable | Font data. |
//! | [`shape`] | Content | Parley shaping; the font-instance and glyph directories (append-only GPU tables). |
//! | [`raster`] | worker | Rasters: hinted at the exact device size with four horizontal bins (EXACT), unhinted at a size bucket with one bin (LADDER). |
//! | [`curves`] | worker | Quadratic outlines in bands for the analytic coverage of the CURVE path. |
//! | [`atlas`] | Stage | Shelf packing of atlas pages. |
//! | [`exact`] | Stage | Raster contexts and sets of both atlas paths, the curve table, `ensure_text`, uploads and entry writes. |
//!
//! EXACT serves text at rest and in whole-pixel motion, LADDER text that scales or glides, CURVE
//! text at rest that is not axis-aligned, above 64 device ppem, or whose raster has not arrived.
//! `shaders/prim.wgsl` (`glyph_select`) makes the choice.

pub mod atlas;
pub mod curves;
pub mod exact;
pub mod font;
pub mod raster;
pub mod shape;
pub mod titles;
