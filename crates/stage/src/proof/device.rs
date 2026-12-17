//! A Stage on a real device, on its own thread, for tests that play
//! Content themselves: the GPU counterpart of [`crate::harness::spawn_null`].
//!
//! The caller makes the rings (`lince_wire::channels()`), keeps Content's end, and receives the
//! grants Content writes its prims with. Images are read back with [`DeviceStage::snapshot`].

use crate::gpu::{DeviceConfig, Gpu, GpuResult};
use crate::host::Host;
use crate::host::headless::{HeadlessHost, HeadlessOutput};
use crate::stage::proto::StageCtl;
use crate::stage::{Stage, StageConfig, StageLinks, StageReport, StageStatus};
use crate::standin::raster::{self, RasterLinks, RasterReport};
use crate::sync::{Sender, ThreadStats, Wake, mailbox};
use crate::text::raster::{RasterDone, RasterRequest};
use lince_wire::{ContentGrants, StageEnds};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// A running Stage on a device.
#[derive(Debug)]
pub struct DeviceStage {
    ctl: Sender<StageCtl>,
    outputs: usize,
    pub status: Arc<StageStatus>,
    join: Option<JoinHandle<Result<StageReport, String>>>,
    raster_join: Option<JoinHandle<RasterReport>>,
}

impl DeviceStage {
    pub fn send(&mut self, ctl: StageCtl) {
        self.ctl.send(ctl);
    }

    /// Polls `pred` every millisecond until it holds or `timeout` passes.
    pub fn wait_until(&self, timeout: Duration, pred: impl Fn(&StageStatus) -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if super::check_stage(&self.status).is_err() {
                return false;
            }
            if pred(&self.status) {
                return true;
            }
            if Instant::now() >= deadline || self.join.as_ref().is_none_or(|j| j.is_finished()) {
                return pred(&self.status);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Waits until every output is idle and stays idle for `quiet`.
    pub fn settle(&self, quiet: Duration, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let outputs = self.outputs;
        let idle = |s: &StageStatus| (0..outputs).all(|o| s.idle[o].load(Ordering::Relaxed));
        loop {
            if !self.wait_until(deadline.saturating_duration_since(Instant::now()), idle) {
                return false;
            }
            let before: u64 = self
                .status
                .frames
                .iter()
                .map(|f| f.load(Ordering::Relaxed))
                .sum();
            std::thread::sleep(quiet);
            let after: u64 = self
                .status
                .frames
                .iter()
                .map(|f| f.load(Ordering::Relaxed))
                .sum();
            if before == after && idle(&self.status) && super::check_stage(&self.status).is_ok() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
        }
    }

    /// Output `output`'s image as tightly packed BGRA8 rows. Blocks the Stage until the GPU is idle.
    pub fn snapshot(&mut self, output: u8) -> Option<Vec<u8>> {
        let before = self.status.snapshot_count.load(Ordering::Relaxed);
        self.ctl.send(StageCtl::Snapshot { output });
        if !self.wait_until(Duration::from_secs(10), |s| {
            s.snapshot_count.load(Ordering::Relaxed) > before
        }) {
            return None;
        }
        self.status.snapshots.lock().ok()?.pop().map(|s| s.bgra)
    }

    pub fn stop(mut self) -> Result<StageReport, String> {
        self.ctl.send(StageCtl::Stop);
        let report = self
            .join
            .take()
            .ok_or("already stopped")?
            .join()
            .map_err(|_| "stage thread panicked".to_string())??;
        if let Some(r) = self.raster_join.take() {
            let _ = r.join();
        }
        // The thread can return a partial report after its Wayland parent disappears.
        super::check_stage(&self.status)?;
        Ok(report)
    }
}

impl Drop for DeviceStage {
    fn drop(&mut self) {
        if let Some(j) = self.join.take() {
            self.ctl.send(StageCtl::Stop);
            let _ = j.join();
        }
        if let Some(r) = self.raster_join.take() {
            let _ = r.join();
        }
    }
}

/// Starts a Stage on a Vulkan device with headless `outputs`. `setup` runs on the Stage thread
/// before the loop (workspaces, views, items). `Err` names what is missing when there is no
/// suitable device: callers skip then.
pub fn spawn_headless<R, F>(
    outputs: Vec<HeadlessOutput>,
    cfg: StageConfig,
    ends: StageEnds,
    setup: F,
) -> Result<(DeviceStage, ContentGrants, R), String>
where
    R: Send + 'static,
    F: FnOnce(&mut Stage<HeadlessHost>) -> R + Send + 'static,
{
    spawn_headless_with_grants(outputs, cfg, ends, move |s, _| setup(s))
}

/// A test which needs native chunks on the very first frame can publish a
/// Content transaction in setup, before the Stage starts its render loop.
pub fn spawn_headless_with_grants<R: Send + 'static>(
    outputs: Vec<HeadlessOutput>,
    cfg: StageConfig,
    ends: StageEnds,
    setup: impl FnOnce(&mut Stage<HeadlessHost>, &mut ContentGrants) -> R + Send + 'static,
) -> Result<(DeviceStage, ContentGrants, R), String> {
    spawn_device_with_grants(
        DeviceConfig::default(),
        move |gpu| HeadlessHost::new(gpu, &outputs),
        cfg,
        ends,
        Duration::from_secs(60),
        setup,
    )
}

/// Construct the host on the Stage thread, where the nested event loop must live.
/// The timeout applies only until setup publishes the grants and scene.
#[cfg(feature = "measure")]
pub(super) fn spawn_device<H: Host, R: Send + 'static>(
    device: DeviceConfig,
    make_host: impl FnOnce(&Gpu) -> GpuResult<H> + Send + 'static,
    cfg: StageConfig,
    ends: StageEnds,
    setup_timeout: Duration,
    setup: impl FnOnce(&mut Stage<H>) -> R + Send + 'static,
) -> Result<(DeviceStage, ContentGrants, R), String> {
    spawn_device_with_grants(device, make_host, cfg, ends, setup_timeout, move |s, _| {
        setup(s)
    })
}

