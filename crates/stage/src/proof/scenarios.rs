//! The proof's scenarios (design: `04d` §7 P1). Each returns one JSON result.
//!
//! | Scenario | What it shows |
//! | --- | --- |
//! | `idle` | a settled scene: wake-ups per second on each thread and frames produced (must be none) |
//! | `h1-synthetic` | 1,000 Summary items with labels and 2,000 edges, all moving under the fake 120 Hz pose source, a second idle output |
//! | `pan` | a camera sweep over the same scene, at rest |
//! | `typing` | a key that makes Content re-encode one label: input-to-frame latency |

use super::procfs::{self, TaskStat};
use super::{HostChoice, Rig, RigConfig, RigReport, Rng, SceneSpec};
use crate::host::headless::HeadlessOutput;
use crate::measure::{FrameRec, InputRec, MissReason, Summary};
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
            zoom: None,
            label_px: None,
            producer: None,
            path_at: None,
            path_start: 0.0,
            small_scene: false,
        }
    }
}

fn rig_config(opts: &Options) -> RigConfig {
    let mut scene = SceneSpec { items: opts.items, edges: opts.edges, ..Default::default() };
    scene.look.body_lines = opts.body_lines;
    if let Some(z) = opts.zoom {
        scene.zoom = z;
    }
    if let Some(px) = opts.label_px {
        scene.look.label_px = px;
        scene.look.line_px = (px * 1.2).ceil();
    }
    if opts.shadows {
        scene.look.shadow = Some(([0.0, 6.0, 10.0, 0.0], crate::scene::types::premul_rgba8(0, 0, 0, 110)));
    }
    let headless_outputs = opts.headless_hz.filter(|hz| *hz > 0.0).map(|hz| {
        let mut outputs = vec![HeadlessOutput { period_ns: (1e9 / hz) as u64, ..HeadlessOutput::reference_e() }];
        if opts.second_output {
            outputs.push(HeadlessOutput::reference_l());
        }
        outputs
    });
    RigConfig {
        host: opts.host.clone(),
        scene,
        stage: StageConfig { glide: opts.glide, pack_summaries: opts.pack_summaries, text_mode: opts.text_mode, ..Default::default() },
        second_output: opts.second_output,
        validation: opts.validation,
        headless_outputs,
    }
}

fn sleep(seconds: f64) {
    std::thread::sleep(Duration::from_secs_f64(seconds.max(0.0)));
}

fn all_idle(s: &StageStatus, outputs: usize) -> bool {
    (0..outputs).all(|o| s.idle[o].load(Ordering::Relaxed))
}

/// Waits until every item in view has its summary, every glyph its raster, and every output is
/// idle and stays idle for 400 ms (the settle frames of C6.4 come 150 ms after the last change).
pub fn bring_up(rig: &Rig) -> Result<f64, String> {
    let t0 = std::time::Instant::now();
    let outputs = rig.info.outputs.len();
    let arrived = |s: &StageStatus| {
        let demanded = s.demanded.load(Ordering::Relaxed);
        demanded > 0 && s.summaries.load(Ordering::Relaxed) >= demanded && s.text_quiet.load(Ordering::Relaxed)
    };
    if !rig.wait_until(Duration::from_secs(60), arrived) {
        return Err(format!("content did not arrive: {} summaries for {} demanded", rig.status.summaries.load(Ordering::Relaxed), rig.status.demanded.load(Ordering::Relaxed)));
    }
    settle(rig, outputs)?;
    Ok(t0.elapsed().as_secs_f64() * 1e3)
}

/// Waits until the host shows what it is given: three redraws of the busy output in a row
/// reach the screen within a quarter of a second each. A window that the host compositor is
/// not showing yet fails this until it is shown; measuring before that would measure the
/// window manager.
pub fn wait_shown(rig: &mut Rig) -> Result<(), String> {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let outputs = rig.info.outputs.len();
    let mut good = 0;
    while good < 3 {
        if std::time::Instant::now() > deadline {
            return Err("the host does not show the busy output's frames (is its window visible?)".into());
        }
        let before = rig.status.shown[0].load(Ordering::Relaxed);
        rig.send(StageCtl::Redraw { output: 0 });
        good = if rig.wait_until(Duration::from_millis(250), |s| s.shown[0].load(Ordering::Relaxed) > before) { good + 1 } else { 0 };
    }
    settle(rig, outputs)
}

