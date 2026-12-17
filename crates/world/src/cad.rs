//! Native parametric solids (Ailuros 04): the design authority is an ordered feature list with
//! named, united parameters and persistent face references, saved under `mechanical/`.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`history`] | the reusable ordered features, their parameters, references, rebuild, repair and `lince.cad-history/1` encoding |
//!
//! The bounded rebuild cache and the per-operation face correspondence a kernel adapter reports
//! stay in [`crate::cad_history`]: this module decides *what* to rebuild, that one decides what
//! may be reused and which face a mate's reference became.

pub mod history;
