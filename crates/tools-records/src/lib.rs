//! The Record tools built on the content core (`05q`, package E, orders 1–2): the full Record view
//! with its extensions, Record creation, the relation and Protein castles, the description editor,
//! the source view, information, inspection and the influence report. Each tool depends on
//! `lince-content` only (`05x`); parts built by other tool crates (Boards' assertion editor,
//! threads and date picker, Life's work timer) are hosted through builders the Program installs
//! with `World::set_ext` (`DECISIONS.md` RE-4).
//!
//! What each tool can do is its parity list (`PARITY.md`); how it does it follows the design: a
//! tool is rows, bindings, handlers and requests (`05ah` step 2). It never runs every frame, never
//! knows where it is on the canvas, never keeps its own copy of a Record, never calls the backend
//! and waits, and owns nothing that outlives its scope.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`kit`] | the shared look and controls; keyed children |
//! | [`queries`] | the queries the Record tools subscribe to: the typed contract with the Program |

pub mod kit;
pub mod queries;

/// Fields the Record tools read beyond the Program's Record fields, by name: the Program's
/// catalogue must name them (`05x`: Content never hard-codes an id). The Record query returns them
/// under these names (`protein-authority`'s `record_schema::FIELDS`).
pub const FIELDS: [&str; 2] = ["assignees", "estimate_min"];
