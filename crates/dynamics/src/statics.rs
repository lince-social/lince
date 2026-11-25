//! Static colliders of a spatial world, from the World workstream's model (`crates/world`,
//! package F): room proxies and slabs as oriented boxes, models as triangle meshes, terrain as
//! height grids (`05g` §10–15, DECISIONS.md D-31, D-35). The shapes are the wire's
//! ([`StaticShape`], sent with `DynCmd::SetStatic` by the Stage, which holds World's model).
//!
//! Cards collide with them; they never move and never collide with each other. The camera does
//! not use them: its collision is World's own sweep, which the Stage runs at compose. Flat
//! workspaces have no such geometry, so the planar engine keeps the shapes without simulating
//! them; a world that becomes spatial gets them at once.

pub use lince_wire::{StaticId, StaticShape};
