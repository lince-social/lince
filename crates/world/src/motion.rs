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
