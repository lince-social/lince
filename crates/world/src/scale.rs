//! Frames that each declare a unit, and a render unit per view taken from its root frame
//! (Workspace stage 019a; architecture M3.R1–R6, contract 03 D03.4, contract 05 D05.11 and
//! D05.13), with the thin scale route of fixture B48 that tests them.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`frame`] | the frame forest: exact decimal units, poses as cells and offsets with `f64` quaternions, relative poses through the nearest common ancestor within 16 levels, measurements in a chosen frame |
//! | [`unit`] | a view's render unit: unit, GPU cell and near plane from its root frame; the error bound; far placement |
//! | [`view`] | one view's picture: the root chosen from the camera, the walk outward from it, the ellipsoid's patches, the draw list |
//! | [`fixture`] | B48: the formula ellipsoid, the supplied house with its 40 mm ball and 7 mm die, the invented sparse structure |
//! | [`route`] | the route both ways, the second view, the widened extent, the measurements and the reports |
//!
//! The GPU keeps its shape (cells of 64 units, single-precision offsets, reversed depth with an
//! infinite far plane); a view's render unit only says how long one of its units is. The Stage
//! draws today with one fixed unit of 1 cm ([`unit::RenderUnit::FIXED`]); handing it a view's
//! [`view::Picture`] (its camera and its entries' cells, offsets, rotations and scales) is the
//! wiring this module prepares.

pub mod fixture;
pub mod frame;
pub mod route;
pub mod unit;
pub mod view;

#[cfg(test)]
mod tests;

pub mod selected_route;
