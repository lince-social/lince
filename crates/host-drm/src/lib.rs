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

pub fn gpu_node(parts: &Parts) -> (i64, i64) {
    (i64::from(parts.node.0), i64::from(parts.node.1))
}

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
