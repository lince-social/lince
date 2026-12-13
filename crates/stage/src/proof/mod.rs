//! Scaffolding of the proof (design: `04d` §7 P1): a rig that starts the Stage with its
//! stand-in threads on a host, builds the synthetic scene, and lets a driver thread script it.
//!
//! The driver is the measurement harness. It is the only thread here that sleeps on a timer,
//! and it is outside the design: its wake-ups are reported separately.
//!
//! The rig, the headless device Stage ([`device`]), the H2 scene ([`h2`]) and the waits of
//! [`ready`] are always built (tests drive them); the scenarios, the H2 flight, the flat splats
//! and the `/proc` readings are built only with the `measure` feature.

pub mod device;
#[cfg(feature = "measure")]
pub mod flat_splats;
pub mod h2;
#[cfg(feature = "measure")]
pub mod h2_fly;
#[cfg(feature = "measure")]
pub mod procfs;
pub mod ready;
#[cfg(feature = "measure")]
pub mod scenarios;

pub use ready::{bring_up, settle, wait_pipelines, wait_shown};

use crate::gpu::{DeviceConfig, DeviceInfo, Gpu};
use crate::host::headless::{HeadlessHost, HeadlessOutput};
use crate::host::nested::{NestedHost, NestedOptions};
use crate::host::{Host, OutputDesc};
use crate::scene::types::{Style, StyleId, premul_rgba8, prim_flags};
use crate::shell::placements::{Authority, Pose};
use crate::shell::{DynState, EdgeRec};
use crate::stage::proto::{ItemId, StageCtl};
use crate::stage::{Stage, StageConfig, StageLinks, StageReport, StageStatus};
use crate::standin::content::{ContentInit, ContentLinks, ContentReport, ItemSeed, SummaryLook};
use crate::standin::dynamics::{BodySeed, DynLinks, DynReport};
use crate::standin::raster::{RasterLinks, RasterReport};
use crate::standin::{content, dynamics, raster};
use crate::sync::{Sender, ThreadStats, Wake, mailbox};
use crate::text::font::FontDb;
use crate::text::raster::{RasterDone, RasterRequest};
use std::sync::Arc;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Which host the Stage runs on.
#[derive(Clone, Debug)]
pub enum HostChoice {
    /// Off-screen outputs with virtual vblanks: E (1920×1080) and, if asked, L (1366×768).
    Headless,
    /// The same outputs with no GPU at all (DECISIONS.md D-60).
    Null,
    /// Windows in the running Wayland compositor.
    Nested(NestedOptions),
}

/// The synthetic scene of H1 (`04d` §1): cards on a grid, linked by edges.
#[derive(Clone, Debug)]
pub struct SceneSpec {
    /// Cards on the busy output's workspace.
    pub items: u32,
    pub cols: u32,
    /// Grid pitch in world units.
    pub pitch: [f64; 2],
    /// Half extents of a card: 280 × 112 units.
    pub half_ext: [f32; 3],
    pub edges: u32,
    /// Static cards on the idle output's workspace.
    pub idle_items: u32,
    /// Overview zoom: every card in view at Summary level.
    pub zoom: f64,
    pub look: SummaryLook,
    /// The background grid's lines (off: the background is a flat fill; a measurement of what
    /// the grid costs).
    pub grid: bool,
}

impl Default for SceneSpec {
    fn default() -> Self {
        SceneSpec {
            items: 1000,
            cols: 40,
            pitch: [292.0, 262.0],
            half_ext: [140.0, 56.0, 0.0],
            edges: 2000,
            idle_items: 30,
            zoom: 0.164,
            look: SummaryLook::default(),
            grid: true,
        }
    }
}

/// Configuration of a rig.
#[derive(Clone, Debug)]
pub struct RigConfig {
    pub host: HostChoice,
    pub scene: SceneSpec,
    pub stage: StageConfig,
    /// A second, idle output showing another workspace.
    pub second_output: bool,
    pub validation: bool,
    /// Outputs of the headless host, instead of the reference pair E and L.
    pub headless_outputs: Option<Vec<HeadlessOutput>>,
}

