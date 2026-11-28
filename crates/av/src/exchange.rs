//! The frame exchange between a media thread and the Stage, and the media clock: the contract
//! lives in the wire crate (`lince_wire::media`: `MediaClock`, `stream()` with its
//! `StreamWriter` and `StreamSource`, `FrameMemory`, `Layout`), and is used here under this
//! name. [`double::Screen`] plays the Stage's side with plain memory, for tests and
//! measurements of producers without a Stage. DECISIONS.md MD-2–MD-7.

pub use lince_wire::media::*;

pub mod double;
