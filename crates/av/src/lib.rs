//! Media on the interface core: moving pictures and sound for native content (design:
//! `05l` §2, §3 and §11, `02d` §8.2, `05n` §1; DECISIONS.md, HANDOFF.md).
//!
//! ```text
//!  a source (a GIF, a file through an external FFmpeg, a camera, a call's participant)
//!      │  one media thread per source, asleep on its decoder, its wake and its own deadline
//!      ▼
//!  exchange::StreamWriter ── frames, each with its time on the source's clock ──► the Stage:
//!      ▲                                                                          at each latch the
//!      └── memory to fill, and whether anything shows the stream ◄─────────────── newest frame due
//! ```
//!
//! What a frame path may assume (`05l` §11): the newest frame at each latch; when a source is
//! late, the previous frame is shown again. The Stage and Content never wait on anything here,
//! and a source nothing shows decodes nothing.
//!
//! Sound ([`audio`]): one mixer for the process, whose device callback sets the clock of every
//! source it plays, so pictures follow what is heard; cues and recordings are clips; a
//! microphone is acquired once and shared by everything that listens. Cameras ([`camera`]): one
//! acquisition per camera, shared by its previews and recognisers, released with the last.
//! Camera feeds attached to places ([`feed`], Workspace stage 094): descriptors saved without
//! frames, network and plugin providers, decoding into shared surfaces by lease.

#![forbid(unsafe_code)]
#![warn(missing_debug_implementations)]

pub mod audio;
pub mod camera;
pub mod error;
pub mod exchange;
pub mod feed;
pub mod ffmpeg;
pub mod gif;
pub mod player;
pub mod process;
mod source;
#[cfg(test)]
mod tests;

pub use error::Error;
pub use player::{Event, Events, Info, Media, Options, Player, State};

pub mod vision_watch;
