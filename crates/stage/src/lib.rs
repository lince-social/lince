#![deny(unsafe_code)]
#![warn(missing_debug_implementations)]

pub mod geom;
#[allow(
    unsafe_code,
    reason = "the GPU layer is the one place with unsafe code; every block carries its SAFETY argument"
)]
pub mod gpu;
#[cfg(target_os = "linux")]
pub mod harness;
pub mod host;
pub mod input;
#[cfg(feature = "measure")]
pub mod measure;
pub mod present;
#[cfg(target_os = "linux")]
pub mod proof;
pub mod scene;
pub mod shell;
pub mod stage;
pub mod standin;
pub mod surfaces;
pub mod sync;
pub mod text;
pub mod time;
#[cfg(feature = "measure")]
#[cfg(target_os = "linux")]
pub mod watchdog;
