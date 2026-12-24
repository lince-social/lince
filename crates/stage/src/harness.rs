use crate::host::headless::HeadlessOutput;
use crate::host::null::NullHost;
use crate::stage::proto::{StageCtl, ViewProbe};
use crate::stage::{Stage, StageConfig, StageLinks, StageReport, StageStatus};
use crate::standin::raster::{self, RasterLinks, RasterReport};
use crate::sync::{Sender, ThreadStats, Wake, mailbox};
use crate::text::font::FontDb;
use crate::text::raster::{RasterDone, RasterRequest};
use lince_wire::{ContentGrants, StageEnds};
use std::sync::Arc;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct NullStageConfig {
    pub outputs: Vec<HeadlessOutput>,
    pub stage: StageConfig,
    pub fonts: Option<Arc<FontDb>>,
    pub clock: Option<Arc<lince_wire::time::test_clock::VirtualClock>>,
}

impl Default for NullStageConfig {
    fn default() -> Self {
        NullStageConfig {
            outputs: vec![HeadlessOutput {
                name: "N".into(),
                width: 800,
                height: 480,
                period_ns: 4_166_667,
                scale: 1.0,
                phase_offset_ns: 0,
            }],
            stage: StageConfig::default(),
            fonts: None,
            clock: None,
        }
    }
}

#[derive(Debug)]
pub struct StageHandle {
    ctl: Sender<StageCtl>,
    outputs: usize,
    pub status: Arc<StageStatus>,
    pub stats: Arc<ThreadStats>,
    join: Option<JoinHandle<Result<StageReport, String>>>,
    raster_join: Option<JoinHandle<RasterReport>>,
}

impl StageHandle {
    pub fn send(&mut self, ctl: StageCtl) {
        self.ctl.send(ctl);
    }

    pub fn wait_until(&self, timeout: Duration, pred: impl Fn(&StageStatus) -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if pred(&self.status) {
                return true;
            }
            if Instant::now() >= deadline || self.join.as_ref().is_none_or(|j| j.is_finished()) {
                return pred(&self.status);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    pub fn probe(&mut self, view: u32) -> Option<ViewProbe> {
        let (tx, rx) = mpsc::channel();
        self.ctl.send(StageCtl::Probe { view, reply: tx });
        rx.recv_timeout(Duration::from_secs(30)).ok()
    }

    pub fn step_clock(&mut self, ns: u64) -> bool {
        let (tx, rx) = mpsc::channel();
        self.ctl.send(StageCtl::StepClock { ns, reply: tx });
        rx.recv_timeout(Duration::from_secs(30)).is_ok()
    }

    pub fn settle(&self, quiet: Duration, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let outputs = self.outputs;
        let all_idle = |s: &StageStatus| {
            (0..outputs).all(|o| s.idle[o].load(std::sync::atomic::Ordering::Relaxed))
                && s.text_quiet.load(std::sync::atomic::Ordering::Relaxed)
        };
        loop {
            if !self.wait_until(deadline.saturating_duration_since(Instant::now()), all_idle) {
                return false;
            }
            let before: u64 = self
                .status
                .frames
                .iter()
                .map(|f| f.load(std::sync::atomic::Ordering::Relaxed))
                .sum();
            std::thread::sleep(quiet);
            let after: u64 = self
                .status
                .frames
                .iter()
                .map(|f| f.load(std::sync::atomic::Ordering::Relaxed))
                .sum();
            if before == after && all_idle(&self.status) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
        }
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
        Ok(report)
    }
}

impl Drop for StageHandle {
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

pub fn spawn_null<R, F>(
    cfg: NullStageConfig,
    ends: StageEnds,
    setup: F,
) -> Result<(StageHandle, ContentGrants, R), String>
where
    R: Send + 'static,
    F: FnOnce(&mut Stage<NullHost>) -> R + Send + 'static,
{
    spawn_null_with(cfg, ends, move |stage| {
        (setup(stage), crate::surfaces::NoExtension)
    })
}

pub fn spawn_null_with<R, E, F>(
    cfg: NullStageConfig,
    ends: StageEnds,
    setup: F,
) -> Result<(StageHandle, ContentGrants, R), String>
where
    R: Send + 'static,
    E: crate::surfaces::StageExtension<NullHost> + 'static,
    F: FnOnce(&mut Stage<NullHost>) -> (R, E) + Send + 'static,
{
    let io = |e: std::io::Error| e.to_string();
    let fonts = match cfg.fonts.clone() {
        Some(f) => f,
        None => crate::text::font::ui_font_db()?,
    };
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

    let (ready_tx, ready_rx) = mpsc::channel::<Result<(ContentGrants, R), String>>();
    let (st, ss) = (status.clone(), stats.clone());
    let outputs = cfg.outputs.clone();
    let stage_cfg = cfg.stage;
    let clock = cfg.clock;
    let join = std::thread::Builder::new()
        .name("stage".into())
        .spawn(move || -> Result<StageReport, String> {
            if clock.is_some() {
                lince_wire::time::test_clock::install(clock);
            }
            let built = NullHost::new(&outputs)
                .map_err(|e| e.to_string())
                .and_then(|host| {
                    Stage::new_null(host, links, stage_cfg, ss, st).map_err(|e| e.to_string())
                });
            let (mut stage, grants) = match built {
                Ok(v) => v,
                Err(e) => {
                    let _ = ready_tx.send(Err(e.clone()));
                    return Err(e);
                }
            };
            let (r, mut ext) = setup(&mut stage);
            if ready_tx.send(Ok((grants, r))).is_err() {
                return Err("the caller went away".into());
            }
            let run =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| stage.run_with(&mut ext)));
            stage.shutdown();
            stage.flush_links();
            match run {
                Ok(report) => Ok(report),
                Err(p) => std::panic::resume_unwind(p),
            }
        })
        .map_err(io)?;
    let (grants, r) = match ready_rx.recv_timeout(Duration::from_secs(30)) {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return Err(e),
        Err(_) => return Err("the stage thread did not start".into()),
    };
    Ok((
        StageHandle {
            ctl,
            outputs: cfg.outputs.len(),
            status,
            stats,
            join: Some(join),
            raster_join: Some(raster_join),
        },
        grants,
        r,
    ))
}
