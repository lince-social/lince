use super::Spatial;
use crate::geom::Rect;
use crate::gpu::frame::SliceTicket;
use crate::gpu::world::effect::{
    EffectPipeline, EffectRing, EffectRingMemory, effect_begin, effect_finish, effect_tiles,
};
use crate::gpu::{Gpu, GpuError, GpuResult};
use crate::host::Host;
use crate::present::clock::ClockState;
use crate::scene::alloc::ArenaRange;
use crate::scene::types::{Kind, Prim, SurfaceGpu, prim_flags};
use crate::shell::placements::Row;
use crate::shell::view::Lod;
use crate::stage::Stage;
use crate::sync::{Receiver, Sender, Wake, mailbox};
use crate::time::{Ns, now_ns};
use lince_wire::ItemId;
use lince_wire::effect_inputs::EffectInputs;
use lince_world::effect::{
    Diagnostic, EffectMode, SLICE_WORST_NS, TileCost, tile_at, tile_count, tile_px, tile_side,
};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};

mod embedded;
pub use embedded::EmbeddedCounters;
pub(crate) mod readback;

const BUDGET_SHARE: f64 = 0.25;
const ALONE_GAP_NS: Ns = 3_000_000;
const ROOM_RETRY_NS: Ns = 4_000_000;
const MAX_TILES: usize = 64;
const SIDE_MIN: u32 = 16;
const SIDE_MAX_FLAT: u32 = 2048;
const SIDE_MAX_FACE: u32 = 1024;
const IMAGE_PX_MAX: f64 = (4u64 << 20) as f64;
const RESIZE_RATIO: f32 = 1.25;
const STEADY_NS: Ns = 150_000_000;
const RES_STEPS: [f32; 4] = [1.0, 0.75, 0.5, 0.35];
const HZ_STEPS: [f32; 3] = [60.0, 30.0, 15.0];
const RECOVER_IMAGES: u32 = 120;
const MATERIAL_SIDE: u32 = 512;
const T_WRAP_S: f64 = 3600.0;

fn effect_log() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LINCE_STAGE_EFFECT_LOG").is_ok_and(|v| v == "1"))
}

fn room_rule() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LINCE_STAGE_EFFECT_ROOM").map_or(true, |v| v != "off"))
}

