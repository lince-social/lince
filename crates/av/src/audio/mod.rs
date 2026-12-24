pub mod circuit;
pub mod device;
pub mod mixer;
pub mod service;
#[cfg(feature = "device")]
pub mod system;

pub use mixer::{ClipHandle, Mixer, VoiceWriter};
pub use service::{Audio, AudioEvent, Listener, ListenerState, Take, TakeEvent};

use std::sync::Arc;

pub const RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;
pub const MAX_TAKE_SECONDS: u32 = 120;

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub samples: Arc<[f32]>,
    pub rate: u32,
}

impl Clip {
    pub fn seconds(&self) -> f64 {
        if self.rate == 0 {
            0.0
        } else {
            self.samples.len() as f64 / f64::from(self.rate)
        }
    }
}

#[inline]
pub(crate) fn sane(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}
