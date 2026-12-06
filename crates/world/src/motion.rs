//! Authored motion (stage 039; contract 11's D11.3, task 11.T08): keyframes on the shared pose
//! coordinates of a [`crate::skin::Rig`], clips, a supported retarget map, blending under
//! instance-local state, and playback on the kernel's clock.
//!
//! - **Source.** Authored curves are the source: a [`Clip`] is a bounded set of channels, each
//!   the [`Curve`] of one joint's turn about one axis of its rest frame (the coordinate
//!   [`crate::skin::Pose::set_bend`] edits), with keys at kernel times ([`lince_wire::stepping::Time`]).
//! - **Run-time product.** A [`Sampled`] clip: the curves sampled on the kernel's clock and at every
//!   key, with an error bound against the authored curves that is stated, exact and checked.
//! - **Retargeting** ([`retarget`]) only through a validated correspondence; an incompatible one is
//!   refused with its reason.
//! - **Playback** ([`Motion`]) is a domain of the time and event kernel: each occurrence keeps its
//!   own clip, transition and blend, and a distant one updates at a lower rate.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`curve`] | keys, linear and smooth segments, values and second derivatives |
//! | [`clip`] | channels, clips and their validation, sampled clips and their error bound, curve inspection |
//! | [`retarget`] | the retarget map and its checks |
//! | [`play`] | occurrences, blending, update rates, the [`lince_wire::stepping::Stepping`] domain |
//! | [`fixture`] | the arm's "Idle" and "Walk" clips and the retarget cases' rigs |

pub mod clip;
pub mod curve;
pub mod fixture;
pub mod play;
pub mod retarget;

#[cfg(test)]
mod tests;

pub use clip::{Axis, Channel, Clip, ClipError, CurveView, Sampled, inspect};
pub use curve::{Curve, Interp, Key};
pub use play::{Motion, Occurrence, PlayError, Rate, State, Transition, Which, blend};
pub use retarget::{Map, RetargetError, retarget};
