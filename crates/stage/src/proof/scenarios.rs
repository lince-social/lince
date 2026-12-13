//! The proof's scenarios (design: `04d` §7 P1). Each returns one JSON result.
//!
//! | Scenario | What it shows |
//! | --- | --- |
//! | `idle` | a settled scene: wake-ups per second on each thread and frames produced (must be none) |
//! | `h1-synthetic` | 1,000 Summary items with labels and 2,000 edges, all moving under the fake 120 Hz pose source, a second idle output |
//! | `pan` | a camera sweep over the same scene, at rest |
//! | `typing` | a key that makes Content re-encode one label: input-to-frame latency |

use super::procfs::{self, TaskStat};
use super::ready::sleep;
pub use super::ready::{bring_up, settle, wait_pipelines, wait_shown};
use super::{HostChoice, Rig, RigConfig, RigReport, Rng, SceneSpec};
use crate::host::headless::HeadlessOutput;
use crate::measure::{FrameRec, InputClass, InputRec, MissReason, Summary, quantile};
use crate::stage::proto::StageCtl;
use crate::stage::{GlidePolicy, StageConfig, StageStatus};
use crate::time::{Ns, now_ns};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// Options of a scenario run.
#[derive(Clone, Debug)]
pub struct Options {
    pub host: HostChoice,
    /// Length of the measured window.
    pub seconds: f64,
    /// Write every frame, input and turn record here, as JSON.
    pub records: Option<PathBuf>,
    /// Write the busy output's final image here, as a binary PPM (headless host).
    pub dump: Option<PathBuf>,
    pub glide: GlidePolicy,
    pub items: u32,
    pub edges: u32,
    pub second_output: bool,
    pub validation: bool,
    /// Give Summary frames a drop shadow (not part of the design's H1).
    pub shadows: bool,
    /// Use the packed-summary fallback (`04d` §8 item 5).
    pub pack_summaries: bool,
    /// Refresh rate of the headless busy output. Far above the frame cost (say 1000) the
    /// clock composes frames back to back, which shows their cost with CPU and GPU at full
    /// clock; the default is the reference 60 Hz.
    pub headless_hz: Option<f64>,
    /// Text path forcing (measurements of the three paths).
    pub text_mode: crate::stage::TextMode,
    /// Lines of body text under each title (a text-dense scene).
    pub body_lines: u32,
    /// Titles and bodies drawn as Live text, scaled with the view (DR-50).
    pub live_text: bool,
    /// Zoom of the busy view; default the H1 overview (0.164).
    pub zoom: Option<f64>,
    /// Label size in logical px; default 11.
    pub label_px: Option<f32>,
    /// A synthetic program window beside the scene, rendering on its own device (C7): `Some(false)`
    /// at an ordinary GPU cost per frame, `Some(true)` slow on the GPU.
    pub producer: Option<bool>,
    /// h2: a still camera at this time of the fly path (seconds) instead of the flight.
    pub path_at: Option<f64>,
    /// h2: fly from this time of the path (seconds).
    pub path_start: f64,
    /// h2: the small scene of the World workstream's tests instead of the full one.
    pub small_scene: bool,
    /// h2: the full scene's splats and model triangles multiplied by this (the scaling runs of
    /// the Workspace plan's baseline, fixture B46); 1 by default.
    pub h2_scale: u32,
    /// h2: this many occurrences of Workspace stage 019's definition beside the scene, drawn from
    /// one World instance table (no Stage row and no object record each); 0 by default.
    pub population: usize,
    /// How many synthetic program windows (with `producer`).
    pub producers: usize,
    /// Drag the canvas with the pointer at this rate (Hz) during the window, instead of the
    /// Stage-driven sweep: the motions are traced for the latency split.
    pub pointer: Option<f64>,
    /// Every card shows a picture: (distinct pictures, side in px) (the many-images scenario).
    pub pictures: Option<(u32, u32)>,
    /// Draw the background grid's lines (false: a flat fill, to measure the grid's cost).
    pub grid: bool,
    /// Frames back to back (DR-29): a 1 kHz busy output whose clock composes as soon as the
    /// previous frame flipped. The frame rate is then the Stage's headroom.
    pub unpaced: bool,
    /// `program`: the programs' buffer size; `Some((0, 0))`: the output's size.
    pub program_size: Option<(u32, u32)>,
    /// `program`: the canvas beside the programs: `idle`, `pan` or `h1`.
    pub canvas: String,
    /// `program`: windows that show one still picture each, beside the programs (the Stage's
    /// cost per program frame must not grow with them).
    pub static_windows: usize,
    /// `program`: each program draws this long after its frame callback, as a program that needs
    /// that much time per frame would (how much of the refresh a program may use, DR-37).
    pub program_delay_ms: f64,
    /// `program`: each frame is a buffer commit and then a commit that only asks for the frame
    /// callback, as Firefox's video does inside lince-interface (two commits a frame; DR-55).
    pub program_callback_commit: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            host: HostChoice::Headless,
            seconds: 0.0,
            records: None,
            dump: None,
            glide: GlidePolicy::Glide,
            items: 1000,
            edges: 2000,
            second_output: true,
            validation: false,
            shadows: false,
            pack_summaries: false,
            headless_hz: None,
            text_mode: crate::stage::TextMode::Auto,
            body_lines: 0,
            live_text: false,
            zoom: None,
            label_px: None,
            producer: None,
            path_at: None,
            path_start: 0.0,
            small_scene: false,
            h2_scale: 1,
            population: 0,
            producers: 1,
            pointer: None,
            pictures: None,
            grid: true,
            unpaced: false,
            program_size: None,
            canvas: "idle".into(),
            static_windows: 0,
            program_delay_ms: 0.0,
            program_callback_commit: false,
        }
    }
}

fn rig_config(opts: &Options) -> RigConfig {
    let mut scene = SceneSpec {
        items: opts.items,
        edges: opts.edges,
        grid: opts.grid,
        ..Default::default()
    };
    scene.look.body_lines = opts.body_lines;
    scene.look.live_text = opts.live_text;
    if let Some(z) = opts.zoom {
        scene.zoom = z;
    }
    if let Some(px) = opts.label_px {
        scene.look.label_px = px;
        scene.look.line_px = (px * 1.2).ceil();
    }
    if opts.shadows {
        scene.look.shadow = Some((
            [0.0, 6.0, 10.0, 0.0],
            crate::scene::types::premul_rgba8(0, 0, 0, 110),
        ));
    }
    scene.look.pictures = opts.pictures;
    let headless_outputs = opts
        .headless_hz
        .or(opts.unpaced.then_some(1000.0))
        .filter(|hz| *hz > 0.0)
        .map(|hz| {
            let mut outputs = vec![HeadlessOutput {
                period_ns: (1e9 / hz) as u64,
                ..HeadlessOutput::reference_e()
            }];
            if opts.second_output {
                outputs.push(HeadlessOutput::reference_l());
            }
            outputs
        });
    RigConfig {
        host: opts.host.clone(),
        scene,
        stage: StageConfig {
            glide: opts.glide,
            pack_summaries: opts.pack_summaries,
            text_mode: opts.text_mode,
            unpaced: opts.unpaced,
            ..Default::default()
        },
        second_output: opts.second_output,
        validation: opts.validation,
        headless_outputs,
    }
}

/// The last bring-up's first look complete, ms (`bring_up_shown_ms` in the result).
fn bring_up_shown_ms() -> f64 {
    super::ready::BRING_UP_SHOWN_NS.load(Ordering::Relaxed) as f64 / 1e6
}