/// Waits for every output to be idle, with no frame for 400 ms.
pub fn settle(rig: &Rig, outputs: usize) -> Result<(), String> {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        if !rig.wait_until(Duration::from_secs(20), |s| all_idle(s, outputs) && s.text_quiet.load(Ordering::Relaxed)) {
            let s = &rig.status;
            let per: Vec<String> = (0..outputs)
                .map(|o| format!("output {o}: frames {} flips {} idle {}", s.frames[o].load(Ordering::Relaxed), s.flips[o].load(Ordering::Relaxed), s.idle[o].load(Ordering::Relaxed)))
                .collect();
            return Err(format!(
                "outputs did not become idle ({}; skipped {}, text quiet {}, submissions {})",
                per.join("; "),
                s.skipped.load(Ordering::Relaxed),
                s.text_quiet.load(Ordering::Relaxed),
                s.submissions.load(Ordering::Relaxed)
            ));
        }
        let frames: u64 = (0..outputs).map(|o| rig.status.frames[o].load(Ordering::Relaxed)).sum();
        sleep(0.4);
        let after: u64 = (0..outputs).map(|o| rig.status.frames[o].load(Ordering::Relaxed)).sum();
        if after == frames && all_idle(&rig.status, outputs) {
            return Ok(());
        }
        if std::time::Instant::now() > deadline {
            return Err("outputs kept producing frames".into());
        }
    }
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
}

fn sample(rig: &Rig) -> Sample {
    let outputs = rig.info.outputs.len();
    Sample {
        t: now_ns(),
        rig: rig.threads.iter().map(|t| (t.name.clone(), t.stats.wakes.load(Ordering::Relaxed), t.stats.work.load(Ordering::Relaxed), procfs::task(t.stats.tid.load(Ordering::Relaxed)))).collect(),
        all: procfs::tasks(),
        frames: (0..outputs).map(|o| rig.status.frames[o].load(Ordering::Relaxed)).collect(),
        submissions: rig.status.submissions.load(Ordering::Relaxed),
        txns: rig.status.txns.load(Ordering::Relaxed),
        rasters: rig.status.raster_requests.load(Ordering::Relaxed),
    }
}

fn round(v: f64, digits: i32) -> f64 {
    let k = 10f64.powi(digits);
    (v * k).round() / k
}