impl Default for RigConfig {
    fn default() -> Self {
        RigConfig {
            host: HostChoice::Headless,
            scene: SceneSpec::default(),
            stage: StageConfig::default(),
            second_output: true,
            validation: false,
            headless_outputs: None,
        }
    }
}

/// Facts about a running rig.
#[derive(Clone, Debug)]
pub struct RigInfo {
    pub device: DeviceInfo,
    pub outputs: Vec<OutputDesc>,
    pub items: u32,
    pub edges: u32,
    pub idle_items: u32,
    /// An item near the middle of the busy view: the typing scenario's target.
    pub focus_item: ItemId,
    pub first_item: ItemId,
    /// View of the busy output and its camera.
    pub view: u32,
    pub centre: [f64; 2],
    pub zoom: f64,
    /// World extent of the layout along x.
    pub extent_x: [f64; 2],
    pub host_name: String,
    /// Host-specific facts (present mode, swapchain images, ...).
    pub host_info: serde_json::Value,
    /// Helper threads of the host.
    pub host_threads: Vec<(String, Arc<ThreadStats>)>,
}

/// A named thread of the rig with its counters.
#[derive(Clone, Debug)]
pub struct RigThread {
    pub name: String,
    pub stats: Arc<ThreadStats>,
}

/// Everything the threads report at the end.
#[derive(Debug)]
pub struct RigReport {
    pub stage: StageReport,
    pub content: ContentReport,
    pub dynamics: DynReport,
    pub raster: RasterReport,
}

/// How long the parts of a rig's start took, ns (the `startup` scenario).
#[derive(Debug, Default)]
pub struct StartupClock {
    /// `Gpu::new`: the Vulkan instance and device.
    pub gpu_ns: std::sync::atomic::AtomicU64,
    /// The host's outputs and targets.
    pub host_ns: std::sync::atomic::AtomicU64,
    /// `Stage::new`: frame pool, tables, bindings and the Prep thread's shaders and pipelines.
    pub stage_ns: std::sync::atomic::AtomicU64,
    /// The synthetic scene.
    pub scene_ns: std::sync::atomic::AtomicU64,
}

/// A running Stage with its stand-ins.
pub struct Rig {
    ctl: Sender<StageCtl>,
    pub status: Arc<StageStatus>,
    pub threads: Vec<RigThread>,
    pub info: RigInfo,
    /// The DRM clients (GPU device files) open when the Stage's device was made: the Stage's
    /// own, told apart from those of synthetic programs made later.
    #[cfg(feature = "measure")]
    pub stage_drm: Vec<u64>,
    /// How long the start took, by part.
    pub startup: Arc<StartupClock>,
    stage_join: JoinHandle<Result<StageReport, String>>,
    content_join: JoinHandle<Result<ContentReport, String>>,
    dyn_join: JoinHandle<DynReport>,
    raster_join: JoinHandle<RasterReport>,
}

impl std::fmt::Debug for Rig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rig")
            .field("info", &self.info)
            .finish_non_exhaustive()
    }
}

struct Built {
    seeds: Vec<BodySeed>,
    item_seeds: Vec<ItemSeed>,
    info: RigInfo,
}

/// A small deterministic generator, so that every run builds the same scene.
#[derive(Debug)]
pub struct Rng(pub u64);

impl Rng {
    pub fn next_u32(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }

    /// Uniform in `[0, 1)`.
    pub fn unit(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 / (1u32 << 24) as f32
    }
}

const WORDS: [&str; 16] = [
    "Atlas", "Birch", "Cobalt", "Delta", "Ember", "Fjord", "Garnet", "Harbor", "Indigo", "Juniper",
    "Kestrel", "Lumen", "Meridian", "Nimbus", "Orchid", "Quartz",
];

/// Frame colours of the cards: a few muted hues.
const CARD_COLOURS: [(u8, u8, u8); 6] = [
    (38, 44, 58),
    (44, 40, 60),
    (36, 52, 56),
    (54, 44, 44),
    (40, 50, 44),
    (50, 48, 38),
];

