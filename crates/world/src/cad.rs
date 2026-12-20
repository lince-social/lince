//! Native parametric solids (Ailuros 04): the design authority is an ordered feature list with
//! named, united parameters and persistent face references, saved under `mechanical/`.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`history`] | the reusable ordered features, their parameters, references, rebuild, repair and `ailuros.features/1` encoding |
//! | [`edit`] | the part editor's changes, each previewed with its failed constraints and dependent mounts before it is accepted |
//! | [`exchange`] | STEP AP242 export and import of a part's solid, the 3MF build with its sliced recheck, and the per-revision record 05 and 07 read |
//! | [`sketch`] | constrained drawings of lines, arcs and circles on a plane: trimming, solving, remaining freedoms, conflicting sets and their repairs |
//! | [`solid`] | the kernel-neutral solid program a rebuild lowers its features into, the closed profiles of drawings, and the one worker method a kernel answers it under |
//!
//! The bounded rebuild cache and the per-operation face correspondence a kernel adapter reports
//! stay in [`crate::cad_history`]: this module decides *what* to rebuild, that one decides what
//! may be reused and which face a mate's reference became.

pub mod edit;
pub mod exchange;
pub mod history;
pub mod moments;
pub mod sketch;
pub mod solid;