/// Per-thread activity between two samples.
fn thread_deltas(a: &Sample, b: &Sample) -> (Value, Value) {
    let secs = (b.t - a.t) as f64 * 1e-9;
    let mut rig = serde_json::Map::new();
    let mut rig_tids = Vec::new();
    for (ta, tb) in a.rig.iter().zip(&b.rig) {
        let (ka, kb) = (ta.3.clone().unwrap_or_default(), tb.3.clone().unwrap_or_default());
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
    // Every other thread of the process: the driver (this harness) and whatever the driver
    // stack started.
    let mut others = Vec::new();
    for tb in &b.all {
        if rig_tids.contains(&tb.tid) {
            continue;
        }
        let ta = a.all.iter().find(|t| t.tid == tb.tid).cloned().unwrap_or_default();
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

/// Statistics of the frames of one output latched in `[t0, t1)`.
fn frame_stats(frames: &[FrameRec], t0: Ns, t1: Ns, period: u64) -> Value {
    let f: Vec<&FrameRec> = frames.iter().filter(|r| r.t_latch >= t0 && r.t_latch < t1).collect();
    let due = ((t1 - t0) as f64 / period as f64).round() as u64;
    let presented = f.iter().filter(|r| r.t_presented != 0).count() as u64;
    let on_time = f.iter().filter(|r| r.t_presented != 0 && !r.late).count() as u64;
    let late: Vec<&&FrameRec> = f.iter().filter(|r| r.late).collect();
    let mut run = 0u32;
    let mut max_run = 0u32;
    for r in &f {
        run = if r.late { run + 1 } else { 0 };
        max_run = max_run.max(run);
    }
    let why = |w: MissReason| late.iter().filter(|r| r.why == w).count();
    // Largest gap between consecutive shown frames.
    let mut shown: Vec<Ns> = f.iter().filter(|r| r.t_presented != 0).map(|r| r.t_presented).collect();
    shown.sort_unstable();
    let max_gap = shown.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(0);
    let full = f.iter().filter(|r| r.class == 1).count();
    let mean = |g: &dyn Fn(&FrameRec) -> u64| if f.is_empty() { 0.0 } else { f.iter().map(|r| g(r)).sum::<u64>() as f64 / f.len() as f64 };
    json!({
        "frames_composed": f.len(),
        "frames_due": due,
        "frames_shown": presented,
        "frames_on_time": on_time,
        "share_on_time_of_due": if due > 0 { round(on_time as f64 / due as f64, 5) } else { 0.0 },
        "late": late.len(),
        "late_by_reason": { "cpu": why(MissReason::CpuLate), "gpu": why(MissReason::GpuLate), "host_or_kernel": why(MissReason::KernelLate) },
        "longest_run_of_late_frames": max_run,
        "largest_gap_between_shown_frames_ms": round(max_gap as f64 / 1e6, 3),
        "full_frames": full,
        "partial_frames": f.len() - full,
        "stage_compose_wall_ms": ms_summary(f.iter().map(|r| r.t_committed - r.t_latch).collect()),
        "stage_compose_cpu_ms": ms_summary(f.iter().map(|r| r.cpu_ns as u64).collect()),
        "stage_compose_parts_mean_ms": {
            "build": round(mean(&|r| r.t_built - r.t_latch) / 1e6, 4),
            "stage_and_record": round(mean(&|r| r.t_recorded - r.t_built) / 1e6, 4),
            "submit": round(mean(&|r| r.t_submitted - r.t_recorded) / 1e6, 4),
            "host_present": round(mean(&|r| r.t_committed - r.t_submitted) / 1e6, 4),
        },
        "gpu_ms": ms_summary(f.iter().filter(|r| r.gpu_total_ns != 0).map(|r| r.gpu_total_ns as u64).collect()),
        "fragments_per_frame_mean": round(mean(&|r| r.fragments), 0),
        // From submission to the fence: the frame's GPU time plus its wait behind other users
        // of the GPU. This, not the frame's own time, is what the lead has to cover.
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
        // How long after the vblank it was composed for a frame reached the screen: zero on a
        // display plane; whatever the host compositor adds on a nested host.
        "shown_after_target_ms": ms_summary(f.iter().filter(|r| r.t_presented != 0).map(|r| r.t_presented.saturating_sub(r.target_vblank)).collect()),
        "shown_after_target_in_periods": {
            "0": f.iter().filter(|r| r.t_presented != 0 && periods_after(r, period) == 0).count(),
            "1": f.iter().filter(|r| r.t_presented != 0 && periods_after(r, period) == 1).count(),
            "2_or_more": f.iter().filter(|r| r.t_presented != 0 && periods_after(r, period) >= 2).count(),
        },
        "gpu_done_before_target_ms": ms_summary(f.iter().filter(|r| r.t_gpu_done != 0 && r.t_gpu_done <= r.target_vblank).map(|r| r.target_vblank - r.t_gpu_done).collect()),
        "flat_governor_tier_max": f.iter().map(|r| r.tier).max().unwrap_or(0),
    })
}

fn describe(rig: &Rig, scenario: &str) -> serde_json::Map<String, Value> {
    let mut m = serde_json::Map::new();
    m.insert("scenario".into(), json!(scenario));
    m.insert("host".into(), json!(rig.info.host_name));
    if !rig.info.host_info.is_null() {
        m.insert("host_info".into(), rig.info.host_info.clone());
    }
    m.insert("device".into(), json!({ "name": rig.info.device.name, "api": rig.info.device.api_version, "timestamp_period_ns": rig.info.device.timestamp_period_ns, "queue_priority": rig.info.device.queue_priority }));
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
    if !rig.wait_until(Duration::from_secs(10), |s| s.snapshot_count.load(Ordering::Relaxed) > before) {
        return Err("no snapshot".into());
    }
    let snap = rig.status.snapshots.lock().map_err(|_| "snapshot lock".to_string())?.pop();
    let Some(crate::stage::SnapshotImage { width: w, height: h, bgra, .. }) = snap else {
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
    std::fs::write(path, serde_json::to_vec(&v).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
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
        "host": report.stage.host,
    })
}

/// `idle`: a settled scene. Every thread must stay blocked and no frame may be produced.
pub fn idle(opts: &Options) -> Result<Value, String> {
    let seconds = if opts.seconds > 0.0 { opts.seconds } else { 10.0 };
    let mut rig = Rig::start(rig_config(opts))?;
    let bring_up_ms = bring_up(&rig)?;
    wait_shown(&mut rig)?;
    let a = sample(&rig);
    sleep(seconds);
    let b = sample(&rig);
    let (threads, others) = thread_deltas(&a, &b);
    let frames: Vec<u64> = b.frames.iter().zip(&a.frames).map(|(x, y)| x - y).collect();
    let wakeups: u64 = b.rig.iter().zip(&a.rig).map(|(x, y)| x.1 - y.1).sum();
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
            "bring_up_ms": round(bring_up_ms, 1),
        }),
    );
    m.insert("criteria".into(), json!({ "idle_zero_wakeups": { "pass": wakeups == 0, "measured_wakeups": wakeups }, "idle_no_frames": { "pass": frames.iter().all(|&f| f == 0) && b.submissions == a.submissions } }));
    m.insert("totals".into(), tail(&report));
    Ok(Value::Object(m))
}

