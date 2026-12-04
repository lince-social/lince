//! The physical-session host of the interface core (package B5): the program running as the
//! desktop on the displays (`lince --park`), directly on KMS.
//!
//! ```text
//!  libseat ── DRM fd ──► KMS: atomic commits, one per frame { primary FB, IN_FENCE_FD,
//!     │                       FB_DAMAGE_CLIPS, cursor }; page-flip events = each output's clock
//!     ├──── evdev ────► libinput ──► RawInput ──► seat rules ──► HostEvent (keys by evdev code,
//!     │                                                       pointer, scroll frames, gestures)
//!  udev ── hot-plug ──► helper thread: forced probes and mode sets (never on the Stage thread)
//! ```
//!
//! Everything sits behind `lince_stage::host::Host` ([`DrmHost`]); the Stage is the same code as
//! on every other host. The rules (mode choice, CRTC and plane assignment, commit construction,
//! flips into the clock, pause and resume, hot-plug, the input mapping) are plain logic over
//! plain data, tested with a recording device, session and input source (`host/tests.rs`).
//!
//! # For the Program
//!
//! On the thread that will run the Stage:
//!
//! ```ignore
//! let cfg = lince_host_drm::DrmConfig::from_env()?;            // LINCE_DRM_* settings
//! let (gpu, host) = lince_host_drm::open(cfg, DeviceConfig::default())?;
//! let (stage, grants) = Stage::new(gpu, host, links, StageConfig::default(), stats, status)?;
//! ```
//!
//! [`open`] opens the seat (libseat: seatd or logind), the seat's primary GPU, libinput and the
//! hot-plug monitor, creates the Stage's GPU on the KMS device's node, and sets every mode. It
//! fails on a terminal that another compositor owns.
//!
//! # Module map
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`kms`] | resources as data, `IN_FORMATS`, mode choice, CRTC and plane assignment, atomic commits as data, the device trait and the real device (drm-ffi), the read-only probe |
//! | [`host`] | [`DrmHost`]: outputs, rings and ages, commits and flips, pause and resume, hot-plug |
//! | [`scanout`] | scan-out rings: on the Stage's GPU ([`GpuScanout`]) or in dumb buffers ([`DumbScanout`]) |
//! | [`cursor`] | the cursor plane |
//! | [`floor`] | the GPU's clock floor, read only (the session's unit sets it) |
//! | [`input`] | libinput as data and the seat's rules; the pointer's layout across outputs |
//! | [`session`] | libseat |
//! | [`hotplug`] | udev: hot-plug notices and the primary GPU |
//! | [`worker`] | the helper thread for probes and mode sets |
//! | [`config`] | `LINCE_DRM_*` settings |
//!
//! Decisions are in `DECISIONS.md`; the owner tries the host in a real Park session (`HANDOFF.md`).

#![deny(unsafe_code)]

pub mod config;
pub mod cursor;
pub mod floor;
pub mod host;
pub mod hotplug;
pub mod input;
pub mod keymap;
pub mod kms;
pub mod scanout;
pub mod session;
#[cfg(test)]
mod testing;
pub mod worker;

pub use config::DrmConfig;
pub use host::{DrmError, DrmHost, Parts};
pub use scanout::{DumbScanout, GpuScanout, ScanoutAllocator};

use hotplug::HotplugSource;
use kms::device::KmsDevice;
use kms::real::DrmDevice;
use lince_stage::gpu::{DeviceConfig, Gpu};
use session::Session;
use std::sync::Arc;
use std::time::Duration;

/// Opens the session's parts on the calling thread: the seat (waiting up to 5 s for this
/// terminal to be in front), the KMS device (configured, else the seat's primary GPU), libinput
/// on the seat, the hot-plug monitor and the helper thread.
pub fn open_session(cfg: &DrmConfig) -> Result<Parts, DrmError> {
    let session =
        session::libseat::LibSeat::open(Duration::from_secs(5)).map_err(DrmError::Session)?;
    let seat = session.seat_name();
    let path = match &cfg.device {
        Some(p) => p.clone(),
        None => hotplug::primary_gpu(&seat)
            .ok_or_else(|| DrmError::Device(format!("no KMS device on {seat}")))?,
    };
    let fd = session
        .access()
        .open(&path)
        .map_err(|e| DrmError::Device(format!("{}: {e}", path.display())))?;
    let dev = DrmDevice::new(fd, path.clone())
        .map_err(|e| DrmError::Device(format!("{}: {e}", path.display())))?;
    let node = dev.node()?;
    let dev: Arc<dyn KmsDevice> = Arc::new(dev);
    let input = input::libinput::Libinput::new(session.access(), &seat, cfg.input.clone())
        .map_err(DrmError::Input)?;
    let hotplug = hotplug::UdevHotplug::new(node)
        .ok()
        .map(|h| Box::new(h) as Box<dyn HotplugSource>);
    let worker = worker::Worker::spawn(dev.clone())?;
    Ok(Parts {
        session: Box::new(session),
        dev,
        path,
        node,
        input: Some(Box::new(input)),
        hotplug,
        worker,
    })
}

/// The KMS device's node as `Gpu::new_on_node` takes it.
pub fn gpu_node(parts: &Parts) -> (i64, i64) {
    (i64::from(parts.node.0), i64::from(parts.node.1))
}

/// Everything a Stage on the displays needs: the session's parts, the Stage's GPU on the KMS
/// device (`device` with the window-system extensions off), and the host with its outputs set.
/// Call it on the thread that will run the Stage.
pub fn open(cfg: DrmConfig, device: DeviceConfig) -> Result<(Gpu, DrmHost), DrmError> {
    let parts = open_session(&cfg)?;
    let gpu = Gpu::new_on_node(
        DeviceConfig {
            wsi: false,
            ..device
        },
        Some(gpu_node(&parts)),
    )
    .map_err(|e| DrmError::Device(format!("the GPU of {}: {e}", parts.path.display())))?;
    let host = DrmHost::new(parts, Box::new(GpuScanout::new(gpu.clone())), cfg)?;
    Ok((gpu, host))
}