/// Waits until the pictures the drawn cards show have landed (the many-images scenario), then
/// for the outputs to settle. A card asks for its picture when it is first drawn, so the view may
/// ask for fewer than `n` (at zoom 0.42, 128 of 200): done when `n` have landed, or when the
/// count has not grown for 2 s with at least one landed. Returns how long the last one took after
/// bring-up, and how many landed.
fn pictures_landed(rig: &Rig, n: u32) -> Result<(f64, u64), String> {
    let t0 = std::time::Instant::now();
    let deadline = t0 + Duration::from_secs(60);
    let (mut count, mut at) = (0u64, t0);
    loop {
        let landed = rig.status.images_landed.load(Ordering::Relaxed);
        if landed != count {
            (count, at) = (landed, std::time::Instant::now());
        }
        if landed >= n as u64 || (landed > 0 && at.elapsed() >= Duration::from_secs(2)) {
            break;
        }
        if std::time::Instant::now() >= deadline {
            return Err(format!(
                "{landed} of {n} pictures landed ({} refused)",
                rig.status.images_failed.load(Ordering::Relaxed)
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let ms = at.duration_since(t0).as_secs_f64() * 1e3;
    settle(rig, rig.info.outputs.len())?;
    Ok((ms, count))
}

/// Counters of every thread at one instant.
struct Sample {
    t: Ns,
    rig: Vec<(String, u64, u64, Option<TaskStat>)>,
    all: Vec<TaskStat>,
    frames: Vec<u64>,
    submissions: u64,
    txns: u64,
    rasters: u64,
    res: Resources,
}

/// Memory and GPU counters at one instant (the workload suite's resource fields).
#[derive(Clone, Debug, Default)]
pub struct Resources {
    t: Ns,
    mem: procfs::MemStat,
    drm: Vec<procfs::DrmClient>,
    /// The GPU's RC6 residency (ms since boot) and its clock (MHz).
    gpu_idle: Option<(u64, u32)>,
    image_bytes: u64,
    /// The GPU layer's allocations by owner (render's DR-66).
    ledger: Vec<crate::gpu::ledger::OwnerUse>,
    /// The allocator's heap and resident memory by mapping (DR-66).
    heap: crate::gpu::ledger::HeapStat,
    groups: Vec<(&'static str, u64)>,
}

impl Resources {
    pub fn now(status: Option<&StageStatus>) -> Resources {
        Resources {
            t: now_ns(),
            mem: procfs::memory(),
            drm: procfs::drm_clients(),
            gpu_idle: procfs::gpu_idle_ms_and_mhz(),
            image_bytes: status.map_or(0, |s| s.image_bytes.load(Ordering::Relaxed)),
            ledger: crate::gpu::ledger::snapshot(),
            heap: crate::gpu::ledger::heap(),
            groups: procfs::resident_by_group(),
        }
    }
}

/// The memory audit's fields of one instant (render's DR-66): the GPU layer's allocations by
/// owner, what the kernel accounts to the Stage's device beyond them (the driver's own: its pools,
/// command batches, descriptor pools, shader binaries, a nested host's swapchain), resident memory
/// by mapping and the allocator's heap. `stage_drm` names the DRM clients of the Stage's device.
pub fn memory_audit_fields(r: &Resources, stage_drm: &[u64]) -> Value {
    let mib = |bytes: u64| round(bytes as f64 / (1024.0 * 1024.0), 2);
    let mut owners = serde_json::Map::new();
    for u in &r.ledger {
        owners.insert(u.owner.name().into(), json!({ "mib": mib(u.bytes), "peak_mib": mib(u.peak_bytes), "count": u.count, "allocations": u.allocations }));
    }
    let ours = crate::gpu::ledger::stage_device_bytes(&r.ledger);
    let device_kib: u64 = r
        .drm
        .iter()
        .filter(|c| stage_drm.contains(&c.id))
        .map(|c| c.total_kib)
        .sum();
    let groups: serde_json::Map<String, Value> = r
        .groups
        .iter()
        .map(|(g, kib)| ((*g).to_owned(), Value::from(round(*kib as f64 / 1024.0, 1))))
        .collect();
    json!({
        "gpu_by_owner": owners,
        "gpu_ledger_stage_device_mib": mib(ours),
        "gpu_driver_own_mib": mib((device_kib * 1024).saturating_sub(ours)),
        "staging_peak_mib": { "in_flight": mib(crate::gpu::ledger::STAGING_PEAK.load(Ordering::Relaxed)), "one_frame": mib(crate::gpu::ledger::STAGING_FRAME_PEAK.load(Ordering::Relaxed)) },
        "resident_by_mapping_mib": groups,
        "heap_mib": { "in_use": round(r.heap.in_use_kib as f64 / 1024.0, 1), "free_in_arenas": round(r.heap.free_kib as f64 / 1024.0, 1), "large_blocks": round(r.heap.mapped_blocks_kib as f64 / 1024.0, 1) },
    })
}

fn sample(rig: &Rig) -> Sample {
    let outputs = rig.info.outputs.len();
    Sample {
        t: now_ns(),
        rig: rig
            .threads
            .iter()
            .map(|t| {
                (
                    t.name.clone(),
                    t.stats.wakes.load(Ordering::Relaxed),
                    t.stats.work.load(Ordering::Relaxed),
                    procfs::task(t.stats.tid.load(Ordering::Relaxed)),
                )
            })
            .collect(),
        all: procfs::tasks(),
        frames: (0..outputs)
            .map(|o| rig.status.frames[o].load(Ordering::Relaxed))
            .collect(),
        submissions: rig.status.submissions.load(Ordering::Relaxed),
        txns: rig.status.txns.load(Ordering::Relaxed),
        rasters: rig.status.raster_requests.load(Ordering::Relaxed),
        res: Resources::now(Some(&rig.status)),
    }
}

/// The suite's resource fields between two instants: resident and GPU memory, the GPU's busy
/// share (this Stage's device, every device of the process, the whole GPU), and why energy is
/// not reported. `stage_drm` names the DRM clients of the Stage's own device.
pub fn resource_fields(a: &Resources, b: &Resources, stage_drm: &[u64]) -> Value {
    let secs = (b.t.saturating_sub(a.t)) as f64 * 1e-9;
    let mib = |kib: u64| round(kib as f64 / 1024.0, 1);
    let sum = |r: &Resources, mine: bool, f: &dyn Fn(&procfs::DrmClient) -> u64| -> u64 {
        r.drm
            .iter()
            .filter(|c| !mine || stage_drm.contains(&c.id))
            .map(f)
            .sum()
    };
    let busy = |mine: bool| -> f64 {
        if secs <= 0.0 {
            return 0.0;
        }
        let mut ns = 0u64;
        for c in b.drm.iter().filter(|c| !mine || stage_drm.contains(&c.id)) {
            let before = a
                .drm
                .iter()
                .find(|x| x.id == c.id)
                .map_or(0, |x| x.render_ns);
            ns += c.render_ns.saturating_sub(before);
        }
        round(ns as f64 * 1e-9 / secs, 4)
    };
    let gpu_busy_rc6 = match (a.gpu_idle, b.gpu_idle) {
        (Some((i0, _)), Some((i1, _))) if secs > 0.0 => Value::from(round(
            (1.0 - (i1.saturating_sub(i0)) as f64 * 1e-3 / secs).clamp(0.0, 1.0),
            4,
        )),
        _ => Value::Null,
    };
    json!({
        "memory": {
            "resident_mib": { "start": mib(a.mem.rss_kib), "end": mib(b.mem.rss_kib), "peak_of_the_process": mib(b.mem.peak_kib) },
            "resident_parts_end_mib": { "anonymous": mib(b.mem.anon_kib), "file": mib(b.mem.file_kib), "shared": mib(b.mem.shmem_kib) },
            "gpu_stage_device_mib": {
                "total_start": mib(sum(a, true, &|c| c.total_kib)),
                "total_end": mib(sum(b, true, &|c| c.total_kib)),
                "resident_end": mib(sum(b, true, &|c| c.resident_kib)),
            },
            "gpu_all_devices_of_the_process_mib": { "total_end": mib(sum(b, false, &|c| c.total_kib)), "resident_end": mib(sum(b, false, &|c| c.resident_kib)) },
            "pictures_mib_end": round(b.image_bytes as f64 / (1024.0 * 1024.0), 1),
            "audit_end": memory_audit_fields(b, stage_drm),
            "notes": "GPU memory is the kernel's per-client accounting (DRM fdinfo); on i915 the GPU's buffers are mapped without counting in resident memory, which is the process's own pages. audit_end splits both by owner (render's DR-66).",
        },
        "gpu_busy": {
            "stage_device_render_engine_share": busy(true),
            "process_render_engine_share": busy(false),
            "whole_gpu_busy_share_from_rc6": gpu_busy_rc6,
            "gpu_mhz_at_end": b.gpu_idle.map_or(0, |g| g.1),
        },
        "energy": { "available": false, "reason": "the RAPL energy counters (/sys/class/powercap/intel-rapl*/energy_uj) are readable by root only on this machine" },
    })
}

/// The input-to-frame latency of every traced input latched in `[t0, t1)`, per class, split by
/// stage (Stage · shell's trace, `input::latency`, DS-23).
fn latency_fields(traced: &crate::input::latency::Traced, t0: Ns, t1: Ns) -> Value {
    let mut by_class = serde_json::Map::new();
    for class in [
        InputClass::Motion,
        InputClass::Button,
        InputClass::Wheel,
        InputClass::Key,
        InputClass::Command,
    ] {
        let mine: Vec<&crate::input::latency::LatencySplit> = traced
            .iter()
            .filter(|(t, s)| t.class == class && t.t_dev >= t0 && t.t_dev < t1 && s.is_some())
            .filter_map(|(_, s)| s.as_ref())
            .collect();
        let traced_n = traced
            .iter()
            .filter(|(t, _)| t.class == class && t.t_dev >= t0 && t.t_dev < t1)
            .count();
        if traced_n == 0 {
            continue;
        }
        let part = |f: &dyn Fn(&crate::input::latency::LatencySplit) -> u64| {
            ms_summary(mine.iter().map(|s| f(s)).collect())
        };
        by_class.insert(
            format!("{class:?}").to_lowercase(),
            json!({
                "traced": traced_n,
                "shown": mine.len(),
                "total_ms": part(&|s| s.total),
                "device_to_stage_ms": part(&|s| s.device_to_stage),
                "content_round_trip_ms": part(&|s| s.content_round_trip),
                "wait_for_latch_ms": part(&|s| s.wait_for_latch),
                "compose_ms": part(&|s| s.compose),
                "submit_to_flip_ms": part(&|s| s.submit_to_flip),
            }),
        );
    }
    Value::Object(by_class)
}

/// Asks the Stage for its input traces (empty if it does not answer).
fn traces(rig: &mut Rig) -> crate::input::latency::Traced {
    let (tx, rx) = std::sync::mpsc::channel();
    rig.send(StageCtl::Latency { reply: tx });
    rx.recv_timeout(Duration::from_secs(5)).unwrap_or_default()
}

pub(crate) fn round(v: f64, digits: i32) -> f64 {
    let k = 10f64.powi(digits);
    (v * k).round() / k
}

/// Per-thread activity between two samples.
fn thread_deltas(a: &Sample, b: &Sample) -> (Value, Value) {
    let secs = (b.t - a.t) as f64 * 1e-9;
    let mut rig = serde_json::Map::new();
    let mut rig_tids = Vec::new();
    for (ta, tb) in a.rig.iter().zip(&b.rig) {
        let (ka, kb) = (
            ta.3.clone().unwrap_or_default(),
            tb.3.clone().unwrap_or_default(),
        );
        rig_tids.push(kb.tid);
        rig.insert(
            ta.0.clone(),
            json!({
                "wakeups": tb.1 - ta.1,
                "wakeups_per_s": round((tb.1 - ta.1) as f64 / secs, 3),
                "kernel_voluntary_switches": kb.voluntary_switches.saturating_sub(ka.voluntary_switches),
                "kernel_involuntary_switches": kb.involuntary_switches.saturating_sub(ka.involuntary_switches),
                "cpu_ms": round(kb.run_ns.saturating_sub(ka.run_ns) as f64 / 1e6, 3),
                "cpu_percent_of_a_core": round(kb.run_ns.saturating_sub(ka.run_ns) as f64 / (secs * 1e9) * 100.0, 3),
            }),
        );
    }
    let mut others = Vec::new();
    for tb in &b.all {
        if rig_tids.contains(&tb.tid) {
            continue;
        }
        let ta = a
            .all
            .iter()
            .find(|t| t.tid == tb.tid)
            .cloned()
            .unwrap_or_default();
        others.push(json!({
            "name": tb.name,
            "kernel_voluntary_switches": tb.voluntary_switches.saturating_sub(ta.voluntary_switches),
            "cpu_ms": round(tb.run_ns.saturating_sub(ta.run_ns) as f64 / 1e6, 3),
        }));
    }
    (Value::Object(rig), Value::Array(others))
}

fn ms_summary(samples: Vec<u64>) -> Value {
    serde_json::to_value(Summary::of(samples)).unwrap_or(Value::Null)
}

/// Whole periods between a frame's target vblank and the moment it reached the screen.
fn periods_after(r: &FrameRec, period: u64) -> u64 {
    (r.t_presented.saturating_sub(r.target_vblank) + period / 2) / period
}

/// D-34 measures opportunities by target vblank. A latch can precede the
/// window while its target is inside, or vice versa. Repeated attempts at one
/// target can earn only one credit. Count the observed targets and infer gaps
/// from their entire span, so nested clock jitter is not rounded at every flip.
/// Returns (distinct targets, due, on time) for one continuously moving output.
/// The whole interval must demand frames, including both ends.
pub fn deadline_counts(frames: &[FrameRec], t0: Ns, t1: Ns, period: Ns) -> (u64, u64, u64) {
    if period == 0 || t1 <= t0 {
        return (0, 0, 0);
    }
    let mut targets = std::collections::BTreeMap::<Ns, bool>::new();
    for r in frames
        .iter()
        .filter(|r| (t0..t1).contains(&r.target_vblank))
    {
        *targets.entry(r.target_vblank).or_default() |= r.t_presented != 0 && !r.late;
    }
    let periods = |ns: Ns| ns / period + u64::from(ns % period >= period.div_ceil(2));
    let (Some((&first, _)), Some((&last, _))) =
        (targets.first_key_value(), targets.last_key_value())
    else {
        // No observed phase. Keep the nominal duration estimate.
        return (0, periods(t1 - t0), 0);
    };
    let targeted = targets.len() as u64;
    // Both endpoints count. Preserve every distinct observed opportunity
    // even when the host runs a little faster than the nominal period.
    let span = (1 + periods(last - first)).max(targeted);
    // Only complete missing periods fit before the first or after the last
    // target. The right boundary itself belongs to the next window.
    let due = (first - t0) / period + span + (t1 - 1 - last) / period;
    let on_time = targets.values().filter(|&&met| met).count() as u64;
    (targeted, due, on_time)
}

/// Composition, cost and presentation diagnostics use frames latched in
/// `[t0, t1)`. The on-time share uses targets in that same half-open window.
pub(crate) fn frame_stats(frames: &[FrameRec], t0: Ns, t1: Ns, period: u64) -> Value {
    let f: Vec<&FrameRec> = frames
        .iter()
        .filter(|r| r.t_latch >= t0 && r.t_latch < t1)
        .collect();
    let (targeted, due, on_time) = deadline_counts(frames, t0, t1, period);
    let presented = f.iter().filter(|r| r.t_presented != 0).count() as u64;
    let late: Vec<&&FrameRec> = f.iter().filter(|r| r.late).collect();
    let mut run = 0u32;
    let mut max_run = 0u32;
    for r in &f {
        run = if r.late { run + 1 } else { 0 };
        max_run = max_run.max(run);
    }
    let why = |w: MissReason| late.iter().filter(|r| r.why == w).count();
    let (mut frameless, mut miss_run, mut max_miss_run) = (0u64, 0u64, 0u64);
    for w in f.windows(2) {
        let (p, r) = (w[0], w[1]);
        let gap = (r.target_vblank.saturating_sub(p.target_vblank) + period / 2) / period;
        if gap <= 4 {
            let shown_late = if p.t_presented != 0 {
                periods_after(p, period)
            } else {
                0
            };
            let n = gap.saturating_sub(1).saturating_sub(shown_late);
            frameless += n;
            miss_run += n;
            max_miss_run = max_miss_run.max(miss_run);
        } else {
            miss_run = 0;
        }
        miss_run = if r.late { miss_run + 1 } else { 0 };
        max_miss_run = max_miss_run.max(miss_run);
    }
    if f.first().is_some_and(|r| r.late) {
        max_miss_run = max_miss_run.max(1);
    }
    let mut shown: Vec<Ns> = f
        .iter()
        .filter(|r| r.t_presented != 0)
        .map(|r| r.t_presented)
        .collect();
    shown.sort_unstable();
    let max_gap = shown.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(0);
    let intervals: Vec<u64> = shown.windows(2).map(|w| w[1] - w[0]).collect();
    let window_s = (t1 - t0) as f64 * 1e-9;
    let full = f.iter().filter(|r| r.class == 1).count();
    // A median just above the Workspace limit can round to 1.0000 ms.
    // Retain the exact nearest rank for comparisons, with no value for missing data.
    let mut cpu_ns: Vec<_> = f.iter().map(|r| u64::from(r.cpu_ns)).collect();
    let cpu_p50_ns =
        (!cpu_ns.is_empty() && !cpu_ns.contains(&0)).then(|| quantile(&mut cpu_ns, 0.5));
    let mean = |g: &dyn Fn(&FrameRec) -> u64| {
        if f.is_empty() {
            0.0
        } else {
            f.iter().map(|r| g(r)).sum::<u64>() as f64 / f.len() as f64
        }
    };
    json!({
        "frames_composed": f.len(),
        "target_window_ns": [t0, t1],
        "period_ns": period,
        "distinct_targets_in_window": targeted,
        "frames_due": due,
        "frames_shown": presented,
        "frames_on_time": on_time,
        "share_on_time_of_due": if due > 0 { round(on_time as f64 / due as f64, 5) } else { 0.0 },
        "late": late.len(),
        "late_by_reason": { "cpu": why(MissReason::CpuLate), "gpu": why(MissReason::GpuLate), "host_or_kernel": why(MissReason::KernelLate) },
        "longest_run_of_late_frames": max_run,
        "frameless_vblanks": frameless,
        "longest_run_of_misses": max_miss_run,
        "largest_gap_between_shown_frames_ms": round(max_gap as f64 / 1e6, 3),
        "frame_interval_ms": ms_summary(intervals),
        "frames_shown_per_second": if window_s > 0.0 { round(presented as f64 / window_s, 2) } else { 0.0 },
        "full_frames": full,
        "partial_frames": f.len() - full,
        "stage_compose_wall_ms": ms_summary(f.iter().map(|r| r.t_committed - r.t_latch).collect()),
        "stage_compose_cpu_ms": ms_summary(cpu_ns),
        "stage_compose_cpu_p50_ns": cpu_p50_ns,
        "stage_compose_parts_mean_ms": {
            "build": round(mean(&|r| r.t_built - r.t_latch) / 1e6, 4),
            "stage_and_record": round(mean(&|r| r.t_recorded - r.t_built) / 1e6, 4),
            "submit": round(mean(&|r| r.t_submitted - r.t_recorded) / 1e6, 4),
            "host_present": round(mean(&|r| r.t_committed - r.t_submitted) / 1e6, 4),
        },
        "gpu_ms": ms_summary(f.iter().filter(|r| r.gpu_total_ns != 0).map(|r| r.gpu_total_ns as u64).collect()),
        "fragments_per_frame_mean": round(mean(&|r| r.fragments), 0),
        "submit_to_complete_ms": ms_summary(f.iter().filter(|r| r.t_gpu_done != 0).map(|r| r.t_gpu_done.saturating_sub(r.t_submitted)).collect()),
        "gpu_parts_mean_ms": {
            "table_copies_and_uploads": round(mean(&|r| r.gpu_ns[0] as u64) / 1e6, 4),
            "output_pass": round(mean(&|r| r.gpu_ns[1] as u64) / 1e6, 4),
        },
        "bytes_written_per_frame": {
            "mean": round(mean(&|r| r.n.upload_bytes as u64), 0),
            "max": f.iter().map(|r| r.n.upload_bytes).max().unwrap_or(0),
        },
        "per_frame_mean": {
            "commands": round(mean(&|r| r.n.commands as u64), 1),
            "prims_drawn": round(mean(&|r| r.n.prims_drawn as u64), 1),
            "table_slots_written": round(mean(&|r| r.n.nodes_written as u64), 1),
            "table_copy_regions": round(mean(&|r| r.n.table_regions as u64), 2),
            "poses_sampled": round(mean(&|r| r.n.poses_sampled as u64), 1),
            "view_updates": round(mean(&|r| r.n.view_updates as u64), 3),
            "list_rebuilds": round(mean(&|r| r.n.list_rebuilds as u64), 4),
            "txns_applied": round(mean(&|r| r.n.txns_applied as u64), 4),
            "damage_px": round(mean(&|r| r.n.damage_px as u64), 0),
        },
        "lead_latch_to_target_ms": ms_summary(f.iter().map(|r| r.target_vblank.saturating_sub(r.t_latch)).collect()),
        "shown_after_target_ms": ms_summary(f.iter().filter(|r| r.t_presented != 0).map(|r| r.t_presented.saturating_sub(r.target_vblank)).collect()),
        "shown_after_target_in_periods": {
            "0": f.iter().filter(|r| r.t_presented != 0 && periods_after(r, period) == 0).count(),
            "1": f.iter().filter(|r| r.t_presented != 0 && periods_after(r, period) == 1).count(),
            "2_or_more": f.iter().filter(|r| r.t_presented != 0 && periods_after(r, period) >= 2).count(),
        },
        "gpu_done_before_target_ms": ms_summary(f.iter().filter(|r| r.t_gpu_done != 0 && r.t_gpu_done <= r.target_vblank).map(|r| r.target_vblank - r.t_gpu_done).collect()),
        "flat_governor_tier_max": f.iter().map(|r| r.tier).max().unwrap_or(0),
        "gpu_clock": clock_stats(&f),
    })
}

/// The GPU's clock of the frames (DR-53; `null` when it was not recorded), on-time frames against
/// late ones: the clock requested just before submission (what a GPU waking from idle starts the
/// frame at), the actual clock at the fence where the GPU was still awake, how many frames met a
/// power or thermal limit, the requested clocks of all frames, and each late frame (the first 40).
fn clock_stats(f: &[&FrameRec]) -> Value {
    let rec: Vec<&FrameRec> = f.iter().copied().filter(|r| r.gpu_req_mhz != 0).collect();
    if rec.is_empty() {
        return Value::Null;
    }
    let part = |late: bool| {
        let rs: Vec<&FrameRec> = rec.iter().copied().filter(|r| r.late == late).collect();
        let mut req: Vec<u64> = rs.iter().map(|r| r.gpu_req_mhz as u64).collect();
        let mut act: Vec<u64> = rs
            .iter()
            .filter(|r| r.gpu_act_mhz != 0)
            .map(|r| r.gpu_act_mhz as u64)
            .collect();
        let (req_min, req_max) = (
            req.iter().min().copied().unwrap_or(0),
            req.iter().max().copied().unwrap_or(0),
        );
        let (act_min, act_max) = (
            act.iter().min().copied().unwrap_or(0),
            act.iter().max().copied().unwrap_or(0),
        );
        json!({
            "frames": rs.len(),
            "requested_mhz": { "p50": quantile(&mut req, 0.5), "min": req_min, "max": req_max },
            "awake_at_fence": act.len(),
            "actual_mhz_awake": { "p50": quantile(&mut act, 0.5), "min": act_min, "max": act_max },
            "throttled": rs.iter().filter(|r| r.gpu_throttled).count(),
        })
    };
    let mut hist: std::collections::BTreeMap<u16, u32> = std::collections::BTreeMap::new();
    for r in &rec {
        *hist.entry(r.gpu_req_mhz).or_default() += 1;
    }
    let late: Vec<Value> = rec
        .iter()
        .filter(|r| r.late)
        .take(40)
        .map(|r| {
            json!({
                "serial": r.serial,
                "gpu_ms": round(r.gpu_total_ns as f64 / 1e6, 3),
                "submit_to_complete_ms": round(r.t_gpu_done.saturating_sub(r.t_submitted) as f64 / 1e6, 3),
                "lead_ms": round(r.target_vblank.saturating_sub(r.t_latch) as f64 / 1e6, 3),
                "requested_mhz": r.gpu_req_mhz,
                "actual_mhz": r.gpu_act_mhz,
                "throttled": r.gpu_throttled,
            })
        })
        .collect();
    json!({
        "on_time": part(false),
        "late": part(true),
        "requested_mhz_histogram": hist.iter().map(|(k, v)| (k.to_string(), json!(v))).collect::<serde_json::Map<String, Value>>(),
        "late_frames": late,
    })
}

fn describe(rig: &Rig, scenario: &str) -> serde_json::Map<String, Value> {
    let mut m = serde_json::Map::new();
    m.insert("scenario".into(), json!(scenario));
    m.insert("host".into(), json!(rig.info.host_name));
    if !rig.info.host_info.is_null() {
        m.insert("host_info".into(), rig.info.host_info.clone());
    }
    m.insert(
        "device".into(),
        json!({ "name": rig.info.device.name, "api": rig.info.device.api_version, "driver_version": rig.info.device.driver_version, "driver_loading": rig.info.device.driver_loading, "driver_env": crate::gpu::driver_env::in_effect(), "timestamp_period_ns": rig.info.device.timestamp_period_ns, "queue_priority": rig.info.device.queue_priority }),
    );
    m.insert(
        "outputs".into(),
        Value::Array(
            rig.info
                .outputs
                .iter()
                .map(|o| json!({ "name": o.name, "width": o.width, "height": o.height, "period_ms": round(o.period_ns as f64 / 1e6, 4), "present_latency_ms": round(o.present_latency_ns as f64 / 1e6, 3) }))
                .collect(),
        ),
    );
    m.insert("scene".into(), json!({ "items": rig.info.items, "edges": rig.info.edges, "items_on_idle_output": rig.info.idle_items, "zoom": rig.info.zoom }));
    m
}

/// Asks the Stage for the busy output's image and writes it as a binary PPM.
fn dump_image(rig: &mut Rig, path: &PathBuf) -> Result<(), String> {
    let before = rig.status.snapshot_count.load(Ordering::Relaxed);
    rig.send(StageCtl::Snapshot { output: 0 });
    if !rig.wait_until(Duration::from_secs(10), |s| {
        s.snapshot_count.load(Ordering::Relaxed) > before
    }) {
        return Err("no snapshot".into());
    }
    let snap = rig
        .status
        .snapshots
        .lock()
        .map_err(|_| "snapshot lock".to_string())?
        .pop();
    let Some(crate::stage::SnapshotImage {
        width: w,
        height: h,
        bgra,
        ..
    }) = snap
    else {
        return Err("this host cannot read its image back".into());
    };
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    out.reserve(bgra.len() / 4 * 3);
    for px in bgra.as_chunks::<4>().0 {
        out.extend_from_slice(&[px[2], px[1], px[0]]);
    }
    std::fs::write(path, out).map_err(|e| e.to_string())
}

fn write_records(path: &PathBuf, report: &RigReport) -> Result<(), String> {
    let v = json!({
        "frames": report.stage.frames,
        "inputs": report.stage.inputs,
        "turns": report.content.turns,
    });
    std::fs::write(path, serde_json::to_vec(&v).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}

fn finish(mut rig: Rig, opts: &Options) -> Result<RigReport, String> {
    if let Some(path) = &opts.dump {
        dump_image(&mut rig, path)?;
    }
    let report = rig.finish()?;
    if let Some(path) = &opts.records {
        write_records(path, &report)?;
    }
    Ok(report)
}

fn tail(report: &RigReport) -> Value {
    json!({
        "stage_counters": report.stage.counters,
        "text": {
            "raster_requests": report.stage.text.requests,
            "glyphs_requested": report.stage.text.glyphs_requested,
            "images_uploaded": report.stage.text.images_uploaded,
            "atlas_bytes_uploaded": report.stage.text.bytes_uploaded,
            "raster_worker_ms": round(report.stage.text.worker_ns as f64 / 1e6, 3),
        },
        "content": {
            "turns": report.content.turn_total,
            "summaries_built": report.content.summaries_built,
            "prims_encoded": report.content.prims_encoded,
            "arena_bytes_written": report.content.bytes_written,
            "glyph_slots": report.content.glyph_slots,
        },
        "dynamics": report.dynamics,
        "frames_ever_composed": report.stage.frame_totals,
        "prep_late_step_ms": round(crate::gpu::cache::STARTUP.late_ns.load(Ordering::Relaxed) as f64 / 1e6, 1),
        "host": report.stage.host,
    })
}

/// `idle`: a settled scene. Every thread must stay blocked and no frame may be produced.
pub fn idle(opts: &Options) -> Result<Value, String> {
    let seconds = if opts.seconds > 0.0 {
        opts.seconds
    } else {
        10.0
    };
    let mut rig = Rig::start(rig_config(opts))?;
    let bring_up_ms = bring_up(&rig)?;
    wait_pipelines(&rig);
    wait_shown(&mut rig)?;
    let a = sample(&rig);
    sleep(seconds);
    let b = sample(&rig);
    let (threads, others) = thread_deltas(&a, &b);
    let frames: Vec<u64> = b.frames.iter().zip(&a.frames).map(|(x, y)| x - y).collect();
    let wakeups: u64 = b.rig.iter().zip(&a.rig).map(|(x, y)| x.1 - y.1).sum();
    let resources = resource_fields(&a.res, &b.res, &rig.stage_drm);
    let mut m = describe(&rig, "idle");
    let report = finish(rig, opts)?;
    m.insert(
        "result".into(),
        json!({
            "window_s": round((b.t - a.t) as f64 * 1e-9, 3),
            "frames_produced_per_output": frames,
            "gpu_submissions": b.submissions - a.submissions,
            "transactions": b.txns - a.txns,
            "threads": threads,
            "other_threads_of_the_process": others,
            "resources": resources,
            "bring_up_ms": round(bring_up_ms, 1), "bring_up_shown_ms": round(bring_up_shown_ms(), 1),
        }),
    );
    m.insert("criteria".into(), json!({ "idle_zero_wakeups": { "pass": wakeups == 0, "measured_wakeups": wakeups }, "idle_no_frames": { "pass": frames.iter().all(|&f| f == 0) && b.submissions == a.submissions } }));
    m.insert("totals".into(), tail(&report));
    Ok(Value::Object(m))
}

/// The synthetic scene uses a single immutable edge stream on the busy
/// output. A failed arena allocation can leave it out of an otherwise valid
/// frame. Check the list itself before accepting a timing sample.
fn check_edges(frames: &[FrameRec], t0: Ns, t1: Ns, expected: u32) -> Result<(), String> {
    // Stage counts the complete list before damage filtering, even for a
    // partial redraw. Cursor-only and direct scan-out frames have no pass.
    let mut saw_draw = false;
    for r in frames.iter().filter(|r| (t0..t1).contains(&r.t_latch)) {
        if r.n.passes == 0 && r.class != 1 {
            continue;
        }
        saw_draw = true;
        if r.n.list_edges != expected {
            return Err(format!(
                "incomplete scene at frame {}: expected {expected} edges, draw list contains {}",
                r.serial, r.n.list_edges
            ));
        }
    }
    if !saw_draw && expected != 0 {
        return Err(format!(
            "incomplete scene: no draw in the measured window to verify {expected} edges"
        ));
    }
    Ok(())
}

/// The moving scene of H1, measured over a window. `start` begins the motion (and may hand back
/// a pointer drag to drive); `stop` ends it.
fn run_window(
    scenario: &str,
    opts: &Options,
    default_seconds: f64,
    start: impl FnOnce(&mut Rig) -> Option<PointerPan>,
    stop: impl FnOnce(&mut Rig),
    notes: Value,
) -> Result<Value, String> {
    let seconds = if opts.seconds > 0.0 {
        opts.seconds
    } else {
        default_seconds
    };
    let mut rig = Rig::start(rig_config(opts))?;
    let bring_up_ms = bring_up(&rig)?;
    wait_pipelines(&rig);
    let pictures_ms = match opts.pictures {
        Some((n, _)) => Some(pictures_landed(&rig, n)?),
        None => None,
    };
    let picture_costs = {
        let st = &rig.status;
        let (prepared, landed) = (
            st.images_prepared.load(Ordering::Relaxed),
            st.images_landed.load(Ordering::Relaxed),
        );
        json!({
            "host_written": rig.info.device.host_image_copy && std::env::var("LINCE_STAGE_HOST_COPY").map_or(true, |v| v != "off" && v != "0"),
            "worker_cpu_ms_per_picture": round(st.images_worker_cpu_ns.load(Ordering::Relaxed) as f64 / prepared.max(1) as f64 / 1e6, 4),
            "landing_ms_mean": round(st.images_landing_ns_total.load(Ordering::Relaxed) as f64 / landed.max(1) as f64 / 1e6, 2),
            "landing_ms_max": round(st.images_landing_ns_max.load(Ordering::Relaxed) as f64 / 1e6, 2),
        })
    };
    wait_shown(&mut rig)?;
    let period = rig.info.outputs[0].period_ns;
    let outputs = rig.info.outputs.len();
    let pointer = start(&mut rig);
    let mut d = Drivers {
        producers: Vec::new(),
        pointer,
    };
    if let Some(slow) = opts.producer {
        for k in 0..opts.producers.max(1) {
            d.producers
                .push(Producer::start(&mut rig, slow, k, opts.producers.max(1))?);
        }
    }
    drive(&mut rig, &mut d, 2.0);
    let a = sample(&rig);
    let p0: (u64, u64) = d
        .producers
        .iter()
        .fold((0, 0), |s, p| (s.0 + p.committed, s.1 + p.skipped));
    drive(&mut rig, &mut d, seconds);
    let b = sample(&rig);
    let p1: (u64, u64) = d
        .producers
        .iter()
        .fold((0, 0), |s, p| (s.0 + p.committed, s.1 + p.skipped));
    if let Some(p) = d.pointer.take() {
        p.release(&mut rig);
    }
    stop(&mut rig);
    let producers = d.producers.len();
    drop(d);
    let settled = settle(&rig, outputs).is_ok();
    let (threads, others) = thread_deltas(&a, &b);
    let idle_frames: Vec<u64> = (1..outputs).map(|o| b.frames[o] - a.frames[o]).collect();
    let traced = traces(&mut rig);
    let resources = resource_fields(&a.res, &b.res, &rig.stage_drm);
    let mut m = describe(&rig, scenario);
    let glide = opts.glide;
    let packed = opts.pack_summaries;
    let edges = rig.info.edges;
    let report = finish(rig, opts)?;
    if matches!(scenario, "h1-synthetic" | "pan") && opts.producer.is_none() {
        check_edges(&report.stage.frames[0], a.t, b.t, edges)?;
    }
    let stats = frame_stats(&report.stage.frames[0], a.t, b.t, period);
    let share = stats["share_on_time_of_due"].as_f64().unwrap_or(0.0);
    let cpu_p95 = stats["stage_compose_wall_ms"]["p95_ms"]
        .as_f64()
        .unwrap_or(0.0);
    let cpu_mean = stats["stage_compose_wall_ms"]["mean_ms"]
        .as_f64()
        .unwrap_or(0.0);
    let gpu_p95 = stats["gpu_ms"]["p95_ms"].as_f64().unwrap_or(0.0);
    let gpu_mean = stats["gpu_ms"]["mean_ms"].as_f64().unwrap_or(0.0);
    let frames = stats["frames_composed"].as_u64().unwrap_or(0).max(1);
    let stage_cpu_ms = threads["stage"]["cpu_ms"].as_f64().unwrap_or(0.0);
    m.insert(
        "result".into(),
        json!({
            "window_s": round((b.t - a.t) as f64 * 1e-9, 3),
            "busy_output": stats,
            "stage_thread_cpu_ms_per_frame_all_work": round(stage_cpu_ms / frames as f64, 4),
            "idle_output_frames": idle_frames,
            "content_transactions_in_window": b.txns - a.txns,
            "threads": threads,
            "other_threads_of_the_process": others,
            "resources": resources,
            "input_latency": latency_fields(&traced, a.t, b.t),
            "settled_afterwards": settled,
            "glide_policy": format!("{glide:?}"),
            "summaries_packed": packed,
            "text_mode": format!("{:?}", opts.text_mode),
            "body_lines": opts.body_lines,
            "live_text": opts.live_text,
            "pictures": opts.pictures.map(|(n, side)| json!({ "distinct": n, "side_px": side, "landed": pictures_ms.map(|v| v.1), "last_landed_after_bring_up_ms": pictures_ms.map(|v| round(v.0, 1)), "costs": picture_costs })),
            "bring_up_ms": round(bring_up_ms, 1), "bring_up_shown_ms": round(bring_up_shown_ms(), 1),
            "producer": match opts.producer {
                Some(slow) => json!({ "windows": producers, "slow": slow, "frames_committed": p1.0 - p0.0, "frames_skipped_no_free_buffer": p1.1 - p0.1, "size": [PRODUCER_W, PRODUCER_H], "extra_clears": if slow { PRODUCER_SLOW_CLEARS } else { 0 } }),
                None => Value::Null,
            },
            "notes": notes,
        }),
    );
    m.insert(
        "criteria".into(),
        json!({
            "frames_on_time_at_least_97_percent": { "pass": share >= 0.97, "measured": share },
            "stage_at_most_0_6_ms_per_frame": { "pass": cpu_p95 <= 0.6, "measured_mean_ms": cpu_mean, "measured_p95_ms": cpu_p95 },
            "gpu_at_most_4_ms": { "pass": gpu_p95 <= 4.0, "measured_mean_ms": gpu_mean, "measured_p95_ms": gpu_p95 },
            "idle_output_receives_no_frame": { "pass": idle_frames.iter().all(|&f| f == 0), "measured": idle_frames },
        }),
    );
    m.insert("totals".into(), tail(&report));
    Ok(Value::Object(m))
}

/// Size of the synthetic program's buffers, px.
const PRODUCER_W: u32 = 480;
const PRODUCER_H: u32 = 270;
/// Further full clears per frame of the slow program: about 15 ms of GPU work at this size.
const PRODUCER_SLOW_CLEARS: u32 = 1500;

/// A synthetic program beside the scene: its own Vulkan device, three dmabufs, a frame every
/// 60 Hz period when a buffer is free, committed with its sync file (`05c` §2).
struct Producer {
    p: crate::gpu::producer::SyntheticProducer,
    free: std::collections::VecDeque<usize>,
    slow: bool,
    /// Its surface, and the first of its three buffer ids.
    surface: u64,
    first_buffer: u64,
    next: std::time::Instant,
    frame: u64,
    committed: u64,
    skipped: u64,
}

impl Producer {
    /// Program window `k` of `of`: windows sit in a row across the middle of the busy view, each
    /// showing its buffer 1:1.
    fn start(rig: &mut Rig, slow: bool, k: usize, of: usize) -> Result<Producer, String> {
        use crate::stage::proto::SurfaceCtl;
        let p = crate::gpu::producer::SyntheticProducer::new(PRODUCER_W, PRODUCER_H, 3)
            .map_err(|e| format!("producer: {e}"))?;
        let surface = k as u64 + 1;
        let first_buffer = k as u64 * 8 + 1;
        for i in 0..p.buffers() {
            let (tx, rx) = std::sync::mpsc::channel();
            rig.send(StageCtl::Surface(SurfaceCtl::ImportDmabuf {
                buffer: first_buffer + i as u64,
                desc: p.desc(i).map_err(|e| e.to_string())?,
                reply: Some(tx),
            }));
            rx.recv_timeout(Duration::from_secs(5))
                .map_err(|_| "no import reply")?
                .map_err(|e| format!("import: {e}"))?;
        }
        let info = rig.info.clone();
        let size = [
            PRODUCER_W as f32 / info.zoom as f32,
            PRODUCER_H as f32 / info.zoom as f32,
        ];
        let view_w = info.outputs[0].width as f64 / info.zoom;
        let x = if of <= 1 {
            info.centre[0] + 0.25 * view_w
        } else {
            info.centre[0] - 0.35 * view_w + 0.7 * view_w * k as f64 / (of - 1) as f64
        };
        let y = info.centre[1]
            + if of <= 1 {
                0.0
            } else {
                (k % 2) as f64 * 0.3 * info.outputs[0].height as f64 / info.zoom
                    - 0.15 * info.outputs[0].height as f64 / info.zoom
            };
        let (tx, rx) = std::sync::mpsc::channel();
        rig.send(StageCtl::Surface(SurfaceCtl::MapWindow {
            workspace: 0,
            pose: crate::shell::placements::Pose::flat(x, y),
            size,
            tree: vec![crate::surfaces::TreeSurface {
                surface,
                offset: [0.0, 0.0],
                size,
            }],
            reply: tx,
        }));
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| "no map reply")?
            .ok_or("window not mapped")?;
        Ok(Producer {
            free: (0..p.buffers()).collect(),
            p,
            slow,
            surface,
            first_buffer,
            next: std::time::Instant::now(),
            frame: 0,
            committed: 0,
            skipped: 0,
        })
    }

    /// One period: render and commit the next frame if a buffer is free.
    fn tick(&mut self, rig: &mut Rig) {
        use crate::stage::proto::SurfaceCtl;
        use crate::surfaces::{Attach, Commit};
        let Some(i) = self.free.pop_front() else {
            self.skipped += 1;
            return;
        };
        self.frame += 1;
        let k = self.frame as f32;
        let colour = [0.2 + 0.2 * (k * 0.05).sin().abs(), 0.25, 0.35, 1.0];
        let at = [
            ((self.frame * 4) % (PRODUCER_W as u64 - 64)) as u32,
            ((self.frame * 2) % (PRODUCER_H as u64 - 64)) as u32,
        ];
        let extra = if self.slow { PRODUCER_SLOW_CLEARS } else { 0 };
        match self.p.render(i, colour, [1.0, 0.8, 0.2, 1.0], at, extra) {
            Ok(ready) => {
                rig.send(StageCtl::Surface(SurfaceCtl::Commit {
                    surface: self.surface,
                    commit: Commit {
                        serial: self.frame,
                        attach: Attach::Buffer(self.first_buffer + i as u64),
                        damage: vec![[0, 0, PRODUCER_W as i32, PRODUCER_H as i32]],
                        ready: Some(ready),
                        wants_frame: true,
                        wants_feedback: false,
                        ..Default::default()
                    },
                }));
                self.committed += 1;
            }
            Err(_) => {
                self.free.push_back(i);
                self.skipped += 1;
            }
        }
    }
}

/// A pan driven by the pointer, as a person drags the canvas: a press on empty canvas, motion at
/// `hz` moving back and forth at 600 device px per second across 80 % of the view's width, the
/// release at the end. Every motion is traced (DS-23).
#[derive(Debug)]
pub struct PointerPan {
    y: f64,
    x0: f64,
    span: f64,
    speed: f64,
    t0: std::time::Instant,
    next: std::time::Instant,
    period: Duration,
}

impl PointerPan {
    pub fn press(rig: &mut Rig, hz: f64) -> PointerPan {
        use crate::stage::PointerCtl;
        let info = rig.info.clone();
        let (w, h) = (info.outputs[0].width as f64, info.outputs[0].height as f64);
        let pitch = SceneSpec::default().pitch;
        let rows = info.items.div_ceil(SceneSpec::default().cols.max(1)).max(1) as f64;
        let world_y = (rows / 2.0).floor() * pitch[1] + 159.0;
        let y = ((world_y - info.centre[1]) * info.zoom + h * 0.5).clamp(1.0, h - 1.0);
        let x0 = 0.1 * w;
        rig.send(StageCtl::Pointer {
            output: 0,
            pos: [x0, y],
            kind: PointerCtl::Motion,
        });
        rig.send(StageCtl::Pointer {
            output: 0,
            pos: [x0, y],
            kind: PointerCtl::Press {
                button: lince_wire::button::LEFT,
            },
        });
        let now = std::time::Instant::now();
        PointerPan {
            y,
            x0,
            span: 0.8 * w,
            speed: 600.0,
            t0: now,
            next: now,
            period: Duration::from_secs_f64(1.0 / hz.max(1.0)),
        }
    }

    fn x(&self, t: std::time::Instant) -> f64 {
        let d = self.speed * (t - self.t0).as_secs_f64();
        let m = d.rem_euclid(2.0 * self.span);
        self.x0
            + if m <= self.span {
                m
            } else {
                2.0 * self.span - m
            }
    }

    fn tick(&mut self, rig: &mut Rig) {
        let x = self.x(std::time::Instant::now());
        rig.send(StageCtl::Pointer {
            output: 0,
            pos: [x, self.y],
            kind: crate::stage::PointerCtl::Motion,
        });
    }

    fn release(self, rig: &mut Rig) {
        let x = self.x(std::time::Instant::now());
        rig.send(StageCtl::Pointer {
            output: 0,
            pos: [x, self.y],
            kind: crate::stage::PointerCtl::Release {
                button: lince_wire::button::LEFT,
            },
        });
    }
}

/// What drives a window besides the Stage's own motion: synthetic programs at 60 Hz, a pointer.
struct Drivers {
    producers: Vec<Producer>,
    pointer: Option<PointerPan>,
}

/// Lets `seconds` pass, driving the synthetic programs at 60 Hz and the pointer at its rate.
fn drive(rig: &mut Rig, d: &mut Drivers, seconds: f64) {
    if d.producers.is_empty() && d.pointer.is_none() {
        sleep(seconds);
        return;
    }
    let end = std::time::Instant::now() + Duration::from_secs_f64(seconds);
    let period = Duration::from_nanos(16_666_667);
    while std::time::Instant::now() < end {
        if !d.producers.is_empty()
            && let Ok(mut ev) = rig.status.surface_events.lock()
        {
            for e in ev.drain(..) {
                if let crate::surfaces::SurfaceEvent::Release { buffer } = e
                    && let Some(p) = d
                        .producers
                        .iter_mut()
                        .find(|p| buffer >= p.first_buffer && buffer < p.first_buffer + 8)
                {
                    p.free.push_back((buffer - p.first_buffer) as usize);
                }
            }
        }
        let now = std::time::Instant::now();
        for p in d.producers.iter_mut() {
            if p.next <= now {
                p.tick(rig);
                p.next += period;
                if p.next < now {
                    p.next = now;
                }
            }
        }
        if let Some(pp) = d.pointer.as_mut()
            && pp.next <= now
        {
            pp.tick(rig);
            pp.next += pp.period;
            if pp.next < now {
                pp.next = now;
            }
        }
        let next = d
            .producers
            .iter()
            .map(|p| p.next)
            .chain(d.pointer.as_ref().map(|p| p.next))
            .min()
            .unwrap_or(end)
            .min(end);
        let now = std::time::Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        }
    }
}

/// `h1-synthetic`: everything moves, driven by the fake 120 Hz pose source.
pub fn h1_synthetic(opts: &Options) -> Result<Value, String> {
    run_window(
        "h1-synthetic",
        opts,
        60.0,
        |rig| {
            rig.send(StageCtl::Dynamics { awake: true });
            rig.wait_until(Duration::from_secs(5), |s| {
                s.dyn_awake.load(Ordering::Relaxed)
            });
            opts.pointer.map(|hz| PointerPan::press(rig, hz))
        },
        |rig| rig.send(StageCtl::Dynamics { awake: false }),
        json!(
            "Poses come from a closed-form source, not a rigid-body step: the Dynamics CPU figure is not the physics cost."
        ),
    )
}

/// `pan`: a camera sweep over the settled scene.
pub fn pan(opts: &Options) -> Result<Value, String> {
    pan_as("pan", opts)
}

/// `images`: the pan over cards that each show a picture (200 distinct pictures of 256² by
/// default, at zoom 0.42, where about 150 cards are in view): uploads, mips, residency and the
/// cost of sampling them while the camera moves.
pub fn images(opts: &Options) -> Result<Value, String> {
    let mut o = opts.clone();
    o.pictures = Some(o.pictures.unwrap_or((200, 256)));
    o.zoom = Some(o.zoom.unwrap_or(0.42));
    pan_as("images", &o)
}

fn pan_as(name: &str, opts: &Options) -> Result<Value, String> {
    run_window(
        name,
        opts,
        20.0,
        |rig| {
            if let Some(hz) = opts.pointer {
                return Some(PointerPan::press(rig, hz));
            }
            let info = rig.info.clone();
            let width_units = info.outputs[0].width as f64 / info.zoom;
            let (x0, x1) = (
                info.centre[0] - 0.4 * width_units,
                info.centre[0] + 0.4 * width_units,
            );
            rig.send(StageCtl::Sweep {
                view: info.view,
                x0,
                x1,
                speed: 600.0 / info.zoom,
            });
            None
        },
        |rig| {
            let view = rig.info.view;
            rig.send(StageCtl::SweepStop { view });
        },
        json!(
            "Camera sweep at 600 device px per second (Stage-driven, or dragged with the pointer under --pointer); the camera is quantised to device pixels, so text stays on the exact atlas."
        ),
    )
}

/// `typing`: each key makes Content re-encode one label; the frame that shows it is a partial
/// redraw. Reports input-to-frame latency.
pub fn typing(opts: &Options) -> Result<Value, String> {
    let seconds = if opts.seconds > 0.0 {
        opts.seconds
    } else {
        20.0
    };
    let mut rig = Rig::start(rig_config(opts))?;
    let bring_up_ms = bring_up(&rig)?;
    wait_pipelines(&rig);
    wait_shown(&mut rig)?;
    let period = rig.info.outputs[0].period_ns;
    let outputs = rig.info.outputs.len();
    let focus = rig.info.focus_item;
    rig.send(StageCtl::Focus { item: focus });

    let alphabet: Vec<char> = "abcdefghijklmnopqrstuvwxyz0123456789".chars().collect();
    for &ch in &alphabet {
        rig.send(StageCtl::Key {
            code: ch as u32,
            t_dev: now_ns(),
        });
        sleep(0.03);
    }
    rig.wait_until(Duration::from_secs(5), |s| {
        s.text_quiet.load(Ordering::Relaxed)
    });
    settle(&rig, outputs)?;
    let warm = alphabet.len() as u64;

    let a = sample(&rig);
    let mut rng = Rng(0xC0FF_EE00_1234_5678);
    let mut sent = 0u64;
    let deadline = std::time::Instant::now() + Duration::from_secs_f64(seconds);
    while std::time::Instant::now() < deadline {
        sleep(0.040 + 0.085 * rng.unit() as f64);
        let ch = alphabet[(rng.next_u32() % alphabet.len() as u32) as usize];
        rig.send(StageCtl::Key {
            code: ch as u32,
            t_dev: now_ns(),
        });
        sent += 1;
    }
    settle(&rig, outputs)?;
    let b = sample(&rig);
    let (threads, _) = thread_deltas(&a, &b);
    let idle_frames: Vec<u64> = (1..outputs).map(|o| b.frames[o] - a.frames[o]).collect();
    let traced = traces(&mut rig);
    let resources = resource_fields(&a.res, &b.res, &rig.stage_drm);
    let mut m = describe(&rig, "typing");
    let host_is_nested = rig.info.host_name == "nested";
    let report = finish(rig, opts)?;

    let inputs: Vec<&InputRec> = report
        .stage
        .inputs
        .iter()
        .filter(|r| r.seq > warm)
        .collect();
    let answered: Vec<&&InputRec> = inputs
        .iter()
        .filter(|r| r.t_completed != 0 && r.t_flip != 0)
        .collect();
    let completed: Vec<u64> = answered
        .iter()
        .map(|r| r.t_completed.saturating_sub(r.t_dev))
        .collect();
    let scanout: Vec<u64> = answered
        .iter()
        .map(|r| r.t_flip.saturating_sub(r.t_dev))
        .collect();
    let routed: Vec<u64> = inputs
        .iter()
        .map(|r| r.t_routed.saturating_sub(r.t_dev))
        .collect();
    let scan = Summary::of(scanout.clone());
    let p = period as f64 / 1e6;
    let serials: Vec<u64> = answered.iter().map(|r| r.frame).collect();
    let frames: Vec<&FrameRec> = report.stage.frames[0]
        .iter()
        .filter(|r| serials.contains(&r.serial))
        .collect();
    let partial = frames.iter().filter(|r| r.class == 0).count();
    let turn_ns: Vec<u64> = report
        .content
        .turns
        .iter()
        .filter(|t| t.covers_input > warm && t.n.items_encoded > 0)
        .map(|t| t.t_commit.saturating_sub(t.t_begin))
        .collect();
    let not_observed: Vec<&str> = if host_is_nested {
        vec![
            "the device timestamp: keys are injected by the driver thread, so t_dev is the injection time and the kernel-to-Stage hop of a real device is not included",
            "anything after the host compositor's presentation timestamp (panel response)",
        ]
    } else {
        vec![
            "the device timestamp: keys are injected by the driver thread, so t_dev is the injection time and the kernel-to-Stage hop of a real device is not included",
            "physical scan-out: the flip is a virtual vblank; a display plane would flip at the same instant, a nested host one host period later",
        ]
    };
    m.insert(
        "result".into(),
        json!({
            "keys_sent": sent,
            "keys_answered": answered.len(),
            "period_ms": round(p, 4),
            "input_to_completed_frame_ms": ms_summary(completed),
            "input_to_scanout_ms": serde_json::to_value(scan).unwrap_or(Value::Null),
            "input_to_scanout_periods": { "p50": round(scan.p50_ms / p, 3), "p95": round(scan.p95_ms / p, 3), "max": round(scan.max_ms / p, 3) },
            "input_to_routed_ms": ms_summary(routed),
            "content_turn_ms": ms_summary(turn_ns),
            "answering_frames": {
                "count": frames.len(),
                "partial": partial,
                "gpu_ms": ms_summary(frames.iter().filter(|r| r.gpu_total_ns != 0).map(|r| r.gpu_total_ns as u64).collect()),
                "stage_compose_wall_ms": ms_summary(frames.iter().map(|r| r.t_committed - r.t_latch).collect()),
                "damage_px_mean": if frames.is_empty() { 0 } else { frames.iter().map(|r| r.n.damage_px as u64).sum::<u64>() / frames.len() as u64 },
                "commands_mean": if frames.is_empty() { 0 } else { frames.iter().map(|r| r.n.commands as u64).sum::<u64>() / frames.len() as u64 },
                "bytes_written_mean": if frames.is_empty() { 0 } else { frames.iter().map(|r| r.n.upload_bytes as u64).sum::<u64>() / frames.len() as u64 },
                "list_rebuilds": frames.iter().map(|r| r.n.list_rebuilds as u64).sum::<u64>(),
            },
            "idle_output_frames": idle_frames,
            "glyph_raster_requests_during_measurement": b.rasters - a.rasters,
            "threads": threads,
            "resources": resources,
            "input_latency": latency_fields(&traced, a.t, b.t),
            "could_not_observe": not_observed,
            "bring_up_ms": round(bring_up_ms, 1), "bring_up_shown_ms": round(bring_up_shown_ms(), 1),
        }),
    );
    m.insert(
        "criteria".into(),
        json!({
            "typing_scanout_p95_at_most_1_3_periods": { "pass": scan.p95_ms / p <= 1.3, "measured_periods": round(scan.p95_ms / p, 3) },
            "every_key_answered": { "pass": answered.len() as u64 == sent },
            "answered_by_partial_frames": { "pass": partial == frames.len() },
        }),
    );
    m.insert("totals".into(), tail(&report));
    Ok(Value::Object(m))
}

/// `press`: a pointer presses and releases on the focus card's centre at 10 Hz, 100 times (shell's
/// proposal: the latency split's press class, `InputClass::Button`). Each press reaches Content
/// through the card's click region, and Content answers with its pressed look (the stand-in toggles
/// the frame's colour and re-encodes its summary), so a press is traced from the Stage to the frame
/// that shows the answer, as `typing` traces keys. `--seconds` is ignored: 100 presses take 10 s.
pub fn press(opts: &Options) -> Result<Value, String> {
    const PRESSES: u64 = 100;
    let mut rig = Rig::start(rig_config(opts))?;
    let bring_up_ms = bring_up(&rig)?;
    wait_pipelines(&rig);
    wait_shown(&mut rig)?;
    let period = rig.info.outputs[0].period_ns;
    let outputs = rig.info.outputs.len();
    let (tx, rx) = std::sync::mpsc::channel();
    rig.send(StageCtl::ItemBox {
        item: rig.info.focus_item,
        reply: tx,
    });
    let (c, _) = rx
        .recv_timeout(Duration::from_secs(5))
        .ok()
        .flatten()
        .ok_or("no box for the focus card")?;
    let out = rig.info.outputs[0].clone();
    let ppu = rig.info.zoom * out.scale as f64;
    let pos = [
        (c[0] - rig.info.centre[0]) * ppu + out.width as f64 * 0.5,
        (c[1] - rig.info.centre[1]) * ppu + out.height as f64 * 0.5,
    ];
    let click = |rig: &mut Rig| {
        rig.send(StageCtl::Pointer {
            output: 0,
            pos,
            kind: crate::stage::PointerCtl::Press {
                button: lince_wire::button::LEFT,
            },
        });
        sleep(0.05);
        rig.send(StageCtl::Pointer {
            output: 0,
            pos,
            kind: crate::stage::PointerCtl::Release {
                button: lince_wire::button::LEFT,
            },
        });
        sleep(0.05);
    };
    for _ in 0..4 {
        click(&mut rig);
    }
    settle(&rig, outputs)?;
    let a = sample(&rig);
    let t0 = now_ns();
    for _ in 0..PRESSES {
        click(&mut rig);
    }
    settle(&rig, outputs)?;
    let b = sample(&rig);
    let (threads, _) = thread_deltas(&a, &b);
    let traced = traces(&mut rig);
    let resources = resource_fields(&a.res, &b.res, &rig.stage_drm);
    let mut m = describe(&rig, "press");
    let host_is_nested = rig.info.host_name == "nested";
    let report = finish(rig, opts)?;

    let latency = latency_fields(&traced, t0, b.t);
    let button = latency.get("button").cloned().unwrap_or(Value::Null);
    let n = |k: &str| button.get(k).and_then(Value::as_u64).unwrap_or(0);
    let total_p95 = button
        .get("total_ms")
        .and_then(|t| t.get("p95_ms"))
        .and_then(Value::as_f64)
        .unwrap_or(f64::INFINITY);
    let p = period as f64 / 1e6;
    let turn_ns: Vec<u64> = report
        .content
        .turns
        .iter()
        .filter(|t| t.t_begin >= t0 && t.n.items_encoded > 0)
        .map(|t| t.t_commit.saturating_sub(t.t_begin))
        .collect();
    let not_observed = vec![
        "the device: the driver's presses reach the Stage through its control ring and are stamped when the Stage reads them, so the kernel-to-Stage hop of a real device is not included",
        if host_is_nested {
            "anything after the host's latch: the nested host's shown time is the parent compositor's taking of the frame"
        } else {
            "physical scan-out: the flip is a virtual vblank"
        },
    ];
    m.insert(
        "result".into(),
        json!({
            "presses_sent": PRESSES,
            "presses_traced": n("traced"),
            "presses_shown": n("shown"),
            "period_ms": round(p, 4),
            "input_to_shown_periods_p95": round(total_p95 / p, 3),
            "content_turn_ms": ms_summary(turn_ns),
            "threads": threads,
            "resources": resources,
            "input_latency": latency,
            "could_not_observe": not_observed,
            "bring_up_ms": round(bring_up_ms, 1), "bring_up_shown_ms": round(bring_up_shown_ms(), 1),
        }),
    );
    m.insert(
        "criteria".into(),
        json!({
            "press_to_shown_p95_at_most_1_3_periods": { "pass": total_p95 / p <= 1.3, "measured_periods": round(total_p95 / p, 3) },
            "every_press_shown": { "pass": n("traced") == PRESSES && n("shown") == PRESSES },
        }),
    );
    m.insert("totals".into(), tail(&report));
    Ok(Value::Object(m))
}

/// `zoom`: H3's zoom (`04d` §3) over the settled H1 scene: from the overview into the card at
/// the centre in 16 wheel steps of ×1.2 (0.164 → 3.0) 80 ms apart, rest until the text is exact,
/// and back out the same way; repeated for the window. Reports the frames of the window and, per
/// zoom in, the time from the last step to rest ("sharp at rest", budget about 190 ms).
pub fn zoom(opts: &Options) -> Result<Value, String> {
    let seconds = if opts.seconds > 0.0 {
        opts.seconds
    } else {
        20.0
    };
    let mut rig = Rig::start(rig_config(opts))?;
    let bring_up_ms = bring_up(&rig)?;
    wait_pipelines(&rig);
    wait_shown(&mut rig)?;
    let period = rig.info.outputs[0].period_ns;
    let outputs = rig.info.outputs.len();
    let info = rig.info.clone();
    let centre_px = [
        info.outputs[0].width as f64 * 0.5,
        info.outputs[0].height as f64 * 0.5,
    ];
    rig.send(StageCtl::Pointer {
        output: 0,
        pos: centre_px,
        kind: crate::stage::PointerCtl::Motion,
    });
    let step = |rig: &mut Rig, inwards: bool| {
        rig.send(StageCtl::Pointer {
            output: 0,
            pos: centre_px,
            kind: crate::stage::PointerCtl::Wheel {
                steps: [0.0, if inwards { -1.0 } else { 1.0 }],
            },
        })
    };
    let reset = |rig: &mut Rig| {
        rig.send(StageCtl::Camera {
            view: info.view,
            centre: info.centre,
            zoom: info.zoom,
        })
    };
    for k in 0..32 {
        step(&mut rig, k < 16);
        sleep(0.08);
    }
    reset(&mut rig);
    settle(&rig, outputs)?;
    let a = sample(&rig);
    let mut zooms: Vec<(Ns, Ns)> = Vec::new();
    let deadline = std::time::Instant::now() + Duration::from_secs_f64(seconds);
    while std::time::Instant::now() < deadline {
        for _ in 0..16 {
            step(&mut rig, true);
            sleep(0.08);
        }
        let t_last = now_ns();
        settle(&rig, outputs)?;
        zooms.push((t_last, now_ns()));
        for _ in 0..16 {
            step(&mut rig, false);
            sleep(0.08);
        }
        reset(&mut rig);
        settle(&rig, outputs)?;
    }
    let b = sample(&rig);
    let (threads, _) = thread_deltas(&a, &b);
    let traced = traces(&mut rig);
    let resources = resource_fields(&a.res, &b.res, &rig.stage_drm);
    let mut m = describe(&rig, "zoom");
    let report = finish(rig, opts)?;
    let stats = frame_stats(&report.stage.frames[0], a.t, b.t, period);
    let share = stats["share_on_time_of_due"].as_f64().unwrap_or(0.0);
    let to_rest_ms: Vec<f64> = zooms
        .iter()
        .map(|&(t_last, t_found)| {
            let last = report.stage.frames[0]
                .iter()
                .filter(|r| r.t_latch >= t_last && r.t_latch < t_found)
                .map(|r| r.t_committed)
                .max()
                .unwrap_or(t_last);
            round(last.saturating_sub(t_last) as f64 / 1e6, 2)
        })
        .collect();
    let worst_rest = to_rest_ms.iter().cloned().fold(0.0f64, f64::max);
    m.insert(
        "result".into(),
        json!({
            "window_s": round((b.t - a.t) as f64 * 1e-9, 3),
            "busy_output": stats,
            "zooms_in": to_rest_ms.len(),
            "last_step_to_rest_ms": to_rest_ms,
            "glyph_raster_requests_during_measurement": b.rasters - a.rasters,
            "threads": threads,
            "resources": resources,
            "input_latency": latency_fields(&traced, a.t, b.t),
            "bring_up_ms": round(bring_up_ms, 1), "bring_up_shown_ms": round(bring_up_shown_ms(), 1),
            "notes": "Wheel steps of ×1.2 about the pointer at the view's centre, 80 ms apart; the window counts frames while zooming and while resting.",
        }),
    );
    m.insert(
        "criteria".into(),
        json!({
            "frames_on_time_at_least_97_percent": { "pass": share >= 0.97, "measured": share },
            "sharp_at_rest_within_190_ms": { "pass": worst_rest <= 190.0, "measured_worst_ms": worst_rest },
        }),
    );
    m.insert("totals".into(), tail(&report));
    Ok(Value::Object(m))
}

/// `startup`: how long the Stage takes to its first frame, by part — the device, the host, the
/// Stage itself (its Prep thread's shader translation and pipelines, with the persisted pipeline
/// cache: `gpu::cache`), the scene — and to the first frame that shows every summary. Run it
/// cold (no driver shader cache, no pipeline cache) and warm to compare.
pub fn startup(opts: &Options) -> Result<Value, String> {
    let t0 = std::time::Instant::now();
    let rig = Rig::start(rig_config(opts))?;
    let started_ms = t0.elapsed().as_secs_f64() * 1e3;
    let flipped = rig.wait_until(Duration::from_secs(30), |s| {
        s.flips[0].load(Ordering::Relaxed) >= 1
    });
    let first_frame_ms = t0.elapsed().as_secs_f64() * 1e3;
    let bring_up_ms = bring_up(&rig)?;
    let all_summaries_ms = t0.elapsed().as_secs_f64() * 1e3;
    let ms = |a: &std::sync::atomic::AtomicU64| round(a.load(Ordering::Relaxed) as f64 / 1e6, 2);
    let st = &crate::gpu::cache::STARTUP;
    let mut m = describe(&rig, "startup");
    m.insert(
        "result".into(),
        json!({
            "device_ms": ms(&rig.startup.gpu_ns),
            "host_ms": ms(&rig.startup.host_ns),
            "stage_new_ms": ms(&rig.startup.stage_ns),
            "prep": {
                "first_frame_translate_ms": ms(&st.translate_ns),
                "first_frame_pipelines_ms": ms(&st.pipelines_ns),
                "first_frame_pipelines": st.pipeline_count.load(Ordering::Relaxed),
                "late_step_ms_while_frames_run": ms(&st.late_ns),
                "cache_load_ms": ms(&st.cache_load_ns),
                "cache_bytes_loaded": st.cache_bytes_loaded.load(Ordering::Relaxed),
                "cache_save_ms": ms(&st.cache_save_ns),
                "cache_bytes_saved": st.cache_bytes_saved.load(Ordering::Relaxed),
                "pipeline_cache_file": crate::gpu::cache::pipeline_path(&rig.info.device).map(|p| p.display().to_string()),
                "pipeline_cache_status": st.cache_status.load(Ordering::Relaxed),
                "first_frame_shaders_cached": st.shaders_cached.load(Ordering::Relaxed) == 1,
            },
            "scene_ms": ms(&rig.startup.scene_ns),
            "rig_started_ms": round(started_ms, 1),
            "first_frame_flipped_ms": if flipped { Value::from(round(first_frame_ms, 1)) } else { Value::Null },
            "every_summary_shown_ms": round(all_summaries_ms, 1),
            "bring_up_ms": round(bring_up_ms, 1), "bring_up_shown_ms": round(bring_up_shown_ms(), 1),
            "mesa_shader_cache_disabled": std::env::var("MESA_SHADER_CACHE_DISABLE").map(|v| v == "true" || v == "1").unwrap_or(false),
        }),
    );
    let _report = rig.finish()?;
    Ok(Value::Object(m))
}

/// A program window that paces itself as a well-behaved Wayland client does: it renders and commits
/// its next frame when the frame callback of its last one arrives (with presentation feedback),
/// into the first of its three buffers the Stage has released.
struct PacedProgram {
    p: crate::gpu::producer::SyntheticProducer,
    size: [u32; 2],
    slow: bool,
    surface: u64,
    first_buffer: u64,
    free: std::collections::VecDeque<usize>,
    /// A frame callback arrived (or none was asked yet): the next frame may be drawn, from
    /// `draw_at` on (the callback's arrival plus the program's delay).
    may_draw: bool,
    draw_at: Ns,
    delay_ns: u64,
    frame: u64,
    /// Each buffer commit is followed by a commit that only asks for the frame callback.
    callback_commit: bool,
    /// The surface's last commit serial.
    serial: u64,
    /// Commits not yet presented or discarded: (serial, commit time).
    open: std::collections::VecDeque<(u64, Ns)>,
    stats: PacedStats,
}

#[derive(Default)]
struct PacedStats {
    committed: u64,
    /// (serial, commit time, shown time) of each commit shown.
    presented: Vec<(u64, Ns, Ns)>,
    discarded: u64,
    no_buffer: u64,
    /// When each frame callback reached the program.
    callbacks: Vec<Ns>,
}

impl PacedProgram {
    /// Program `k` of `of` with buffers of `size`, mapped 1:1 at the busy view's zoom: a single
    /// program the size of the output covers it exactly; otherwise windows sit across the middle.
    fn start(
        rig: &mut Rig,
        k: usize,
        of: usize,
        size: [u32; 2],
        slow: bool,
        delay_ms: f64,
        callback_commit: bool,
    ) -> Result<PacedProgram, String> {
        use crate::stage::proto::SurfaceCtl;
        let p = crate::gpu::producer::SyntheticProducer::new(size[0], size[1], 3)
            .map_err(|e| format!("program: {e}"))?;
        let surface = 100 + k as u64;
        let first_buffer = 1000 + k as u64 * 8;
        for i in 0..p.buffers() {
            let (tx, rx) = std::sync::mpsc::channel();
            rig.send(StageCtl::Surface(SurfaceCtl::ImportDmabuf {
                buffer: first_buffer + i as u64,
                desc: p.desc(i).map_err(|e| e.to_string())?,
                reply: Some(tx),
            }));
            rx.recv_timeout(Duration::from_secs(5))
                .map_err(|_| "no import reply")?
                .map_err(|e| format!("import: {e}"))?;
        }
        let info = rig.info.clone();
        let (ow, oh) = (info.outputs[0].width, info.outputs[0].height);
        let units = [
            size[0] as f32 / info.zoom as f32,
            size[1] as f32 / info.zoom as f32,
        ];
        let (x, y) = if of <= 1 && size == [ow, oh] {
            (info.centre[0], info.centre[1])
        } else if of <= 1 {
            (info.centre[0] + 0.2 * ow as f64 / info.zoom, info.centre[1])
        } else {
            let t = k as f64 / (of - 1) as f64;
            (
                info.centre[0] + (t - 0.5) * 0.6 * ow as f64 / info.zoom,
                info.centre[1] + ((k % 2) as f64 - 0.5) * 0.3 * oh as f64 / info.zoom,
            )
        };
        let (tx, rx) = std::sync::mpsc::channel();
        rig.send(StageCtl::Surface(SurfaceCtl::MapWindow {
            workspace: 0,
            pose: crate::shell::placements::Pose::flat(x, y),
            size: units,
            tree: vec![crate::surfaces::TreeSurface {
                surface,
                offset: [0.0, 0.0],
                size: units,
            }],
            reply: tx,
        }));
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| "no map reply")?
            .ok_or("window not mapped")?;
        rig.send(StageCtl::Surface(SurfaceCtl::OpaqueRegion {
            surface,
            rects: vec![[0, 0, units[0].ceil() as i32, units[1].ceil() as i32]],
        }));
        let delay_ns = (delay_ms.max(0.0) * 1e6) as u64;
        Ok(PacedProgram {
            free: (0..p.buffers()).collect(),
            p,
            size,
            slow,
            surface,
            first_buffer,
            may_draw: true,
            draw_at: 0,
            delay_ns,
            frame: 0,
            callback_commit,
            serial: 0,
            open: Default::default(),
            stats: PacedStats::default(),
        })
    }

    /// Draws and commits the next frame if its callback came and a buffer is free.
    fn step(&mut self, rig: &mut Rig) {
        use crate::stage::proto::SurfaceCtl;
        use crate::surfaces::{Attach, Commit};
        if !self.may_draw || now_ns() < self.draw_at {
            return;
        }
        let Some(i) = self.free.pop_front() else {
            self.stats.no_buffer += 1;
            return;
        };
        self.frame += 1;
        let k = self.frame as f32;
        let at = [
            ((self.frame * 4) % (self.size[0] as u64 - 64)) as u32,
            ((self.frame * 2) % (self.size[1] as u64 - 64)) as u32,
        ];
        let extra = if self.slow { PRODUCER_SLOW_CLEARS } else { 0 };
        match self.p.render(
            i,
            [0.2 + 0.2 * (k * 0.05).sin().abs(), 0.25, 0.35, 1.0],
            [1.0, 0.8, 0.2, 1.0],
            at,
            extra,
        ) {
            Ok(ready) => {
                let t = now_ns();
                self.serial += 1;
                let serial = self.serial;
                rig.send(StageCtl::Surface(SurfaceCtl::Commit {
                    surface: self.surface,
                    commit: Commit {
                        serial,
                        attach: Attach::Buffer(self.first_buffer + i as u64),
                        damage: vec![[0, 0, self.size[0] as i32, self.size[1] as i32]],
                        ready: Some(ready),
                        wants_frame: !self.callback_commit,
                        wants_feedback: true,
                        ..Default::default()
                    },
                }));
                if self.callback_commit {
                    self.serial += 1;
                    rig.send(StageCtl::Surface(SurfaceCtl::Commit {
                        surface: self.surface,
                        commit: Commit {
                            serial: self.serial,
                            attach: Attach::Unchanged,
                            wants_frame: true,
                            ..Default::default()
                        },
                    }));
                }
                self.open.push_back((serial, t));
                self.may_draw = false;
                self.stats.committed += 1;
            }
            Err(_) => self.free.push_back(i),
        }
    }
}

/// `count` windows of 64 × 64 that show one still picture each, in a grid over the busy view;
/// their buffers come from one producer, drawn once. Kept alive while they are shown.
fn map_still_windows(
    rig: &mut Rig,
    count: usize,
) -> Result<Option<crate::gpu::producer::SyntheticProducer>, String> {
    use crate::stage::proto::SurfaceCtl;
    use crate::surfaces::{Attach, Commit};
    if count == 0 {
        return Ok(None);
    }
    let mut p = crate::gpu::producer::SyntheticProducer::new(64, 64, count)
        .map_err(|e| format!("stills: {e}"))?;
    let info = rig.info.clone();
    let units = [64.0 / info.zoom as f32, 64.0 / info.zoom as f32];
    let (ow, oh) = (
        info.outputs[0].width as f64 / info.zoom,
        info.outputs[0].height as f64 / info.zoom,
    );
    let cols = (count as f64).sqrt().ceil().max(1.0) as usize;
    for i in 0..count {
        let buffer = 5000 + i as u64;
        let surface = 5000 + i as u64;
        let (tx, rx) = std::sync::mpsc::channel();
        rig.send(StageCtl::Surface(SurfaceCtl::ImportDmabuf {
            buffer,
            desc: p.desc(i).map_err(|e| e.to_string())?,
            reply: Some(tx),
        }));
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| "no import reply")?
            .map_err(|e| format!("import: {e}"))?;
        let (c, r) = (i % cols, i / cols);
        let x = info.centre[0] - 0.45 * ow + 0.9 * ow * (c as f64 + 0.5) / cols as f64;
        let y = info.centre[1] - 0.45 * oh + 0.9 * oh * (r as f64 + 0.5) / cols as f64;
        let (tx, rx) = std::sync::mpsc::channel();
        rig.send(StageCtl::Surface(SurfaceCtl::MapWindow {
            workspace: 0,
            pose: crate::shell::placements::Pose::flat(x, y),
            size: units,
            tree: vec![crate::surfaces::TreeSurface {
                surface,
                offset: [0.0, 0.0],
                size: units,
            }],
            reply: tx,
        }));
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| "no map reply")?
            .ok_or("window not mapped")?;
        let ready = p
            .render(
                i,
                [0.3, 0.2 + 0.5 * i as f32 / count as f32, 0.4, 1.0],
                [0.9, 0.9, 0.9, 1.0],
                [8, 8],
                0,
            )
            .map_err(|e| format!("stills: {e}"))?;
        rig.send(StageCtl::Surface(SurfaceCtl::Commit {
            surface,
            commit: Commit {
                serial: 1,
                attach: Attach::Buffer(buffer),
                damage: vec![[0, 0, 64, 64]],
                ready: Some(ready),
                ..Default::default()
            },
        }));
    }
    Ok(Some(p))
}

/// `program`: program windows at their own pace (programs' windows keep their
/// native performance): each renders on its frame callbacks with presentation feedback, beside the
/// H1 scene idle (`--canvas idle`), panned (`pan`) or moving (`h1`). Reports, per program, the frames
/// shown per second and their intervals (its pacing), commit-to-shown latency and dropped commits;
/// and the Stage's CPU and GPU per program frame. `--program-size WxH` (or `full`, the output's
/// size), `--producers N`, `--producer slow`.
pub fn program(opts: &Options) -> Result<Value, String> {
    let seconds = if opts.seconds > 0.0 {
        opts.seconds
    } else {
        15.0
    };
    // At the card overview zoom, windows show snapshots and receive no frame callbacks.
    // Measure live producers by default. Keep explicit overview runs available.
    let mut config = rig_config(opts);
    config.scene.zoom = opts.zoom.unwrap_or(1.0);
    let mut rig = Rig::start(config)?;
    let bring_up_ms = bring_up(&rig)?;
    wait_pipelines(&rig);
    wait_shown(&mut rig)?;
    let period = rig.info.outputs[0].period_ns;
    let outputs = rig.info.outputs.len();
    let info = rig.info.clone();
    let size = match opts.program_size {
        Some((0, 0)) => [info.outputs[0].width, info.outputs[0].height],
        Some((w, h)) => [w, h],
        None => [PRODUCER_W, PRODUCER_H],
    };
    let n = opts.producers.max(1);
    let mut programs = Vec::with_capacity(n);
    for k in 0..n {
        programs.push(PacedProgram::start(
            &mut rig,
            k,
            n,
            size,
            opts.producer == Some(true),
            opts.program_delay_ms,
            opts.program_callback_commit,
        )?);
    }
    let _stills = map_still_windows(&mut rig, opts.static_windows)?;
    match opts.canvas.as_str() {
        "pan" => {
            let width_units = info.outputs[0].width as f64 / info.zoom;
            rig.send(StageCtl::Sweep {
                view: info.view,
                x0: info.centre[0] - 0.4 * width_units,
                x1: info.centre[0] + 0.4 * width_units,
                speed: 600.0 / info.zoom,
            });
        }
        "h1" => {
            rig.send(StageCtl::Dynamics { awake: true });
            rig.wait_until(Duration::from_secs(5), |s| {
                s.dyn_awake.load(Ordering::Relaxed)
            });
        }
        _ => {}
    }
    let run = |rig: &mut Rig, programs: &mut Vec<PacedProgram>, secs: f64| {
        let end = std::time::Instant::now() + Duration::from_secs_f64(secs);
        while std::time::Instant::now() < end {
            let events: Vec<crate::surfaces::SurfaceEvent> = rig
                .status
                .surface_events
                .lock()
                .map(|mut e| e.drain(..).collect())
                .unwrap_or_default();
            for e in events {
                use crate::surfaces::SurfaceEvent as E;
                match e {
                    E::Release { buffer } => {
                        if let Some(p) = programs
                            .iter_mut()
                            .find(|p| buffer >= p.first_buffer && buffer < p.first_buffer + 8)
                        {
                            p.free.push_back((buffer - p.first_buffer) as usize);
                        }
                    }
                    E::FrameDone { surface, .. } => {
                        if let Some(p) = programs.iter_mut().find(|p| p.surface == surface) {
                            let t = now_ns();
                            p.may_draw = true;
                            p.draw_at = t + p.delay_ns;
                            p.stats.callbacks.push(t);
                        }
                    }
                    E::Presented {
                        surface,
                        through,
                        time_ns,
                        ..
                    } => {
                        if let Some(p) = programs.iter_mut().find(|p| p.surface == surface) {
                            while p.open.front().is_some_and(|&(s, _)| s <= through) {
                                if let Some((serial, t)) = p.open.pop_front() {
                                    p.stats.presented.push((serial, t, time_ns));
                                }
                            }
                        }
                    }
                    E::Discarded { surface, through } => {
                        if let Some(p) = programs.iter_mut().find(|p| p.surface == surface) {
                            while p.open.front().is_some_and(|&(s, _)| s <= through) {
                                p.open.pop_front();
                                p.stats.discarded += 1;
                            }
                        }
                    }
                    E::Scanout { .. } | E::WindowOutputs { .. } | E::OutputChanged { .. } => {}
                }
            }
            for p in programs.iter_mut() {
                p.step(rig);
            }
            std::thread::sleep(Duration::from_micros(500));
        }
    };
    run(&mut rig, &mut programs, 2.0);
    for p in programs.iter_mut() {
        p.stats = PacedStats::default();
    }
    let a = sample(&rig);
    run(&mut rig, &mut programs, seconds);
    let b = sample(&rig);
    match opts.canvas.as_str() {
        "pan" => rig.send(StageCtl::SweepStop { view: info.view }),
        "h1" => rig.send(StageCtl::Dynamics { awake: false }),
        _ => {}
    }
    let window_s = (b.t - a.t) as f64 * 1e-9;
    let per_program: Vec<Value> = programs
        .iter()
        .map(|p| {
            let shown: Vec<Ns> = p.stats.presented.iter().map(|x| x.2).collect();
            let intervals: Vec<u64> = shown.windows(2).map(|w| w[1].saturating_sub(w[0])).collect();
            let late = intervals.iter().filter(|&&d| d > period + period / 2).count();
            let pr = &p.stats.presented;
            let (mut hit, mut miss) = (Vec::new(), Vec::new());
            for w in pr.windows(2) {
                let offset = w[1].1.saturating_sub(w[0].2);
                if w[1].2.saturating_sub(w[0].2) > period + period / 2 { miss.push(offset) } else { hit.push(offset) }
            }
            let callback_after_vblank: Vec<u64> = p.stats.callbacks.iter().filter_map(|&c| pr.iter().rev().find(|x| x.2 <= c).map(|x| c - x.2)).collect();
            json!({
                "size": p.size,
                "frames_committed": p.stats.committed,
                "frames_shown": shown.len(),
                "frames_shown_per_second": round(shown.len() as f64 / window_s.max(1e-9), 2),
                "commits_discarded": p.stats.discarded,
                "waits_for_a_free_buffer": p.stats.no_buffer,
                "commit_to_shown_ms": ms_summary(p.stats.presented.iter().map(|x| x.2.saturating_sub(x.1)).collect()),
                "shown_interval_ms": ms_summary(intervals),
                "intervals_over_one_and_a_half_periods": late,
                "commit_after_vblank_ms_shown_next_refresh": ms_summary(hit),
                "commit_after_vblank_ms_shown_later": ms_summary(miss),
                "callback_after_vblank_ms": ms_summary(callback_after_vblank),
            })
        })
        .collect();
    let program_frames: u64 = programs
        .iter()
        .map(|p| p.stats.presented.len() as u64)
        .sum();
    drop(programs);
    let settled = settle(&rig, outputs).is_ok();
    let (threads, others) = thread_deltas(&a, &b);
    let resources = resource_fields(&a.res, &b.res, &rig.stage_drm);
    let mut m = describe(&rig, "program");
    let report = finish(rig, opts)?;
    let stats = frame_stats(&report.stage.frames[0], a.t, b.t, period);
    let stage_cpu_ms = threads["stage"]["cpu_ms"].as_f64().unwrap_or(0.0);
    m.insert(
        "result".into(),
        json!({
            "window_s": round(window_s, 3),
            "canvas": opts.canvas,
            "programs": per_program,
            "busy_output": stats,
            "stage_cpu_ms_per_program_frame": if program_frames > 0 { round(stage_cpu_ms / program_frames as f64, 4) } else { 0.0 },
            "direct_frames": report.stage.counters.direct_frames,
            "still_windows": opts.static_windows,
            "program_delay_ms": opts.program_delay_ms,
            "program_callback_commit": opts.program_callback_commit,
            "threads": threads,
            "other_threads_of_the_process": others,
            "resources": resources,
            "settled_afterwards": settled,
            "bring_up_ms": round(bring_up_ms, 1), "bring_up_shown_ms": round(bring_up_shown_ms(), 1),
            "notes": "The programs render on their own Vulkan devices, commit with sync files, and draw their next frame when the last one's frame callback arrives. Headless: no display planes, so a fullscreen program is composed.",
        }),
    );
    m.insert("totals".into(), tail(&report));
    Ok(Value::Object(m))
}

/// The H2 scene a run asks for: the small one, or the full one scaled by `h2_scale`.
pub fn h2_options(opts: &Options) -> lince_world::fixture::H2Options {
    if opts.small_scene {
        return lince_world::fixture::H2Options::small();
    }
    let full = lince_world::fixture::H2Options::default();
    let k = opts.h2_scale.max(1);
    lince_world::fixture::H2Options {
        splats: full.splats.saturating_mul(k as usize),
        model_triangles: full.model_triangles.saturating_mul(k),
        ..full
    }
}

/// Runs a scenario by name.
pub fn run(name: &str, opts: &Options) -> Result<Value, String> {
    match name {
        "idle" => idle(opts),
        "h1-synthetic" => h1_synthetic(opts),
        "pan" => pan(opts),
        "typing" => typing(opts),
        "press" => press(opts),
        "h2" => h2(opts),
        "h2-fly" => crate::proof::h2_fly::run(opts),
        "flat-splats" => crate::proof::flat_splats::run(opts),
        "zoom" => zoom(opts),
        "images" => images(opts),
        "startup" => startup(opts),
        "program" => program(opts),
        other => Err(format!(
            "unknown scenario {other:?}; expected idle, h1-synthetic, pan, typing, press, zoom, images, startup, program, h2 or h2-fly"
        )),
    }
}

/// Both GPU hosts use the same world, camera and population probe.
fn setup_h2<H: crate::host::Host>(
    stage: &mut crate::stage::Stage<H>,
    opts: &Options,
) -> (super::h2::H2Stage, Value) {
    let built = super::h2::build(stage, 0, &h2_options(opts));
    if opts.population > 0
        && let Some(table) = super::h2::add_population(stage, built.world, opts.population)
    {
        stage.spatial.worlds[built.world].observe_population(table);
    }
    if let Some(t) = opts.path_at {
        let output = &stage.output_descs()[0];
        let aspect = output.width as f32 / output.height.max(1) as f32;
        stage.set_spatial_camera(
            built.view,
            built.path.camera(t as f32, super::h2::FOV_Y, aspect),
        );
    } else {
        stage.fly_from(built.view, Some(built.path.clone()), opts.path_start);
    }
    (built, stage.host().describe())
}

/// `h2`: the H2 workload (`04d` §2, P4): the World workstream's H2 scene in a spatial view on
/// one output, its 30 slabs as faces, the scripted 60 s fly-through looping, the
/// design's cloud of 1.5 million splats in the `over` pass (`LINCE_STAGE_SPLATS=off` leaves it
/// out, for before-and-after runs). Reports the frames of the measured window, the governor's
/// tiers and the longest run of late frames (the gate: ≥ 97 % on time, never two late frames in
/// a row).
pub fn h2(opts: &Options) -> Result<Value, String> {
    use super::device::spawn_device;
    use crate::host::{headless::HeadlessHost, nested::NestedHost};
    let (stage_ends, _content, _dynamics) = lince_wire::channels().map_err(|e| e.to_string())?;
    let device = crate::gpu::DeviceConfig {
        wsi: matches!(opts.host, HostChoice::Nested(_)),
        validation: opts.validation,
    };
    let cfg = StageConfig {
        unpaced: opts.unpaced,
        ..Default::default()
    };
    // Multiplying the full scene's splats and triangles can take longer than a minute.
    // The warm-up and measured flight below start only after the scene is ready.
    let setup_timeout = Duration::from_secs(if !opts.small_scene && opts.h2_scale > 1 {
        240
    } else {
        60
    });
    let setup = opts.clone();
    let t_build = std::time::Instant::now();
    let (mut stage, _grants, (built, host_info)) = match opts.host.clone() {
        HostChoice::Headless => {
            let hz = opts
                .headless_hz
                .unwrap_or(if opts.unpaced { 1000.0 } else { 60.0 });
            let mut out = HeadlessOutput::reference_e();
            out.period_ns = (1e9 / hz).round() as u64;
            spawn_device(
                device,
                move |gpu| HeadlessHost::new(gpu, &[out]),
                cfg,
                stage_ends,
                setup_timeout,
                move |stage| setup_h2(stage, &setup),
            )
        }
        HostChoice::Nested(mut nested) => {
            if opts.dump.is_some() {
                return Err("H2 image dumps require --host headless".into());
            }
            nested.outputs = 1;
            spawn_device(
                device,
                move |gpu| NestedHost::new(gpu, nested),
                cfg,
                stage_ends,
                setup_timeout,
                move |stage| setup_h2(stage, &setup),
            )
        }
        HostChoice::Null => return Err("H2 requires a headless or nested Vulkan host".into()),
    }?;
    let build_s = t_build.elapsed().as_secs_f64();
    let stage_drm: Vec<u64> = procfs::drm_clients().iter().map(|c| c.id).collect();
    std::thread::sleep(Duration::from_secs(3));
    let (res0, tasks0) = (Resources::now(Some(&stage.status)), procfs::tasks());
    let t0 = now_ns();
    std::thread::sleep(Duration::from_secs_f64(opts.seconds.max(1.0)));
    let t1 = now_ns();
    let (res1, tasks1) = (Resources::now(Some(&stage.status)), procfs::tasks());
    let snapshot = opts
        .dump
        .as_ref()
        .map(|_| stage.snapshot(0).ok_or("no snapshot"))
        .transpose()?;
    let report = stage.stop()?;
    let output = &report.outputs[0];
    let period = output.period_ns;
    if let (Some(path), Some(bgra)) = (&opts.dump, snapshot) {
        let mut ppm = format!("P6\n{} {}\n255\n", output.width, output.height).into_bytes();
        for px in bgra.as_chunks::<4>().0 {
            ppm.extend_from_slice(&[px[2], px[1], px[0]]);
        }
        std::fs::write(path, ppm).map_err(|e| e.to_string())?;
    }
    if let Some(path) = &opts.records {
        let v = json!({ "frames": report.frames, "inputs": report.inputs });
        std::fs::write(path, serde_json::to_vec(&v).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    }
    let frames = &report.frames[0];
    let window: Vec<&FrameRec> = frames
        .iter()
        .filter(|r| r.t_latch >= t0 && r.t_latch < t1)
        .collect();
    let mut tiers = [0u32; 5];
    for r in &window {
        tiers[(r.tier as usize).min(4)] += 1;
    }
    Ok(json!({
        "scenario": "h2",
        "host": if device.wsi { "nested" } else { "headless" },
        "host_info": host_info,
        "host_counters": report.host,
        "output": { "width": output.width, "height": output.height, "hz": round(1e9 / period as f64, 4), "period_ns": period },
        "faces": built.faces.len(),
        "population": opts.population,
        "population_rows": report.populations.first(),
        "scene_build_s": round(build_s, 2),
        "measured_s": round((t1 - t0) as f64 / 1e9, 2),
        "frames": frame_stats(frames, t0, t1, period),
        "spatial_tiers": tiers,
        "queue_priority": report.queue_priority,
        "threads": cpu_by_thread(&tasks0, &tasks1, (t1 - t0) as f64 * 1e-9),
        "resources": resource_fields(&res0, &res1, &stage_drm),
        "counters": report.counters,
    }))
}

/// CPU of every thread of the process between two readings, by name (several threads may share
/// one), as a share of one core.
fn cpu_by_thread(a: &[TaskStat], b: &[TaskStat], secs: f64) -> Value {
    let mut by_name: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
    for tb in b {
        let before = a.iter().find(|t| t.tid == tb.tid).map_or(0, |t| t.run_ns);
        *by_name.entry(tb.name.clone()).or_default() += tb.run_ns.saturating_sub(before);
    }
    Value::Object(
        by_name
            .into_iter()
            .filter(|(_, ns)| *ns > 0)
            .map(|(name, ns)| {
                (
                    name,
                    json!(round(ns as f64 / (secs.max(1e-9) * 1e9) * 100.0, 2)),
                )
            })
            .collect(),
    )
}

#[cfg(test)]
mod deadline_tests {
    use super::*;

    fn frame(target: Ns) -> FrameRec {
        FrameRec {
            target_vblank: target,
            t_latch: target - 25,
            t_presented: target,
            ..Default::default()
        }
    }

    #[test]
    fn a_full_frame_missing_the_edge_stream_invalidates_its_sample() {
        let mut ok = frame(100);
        ok.class = 1;
        ok.n.list_edges = 32_708;
        let mut missing = frame(200);
        missing.class = 1;
        let frames = [ok, missing];
        assert!(check_edges(&frames, 75, 175, 32_708).is_ok());
        assert!(check_edges(&frames, 75, 176, 32_708).is_err());
        assert!(check_edges(&frames, 175, 176, 0).is_ok());
    }

    #[test]
    fn edge_evidence_must_come_from_a_draw_in_the_measured_window() {
        let mut before = frame(100);
        before.class = 1;
        before.n.list_edges = 2_000;
        let mut after = before;
        after.t_latch = 175;
        let cursor_only = frame(150);
        assert!(check_edges(&[], 100, 175, 2_000).is_err());
        assert!(check_edges(&[before, cursor_only, after], 100, 175, 2_000).is_err());
        assert!(check_edges(&[cursor_only], 100, 175, 0).is_ok());
    }

    #[test]
    fn partial_draws_count_the_edge_list_before_damage_filtering() {
        let mut partial = frame(125);
        partial.n.passes = 1;
        partial.n.commands = 1;
        partial.n.list_edges = 2_000;
        let cursor_only = frame(150);
        assert!(check_edges(&[partial, cursor_only], 100, 175, 2_000).is_ok());
        let mut missing = partial;
        missing.n.list_edges = 0;
        assert!(check_edges(&[partial, missing], 100, 175, 2_000).is_err());
    }

    #[test]
    fn cpu_budget_uses_the_unrounded_median_of_latched_frames() {
        let timed = |t, cpu_ns| FrameRec {
            t_built: t,
            t_recorded: t,
            t_submitted: t,
            t_committed: t,
            cpu_ns,
            ..frame(t)
        };
        let frames = [
            timed(100, 1),
            timed(125, 1_000_001),
            timed(150, 2_000_000),
            timed(200, 1),
        ];
        let stats = frame_stats(&frames, 100, 175, 25);
        assert_eq!(stats["stage_compose_cpu_ms"]["p50_ms"], 1.0);
        assert_eq!(stats["stage_compose_cpu_p50_ns"], 1_000_001);
        for missing in [vec![], vec![timed(125, 0)]] {
            assert!(frame_stats(&missing, 100, 175, 25)["stage_compose_cpu_p50_ns"].is_null());
        }
    }

    #[test]
    fn both_ends_of_a_nested_flight_can_have_a_target() {
        // The first and last targets span just under 1,200 periods, in a
        // window whose duration rounds to 1,200. Both endpoints count.
        let frames: Vec<_> = (0..=1200)
            .map(|i| frame(10_000 + i * 1000 - i / 50))
            .collect();
        assert_eq!(
            deadline_counts(&frames, 10_000, 1_210_360, 1000),
            (1201, 1201, 1201)
        );
    }

    #[test]
    fn targets_and_credits_use_the_same_half_open_window() {
        let mut frames = [
            frame(999),
            frame(1000),
            frame(1100),
            frame(1200),
            frame(1300),
        ];
        // First included latch predates the window. The last latch in the
        // window targets the next one. Neither shifts the scoring boundary.
        frames[1].late = true;
        frames[1].t_presented = 1100;
        assert_eq!(deadline_counts(&frames, 1000, 1300, 100), (3, 3, 2));
        assert_eq!(deadline_counts(&frames, 1001, 1299, 100), (2, 2, 2));
    }

    #[test]
    fn duplicate_targets_cannot_replace_a_gap_or_an_unshown_frame() {
        let mut frames = [frame(1100), frame(1100), frame(1300), frame(1400)];
        frames[2].late = true;
        frames[2].t_presented = 1400;
        frames[3].t_presented = 0;
        // Missing head, middle and tail slots. One successful target.
        assert_eq!(deadline_counts(&frames, 1000, 1600, 100), (3, 6, 1));
        assert_eq!(deadline_counts(&[], 1000, 1600, 100), (0, 6, 0));
    }

    #[test]
    fn a_nested_phase_shift_is_not_rounded_into_a_miss_at_each_gap() {
        let frames = [1000, 1151, 1200, 1351, 1400].map(frame);
        assert_eq!(deadline_counts(&frames, 1000, 1500, 100), (5, 5, 5));
    }
}