/// The moving scene of H1, measured over a window.
fn run_window(scenario: &str, opts: &Options, default_seconds: f64, start: impl FnOnce(&mut Rig), stop: impl FnOnce(&mut Rig), notes: Value) -> Result<Value, String> {
    let seconds = if opts.seconds > 0.0 { opts.seconds } else { default_seconds };
    let mut rig = Rig::start(rig_config(opts))?;
    let bring_up_ms = bring_up(&rig)?;
    wait_shown(&mut rig)?;
    let period = rig.info.outputs[0].period_ns;
    let outputs = rig.info.outputs.len();
    start(&mut rig);
    let mut producer = match opts.producer {
        Some(slow) => Some(Producer::start(&mut rig, slow)?),
        None => None,
    };
    // Warm-up: the lead estimators fill their windows and the first full frame is behind us.
    drive(&mut rig, &mut producer, 2.0);
    let a = sample(&rig);
    let p0 = producer.as_ref().map(|p| (p.committed, p.skipped));
    drive(&mut rig, &mut producer, seconds);
    let b = sample(&rig);
    let p1 = producer.as_ref().map(|p| (p.committed, p.skipped));
    stop(&mut rig);
    drop(producer);
    let settled = settle(&rig, outputs).is_ok();
    let (threads, others) = thread_deltas(&a, &b);
    let idle_frames: Vec<u64> = (1..outputs).map(|o| b.frames[o] - a.frames[o]).collect();
    let mut m = describe(&rig, scenario);
    let glide = opts.glide;
    let packed = opts.pack_summaries;
    let report = finish(rig, opts)?;
    let stats = frame_stats(&report.stage.frames[0], a.t, b.t, period);
    let share = stats["share_on_time_of_due"].as_f64().unwrap_or(0.0);
    let cpu_p95 = stats["stage_compose_wall_ms"]["p95_ms"].as_f64().unwrap_or(0.0);
    let cpu_mean = stats["stage_compose_wall_ms"]["mean_ms"].as_f64().unwrap_or(0.0);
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
            "settled_afterwards": settled,
            "glide_policy": format!("{glide:?}"),
            "summaries_packed": packed,
            "text_mode": format!("{:?}", opts.text_mode),
            "body_lines": opts.body_lines,
            "bring_up_ms": round(bring_up_ms, 1),
            "producer": match (opts.producer, p0, p1) {
                (Some(slow), Some(a), Some(b)) => json!({ "slow": slow, "frames_committed": b.0 - a.0, "frames_skipped_no_free_buffer": b.1 - a.1, "size": [PRODUCER_W, PRODUCER_H], "extra_clears": if slow { PRODUCER_SLOW_CLEARS } else { 0 } }),
                _ => Value::Null,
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
    next: std::time::Instant,
    frame: u64,
    committed: u64,
    skipped: u64,
}

impl Producer {
    fn start(rig: &mut Rig, slow: bool) -> Result<Producer, String> {
        use crate::stage::proto::SurfaceCtl;
        let p = crate::gpu::producer::SyntheticProducer::new(PRODUCER_W, PRODUCER_H, 3).map_err(|e| format!("producer: {e}"))?;
        for i in 0..p.buffers() {
            let (tx, rx) = std::sync::mpsc::channel();
            rig.send(StageCtl::Surface(SurfaceCtl::ImportDmabuf { buffer: i as u64 + 1, desc: p.desc(i).map_err(|e| e.to_string())?, reply: Some(tx) }));
            rx.recv_timeout(Duration::from_secs(5)).map_err(|_| "no import reply")?.map_err(|e| format!("import: {e}"))?;
        }
        // At the view's zoom the window shows its buffer 1:1, a quarter of the view right of centre.
        let info = rig.info.clone();
        let size = [PRODUCER_W as f32 / info.zoom as f32, PRODUCER_H as f32 / info.zoom as f32];
        let x = info.centre[0] + 0.25 * info.outputs[0].width as f64 / info.zoom;
        let (tx, rx) = std::sync::mpsc::channel();
        rig.send(StageCtl::Surface(SurfaceCtl::MapWindow {
            workspace: 0,
            pose: crate::shell::placements::Pose::flat(x, info.centre[1]),
            size,
            tree: vec![crate::surfaces::TreeSurface { surface: 1, offset: [0.0, 0.0], size }],
            reply: tx,
        }));
        rx.recv_timeout(Duration::from_secs(5)).map_err(|_| "no map reply")?.ok_or("window not mapped")?;
        Ok(Producer { free: (0..p.buffers()).collect(), p, slow, next: std::time::Instant::now(), frame: 0, committed: 0, skipped: 0 })
    }

    /// One period: take back released buffers, render and commit the next frame if one is free.
    fn tick(&mut self, rig: &mut Rig) {
        use crate::stage::proto::SurfaceCtl;
        use crate::surfaces::{Attach, Commit, SurfaceEvent};
        if let Ok(mut ev) = rig.status.surface_events.lock() {
            for e in ev.drain(..) {
                if let SurfaceEvent::Release { buffer } = e {
                    self.free.push_back(buffer as usize - 1);
                }
            }
        }
        let Some(i) = self.free.pop_front() else {
            self.skipped += 1;
            return;
        };
        self.frame += 1;
        let k = self.frame as f32;
        let colour = [0.2 + 0.2 * (k * 0.05).sin().abs(), 0.25, 0.35, 1.0];
        let at = [((self.frame * 4) % (PRODUCER_W as u64 - 64)) as u32, ((self.frame * 2) % (PRODUCER_H as u64 - 64)) as u32];
        let extra = if self.slow { PRODUCER_SLOW_CLEARS } else { 0 };
        match self.p.render(i, colour, [1.0, 0.8, 0.2, 1.0], at, extra) {
            Ok(ready) => {
                rig.send(StageCtl::Surface(SurfaceCtl::Commit { surface: 1, commit: Commit { serial: self.frame, attach: Attach::Buffer(i as u64 + 1), damage: vec![[0, 0, PRODUCER_W as i32, PRODUCER_H as i32]], ready: Some(ready), wants_frame: true, wants_feedback: false } }));
                self.committed += 1;
            }
            Err(_) => {
                self.free.push_back(i);
                self.skipped += 1;
            }
        }
    }
}

/// Lets `seconds` pass, driving the synthetic program at 60 Hz when there is one.
fn drive(rig: &mut Rig, producer: &mut Option<Producer>, seconds: f64) {
    let Some(p) = producer.as_mut() else {
        sleep(seconds);
        return;
    };
    let end = std::time::Instant::now() + Duration::from_secs_f64(seconds);
    let period = Duration::from_nanos(16_666_667);
    while std::time::Instant::now() < end {
        p.tick(rig);
        p.next += period;
        let now = std::time::Instant::now();
        if p.next > now {
            std::thread::sleep(p.next - now);
        } else {
            p.next = now;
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
            rig.wait_until(Duration::from_secs(5), |s| s.dyn_awake.load(Ordering::Relaxed));
        },
        |rig| rig.send(StageCtl::Dynamics { awake: false }),
        json!("Poses come from a closed-form source, not a rigid-body step: the Dynamics CPU figure is not the physics cost."),
    )
}

/// `pan`: a camera sweep over the settled scene.
pub fn pan(opts: &Options) -> Result<Value, String> {
    run_window(
        "pan",
        opts,
        20.0,
        |rig| {
            // 600 device px per second, back and forth across 80 % of the view's width.
            let info = rig.info.clone();
            let width_units = info.outputs[0].width as f64 / info.zoom;
            let (x0, x1) = (info.centre[0] - 0.4 * width_units, info.centre[0] + 0.4 * width_units);
            rig.send(StageCtl::Sweep { view: info.view, x0, x1, speed: 600.0 / info.zoom });
        },
        |rig| {
            let view = rig.info.view;
            rig.send(StageCtl::SweepStop { view });
        },
        json!("Camera sweep at 600 device px per second; the camera is quantised to device pixels, so text stays on the exact atlas."),
    )
}

/// `typing`: each key makes Content re-encode one label; the frame that shows it is a partial
/// redraw. Reports input-to-frame latency.
pub fn typing(opts: &Options) -> Result<Value, String> {
    let seconds = if opts.seconds > 0.0 { opts.seconds } else { 20.0 };
    let mut rig = Rig::start(rig_config(opts))?;
    let bring_up_ms = bring_up(&rig)?;
    wait_shown(&mut rig)?;
    let period = rig.info.outputs[0].period_ns;
    let outputs = rig.info.outputs.len();
    let focus = rig.info.focus_item;
    rig.send(StageCtl::Focus { item: focus });

    // Warm-up: type every character once, so that its glyph is rastered before latency is
    // measured (a first-use raster costs one more frame; it is reported, not hidden).
    let alphabet: Vec<char> = "abcdefghijklmnopqrstuvwxyz0123456789".chars().collect();
    for &ch in &alphabet {
        rig.send(StageCtl::Key { code: ch as u32, t_dev: now_ns() });
        sleep(0.03);
    }
    rig.wait_until(Duration::from_secs(5), |s| s.text_quiet.load(Ordering::Relaxed));
    settle(&rig, outputs)?;
    let warm = alphabet.len() as u64;

    let a = sample(&rig);
    // Keys at random phases of the refresh cycle: 40 … 125 ms apart.
    let mut rng = Rng(0xC0FF_EE00_1234_5678);
    let mut sent = 0u64;
    let deadline = std::time::Instant::now() + Duration::from_secs_f64(seconds);
    while std::time::Instant::now() < deadline {
        sleep(0.040 + 0.085 * rng.unit() as f64);
        let ch = alphabet[(rng.next_u32() % alphabet.len() as u32) as usize];
        rig.send(StageCtl::Key { code: ch as u32, t_dev: now_ns() });
        sent += 1;
    }
    settle(&rig, outputs)?;
    let b = sample(&rig);
    let (threads, _) = thread_deltas(&a, &b);
    let idle_frames: Vec<u64> = (1..outputs).map(|o| b.frames[o] - a.frames[o]).collect();
    let mut m = describe(&rig, "typing");
    let host_is_nested = rig.info.host_name == "nested";
    let report = finish(rig, opts)?;

    let inputs: Vec<&InputRec> = report.stage.inputs.iter().filter(|r| r.seq > warm).collect();
    let answered: Vec<&&InputRec> = inputs.iter().filter(|r| r.t_completed != 0 && r.t_flip != 0).collect();
    let completed: Vec<u64> = answered.iter().map(|r| r.t_completed.saturating_sub(r.t_dev)).collect();
    let scanout: Vec<u64> = answered.iter().map(|r| r.t_flip.saturating_sub(r.t_dev)).collect();
    let routed: Vec<u64> = inputs.iter().map(|r| r.t_routed.saturating_sub(r.t_dev)).collect();
    let scan = Summary::of(scanout.clone());
    let p = period as f64 / 1e6;
    // The frames that answered the keys.
    let serials: Vec<u64> = answered.iter().map(|r| r.frame).collect();
    let frames: Vec<&FrameRec> = report.stage.frames[0].iter().filter(|r| serials.contains(&r.serial)).collect();
    let partial = frames.iter().filter(|r| r.class == 0).count();
    let turn_ns: Vec<u64> = report.content.turns.iter().filter(|t| t.covers_input > warm && t.n.items_encoded > 0).map(|t| t.t_commit.saturating_sub(t.t_begin)).collect();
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
            "could_not_observe": not_observed,
            "bring_up_ms": round(bring_up_ms, 1),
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

/// `zoom`: H3's zoom (`04d` §3) over the settled H1 scene: from the overview into the card at
/// the centre in 16 wheel steps of ×1.2 (0.164 → 3.0) 80 ms apart, rest until the text is exact,
/// and back out the same way; repeated for the window. Reports the frames of the window and, per
/// zoom in, the time from the last step to rest ("sharp at rest", budget about 190 ms).
pub fn zoom(opts: &Options) -> Result<Value, String> {
    let seconds = if opts.seconds > 0.0 { opts.seconds } else { 20.0 };
    let mut rig = Rig::start(rig_config(opts))?;
    let bring_up_ms = bring_up(&rig)?;
    wait_shown(&mut rig)?;
    let period = rig.info.outputs[0].period_ns;
    let outputs = rig.info.outputs.len();
    let info = rig.info.clone();
    let step = |rig: &mut Rig, k: i32| rig.send(StageCtl::Camera { view: info.view, centre: info.centre, zoom: info.zoom * 1.2f64.powi(k) });
    // Warm-up: one zoom in and out, so that the ladder buckets exist (their first use is the
    // design's "first zoom" and is reported by the warm-up, not the window).
    for k in (1..=16).chain((0..16).rev()) {
        step(&mut rig, k);
        sleep(0.08);
    }
    settle(&rig, outputs)?;
    let a = sample(&rig);
    // Per zoom in: the last step, and the moment the scene was found at rest.
    let mut zooms: Vec<(Ns, Ns)> = Vec::new();
    let deadline = std::time::Instant::now() + Duration::from_secs_f64(seconds);
    while std::time::Instant::now() < deadline {
        for k in 1..=16 {
            step(&mut rig, k);
            sleep(0.08);
        }
        let t_last = now_ns();
        settle(&rig, outputs)?;
        zooms.push((t_last, now_ns()));
        for k in (0..16).rev() {
            step(&mut rig, k);
            sleep(0.08);
        }
        settle(&rig, outputs)?;
    }
    let b = sample(&rig);
    let (threads, _) = thread_deltas(&a, &b);
    let mut m = describe(&rig, "zoom");
    let report = finish(rig, opts)?;
    let stats = frame_stats(&report.stage.frames[0], a.t, b.t, period);
    let share = stats["share_on_time_of_due"].as_f64().unwrap_or(0.0);
    // The last frame composed after the last step is the one that shows the text at rest.
    let to_rest_ms: Vec<f64> = zooms
        .iter()
        .map(|&(t_last, t_found)| {
            let last = report.stage.frames[0].iter().filter(|r| r.t_latch >= t_last && r.t_latch < t_found).map(|r| r.t_committed).max().unwrap_or(t_last);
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
            "bring_up_ms": round(bring_up_ms, 1),
            "notes": "Steps are camera jumps of ×1.2, not animated wheel glides; the window counts frames while zooming and while resting.",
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

/// Runs a scenario by name.
pub fn run(name: &str, opts: &Options) -> Result<Value, String> {
    match name {
        "idle" => idle(opts),
        "h1-synthetic" => h1_synthetic(opts),
        "pan" => pan(opts),
        "typing" => typing(opts),
        "h2" => h2(opts),
        "zoom" => zoom(opts),
        other => Err(format!("unknown scenario {other:?}; expected idle, h1-synthetic, pan, typing, zoom or h2")),
    }
}

/// `h2`: the H2 workload (`04d` §2, P4): the World workstream's H2 scene in a spatial view on
/// the reference output E, its 30 slabs as faces, the scripted 60 s fly-through looping. The
/// splat cloud is not drawn yet (its `over` pass is a later step), so the cloud is built small.
/// Reports the frames of the measured window, the governor's tiers and the longest run of late
/// frames (the gate: ≥ 97 % on time, never two late frames in a row).
pub fn h2(opts: &Options) -> Result<Value, String> {
    use crate::proof::device::spawn_headless;
    let hz = opts.headless_hz.unwrap_or(60.0);
    let period = (1e9 / hz).round() as u64;
    let mut out = crate::host::headless::HeadlessOutput::reference_e();
    out.period_ns = period;
    let (stage_ends, content, _dynamics) = lince_wire::channels().map_err(|e| e.to_string())?;
    std::mem::forget(content);
    let scene_opts = if opts.small_scene { lince_world::fixture::H2Options::small() } else { lince_world::fixture::H2Options { splats: 40_000, ..Default::default() } };
    let (path_at, path_start) = (opts.path_at, opts.path_start);
    let t_build = std::time::Instant::now();
    let (mut stage, _grants, built) = spawn_headless(vec![out], crate::stage::StageConfig::default(), stage_ends, move |s| {
        let b = crate::proof::h2::build(s, 0, &scene_opts);
        match path_at {
            Some(t) => s.set_spatial_camera(b.view, b.path.camera(t as f32, crate::proof::h2::FOV_Y, 1920.0 / 1080.0)),
            None => s.fly_from(b.view, Some(b.path.clone()), path_start),
        }
        b
    })?;
    let build_s = t_build.elapsed().as_secs_f64();
    // Warm up: the world's meshes upload over the first frames.
    std::thread::sleep(Duration::from_secs(3));
    let t0 = now_ns();
    std::thread::sleep(Duration::from_secs_f64(opts.seconds.max(1.0)));
    let t1 = now_ns();
    if let Some(path) = &opts.dump {
        let bgra = stage.snapshot(0).ok_or("no snapshot")?;
        let mut ppm = b"P6\n1920 1080\n255\n".to_vec();
        for px in bgra.as_chunks::<4>().0 {
            ppm.extend_from_slice(&[px[2], px[1], px[0]]);
        }
        std::fs::write(path, ppm).map_err(|e| e.to_string())?;
    }
    let report = stage.stop()?;
    if let Some(path) = &opts.records {
        let v = json!({ "frames": report.frames, "inputs": report.inputs });
        std::fs::write(path, serde_json::to_vec(&v).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    }
    let frames = &report.frames[0];
    let window: Vec<&FrameRec> = frames.iter().filter(|r| r.t_latch >= t0 && r.t_latch < t1).collect();
    let mut tiers = [0u32; 5];
    for r in &window {
        tiers[(r.tier as usize).min(4)] += 1;
    }
    Ok(json!({
        "scenario": "h2",
        "host": "headless",
        "output": { "width": 1920, "height": 1080, "hz": hz },
        "faces": built.faces.len(),
        "scene_build_s": round(build_s, 2),
        "measured_s": round((t1 - t0) as f64 / 1e9, 2),
        "frames": frame_stats(frames, t0, t1, period),
        "spatial_tiers": tiers,
        "queue_priority": report.queue_priority,
        "counters": report.counters,
    }))
}