fn build_scene<H: Host>(
    stage: &mut Stage<H>,
    spec: &SceneSpec,
    second: bool,
    device: DeviceInfo,
    host_name: String,
) -> Result<Built, String> {
    stage
        .define_style(
            StyleId(1),
            Style {
                params: [2.5, 0.0],
                ..Default::default()
            },
        )
        .map_err(|e| e.to_string())?;
    let mut rng = Rng(0x5EED_1234_ABCD_EF01);
    let mut seeds = Vec::new();
    let mut item_seeds = Vec::new();

    let ws = stage.add_workspace();
    let view = stage.add_view(0, ws);
    if !spec.grid {
        stage.shell.workspaces[ws as usize].background.spacing = 1e-9;
    }
    let cols = spec.cols.max(1);
    let rows = spec.items.div_ceil(cols);
    let mut ids: Vec<ItemId> = Vec::with_capacity(spec.items as usize);
    for k in 0..spec.items {
        let (col, row) = (k % cols, k / cols);
        let (x, y) = (col as f64 * spec.pitch[0], row as f64 * spec.pitch[1]);
        let (r, g, b) = CARD_COLOURS[(rng.next_u32() % CARD_COLOURS.len() as u32) as usize];
        let colour = premul_rgba8(r, g, b, 255);
        let item = stage
            .add_item(
                ws,
                Pose::flat(x, y),
                spec.half_ext,
                colour,
                Authority::Physics,
            )
            .ok_or("placement table full")?;
        let prow = stage.item_row(item).ok_or("item without a row")?;
        seeds.push(BodySeed {
            row: prow,
            home: [x, y],
            amp: [20.0 + 50.0 * rng.unit(), 15.0 + 40.0 * rng.unit()],
            omega: [0.8 + 1.4 * rng.unit(), 0.8 + 1.4 * rng.unit()],
            phase: [
                std::f32::consts::TAU * rng.unit(),
                std::f32::consts::TAU * rng.unit(),
            ],
        });
        let title = format!(
            "{} {:04} {}",
            WORDS[(rng.next_u32() % 16) as usize],
            k,
            WORDS[(rng.next_u32() % 16) as usize].to_lowercase()
        );
        item_seeds.push(ItemSeed {
            item,
            title,
            frame_colour: colour,
        });
        ids.push(item);
    }
    let mut edges: Vec<EdgeRec> = Vec::with_capacity(spec.edges as usize);
    let colour = premul_rgba8(150, 170, 210, 150);
    let link = |a: u32, dc: u32, dr: u32| -> Option<(u32, u32)> {
        let (col, row) = (a % cols + dc, a / cols + dr);
        let b = row * cols + col;
        (col < cols && row < rows && b < spec.items).then_some((a, b))
    };
    'outer: for (dc, dr) in [(3u32, 0u32), (1, 2), (2, 1), (4, 1), (2, 3)] {
        for a in 0..spec.items {
            if edges.len() as u32 >= spec.edges {
                break 'outer;
            }
            if let Some((a, b)) = link(a, dc, dr) {
                let (ra, rb) = (
                    stage.item_row(ids[a as usize]).unwrap_or(0),
                    stage.item_row(ids[b as usize]).unwrap_or(0),
                );
                edges.push(EdgeRec {
                    a: ra,
                    b: rb,
                    style: StyleId(1),
                    colour,
                    flags: prim_flags::ARROW_B,
                });
            }
        }
    }
    let edge_count = edges.len() as u32;
    stage.set_edges(ws, edges);
    stage.set_dynamics(ws, DynState::Settled);
    let centre = [
        (cols - 1) as f64 * spec.pitch[0] * 0.5,
        (rows.max(1) - 1) as f64 * spec.pitch[1] * 0.5,
    ];
    stage.set_camera(view, centre, spec.zoom);

    let mut idle_items = 0;
    if second && stage.output_count() > 1 {
        let ws2 = stage.add_workspace();
        let view2 = stage.add_view(1, ws2);
        for k in 0..spec.idle_items {
            let (col, row) = (k % 6, k / 6);
            let (x, y) = (col as f64 * 340.0, row as f64 * 170.0);
            let (r, g, b) = CARD_COLOURS[(k % 6) as usize];
            let colour = premul_rgba8(r, g, b, 255);
            let item = stage
                .add_item(
                    ws2,
                    Pose::flat(x, y),
                    spec.half_ext,
                    colour,
                    Authority::Authored,
                )
                .ok_or("placement table full")?;
            item_seeds.push(ItemSeed {
                item,
                title: format!("Note {:02} {}", k, WORDS[(k % 16) as usize]),
                frame_colour: colour,
            });
            idle_items += 1;
        }
        stage.set_camera(view2, [2.5 * 340.0, 2.0 * 170.0], 0.4);
    }

    let focus_item = ids
        .get((rows / 2 * cols + cols / 2) as usize)
        .copied()
        .unwrap_or(0);
    let info = RigInfo {
        device,
        outputs: stage.output_descs(),
        items: spec.items,
        edges: edge_count,
        idle_items,
        focus_item,
        first_item: ids.first().copied().unwrap_or(0),
        view,
        centre,
        zoom: spec.zoom,
        extent_x: [0.0, (cols - 1) as f64 * spec.pitch[0]],
        host_name,
        host_info: stage.host().describe(),
        host_threads: stage.host().helper_threads(),
    };
    Ok(Built {
        seeds,
        item_seeds,
        info,
    })
}