fn spawn_device_with_grants<H: Host, R: Send + 'static>(
    device: DeviceConfig,
    make_host: impl FnOnce(&Gpu) -> GpuResult<H> + Send + 'static,
    cfg: StageConfig,
    ends: StageEnds,
    setup_timeout: Duration,
    setup: impl FnOnce(&mut Stage<H>, &mut ContentGrants) -> R + Send + 'static,
) -> Result<(DeviceStage, ContentGrants, R), String> {
    let io = |e: std::io::Error| e.to_string();
    let fonts = crate::text::font::ui_font_db()?;
    let status = Arc::new(StageStatus::default());
    let stats = ThreadStats::new();
    let stage_wake = ends.wake.clone();
    let raster_wake = Wake::parked();
    let (raster_tx, raster_req_rx) = mailbox::<RasterRequest>(64, Some(raster_wake.clone()));
    let (raster_done_tx, raster_rx) = mailbox::<RasterDone>(64, Some(stage_wake.clone()));
    let (ctl, ctl_rx) = mailbox::<StageCtl>(4096, Some(stage_wake));
    let links = StageLinks::new(ends, raster_tx, raster_rx, ctl_rx);
    let raster_stats = ThreadStats::new();
    let raster_join = std::thread::Builder::new()
        .name("raster".into())
        .spawn(move || {
            raster::run(
                fonts,
                RasterLinks {
                    wake: raster_wake,
                    rx: raster_req_rx,
                    tx: raster_done_tx,
                },
                raster_stats,
            )
        })
        .map_err(io)?;
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(ContentGrants, usize, R), String>>();
    let st = status.clone();
    let join = std::thread::Builder::new()
        .name("stage".into())
        .spawn(move || -> Result<StageReport, String> {
            let built = Gpu::new(device)
                .map_err(|e| format!("Vulkan: {e}"))
                .and_then(|gpu| {
                    make_host(&gpu)
                        .map_err(|e| e.to_string())
                        .map(|host| (gpu, host))
                })
                .and_then(|(gpu, host)| {
                    Stage::new(gpu, host, links, cfg, stats, st).map_err(|e| format!("Vulkan: {e}"))
                });
            let (mut stage, mut grants) = match built {
                Ok(v) => v,
                Err(e) => {
                    let _ = ready_tx.send(Err(e.clone()));
                    return Err(e);
                }
            };
            let r = setup(&mut stage, &mut grants);
            if ready_tx
                .send(Ok((grants, stage.output_count(), r)))
                .is_err()
            {
                return Err("the caller went away".into());
            }
            let report = stage.run();
            stage.shutdown();
            Ok(report)
        })
        .map_err(io)?;
    let (grants, count, r) = match ready_rx.recv_timeout(setup_timeout) {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => {
            let _ = join.join();
            drop(raster_join);
            return Err(e);
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            return Err(format!(
                "Stage setup did not finish within {} s",
                setup_timeout.as_secs()
            ));
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            return Err("the Stage thread stopped during setup".into());
        }
    };
    Ok((
        DeviceStage {
            ctl,
            outputs: count,
            status,
            join: Some(join),
            raster_join: Some(raster_join),
        },
        grants,
        r,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Exercise the actual join and report path without a GPU or a desktop.
    fn finished_device() -> DeviceStage {
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, ()) =
            crate::harness::spawn_null(Default::default(), ends, |_| ()).unwrap();
        let report = stage.stop().unwrap();
        let (ctl, _rx) = mailbox(4, None);
        DeviceStage {
            ctl,
            outputs: 1,
            status: Arc::new(StageStatus::default()),
            join: Some(std::thread::spawn(move || Ok(report))),
            raster_join: None,
        }
    }

    #[test]
    fn interrupted_device_samples_cannot_pass_as_completed_reports() {
        let complete = finished_device();
        assert!(complete.wait_until(Duration::ZERO, |_| true));
        complete.stop().unwrap();

        let failed = finished_device();
        failed.status.fatal.store(true, Ordering::Relaxed);
        assert!(!failed.wait_until(Duration::ZERO, |_| true));
        assert!(failed.stop().unwrap_err().contains("fatal host"));

        let closed = finished_device();
        closed.status.close_requested.store(true, Ordering::Relaxed);
        assert!(!closed.wait_until(Duration::ZERO, |_| true));
        assert!(closed.stop().unwrap_err().contains("closed"));
    }
}