fn device_cost(gpu: Option<&Gpu>) -> TileCost {
    if let Ok(v) = std::env::var("LINCE_STAGE_EFFECT_COST") {
        let f: Vec<f64> = v
            .split(',')
            .filter_map(|x| x.trim().parse::<f64>().ok())
            .collect();
        if let [ns_per_op, ns_per_px, ns_per_tile, ns_per_draw, min_px] = f[..]
            && ns_per_op > 0.0
            && [ns_per_px, ns_per_tile, ns_per_draw, min_px]
                .iter()
                .all(|&x| x >= 0.0)
        {
            return TileCost {
                ns_per_op,
                ns_per_px,
                ns_per_tile,
                ns_per_draw,
                min_px,
            };
        }
    }
    match gpu.map(|g| g.shared.info.name.as_str()) {
        Some(name) if name.contains("TGL GT2") => TileCost::INTEL_TGL_GT2,
        _ => TileCost::UNCALIBRATED,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cadence {
    EveryFrame,
    Hz(f32),
    Frozen,
}

#[derive(Debug, Default)]
pub struct EffectStats {
    pub state: AtomicU32,
    pub diagnostics: Mutex<Vec<Diagnostic>>,
    pub ops_bound: AtomicU32,
    pub animated: AtomicU32,
    pub images: AtomicU64,
    pub slices: AtomicU64,
    pub tiles: AtomicU64,
    pub gpu_ns: AtomicU64,
    pub size: AtomicU64,
    pub res_pct: AtomicU32,
    pub hz: AtomicU32,
    pub last_image_ns: AtomicU64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EffectsProbe {
    pub views: usize,
    pub programs: usize,
    pub after_frame: u64,
    pub alone: u64,
    pub skipped_budget: u64,
    pub skipped_room: u64,
    pub skipped_slot: u64,
    pub worst_ns_max: u64,
    pub gpu_ns_max: u64,
    pub gpu_ns_sum: u64,
    pub est_ns_sum: u64,
    pub over_worst: u64,
    pub compiles: u64,
    pub compile_ns_max: u64,
    pub rings: u64,
    pub ring_ns_max: u64,
    pub unavailable: bool,
    pub ns_per_op: f64,
    pub ns_per_px: f64,
    pub ns_per_tile: f64,
    pub ns_per_draw: f64,
    pub min_px: f64,
}

struct Program {
    id: u64,
    hash: u64,
    mode: EffectMode,
    state: ProgramState,
    ns_per_px: Option<f64>,
    mesh: bool,
}

enum ProgramState {
    Checking,
    Ready {
        pipe: Option<Arc<EffectPipeline>>,
        ops_bound: u32,
        uses_time: bool,
    },
    Failed(Vec<Diagnostic>),
}

struct Work {
    next_ring: bool,
    image: usize,
    program: u64,
    pipe: Arc<EffectPipeline>,
    ops_bound: u32,
    mode: EffectMode,
    side: u32,
    tiles: u32,
    done: u32,
    pending: u32,
    t: f32,
    inputs: EffectInputs,
    since: Ns,
    slices: u32,
}

pub(crate) struct EffectView {
    id: u64,
    pub(crate) view: u32,
    item: ItemId,
    row: Row,
    spatial: bool,
    program: Option<u64>,
    candidate: Option<u64>,
    report: Option<(u64, u64)>,
    cadence: Cadence,
    started: Ns,
    ring: Option<EffectRing>,
    next_ring: Option<EffectRing>,
    ring_wait: Option<(u64, [u32; 2])>,
    front: Option<usize>,
    work: Option<Work>,
    stale: bool,
    want: [u32; 2],
    want_since: Ns,
    res_step: usize,
    hz_step: usize,
    rate: Option<f32>,
    skips: u32,
    good: u32,
    last_start: Ns,
    last_image: Ns,
    shown: bool,
    demand: bool,
    area: f64,
    slot: Option<u32>,
    prims: ArenaRange,
    prim_bounds: Rect,
    stats: Arc<EffectStats>,
    material: Option<(usize, u16)>,
    slots: Option<[u32; 2]>,
    embed: Option<[f32; 2]>,
    inputs: EffectInputs,
    readback: Option<readback::Readback>,
}

impl EffectView {
    fn take_inputs(&mut self, inputs: EffectInputs) {
        if self.inputs != inputs {
            self.inputs = inputs;
            self.stale = true;
        }
    }

    fn hz(&self, uses_time: bool) -> Option<f32> {
        match (uses_time, self.cadence) {
            (false, _) | (_, Cadence::Frozen) => None,
            (true, Cadence::Hz(f)) => Some(f.min(HZ_STEPS[self.hz_step]).max(0.1)),
            (true, Cadence::EveryFrame) => match self.rate {
                Some(r) => Some(r.min(HZ_STEPS[self.hz_step])),
                None => (self.hz_step > 0).then_some(HZ_STEPS[self.hz_step]),
            },
        }
    }
}

struct InFlight {
    ticket: SliceTicket,
    est_ns: f64,
    worst_ns: f64,
    draw_ns: f64,
    tile_ns: f64,
    draws: Vec<(u64, u32, u64, f64, u64)>,
    copy: Option<readback::CopyOut>,
    _pipes: Vec<Arc<EffectPipeline>>,
}

enum Job {
    Compile {
        program: u64,
        source: Arc<str>,
        mode: EffectMode,
    },
    Ring {
        ticket: u64,
        size: [u32; 2],
        srgb: bool,
        depth: bool,
    },
    ReadBuffer { ticket: u64, size: [u32; 2] },
}

enum Done {
    Compiled {
        program: u64,
        result: Result<(Option<EffectPipeline>, u32, bool), Vec<Diagnostic>>,
        ns: u64,
    },
    Ring {
        ticket: u64,
        made: GpuResult<EffectRingMemory>,
        ns: u64,
    },
    ReadBuffer {
        ticket: u64,
        size: [u32; 2],
        made: GpuResult<crate::gpu::memory::Buffer>,
    },
}

struct Worker {
    tx: Option<mpsc::Sender<Job>>,
    rx: Receiver<Done>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        drop(self.tx.take());
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn worker_main(gpu: Option<Gpu>, rx: mpsc::Receiver<Job>, mut tx: Sender<Done>) {
    while let Ok(job) = rx.recv() {
        let t0 = now_ns();
        let done = match job {
            Job::Compile {
                program,
                source,
                mode: _,
            } if lince_world::effect::mesh::gpu::is_recipe(&source) => Done::Compiled {
                program,
                result: super::motion::picture_program(gpu.as_ref(), &source),
                ns: now_ns().saturating_sub(t0),
            },
            Job::Compile {
                program,
                source,
                mode,
            } => {
                let result = super::volume::tile_program(&source, mode).and_then(|p| match &gpu {
                    None => Ok((None, p.ops_bound, p.uses_time)),
                    Some(gpu) => EffectPipeline::with_block(gpu, &p.wgsl, p.ops_bound, p.inputs)
                        .map(|pipe| (Some(pipe), p.ops_bound, p.uses_time))
                        .map_err(|e| {
                            vec![Diagnostic {
                                line: None,
                                column: None,
                                message: format!(
                                    "The program could not be made on this device: {e}"
                                ),
                            }]
                        }),
                });
                Done::Compiled {
                    program,
                    result,
                    ns: now_ns().saturating_sub(t0),
                }
            }
            Job::Ring {
                ticket,
                size,
                srgb,
                depth,
            } => {
                let made = match &gpu {
                    Some(gpu) => EffectRingMemory::new(gpu, size[0], size[1], srgb)
                        .and_then(|m| if depth { m.with_depth(gpu) } else { Ok(m) }),
                    None => Err(GpuError::Missing("a device for an effect's images".into())),
                };
                Done::Ring {
                    ticket,
                    made,
                    ns: now_ns().saturating_sub(t0),
                }
            }
            Job::ReadBuffer { ticket, size } => {
                let made = match &gpu {
                    Some(gpu) => readback::buffer(gpu, size),
                    None => Err(GpuError::Missing(
                        "a device for an effect's read-back".into(),
                    )),
                };
                Done::ReadBuffer { ticket, size, made }
            }
        };
        tx.send(done);
        tx.flush();
        while tx.spilled() > 0 {
            std::thread::sleep(std::time::Duration::from_millis(1));
            tx.flush();
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Budget {
    tokens: f64,
    at: Ns,
}

impl Budget {
    fn cap(period: u64) -> f64 {
        BUDGET_SHARE * period as f64
    }

    fn refill(&mut self, now: Ns, period: u64) {
        let cap = Self::cap(period);
        self.tokens = if self.at == 0 {
            cap
        } else {
            (self.tokens + now.saturating_sub(self.at) as f64 * BUDGET_SHARE).min(cap)
        };
        self.at = now;
    }

    fn room(&self, period: u64) -> (f64, bool) {
        (self.tokens.max(0.0), self.tokens >= Self::cap(period) - 1.0)
    }

    fn ready_at(&self, need: f64) -> Ns {
        self.at + ((need - self.tokens).max(0.0) / BUDGET_SHARE).ceil() as Ns
    }
}

#[derive(Clone, Copy, Debug)]
struct Want {
    view: usize,
    first: u32,
    tiles: u32,
    size: [u32; 2],
    side: u32,
    worst_per_px: f64,
    est_per_px: f64,
    tile_ns: f64,
    draw_ns: f64,
    min_px: f64,
}

#[derive(Debug, Default)]
struct Packed {
    draws: Vec<(usize, u32, u64, f64)>,
    worst: f64,
    est: f64,
    est_full: bool,
    worst_full: bool,
}

fn pack(wants: &[Want], worst_cap: f64, est_room: f64, first_free: bool) -> Packed {
    let mut p = Packed::default();
    let mut n = 0usize;
    for w in wants {
        let (mut k, mut px_sum, mut est_sum) = (0u32, 0u64, 0.0f64);
        while w.first.saturating_add(k) < w.tiles && n < MAX_TILES {
            let Some([_, _, tw, th]) = tile_at(w.size, w.side, w.first + k) else {
                break;
            };
            let px = u64::from(tw) * u64::from(th);
            let fixed = w.tile_ns + if k == 0 { w.draw_ns } else { 0.0 };
            let (worst, est) = (
                fixed + (px as f64).max(w.min_px) * w.worst_per_px,
                fixed + px as f64 * w.est_per_px,
            );
            if p.worst + worst > worst_cap {
                p.worst_full = true;
                break;
            }
            if p.est + est > est_room && !(first_free && n == 0) {
                p.est_full = true;
                break;
            }
            p.worst += worst;
            p.est += est;
            px_sum += px;
            est_sum += est;
            k += 1;
            n += 1;
        }
        if k > 0 {
            p.draws.push((w.view, k, px_sum, est_sum));
        }
        if n >= MAX_TILES || p.worst_full || p.est_full {
            break;
        }
    }
    p
}

#[derive(Default)]
pub(crate) struct Effects {
    pub(crate) views: Vec<EffectView>,
    programs: Vec<Program>,
    worker: Option<Worker>,
    queue: Vec<Job>,
    next_id: u64,
    in_flight: Option<InFlight>,
    budget: Budget,
    cost: Option<TileCost>,
    unavailable: bool,
    room_misses: u32,
    pub(crate) next_mode: Option<EffectMode>,
    readback_views: u32,
    stats: EffectsProbe,
}

impl Effects {
    pub(crate) fn has_mail(&self) -> bool {
        self.worker.as_ref().is_some_and(|w| !w.rx.is_empty())
    }

    fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    pub(crate) fn flush(&mut self, gpu: Option<&Gpu>, wake: &Arc<Wake>) {
        if self.queue.is_empty() {
            return;
        }
        if self.worker.is_none() {
            let (job_tx, job_rx) = mpsc::channel::<Job>();
            let (done_tx, done_rx) = mailbox::<Done>(16, Some(wake.clone()));
            let gpu = gpu.cloned();
            if let Ok(join) = std::thread::Builder::new()
                .name("world-effects".into())
                .spawn(move || worker_main(gpu, job_rx, done_tx))
            {
                self.worker = Some(Worker {
                    tx: Some(job_tx),
                    rx: done_rx,
                    join: Some(join),
                });
            }
        }
        let Some(tx) = self.worker.as_ref().and_then(|w| w.tx.as_ref()) else {
            return;
        };
        for job in self.queue.drain(..) {
            if tx.send(job).is_err() {
                break;
            }
        }
    }

    fn program_for(&mut self, source: &str) -> (u64, EffectInputs) {
        use std::hash::{Hash, Hasher};
        let (text, inputs) = if lince_wire::effect_inputs::enabled() {
            lince_wire::effect_inputs::split(source)
        } else {
            (std::borrow::Cow::Borrowed(source), None)
        };
        let (source, inputs): (&str, EffectInputs) = (&text, inputs.unwrap_or_default());
        let mode = self.next_mode.take().unwrap_or(EffectMode::Flat);
        let mut h = std::hash::DefaultHasher::new();
        source.hash(&mut h);
        let hash = h.finish();
        if let Some(p) = self
            .programs
            .iter()
            .find(|p| p.hash == hash && p.mode == mode)
        {
            return (p.id, inputs);
        }
        let id = self.id();
        let mesh = lince_world::effect::mesh::gpu::is_recipe(source);
        self.programs.push(Program {
            id,
            hash,
            mode,
            state: ProgramState::Checking,
            ns_per_px: None,
            mesh,
        });
        self.queue.push(Job::Compile {
            program: id,
            source: Arc::from(source),
            mode,
        });
        (id, inputs)
    }

    fn program(&self, id: u64) -> Option<&Program> {
        self.programs.iter().find(|p| p.id == id)
    }

    fn drop_unused_programs(&mut self) {
        let views = &self.views;
        self.programs.retain(|p| {
            views
                .iter()
                .any(|v| v.program == Some(p.id) || v.candidate == Some(p.id))
        });
    }

    fn ask_ring(&mut self, i: usize, size: [u32; 2]) {
        let ticket = self.id();
        let srgb = self.views[i].material.is_some();
        let depth = [self.views[i].candidate, self.views[i].program]
            .into_iter()
            .flatten()
            .any(|p| self.program(p).is_some_and(|p| p.mesh));
        self.queue.push(Job::Ring {
            ticket,
            size,
            srgb,
            depth,
        });
        self.views[i].ring_wait = Some((ticket, size));
    }

    pub(crate) fn probe(&self) -> EffectsProbe {
        let cost = self.cost.unwrap_or(TileCost::UNCALIBRATED);
        EffectsProbe {
            views: self.views.len(),
            programs: self.programs.len(),
            unavailable: self.unavailable,
            ns_per_op: cost.ns_per_op,
            ns_per_px: cost.ns_per_px,
            ns_per_tile: cost.ns_per_tile,
            ns_per_draw: cost.ns_per_draw,
            min_px: cost.min_px,
            ..self.stats
        }
    }
}

pub(crate) fn effect_prims(spatial: &Spatial, v: u32, row: Row) -> Option<(ArenaRange, Rect)> {
    let e = spatial
        .effects
        .views
        .iter()
        .find(|e| e.view == v && e.row == row && e.material.is_none() && e.embed.is_none())?;
    (e.front.is_some() && !e.prims.is_empty()).then_some((e.prims, e.prim_bounds))
}

fn image_size(half: [f32; 2], scale: f32, px_per_unit: f64, res: f32, side_max: u32) -> [u32; 2] {
    let k = f64::from(scale.max(1e-6)) * px_per_unit * f64::from(res);
    let (mut w, mut h) = (
        2.0 * f64::from(half[0].max(0.0)) * k,
        2.0 * f64::from(half[1].max(0.0)) * k,
    );
    if w * h > IMAGE_PX_MAX {
        let s = (IMAGE_PX_MAX / (w * h)).sqrt();
        w *= s;
        h *= s;
    }
    let side = |x: f64| (x.round() as u32).clamp(SIDE_MIN, side_max);
    [side(w), side(h)]
}

fn far_apart(a: [u32; 2], b: [u32; 2]) -> bool {
    let r = |x: u32, y: u32| x.max(1) as f32 / y.max(1) as f32;
    (0..2).any(|i| r(a[i], b[i]) > RESIZE_RATIO || r(b[i], a[i]) > RESIZE_RATIO)
}

impl<H: Host> Stage<H> {
    pub fn show_effect(
        &mut self,
        view: u32,
        item: ItemId,
        source: &str,
        cadence: Cadence,
        report: Option<(u64, u64)>,
    ) -> Option<Arc<EffectStats>> {
        let row = self.item_row(item)?;
        self.shell.views.get(view as usize)?;
        if let Some(i) = self
            .spatial
            .effects
            .views
            .iter()
            .position(|e| e.view == view && e.item == item && e.embed.is_none())
        {
            self.spatial.effects.views[i].cadence = cadence;
            self.set_effect_source(view, item, source, report);
            return Some(self.spatial.effects.views[i].stats.clone());
        }
        let now = now_ns();
        let e = &mut self.spatial.effects;
        let (program, inputs) = e.program_for(source);
        let id = e.id();
        let stats = Arc::new(EffectStats {
            res_pct: AtomicU32::new(100),
            ..EffectStats::default()
        });
        let spatial = self.spatial.view(view).is_some();
        let e = &mut self.spatial.effects;
        e.views.push(EffectView {
            id,
            view,
            item,
            row,
            spatial,
            program: None,
            candidate: Some(program),
            report,
            cadence,
            started: now,
            ring: None,
            next_ring: None,
            ring_wait: None,
            front: None,
            work: None,
            stale: true,
            want: [0; 2],
            want_since: now,
            res_step: 0,
            hz_step: 0,
            rate: None,
            skips: 0,
            good: 0,
            last_start: 0,
            last_image: 0,
            shown: true,
            demand: false,
            area: 0.0,
            slot: None,
            prims: ArenaRange::EMPTY,
            prim_bounds: Rect::EMPTY,
            stats: stats.clone(),
            material: None,
            slots: None,
            embed: None,
            inputs,
            readback: None,
        });
        self.effect_programs_landed();
        self.effect_reports(program);
        if let Some(o) = self
            .shell
            .views
            .get(view as usize)
            .map(|v| v.output as usize)
        {
            self.outputs[o].damage.add_full();
            self.outputs[o].dirty = true;
        }
        Some(stats)
    }

    pub fn set_effect_source(
        &mut self,
        view: u32,
        item: ItemId,
        source: &str,
        report: Option<(u64, u64)>,
    ) -> bool {
        let e = &mut self.spatial.effects;
        let Some(i) = e
            .views
            .iter()
            .position(|v| v.view == view && v.item == item && v.embed.is_none())
        else {
            return false;
        };
        let (program, inputs) = e.program_for(source);
        let v = &mut e.views[i];
        if v.program == Some(program) {
            v.candidate = None;
        } else {
            v.candidate = Some(program);
        }
        v.take_inputs(inputs);
        v.report = report.or(v.report);
        e.drop_unused_programs();
        self.effect_programs_landed();
        self.effect_reports(program);
        true
    }

    fn effect_reports(&mut self, program: u64) {
        let e = &mut self.spatial.effects;
        let found = match e.program(program).map(|p| &p.state) {
            Some(ProgramState::Ready { .. }) => Vec::new(),
            Some(ProgramState::Failed(d)) => d.clone(),
            _ => return,
        };
        let due: Vec<(u64, u64)> = e
            .views
            .iter_mut()
            .filter(|v| v.candidate.or(v.program) == Some(program))
            .filter_map(|v| v.report.take())
            .collect();
        for (effect, revision) in due {
            self.effect_checked(effect, revision, &found);
        }
    }

    pub fn hide_effect(&mut self, view: u32, item: ItemId) -> bool {
        match self
            .spatial
            .effects
            .views
            .iter()
            .position(|v| v.view == view && v.item == item && v.embed.is_none())
        {
            Some(i) => {
                self.remove_effect_view(i);
                true
            }
            None => false,
        }
    }

    pub fn effects_probe(&self) -> EffectsProbe {
        self.spatial.effects.probe()
    }

    fn remove_effect_view(&mut self, i: usize) {
        let mut v = self.spatial.effects.views.remove(i);
        let serial = self.serial;
        if let Some(rb) = v.readback.take() {
            self.spatial.effects.readback_views =
                self.spatial.effects.readback_views.saturating_sub(1);
            if let Some(buffer) = rb.into_buffer() {
                self.spatial.retired.push((serial, Box::new(buffer)));
            }
        }
        if !v.prims.is_empty() {
            self.retire_stage_range(v.prims);
        }
        if let Some(slot) = v.slot {
            self.tables.surfaces.write(slot, SurfaceGpu::default());
            self.spatial.retired_slots.push((serial, slot));
        }
        if let (Some((k, m)), Some(_)) = (v.material, v.slots) {
            if let Some(scene) = self.spatial.worlds.get_mut(k) {
                scene.world.set_material_texture(m, None);
            }
            self.set_world_textures(k, &[], v.slots.unwrap_or_default());
        }
        for ring in [v.ring.take(), v.next_ring.take()].into_iter().flatten() {
            self.retire_effect_ring(ring);
        }
        if let Some((k, _)) = v.material {
            self.damage_world(k);
        } else {
            if let Some(view) = self.shell.views.get_mut(v.view as usize) {
                view.list_dirty = true;
            }
            self.damage_effect(v.view, v.row, v.spatial);
        }
        self.spatial.effects.drop_unused_programs();
    }

    pub fn show_effect_on_material(
        &mut self,
        world: usize,
        material: u16,
        source: &str,
        cadence: Cadence,
        report: Option<(u64, u64)>,
    ) -> Option<Arc<EffectStats>> {
        self.spatial.worlds.get(world)?.world.material(material)?;
        if let Some(i) = self
            .spatial
            .effects
            .views
            .iter()
            .position(|e| e.material == Some((world, material)))
        {
            let e = &mut self.spatial.effects;
            e.views[i].cadence = cadence;
            let (program, inputs) = e.program_for(source);
            let v = &mut e.views[i];
            v.candidate = (v.program != Some(program)).then_some(program);
            v.take_inputs(inputs);
            v.report = report.or(v.report);
            e.drop_unused_programs();
            self.effect_programs_landed();
            self.effect_reports(program);
            return Some(self.spatial.effects.views[i].stats.clone());
        }
        let now = now_ns();
        let e = &mut self.spatial.effects;
        let (program, inputs) = e.program_for(source);
        let id = e.id();
        let stats = Arc::new(EffectStats {
            res_pct: AtomicU32::new(100),
            ..EffectStats::default()
        });
        e.views.push(EffectView {
            id,
            view: u32::MAX,
            item: 0,
            row: crate::shell::placements::NO_ROW,
            spatial: true,
            program: None,
            candidate: Some(program),
            report,
            cadence,
            started: now,
            ring: None,
            next_ring: None,
            ring_wait: None,
            front: None,
            work: None,
            stale: true,
            want: [MATERIAL_SIDE; 2],
            want_since: now,
            res_step: 0,
            hz_step: 0,
            rate: None,
            skips: 0,
            good: 0,
            last_start: 0,
            last_image: 0,
            shown: true,
            demand: false,
            area: f64::from(MATERIAL_SIDE) * f64::from(MATERIAL_SIDE),
            slot: None,
            prims: ArenaRange::EMPTY,
            prim_bounds: Rect::EMPTY,
            stats: stats.clone(),
            material: Some((world, material)),
            slots: None,
            embed: None,
            inputs,
            readback: None,
        });
        self.effect_programs_landed();
        self.effect_reports(program);
        self.damage_world(world);
        Some(stats)
    }

    pub fn hide_material_effect(&mut self, world: usize, material: u16) -> bool {
        match self
            .spatial
            .effects
            .views
            .iter()
            .position(|v| v.material == Some((world, material)))
        {
            Some(i) => {
                self.remove_effect_view(i);
                true
            }
            None => false,
        }
    }

    pub(super) fn set_world_textures(
        &mut self,
        k: usize,
        claim: &[(u32, ash::vk::ImageView)],
        free: [u32; 2],
    ) {
        let serial = self.serial;
        let Stage { gfx, spatial, .. } = self;
        let Some(scene) = spatial.worlds.get_mut(k) else {
            return;
        };
        for s in free {
            if let Some(t) = scene.textures.get_mut(s as usize) {
                *t = ash::vk::ImageView::null();
            }
        }
        for &(s, view) in claim {
            if let Some(t) = scene.textures.get_mut(s as usize) {
                *t = view;
            }
        }
        let super::super::gfx::Gfx::Vulkan(vk) = gfx else {
            return;
        };
        let super::super::gfx::VulkanGfx {
            frames,
            bindings,
            pipelines,
            ..
        } = &mut **vk;
        let (Some(pipes), Some(wb)) = (pipelines.world.as_ref(), scene.gpu.as_mut()) else {
            return;
        };
        match wb.set_textures(
            pipes,
            frames.staging_ring().buffer.handle,
            bindings.textures.empty_view(),
            &scene.textures,
        ) {
            Ok(old) => spatial.retired.push((serial, Box::new(old))),
            Err(e) => eprintln!("lince-stage: a world's texture slots could not be set: {e}"),
        }
    }

    fn retire_effect_ring(&mut self, ring: EffectRing) {
        let serial = self.serial;
        if let super::super::gfx::Gfx::Vulkan(vk) = &mut self.gfx {
            for tex in ring.tex {
                vk.bindings.textures.drop_texture(tex, serial);
            }
        }
        self.spatial.retired.push((serial, Box::new(ring)));
    }

    fn damage_effect(&mut self, view: u32, row: Row, spatial: bool) {
        if spatial || (row as usize) >= self.shell.placements.half_ext.len() {
            if let Some(o) = self
                .shell
                .views
                .get(view as usize)
                .map(|v| v.output as usize)
                && let Some(out) = self.outputs.get_mut(o)
            {
                out.damage.add_full();
                out.dirty = true;
            }
        } else {
            self.damage_row(row, &Rect::EMPTY);
        }
    }

    pub(crate) fn on_effect_results(&mut self) -> bool {
        let mut done = Vec::new();
        if let Some(w) = self.spatial.effects.worker.as_mut() {
            while let Some(d) = w.rx.recv() {
                done.push(d);
            }
        }
        if done.is_empty() {
            return false;
        }
        for d in done {
            match d {
                Done::ReadBuffer { ticket, size, made } => {
                    self.effect_readback_buffer(ticket, size, made)
                }
                Done::Compiled {
                    program,
                    result,
                    ns,
                } => {
                    let e = &mut self.spatial.effects;
                    e.stats.compiles += 1;
                    e.stats.compile_ns_max = e.stats.compile_ns_max.max(ns);
                    let Some(p) = e.programs.iter_mut().find(|p| p.id == program) else {
                        continue;
                    };
                    let cost = *e.cost.get_or_insert_with(|| device_cost(self.gfx.gpu()));
                    let result = result.and_then(|(pipe, ops_bound, uses_time)| {
                        if lince_world::effect::fits(ops_bound, p.mode, cost) {
                            Ok((pipe, ops_bound, uses_time))
                        } else {
                            Err(vec![Diagnostic { line: None, column: None, message: format!("The shader evaluates up to {ops_bound} expressions a pixel: too many for one slice of this device's GPU.") }])
                        }
                    });
                    match result {
                        Ok((pipe, ops_bound, uses_time)) => {
                            p.state = ProgramState::Ready {
                                pipe: pipe.map(Arc::new),
                                ops_bound,
                                uses_time,
                            }
                        }
                        Err(diagnostics) => {
                            p.state = ProgramState::Failed(diagnostics.clone());
                            for v in e.views.iter().filter(|v| v.candidate == Some(program)) {
                                if let Ok(mut d) = v.stats.diagnostics.lock() {
                                    d.clone_from(&diagnostics);
                                }
                                if v.program.is_none() {
                                    v.stats.state.store(2, Ordering::Relaxed);
                                }
                            }
                            if effect_log() {
                                eprintln!(
                                    "effects: program {program} failed its check in {} µs: {diagnostics:?}",
                                    ns / 1000
                                );
                            }
                        }
                    }
                    self.effect_reports(program);
                }
                Done::Ring { ticket, made, ns } => {
                    let e = &mut self.spatial.effects;
                    let Some(i) = e
                        .views
                        .iter()
                        .position(|v| v.ring_wait.is_some_and(|w| w.0 == ticket))
                    else {
                        continue;
                    };
                    e.views[i].ring_wait = None;
                    let mem = match made {
                        Ok(m) => m,
                        Err(err) => {
                            eprintln!("lince-stage: an effect's images could not be made: {err}");
                            continue;
                        }
                    };
                    e.stats.rings += 1;
                    e.stats.ring_ns_max = e.stats.ring_ns_max.max(ns);
                    let super::super::gfx::Gfx::Vulkan(vk) = &mut self.gfx else {
                        continue;
                    };
                    let ring = match EffectRing::from_memory(&mut vk.bindings.textures, mem) {
                        Ok(r) => r,
                        Err(err) => {
                            eprintln!("lince-stage: an effect's images could not be placed: {err}");
                            continue;
                        }
                    };
                    if let Some((k, _)) = self.spatial.effects.views[i].material {
                        let old = self.spatial.effects.views[i].slots;
                        let free: Vec<u32> = self.spatial.worlds.get(k).map_or(Vec::new(), |w| {
                            (0..w.textures.len() as u32)
                                .rev()
                                .filter(|&s| {
                                    w.textures[s as usize] == ash::vk::ImageView::null()
                                        || old.is_some_and(|o| o.contains(&s))
                                })
                                .take(2)
                                .collect()
                        });
                        let [Some(&a), Some(&b)] = [free.first(), free.get(1)] else {
                            eprintln!(
                                "lince-stage: no free world texture slot for an effect's images"
                            );
                            self.retire_effect_ring(ring);
                            continue;
                        };
                        let empty = match &self.gfx {
                            super::super::gfx::Gfx::Vulkan(vk) => vk.bindings.textures.empty_view(),
                            super::super::gfx::Gfx::Null(_) => ash::vk::ImageView::null(),
                        };
                        if let Some((_, m)) = self.spatial.effects.views[i].material
                            && let Some(scene) = self.spatial.worlds.get_mut(k)
                        {
                            scene.world.set_material_texture(m, None);
                        }
                        self.set_world_textures(
                            k,
                            &[(a, empty), (b, empty)],
                            old.unwrap_or([u32::MAX; 2]),
                        );
                        self.spatial.effects.views[i].slots = Some([a, b]);
                        if let Some(old_ring) = self.spatial.effects.views[i].ring.take() {
                            self.spatial.effects.views[i].front = None;
                            self.spatial.effects.views[i].work = None;
                            self.retire_effect_ring(old_ring);
                        }
                    }
                    let v = &mut self.spatial.effects.views[i];
                    v.stats.size.store(
                        u64::from(ring.size[0]) | (u64::from(ring.size[1]) << 32),
                        Ordering::Relaxed,
                    );
                    let old_next = if v.ring.is_none() {
                        v.ring = Some(ring);
                        None
                    } else {
                        if v.work.as_ref().is_some_and(|w| w.next_ring) {
                            v.work = None;
                        }
                        v.next_ring.replace(ring)
                    };
                    v.stale = true;
                    if let Some(r) = old_next {
                        self.retire_effect_ring(r);
                    }
                }
            }
        }
        self.effect_programs_landed();
        true
    }

    fn effect_programs_landed(&mut self) {
        let device = matches!(self.gfx, super::super::gfx::Gfx::Vulkan(_));
        let e = &mut self.spatial.effects;
        let mut changed = false;
        for i in 0..e.views.len() {
            let Some(c) = e.views[i].candidate else {
                continue;
            };
            let Some(p) = e.programs.iter().find(|p| p.id == c) else {
                continue;
            };
            let ProgramState::Ready {
                ops_bound,
                uses_time,
                ..
            } = p.state
            else {
                continue;
            };
            let v = &mut e.views[i];
            v.program = Some(c);
            v.candidate = None;
            v.stale = true;
            if let Some(rb) = v.readback.as_mut() {
                rb.landed();
            }
            v.stats.state.store(1, Ordering::Relaxed);
            v.stats.ops_bound.store(ops_bound, Ordering::Relaxed);
            v.stats
                .animated
                .store(u32::from(uses_time), Ordering::Relaxed);
            if let Ok(mut d) = v.stats.diagnostics.lock() {
                d.clear();
            }
            if device && v.ring.is_none() && v.ring_wait.is_none() && v.want[0] > 0 {
                let want = v.want;
                e.ask_ring(i, want);
            }
            changed = true;
        }
        if changed {
            e.drop_unused_programs();
        }
    }

    pub(crate) fn effects_frame(&mut self, vi: u32, now: Ns) {
        if !self
            .spatial
            .effects
            .views
            .iter()
            .any(|e| e.view == vi && e.material.is_none())
        {
            return;
        }
        let Some(view) = self.shell.views.get(vi as usize) else {
            return;
        };
        let spatial = self.spatial.view(vi).is_some();
        let (ppu, ppl) = (
            if spatial {
                f64::from(view.px_per_logical)
            } else {
                view.px_per_unit()
            },
            view.px_per_logical,
        );
        let _ = ppl;
        for i in 0..self.spatial.effects.views.len() {
            if self.spatial.effects.views[i].view != vi
                || self.spatial.effects.views[i].material.is_some()
            {
                continue;
            }
            let item = self.spatial.effects.views[i].item;
            let Some(row) = self.item_row(item) else {
                self.spatial.effects.views[i].demand = false;
                continue;
            };
            let Some(view) = self.shell.views.get(vi as usize) else {
                return;
            };
            let vis = view
                .visible
                .iter()
                .find(|r| r.row == row)
                .is_some_and(|r| r.lod != Lod::Hidden && !r.occluded);
            let pl = &self.shell.placements;
            let (half, scale) = (
                pl.half_ext
                    .get(row as usize)
                    .map_or([0.0; 2], |h| [h[0], h[1]]),
                pl.resolved.get(row as usize).map_or(1.0, |p| p.scale),
            );
            let half = self.spatial.effects.views[i]
                .embed
                .map_or(half, |s| [s[0] * 0.5, s[1] * 0.5]);
            let mesh = {
                let e = &self.spatial.effects;
                e.views[i]
                    .program
                    .or(e.views[i].candidate)
                    .and_then(|p| e.program(p))
                    .is_some_and(|p| p.mesh)
            };
            let moved = {
                let v = &mut self.spatial.effects.views[i];
                v.spatial = spatial;
                v.demand = vis;
                v.shown = true;
                let k = f64::from(scale) * ppu;
                v.rate = mesh.then(|| lince_world::effect::mesh::moving_rate(k as f32));
                v.area = 4.0 * f64::from(half[0]) * f64::from(half[1]) * k * k;
                let moved = v.row != row;
                v.row = row;
                let want = image_size(
                    half,
                    scale,
                    ppu,
                    RES_STEPS[v.res_step],
                    if spatial {
                        SIDE_MAX_FACE
                    } else {
                        SIDE_MAX_FLAT
                    },
                );
                if want != v.want {
                    v.want = want;
                    v.want_since = now;
                }
                moved
            };
            if moved {
                let old =
                    std::mem::replace(&mut self.spatial.effects.views[i].prims, ArenaRange::EMPTY);
                if !old.is_empty() {
                    self.retire_stage_range(old);
                }
                self.place_effect(i);
            }
            let e = &mut self.spatial.effects;
            let v = &e.views[i];
            if v.program.is_none() || !matches!(self.gfx, super::super::gfx::Gfx::Vulkan(_)) {
                continue;
            }
            let have = v
                .ring_wait
                .map(|w| w.1)
                .or(v.next_ring.as_ref().map(|r| r.size))
                .or(v.ring.as_ref().map(|r| r.size));
            let ask = match have {
                None => true,
                Some(h) => far_apart(h, v.want) && now.saturating_sub(v.want_since) >= STEADY_NS,
            };
            if ask {
                let want = v.want;
                e.ask_ring(i, want);
            }
        }
    }

    fn place_effect(&mut self, i: usize) {
        let Some(v) = self.spatial.effects.views.get(i) else {
            return;
        };
        let (row, view, spatial) = (v.row, v.view, v.spatial);
        let (Some(ring), Some(front)) = (v.ring.as_ref(), v.front) else {
            return;
        };
        let (tex, size) = (ring.tex[front], ring.size);
        let Some(&half) = self.shell.placements.half_ext.get(row as usize) else {
            return;
        };
        let Some(slot) = v.slot.or_else(|| self.surfaces.alloc_slot()) else {
            return;
        };
        self.tables.surfaces.write(
            slot,
            SurfaceGpu::new(tex, 0, size, 1, SurfaceGpu::UV_IDENTITY),
        );
        if self.spatial.effects.views[i].embed.is_some() {
            self.damage_image_slot(slot);
            return;
        }
        let local = [0.0, 0.0, 2.0 * half[0], 2.0 * half[1]];
        let bounds = Rect::from_xywh(local[0], local[1], local[2], local[3]);
        let v = &mut self.spatial.effects.views[i];
        v.slot = Some(slot);
        if v.prims.is_empty() || v.prim_bounds != bounds {
            let prim = Prim::surface(
                Kind::Surface,
                local,
                slot,
                0xFFFF_FFFF,
                prim_flags::ROOT_DIRECT,
                row,
                0,
            );
            let range = match self.arena_alloc.alloc(1) {
                Some(range)
                    if self
                        .arena
                        .write(range.block, range.first, std::slice::from_ref(&prim))
                        .is_ok() =>
                {
                    range
                }
                Some(range) => {
                    self.arena_alloc.free(range);
                    ArenaRange::EMPTY
                }
                None => ArenaRange::EMPTY,
            };
            let v = &mut self.spatial.effects.views[i];
            let old = std::mem::replace(&mut v.prims, range);
            v.prim_bounds = bounds;
            if !old.is_empty() {
                self.retire_stage_range(old);
            }
            if let Some(view) = self.shell.views.get_mut(view as usize) {
                view.list_dirty = true;
            }
            let ws = self.shell.placements.workspace[row as usize];
            self.shell.mark_placements_changed(ws);
        }
        self.damage_effect(view, row, spatial);
    }

    pub(crate) fn effects_turn(&mut self, now: Ns) -> bool {
        let e = &self.spatial.effects;
        if e.views.is_empty() && e.in_flight.is_none() {
            return false;
        }
        let mut changed = self.effect_poll(now);
        if self.spatial.effects.readback_views > 0 {
            changed |= self.effect_readback_turn(now);
        }
        if self.spatial.effects.in_flight.is_none() && !self.spatial.effects.unavailable {
            if self.effects_due(now) {
                let latch = self
                    .outputs
                    .iter()
                    .filter_map(|o| match o.clock.state {
                        ClockState::Armed { latch, .. } if latch <= now + ALONE_GAP_NS => {
                            Some(latch)
                        }
                        _ => None,
                    })
                    .max();
                match latch {
                    None => changed |= self.effect_slice(now, true),
                    Some(latch) => self.effects_wake_at(now, latch.saturating_add(ALONE_GAP_NS)),
                }
            } else if changed {
                self.effects_wake(now);
            }
        }
        changed
    }

    pub(crate) fn effect_slice_after_frame(&mut self, _o: usize, now: Ns) {
        let e = &self.spatial.effects;
        if e.views.is_empty() || e.in_flight.is_some() || e.unavailable {
            return;
        }
        if self.effects_due(now) {
            self.effect_slice(now, false);
        } else {
            self.effects_wake(now);
        }
    }

    fn effects_period(&self) -> u64 {
        self.spatial
            .effects
            .views
            .iter()
            .filter_map(|v| self.shell.views.get(v.view as usize))
            .filter_map(|v| self.outputs.get(v.output as usize))
            .map(|o| o.clock.period_ns)
            .min()
            .unwrap_or(16_666_667)
            .max(1)
    }

    fn effects_due(&self, now: Ns) -> bool {
        let e = &self.spatial.effects;
        e.views.iter().any(|v| self.effect_wants(v, now))
    }

    fn effect_wants(&self, v: &EffectView, now: Ns) -> bool {
        self.effect_due_at(v, now).is_some_and(|at| at <= now)
    }

    fn effect_due_at(&self, v: &EffectView, now: Ns) -> Option<Ns> {
        let e = &self.spatial.effects;
        let demand = match v.material {
            Some((k, _)) => self.spatial.views.iter().any(|sv| sv.world == k),
            None => v.readback.as_ref().map_or(v.demand, |rb| rb.in_demand(now)),
        };
        if !demand || v.ring.is_none() {
            return None;
        }
        if let Some(w) = &v.work {
            return (w.done + w.pending < w.tiles).then_some(now);
        }
        let Some(ProgramState::Ready {
            pipe: Some(_),
            uses_time,
            ..
        }) = v.program.and_then(|p| e.program(p)).map(|p| &p.state)
        else {
            return None;
        };
        if v.stale || v.next_ring.is_some() || v.front.is_none() {
            return Some(now);
        }
        if !uses_time || v.cadence == Cadence::Frozen || !v.shown {
            return None;
        }
        match v.hz(*uses_time) {
            None => Some(now),
            Some(hz) => Some(v.last_start.saturating_add((1e9 / f64::from(hz)) as Ns)),
        }
    }

    pub(crate) fn effects_wake(&mut self, now: Ns) {
        let soonest = self
            .spatial
            .effects
            .views
            .iter()
            .filter_map(|v| {
                self.effect_due_at(v, now)
                    .filter(|&at| at > now)
                    .map(|at| (at, v.view))
            })
            .min_by_key(|&(at, _)| at);
        let Some((at, view)) = soonest else {
            return;
        };
        if let Some(o) = self
            .shell
            .views
            .get(view as usize)
            .map(|v| v.output as usize)
            .filter(|&o| o < self.outputs.len())
        {
            let action = self.outputs[o].clock.request_wake(now, at);
            self.apply_timer(o, action);
        }
    }

    fn effects_wake_at(&mut self, now: Ns, at: Ns) {
        let outputs: Vec<usize> = self
            .spatial
            .effects
            .views
            .iter()
            .filter(|v| self.effect_wants(v, now))
            .filter_map(|v| self.shell.views.get(v.view as usize))
            .map(|v| v.output as usize)
            .filter(|&o| o < self.outputs.len())
            .collect();
        for o in outputs {
            let action = self.outputs[o].clock.request_wake(now, at);
            self.apply_timer(o, action);
        }
    }

    fn effect_room(&self, now: Ns) -> f64 {
        let start = now.max(self.gpu_queue.free_at);
        let mut room = f64::MAX;
        for o in 0..self.outputs.len() {
            let clock = &self.outputs[o].clock;
            let ctx = self.arm_ctx(o, now);
            let g = u64::from(clock.lead.gpu_estimate(ctx.class, ctx.governor_predicted));
            let safety = u64::from(clock.lead.safety_ns);
            let next = match clock.state {
                ClockState::Armed { target, .. } => target,
                ClockState::FlipPending { target, .. } => target.saturating_add(clock.period_ns),
                ClockState::Idle => {
                    clock.vblank_at_or_after(now.saturating_add(clock.lead_for(&ctx)))
                }
            };
            room = room.min(next as f64 - (start + g + safety) as f64);
        }
        room
    }

    fn next_vblank(&self, vi: u32, now: Ns) -> Ns {
        let Some(o) = self
            .shell
            .views
            .get(vi as usize)
            .map(|v| v.output as usize)
            .filter(|&o| o < self.outputs.len())
        else {
            return now;
        };
        let clock = &self.outputs[o].clock;
        match clock.state {
            ClockState::Armed { target, .. } => target,
            ClockState::FlipPending { target, .. } => target.saturating_add(clock.period_ns),
            ClockState::Idle => {
                clock.vblank_at_or_after(now.saturating_add(clock.lead_for(&self.arm_ctx(o, now))))
            }
        }
    }

    fn effect_slice(&mut self, now: Ns, alone: bool) -> bool {
        if !matches!(self.gfx, super::super::gfx::Gfx::Vulkan(_)) {
            return false;
        }
        let cost = *self
            .spatial
            .effects
            .cost
            .get_or_insert_with(|| device_cost(self.gfx.gpu()));
        let period = self.effects_period();
        self.spatial.effects.budget.refill(now, period);
        let (est_room, first_free) = self.spatial.effects.budget.room(period);
        let room = if room_rule() {
            self.effect_room(now)
        } else {
            f64::MAX
        };
        let worst_cap = SLICE_WORST_NS.min(room);
        let mut order: Vec<(f64, usize)> = Vec::new();
        for (i, v) in self.spatial.effects.views.iter().enumerate() {
            if self.effect_wants(v, now) {
                let age = now.saturating_sub(v.last_image).max(1) as f64;
                order.push((v.area.max(1.0) * age, i));
            }
        }
        if order.is_empty() {
            return false;
        }
        order.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut wants = Vec::with_capacity(order.len());
        for &(_, i) in &order {
            let v = &self.spatial.effects.views[i];
            let (size, side, tiles, first, per_px, est_px) = match &v.work {
                Some(w) => {
                    let Some(ring) = (if w.next_ring {
                        v.next_ring.as_ref()
                    } else {
                        v.ring.as_ref()
                    }) else {
                        continue;
                    };
                    let p = self.spatial.effects.program(w.program);
                    let per_px = cost.per_px(w.ops_bound, w.mode);
                    (
                        ring.size,
                        w.side,
                        w.tiles,
                        w.done + w.pending,
                        per_px,
                        p.and_then(|p| p.ns_per_px).unwrap_or(per_px),
                    )
                }
                None => {
                    let Some(p) = v.program.and_then(|p| self.spatial.effects.program(p)) else {
                        continue;
                    };
                    let ProgramState::Ready { ops_bound, .. } = p.state else {
                        continue;
                    };
                    let Some(ring) = v.next_ring.as_ref().or(v.ring.as_ref()) else {
                        continue;
                    };
                    let side = tile_side(tile_px(ops_bound, p.mode, cost));
                    let per_px = cost.per_px(ops_bound, p.mode);
                    (
                        ring.size,
                        side,
                        tile_count(ring.size, side),
                        0,
                        per_px,
                        p.ns_per_px.unwrap_or(per_px),
                    )
                }
            };
            wants.push(Want {
                view: i,
                first,
                tiles,
                size,
                side,
                worst_per_px: per_px,
                est_per_px: est_px,
                tile_ns: cost.ns_per_tile,
                draw_ns: cost.ns_per_draw,
                min_px: cost
                    .min_px
                    .clamp(0.0, lince_world::effect::TILE_MAX_PX as f64),
            });
        }
        let packed = pack(&wants, worst_cap, est_room, first_free);
        if packed.draws.is_empty() {
            let s = &mut self.spatial.effects.stats;
            let at = if packed.worst_full && room < SLICE_WORST_NS {
                s.skipped_room += 1;
                let misses = self.spatial.effects.room_misses.min(4);
                self.spatial.effects.room_misses += 1;
                now + (ROOM_RETRY_NS << misses)
            } else {
                s.skipped_budget += 1;
                let need = wants.first().map_or(0.0, |w| {
                    tile_at(w.size, w.side, w.first)
                        .map_or(0.0, |t| f64::from(t[2]) * f64::from(t[3]) * w.est_per_px)
                });
                self.spatial
                    .effects
                    .budget
                    .ready_at(need.min(Budget::cap(period)))
            };
            if let Some(o) = self
                .spatial
                .effects
                .views
                .get(order[0].1)
                .and_then(|v| self.shell.views.get(v.view as usize))
                .map(|v| v.output as usize)
            {
                let action = self.outputs[o].clock.request_wake(now, at);
                self.apply_timer(o, action);
            }
            return false;
        }
        for &(i, _, _, _) in &packed.draws {
            if self.spatial.effects.views[i].work.is_some() {
                continue;
            }
            let vi = self.spatial.effects.views[i].view;
            let t_show = self.next_vblank(vi, now);
            let e = &mut self.spatial.effects;
            let v = &e.views[i];
            let Some(p) = v.program.and_then(|p| e.program(p)) else {
                continue;
            };
            let ProgramState::Ready {
                pipe: Some(pipe),
                ops_bound,
                ..
            } = &p.state
            else {
                continue;
            };
            let (next_ring, ring) = match (&v.next_ring, &v.ring) {
                (Some(r), _) => (true, r),
                (None, Some(r)) => (false, r),
                (None, None) => continue,
            };
            let image = if next_ring {
                0
            } else {
                v.front.map_or(0, |f| 1 - f)
            };
            let side = tile_side(tile_px(*ops_bound, p.mode, cost));
            let t = ((t_show.saturating_sub(v.started) as f64 * 1e-9) % T_WRAP_S) as f32;
            let work = Work {
                next_ring,
                image,
                program: p.id,
                pipe: pipe.clone(),
                ops_bound: *ops_bound,
                mode: p.mode,
                side,
                tiles: tile_count(ring.size, side),
                done: 0,
                pending: 0,
                t,
                inputs: v.inputs,
                since: now,
                slices: 0,
            };
            let v = &mut e.views[i];
            v.work = Some(work);
            v.last_start = now;
            v.stale = false;
        }
        let serial = self.take_serial();
        let Stage { gfx, spatial, .. } = self;
        let super::super::gfx::Gfx::Vulkan(vk) = gfx else {
            return false;
        };
        let super::super::gfx::VulkanGfx { frames, gpu, .. } = &mut **vk;
        let e = &mut spatial.effects;
        let enc = match frames.begin_slice(serial) {
            Ok(enc) => enc,
            Err(GpuError::Missing(why)) => {
                eprintln!("lince-stage: effects run on no slice on this device: {why}");
                e.unavailable = true;
                for v in &e.views {
                    v.stats.state.store(3, Ordering::Relaxed);
                }
                return false;
            }
            Err(GpuError::Exhausted(_)) => {
                e.stats.skipped_slot += 1;
                return false;
            }
            Err(err) => {
                eprintln!("lince-stage: an effect slice could not begin: {err}");
                return false;
            }
        };
        let (dev, cb) = (&gpu.shared.device, enc.cb());
        let mut pipes: Vec<Arc<EffectPipeline>> = Vec::new();
        let mut draws = Vec::with_capacity(packed.draws.len());
        let mut embedded_pushes = 0u64;
        for &(i, n, px, est) in &packed.draws {
            let v = &e.views[i];
            let Some(w) = v.work.as_ref() else {
                continue;
            };
            let Some(ring) = (if w.next_ring {
                v.next_ring.as_ref()
            } else {
                v.ring.as_ref()
            }) else {
                continue;
            };
            let first = w.done + w.pending;
            effect_begin(dev, cb, ring, w.image, first > 0);
            let tiles: Vec<[u32; 4]> = (0..n)
                .filter_map(|k| tile_at(ring.size, w.side, first + k))
                .collect();
            if w.pipe.mesh.is_some() {
                crate::gpu::world::effect::mesh_tiles(dev, cb, &w.pipe, ring, w.image, &tiles, w.t);
            } else {
                let pushed = effect_tiles(
                    dev,
                    cb,
                    &w.pipe,
                    ring.attach(w.image),
                    ring.size,
                    &tiles,
                    w.t,
                    &w.inputs,
                );
                embedded_pushes += u64::from(pushed && v.embed.is_some());
            }
            effect_finish(dev, cb, ring, w.image);
            if !pipes.iter().any(|p| Arc::ptr_eq(p, &w.pipe)) {
                pipes.push(w.pipe.clone());
            }
            draws.push((v.id, n, px, est, w.program));
        }
        let ticket = match enc.submit() {
            Ok(t) => t,
            Err(err) => {
                eprintln!("lince-stage: an effect slice could not be submitted: {err}");
                return false;
            }
        };
        if embedded_pushes != 0 {
            self.status
                .embedded_time_pushes
                .fetch_add(embedded_pushes, Ordering::Relaxed);
        }
        for &(id, n, ..) in &draws {
            if let Some(v) = e.views.iter_mut().find(|v| v.id == id)
                && let Some(w) = v.work.as_mut()
            {
                w.pending = n;
                w.slices += 1;
            }
        }
        e.budget.tokens -= packed.est;
        e.room_misses = 0;
        let s = &mut e.stats;
        if alone {
            s.alone += 1;
        } else {
            s.after_frame += 1;
        }
        s.worst_ns_max = s.worst_ns_max.max(packed.worst as u64);
        s.est_ns_sum += packed.est as u64;
        if effect_log() {
            eprintln!(
                "effects: slice {serial} {}: {} tiles of {} views, worst {:.0} µs, estimate {:.0} µs, room {:.0} µs, budget {:.0} µs",
                if alone { "alone" } else { "after a frame" },
                draws.iter().map(|d| d.1).sum::<u32>(),
                draws.len(),
                packed.worst * 1e-3,
                packed.est * 1e-3,
                room * 1e-3,
                est_room * 1e-3
            );
        }
        e.in_flight = Some(InFlight {
            ticket,
            est_ns: packed.est,
            worst_ns: packed.worst,
            draw_ns: cost.ns_per_draw,
            tile_ns: cost.ns_per_tile,
            draws,
            _pipes: pipes,
            copy: None,
        });
        self.gpu_queue
            .submitted(now, packed.est.min(u32::MAX as f64) as u32);
        self.effect_poll(now);
        true
    }

    fn effect_poll(&mut self, now: Ns) -> bool {
        let Some(ticket) = self.spatial.effects.in_flight.as_ref().map(|f| f.ticket) else {
            return false;
        };
        let super::super::gfx::Gfx::Vulkan(vk) = &mut self.gfx else {
            return false;
        };
        let Some(ns) = vk.frames.slice_done(ticket) else {
            return false;
        };
        let Some(f) = self.spatial.effects.in_flight.take() else {
            return false;
        };
        self.gpu_queue
            .completed(now, f.est_ns.min(u32::MAX as f64) as u32);
        let e = &mut self.spatial.effects;
        e.stats.gpu_ns_max = e.stats.gpu_ns_max.max(u64::from(ns));
        e.stats.gpu_ns_sum += u64::from(ns);
        if f64::from(ns) > f.worst_ns {
            e.stats.over_worst += 1;
        }
        if effect_log() {
            eprintln!(
                "effects: slice {} done: GPU {:.0} µs against an estimate of {:.0} µs and a worst case of {:.0} µs",
                ticket.serial,
                f64::from(ns) * 1e-3,
                f.est_ns * 1e-3,
                f.worst_ns * 1e-3
            );
        }
        let mut finished = Vec::new();
        for &(id, n, px, est, program) in &f.draws {
            let share = if f.est_ns > 0.0 {
                est / f.est_ns
            } else {
                1.0 / f.draws.len().max(1) as f64
            };
            let gpu = f64::from(ns) * share;
            if px > 0
                && let Some(p) = e.programs.iter_mut().find(|p| p.id == program)
            {
                let fixed = f.draw_ns + f64::from(n) * f.tile_ns;
                let m = (gpu - fixed).max(0.0) / px as f64;
                p.ns_per_px = Some(match p.ns_per_px {
                    Some(old) if m < old => old * 0.7 + m * 0.3,
                    _ => m,
                });
            }
            let Some(i) = e.views.iter().position(|v| v.id == id) else {
                continue;
            };
            let v = &mut e.views[i];
            v.stats.slices.fetch_add(1, Ordering::Relaxed);
            v.stats.tiles.fetch_add(u64::from(n), Ordering::Relaxed);
            v.stats.gpu_ns.fetch_add(gpu as u64, Ordering::Relaxed);
            if let Some(w) = v.work.as_mut() {
                w.done = w.done.saturating_add(w.pending.min(n));
                w.pending = 0;
                if w.done >= w.tiles {
                    finished.push(i);
                }
            }
        }
        for i in finished {
            self.effect_swap(i, now);
        }
        if let Some(copy) = f.copy {
            self.effect_readback_done(copy);
        }
        true
    }

    fn effect_swap(&mut self, i: usize, now: Ns) {
        let (old, period) = {
            let v = &mut self.spatial.effects.views[i];
            let Some(w) = v.work.take() else {
                return;
            };
            let old = if w.next_ring {
                let old = v.ring.take();
                v.ring = v.next_ring.take();
                old
            } else {
                None
            };
            v.front = Some(w.image);
            v.shown = false;
            v.last_image = now;
            let current = v.program == Some(w.program);
            if let Some(rb) = v.readback.as_mut() {
                rb.swapped(current);
            }
            v.stats.images.fetch_add(1, Ordering::Relaxed);
            if v.embed.is_some() {
                self.status.embedded_images.fetch_add(1, Ordering::Release);
            }
            v.stats
                .last_image_ns
                .store(now.saturating_sub(w.since), Ordering::Relaxed);
            (old, (w.slices, now.saturating_sub(w.since)))
        };
        if let Some(r) = old {
            self.retire_effect_ring(r);
        }
        if let (Some((k, m)), Some(slots), Some(front)) = (
            self.spatial.effects.views[i].material,
            self.spatial.effects.views[i].slots,
            self.spatial.effects.views[i].front,
        ) {
            let slot = slots[front & 1];
            let view = self.spatial.effects.views[i]
                .ring
                .as_ref()
                .map(|r| r.sample(front));
            let named = self
                .spatial
                .worlds
                .get(k)
                .and_then(|w| w.textures.get(slot as usize))
                .copied();
            if let Some(view) = view
                && named != Some(view)
            {
                self.set_world_textures(k, &[(slot, view)], [u32::MAX; 2]);
            }
            if let Some(scene) = self.spatial.worlds.get_mut(k) {
                scene.world.set_material_texture(m, Some(slot));
            }
            self.damage_world(k);
        }
        let uses_time = {
            let e = &self.spatial.effects;
            e.views[i]
                .program
                .and_then(|p| e.program(p))
                .is_some_and(|p| {
                    matches!(
                        p.state,
                        ProgramState::Ready {
                            uses_time: true,
                            ..
                        }
                    )
                })
        };
        let frame = self
            .shell
            .views
            .get(self.spatial.effects.views[i].view as usize)
            .and_then(|v| self.outputs.get(v.output as usize))
            .map_or(16_666_667, |o| o.clock.period_ns);
        let v = &mut self.spatial.effects.views[i];
        if uses_time && v.cadence != Cadence::Frozen {
            let cadence_ns = v.hz(true).map_or(frame as f64, |hz| 1e9 / f64::from(hz));
            let (slices, took) = period;
            if slices > 2 && took as f64 > 2.0 * cadence_ns {
                v.skips += 1;
                v.good = 0;
            } else {
                v.skips = 0;
                if slices <= 1 {
                    v.good += 1;
                }
            }
            if v.skips >= 2 {
                v.skips = 0;
                if v.res_step + 1 < RES_STEPS.len() {
                    v.res_step += 1;
                } else if v.hz_step + 1 < HZ_STEPS.len() {
                    v.hz_step += 1;
                }
            } else if v.good >= RECOVER_IMAGES {
                v.good = 0;
                if v.hz_step > 0 {
                    v.hz_step -= 1;
                } else if v.res_step > 0 {
                    v.res_step -= 1;
                }
            }
            v.stats.res_pct.store(
                (RES_STEPS[v.res_step] * 100.0).round() as u32,
                Ordering::Relaxed,
            );
            v.stats.hz.store(
                v.hz(true).map_or(0, |hz| hz.round() as u32),
                Ordering::Relaxed,
            );
        } else {
            v.stats.hz.store(u32::MAX, Ordering::Relaxed);
        }
        if self.spatial.effects.views[i].material.is_none()
            && self.spatial.effects.views[i].readback.is_none()
        {
            self.place_effect(i);
        }
    }

    pub(crate) fn effects_material_frame(&mut self, k: usize, vi: u32) {
        if !self
            .spatial
            .effects
            .views
            .iter()
            .any(|v| v.material.is_some_and(|m| m.0 == k))
        {
            return;
        }
        let device = matches!(self.gfx, super::super::gfx::Gfx::Vulkan(_));
        let e = &mut self.spatial.effects;
        for i in 0..e.views.len() {
            let v = &mut e.views[i];
            if v.material.is_none_or(|m| m.0 != k) {
                continue;
            }
            v.shown = true;
            v.view = vi;
            let side =
                ((MATERIAL_SIDE as f32 * RES_STEPS[v.res_step]).round() as u32).max(SIDE_MIN);
            v.want = [side, side];
            let have = v.ring_wait.map(|w| w.1).or(v.ring.as_ref().map(|r| r.size));
            if device && v.program.is_some() && have != Some(v.want) {
                let want = v.want;
                e.ask_ring(i, want);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn want(view: usize, size: [u32; 2], side: u32, per_px: f64, est_px: f64) -> Want {
        Want {
            view,
            first: 0,
            tiles: tile_count(size, side),
            size,
            side,
            worst_per_px: per_px,
            est_per_px: est_px,
            tile_ns: 0.0,
            draw_ns: 0.0,
            min_px: 0.0,
        }
    }

    #[test]
    fn an_images_fixed_cost_counts_once_a_slice_and_a_tiles_each_time() {
        let w = Want {
            tile_ns: 3_000.0,
            draw_ns: 65_000.0,
            ..want(0, [64, 64], 16, 1.0, 1.0)
        };
        let p = pack(&[w], SLICE_WORST_NS, f64::MAX, false);
        assert_eq!(p.draws[0].1, 16);
        assert!(
            (p.worst - (65_000.0 + 16.0 * (3_000.0 + 256.0))).abs() < 1e-6,
            "{}",
            p.worst
        );
        let p = pack(&[w, Want { view: 1, ..w }], SLICE_WORST_NS, f64::MAX, false);
        assert!(
            (p.worst - 2.0 * (65_000.0 + 16.0 * 3_256.0)).abs() < 1e-6,
            "{}",
            p.worst
        );
        let p = pack(&[w], 70_000.0, f64::MAX, false);
        assert_eq!(p.draws[0].1, 1);
    }

    #[test]
    fn a_slice_never_exceeds_its_worst_case_and_takes_tiles_in_candidate_order() {
        let dear = want(0, [1024, 1024], 256, 30.0, 6.0);
        let cheap = want(1, [512, 512], 256, 0.5, 0.1);
        let p = pack(&[dear, cheap], SLICE_WORST_NS, f64::MAX, false);
        assert!(p.worst <= SLICE_WORST_NS, "{}", p.worst);
        assert_eq!(
            p.draws.len(),
            1,
            "the dear view's one tile fills the slice: {p:?}"
        );
        assert_eq!(p.draws[0].0, 0);
        assert_eq!(p.draws[0].1, 1);
        assert!(p.worst_full);
        let p = pack(
            &[cheap, want(2, [300, 200], 256, 0.5, 0.1)],
            SLICE_WORST_NS,
            f64::MAX,
            false,
        );
        assert_eq!(p.draws.iter().map(|d| d.0).collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!(p.draws[0].1, 4);
        assert!(p.worst <= SLICE_WORST_NS);
        let many = want(3, [4096, 4096], 64, 0.001, 0.001);
        assert_eq!(
            pack(&[many], SLICE_WORST_NS, f64::MAX, false).draws[0].1 as usize,
            MAX_TILES
        );
        let done = Want { first: 4, ..cheap };
        assert!(
            pack(&[done], SLICE_WORST_NS, f64::MAX, false)
                .draws
                .is_empty()
        );
    }

    #[test]
    fn the_room_before_a_frame_and_the_budget_limit_a_slice() {
        let w = want(0, [1024, 1024], 256, 10.0, 2.0);
        let p = pack(&[w], 0.7e6, f64::MAX, false);
        assert_eq!(p.draws[0].1, 1);
        assert!(p.worst <= 0.7e6);
        let p = pack(&[w], 0.1e6, f64::MAX, false);
        assert!(p.draws.is_empty() && p.worst_full);
        let p = pack(&[w], SLICE_WORST_NS, 0.2e6, false);
        assert_eq!(p.draws[0].1, 1);
        assert!(p.est_full);
        assert!(pack(&[w], SLICE_WORST_NS, 0.0, false).draws.is_empty());
        assert_eq!(pack(&[w], SLICE_WORST_NS, 0.0, true).draws[0].1, 1);
    }

    #[test]
    fn effects_take_a_quarter_of_each_period_at_most() {
        let period = 16_666_667u64;
        let mut b = Budget::default();
        let (mut t, mut spent) = (1_000_000_000u64, 0.0f64);
        for _ in 0..10_000 {
            b.refill(t, period);
            let (room, full) = b.room(period);
            if room >= 2.0e6 || full {
                b.tokens -= 2.0e6;
                spent += 2.0e6;
            }
            t += 1_000_000;
        }
        let share = spent / 10.0e9;
        assert!(
            share <= BUDGET_SHARE + 0.01 && share > BUDGET_SHARE - 0.03,
            "{share}"
        );
        let mut b = Budget { tokens: 0.0, at: t };
        let at = b.ready_at(1.0e6);
        b.refill(at, period);
        assert!(b.tokens >= 1.0e6 - 1.0);
    }

    #[test]
    fn an_image_size_follows_the_box_within_its_limits() {
        assert_eq!(
            image_size([100.0, 50.0], 1.0, 1.5, 1.0, SIDE_MAX_FLAT),
            [300, 150]
        );
        assert_eq!(
            image_size([100.0, 50.0], 1.0, 1.5, 0.5, SIDE_MAX_FLAT),
            [150, 75]
        );
        assert_eq!(
            image_size([1.0, 1.0], 1.0, 1.0, 1.0, SIDE_MAX_FLAT),
            [SIDE_MIN, SIDE_MIN]
        );
        let [w, h] = image_size([5000.0, 5000.0], 1.0, 1.0, 1.0, SIDE_MAX_FLAT);
        assert!(
            u64::from(w) * u64::from(h) <= IMAGE_PX_MAX as u64 + 4096 && w <= SIDE_MAX_FLAT,
            "{w} × {h}"
        );
        assert!(far_apart([100, 100], [130, 100]) && !far_apart([100, 100], [120, 100]));
    }
}
