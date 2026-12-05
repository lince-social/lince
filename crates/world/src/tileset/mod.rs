//! Representation trees (Workspace stage 018; contract 05 D05.1, D05.2, D05.4, D05.13;
//! architecture RP.R1, RP.R2 and M8.R3): revisioned local source layers, each published with an
//! implicit tile tree whose nodes carry a geometric error and availability; compressed payloads;
//! refinement driven by the visible area and the sources' generation; and the one admitted pool
//! that builds, decodes and stages products.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`id`] | tile ids: level and Morton index in 64 bits |
//! | [`tree`] | the implicit tiling, boxes, availability bitstreams, geometric error per node |
//! | [`source`] | height and mesh layers, revisions, authored patches, the generation |
//! | [`build`] | a tile's product from its layer |
//! | [`payload`] | 12-byte vertices, the byte form and its checked decoder |
//! | [`texture`] | BC7 and BC5 blocks |
//! | [`select`] | projected error with the view-angle term and hysteresis; replacement and addition |
//! | [`residency`] | kept products, grace, pins, stale results |
//! | [`pool`] | the admitted pool: classes, fair turns, caps, work keys, workers |
//! | [`refine`] | one view's refinement of one layer, frame by frame |
//! | [`scenario`] | the stage's fixture and route, and its report |
//!
//! Decided by the engine (D05.13): reversed depth with an infinite far plane ([`crate::camera`])
//! and the one-pixel threshold ([`crate::cull::TOLERANCE_PX`]) are used as they are.
//!
//! The Stage does not draw tile products yet: the drawing of instance tables and cluster detail is
//! stage 019's (D05.3). A product becomes today's arena mesh through
//! [`payload::Product::to_mesh_data`], which the upload job stages.

pub mod build;
pub mod id;
pub mod payload;
pub mod pool;
pub mod refine;
pub mod residency;
pub mod scenario;
pub mod select;
pub mod source;
pub mod texture;
pub mod tree;
