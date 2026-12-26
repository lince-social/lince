#![forbid(unsafe_code)]
#![warn(missing_debug_implementations)]

pub mod audio;
pub mod camera;
pub mod error;
pub mod exchange;
pub mod feed;
pub mod ffmpeg;
pub mod gif;
#[cfg(not(target_os = "linux"))]
mod pipe;
pub mod player;
pub mod process;
mod source;
#[cfg(test)]
mod tests;

pub use error::Error;
pub use player::{Event, Events, Info, Media, Options, Player, State};

pub mod vision_watch;
