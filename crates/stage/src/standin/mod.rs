//! Stand-ins for the threads that do not exist yet. Each talks to the Stage through the same
//! rings, with the same messages and the same ownership rules, as the design specifies for the
//! real thread; only what happens inside is simplified.
//!
//! | Stand-in | For | What it keeps of the real thing |
//! | --- | --- | --- |
//! | [`content`] | the Content thread | turn loop, input first; encodes into the mapped arena; transactions with `covers_input`; deferred units of at most 0.5 ms |
//! | [`dynamics`] | the Dynamics thread | fixed 120 Hz step; snapshots with pose and velocity; parks when settled |
//! | [`raster`] | a visible-lane worker | hinted exact rasters, off the Stage |

pub mod content;
pub mod dynamics;
pub mod raster;