struct StageStart {
    cfg: RigConfig,
    links: StageLinks,
    status: Arc<StageStatus>,
    stats: Arc<ThreadStats>,
    content_start: mpsc::Sender<(ContentInit, ContentLinks)>,
    content_links: ContentLinks,
    dyn_start: mpsc::Sender<(Vec<BodySeed>, DynLinks)>,
    dyn_links: DynLinks,
    raster_start: mpsc::Sender<(Arc<FontDb>, RasterLinks)>,
    raster_links: RasterLinks,
    info_tx: mpsc::Sender<Result<RigInfo, String>>,
    startup: Arc<StartupClock>,
}

/// How the stage thread builds its Stage once a host exists.
type BuildStage<H> = Box<
    dyn FnOnce(
        StageLinks,
        StageConfig,
        Arc<ThreadStats>,
        Arc<StageStatus>,
    ) -> crate::gpu::GpuResult<(Stage<H>, lince_wire::ContentGrants)>,
>;

/// Body of the stage thread once a host exists: build the Stage and the scene, start the
/// stand-ins, run, shut down.
fn stage_main<H: Host>(
    build: BuildStage<H>,
    device: DeviceInfo,
    host_name: String,
    start: StageStart,
) -> Result<StageReport, String> {
    let StageStart {
        cfg,
        links,
        status,
        stats,
        content_start,
        content_links,
        dyn_start,
        dyn_links,
        raster_start,
        raster_links,
        info_tx,
        startup,
    } = start;
    let fonts = crate::text::font::ui_font_db()?;
    let built = (|| {
        let t = Instant::now();
        let (mut stage, grants) =
            build(links, cfg.stage, stats, status).map_err(|e| e.to_string())?;
        startup.stage_ns.store(
            t.elapsed().as_nanos() as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
        let t = Instant::now();
        let built = build_scene(&mut stage, &cfg.scene, cfg.second_output, device, host_name)?;
        startup.scene_ns.store(
            t.elapsed().as_nanos() as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
        Ok::<_, String>((stage, grants, built))
    })();
    let (mut stage, grants, built) = match built {
        Ok(v) => v,
        Err(e) => {
            let _ = info_tx.send(Err(e.clone()));
            return Err(e);
        }
    };
    let Built {
        seeds,
        item_seeds,
        info,
    } = built;
    let started = content_start
        .send((
            ContentInit {
                grants,
                items: item_seeds,
                look: cfg.scene.look,
                fonts: fonts.clone(),
            },
            content_links,
        ))
        .is_ok()
        && dyn_start.send((seeds, dyn_links)).is_ok()
        && raster_start.send((fonts, raster_links)).is_ok();
    if !started {
        let _ = info_tx.send(Err("a stand-in thread did not start".into()));
        return Err("a stand-in thread did not start".into());
    }
    let _ = info_tx.send(Ok(info));
    let report = stage.run();
    stage.shutdown();
    Ok(report)
}

fn check_stage(status: &StageStatus) -> Result<(), String> {
    if status.fatal.load(std::sync::atomic::Ordering::Relaxed) {
        return Err("Stage stopped after a fatal host or event-loop error".into());
    }
    if status.close_requested.load(std::sync::atomic::Ordering::Relaxed) {
        return Err("The host closed the benchmark window during measurement".into());
    }
    Ok(())
}

impl Rig {
    /// Starts the Stage thread, the stand-in threads and builds the scene.
    pub fn start(cfg: RigConfig) -> Result<Rig, String> {
        let io = |e: std::io::Error| e.to_string();
        let status = Arc::new(StageStatus::default());
        let (stage_stats, content_stats, dyn_stats, raster_stats) = (
            ThreadStats::new(),
            ThreadStats::new(),
            ThreadStats::new(),
            ThreadStats::new(),
        );

        let (stage_ends, content_links, dyn_links) = lince_wire::channels().map_err(io)?;
        let stage_wake = stage_ends.wake.clone();

        let (content_start, content_rx) = mpsc::channel::<(ContentInit, ContentLinks)>();
        let cs = content_stats.clone();
        let content_join = std::thread::Builder::new()
            .name("content".into())
            .spawn(move || match content_rx.recv() {
                Ok((init, links)) => content::run(init, links, cs),
                Err(_) => Err("content: never started".to_string()),
            })
            .map_err(io)?;
        let (dyn_start, dyn_rx) = mpsc::channel::<(Vec<BodySeed>, DynLinks)>();
        let ds = dyn_stats.clone();
        let dyn_join = std::thread::Builder::new()
            .name("dynamics".into())
            .spawn(move || match dyn_rx.recv() {
                Ok((bodies, links)) => dynamics::run(bodies, links, ds),
                Err(_) => DynReport::default(),
            })
            .map_err(io)?;
        let (raster_start, raster_rx) = mpsc::channel::<(Arc<FontDb>, RasterLinks)>();
        let rs = raster_stats.clone();
        let raster_join = std::thread::Builder::new()
            .name("raster".into())
            .spawn(move || match raster_rx.recv() {
                Ok((fonts, links)) => raster::run(fonts, links, rs),
                Err(_) => RasterReport::default(),
            })
            .map_err(io)?;
        let raster_wake = Wake::parked();

        let (raster_tx, raster_req_rx) = mailbox::<RasterRequest>(64, Some(raster_wake.clone()));
        let (raster_done_tx, raster_rx) = mailbox::<RasterDone>(64, Some(stage_wake.clone()));
        let (ctl, ctl_rx) = mailbox::<StageCtl>(4096, Some(stage_wake.clone()));

        let links = StageLinks::new(stage_ends, raster_tx, raster_rx, ctl_rx);
        let (info_tx, info_rx) = mpsc::channel();
        let startup = Arc::new(StartupClock::default());
        let start = StageStart {
            startup: startup.clone(),
            cfg: cfg.clone(),
            links,
            status: status.clone(),
            stats: stage_stats.clone(),
            content_start,
            content_links,
            dyn_start,
            dyn_links,
            raster_start,
            raster_links: RasterLinks {
                wake: raster_wake,
                rx: raster_req_rx,
                tx: raster_done_tx,
            },
            info_tx,
        };

        let stage_join = std::thread::Builder::new()
            .name("stage".into())
            .spawn(move || -> Result<StageReport, String> {
                let fail = |start: &StageStart, e: String| {
                    let _ = start.info_tx.send(Err(e.clone()));
                    e
                };
                let headless_outputs = |start: &StageStart| {
                    start.cfg.headless_outputs.clone().unwrap_or_else(|| {
                        let mut outputs = vec![HeadlessOutput::reference_e()];
                        if start.cfg.second_output {
                            outputs.push(HeadlessOutput::reference_l());
                        }
                        outputs
                    })
                };
                if matches!(start.cfg.host, HostChoice::Null) {
                    let outputs = headless_outputs(&start);
                    return match crate::host::null::NullHost::new(&outputs) {
                        Ok(host) => stage_main(
                            Box::new(move |links, cfg, stats, status| {
                                Stage::new_null(host, links, cfg, stats, status)
                            }),
                            DeviceInfo::none(),
                            "null".into(),
                            start,
                        ),
                        Err(e) => Err(fail(&start, e.to_string())),
                    };
                }
                let wsi = matches!(start.cfg.host, HostChoice::Nested(_));
                let t = Instant::now();
                let gpu = match Gpu::new(DeviceConfig {
                    wsi,
                    validation: start.cfg.validation,
                }) {
                    Ok(g) => g,
                    Err(e) => return Err(fail(&start, e.to_string())),
                };
                start.startup.gpu_ns.store(
                    t.elapsed().as_nanos() as u64,
                    std::sync::atomic::Ordering::Relaxed,
                );
                let device = gpu.info().clone();
                let t = Instant::now();
                match start.cfg.host.clone() {
                    HostChoice::Headless | HostChoice::Null => {
                        let outputs = headless_outputs(&start);
                        match HeadlessHost::new(&gpu, &outputs) {
                            Ok(host) => {
                                start.startup.host_ns.store(
                                    t.elapsed().as_nanos() as u64,
                                    std::sync::atomic::Ordering::Relaxed,
                                );
                                stage_main(
                                    Box::new(move |links, cfg, stats, status| {
                                        Stage::new(gpu, host, links, cfg, stats, status)
                                    }),
                                    device,
                                    "headless".into(),
                                    start,
                                )
                            }
                            Err(e) => Err(fail(&start, e.to_string())),
                        }
                    }
                    HostChoice::Nested(opts) => {
                        let mut opts = opts;
                        opts.outputs = if start.cfg.second_output { 2 } else { 1 };
                        match NestedHost::new(&gpu, opts) {
                            Ok(host) => {
                                start.startup.host_ns.store(
                                    t.elapsed().as_nanos() as u64,
                                    std::sync::atomic::Ordering::Relaxed,
                                );
                                stage_main(
                                    Box::new(move |links, cfg, stats, status| {
                                        Stage::new(gpu, host, links, cfg, stats, status)
                                    }),
                                    device,
                                    "nested".into(),
                                    start,
                                )
                            }
                            Err(e) => Err(fail(&start, e.to_string())),
                        }
                    }
                }
            })
            .map_err(io)?;

        let info = match info_rx.recv_timeout(Duration::from_secs(60)) {
            Ok(Ok(info)) => info,
            Ok(Err(e)) => return Err(e),
            Err(_) => return Err("the stage thread did not start within 60 s".into()),
        };
        let mut threads = vec![
            RigThread {
                name: "stage".into(),
                stats: stage_stats,
            },
            RigThread {
                name: "content".into(),
                stats: content_stats,
            },
            RigThread {
                name: "dynamics".into(),
                stats: dyn_stats,
            },
            RigThread {
                name: "raster".into(),
                stats: raster_stats,
            },
        ];
        for (name, stats) in &info.host_threads {
            threads.push(RigThread {
                name: name.clone(),
                stats: stats.clone(),
            });
        }
        #[cfg(feature = "measure")]
        let stage_drm = procfs::drm_clients().iter().map(|c| c.id).collect();
        Ok(Rig {
            ctl,
            status,
            threads,
            info,
            #[cfg(feature = "measure")]
            stage_drm,
            startup,
            stage_join,
            content_join,
            dyn_join,
            raster_join,
        })
    }

    /// Sends a control message to the Stage.
    pub fn send(&mut self, ctl: StageCtl) {
        self.ctl.send(ctl);
    }

    /// Polls `pred` every millisecond until it holds or `timeout` passes.
    pub fn wait_until(&self, timeout: Duration, pred: impl Fn(&StageStatus) -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if check_stage(&self.status).is_err() {
                return false;
            }
            if pred(&self.status) {
                return true;
            }
            if Instant::now() >= deadline || self.stage_join.is_finished() {
                return pred(&self.status);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Stops every thread and collects their reports.
    pub fn finish(mut self) -> Result<RigReport, String> {
        self.ctl.send(StageCtl::Stop);
        let stage = self
            .stage_join
            .join()
            .map_err(|_| "stage thread panicked".to_string())??;
        let content = self
            .content_join
            .join()
            .map_err(|_| "content thread panicked".to_string())??;
        let dynamics = self
            .dyn_join
            .join()
            .map_err(|_| "dynamics thread panicked".to_string())?;
        let raster = self
            .raster_join
            .join()
            .map_err(|_| "raster thread panicked".to_string())?;
        check_stage(&self.status)?;
        Ok(RigReport {
            stage,
            content,
            dynamics,
            raster,
        })
    }
}
