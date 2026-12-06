//! Sound on the interface core (`05l` §2 "audio continues", `05n` §1; DECISIONS.md MD-20
//! onwards): one mixer for the process, and one microphone acquisition per device shared by
//! everything that listens.
//!
//! ```text
//!  a playing file's sound ──► VoiceWriter ──┐   (a ring per voice, filled by its media thread)
//!  a cue, a recording, speech ── Clip ──────┤
//!                                           ▼
//!                               mixer::Renderer          interleaved stereo f32 at 48 kHz
//!                                           │  called by the device for every buffer; stores each
//!                                           │  playing voice's MediaClock: "this sample of the
//!                                           ▼  source is heard at this monotonic time"
//!                               a device::Backend's output (the system's, or the null device)
//!
//!  a device::Backend's input ──► the capture function ──► every Listener's ring (mono)
//!                                                     └─► a Take (a recording, at most 120 s)
//! ```
//!
//! [`Audio`] is the service a program keeps: it owns the audio thread, which is the only thread
//! that opens, holds and closes devices. A device is open only while something sounds or
//! listens: with nothing playing and nobody listening there is no stream, no callback and no
//! timer.
//!
//! Tests and measurements use [`device::Null`] and never open a real device; the system's devices
//! are [`system::System`], behind the `device` feature.

pub mod circuit;
pub mod device;
pub mod mixer;
pub mod service;
#[cfg(feature = "device")]
pub mod system;

pub use mixer::{ClipHandle, Mixer, VoiceWriter};
pub use service::{Audio, AudioEvent, Listener, ListenerState, Take, TakeEvent};

use std::sync::Arc;

/// The rate the mixer mixes at, whatever the device's (MD-20).
pub const RATE: u32 = 48_000;
/// Channels of a mixed frame, interleaved.
pub const CHANNELS: usize = 2;
/// The longest take (`01` §9.1: "recorder (audio takes up to 120 s)").
pub const MAX_TAKE_SECONDS: u32 = 120;

/// Sound as components keep and play it: one channel of samples in −1..1 at `rate` (a recording of the
/// sound library, a take from a microphone, a cue, synthesised speech).
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub samples: Arc<[f32]>,
    pub rate: u32,
}

impl Clip {
    /// How long it sounds, in seconds.
    pub fn seconds(&self) -> f64 {
        if self.rate == 0 {
            0.0
        } else {
            self.samples.len() as f64 / f64::from(self.rate)
        }
    }
}

/// A sample as the mixer takes it: finite, in −1..1.
#[inline]
pub(crate) fn sane(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}
