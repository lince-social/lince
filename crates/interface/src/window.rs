//! The first window: the canvas with the relation view from the backend, in a window inside the
//! host compositor (Niri), with scripted pan, zoom and drag, and the frames measured.
//!
//! The relation view is the saved scene's relation Area, declared to Content as a Protein Area:
//! its cards are the Stage's graph cards, settled in Dynamics before they are shown, laid out by
//! the graph layout, the links drawn as arrows, as the product shows them (P-27).
//!
//! Threads (`05n` §1): the Stage (the nested host, all GPU submission; with `--compositor` the
//! Compositor in its loop), Content (its own loop over the wire rings and the bus), Dynamics, the
//! Stage's raster worker, the journal (the Stage saves the user's changes through it, J-21), the
//! Cell's runtime with the adapter, and the AccessKit adapter thread. H3's pan, zoom and drag and
//! H1's held card go through the Stage's pointer input (hit testing, gestures).

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use lince_content::bus::{BusEnds, FieldCatalogue, access_ring, bus_ring};
use lince_content::content::Content;
use lince_content::reactive::RtExt;
use lince_journal::{Journal, Options};
use lince_scene::{Batch, BatchSink, Pid, SceneOp};
use lince_stage::gpu::{DeviceConfig, Gpu};
use lince_stage::host::nested::{NestedHost, NestedOptions};
use lince_stage::measure::FrameRec;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::{Stage, StageConfig, StageLinks, StageStatus};
use lince_stage::standin::raster::{self, RasterLinks};
use lince_stage::text::raster::{RasterDone, RasterRequest};
use lince_wire::{Ns, ThreadStats, Wake, mailbox};

use crate::access::Access;
use crate::adapter;
use crate::adapter::rows::Interner;
use crate::backend::Backend;
use crate::bus::Request;
use crate::config::{Config, WindowOptions};
use crate::{fields, programs};

/// One scripted interaction and when it ran.
struct Phase {
    name: &'static str,
    start: lince_wire::Ns,
    end: lince_wire::Ns,
}

fn ms(ns: u64) -> f64 {
    ns as f64 / 1e6
}

fn quantiles(mut v: Vec<f64>) -> serde_json::Value {
    if v.is_empty() {
        return serde_json::Value::Null;
    }
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v[((v.len() - 1) as f64 * q).round() as usize];
    serde_json::json!({ "p50": at(0.5), "p95": at(0.95), "p99": at(0.99), "max": at(1.0) })
}

/// Latch to flip at least this long with nothing presented: the nested host's timeout for a frame
/// the host compositor never acknowledged (its window was not being shown).
const HIDDEN_FLIP_NS: u64 = 900_000_000;

/// The frames of `phase` the host compositor never showed (P-34): a phase with any measured
/// nothing about its frames, and the measuring script runs it again.
fn hidden_frames(frames: &[FrameRec], phase: &Phase) -> usize {
    frames.iter().filter(|r| r.t_latch >= phase.start && r.t_latch <= phase.end && r.t_presented == 0 && r.t_flip.saturating_sub(r.t_latch) >= HIDDEN_FLIP_NS).count()
}

/// Frames of one phase: how many, how many on time (over frames, and over the vblanks of the
/// phase as the Stage counts it, stage D-34), Stage CPU and GPU time.
fn phase_record(frames: &[FrameRec], overruns: &[lince_stage::watchdog::Overrun], phase: &Phase, period_ns: u64) -> serde_json::Value {
    let over: Vec<&lince_stage::watchdog::Overrun> = overruns.iter().filter(|o| o.since >= phase.start && o.since <= phase.end).collect();
    let f: Vec<&FrameRec> = frames.iter().filter(|r| r.t_latch >= phase.start && r.t_latch <= phase.end).collect();
    let presented = f.iter().filter(|r| r.t_presented != 0).count();
    let late = f.iter().filter(|r| r.late).count();
    let mut longest_late_run = 0;
    let mut run = 0;
    for r in &f {
        run = if r.late { run + 1 } else { 0 };
        longest_late_run = longest_late_run.max(run);
    }
    let vblanks = (phase.end - phase.start) / period_ns.max(1);
    let on_time = f.iter().filter(|r| r.t_presented != 0 && !r.late).count();
    let hidden = hidden_frames(frames, phase);
    serde_json::json!({
        "phase": phase.name,
        // Frames the host never showed (the window hidden): the phase is void (P-34).
        "hidden_frames": hidden,
        "void": hidden > 0,
        "seconds": ms(phase.end - phase.start) / 1e3,
        "vblanks": vblanks,
        "on_time_over_vblanks": if vblanks == 0 { 0.0 } else { on_time as f64 / vblanks as f64 },
        "frames": f.len(),
        "presented": presented,
        "late": late,
        "on_time_share": if f.is_empty() { 0.0 } else { (f.len() - late) as f64 / f.len() as f64 },
        "longest_late_run": longest_late_run,
        "stage_cpu_ms": quantiles(f.iter().map(|r| r.cpu_ns as f64 / 1e6).collect()),
        "gpu_ms": quantiles(f.iter().map(|r| r.gpu_total_ns as f64 / 1e6).collect()),
        "latch_to_presented_ms": quantiles(f.iter().filter(|r| r.t_presented > r.t_latch).map(|r| ms(r.t_presented - r.t_latch)).collect()),
        // Ours, then the host's: latch to the flip (our CPU and GPU work, the swap), and the flip
        // to presentation (a nested host's own frame in its compositor).
        "latch_to_flip_ms": quantiles(f.iter().filter(|r| r.t_flip > r.t_latch).map(|r| ms(r.t_flip - r.t_latch)).collect()),
        "flip_to_presented_ms": quantiles(f.iter().filter(|r| r.t_presented > r.t_flip && r.t_flip != 0).map(|r| ms(r.t_presented - r.t_flip)).collect()),
        // Back to back, the interval between frames is their cost (the headroom is the period
        // minus it).
        "frame_interval_ms": quantiles(f.windows(2).filter(|w| w[1].t_latch > w[0].t_latch).map(|w| ms(w[1].t_latch - w[0].t_latch)).collect()),
        "overruns": over.len(),
        "overruns_long": over.iter().filter(|o| o.long).count(),
        "overrun_worst_ms": over.iter().map(|o| o.seen_ns as f64 / 1e6).fold(0.0f64, f64::max),
    })
}

/// The run second by second from `t0` (the process's start): the Stage's frames (latched in the
/// second: how many, late ones by their cause, the Stage thread's compose CPU, latch to
/// presentation at worst), the watchdog's overruns, and the glue's events of the programs' busiest
/// surface (a video player's video: commits, new buffers, releases, frame callbacks answered; the
/// buffers lince-interface held at the second's end and the longest it held one released in it; each
/// new buffer's commit to the presentation of the first frame latched after it, median and worst).
/// What tells whether a program lost frames because lince-interface was late or held its buffers.
fn timeline(frames: &[FrameRec], overruns: &[lince_stage::watchdog::Overrun], glue: Option<&programs::GlueEvents>, t0: Ns) -> serde_json::Value {
    const S: u64 = 1_000_000_000;
    let busiest = glue.and_then(programs::GlueEvents::busiest);
    let end = frames.iter().map(|r| r.t_latch).max().unwrap_or(t0).max(glue.and_then(|g| g.commits.last().map(|c| c.0)).unwrap_or(t0));
    let secs = (end.saturating_sub(t0) / S + 1).min(3_600);
    let in_sec = |t: Ns, k: u64| t >= t0 + k * S && t < t0 + (k + 1) * S;
    // Frames by latch, for each commit's first frame latched after it.
    let mut by_latch: Vec<&FrameRec> = frames.iter().filter(|r| r.t_latch != 0).collect();
    by_latch.sort_unstable_by_key(|r| r.t_latch);
    let quant = |mut v: Vec<f64>| -> (Option<f64>, Option<f64>) {
        if v.is_empty() {
            return (None, None);
        }
        v.sort_by(f64::total_cmp);
        (Some((v[v.len() / 2] * 100.0).round() / 100.0), v.last().map(|x| (x * 100.0).round() / 100.0))
    };
    let rows: Vec<serde_json::Value> = (0..secs)
        .map(|k| {
            let f: Vec<&FrameRec> = frames.iter().filter(|r| in_sec(r.t_latch, k)).collect();
            let mut why: std::collections::BTreeMap<String, u32> = std::collections::BTreeMap::new();
            for r in f.iter().filter(|r| r.late) {
                *why.entry(format!("{:?}", r.why)).or_default() += 1;
            }
            let mut row = serde_json::json!({
                "s": k,
                "frames": f.len(),
                "late": f.iter().filter(|r| r.late).count(),
                "why": why,
                "stage_cpu_ms": (f.iter().map(|r| f64::from(r.cpu_ns)).sum::<f64>() / 1e4).round() / 100.0,
                "latch_to_presented_max_ms": f.iter().filter(|r| r.t_presented > r.t_latch).map(|r| ms(r.t_presented - r.t_latch)).fold(None, |a: Option<f64>, x| Some(a.map_or(x, |a| a.max(x)))),
                "overruns": overruns.iter().filter(|o| in_sec(o.since, k)).count(),
            });
            if let (Some(g), Some(sf)) = (glue, busiest) {
                let edge = t0 + (k + 1) * S;
                let commits: Vec<&(u64, u64, Option<u64>)> = g.commits.iter().filter(|c| c.1 == sf && in_sec(c.0, k)).collect();
                let rel = || g.releases.iter().filter(move |r| r.0 == sf);
                let held = rel().filter(|r| r.2 < edge && r.3 >= edge).count() + g.attached.values().filter(|&&(s, a)| s == sf && a < edge).count();
                let hold = rel().filter(|r| in_sec(r.3, k)).map(|r| ms(r.3 - r.2)).fold(None, |a: Option<f64>, x| Some(a.map_or(x, |a| a.max(x))));
                let to_present = commits
                    .iter()
                    .filter(|c| c.2.is_some())
                    .filter_map(|c| {
                        let i = by_latch.partition_point(|r| r.t_latch < c.0);
                        by_latch[i..].iter().find(|r| r.t_presented != 0).map(|r| ms(r.t_presented.saturating_sub(c.0)))
                    })
                    .collect();
                let (p50, max) = quant(to_present);
                let o = row.as_object_mut().expect("an object");
                o.insert("commits".into(), commits.len().into());
                o.insert("buffers".into(), commits.iter().filter(|c| c.2.is_some()).count().into());
                o.insert("releases".into(), rel().filter(|r| in_sec(r.3, k)).count().into());
                o.insert("dones".into(), g.dones.iter().filter(|d| d.1 == sf && in_sec(d.0, k)).count().into());
                o.insert("held_at_end".into(), held.into());
                o.insert("hold_max_ms".into(), hold.into());
                o.insert("commit_to_presented_p50_ms".into(), p50.into());
                o.insert("commit_to_presented_max_ms".into(), max.into());
            }
            row
        })
        .collect();
    serde_json::Value::Array(rows)
}

/// The busiest program surface frame by frame (a video player's video): for each frame callback
/// answered, its time (ms from `t0`) and the vblank of the latch that answered it (the frames'
/// count of periods from `t0`), the next new buffer's arrival after it (ms), how long before the
/// next latch after the callback that buffer arrived (ms; negative: it missed that latch), the
/// vblank of the first latch after the buffer, and when the buffer before it was released,
/// relative to the buffer's arrival (ms). Rows `[t, vblank, gap, lead, latched, prev_release]`.
fn video_trace(frames: &[FrameRec], glue: Option<&programs::GlueEvents>, t0: Ns, period_ns: u64) -> serde_json::Value {
    let (Some(g), Some(sf)) = (glue, glue.and_then(programs::GlueEvents::busiest)) else {
        return serde_json::Value::Null;
    };
    let mut latches: Vec<(Ns, Ns)> = frames.iter().filter(|r| r.t_latch != 0).map(|r| (r.t_latch, r.target_vblank)).collect();
    latches.sort_unstable();
    let vblank = |t: Ns| (t.saturating_sub(t0) as f64 / period_ns.max(1) as f64).round() as i64;
    let at = |t: Ns| (ms(t.saturating_sub(t0)) * 100.0).round() / 100.0;
    let buffers: Vec<(Ns, u64)> = g.commits.iter().filter(|c| c.1 == sf).filter_map(|c| c.2.map(|b| (c.0, b))).collect();
    let released: HashMap<(u64, Ns), Ns> = g.releases.iter().filter(|r| r.0 == sf).map(|r| ((r.1, r.2), r.3)).collect();
    let rows: Vec<serde_json::Value> = g
        .dones
        .iter()
        .filter(|d| d.1 == sf)
        .map(|&(td, _)| {
            // The latch that answered it: the last one at or before it.
            let li = latches.partition_point(|l| l.0 <= td);
            let answered = li.checked_sub(1).map(|i| vblank(latches[i].1));
            let next_latch = latches.get(li).map(|l| l.0);
            let bi = buffers.partition_point(|b| b.0 < td);
            let (gap, lead, latched, prev) = match buffers.get(bi) {
                Some(&(tc, _)) => {
                    let lead = next_latch.map(|l| ((l as f64 - tc as f64) / 1e4).round() / 100.0);
                    let latched = latches.get(latches.partition_point(|l| l.0 < tc)).map(|l| vblank(l.1));
                    let prev = bi.checked_sub(1).and_then(|i| released.get(&(buffers[i].1, buffers[i].0))).map(|&r| ((r as f64 - tc as f64) / 1e4).round() / 100.0);
                    (Some(((tc - td) as f64 / 1e4).round() / 100.0), lead, latched, prev)
                }
                None => (None, None, None, None),
            };
            serde_json::json!([at(td), answered, gap, lead, latched, prev])
        })
        .collect();
    serde_json::json!({ "surface": sf, "fields": ["t_ms", "answered_vblank", "gap_ms", "lead_ms", "latched_vblank", "prev_release_ms"], "rows": rows })
}

/// A position along a back-and-forth sweep: from 0 out to +`amp`, back through 0 to −`amp`,
/// and again, at `speed` per second.
fn triangle(t: f64, speed: f64, amp: f64) -> f64 {
    let p = (t * speed).rem_euclid(4.0 * amp);
    if p < amp {
        p
    } else if p < 3.0 * amp {
        2.0 * amp - p
    } else {
        p - 4.0 * amp
    }
}

/// A card's box: its centre and size, world units.
type CardBox = ([f64; 2], [f32; 2]);

/// The window's output, for pointer positions: device px and the output's scale.
struct Screen {
    size: [u32; 2],
    scale: f32,
}

impl Screen {
    fn centre(&self) -> [f64; 2] {
        [f64::from(self.size[0]) / 2.0, f64::from(self.size[1]) / 2.0]
    }

    fn px_per_unit(&self, zoom: f64) -> f64 {
        zoom * f64::from(self.scale)
    }

    fn to_screen(&self, world: [f64; 2], camera: [f64; 2], zoom: f64) -> [f64; 2] {
        let c = self.centre();
        [c[0] + (world[0] - camera[0]) * self.px_per_unit(zoom), c[1] + (world[1] - camera[1]) * self.px_per_unit(zoom)]
    }

    fn to_world(&self, px: [f64; 2], camera: [f64; 2], zoom: f64) -> [f64; 2] {
        let c = self.centre();
        [camera[0] + (px[0] - c[0]) / self.px_per_unit(zoom), camera[1] + (px[1] - c[1]) / self.px_per_unit(zoom)]
    }

    /// A point on screen over no card (the background: a press there pans), nearest the centre.
    fn background(&self, cards: &[CardBox], camera: [f64; 2], zoom: f64) -> Option<[f64; 2]> {
        let clear = |w: [f64; 2]| cards.iter().all(|(p, n)| (w[0] - p[0]).abs() > f64::from(n[0]) / 2.0 + 8.0 || (w[1] - p[1]).abs() > f64::from(n[1]) / 2.0 + 8.0);
        let c = self.centre();
        for r in 0..60 {
            for k in 0..(8 * r).max(1) {
                let a = k as f64 / (8 * r).max(1) as f64 * std::f64::consts::TAU;
                let px = [c[0] + a.cos() * r as f64 * 10.0, c[1] + a.sin() * r as f64 * 10.0];
                if px[0] < 20.0 || px[1] < 20.0 || px[0] > f64::from(self.size[0]) - 20.0 || px[1] > f64::from(self.size[1]) - 20.0 {
                    continue;
                }
                if clear(self.to_world(px, camera, zoom)) {
                    return Some(px);
                }
            }
        }
        None
    }

    /// The screen centre of the card whose centre is nearest `aim`.
    fn card_near(&self, cards: &[CardBox], camera: [f64; 2], zoom: f64, aim: [f64; 2]) -> Option<[f64; 2]> {
        cards.iter().map(|(p, _)| self.to_screen(*p, camera, zoom)).min_by(|a, b| {
            let d = |p: &[f64; 2]| (p[0] - aim[0]).powi(2) + (p[1] - aim[1]).powi(2);
            d(a).total_cmp(&d(b))
        })
    }
}

/// Each wheel step: the first frame latched at or after it was sent — its latency to
/// presentation and whether it was late — with quantiles over the steps.
fn zoom_steps(frames: &[FrameRec], sent: &[lince_wire::Ns]) -> serde_json::Value {
    let steps: Vec<(f64, bool)> = sent
        .iter()
        .filter_map(|t| frames.iter().filter(|r| r.t_latch >= *t && r.t_presented != 0).min_by_key(|r| r.t_latch).map(|r| (ms(r.t_presented - *t), r.late)))
        .collect();
    serde_json::json!({
        "steps": sent.len(),
        "shown": steps.len(),
        "late": steps.iter().filter(|(_, late)| *late).count(),
        "latency_ms": quantiles(steps.iter().map(|(l, _)| *l).collect()),
    })
}

/// The journal's sender as the Stage's sink (J-21): a member placement the Stage makes names its
/// Record by row key only; the uid comes from the adapter's key → uid map.
struct SceneSink {
    tx: lince_journal::Sender,
    uids: Arc<Mutex<Interner>>,
    /// Batches the Stage handed over (the elements' check waits for its move's).
    pushed: Arc<AtomicU64>,
}

/// Content's requests for the backend until the adapter runs: held, then sent in order when it
/// starts (P-32: Content starts with the saved scene, before the Cell has opened).
#[derive(Default)]
struct Held {
    tx: Option<tokio::sync::mpsc::UnboundedSender<Request>>,
    queued: Vec<Request>,
}

impl Held {
    fn send(&mut self, r: Request) {
        match &self.tx {
            Some(tx) => {
                let _ = tx.send(r);
            }
            None => self.queued.push(r),
        }
    }

    /// The adapter runs: what waited goes first, in order; from now on requests go straight to it.
    fn connect(&mut self, tx: tokio::sync::mpsc::UnboundedSender<Request>) {
        for r in self.queued.drain(..) {
            let _ = tx.send(r);
        }
        self.tx = Some(tx);
    }
}

/// Fills the Record uid of each new member placement in `batch` that names none, from `uids`.
fn fill_member_records(batch: &mut Batch, uids: &Mutex<Interner>) {
    for op in &mut batch.ops {
        if let SceneOp::AddPlacement(np) = op
            && let lince_scene::Content::Member { key, record, .. } = &mut np.placement.content
            && record.is_empty()
            && let Some(uid) = uids.lock().ok().and_then(|i| i.uid(*key).cloned())
        {
            *record = uid;
        }
    }
}

impl BatchSink for SceneSink {
    fn push(&mut self, mut batch: Batch) {
        fill_member_records(&mut batch, &self.uids);
        // A scene document's linked canvas item, when one is moved (`scene_doc::bridge`).
        crate::scene_doc::bridge::saw(&batch);
        self.tx.push(batch);
        self.pushed.fetch_add(1, Ordering::Relaxed);
    }

    fn pump(&mut self) -> bool {
        self.tx.pump()
    }

    fn read_scene(&mut self) -> Option<mpsc::Receiver<lince_scene::Scene>> {
        Some(self.tx.read_scene())
    }

    fn undo(&mut self, redo: bool) -> Option<mpsc::Receiver<Option<lince_scene::Undone>>> {
        Some(self.tx.undo(redo))
    }
}

/// A colour of the saved scene (`0xRRGGBBAA`) in the wire's literal form (`r | g << 8 | b << 16
/// | a << 24`), as the Stage takes it.
pub(crate) fn literal_colour(scene: u32) -> u32 {
    u32::from_le_bytes(scene.to_be_bytes())
}

/// The Stage's view of Dynamics: each change (awake, or at rest: a settled snapshot) and when it
/// came, for the time the layout takes to come to rest. The thread parks; the Stage unparks it on
/// each change (`StageStatus::dyn_watch`, P-34).
struct RestWatch {
    log: Arc<Mutex<Vec<(Ns, bool)>>>,
    stop: Arc<AtomicBool>,
    join: thread::JoinHandle<()>,
}

impl RestWatch {
    fn start(status: Arc<StageStatus>) -> io::Result<RestWatch> {
        let log: Arc<Mutex<Vec<(Ns, bool)>>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (log2, stop2) = (Arc::clone(&log), Arc::clone(&stop));
        let join = thread::Builder::new().name("rest-watch".into()).spawn(move || {
            if let Ok(mut w) = status.dyn_watch.lock() {
                *w = Some(thread::current());
            }
            let mut last = None;
            while !stop2.load(Ordering::Relaxed) {
                let awake = status.dyn_awake.load(Ordering::Relaxed);
                if last != Some(awake) {
                    last = Some(awake);
                    if let Ok(mut l) = log2.lock() {
                        l.push((lince_wire::now_ns(), awake));
                    }
                }
                thread::park();
            }
            if let Ok(mut w) = status.dyn_watch.lock() {
                *w = None;
            }
        })?;
        Ok(RestWatch { log, stop, join })
    }

    fn log(&self) -> Vec<(Ns, bool)> {
        self.log.lock().map(|l| l.clone()).unwrap_or_default()
    }

    /// When the layout came to rest after `after` (see [`rested`]), waiting at most `cap`.
    fn wait(&self, after: Ns, cap: Duration) -> Option<Ns> {
        let deadline = Instant::now() + cap;
        loop {
            if let Some(t) = rested(&self.log(), after, lince_wire::now_ns(), REST_HOLD_NS) {
                return Some(t);
            }
            if Instant::now() >= deadline {
                return None;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn stop(self) -> Vec<(Ns, bool)> {
        self.stop.store(true, Ordering::Relaxed);
        self.join.thread().unpark();
        let _ = self.join.join();
        self.log.lock().map(|l| l.clone()).unwrap_or_default()
    }
}

/// At rest means at rest this long: a world that sleeps and wakes again at once has not settled.
const REST_HOLD_NS: u64 = 500_000_000;

/// The first stretch at rest after `after` that lasted `hold_ns` (or lasts until `now` for that
/// long), from the log of changes; its start, or `after` when the stretch began before it.
fn rested(log: &[(Ns, bool)], after: Ns, now: Ns, hold_ns: u64) -> Option<Ns> {
    let mut awake = log.iter().rev().find(|(t, _)| *t <= after).is_some_and(|(_, a)| *a);
    let mut since = after;
    for &(t, a) in log.iter().filter(|(t, _)| *t > after) {
        if !awake && !a {
            continue;
        }
        if !awake && t - since >= hold_ns {
            return Some(since);
        }
        if awake != a {
            awake = a;
            since = t;
        }
    }
    (!awake && now.saturating_sub(since) >= hold_ns).then_some(since)
}

/// Every card's item and box, from the Stage's items: ids from 0 up (the Stage numbers its items
/// in order), in chunks, until a chunk has none; `skip` are the items that are not cards.
fn card_boxes(ctl: &mut lince_wire::Sender<StageCtl>, skip: &[u32]) -> Vec<(u32, CardBox)> {
    const CHUNK: u32 = 512;
    let mut out = Vec::new();
    let mut first = 0;
    loop {
        let (reply, answers) = mpsc::channel();
        for item in first..first + CHUNK {
            ctl.send(StageCtl::ItemBox { item, reply: reply.clone() });
        }
        ctl.flush();
        drop(reply);
        let mut found = 0;
        for (item, b) in (first..first + CHUNK).zip(answers.iter()) {
            if let Some(b) = b {
                found += 1;
                if !skip.contains(&item) {
                    out.push((item, b));
                }
            }
        }
        if found == 0 {
            return out;
        }
        first += CHUNK;
    }
}

/// The box whose centre is nearest `aim`.
fn nearest(cards: &[CardBox], aim: [f64; 2]) -> Option<CardBox> {
    cards.iter().copied().min_by(|(a, _), (b, _)| {
        let d = |p: &[f64; 2]| (p[0] - aim[0]).powi(2) + (p[1] - aim[1]).powi(2);
        d(a).total_cmp(&d(b))
    })
}

/// The centre of the cards' centres.
fn centroid(cards: &[CardBox]) -> Option<[f64; 2]> {
    if cards.is_empty() {
        return None;
    }
    let n = cards.len() as f64;
    Some([cards.iter().map(|(p, _)| p[0]).sum::<f64>() / n, cards.iter().map(|(p, _)| p[1]).sum::<f64>() / n])
}

/// The camera's centre x under the Stage's sweep (`StageCtl::Sweep`) `t_s` seconds after it began
/// from `start`: back and forth between `x0` and `x1` at `speed` units a second.
fn sweep_at(x0: f64, x1: f64, speed: f64, start: f64, t_s: f64) -> f64 {
    let span = (x1 - x0).abs().max(1e-9);
    let lo = x0.min(x1);
    let m = ((start - lo).clamp(0.0, span) + speed * t_s).rem_euclid(2.0 * span);
    lo + if m <= span { m } else { 2.0 * span - m }
}

/// What the Stage thread hands back once it has started: Content's grants, the relation Area's
/// and the echo card's items and rows, the programs' socket.
struct Started {
    grants: lince_wire::ContentGrants,
    area_item: Option<u32>,
    area_row: Option<u32>,
    echo_item: Option<u32>,
    echo_row: Option<u32>,
    socket: Option<String>,
    /// Xwayland's display, when it runs.
    x_display: Option<u32>,
    /// The first output's size in device px and its scale.
    output: ([u32; 2], f32),
    /// The default elements as the Stage placed them (P-31), and the Stage workspace of their
    /// canvas.
    elements: Vec<crate::elements::Placed>,
    canvas: u8,
    /// The terminal of `--terminal`.
    terminal_item: Option<u32>,
    /// The code editor of `--editor`.
    editor_item: Option<u32>,
    /// The pictures of `--images`, in grid order.
    image_items: Vec<u32>,
    /// The way into the Stage thread's additions (P-36).
    adder: crate::adding::Adder,
    /// The items of the restored additions, in their order (`None`: not placed).
    restored: Vec<Option<u32>>,
    /// Where the Compositor's glue finds the engine's file grants (DS-43), when it runs.
    file_grants: Option<programs::FileGrantsSlot>,
    /// Where the user's file gestures are minted (DS-42).
    minter: crate::grants::Grants,
    /// The program windows and their titles, when the Compositor runs (the workspace components'
    /// `Model::windows`).
    window_list: Option<programs::WindowList>,
    /// The session owner's hold on desktop automation, when the Compositor runs (the Park page's
    /// status and revoke, `--helper`).
    automation: Option<programs::AutomationLink>,
    /// The other saved workspaces the Stage holds (P-44): their items, for Content to declare when
    /// each is first shown.
    spaces: Vec<crate::spaces::Placed>,
    /// Each output's name (its record's key) and the Stage workspace its canvas shows at start
    /// (P-45), by the Stage's output number.
    outputs: Vec<(lince_scene::Text, Option<u8>)>,
    /// The empty, unsaved workspace `--switch` goes to.
    empty: Option<u8>,
}

/// The pictures of `--images`: a grid of 10 columns below the terminal and the editor, each
/// 320 × 180 units, 20 apart, from this top-left corner.
const IMAGES_AT: [f64; 2] = [-1_700.0, 12_000.0];
const IMAGE_SIZE: [f32; 2] = [320.0, 180.0];
const IMAGE_COLUMNS: u32 = 10;

/// The centre of picture `i` of the grid.
fn image_centre(i: u32) -> [f64; 2] {
    let (col, row) = (f64::from(i % IMAGE_COLUMNS), f64::from(i / IMAGE_COLUMNS));
    [IMAGES_AT[0] + col * 340.0 + 160.0, IMAGES_AT[1] + row * 200.0 + 90.0]
}

/// The least scale the pictures are shown at: above the Stage's Live threshold (its
/// `thresholds::LIVE_SCALE`, 0.45), where Content builds each picture whole; below it a summary
/// shows a thumbnail of at most 128 px (Content's C-107), which is not what this workload measures.
const IMAGES_MIN_ZOOM: f64 = 0.5;

/// The camera on a grid of `n` pictures for a screen of `size` logical px: the whole grid when it
/// fits at a scale Content draws pictures at, else its top-left part at [`IMAGES_MIN_ZOOM`]; with
/// how many pictures the screen then shows whole.
fn images_camera(n: u32, size: [f64; 2]) -> ([f64; 2], f64, u32) {
    let rows = n.div_ceil(IMAGE_COLUMNS).max(1);
    let (w, h) = (f64::from(IMAGE_COLUMNS.min(n.max(1))) * 340.0, f64::from(rows) * 200.0);
    let z = ((size[0] / w).min(size[1] / h) * 0.9).max(IMAGES_MIN_ZOOM);
    let (vw, vh) = ((size[0] / z).min(w), (size[1] / z).min(h));
    let centre = [IMAGES_AT[0] + vw / 2.0, IMAGES_AT[1] + vh / 2.0];
    let (cols, shown_rows) = (((vw / 340.0).floor() as u32).min(IMAGE_COLUMNS), (vh / 200.0).floor() as u32);
    let shown = (0..n).filter(|&i| i % IMAGE_COLUMNS < cols && i / IMAGE_COLUMNS < shown_rows).count() as u32;
    (centre, z, shown.max(1))
}

/// The code editor of `--editor`: right of the terminal, unsaved.
pub(crate) const EDITOR_AT: [f64; 2] = [1_500.0, 11_000.0];
pub(crate) const EDITOR_SIZE: [f32; 2] = [1_000.0, 700.0];
/// Lines of the editor's generated document.
const EDITOR_LINES: usize = 100_000;

/// A Rust-like document of `lines` lines (comments, functions, strings, numbers): the editor's
/// text-heavy workload.
fn editor_text(lines: usize) -> String {
    let mut s = String::with_capacity(lines * 40);
    for i in 0..lines {
        match i % 8 {
            0 => s.push_str(&format!("/// Step {i}: what this function does, in one line.\n")),
            1 => s.push_str(&format!("pub fn step_{i}(input: &[u32]) -> u64 {{\n")),
            2 => s.push_str("    let mut total = 0u64;\n"),
            3 => s.push_str(&format!("    for (k, v) in input.iter().enumerate() {{ total += u64::from(*v) * {}; }}\n", i % 97)),
            4 => s.push_str(&format!("    let label = \"step {i}\"; // a string and a comment\n")),
            5 => s.push_str("    if label.is_empty() { return 0; }\n"),
            6 => s.push_str("    total\n"),
            _ => s.push_str("}\n"),
        }
    }
    s
}

/// The terminal of `--terminal`: below the relation Area and the echo card, 100 × 30 cells of the
/// monospace face at 14 px (8.4 × 18.3 px each), unsaved.
pub(crate) const TERM_AT: [f64; 2] = [0.0, 11_000.0];
pub(crate) const TERM_SIZE: [f32; 2] = [860.0, 560.0];
/// What the terminal of a measured run starts: a shell without the user's start-up files, so that
/// runs compare.
const TERM_COMMAND: &str = "exec bash --noprofile --norc";

/// The monospace face, face 1 of [`font_db`] (terminals and code).
pub(crate) const MONO_FACE: u16 = 1;
const MONO_BYTES: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/assets/fonts/DejaVuSans/DejaVuSansMono.ttf"));

/// The UI family's other faces (faces 2–4 of [`font_db`]): Content sets bold and italic text in
/// them, found by family, weight and slant (content C-101).
const UI_FAMILY_FACES: [&[u8]; 3] = [
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/assets/fonts/Lato/Lato-Bold.ttf")),
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/assets/fonts/Lato/Lato-Italic.ttf")),
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/assets/fonts/Lato/Lato-BoldItalic.ttf")),
];

/// The fallback faces (faces 5 and 6 of [`font_db`], P-93): Noto Sans Symbols 2 and DejaVu Sans,
/// for the symbols and arrows no UI face has. Content's text names them as fallbacks by their
/// families (`lince_content::text`, `FALLBACK_FAMILIES`); no text is set in them directly.
const FALLBACK_FACES: [&[u8]; 2] = [
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/assets/fonts/NotoSansSymbols2/NotoSansSymbols2-Regular.ttf")),
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/assets/fonts/DejaVuSans/DejaVuSans.ttf")),
];

/// The faces Content shapes with and the raster worker scales: the UI face (0), a monospace face
/// (1) for terminals and code, the UI family's bold, italic and bold italic (2–4), then the
/// fallback faces (5, 6). Faces 0 and 1 keep their indices: they are named by index elsewhere
/// ([`MONO_FACE`], the Stage's D-13).
pub(crate) fn font_db() -> Result<Arc<lince_stage::text::font::FontDb>, String> {
    use lince_stage::text::font::{FontDb, UI_FACE_BYTES, face_from_bytes};
    let mut db = FontDb::default();
    db.push(face_from_bytes(Arc::new(UI_FACE_BYTES.to_vec()), 0)?);
    db.push(face_from_bytes(Arc::new(MONO_BYTES.to_vec()), 0)?);
    for bytes in UI_FAMILY_FACES {
        db.push(face_from_bytes(Arc::new(bytes.to_vec()), 0)?);
    }
    for bytes in FALLBACK_FACES {
        db.push(face_from_bytes(Arc::new(bytes.to_vec()), 0)?);
    }
    // The Ithkuil script's face ([`SCRIPT_FACE`]): labels are set in it when that language is
    // chosen (`lince_content::lang`); no other text names it.
    db.push(face_from_bytes(Arc::new(lince_ithkuil::FONT_BYTES.to_vec()), 0)?);
    Ok(Arc::new(db))
}

/// The face of the Ithkuil script, face 7 of [`font_db`]: after the UI face, the monospace face,
/// the UI family's three and the two fallback faces.
pub(crate) const SCRIPT_FACE: u16 = 2 + UI_FAMILY_FACES.len() as u16 + FALLBACK_FACES.len() as u16;

/// The echo card for local echo: one editable field bound to a Record's title, just below the
/// relation Area (20,000 units square around the origin), where no graph card goes.
pub(crate) const ECHO_AT: [f64; 2] = [0.0, 10_400.0];
pub(crate) const ECHO_SIZE: [f32; 2] = [320.0, 64.0];

/// The evdev code of a lowercase letter, a digit, a space or Return (`input-event-codes.h`).
fn key_code(c: char) -> Option<u32> {
    const LETTERS: [u32; 26] = [30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45, 21, 44];
    match c {
        'a'..='z' => Some(LETTERS[c as usize - 'a' as usize]),
        '1'..='9' => Some(c as u32 - '1' as u32 + 2),
        '0' => Some(11),
        ' ' => Some(57),
        '\r' => Some(28),
        _ => None,
    }
}

/// A key without text (Delete, Tab, Return, Space) pressed and released through the Stage's key
/// path: its keysym and evdev code.
fn press_key(ctl: &mut lince_wire::Sender<StageCtl>, keysym: u32, code: u32) {
    let text: Option<Box<str>> = (keysym == 0x20).then(|| " ".into());
    ctl.flush();
    ctl.send(StageCtl::KeyEvent { keysym, code, pressed: true, repeat: false, mods: lince_wire::Mods(0), text, t_dev: lince_wire::now_ns() });
    ctl.flush();
    ctl.send(StageCtl::KeyEvent { keysym, code, pressed: false, repeat: false, mods: lince_wire::Mods(0), text: None, t_dev: lince_wire::now_ns() });
}

/// One key pressed and released through the Stage's key path: a character as typed, or Return.
fn type_key(ctl: &mut lince_wire::Sender<StageCtl>, ch: char) {
    let Some(code) = key_code(ch) else { return };
    let (keysym, text): (u32, Option<Box<str>>) = if ch == '\r' { (0xff0d, None) } else { (ch as u32, Some(ch.to_string().into())) };
    let t = lince_wire::now_ns();
    ctl.flush();
    ctl.send(StageCtl::KeyEvent { keysym, code, pressed: true, repeat: false, mods: lince_wire::Mods(0), text, t_dev: t });
    ctl.flush();
    ctl.send(StageCtl::KeyEvent { keysym, code, pressed: false, repeat: false, mods: lince_wire::Mods(0), text: None, t_dev: lince_wire::now_ns() });
}

/// Each keystroke: the first frame latched at or after it was sent — its latency to
/// presentation and whether it was late (local echo, `05o`: p95 ≤ 33.4 ms).
fn echo_record(frames: &[FrameRec], sent: &[lince_wire::Ns]) -> serde_json::Value {
    zoom_steps(frames, sent)
}

/// A saved member of the relation Area (R27): its row key, persistent id, centre, natural size,
/// colour (the wire's literal) and flags (floating, minimised, maximised, fullscreen).
type SavedMember = (u64, Pid, [f64; 2], [f32; 2], u32, lince_scene::PlacementFlags);

/// The relation Area as saved: centre, natural size, colour (the wire's literal), persistent id
/// and flags.
type RelationArea = ([f64; 2], [f32; 2], u32, Pid, lince_scene::PlacementFlags);

/// What the Stage thread needs to set up and run, on either host.
struct StageSetup {
    centre: [f64; 2],
    zoom: f64,
    /// The relation Area, when the saved scene has one.
    area: Option<RelationArea>,
    /// The persistent id of the Area's workspace.
    workspace: Pid,
    members: Vec<SavedMember>,
    /// The workspace's default elements as saved (P-31).
    elements: Vec<crate::elements::Saved>,
    /// Place the echo card (H3's local echo).
    echo: bool,
    /// Place the terminal of `--terminal`.
    terminal: bool,
    /// Place the code editor of `--editor`.
    editor: bool,
    /// Place this many pictures (`--images`).
    images: u32,
    /// Placements added at runtime in earlier runs (P-36), at their saved places.
    restored: Vec<crate::adding::NewItem>,
    sink: Option<crate::adding::SharedSink>,
    compositor: bool,
    xwayland: bool,
    /// The shown workspace's saved Program placements (P-45; the others' are in their loads).
    saved_places: Vec<programs::SavedPlace>,
    /// The kept file grants' store and the requesters that may keep one (P-39).
    keeping: crate::grants::Keeping,
    /// The workspace's saved groups: each group's scene id and its placements (DS-50).
    groups: Vec<(Pid, Vec<Pid>)>,
    /// The key chords of the commands the Stage carries out, from the bindings file (P-41).
    chords: Vec<(u32, u32, Option<u32>)>,
    /// The Program's commands a held chord sends again (stage DS-118).
    repeating: Vec<u32>,
    /// The commands whose chord runs whatever element holds the keyboard (`commands::global`).
    global: Vec<u32>,
    /// The interface settings the Stage keeps: the focus policy, the size step, the keyboard
    /// (stage DS-111, DS-113).
    input: crate::input_settings::InputSettings,
    /// The cursor theme's arrow, for hosts with a cursor plane (P-42).
    arrow: Option<lince_stage::host::CursorImage>,
    /// The shown workspace's saved cameras, the other saved workspaces to place (not in the
    /// trash) or to hold (in the trash), and the user's order of those not in the trash (P-44).
    cameras: lince_scene::Cameras,
    /// The shown workspace's arrangement, free or tiled (stage DS-85).
    arrangement: lince_scene::Arrangement,
    view3d: lince_scene::View3d,
    others: Vec<crate::spaces::Load>,
    held: Vec<crate::spaces::Load>,
    order: Vec<Pid>,
    /// The data directory's asset folder (P-47, P-55).
    assets: std::path::PathBuf,
    /// The canvas backgrounds the scene holds (P-89).
    canvas: crate::background::Looks,
    /// Save the cameras that moved when the run ends (not in a measured run: its workloads start
    /// from the saved camera).
    save_cameras: bool,
    /// The outputs' saved records, when each output starts on its saved workspace (P-45: not in a
    /// run of the workloads, which start on the relation Area's).
    outputs: Option<std::collections::BTreeMap<lince_scene::Text, lince_scene::Output>>,
    /// The workspace a run names to start on (`--room`: the spatial room, P-47), shown on the first
    /// output's canvas before the first frame.
    start: Option<Pid>,
    /// Add an empty, unsaved Stage workspace for `--switch`.
    switch: bool,
    started_tx: mpsc::Sender<Started>,
}

/// The size a new program window without a saved placement is configured to, logical px (P-19).
const NEW_WINDOW: [f32; 2] = [900.0, 600.0];

/// Tells a session's wait that the Stage thread ended, however it ended (its closure returning,
/// an early error, a panic unwinding).
struct Ended(mpsc::Sender<()>);

impl Drop for Ended {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

/// The relation Area, a saved placement, and its saved members (R27) on the Stage: the Area's
/// item, with every one placed added to `placed` by its persistent id.
/// - Content declares the Area a Protein Area; its graph arrangement makes the workspace's
///   Dynamics world and its cards bodies (P-27).
/// - Members stand where the user left them, bound before their rows arrive, so they show with
///   the saved scene and stay pinned in the layout.
/// - Each gets its whole flags after its id, as every saved placement does (stage DS-86, P-80):
///   the Stage applies them, and saves the user's changes to them from then on.
fn place_relation<H: lince_stage::host::Host>(stage: &mut Stage<H>, ws: u8, area: RelationArea, members: Vec<SavedMember>, placed: &mut HashMap<Pid, u32>) -> Option<u32> {
    let (p, n, colour, area_pid, area_flags) = area;
    let area = stage.add_item(ws, Pose::flat(p[0], p[1]), [n[0] / 2.0, n[1] / 2.0, 0.0], colour, Authority::Authored)?;
    stage.set_item_pid(area, area_pid);
    stage.set_item_flags(area, area_flags);
    placed.insert(area_pid, area);
    for (key, pid, p, n, colour, flags) in members {
        if let Some(item) = stage.add_item(ws, Pose::flat(p[0], p[1]), [n[0] / 2.0, n[1] / 2.0, 0.0], colour, Authority::Authored) {
            stage.bind_member(area, key, item);
            stage.set_item_pid(item, pid);
            stage.set_item_flags(item, flags);
            placed.insert(pid, item);
        }
    }
    Some(area)
}

/// The Stage thread's body: the workspace, the camera, the relation Area and its saved members,
/// the echo card, the journal's sink, the Compositor when asked for; then the loop until stopped.
fn run_stage<H: lince_stage::host::Host>(mut stage: Stage<H>, grants: lince_wire::ContentGrants, s: StageSetup) -> Result<(lince_stage::stage::StageReport, Option<programs::ProgramStats>), String> {
    let ws = stage.add_workspace();
    let view = stage.add_view(0, ws);
    stage.set_camera(view, s.centre, s.zoom);
    // Every saved placement placed, by persistent id: where the saved groups find their rows.
    let mut placed: HashMap<Pid, u32> = HashMap::new();
    let area = s.area.and_then(|area| place_relation(&mut stage, ws, area, s.members, &mut placed));
    let area_row = area.and_then(|i| stage.item_row(i));
    let echo = if s.echo { stage.add_item(ws, Pose::flat(ECHO_AT[0], ECHO_AT[1]), [ECHO_SIZE[0] / 2.0, ECHO_SIZE[1] / 2.0, 0.0], literal_colour(0x2A2A_2EFF), Authority::Authored) } else { None };
    let echo_row = echo.and_then(|i| stage.item_row(i));
    let terminal_item = if s.terminal { stage.add_item(ws, Pose::flat(TERM_AT[0], TERM_AT[1]), [TERM_SIZE[0] / 2.0, TERM_SIZE[1] / 2.0, 0.0], literal_colour(0x1010_10FF), Authority::Authored) } else { None };
    let editor_item = if s.editor { stage.add_item(ws, Pose::flat(EDITOR_AT[0], EDITOR_AT[1]), [EDITOR_SIZE[0] / 2.0, EDITOR_SIZE[1] / 2.0, 0.0], literal_colour(0x1A1A_1EFF), Authority::Authored) } else { None };
    let image_items: Vec<u32> = (0..s.images).filter_map(|i| {
        let c = image_centre(i);
        stage.add_item(ws, Pose::flat(c[0], c[1]), [IMAGE_SIZE[0] / 2.0, IMAGE_SIZE[1] / 2.0, 0.0], literal_colour(0x3030_36FF), Authority::Authored)
    }).collect();
    // The default elements (P-31): pinned or filling, layered and shown by their rule from the
    // first frame, with their persistent ids so that their moves are saved.
    let elements = crate::elements::place(&mut stage, ws, &s.elements);
    placed.extend(elements.iter().map(|e| (e.pid, e.item)));
    // What was added at runtime before, where it was saved (P-36); the boards' notification
    // elements too, the bell revealed by the corner mark (P-69).
    let restored = crate::adding::place_with(&mut stage, ws, [0.0, 0.0], &s.restored, false, &placed);
    // Saved groups come back as groups (DS-50), once their members are placed.
    placed.extend(s.restored.iter().zip(&restored).filter_map(|(n, i)| i.map(|i| (n.placement.pid, i))));
    crate::adding::regroup(&mut stage, &s.groups, &placed);
    // Free or tiled as saved, once its members are placed (stage DS-85).
    stage.set_workspace_view3d(ws, s.view3d);
    stage.set_arrangement(ws, &s.arrangement);
    // The shortcut editor's bindings for the commands the Stage carries out (P-41).
    for (mods, keysym, cmd) in s.chords {
        stage.set_binding(lince_wire::Mods(mods), keysym, cmd);
    }
    // The commands a held chord sends again: brightness and volume (P-88, stage DS-118).
    stage.set_repeating_commands(&s.repeating);
    // `Ctrl+K` opens the Operation palette from a field, as the old shortcuts ran.
    stage.set_global_commands(&s.global);
    // The focus policy, the size step and the keyboard of the interface settings.
    crate::input_settings::apply(&mut stage, &s.input);
    // The theme's arrow, for a host that draws the cursor on a plane of its own (P-42).
    if s.arrow.is_some() {
        stage.set_cursor_image(lince_wire::CursorShape::Default, s.arrow);
    }
    // The user's changes to saved placements go into the journal (J-21).
    stage.set_workspace_pid(ws, s.workspace);
    if let Some(sink) = &s.sink {
        stage.set_batch_sink(Box::new(sink.clone()));
    }
    // Where new windows go (P-45): each workspace's saved Program placements (the others' as they
    // are placed), else the shown view.
    let mut places = programs::Places::new(NEW_WINDOW);
    places.set_saved(ws, s.saved_places);
    let programs = if s.compositor { Some(programs::Programs::new(&stage, ws, places, s.xwayland)?) } else { None };
    let socket = programs.as_ref().and_then(programs::Programs::socket);
    let x_display = programs.as_ref().and_then(programs::Programs::x_display);
    // Filled with the engine's file grants once the Cell opens (a grant dragged onto a program).
    let file_grants = programs.as_ref().map(programs::Programs::file_grants);
    let window_list = programs.as_ref().map(programs::Programs::window_list);
    let automation = programs.as_ref().map(programs::Programs::automation_link);
    let output = stage.output_descs().first().map_or(([1_600, 900], 1.0), |o| ([o.width, o.height], o.scale));
    // The Program's extension: the Compositor when it runs, and what is added at runtime (P-36).
    let (mut ext, adder) = crate::adding::Ext::new(programs, ws, s.workspace, s.sink).map_err(|e| format!("the additions' wake-up: {e}"))?;
    ext.spaces_mut().placed(s.workspace, ws, s.cameras);
    ext.set_assets(s.assets.clone());
    // The other saved workspaces (P-44): each a Stage workspace from the start, so a switch shows
    // it at once; the ones in the trash held until restored. Then the user's order.
    let spaces = ext.place_saved(&mut stage, s.others, s.held, &s.order);
    ext.set_canvas(&mut stage, s.canvas);
    // Each output's canvas shows its saved workspace (P-45), before the first frame; a run that
    // names its workspace shows that one (P-47).
    let mut outputs = ext.show_saved_outputs(&mut stage, s.outputs.as_ref());
    if let Some(pid) = s.start
        && ext.spaces_mut().show(&mut stage, pid, None)
        && let Some(first) = outputs.first_mut()
    {
        first.1 = stage.shown_workspace(0);
    }
    let save_cameras = s.save_cameras;
    // File gestures (DS-42) minted on a thread of their own once the Cell is open.
    let minter = crate::grants::Grants::spawn(adder.clone(), Box::new(|| {}), Some(s.keeping)).map_err(|e| format!("the file grants' thread: {e}"))?;
    ext.set_grants(minter.clone());
    // `--switch`'s empty workspace: no persistent id, nothing saved of it.
    let empty = s.switch.then(|| stage.add_workspace());
    let _ = s.started_tx.send(Started { grants, area_item: area, area_row, echo_item: echo, echo_row, socket, x_display, output, elements, canvas: ws, terminal_item, editor_item, image_items, adder, restored, file_grants, minter, window_list, automation, spaces, outputs, empty });
    let report = stage.run_with(&mut ext);
    if save_cameras {
        ext.save_cameras(&stage);
    }
    stage.shutdown();
    Ok((report, ext.programs.map(|p| p.stats)))
}

/// How long the scripts wait for the layout to come to rest.
const REST_CAP: Duration = Duration::from_secs(40);
/// `--switch`'s rest sample comes at least this long after the run's start: after the start-up
/// trim (P-58), so it shows the program at rest, not the start-up's garbage.
const REST_AFTER_START_NS: u64 = 10_000_000_000;

/// Runs the first window and returns its record.
pub fn run(config: &Config, opts: &WindowOptions) -> io::Result<serde_json::Value> {
    let (record, after) = run_on(config, opts, None)?;
    // What the run left to do, done here once everything has stopped and saved: `lince-interface`
    // opened its Cell itself and has stopped it.
    if let Some(request) = after.backup {
        return Err(crate::sync::capture_and_reopen(&config.cell_dir(), request));
    }
    if let Some(program) = after.restart {
        return Err(crate::insight::start_again(&program));
    }
    Ok(record)
}

/// What the product hands a window run (`product`): its open Cell, its claim of the data
/// directory, and whether it keeps a tray icon.
pub struct Lent<'a> {
    /// The product's Cell, opened once by the product ([`Backend::lent`]).
    pub backend: Backend,
    /// The product's claim, made before it opened its Cell: its listener reaches this run's
    /// Stage, so a second launch shows this Lince.
    pub instance: Option<&'a crate::tray::Instance>,
    /// A tray icon and the window closed to it, in a window inside another desktop.
    pub tray: bool,
}

impl std::fmt::Debug for Lent<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lent").field("backend", &self.backend).field("tray", &self.tray).finish_non_exhaustive()
    }
}

/// What a run leaves for its caller to do once everything has stopped and saved and the Cell is
/// closed.
#[derive(Default)]
pub struct After {
    /// The owner backup the user asked for (the Sync components): taken with the Cell stopped, then
    /// Lince starts again.
    pub backup: Option<cell::owner_backup::BackupRequest>,
    /// "Save and restart" (insight, IF18–IF21): the new program file, when the update service
    /// has installed one.
    pub restart: Option<std::path::PathBuf>,
}

/// The window run: [`run`] on the Cell this program opens, or on the product's (`lent`).
pub fn run_on(config: &Config, opts: &WindowOptions, lent: Option<Lent<'_>>) -> io::Result<(serde_json::Value, After)> {
    let t_start = Instant::now();
    let t_start_ns = lince_wire::now_ns();
    let start_unix_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64() * 1e3);
    let since = || t_start.elapsed().as_secs_f64() * 1e3;
    let after_start = |t: Ns| t.saturating_sub(t_start_ns) as f64 / 1e6;
    // A run the user drives in a window of its own (not scripted, recorded, driven or back to
    // back) is one Lince per data directory with a tray icon (`tray`): a second launch shows the
    // running one and ends here, before anything of the directory is opened.
    let interactive = opts.host == crate::config::Host::Nested && !opts.script && opts.record.is_none() && opts.drive.is_none() && !opts.back_to_back;
    // The product claimed its data directory before it opened its Cell, and says whether a tray
    // icon is kept.
    let (lent_backend, lent_instance, lent_tray) = match lent {
        Some(lent) => (Some(lent.backend), lent.instance, Some(lent.tray)),
        None => (None, None, None),
    };
    let own_instance = match (interactive && lent_tray.is_none()).then(|| crate::tray::claim(&config.data_dir)).transpose()? {
        Some(crate::tray::Claim::Shown) => return Ok((serde_json::json!({ "already_running": true, "shown": true }), After::default())),
        Some(crate::tray::Claim::Owned(instance)) => Some(instance),
        None => None,
    };
    let instance = lent_instance.or(own_instance.as_ref());
    let tray = interactive && lent_tray.unwrap_or(true);
    // The saved scene, at once: the window shows it before the Cell answers (`05h` §5).
    let (journal, recovered, mut senders) = Journal::open(&config.scene_dir(), Options { senders: 3, ..Options::default() })?;
    let mut scene = recovered.scene;
    // The workloads (scripted, recorded, or with the backend kept busy) run on the fixture's
    // relation view; any other run takes the scene as it is, with or without one.
    let needs_relation = opts.script || opts.record.is_some() || opts.backend_load > 0;
    let rel = match crate::e2e::relation(&scene) {
        Ok(rel) => Some(rel),
        Err(e) if needs_relation => return Err(e),
        Err(_) => None,
    };
    // A data directory the interface never ran on (the product's first start): one workspace,
    // saved before anything else of this run; it gets its default elements below like any other.
    let mut first_ops: Vec<SceneOp> = Vec::new();
    // The product's first start on a directory the previous interface used: its saved workspaces,
    // once (`import_old`); the line it says is shown once the notices are installed. A document
    // that does not read leaves the scene empty, and the workspace below is made as on any first
    // start.
    let mut import_notice: Option<Arc<str>> = None;
    if lent_tray.is_some()
        && let Some(imported) = crate::import_old::first_start(&config.data_dir, &mut scene)
    {
        first_ops.extend(imported.ops);
        import_notice = Some(imported.notice);
    }
    if scene.workspaces.is_empty() {
        let op = SceneOp::AddWorkspace(Box::new(lince_scene::NewWorkspace { workspace: lince_scene::Workspace::new(Pid::generate(), "Workspace 1", 0), settings: Vec::new() }));
        scene.apply(&op).map_err(|e| io::Error::other(format!("the first workspace: {e}")))?;
        first_ops.push(op);
    }
    // The trash's retention (P-45): what was in the trash longer goes before anything is placed;
    // its operations are the journal's first batch.
    let mut purged = crate::trash::purge_expired(&mut scene, start_unix_ms as i64);
    for name in &purged.names {
        eprintln!("lince-interface: “{name}” was in the trash longer than its retention: purged");
    }
    for why in &purged.failed {
        eprintln!("lince-interface: a workspace stays in the trash: {why}");
    }
    let purge_ops = std::mem::take(&mut purged.ops);
    let def = rel.as_ref().map(|rel| crate::e2e::relation_def(&scene, rel)).transpose()?;
    // The relation Area's saved colour rules (records, RL70), given back once it is declared.
    let relation_rules = rel.as_ref().and_then(|rel| crate::records::area_rules(&scene, rel.area));
    let initial_appearance: Vec<_> = rel.as_ref().map(|rel| scene.settings_of(rel.area).filter(|(key, _)| key.starts_with("shader.appearance")).map(|(key, v)| (key.clone(), v.clone())).collect()).unwrap_or_default();
    // The workspace this function places itself, flat (the others go through `spaces::loads`,
    // which also installs a spatial one's World): the relation Area's, else the first of the
    // user's order that is neither in the trash nor spatial, else the first not in the trash,
    // else the first there is. Which workspace each output shows is its saved record's (P-45).
    let workspace = match &rel {
        Some(rel) => scene.placements.get(&rel.area).map_or(Pid::NIL, |p| p.workspace),
        None => {
            let in_order = scene.workspaces_in_order();
            let kept = |w: &&&lince_scene::Workspace| crate::trash::trashed_at(&scene, w.pid).is_none();
            let flat = in_order.iter().find(|w| kept(w) && !crate::world3d::is_spatial(&scene, w.pid));
            flat.or_else(|| in_order.iter().find(kept)).or(in_order.first()).map_or(Pid::NIL, |w| w.pid)
        }
    };
    let saved_places = programs::saved_places(&scene, workspace);
    // The default elements (P-31): seeded into the workspace once, then restored like any saved
    // placement.
    let seeded = crate::elements::seed(&scene, workspace);
    for op in seeded.iter().flatten() {
        scene.apply(op).map_err(|e| io::Error::other(format!("seeding the default elements: {e}")))?;
    }
    // Every other saved workspace gets its defaults once too (P-44: each is a Stage workspace).
    let mut seeded_others: Vec<SceneOp> = Vec::new();
    let all: Vec<Pid> = scene.workspaces_in_order().into_iter().map(|w| w.pid).filter(|&p| p != workspace).collect();
    for ws in all {
        for op in crate::elements::seed(&scene, ws).into_iter().flatten() {
            scene.apply(&op).map_err(|e| io::Error::other(format!("seeding the default elements: {e}")))?;
            seeded_others.push(op);
        }
    }
    // The component crates' default elements (the boards' notification elements, P-69), once, in every
    // workspace seeded before they were wired (a new workspace gets them with its other defaults).
    let every: Vec<Pid> = scene.workspaces_in_order().into_iter().map(|w| w.pid).collect();
    for ws in every {
        for op in crate::store::seed_components(&scene, ws) {
            scene.apply(&op).map_err(|e| io::Error::other(format!("seeding the components' default elements: {e}")))?;
            seeded_others.push(op);
        }
    }
    // The other workspaces as the Stage places them: those in the trash held until restored.
    let (others, held, order) = crate::spaces::loads(&scene, workspace, &crate::world3d::assets_dir(&config.data_dir));
    let shown_cameras = scene.workspaces.get(&workspace).map(|w| w.cameras).unwrap_or_default();
    let elements = crate::elements::saved(&scene, workspace);
    let elements_saved: Vec<crate::elements::Saved> = elements.clone();
    // The workspace components' model (P-41): workspaces, the trash, settings, the command table and
    // the bindings file; the Stage binds the commands it carries out to the same chords.
    let mut feed = crate::workspace::Feed::from_scene(&scene, workspace, crate::commands::table(), crate::commands::bindings_path(&config.data_dir));
    feed.config_files = Some(crate::workspace::config::Files::open(&config.data_dir)?);
    // The picker's last folders (P-59): read here, off the Content thread.
    let folders_file = config.data_dir.join(crate::folders::KEPT_FILE);
    feed.folders = crate::folders::Kept::read(&folders_file);
    // What Undo and Redo would do, for the palette's names (P-71).
    feed.undo = Some(journal.undo_labels());
    // The threads' drafts (P-72), likewise; written by a lowered writer of their own.
    let drafts_file = config.data_dir.join(crate::drafts::FILE);
    // The IDE's recovery drafts are kept beside the workspace (`adapter::ide`).
    crate::adapter::ide::keep_drafts(config.data_dir.join(crate::adapter::ide::DRAFTS_DIR));
    let saved_drafts = crate::drafts::read(&drafts_file);
    // The theme (the Theme workstream): the colour scheme and the token values the scene saved.
    let saved_theme = crate::theme::saved(&scene);
    let stage_chords = crate::commands::rebind(&crate::commands::stage_bindings(&feed.table, &Default::default(), opts.session), &crate::commands::stage_bindings(&feed.table, &feed.bindings, opts.session));
    let members: Vec<SavedMember> = rel
        .iter()
        .flat_map(|rel| scene.members_of(rel.area))
        .map(|(key, p)| {
            let c = p.pos.to_units();
            (key, p.pid, [c[0], c[1]], p.natural, literal_colour(p.summary.colour), p.flags)
        })
        .collect();
    let saved_members = members.len();
    let practice_workspaces = crate::practice::saved(&scene);
    let scene_restored_ms = since();

    let fonts = crate::heap_audit::scope("fonts", font_db).map_err(io::Error::other)?;
    let (stage_ends, content_ends, dynamics_ends) = lince_wire::channels()?;
    // Dynamics: the relation Area's graph arrangement makes the workspace's world; the Stage's
    // shutdown stops it.
    // Thread priorities (P-28): the frontend above the backend, raised where the system grants
    // it, otherwise the backend lowered.
    let plan = opts.priorities.then(crate::priority::Plan::probe);
    // ... and kept by a writer of their own (file work never competes with the frontend, `05n` §7).
    feed.folders_writer = crate::folders::KeptWriter::spawn(folders_file, Box::new(move || {
        if let Some(plan) = plan {
            let _ = plan.apply(crate::priority::Class::Lowered);
        }
    }))
    .ok();
    let drafts_writer = crate::drafts::Writer::spawn(drafts_file, Box::new(move || {
        if let Some(plan) = plan {
            let _ = plan.apply(crate::priority::Class::Lowered);
        }
    }))
    .ok();
    let dynamics = lince_dynamics::spawn(lince_dynamics::Config::default(), lince_dynamics::Links::from_wire(dynamics_ends));
    if let Some(plan) = plan {
        plan.apply_named("dynamics", crate::priority::Class::Raised);
    }
    let h1 = opts.physics;
    // The adapter's key → uid map; the Stage's sink names saved members' Records by it.
    let interner = Arc::new(Mutex::new(Interner::default()));
    let pushed = Arc::new(AtomicU64::new(0));
    let sink = senders.pop().map(|mut tx| {
        // A first start's workspace or the import of the previous interface's, then the purge
        // (which may take an imported workspace that was in the trash too long), then the seed,
        // through the Stage's own queue: the journal has the elements before any change the Stage
        // saves to them.
        if !first_ops.is_empty() {
            tx.push(Batch { group: 0, ops: first_ops });
        }
        if !purge_ops.is_empty() {
            tx.push(Batch { group: 0, ops: purge_ops });
        }
        let mut seeds = seeded.clone().unwrap_or_default();
        seeds.extend(seeded_others.iter().cloned());
        if !seeds.is_empty() {
            tx.push(Batch { group: 0, ops: seeds });
        }
        // The Stage's sink and the Program's extension's: one lane (P-36).
        crate::adding::SharedSink::new(Box::new(SceneSink { tx, uids: Arc::clone(&interner), pushed: Arc::clone(&pushed) }))
    });
    // The other sender reads the saved scene for custom Castles (P-37).
    let castle_reader = senders.pop();
    let canvas_writer = senders.pop();
    let (topology_ui,topology_jobs)=tokio::sync::mpsc::channel(16);
    // What was added at runtime in earlier runs, restored the same way (P-36).
    let restored_items = crate::store::restorable(&scene, workspace, rel.as_ref().map_or(Pid::NIL, |rel| rel.area));
    // The Cell opens on a thread of its own from the start, while the Stage and Content show the
    // saved scene (P-24, P-32).
    let backend_nice = plan.filter(|p| !p.raised).map(|p| p.nice(crate::priority::Class::Lowered));
    let (cell_dir, backend_threads) = (config.cell_dir(), config.backend_threads);
    let opening = thread::Builder::new().name("cell-open".into()).spawn(move || {
        // The product's Cell is open already (lent; its threads' priorities are the product's,
        // `product::backend_runtime`); otherwise the Cell opens here.
        let opened = match lent_backend {
            Some(backend) => Ok(backend),
            None => Backend::open_at(&cell_dir, backend_threads, backend_nice),
        };
        let backend = opened.and_then(|backend| {
            let saved = backend.block_on(store::config::get(&backend.cell().store.pool)).map_err(io::Error::other)?;
            let language = saved.as_ref().and_then(|cfg| lince_i18n::Language::from_tag(&cfg.language)).unwrap_or_default();
            lince_i18n::initialize(language).map_err(io::Error::other)?;
            Ok(backend)
        });
        (backend, Instant::now())
    })?;

    // The Stage's own rings: its raster worker and the program's control.
    let stage_wake = stage_ends.wake.clone();
    let raster_wake = Wake::parked();
    let (raster_tx, raster_req_rx) = mailbox::<RasterRequest>(64, Some(raster_wake.clone()));
    let (raster_done_tx, raster_rx) = mailbox::<RasterDone>(64, Some(stage_wake.clone()));
    let (mut ctl, ctl_rx) = mailbox::<StageCtl>(4_096, Some(stage_wake));
    let links = StageLinks::new(stage_ends, raster_tx, raster_rx, ctl_rx);
    let raster_fonts = Arc::clone(&fonts);
    let raster_stats = ThreadStats::new();
    let raster_join = thread::Builder::new()
        .name("raster".into())
        .spawn(move || raster::run(raster_fonts, RasterLinks { wake: raster_wake, rx: raster_req_rx, tx: raster_done_tx }, raster_stats))?;

    // The Stage: a window inside the host compositor showing the saved scene at once (the
    // relation Area and its saved members), then the cards as the Area places them; other
    // programs' windows when asked for.
    let status = Arc::new(StageStatus::default());
    let stage_status = Arc::clone(&status);
    // The camera the run starts with: the one named, else the relation view's saved one, else
    // the first workspace's as saved (its zoom too).
    let saved_flat = shown_cameras.flat;
    let saved_centre = saved_flat.centre.to_units();
    let centre = opts.centre.unwrap_or_else(|| rel.as_ref().map_or([saved_centre[0], saved_centre[1]], |rel| rel.camera));
    let zoom = if (rel.is_none() || opts.until_end) && opts.centre.is_none() && saved_flat.zoom > 0.0 { saved_flat.zoom } else { opts.zoom };
    let nested = NestedOptions { outputs: opts.outputs.max(1), fullscreen: opts.fullscreen, size: (opts.width, opts.height), ..NestedOptions::default() };
    let compositor = opts.compositor || opts.xwayland || !opts.programs.is_empty() || !opts.helpers.is_empty() || !opts.applications.is_empty();
    let xwayland = opts.xwayland;
    // Each output starts on its saved workspace and keeps its record (P-45), except in a run of
    // the workloads (scripted or recorded), which name theirs: the relation Area's.
    let restore_outputs = opts.record.is_none() && !opts.script;
    let saved_outputs = scene.outputs.clone();
    // `--room` names the fixture's spatial room (P-47).
    let start = match opts.room {
        true => Some(scene.workspaces.values().find(|w| &*w.name == crate::fixtures::ROOM && crate::world3d::is_spatial(&scene, w.pid)).map(|w| w.pid).ok_or_else(|| io::Error::other("no spatial Room in the saved scene: run `lince-interface fixtures` first"))?),
        false => None,
    };
    let (started_tx, started_rx) = mpsc::channel();
    let setup = StageSetup {
        centre,
        zoom,
        area: rel.as_ref().map(|rel| (rel.pos, rel.size, literal_colour(rel.colour), rel.area, scene.placements.get(&rel.area).map(|p| p.flags).unwrap_or_default())),
        workspace,
        members,
        elements,
        echo: !h1 && opts.script,
        terminal: opts.terminal,
        editor: opts.editor,
        images: opts.images,
        restored: restored_items.clone(),
        sink,
        compositor,
        xwayland,
        saved_places,
        // Kept grants come back for the placements pinned in the scene the program starts from.
        keeping: crate::grants::Keeping { store: crate::grants::KeptStore::new(&config.data_dir), pinned: scene.placements.values().filter(|p| p.pin.is_some()).map(|p| p.pid).collect() },
        groups: crate::adding::saved_groups(&scene, workspace),
        chords: stage_chords,
        repeating: crate::commands::repeating(&feed.table, opts.session),
        global: crate::commands::global(&feed.table, opts.session),
        // The interface document's, then a copied `park.json`'s keyboard and devices where the
        // document names none (P-88).
        input: crate::desktop::with_park_input(crate::input_settings::read(&crate::commands::bindings_path(&config.data_dir)), &config.data_dir),
        arrow: crate::cursor::default_arrow(1.0),
        cameras: shown_cameras,
        view3d: scene.workspaces.get(&workspace).map(|w|w.view3d).unwrap_or_default(),
        arrangement: scene.workspaces.get(&workspace).map(|w| w.arrangement.clone()).unwrap_or_default(),
        others,
        held,
        order,
        assets: crate::world3d::assets_dir(&config.data_dir),
        canvas: crate::background::Looks::of(&scene),
        save_cameras: opts.record.is_none(),
        outputs: restore_outputs.then(|| scene.outputs.clone()),
        start,
        switch: opts.switch,
        started_tx,
    };
    let back_to_back = opts.back_to_back.then_some((opts.width, opts.height));
    // A driven case's output (`driver`): whether its host gives pictures, its size and scale.
    let driven = opts.drive.as_ref().map(|d| (d.picture, d.case.size, d.case.scale));
    let on_displays = opts.host == crate::config::Host::Drm;
    // The desktop's own settings (P-88): the pointer's for the displays' input devices, the
    // session programs and the external commands for Content.
    let (desktop_settings, desktop_problem) = crate::desktop::Settings::read(&config.data_dir);
    // What the user chose for each display (its scale, its place, adaptive sync): never a mode.
    let display_choices = crate::desktop_settings::display_choices(&config.data_dir);
    // The displays' saved magnifications, shown once the Stage runs (stage DS-125).
    let saved_magnifications = crate::desktop_settings::magnifications(&display_choices);
    // The canvas backgrounds Content keeps for their editor (P-89); the Stage has its own copy.
    let canvas_looks = crate::background::Looks::of(&scene);
    // The order of the opening rules, from the interface document (P-90).
    let opening_order = crate::opening::read_order(&crate::commands::bindings_path(&config.data_dir));
    let pointer_settings = desktop_settings.pointer.clone();
    // The desktop session's end (`--session`, P-82): "Log out of Park" on the Content thread, or
    // the Stage's own end; the main thread sleeps on it, so a session at rest wakes nothing.
    let (session_end, session_ended) = mpsc::channel::<()>();
    let stage_ended = session_end.clone();
    // A close that ends the run, and the tray's "Quit Lince", end the same wait (`tray`).
    let window_end = session_end.clone();
    // A restart after an update (insight, IF18–IF21): asked for on the Content thread once the
    // user's work is saved; it ends the wait below as a logout does.
    let restart = crate::insight::Restart::new(session_end.clone());
    let content_restart = restart.clone();
    let backup = crate::sync::Backup::new(session_end.clone());
    let content_backup = backup.clone();
    if opts.session {
        feed.logout = Some(session_end);
    }
    let stage_join = thread::Builder::new().name("stage".into()).spawn(move || -> Result<(lince_stage::stage::StageReport, Option<programs::ProgramStats>), String> {
        if let Some(plan) = plan {
            let _ = plan.apply(crate::priority::Class::Stage);
        }
        // Whatever ends the Stage ends a session's wait.
        let _ended = Ended(stage_ended);
        // A driven case (`driver`): the output its file names, on the headless host when its
        // pictures are read back, else on the null host (no GPU); never a window or the displays.
        if let Some((picture, [width, height], scale)) = driven {
            let out = lince_stage::host::headless::HeadlessOutput { name: "driven".into(), width, height, period_ns: 16_666_667, scale, phase_offset_ns: 0 };
            if picture {
                let gpu = Gpu::new(DeviceConfig { wsi: false, validation: false }).map_err(|e| e.to_string())?;
                let host = lince_stage::host::headless::HeadlessHost::new(&gpu, &[out]).map_err(|e| e.to_string())?;
                let (stage, grants) = Stage::new(gpu, host, links, StageConfig::default(), ThreadStats::new(), stage_status).map_err(|e| e.to_string())?;
                return run_stage(stage, grants, setup);
            }
            let host = lince_stage::host::null::NullHost::new(&[out]).map_err(|e| e.to_string())?;
            let (stage, grants) = Stage::new_null(host, links, StageConfig::default(), ThreadStats::new(), stage_status).map_err(|e| e.to_string())?;
            return run_stage(stage, grants, setup);
        }
        match back_to_back {
            // Back to back: a headless output at 1000 Hz, so that frames follow each other at
            // once: their cost, and the headroom under the display's rate.
            Some((width, height)) => {
                let gpu = Gpu::new(DeviceConfig { wsi: false, validation: false }).map_err(|e| e.to_string())?;
                let out = lince_stage::host::headless::HeadlessOutput { name: "back-to-back".into(), width, height, period_ns: 1_000_000, scale: 1.0, phase_offset_ns: 0 };
                let host = lince_stage::host::headless::HeadlessHost::new(&gpu, &[out]).map_err(|e| e.to_string())?;
                let (stage, grants) = Stage::new(gpu, host, links, StageConfig::default(), ThreadStats::new(), stage_status).map_err(|e| e.to_string())?;
                run_stage(stage, grants, setup)
            }
            // The displays themselves, as the desktop (P-68, `lince-host-drm`): the seat, its KMS
            // device and the Stage's GPU on it (the queue priority's ladder runs here, on the
            // raised thread), every output's mode set. From a free virtual terminal only.
            None if on_displays => {
                let said = |e: String| {
                    eprintln!("lince-interface: the displays: {e}");
                    e
                };
                let mut cfg = lince_host_drm::DrmConfig::from_env().map_err(|e| said(format!("LINCE_DRM_*: {e}")))?;
                pointer_settings.apply(&mut cfg.input);
                crate::desktop_settings::apply_displays(&display_choices, &mut cfg);
                let (gpu, host) = lince_host_drm::open(cfg, DeviceConfig { wsi: false, validation: false }).map_err(|e| said(e.to_string()))?;
                let (stage, grants) = Stage::new(gpu, host, links, StageConfig::default(), ThreadStats::new(), stage_status).map_err(|e| said(e.to_string()))?;
                run_stage(stage, grants, setup)
            }
            None => {
                let gpu = Gpu::new(DeviceConfig { wsi: true, validation: false }).map_err(|e| e.to_string())?;
                let host = NestedHost::new(&gpu, nested).map_err(|e| e.to_string())?;
                let (stage, grants) = Stage::new(gpu, host, links, StageConfig::default(), ThreadStats::new(), stage_status).map_err(|e| e.to_string())?;
                run_stage(stage, grants, setup)
            }
        }
    })?;
    let started = match started_rx.recv_timeout(Duration::from_secs(60)) {
        Ok(started) => started,
        // The Stage ended before it started: its own reason (a device, a host), not a guess.
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            let why = match stage_join.join() {
                Ok(Err(e)) => e,
                Ok(Ok(_)) => "it ended".into(),
                Err(_) => "its thread panicked".into(),
            };
            return Err(io::Error::other(format!("the Stage did not start: {why}")));
        }
        Err(mpsc::RecvTimeoutError::Timeout) => return Err(io::Error::other("the Stage did not start: is a Wayland compositor running?")),
    };
    let stage_started_ms = since();
    // The window's decision on the Stage thread hears what ends this run and whether it keeps a
    // tray icon; then the icon's thread starts and the second launches' listener reaches the
    // Stage (`tray`). Both last until this function returns.
    let _ = started.adder.window(crate::tray::Message::Start { end: window_end, tray });
    let _tray = tray.then(|| crate::tray::start(started.adder.clone())).flatten();
    if let Some(instance) = instance {
        crate::tray::attach(instance, started.adder.clone());
    }
    // Each display at its saved magnification, where the host can magnify (the displays
    // themselves; a window's magnification is its parent desktop's).
    crate::desktop_settings::magnify_at_start(&started.adder, saved_magnifications);
    let rest = RestWatch::start(Arc::clone(&status))?;

    // Content from the start (P-32): the field catalogue, the components, the default elements, the
    // relation Area declared a Protein Area (its query, its graph arrangement, its cards and
    // arrows; the query waits in `held` until the adapter runs), the echo card.
    let (bus_tx, bus_rx) = bus_ring(&content_ends.wake, 4_096);
    let (actions_tx, actions_rx) = access_ring(&content_ends.wake, 64);
    let access = opts.access.then(|| Access::start(true, Some(actions_tx))).transpose()?;
    let held: Arc<Mutex<Held>> = Arc::default();
    let acks: Arc<OnceLock<Arc<adapter::Acks>>> = Arc::default();
    let content_held = Arc::clone(&held);
    let content_acks = Arc::clone(&acks);
    let combined_bus = crate::practice::route::Output::new(bus_tx);
    let (practice, practice_server) = crate::practice::channel(config.data_dir.clone(), interner.clone(), combined_bus.clone());
    let content_practice = practice.clone();
    let practice_acks = practice.clone();
    let access_sink = access.as_ref().map(Access::sink);
    let grants = started.grants;
    let (area_item, echo_item) = (started.area_item, started.echo_item);
    let area_title = rel.as_ref().map(|rel| rel.title.clone()).unwrap_or_default();
    let map_area_pid = rel.as_ref().map_or(Pid::NIL, |rel| rel.area);
    let placed_elements = started.elements.clone();
    let canvas = started.canvas;
    let terminal_item = started.terminal_item;
    let editor_item = started.editor_item;
    let image_items = started.image_items.clone();
    let adder = started.adder.clone();
    let restored_ids = started.restored.clone();
    let window_list = started.window_list.clone();
    let automation = started.automation.clone();
    let other_spaces = started.spaces;
    // The relation Area's workspace is shown at start unless the first output's record named
    // another (P-45): then its items wait for its first showing like any other workspace's.
    let start_outputs = started.outputs.clone();
    let first_shown = start_outputs.first().and_then(|(_, w)| *w).unwrap_or(canvas);
    let start_shown = first_shown == canvas;
    let castles_dir = config.data_dir.clone();
    let lesson_dir = config.data_dir.clone();
    // A terminal's program sees the Stage's compositor, so that windows it opens open inside Lince;
    // its threads are normal (`05n` §7).
    let term_env: Vec<(String, String)> = started.socket.iter().map(|s| ("WAYLAND_DISPLAY".to_string(), s.clone())).collect();
    let (desktop_socket, desktop_x_display, desktop_session) = (started.socket.clone(), started.x_display, opts.session);
    let term_nice = plan.map(|p| p.nice(crate::priority::Class::Normal));
    // Freed heap memory goes back to the system after a burst of Content's releases (P-58), unless
    // `--no-trim`; the trim thread is background work (`05n` §7).
    let trimmer = match opts.trim {
        true => Some(crate::memory::Trimmer::spawn(Box::new(move || {
            if let Some(plan) = plan {
                let _ = plan.apply(crate::priority::Class::Lowered);
            }
        }))?),
        false => None,
    };
    let content_trimmer = trimmer.clone();
    // The Record components save their Records by uid, through the adapter's map (`records`).
    let content_uids = Arc::clone(&interner);
    // The Cell's file grants for the events the Program carries (P-87), set when the Cell is open.
    let carry_grants = crate::carry::GrantsSlot::default();
    let content_carry_grants = Arc::clone(&carry_grants);
    // Whether the program runs as the desktop session, for Information (IF16).
    let park_session = opts.session;
    let effect_uids = Arc::clone(&interner);
    // Content's poster, for the scripted runs that use a component's own path (the palette's command).
    let (poster_tx, poster_rx) = mpsc::channel::<lince_content::jobs::Poster>();
    let content_join = thread::Builder::new().name("content".into()).spawn(move || -> Result<u64, String> {
        if let Some(plan) = plan {
            let _ = plan.apply(crate::priority::Class::Raised);
        }
        let mut c = Content::new(grants, fonts)?;
        let _ = poster_tx.send(c.w.poster());
        crate::practice::install(&mut c.w, content_practice, practice_workspaces);
        // What the Stage thread tells Content of its own accord (Overview after a move, DS-81).
        adder.content(c.w.poster());
        c.w.mono_face = MONO_FACE;
        // The device's time zone, for the clock times components show (the Command Castle's runs).
        crate::local_time::install(&mut c.w);
        // The Ithkuil script's face: labels take it when that language is chosen.
        c.w.set_script_face(Some(SCRIPT_FACE));
        // The CJK face (Han, Kana, Hangul): read the first time a text needs it (`cjk.rs`).
        crate::cjk::install(&mut c.w);
        let catalogue: Vec<(&str, u32)> = fields::FIELDS.iter().map(|(id, name)| (*name, *id)).collect();
        c.w.schema = FieldCatalogue::new(&catalogue);
        // The boards (P-69): installed before any of their items is declared; what components keep of
        // their own (a calendar's month, an assertion view's choice) saved as their settings.
        crate::boards::install(&mut c.w, first_shown);
        // Life (P-69): the Time Castle and its stopwatch, with the time-zone database.
        crate::life::install(&mut c.w);
        // Trust (P-69): the Trust Castle, opened for something when another component asks.
        crate::trust::install(&mut c.w, content_uids.clone());
        // Instinct: the handbook reader; its book comes from the lessons worker.
        crate::instinct::install(&mut c.w);
        // Insight (P-69): the edit panel's Information page, Inspection's toggles and the influence report.
        crate::insight::install(&mut c.w, park_session, content_uids.clone());
        crate::insight::hear_restart(&mut c.w, park_session, content_restart);
        // The Park tab's "Rendering" readout: the Stage's memory ledger in words (`rendering`).
        crate::rendering::install(&mut c.w);
        // A Record's properties attached to an element or a window (Item controls' page).
        crate::item_properties::install(&mut c.w, content_uids.clone());
        crate::spaces::components::install(&mut c.w, content_uids.clone());
        crate::sync::install(&mut c.w, content_backup, park_session, content_carry_grants.clone(), content_uids.clone());
        crate::fiote::install(&mut c.w, content_uids.clone(), &lesson_dir);
        let opening_uids = content_uids.clone();
        // The Record components (P-69): a Record's full view and the Extension Editor, placed when a component
        // emits "open-record" or "edit-extensions"; the Extension Editor from the store too.
        crate::records::install(&mut c.w, content_uids.clone());
        // Areas of influence the user draws: the components' host and the drawing layer (`areas`).
        crate::areas::install(&mut c.w);
        // The file components (P-69): the file explorer, the Operation Sand, the Command Castle and the
        // document viewer from the store; a file the explorer opens placed in what shows it.
        crate::files::install(&mut c.w, effect_uids.clone());
        // The Sands (P-69): the Square, the text Sands, the Image Sand and the Link Sand from the
        // store; their part of the drop chooser, and what a drop becomes placed where it fell.
        crate::canvas_host::topology::install(&mut c.w, topology_ui);
        crate::sands::install(&mut c.w, crate::world3d::assets_dir(&lesson_dir));
        crate::media::install(&mut c.w, content_uids.clone());
        // The scene documents of the workspaces (the edit panel's Scene document inspector).
        crate::scene_doc::install(&mut c.w, content_carry_grants.clone(), Some(adder.clone()));
        // What one component asks of another by a named event that no component's own side hears (P-87).
        crate::carry::install(&mut c.w, content_carry_grants);
        // The session programs and external commands the table's commands start (P-88).
        crate::desktop::install(&mut c.w, desktop_settings, desktop_problem, desktop_socket, desktop_x_display, desktop_session);
        // The desktop settings editors, hosted by the edit panel's Customization page: each
        // change saved to its file and applied where the desktop takes it while running.
        crate::desktop_settings::install(&mut c.w, Some(adder.clone()), &lesson_dir, on_displays);
        crate::background::install(&mut c.w, canvas_looks, Some(adder.clone()));
        // The opening rules (P-90): the rule Records in the user's order, handed to the glue
        // whenever they change.
        crate::opening::install(&mut c.w, opening_uids, opening_order, Some(adder.clone()));
        // The theme: restored before anything is built, saved as it changes; its canvas tokens
        // are the canvas background's theme (`theme`).
        crate::theme::install(&mut c.w, saved_theme, Some(adder.clone()));
        // The session lock reaches the commands' locked rule from the Stage thread (P-88).
        if let Some(flag) = crate::desktop::lock_flag(&c.w) {
            adder.locked(flag);
        }
        crate::drafts::keep(&mut c.w, saved_drafts, drafts_writer);
        crate::saving::install(&mut c.w, Some(adder.clone()));
        // A mesh effect's geometry reaches the Stage thread as its item's body in 3D views
        // (`effects::mesh`, stage DR-104; gated). Before the effects: their first matching asks.
        if crate::effects::mesh::shown() {
            let bodies = adder.clone();
            c.w.set_ext(std::rc::Rc::new(crate::effects::mesh::ToStage(std::rc::Rc::new(move |b| {
                bodies.bodies(b);
            }))));
        }
        let floating=adder.clone();
        c.w.set_ext(std::rc::Rc::new(crate::effects::floating::ToStage(std::rc::Rc::new(move|changes|{floating.floating(changes);}))));
        // The task reading of each item's effect, for the lights attached to it (the old light
        // drivers): before the effects, which send it.
        let readings = adder.clone();
        c.w.set_ext(std::rc::Rc::new(crate::effects::LightReadings(std::rc::Rc::new(move |r| {
            readings.light_readings(r);
        }))));
        // F5: the items that show a Record with an effect show it (P-73).
        let effects = adder.clone();
        crate::effects::install(&mut c.w, std::rc::Rc::new(move |changes| {
            effects.effects(changes);
        }));
        // Text kept legible over an effect that passed its check (stage DR-92; gated).
        crate::effect_text::install(&mut c.w);
        // The relation Area's workspace: declared now when it is shown, else at its first showing
        // (P-44, P-45), its Area through a declaration that waits.
        let workspace_elements = crate::elements::declare(&mut c.w, if start_shown { &placed_elements } else { &[] }, canvas);
        // What the Program says in a line (P-79): `World::notices`, said at each turn's end.
        crate::notice::install(&mut c.w, &workspace_elements);
        // What the import of the previous interface's workspaces did, said with the first lines.
        if let Some(line) = import_notice.clone() {
            c.w.notices.push(line);
        }
        let model = workspace_elements.model();
        let components = if start_shown {
            if let (Some(item), Some(def)) = (area_item, &def) {
                crate::spaces::components::surface::register(&mut c.w,item,map_area_pid,workspace,&initial_appearance);
                crate::boards::note_area(&mut c.w, canvas, item, map_area_pid, &area_title, &def.query);
            }
            // Without a relation view in the saved scene, the components alone.
            let components = match &def {
                Some(def) => crate::components::install_relation(&mut c, def, area_item.map(|i| (i, area_title.as_str())), &[]),
                None => lince_components::Components::install(&mut c.w),
            };
            if let (Some(item), Some(rules)) = (area_item, &relation_rules) {
                crate::records::restore_rules(&mut c.w, item, rules);
            }
            components
        } else {
            let components = lince_components::Components::install(&mut c.w);
            if let (Some(item), Some(def)) = (area_item, &def) {
                let (t, d, title, rules) = (components.clone(), def.clone(), area_title.clone(), relation_rules.clone());
                crate::spaces::later(
                    &mut c.w,
                    canvas,
                    Box::new(move |w: &mut lince_content::world::World| {
                        crate::spaces::components::surface::register(w,item,map_area_pid,workspace,&initial_appearance);
                        crate::boards::note_area(w, canvas, item, map_area_pid, &title, &d.query);
                        t.declare(w, item, &title, lince_components::Kind::ProteinArea(d));
                        if let Some(rules) = &rules {
                            crate::records::restore_rules(w, item, rules);
                        }
                    }),
                );
            }
            components
        };
        // F5's editor (P-78): a Record's effect program in a code editor of the components' documents,
        // previewed as it is typed and saved into the Record's extension.
        crate::effect_editor::install(&mut c.w, components.docs.clone(), effect_uids);
        // A terminal session made by Content starts its program through the Backend's terminal
        // module, on this thread's call; `start` returns at once (P-33).
        components.sessions.set_on_open(Box::new(move |key, def, io| {
            // A Terminal from the store runs the user's shell; the measured run's, its bare one (P-92).
            let program = crate::adapter::terminal::Program { cols: def.cols, rows: def.rows, env: term_env.clone(), nice: term_nice, command: crate::terminal::command(key, TERM_COMMAND), ..Default::default() };
            let _ = crate::adapter::terminal::start(io, program);
        }));
        // What the user adds at runtime (P-36): the store's kinds, the Organ's components, custom
        // Castles (P-37); declared with the components from the World; the earlier additions restored.
        c.w.set_ext(std::rc::Rc::new(crate::store::Placing { components: components.clone(), workspace: workspace_elements.clone(), canvas: std::cell::Cell::new(first_shown), adder: Some(adder.clone()), view: 0, sands: Default::default() }));
        c.w.set(model.store, crate::store::catalogue());
        // Desktop automation on the edit panel's Park page: who is connected, and "Revoke
        // automation connections" (the Compositor's X-11); the status follows the glue's.
        if let Some(link) = &automation {
            crate::programs::park_page(&mut c.w, link);
        }
        // The program windows and their titles (the edit panel's selection, the deletion dialog):
        // set whenever the glue's list changes, through this thread's poster.
        if let Some(list) = &window_list {
            let poster = c.w.poster();
            list.connect(Box::new(move |windows| {
                poster.post(move |w: &mut lince_content::world::World| {
                    if let Some(placing) = w.ext::<crate::store::Placing>() {
                        let m = placing.workspace.model();
                        w.set(m.windows, windows);
                    }
                });
            }));
            // The windows whose program does not answer the glue's pings (the Compositor's W-09),
            // shown by ordinary elements (Elements' EL-46); told only when the set changes.
            let poster = c.w.poster();
            list.connect_not_responding(Box::new(move |ids| {
                poster.post(move |w: &mut lince_content::world::World| {
                    if let Some(placing) = w.ext::<crate::store::Placing>() {
                        let m = placing.workspace.model();
                        w.set(m.not_responding, ids);
                    }
                });
            }));
        }
        if start_shown {
            for (n, id) in restored_items.iter().zip(&restored_ids) {
                if let Some(item) = *id {
                    crate::store::declare(&mut c.w, item, n);
                }
            }
        } else {
            let restored = restored_items.iter().cloned().zip(restored_ids.iter().copied()).collect();
            crate::spaces::hold(&mut c.w, crate::spaces::Placed { pid: workspace, stage: canvas, elements: placed_elements.clone(), restored, world: None });
        }
        crate::store::organ_drain(&mut c.w, components.organ.clone());
        if let Some(reader) = castle_reader {
            // File work never competes with the frontend (`05n` §7: background).
            let lower: Box<dyn FnOnce() + Send> = Box::new(move || {
                if let Some(plan) = plan {
                    let _ = plan.apply(crate::priority::Class::Lowered);
                }
            });
            c.w.set(components.castles.directory, Some(Arc::from(castles_dir.join(crate::castles::DIR).display().to_string())));
            let worker = crate::castles::Worker::spawn(crate::castles::Library::new(&castles_dir), crate::castles::journal_reader(reader), adder.clone(), c.w.poster(), 0, Arc::new(crate::store::declare), lower).map_err(|e| e.to_string())?;
            let resolver = adder.clone();
            crate::castles::drain(&mut c.w, components.castles.clone(), worker, std::rc::Rc::new(move |items: Vec<u32>, then: crate::adding::Pids| {
                resolver.pids(items, then);
            }));
        }
        if let Some(item) = terminal_item {
            let def = lince_components::terminal::TerminalDef { session: "shell".into(), cols: 100, rows: 30, face: MONO_FACE, size: 14.0 };
            components.declare(&mut c.w, item, "Terminal", lince_components::Kind::Terminal(def));
        }
        if let Some(item) = editor_item {
            let def = lince_components::editor::EditorDef { doc: "bench.rs".into(), text: editor_text(EDITOR_LINES).into(), syntax: lince_components::editor::Syntax::Rust, tab: 4, face: MONO_FACE, size: 14.0 };
            components.declare(&mut c.w, item, "bench.rs", lince_components::Kind::Editor(def));
        }
        // The pictures: each item one picture from Lince's files, through a Fetch.
        for (i, &item) in image_items.iter().enumerate() {
            let source = format!("files/pictures/pic-{i}.png");
            c.w.add_item(item, &format!("Picture {i}"), std::rc::Rc::new(move |w: &mut lince_content::world::World, _it, root| {
                use lince_content::style::{LayoutStyle, Sizing, Visual};
                w.image_source(root, LayoutStyle::default().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)), Visual::NONE, &source, 4 << 20, lince_content::image::ImageFit::Fill);
            }));
            // Drawn as a summary before it is ever built (zoomed out from the start), it shows a
            // thumbnail of its picture (C-107).
            c.w.summary_picture(item, &format!("files/pictures/pic-{i}.png"), 4 << 20, lince_content::image::ImageFit::Fill);
        }
        // The workspace model (P-41): its signals set, and what carries out its operations; each
        // saved workspace the Stage holds, with its Stage workspace and its elements' items (P-44).
        let mut feed = feed;
        feed.placed(workspace, canvas, crate::workspace::Items::of(&placed_elements));
        // The spatial ones show in 3D: the View controls say so (P-55).
        let mut spatial: Vec<u8> = Vec::new();
        for p in other_spaces {
            feed.placed(p.pid, p.stage, p.items());
            if p.world.is_some() {
                spatial.push(p.stage);
            }
            crate::spaces::hold(&mut c.w, p);
        }
        // The outputs' records (P-45), and the workspace the first output shows.
        feed.save_outputs = restore_outputs;
        feed.outputs = start_outputs.iter().map(|(key, _)| crate::workspace::OutputRec { key: key.clone(), saved: saved_outputs.get(key).cloned().unwrap_or_default() }).collect();
        feed.show(first_shown);
        let rest = crate::workspace::install(&mut c.w, &workspace_elements, feed, adder.clone());
        // The edit panel's shadow radius, blur radius and appearance fade, on the Stage (DR-91).
        crate::appearance::install(&mut c.w, workspace_elements.model().settings, adder.clone());
        // The program of a `wgsl` fence's live preview in a description (stage DR-94; gated).
        crate::effect_preview::install(&mut c.w, workspace_elements.model().settings);
        for ws in spatial {
            crate::workspace::mark_spatial(&mut c.w, ws, true);
        }
        // What the workspace components hand back (a confirmed removal) is carried out at the end of
        // each turn; a removed terminal's session ends with it.
        let sessions = components.sessions.clone();
        crate::elements::carry_out(&mut c.w, &workspace_elements, std::rc::Rc::new(move |items: &[u32]| {
            if terminal_item.is_some_and(|t| items.contains(&t)) {
                sessions.close("shell");
            }
            // A removed Terminal of the store's ends its shell (P-92).
            crate::terminal::close_removed(&sessions, items);
        }), Some(rest));
        // The lesson engine (P-50): the handbook and the saved progress read on its worker, which
        // then writes the progress; file work never competes with the frontend (`05n` §7).
        let lower_lessons: Box<dyn FnOnce() + Send> = Box::new(move || {
            if let Some(plan) = plan {
                let _ = plan.apply(crate::priority::Class::Lowered);
            }
        });
        crate::lesson::install(&mut c.w, &workspace_elements, adder.clone(), crate::lesson::Source::External, &lesson_dir, lower_lessons);
        if let Some(t) = content_trimmer {
            crate::memory::watch_releases(&mut c.w, t);
        }
        if let (Some(item), Some(def)) = (echo_item, &def) {
            // One editable field bound to a Record's title (`05o`: local echo): the relation
            // view's first result row, once it has rows.
            let sub = def.sub;
            let tpl = lince_components::card::compile(&mut c.w, &lince_components::card::CardDef { width: ECHO_SIZE[0], properties: vec![lince_components::card::Property::text("head").edit()], delete: false }, None);
            c.w.add_item(item, "Echo", std::rc::Rc::new(move |w: &mut lince_content::world::World, it, root| {
                let record = w.items.get(&it).and_then(|i| i.record).or_else(|| {
                    w.untrack(|w| {
                        let first = *w.sub_keys(sub).first()?;
                        Some(w.store.subs.get(&sub).and_then(|s| s.records.get(&first).copied()).unwrap_or(first))
                    })
                });
                if let Some(r) = record {
                    if let Some(i) = w.items.get_mut(&it) {
                        i.record = Some(r);
                    }
                    w.instantiate(tpl, root, r);
                }
            }));
        }
        let bus = BusEnds {
            rx: bus_rx,
            req: Box::new(move |r: Request| {
                if let Ok(mut h) = content_held.lock() {
                    h.send(r);
                }
            }),
            acked: Some(Arc::new(move |sub, rev| {
                practice_acks.ack(sub, rev, content_acks.get());
            })),
            access_actions: access_sink.is_some().then_some(actions_rx),
            access: access_sink,
        };
        let c = c.run(content_ends, Some(bus));
        Ok(c.turn)
    })?;
    let content_started_ms = since();
    let content_poster = poster_rx.recv_timeout(Duration::from_secs(10)).ok();

    // The first frame, the first frame showing the saved scene, and the default elements drawn
    // from Content's rows (the corner mark, shown always).
    let probe = |ctl: &mut lince_wire::Sender<StageCtl>| {
        let (reply, answer) = mpsc::channel();
        ctl.send(StageCtl::Probe { view: 0, reply });
        ctl.flush();
        answer.recv_timeout(Duration::from_secs(1)).ok()
    };
    // (The relation Area's workspace's: looked for only when it is shown at start, P-45.)
    let corner = started.elements.iter().find(|e| e.kind == lince_workspace::Kind::CornerMark).map(|e| e.item).filter(|_| start_shown);
    let (mut first_frame_ms, mut scene_shown_ms, mut elements_live_ms) = (None, None, None);
    let deadline = Instant::now() + Duration::from_secs(20);
    while (scene_shown_ms.is_none() || (corner.is_some() && elements_live_ms.is_none())) && Instant::now() < deadline {
        if scene_shown_ms.is_none()
            && let Some(p) = probe(&mut ctl)
            && p.frames > 0
        {
            first_frame_ms.get_or_insert_with(&since);
            if started.area_row.filter(|_| start_shown).is_none_or(|r| p.visible.iter().any(|(row, _)| *row == r)) {
                scene_shown_ms = Some(since());
            }
        }
        if elements_live_ms.is_none()
            && let Some(item) = corner
            && live_on_screen(&mut ctl, item)
        {
            elements_live_ms = Some(since());
        }
        thread::sleep(Duration::from_millis(2));
    }
    // Where the elements are, and whether each pinned one is where its saved pin puts it on this
    // output (the restart check).
    let elements_at_start = elements_record(&mut ctl, &started.elements, &elements_saved);
    let snapshot_to = |suffix: &str| opts.record.as_ref().filter(|_| opts.snapshot).map(|r| r.with_extension(format!("{suffix}.ppm")));
    if let Some(path) = snapshot_to("start")
        && let Err(e) = snapshot(&mut ctl, &status, &path)
    {
        eprintln!("lince-interface: no start snapshot: {e}");
    }

    // A Park session started by uwsm: its unit waits for the compositor, now listening and
    // showing the scene (`launch::tell_uwsm_ready`, off this thread).
    if opts.session
        && let Some(socket) = &started.socket
        && let Some(uwsm) = crate::launch::uwsm()
    {
        crate::launch::tell_uwsm_ready(uwsm, socket.clone(), started.x_display);
    }
    // Other programs: started on the Stage's socket, ended with the run.
    let mut children = Vec::new();
    if let Some(socket) = &started.socket {
        eprintln!("lince-interface: programs connect to WAYLAND_DISPLAY={socket}{}", started.x_display.map_or_else(String::new, |d| format!(" (X11: DISPLAY=:{d})")));
        for cmd in &opts.programs {
            // Without the Stage's driver settings (render's DR-79).
            children.push(crate::launch::at_base(|| crate::launch::program(cmd, socket, started.x_display).spawn())?);
        }
        // The product's `-- PROGRAM ARGUMENTS`: literal arguments, no shell.
        for application in &opts.applications {
            if let Some((program, arguments)) = application.split_first() {
                children.push(crate::launch::at_base(|| crate::launch::direct(program, arguments, None, socket, started.x_display).spawn())?);
            }
        }
        // Helpers the owner grants desktop automation: each on a connection of its own, which
        // carries its grants (the Compositor's X-11).
        if let Some(link) = &started.automation {
            for spec in &opts.helpers {
                let (grants, cmd) = spec.split_once('=').unwrap_or(("", spec));
                let grants = programs::parse_grants(grants).map_err(std::io::Error::other)?;
                children.push(crate::launch::at_base(|| programs::spawn_helper(link, grants, crate::launch::program(cmd, socket, started.x_display)))?);
            }
        }
    }

    // The Cell, opened meanwhile; then the adapter, and Content's held requests go to it.
    let (backend, cell_opened) = opening.join().map_err(|_| io::Error::other("the Cell's opening thread panicked"))?;
    let backend = backend?;
    // The interface's language: the Cell's setting, read while the Cell opened, reaches Content;
    // what was built in English meanwhile is built again in it (`World::set_language`). A change
    // made while the program runs is applied by the component that saves it, the same way.
    let language = lince_i18n::catalog().language;
    if language != lince_i18n::Language::English
        && let Some(poster) = &content_poster
    {
        poster.post(move |w: &mut lince_content::world::World| w.set_language(language));
    }
    let cell_open_ms = cell_opened.saturating_duration_since(t_start).as_secs_f64() * 1e3;
    if let Some(slot) = &started.file_grants {
        let _ = slot.set(backend.cell().engine.file_grants.clone());
    }
    started.minter.engine_ready(backend.cell().engine.file_grants.clone());
    let _ = carry_grants.set(backend.cell().engine.file_grants.clone());
    let practice_worker = content_poster.clone().map(|poster| backend.handle().spawn(practice_server.serve(poster)));
    let output_display = if on_displays {
        started.socket.clone().map(crate::canvas_host::physical::Display::Direct)
    } else if interactive {
        Some(crate::canvas_host::physical::Display::Nested)
    } else { None };
    let canvas_worker = canvas_writer.map(|writer| crate::canvas_host::start(&backend.handle(), backend.cell().clone(), started.adder.clone(), workspace, writer, topology_jobs,crate::world3d::assets_dir(&config.data_dir),output_display)).transpose().map_err(io::Error::other)?;
    let link = adapter::start_at(&backend.handle(), backend.cell().clone(), Box::new(combined_bus), Arc::clone(&interner), Some(config.data_dir.clone()));
    let _ = acks.set(Arc::clone(&link.acks));
    held.lock().map_err(|_| io::Error::other("the held requests' lock is poisoned"))?.connect(link.requests.clone());
    // What the run was asked to open by itself (the product's `--showoff`, `--laboratory-fiote`),
    // as the user would from the Laboratory's panel and the store.
    if let Some(poster) = &content_poster {
        if opts.opens.showoff {
            poster.post(|w: &mut lince_content::world::World| crate::driver::showoff::open(w));
        }
        if opts.opens.laboratory {
            poster.post(|w: &mut lince_content::world::World| crate::driver::laboratory::open(w));
        }
    }

    // The cards: the adapter's snapshot; the Stage's graph cards shown (settled in Dynamics
    // first); then built, with their text (`05h` §5).
    let not_cards: Vec<u32> = [area_item, echo_item].into_iter().flatten().collect();
    let own_rows: Vec<u32> = [started.area_row, started.echo_row].into_iter().flatten().collect();
    // None of it to wait for when another workspace is shown at start (P-45), nor in a driven
    // case, whose steps wait for what they need.
    // Nor in the product's window, which measures nothing and must hear its end at once, nor
    // without a relation view, which has no cards.
    let wait = |s: u64| if start_shown && opts.drive.is_none() && !opts.until_end && rel.is_some() { Duration::from_secs(s) } else { Duration::ZERO };
    let deadline = Instant::now() + wait(120);
    while link.stats.snapshots.load(Ordering::Relaxed) == 0 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    let snapshot_ms = since();
    let (mut shown_ms, mut shown_at, mut first_useful_ms) = (None, None, None);
    let (mut shown, mut live, mut glyphs, mut edges) = (0, 0, 0, 0);
    // The glyphs drawn when the cards first show (the Area's own labels): built cards add their
    // text to them.
    let mut glyphs_base = None;
    let mut recentred = None;
    let deadline = Instant::now() + wait(60);
    while Instant::now() < deadline {
        if let Some(p) = probe(&mut ctl) {
            let cards: Vec<lince_wire::Lod> = p.visible.iter().filter(|(row, _)| !own_rows.contains(row)).map(|(_, l)| *l).collect();
            shown = cards.len();
            live = cards.iter().filter(|l| **l == lince_wire::Lod::Live).count();
            glyphs = p.prims.iter().filter(|q| q.kind_bits() == lince_wire::Kind::Glyph as u32).count();
            edges = p.prims.iter().filter(|q| q.kind_bits() == lince_wire::Kind::Edge as u32).count();
            if shown > 0 && shown_at.is_none() {
                shown_ms = Some(since());
                shown_at = Some(lince_wire::now_ns());
                glyphs_base = Some(glyphs);
            }
            // At H1's overview zoom no card is built: the cards' boxes are the useful frame. Else
            // built cards with their text: Live cards, and at least 20 glyphs more than the Area's.
            let built = live > 0 && glyphs_base.is_some_and(|b| glyphs >= b + 20);
            if (built || (h1 && shown > 0)) && p.frames > 0 {
                first_useful_ms = Some(since());
                break;
            }
            // No card under the camera three seconds after they showed: to the cards.
            if !h1
                && recentred.is_none()
                && shown_at.is_some_and(|t| lince_wire::now_ns().saturating_sub(t) > 3_000_000_000)
                && let Some(c) = {
                    let boxes = strip(&card_boxes(&mut ctl, &not_cards));
                    centroid(&boxes).and_then(|m| nearest(&boxes, m))
                }
            {
                step_camera(&mut ctl, c.0, zoom);
                recentred = Some(c.0);
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    let shown_at = shown_at.unwrap_or_else(lince_wire::now_ns);
    // The backend kept busy while the script runs, when asked.
    let load = rel.as_ref().filter(|_| opts.backend_load > 0).map(|rel| backend.load(opts.backend_load, &rel.query));
    if !opts.until_end {
        thread::sleep(Duration::from_millis(1_500));
    }
    let mut phases = Vec::new();
    let mut wheel_steps: Vec<Ns> = Vec::new();
    let mut keystrokes: Vec<Ns> = Vec::new();
    let mut keystrokes_moving: Vec<Ns> = Vec::new();
    // At rest: CPU and wakeups per second (H3's idle phase).
    let mut idle: Option<serde_json::Value> = None;
    let mut released: Vec<(&'static str, Ns)> = Vec::new();
    let mut cards_found = 0;
    let mut script_camera = None;
    // H1: whether the pointer picked the card up.
    let mut h1_held = None;
    // Each phase's inputs with their latency split, read from the Stage when the phase ends.
    let mut latency: Vec<(&'static str, Vec<(lince_stage::input::latency::InputTrace, Option<lince_stage::input::latency::LatencySplit>)>)> = Vec::new();
    let now = lince_wire::now_ns;
    let step = |ctl: &mut lince_wire::Sender<StageCtl>, m: StageCtl| {
        ctl.flush();
        ctl.send(m);
    };
    let screen = Screen { size: started.output.0, scale: started.output.1 };
    let pointer = |ctl: &mut lince_wire::Sender<StageCtl>, pos: [f64; 2], kind: PointerCtl| step(ctl, StageCtl::Pointer { output: 0, pos, kind });
    // `--switch` (P-56, P-57) runs after the session's own phases (the pictures landed, the
    // programs shown) instead of the scripted ones.
    let mut switches: Vec<(&'static str, Ns, [serde_json::Value; 4])> = Vec::new();
    let mut audits: Vec<(&'static str, serde_json::Value)> = Vec::new();
    if started.empty.is_some() {
        rest.wait(shown_at, REST_CAP);
    } else if opts.script && h1 {
        // H1 (`05o` §3): the layout runs ten seconds from the cards shown; one card is held (the
        // Stage's move, right button; an unbuilt card is hit over its box, the Stage's DS-28)
        // and carried along a 1,200-unit diagonal through the cluster over four seconds while
        // the Stage's sweep pans the canvas 3,000 units; then the layout settles, until it rests
        // (at most REST_CAP).
        let start = now();
        thread::sleep(Duration::from_nanos((shown_at + 10_000_000_000).saturating_sub(now())));
        phases.push(Phase { name: "layout", start, end: now() });
        let boxes = card_boxes(&mut ctl, &not_cards);
        cards_found = boxes.len();
        let mid = centroid(&strip(&boxes)).unwrap_or(centre);
        if let Some((item, _)) = boxes.iter().min_by(|(_, a), (_, b)| {
            let d = |p: &[f64; 2]| (p[0] - mid[0] + 425.0).powi(2) + (p[1] - mid[1] + 425.0).powi(2);
            d(&a.0).total_cmp(&d(&b.0))
        }) && let Some((card, _)) = item_box(&mut ctl, *item)
        {
            // Pressed where the card is now, then carried: the pointer goes where the card's next
            // place is under the camera as the sweep moves it.
            let p0 = screen.to_screen(card, centre, zoom);
            let start = now();
            pointer(&mut ctl, p0, PointerCtl::Motion);
            pointer(&mut ctl, p0, PointerCtl::Press { button: lince_wire::button::RIGHT });
            let (x0, x1, speed) = (centre[0] - 1_500.0, centre[0] + 1_500.0, 750.0);
            step(&mut ctl, StageCtl::Sweep { view: 0, x0, x1, speed });
            let t0 = Instant::now();
            let mut at = p0;
            for k in 0..=480 {
                let f = k as f64 / 480.0;
                let camera = [sweep_at(x0, x1, speed, centre[0], t0.elapsed().as_secs_f64()), centre[1]];
                at = screen.to_screen([card[0] + f * 850.0, card[1] + f * 850.0], camera, zoom);
                pointer(&mut ctl, at, PointerCtl::Motion);
                // Picked up: after 20 steps the card has followed the pointer (about 50 units).
                if k == 20 {
                    h1_held = item_box(&mut ctl, *item).map(|(p, _)| ((p[0] - card[0]).powi(2) + (p[1] - card[1]).powi(2)).sqrt() > 20.0);
                }
                thread::sleep(Duration::from_micros(8_333));
            }
            pointer(&mut ctl, at, PointerCtl::Release { button: lince_wire::button::RIGHT });
            released.push(("drag+pan", now()));
            step(&mut ctl, StageCtl::SweepStop { view: 0 });
            phases.push(Phase { name: "drag+pan", start, end: now() });
            latency.push(take_latency(&mut ctl, phases.last()));
            let start = now();
            rest.wait(now(), REST_CAP);
            phases.push(Phase { name: "settling", start, end: now() });
        }
    } else if opts.script {
        // H3 through real input (`05o` §3): the Stage's pointer path, hit testing and gestures,
        // over the cards where the layout put them, once it rests (at most REST_CAP); the camera
        // on them unless one was asked for.
        rest.wait(shown_at, REST_CAP);
        let boxes = strip(&card_boxes(&mut ctl, &not_cards));
        cards_found = boxes.len();
        let centre = opts.centre.or(recentred).or_else(|| centroid(&boxes).and_then(|m| nearest(&boxes, m)).map(|c| c.0)).unwrap_or(centre);
        script_camera = Some(centre);
        step_camera(&mut ctl, centre, zoom);
        thread::sleep(Duration::from_millis(1_500));
        // Pan: a press on the background, then the pointer back and forth ±600 px at 750 px a
        // second for four seconds (3,000 units at zoom 1), at 120 Hz.
        let boxes = strip(&card_boxes(&mut ctl, &not_cards));
        let bg = screen.background(&boxes, centre, zoom).unwrap_or(screen.centre());
        pointer(&mut ctl, bg, PointerCtl::Motion);
        thread::sleep(Duration::from_millis(100));
        let start = now();
        pointer(&mut ctl, bg, PointerCtl::Press { button: lince_wire::button::LEFT });
        let t0 = Instant::now();
        let mut at = bg;
        while t0.elapsed() < Duration::from_secs(4) {
            at = [bg[0] + triangle(t0.elapsed().as_secs_f64(), 750.0, 600.0), bg[1]];
            pointer(&mut ctl, at, PointerCtl::Motion);
            thread::sleep(Duration::from_micros(8_333));
        }
        pointer(&mut ctl, at, PointerCtl::Release { button: lince_wire::button::LEFT });
        phases.push(Phase { name: "pan", start, end: now() });
        thread::sleep(Duration::from_millis(500));
        latency.push(take_latency(&mut ctl, phases.last()));
        // Zoom: 16 wheel steps of × 1.2 around a background point from 0.164 to 3.0 and back.
        step_camera(&mut ctl, centre, 0.164);
        thread::sleep(Duration::from_millis(300));
        let boxes = strip(&card_boxes(&mut ctl, &not_cards));
        let bg = screen.background(&boxes, centre, 0.164).unwrap_or(screen.centre());
        pointer(&mut ctl, bg, PointerCtl::Motion);
        thread::sleep(Duration::from_millis(100));
        let start = now();
        for dir in [-1.0f32, 1.0] {
            for _ in 0..16 {
                // When each step was sent, for its latency to the frame that shows it.
                wheel_steps.push(now());
                pointer(&mut ctl, bg, PointerCtl::Wheel { steps: [0.0, dir] });
                thread::sleep(Duration::from_millis(120));
            }
        }
        phases.push(Phase { name: "zoom", start, end: now() });
        thread::sleep(Duration::from_millis(500));
        latency.push(take_latency(&mut ctl, phases.last()));
        // Drag: at zoom 0.5 one card is pressed (right button: the Stage's move; a graph card is
        // held in Dynamics, pushing its neighbours) and carried along a 1,200-unit diagonal
        // (425 px each way) over four seconds, at 120 Hz; released into the layout.
        step_camera(&mut ctl, centre, 0.5);
        thread::sleep(Duration::from_millis(300));
        let aim = [screen.centre()[0] - 212.0, screen.centre()[1] - 212.0];
        let boxes = strip(&card_boxes(&mut ctl, &not_cards));
        if let Some(p0) = screen.card_near(&boxes, centre, 0.5, aim) {
            pointer(&mut ctl, p0, PointerCtl::Motion);
            thread::sleep(Duration::from_millis(100));
            let start = now();
            pointer(&mut ctl, p0, PointerCtl::Press { button: lince_wire::button::RIGHT });
            let mut at = p0;
            for k in 0..=480 {
                let f = k as f64 / 480.0;
                at = [p0[0] + f * 425.0, p0[1] + f * 425.0];
                pointer(&mut ctl, at, PointerCtl::Motion);
                thread::sleep(Duration::from_micros(8_333));
            }
            pointer(&mut ctl, at, PointerCtl::Release { button: lince_wire::button::RIGHT });
            released.push(("drag", now()));
            phases.push(Phase { name: "drag", start, end: now() });
        }
        thread::sleep(Duration::from_millis(500));
        latency.push(take_latency(&mut ctl, phases.last()));
        // Idle: once the layout rests again after the drag (at most REST_CAP), five seconds with
        // nothing to do: the process's CPU time and wakeups per second, by thread.
        rest.wait(now(), REST_CAP);
        let start = now();
        let before = ProcSample::take();
        thread::sleep(Duration::from_secs(5));
        idle = Some(ProcSample::take().since(&before));
        phases.push(Phase { name: "idle", start, end: now() });
        // Local echo (`05o`): the echo card's field takes the keyboard (a press on it), then
        // twenty keystrokes 120 ms apart; each is measured from its sending to the frame that
        // shows it. The field's text is the Record's title: Content shows it at once and saves
        // it through the backend behind (the backend's speed is not in this figure).
        if echo_item.is_some() {
            step_camera(&mut ctl, ECHO_AT, 1.0);
            thread::sleep(Duration::from_millis(1_000));
            let c = screen.centre();
            let field = [c[0] - f64::from(ECHO_SIZE[0]) / 2.0 + 40.0, c[1] - f64::from(ECHO_SIZE[1]) / 2.0 + 24.0];
            pointer(&mut ctl, field, PointerCtl::Motion);
            pointer(&mut ctl, field, PointerCtl::Press { button: lince_wire::button::LEFT });
            pointer(&mut ctl, field, PointerCtl::Release { button: lince_wire::button::LEFT });
            thread::sleep(Duration::from_millis(500));
            let start = now();
            for ch in " lince echo now".chars() {
                let Some(code) = key_code(ch) else { continue };
                let text: Box<str> = ch.to_string().into();
                let t = now();
                keystrokes.push(t);
                step(&mut ctl, StageCtl::KeyEvent { keysym: ch as u32, code, pressed: true, repeat: false, mods: lince_wire::Mods(0), text: Some(text), t_dev: t });
                step(&mut ctl, StageCtl::KeyEvent { keysym: ch as u32, code, pressed: false, repeat: false, mods: lince_wire::Mods(0), text: None, t_dev: now() });
                thread::sleep(Duration::from_millis(120));
            }
            thread::sleep(Duration::from_millis(300));
            phases.push(Phase { name: "local echo", start, end: now() });
            latency.push(take_latency(&mut ctl, phases.last()));
            // Typing while the canvas moves: the same field keeps the keyboard while the Stage's
            // sweep carries the camera ±200 units at 400 units a second; twenty more keystrokes.
            step(&mut ctl, StageCtl::Sweep { view: 0, x0: ECHO_AT[0] - 200.0, x1: ECHO_AT[0] + 200.0, speed: 400.0 });
            thread::sleep(Duration::from_millis(300));
            let start = now();
            for ch in " typing while it moves".chars() {
                let Some(code) = key_code(ch) else { continue };
                let text: Box<str> = ch.to_string().into();
                let t = now();
                keystrokes_moving.push(t);
                step(&mut ctl, StageCtl::KeyEvent { keysym: ch as u32, code, pressed: true, repeat: false, mods: lince_wire::Mods(0), text: Some(text), t_dev: t });
                step(&mut ctl, StageCtl::KeyEvent { keysym: ch as u32, code, pressed: false, repeat: false, mods: lince_wire::Mods(0), text: None, t_dev: now() });
                thread::sleep(Duration::from_millis(120));
            }
            thread::sleep(Duration::from_millis(300));
            step(&mut ctl, StageCtl::SweepStop { view: 0 });
            phases.push(Phase { name: "typing while moving", start, end: now() });
            latency.push(take_latency(&mut ctl, phases.last()));
        }
    }
    // The default elements' check (P-31): the toolbar revealed by hovering the corner mark, then
    // carried by the Stage's move (a right press on its Edit toggle: the toolbar is transparent
    // between its controls) to a new place, 240 px right and 160 px up from its default place, or
    // back there when the saved scene had it moved; the Stage saves its pin, and the next run
    // restores it (`elements.at_start` of that run).
    let mut elements_moved = None;
    let toolbar = started.elements.iter().find(|e| e.kind == lince_workspace::Kind::Toolbar).map(|e| e.item);
    if opts.elements
        && let (Some(corner), Some(item)) = (corner, toolbar)
        && let (Some((corner_at, _)), Some((from, size))) = (item_box(&mut ctl, corner), item_box(&mut ctl, item))
    {
        let offset = elements_saved.iter().find(|s| s.kind == lince_workspace::Kind::Toolbar).and_then(|s| s.pin).map_or([0.0, 0.0], |p| p.offset);
        let delta = if offset == [0.0, 0.0] { [240.0, -160.0] } else { [-f64::from(offset[0]), -f64::from(offset[1])] };
        let scale = f64::from(screen.scale);
        pointer(&mut ctl, [corner_at[0] * scale, corner_at[1] * scale], PointerCtl::Motion);
        thread::sleep(Duration::from_millis(300));
        let p0 = toggle_at(from, size).map(|c| c * scale);
        let before = pushed.load(Ordering::Relaxed);
        pointer(&mut ctl, p0, PointerCtl::Motion);
        thread::sleep(Duration::from_millis(100));
        let start = now();
        pointer(&mut ctl, p0, PointerCtl::Press { button: lince_wire::button::RIGHT });
        let mut at = p0;
        for k in 1..=60 {
            let f = f64::from(k) / 60.0;
            at = [p0[0] + delta[0] * scale * f, p0[1] + delta[1] * scale * f];
            pointer(&mut ctl, at, PointerCtl::Motion);
            thread::sleep(Duration::from_micros(8_333));
        }
        pointer(&mut ctl, at, PointerCtl::Release { button: lince_wire::button::RIGHT });
        phases.push(Phase { name: "element move", start, end: now() });
        let deadline = Instant::now() + Duration::from_secs(2);
        while pushed.load(Ordering::Relaxed) == before && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        let to = item_box(&mut ctl, item).map(|b| b.0);
        elements_moved = Some(serde_json::json!({ "from": from, "delta": delta, "to": to, "batches_saved": pushed.load(Ordering::Relaxed) - before }));
    }
    // The terminal (`--terminal`): its shell takes the keyboard (a press on it); a line is typed,
    // each key timed to the first composed frame that draws one glyph more (the shell's echo,
    // through the pseudo-terminal and the emulator); then `seq 1 100000` floods it, timed until the
    // screen has rested 500 ms (at most 60 s), with the process's CPU by thread meanwhile.
    let mut terminal = None;
    if started.terminal_item.is_some() {
        step_camera(&mut ctl, TERM_AT, 1.0);
        // The shell's prompt.
        thread::sleep(Duration::from_millis(1_500));
        let c = screen.centre();
        pointer(&mut ctl, c, PointerCtl::Motion);
        pointer(&mut ctl, c, PointerCtl::Press { button: lince_wire::button::LEFT });
        pointer(&mut ctl, c, PointerCtl::Release { button: lince_wire::button::LEFT });
        thread::sleep(Duration::from_millis(300));
        let glyphs = |ctl: &mut lince_wire::Sender<StageCtl>| probe(ctl).map(|p| p.prims.iter().filter(|q| q.kind_bits() == lince_wire::Kind::Glyph as u32).count());
        let mut echo = Vec::new();
        let start = now();
        for ch in "echo lince".chars() {
            let before = glyphs(&mut ctl).unwrap_or(0);
            let t = Instant::now();
            type_key(&mut ctl, ch);
            // A space draws nothing: not timed.
            if ch != ' ' {
                let mut seen = None;
                while t.elapsed() < Duration::from_millis(500) {
                    if glyphs(&mut ctl).is_some_and(|g| g > before) {
                        seen = Some(t.elapsed().as_secs_f64() * 1e3);
                        break;
                    }
                    thread::sleep(Duration::from_millis(1));
                }
                echo.push(seen);
            }
            thread::sleep(Duration::from_millis(120));
        }
        type_key(&mut ctl, '\r');
        thread::sleep(Duration::from_millis(500));
        phases.push(Phase { name: "terminal typing", start, end: now() });
        latency.push(take_latency(&mut ctl, phases.last()));
        let before = ProcSample::take();
        let start = now();
        for ch in "seq 1 100000\r".chars() {
            type_key(&mut ctl, ch);
            thread::sleep(Duration::from_millis(10));
        }
        let t0 = Instant::now();
        let mut quiet_since: Option<Instant> = None;
        while t0.elapsed() < Duration::from_secs(60) {
            match (status.idle[0].load(Ordering::Relaxed), quiet_since) {
                (true, None) => quiet_since = Some(Instant::now()),
                (false, _) => quiet_since = None,
                _ => {}
            }
            if quiet_since.is_some_and(|q| q.elapsed() >= Duration::from_millis(500)) {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let rested = quiet_since.filter(|q| q.elapsed() >= Duration::from_millis(500));
        let flood_ms = rested.map(|q| q.duration_since(t0).as_secs_f64() * 1e3);
        let cpu = ProcSample::take().since(&before);
        phases.push(Phase { name: "terminal flood", start, end: rested.map_or_else(now, |q| now().saturating_sub(q.elapsed().as_nanos() as u64)) });
        terminal = Some(serde_json::json!({ "echo_ms": echo, "flood_ms": flood_ms, "flood_cpu": cpu }));
    }
    // The code editor (`--editor`): it takes the keyboard (a press in its text), then 60 wheel
    // steps down and back 120 ms apart over it, then twenty keystrokes 120 ms apart; frames and
    // each input's latency per phase.
    if started.editor_item.is_some() {
        step_camera(&mut ctl, EDITOR_AT, 1.0);
        thread::sleep(Duration::from_millis(1_000));
        let c = screen.centre();
        pointer(&mut ctl, c, PointerCtl::Motion);
        pointer(&mut ctl, c, PointerCtl::Press { button: lince_wire::button::LEFT });
        pointer(&mut ctl, c, PointerCtl::Release { button: lince_wire::button::LEFT });
        thread::sleep(Duration::from_millis(300));
        let start = now();
        for dir in [1.0f32, -1.0] {
            for _ in 0..30 {
                pointer(&mut ctl, c, PointerCtl::Wheel { steps: [0.0, dir] });
                thread::sleep(Duration::from_millis(120));
            }
        }
        thread::sleep(Duration::from_millis(300));
        phases.push(Phase { name: "editor scroll", start, end: now() });
        latency.push(take_latency(&mut ctl, phases.last()));
        let start = now();
        for ch in "let edited be true ".chars() {
            type_key(&mut ctl, ch);
            thread::sleep(Duration::from_millis(120));
        }
        thread::sleep(Duration::from_millis(300));
        phases.push(Phase { name: "editor typing", start, end: now() });
        latency.push(take_latency(&mut ctl, phases.last()));
    }
    // The pictures (`--images N`): the camera on the whole grid, then the time until every picture
    // has landed (fetched through the adapter, decoded at the size shown, uploaded), at most
    // 30 s; then the canvas swept ±400 units at 400 units a second for four seconds over them.
    let mut images = None;
    if !started.image_items.is_empty() {
        let n = started.image_items.len() as u32;
        let size = logical_output(&mut ctl).map_or([1_920.0, 1_052.0], |s| [f64::from(s[0]), f64::from(s[1])]);
        let (c, z, shown) = images_camera(n, size);
        let (landed0, failed0) = (status.images_landed.load(Ordering::Relaxed), status.images_failed.load(Ordering::Relaxed));
        let t0 = Instant::now();
        let start = now();
        step_camera(&mut ctl, c, z);
        while status.images_landed.load(Ordering::Relaxed) - landed0 < u64::from(shown) && t0.elapsed() < Duration::from_secs(30) {
            thread::sleep(Duration::from_millis(2));
        }
        let landed = status.images_landed.load(Ordering::Relaxed) - landed0;
        let landed_ms = (landed >= u64::from(shown)).then(|| t0.elapsed().as_secs_f64() * 1e3);
        phases.push(Phase { name: "images landing", start, end: now() });
        thread::sleep(Duration::from_millis(500));
        step(&mut ctl, StageCtl::Sweep { view: 0, x0: c[0] - 400.0, x1: c[0] + 400.0, speed: 400.0 });
        let start = now();
        thread::sleep(Duration::from_secs(4));
        step(&mut ctl, StageCtl::SweepStop { view: 0 });
        phases.push(Phase { name: "images pan", start, end: now() });
        images = Some(serde_json::json!({ "pictures": n, "shown": shown, "zoom": z, "landed": landed, "landed_ms": landed_ms, "failed": status.images_failed.load(Ordering::Relaxed) - failed0 }));
    }
    // The canvas swept while other programs' windows play (`--pan-seconds`).
    let mut pan_cpu = None;
    if opts.pan_seconds > 0 {
        if !opts.programs.is_empty() {
            // The programs started with the window: give them time to show and play.
            thread::sleep(Duration::from_secs(6));
        }
        let c = opts.centre.unwrap_or(centre);
        step(&mut ctl, StageCtl::Sweep { view: 0, x0: c[0] - 400.0, x1: c[0] + 400.0, speed: 400.0 });
        let before = ProcSample::take();
        let start = now();
        thread::sleep(Duration::from_secs(opts.pan_seconds));
        step(&mut ctl, StageCtl::SweepStop { view: 0 });
        phases.push(Phase { name: "pan", start, end: now() });
        latency.push(take_latency(&mut ctl, phases.last()));
        pan_cpu = Some(ProcSample::take().since(&before));
    }
    // The memory of a hidden workspace (`--switch`; `main`'s ask after shell's DS-66, which frees a
    // hidden workspace's Stage streams 2 s after its last view leaves): once the session rests
    // (the layout at rest, the pictures landed, the programs shown), the canvas goes to the empty
    // workspace for 4.5 s and back. Around each switch: the process's memory, the GPU's and what
    // Content holds, before, once the switch's first frame is composed, 3 s later and 4 s later
    // (after the trim that follows Content's release, P-58). The whole audit (P-57) at rest, 3 s
    // after the switch away and 3 s after the switch back; at the end, once more after a trim
    // asked for there, which shows what the allocator still kept.
    if let Some(empty) = started.empty {
        if !opts.programs.is_empty() {
            // The programs started with the window: give them time to show.
            thread::sleep(Duration::from_secs(4));
        }
        thread::sleep(Duration::from_millis(500));
        // At rest means after the start-up trim (P-58: 8 s after Content starts, once its pokes
        // have stopped for 250 ms), so the sample is the program's state at rest, not the
        // start-up's garbage; a `--no-trim` run waits as long.
        thread::sleep(Duration::from_nanos((t_start_ns + REST_AFTER_START_NS).saturating_sub(now())));
        audits.push(("rest", crate::memory::audit(content_poster.as_ref())));
        audits.push(("rest_code", crate::memory::code_residency()));
        for (name, to) in [("switch-away", empty), ("switch-back", started.canvas)] {
            let before = crate::memory::brief(content_poster.as_ref());
            let frames0 = probe(&mut ctl).map_or(0, |p| p.frames);
            let start = now();
            step(&mut ctl, StageCtl::Workspaces(lince_stage::shell::workspaces::WorkspacesCtl::Show { view: 0, workspace: to }));
            let deadline = Instant::now() + Duration::from_secs(2);
            while probe(&mut ctl).is_some_and(|p| p.frames <= frames0) && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(2));
            }
            let after = crate::memory::brief(content_poster.as_ref());
            thread::sleep(Duration::from_nanos((start + 3_000_000_000).saturating_sub(now())));
            let later = crate::memory::brief(content_poster.as_ref());
            audits.push((if name == "switch-away" { "hidden_3s" } else { "back_3s" }, crate::memory::audit(content_poster.as_ref())));
            thread::sleep(Duration::from_nanos((start + 4_000_000_000).saturating_sub(now())));
            let last = crate::memory::brief(content_poster.as_ref());
            thread::sleep(Duration::from_millis(500));
            phases.push(Phase { name, start, end: now() });
            switches.push((name, start, [before, after, later, last]));
        }
        let asked = crate::memory::trim_now();
        audits.push(("trimmed_at_end", serde_json::json!({ "trim": asked.record(t_start_ns), "audit": crate::memory::audit(content_poster.as_ref()) })));
    }
    // The window kept open (`--seconds`): a phase of its own, with the process's CPU by thread
    // (another program playing in a window, for example).
    let hold = Duration::from_secs(opts.seconds);
    let mut hold_cpu = None;
    // The default toolbar removed by the user's path (`--elements-remove`): revealed from the
    // corner; edit mode on through its Edit toggle; a press on its body between the toggle and the
    // next control selects it (its box is its body in edit mode only: `hit_flags::EDIT_BODY`,
    // stage DS-38); Delete; then the deletion dialog's Delete from the keyboard (focus starts on
    // Cancel: Tab, then Return, or Space if Return did nothing); edit mode off. The Stage saves
    // the removal; the next run's `elements.at_start` has no toolbar.
    let mut elements_removed = None;
    if opts.elements_remove
        && let (Some(corner), Some(item)) = (corner, toolbar)
        && let (Some((corner_at, _)), Some((at, size))) = (item_box(&mut ctl, corner), item_box(&mut ctl, item))
    {
        let scale = f64::from(screen.scale);
        pointer(&mut ctl, [corner_at[0] * scale, corner_at[1] * scale], PointerCtl::Motion);
        thread::sleep(Duration::from_millis(300));
        let p = toggle_at(at, size).map(|c| c * scale);
        let gap = body_gap(at, size).map(|c| c * scale);
        pointer(&mut ctl, p, PointerCtl::Motion);
        thread::sleep(Duration::from_millis(100));
        let before = pushed.load(Ordering::Relaxed);
        let start = now();
        pointer(&mut ctl, p, PointerCtl::Press { button: lince_wire::button::LEFT });
        pointer(&mut ctl, p, PointerCtl::Release { button: lince_wire::button::LEFT });
        thread::sleep(Duration::from_millis(300));
        pointer(&mut ctl, gap, PointerCtl::Motion);
        pointer(&mut ctl, gap, PointerCtl::Press { button: lince_wire::button::LEFT });
        pointer(&mut ctl, gap, PointerCtl::Release { button: lince_wire::button::LEFT });
        thread::sleep(Duration::from_millis(200));
        // Who has the keyboard once the toolbar is selected (edit mode gives it to the edit panel,
        // EM9), then Delete: the dialog takes the keyboard when it opens.
        let element_of = |item: Option<u32>| item.map(|i| started.elements.iter().find(|e| e.item == i).map_or_else(|| format!("item {i}"), |e| crate::elements::kind_name(e.kind).to_string()));
        let focus_selected = element_of(keyboard_focus(&mut ctl));
        press_key(&mut ctl, 0xffff, 111);
        thread::sleep(Duration::from_millis(500));
        // If Delete reached the focused element rather than the Stage's binding: "Delete
        // selection", as the edit panel's General tab and the palette's /selection/delete run it
        // (`World::stage_command`, EL-36).
        let dialog = started.elements.iter().find(|e| e.kind == lince_workspace::Kind::DeleteDialog).map(|e| e.item);
        let by_key = dialog.is_some() && keyboard_focus(&mut ctl) == dialog;
        if !by_key && let Some(poster) = &content_poster {
            poster.post(|w: &mut lince_content::world::World| w.stage_command(lince_wire::screen::command::DELETE_SELECTION));
            thread::sleep(Duration::from_millis(500));
        }
        let dialog_shown = dialog.is_some() && keyboard_focus(&mut ctl) == dialog;
        press_key(&mut ctl, 0xff09, 15);
        thread::sleep(Duration::from_millis(150));
        let mut keys = vec!["Delete", "Tab", "Return"];
        press_key(&mut ctl, 0xff0d, 28);
        let saved = |pushed: &AtomicU64| {
            let deadline = Instant::now() + Duration::from_secs(1);
            while pushed.load(Ordering::Relaxed) == before && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
            pushed.load(Ordering::Relaxed) > before
        };
        if !saved(&pushed) {
            keys.push("space");
            press_key(&mut ctl, 0x20, 57);
            saved(&pushed);
        }
        step(&mut ctl, StageCtl::EditMode { on: false });
        phases.push(Phase { name: "element removal", start, end: now() });
        elements_removed = Some(serde_json::json!({ "selected_by": "edit mode, a press on its body between its controls", "keyboard_when_selected": focus_selected, "dialog_by": if by_key { "Delete key" } else { "Delete selection (the Stage command)" }, "dialog_has_keyboard": dialog_shown, "keys": keys, "batches_saved": pushed.load(Ordering::Relaxed) - before }));
    }
    // A driven case (`driver`): its steps through the Stage's input lane, now that the program is
    // up; what each did and the first that failed go into the record.
    let driven_record = opts.drive.as_ref().map(|d| crate::driver::run::run(&d.case, crate::driver::run::Reach { ctl: &mut ctl, status: &status, poster: content_poster.clone(), adder: started.adder.clone(), output: started.output, picture: d.picture, out_dir: d.out_dir.clone() }));
    if opts.session || opts.until_end {
        // The desktop session: until the user logs out, or the Stage ends by itself. The
        // product's window: until it is closed without a tray icon, "Quit Lince", a restart or
        // an owner backup asked for, or the Stage's own end.
        let before = ProcSample::take();
        let start = now();
        // The product's `--park-duration N` ends a nested session by itself after N seconds.
        if opts.until_end && !hold.is_zero() {
            let _ = session_ended.recv_timeout(hold);
        } else {
            let _ = session_ended.recv();
        }
        phases.push(Phase { name: "session", start, end: now() });
        hold_cpu = Some(ProcSample::take().since(&before));
    } else if !hold.is_zero() {
        let before = ProcSample::take();
        let start = now();
        // The hold ends early when the Stage ends by itself or a restart was asked for (insight).
        let _ = session_ended.recv_timeout(hold);
        phases.push(Phase { name: "hold", start, end: now() });
        hold_cpu = Some(ProcSample::take().since(&before));
    }
    if let Some(path) = snapshot_to("end")
        && let Err(e) = snapshot(&mut ctl, &status, &path)
    {
        eprintln!("lince-interface: no end snapshot: {e}");
    }
    // The relation Area stays where it was saved: a press that missed its card would have moved
    // it (and the Stage saved that).
    let area_moved = rel.as_ref().is_some_and(|rel| area_item.and_then(|i| item_box(&mut ctl, i)).is_some_and(|(p, _)| (p[0] - rel.pos[0]).abs() > 0.5 || (p[1] - rel.pos[1]).abs() > 0.5));
    let load_runs = load.as_ref().map(crate::backend::Load::runs);
    drop(load);
    // Every thread's nice value as the run ends.
    let threads = crate::priority::record();
    // The programs this one started, still running: their nice values and capabilities (P-66, P-67).
    let launched = crate::caps::children();
    let end = now();
    step(&mut ctl, StageCtl::Stop);
    let (report, program_stats) = stage_join.join().map_err(|_| io::Error::other("the Stage thread panicked"))?.map_err(io::Error::other)?;
    let turns = content_join.join().map_err(|_| io::Error::other("the Content thread panicked"))?.map_err(io::Error::other)?;
    let _ = raster_join.join();
    let access_stats = access.map(Access::stop);
    for mut child in children {
        let _ = child.kill();
        let _ = child.wait();
    }
    // The Stage's shutdown sent Dynamics its stop.
    let dyn_report = dynamics.join().map_err(|_| io::Error::other("the Dynamics thread panicked"))?;
    let rest_log = rest.stop();
    let rest_after = |t: Ns| rested(&rest_log, t, end, REST_HOLD_NS).map(|r| (r.saturating_sub(t)) as f64 / 1e6);
    let awake_ms: f64 = {
        let mut total = 0;
        let mut from = None;
        for &(t, a) in rest_log.iter().filter(|(t, _)| *t >= shown_at) {
            match (a, from) {
                (true, None) => from = Some(t),
                (false, Some(f)) => {
                    total += t - f;
                    from = None;
                }
                _ => {}
            }
        }
        (total + from.map_or(0, |f| end.saturating_sub(f))) as f64 / 1e6
    };
    let frames: &[FrameRec] = report.frames.first().map_or(&[], Vec::as_slice);
    let period_ns = report.outputs.first().map_or(16_666_667, |o| o.period_ns);
    let record = serde_json::json!({
        "cards": cards_found,
        "saved_members": saved_members,
        // Workspaces purged from the trash at start (P-45).
        "trash_purged": purged.names.len(),
        "edges_drawn": edges,
        // Start-up (`05h` §5), in ms after the process started: the window does not wait for
        // the Cell; the cards show once Dynamics has settled them.
        "startup": {
            "scene_restored_ms": scene_restored_ms,
            "stage_started_ms": stage_started_ms,
            "first_frame_ms": first_frame_ms,
            // The first frame the host compositor presented: a window it does not show yet (the
            // nested window opened off screen until focused) composes frames it does not present.
            "first_presented_ms": frames.iter().filter(|r| r.t_presented != 0).map(|r| after_start(r.t_presented)).reduce(f64::min),
            "scene_shown_ms": scene_shown_ms,
            "content_started_ms": content_started_ms,
            // The default elements drawn from Content's rows (the corner mark, shown always).
            "elements_live_ms": elements_live_ms,
            "cell_open_ms": cell_open_ms,
            "snapshot_sent_ms": snapshot_ms,
            "cards_shown_ms": shown_ms,
            "first_live_content_ms": first_useful_ms,
        },
        // The layout coming to rest (the Stage's view of Dynamics: a settled snapshot, held
        // 0.5 s): after the cards showed, and after each release of a held card.
        "rest": {
            "after_shown_ms": rest_after(shown_at),
            "after_release_ms": released.iter().map(|(what, t)| serde_json::json!({ "after": what, "ms": rest_after(*t) })).collect::<Vec<_>>(),
            "awake_ms_after_shown": awake_ms,
            "awake_at_end": rest_log.last().is_some_and(|(_, a)| *a),
            "changes": rest_log.iter().take(64).map(|(t, a)| serde_json::json!([after_start(*t), a])).collect::<Vec<_>>(),
        },
        "recentred": recentred,
        "h1_card_held": h1_held,
        // The default elements (P-31): seeded this run or before, where each is at the start (and
        // whether a pinned one is where its saved pin puts it), and the move of `--elements`.
        "elements": { "seeded_now": seeded.is_some(), "saved": elements_saved.len(), "at_start": elements_at_start, "moved": elements_moved, "removed": elements_removed },
        // The terminal of `--terminal`: each typed key to the frame drawing its echo, and the flood.
        "terminal": terminal,
        // The pictures of `--images`: the time until all landed, and how many failed.
        "images": images,
        // Thread priorities (P-28), the GPU queue's priority the Stage was granted (D-83: realtime,
        // high, medium or default), the capability behind both and what the launched programs hold
        // (`05u` #37, P-66, P-67).
        "priorities": { "on": plan.is_some(), "raised": plan.is_some_and(|p| p.raised), "base_nice": plan.map(|p| p.base), "threads": threads, "queue_priority": report.queue_priority, "capabilities": crate::caps::record(), "children": crate::caps::children_record(&launched) },
        "backend_load": { "tasks": opts.backend_load, "queries": load_runs },
        "area_moved": area_moved,
        "local_echo": echo_record(frames, &keystrokes),
        // Keystrokes while the Stage's sweep moves the canvas: frames come every vblank then, so
        // the frame that shows each one is the one covering its input (`input_latency`, the
        // phase "typing while moving", class Key); here only how many were sent.
        "typing_while_moving": { "keystrokes": keystrokes_moving.len() },
        "idle": idle,
        // `--switch`: each switch's memory samples and its first frame.
        "switches": switches.iter().map(|(name, t, samples)| {
            let first = frames.iter().find(|r| r.t_latch >= *t);
            serde_json::json!({
                "switch": name,
                "before": samples[0],
                "after": samples[1],
                "after_3s": samples[2],
                "after_4s": samples[3],
                "first_frame": first.map(|r| serde_json::json!({ "after_switch_ms": ms(r.t_latch - t), "stage_cpu_ms": r.cpu_ns as f64 / 1e6, "gpu_ms": r.gpu_total_ns as f64 / 1e6, "latch_to_presented_ms": (r.t_presented > r.t_latch).then(|| ms(r.t_presented - r.t_latch)), "late": r.late })),
            })
        }).collect::<Vec<_>>(),
        // The memory audit (P-57): whole samples at rest, 3 s after each switch and after a trim
        // asked for at the end; the trims after Content's releases (P-58).
        "memory": {
            "trim_after_releases": opts.trim,
            "trim_pokes": trimmer.as_ref().map(crate::memory::Trimmer::pokes),
            "trims": trimmer.as_ref().map(|t| t.log().iter().map(|x| x.record(t_start_ns)).collect::<Vec<_>>()),
            "audits": audits.into_iter().map(|(k, v)| (k.to_string(), v)).collect::<serde_json::Map<_, _>>(),
        },
        "hold_cpu": hold_cpu,
        // A driven case's steps and its failure (`driver`).
        "drive": driven_record,
        "pan_cpu": pan_cpu,
        "shown_cards": shown,
        "live_cards": live,
        "glyphs_drawn": glyphs,
        "glyphs_when_shown": glyphs_base,
        "camera": { "centre": centre, "zoom": zoom, "script_centre": script_camera },
        "output": report.outputs.first().map(|o| format!("{o:?}")),
        // The host's own counters: on the displays (`--host drm`) each output's frames, flips,
        // direct scan-out and overlay frames, and the GPU's clock floor, read only (P-68).
        "host": report.host,
        // The GPU driver's settings in effect (render's DR-79: `ANV_DEBUG`, the Stage's
        // `no-slab` unless the environment gave a value).
        "driver_env": lince_stage::gpu::driver_env::in_effect().into_iter().map(|(k, v)| (k.to_string(), serde_json::json!(v))).collect::<serde_json::Map<_, _>>(),
        "frames_total": report.frame_totals.first(),
        "phases": phases.iter().map(|p| phase_record(frames, &report.overruns, p, period_ns)).collect::<Vec<_>>(),
        // Phases whose frames the host compositor did not show: the run is void and is run again.
        "void_phases": phases.iter().filter(|p| hidden_frames(frames, p) > 0).map(|p| p.name).collect::<Vec<_>>(),
        // Each input from its device to the flip of the frame that shows it, split by stage
        // (the Stage's trace, DS-24), per phase and class; `lost_period`: submit to flip over one
        // period (the Stage thread descheduled, or the host late).
        "input_latency": latency.iter().map(|(name, traced)| serde_json::json!({ "phase": name, "classes": latency_record(traced, period_ns) })).collect::<Vec<_>>(),
        // Frames whose Stage work (latch to submit) took over 8 ms, or that were late: where the
        // time went, for the Stage's workstreams.
        "slow_frames": frames.iter().filter(|r| r.late || r.t_submitted.saturating_sub(r.t_latch) > 8_000_000).take(40).map(|r| serde_json::json!({
            "at_ms": after_start(r.t_latch),
            "phase": phases.iter().find(|p| r.t_latch >= p.start && r.t_latch <= p.end).map(|p| p.name),
            "build_ms": ms(r.t_built.saturating_sub(r.t_latch)),
            "record_ms": ms(r.t_recorded.saturating_sub(r.t_built)),
            "submit_ms": ms(r.t_submitted.saturating_sub(r.t_recorded)),
            "gpu_ms": r.gpu_total_ns as f64 / 1e6,
            "late": r.late,
            "why": format!("{:?}", r.why),
            "counts": serde_json::to_value(r.n).unwrap_or_default(),
        })).collect::<Vec<_>>(),
        // Every Stage counter (the three above keep their names), the loop's wake-ups by cause among them (render's round 12).
        "stage": report.counters,
        // The watchdog (stage 2bf79bbc): Stage handler units over 4 ms, Content units over 2 ms,
        // long ones over 50 ms.
        "overruns": {
            "count": report.overruns.len(),
            "long": report.overruns.iter().filter(|o| o.long).count(),
            "worst": report.overruns.iter().max_by_key(|o| o.seen_ns).map(|o| serde_json::json!({ "thread": o.thread, "what": o.what, "ms": o.seen_ns as f64 / 1e6, "limit_ms": o.limit_ns as f64 / 1e6 })),
            "by_thread": report.overruns.iter().fold(std::collections::BTreeMap::<&str, usize>::new(), |mut m, o| { *m.entry(o.thread).or_default() += 1; m }),
            // Each one with when it began after the process started, and the phase it fell in
            // (none: start-up or between phases).
            "list": report.overruns.iter().map(|o| serde_json::json!({
                "thread": o.thread, "what": o.what, "ms": o.seen_ns as f64 / 1e6, "long": o.long,
                // Where the time went (the Stage's DS-30): on the CPU, waiting to run, blocked;
                // major faults; the thread's states at each look, most frequent first.
                "cpu_ms": o.cpu_ns as f64 / 1e6, "runq_ms": o.runq_ns as f64 / 1e6, "blocked_ms": o.blocked_ns as f64 / 1e6, "major_faults": o.major_faults, "seen": o.seen,
                "at_ms": after_start(o.since),
                "phase": phases.iter().find(|p| o.since >= p.start && o.since <= p.end).map(|p| p.name),
            })).collect::<Vec<_>>(),
        },
        // Zoom per wheel step: from sending the step to the presentation of the first frame
        // latched after it, and whether that frame met its vblank.
        "zoom_steps": zoom_steps(frames, &wheel_steps),
        "content_turns": turns,
        // The Dynamics thread: world steps (120 Hz), ticks it fell behind, step time.
        "physics": {
            "steps": dyn_report.steps,
            "late_ticks": dyn_report.late_ticks,
            "step_ms_mean": dyn_report.step_ns_total as f64 / dyn_report.steps.max(1) as f64 / 1e6,
            "step_ms_max": dyn_report.step_ns_max as f64 / 1e6,
            "snapshots": dyn_report.snapshots,
            "reclaimed": dyn_report.reclaimed,
            "wakes": dyn_report.wakes,
        },
        "adapter": {
            "snapshots": link.stats.snapshots.load(Ordering::Relaxed),
            "deltas": link.stats.deltas.load(Ordering::Relaxed),
            // The pictures' path (`--images`): fetches answered with bytes, refused, and bytes.
            "fetches": link.stats.fetches.load(Ordering::Relaxed),
            "fetch_errors": link.stats.fetch_errors.load(Ordering::Relaxed),
            "fetched_bytes": link.stats.fetched_bytes.load(Ordering::Relaxed),
        },
        "access": access_stats.map(|a| serde_json::json!({
            "updates": a.updates.load(Ordering::Relaxed),
            "nodes_sent": a.nodes.load(Ordering::Relaxed),
            "tree_nodes": a.tree_nodes.load(Ordering::Relaxed),
            "activations": a.activations.load(Ordering::Relaxed),
            "actions": a.actions.load(Ordering::Relaxed),
        })),
        // Second by second from the process's start (its wall-clock start beside it, to line up with
        // a program's own reports), with the programs' glue when it ran.
        "start_unix_ms": start_unix_ms,
        "timeline": timeline(frames, &report.overruns, program_stats.as_ref().map(|p| &p.events), t_start_ns),
        "video_trace": video_trace(frames, program_stats.as_ref().map(|p| &p.events), t_start_ns, period_ns),
        "programs": program_stats.map(|p| p.json()),
        "status_txns": status.txns.load(Ordering::Relaxed),
    });
    practice.stop();
    if let Some(worker) = practice_worker { backend.block_on(worker).map_err(io::Error::other)?; }
    // "Save and restart" (insight, IF18–IF21): the new program file, when the update service has
    // installed one, once everything here has stopped and saved.
    let restart_to = restart.wanted().then(|| backend.cell().information.as_ref().filter(|i| i.ready_to_restart()).map(|i| i.state.borrow().executable.clone())).flatten();
    // A Cell opened here stops here; the product's stays open for the product to stop.
    backend.shutdown();
    if let Some(worker) = canvas_worker { worker.abort(); }
    journal.close();
    Ok((record, After { backup: backup.take(), restart: restart_to }))
}

/// The inputs of `phase` with their latency split, as the Stage traced them (DS-24).
fn take_latency(ctl: &mut lince_wire::Sender<StageCtl>, phase: Option<&Phase>) -> (&'static str, lince_stage::input::latency::Traced) {
    let Some(phase) = phase else { return ("", Vec::new()) };
    let (reply, answer) = mpsc::channel();
    ctl.send(StageCtl::Latency { reply });
    ctl.flush();
    let traced = answer.recv_timeout(Duration::from_secs(2)).unwrap_or_default();
    (phase.name, traced.into_iter().filter(|(t, _)| t.t_dev >= phase.start && t.t_dev <= phase.end).collect())
}

/// Per input class: how many inputs, how many reached a frame, each part of their latency, and
/// how many lost a whole period between submit and flip.
fn latency_record(traced: &lince_stage::input::latency::Traced, period_ns: u64) -> serde_json::Value {
    let mut by: std::collections::BTreeMap<String, Vec<&(lince_stage::input::latency::InputTrace, Option<lince_stage::input::latency::LatencySplit>)>> = std::collections::BTreeMap::new();
    for t in traced {
        by.entry(format!("{:?}", t.0.class)).or_default().push(t);
    }
    by.into_iter()
        .map(|(class, ts)| {
            let splits: Vec<&lince_stage::input::latency::LatencySplit> = ts.iter().filter_map(|(_, s)| s.as_ref()).collect();
            let q = |f: fn(&lince_stage::input::latency::LatencySplit) -> u64| quantiles(splits.iter().map(|s| ms(f(s))).collect());
            let lost = splits.iter().filter(|s| s.submit_to_flip > period_ns).count();
            (
                class,
                serde_json::json!({
                    "inputs": ts.len(),
                    "shown": splits.len(),
                    "total_ms": q(|s| s.total),
                    "device_to_stage_ms": q(|s| s.device_to_stage),
                    "content_round_trip_ms": q(|s| s.content_round_trip),
                    "wait_for_latch_ms": q(|s| s.wait_for_latch),
                    "compose_ms": q(|s| s.compose),
                    "submit_to_flip_ms": q(|s| s.submit_to_flip),
                    "lost_period": lost,
                    "lost_period_share": if splits.is_empty() { 0.0 } else { lost as f64 / splits.len() as f64 },
                }),
            )
        })
        .collect::<serde_json::Map<String, serde_json::Value>>()
        .into()
}

/// Each thread of this process: its name, CPU time and the times it went to sleep and woke
/// (voluntary context switches), from `/proc`.
pub(crate) struct ProcSample {
    at: Instant,
    threads: Vec<(i32, String, u64, u64)>,
}

impl ProcSample {
    pub(crate) fn take() -> ProcSample {
        let mut threads = Vec::new();
        if let Ok(dir) = std::fs::read_dir("/proc/self/task") {
            for entry in dir.flatten() {
                let Some(tid) = entry.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else { continue };
                let read = |f: &str| std::fs::read_to_string(entry.path().join(f)).unwrap_or_default();
                let name = read("comm").trim().to_string();
                // schedstat: time on the CPU (ns), time waiting to run (ns), slices.
                let cpu_ns = read("schedstat").split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0);
                let wakeups = read("status").lines().find_map(|l| l.strip_prefix("voluntary_ctxt_switches:")).and_then(|n| n.trim().parse().ok()).unwrap_or(0);
                threads.push((tid, name, cpu_ns, wakeups));
            }
        }
        ProcSample { at: Instant::now(), threads }
    }

    /// CPU milliseconds and wakeups per second since `before`, in all and by thread name (threads
    /// that existed at both samples). The program's own rest watch (it wakes only when the
    /// layout wakes or rests, P-34) is reported apart and left out of the totals.
    pub(crate) fn since(&self, before: &ProcSample) -> serde_json::Value {
        let secs = self.at.duration_since(before.at).as_secs_f64().max(1e-9);
        let mut by: std::collections::BTreeMap<String, (f64, f64)> = std::collections::BTreeMap::new();
        for (tid, name, cpu, wake) in &self.threads {
            if let Some((_, _, cpu0, wake0)) = before.threads.iter().find(|(t, ..)| t == tid) {
                let e = by.entry(name.clone()).or_default();
                e.0 += cpu.saturating_sub(*cpu0) as f64 / 1e6 / secs;
                e.1 += wake.saturating_sub(*wake0) as f64 / secs;
            }
        }
        let own = |n: &str| n != "rest-watch";
        serde_json::json!({
            "seconds": secs,
            "cpu_ms_per_s": by.iter().filter(|(n, _)| own(n)).map(|(_, v)| v.0).sum::<f64>(),
            "wakeups_per_s": by.iter().filter(|(n, _)| own(n)).map(|(_, v)| v.1).sum::<f64>(),
            "by_thread": by.iter().filter(|(_, v)| v.0 > 0.01 || v.1 > 0.1).map(|(n, v)| (n.clone(), serde_json::json!({ "cpu_ms_per_s": v.0, "wakeups_per_s": v.1 }))).collect::<serde_json::Map<String, serde_json::Value>>(),
        })
    }
}

/// The camera of the first view to `centre` at `zoom`.
fn step_camera(ctl: &mut lince_wire::Sender<StageCtl>, centre: [f64; 2], zoom: f64) {
    ctl.flush();
    ctl.send(StageCtl::Camera { view: 0, centre, zoom });
    ctl.flush();
}

/// One item's box now.
fn item_box(ctl: &mut lince_wire::Sender<StageCtl>, item: u32) -> Option<CardBox> {
    let (reply, answer) = mpsc::channel();
    ctl.send(StageCtl::ItemBox { item, reply });
    ctl.flush();
    answer.recv_timeout(Duration::from_secs(1)).ok().flatten()
}

/// The first output's picture as the Stage last composed it, written as a binary PPM (`P6`) at
/// `path` (`--snapshot`): outside the measured phases (the Stage waits for its GPU to read it).
fn snapshot(ctl: &mut lince_wire::Sender<StageCtl>, status: &StageStatus, path: &std::path::Path) -> io::Result<()> {
    let before = status.snapshot_count.load(Ordering::Relaxed);
    ctl.send(StageCtl::Snapshot { output: 0 });
    ctl.flush();
    let deadline = Instant::now() + Duration::from_secs(3);
    while status.snapshot_count.load(Ordering::Relaxed) == before && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    let image = status.snapshots.lock().map_err(|_| io::Error::other("snapshots poisoned"))?.pop().ok_or_else(|| io::Error::other("the host gave no picture"))?;
    let mut ppm = format!("P6\n{} {}\n255\n", image.width, image.height).into_bytes();
    ppm.reserve(image.bgra.len() / 4 * 3);
    for px in image.bgra.chunks_exact(4) {
        ppm.extend_from_slice(&[px[2], px[1], px[0]]);
    }
    std::fs::write(path, ppm)
}

/// The centre of the toolbar's Edit toggle (its first control, 4 px in from its bottom-left) for
/// the toolbar's box (centre, size): where a press reaches the toolbar, which is transparent
/// between its controls.
fn toggle_at(centre: [f64; 2], size: [f32; 2]) -> [f64; 2] {
    use lince_workspace::toolbar::{CONTROL_H, EDIT_W, PAD};
    let (left, bottom) = (centre[0] - f64::from(size[0]) / 2.0, centre[1] + f64::from(size[1]) / 2.0);
    [left + f64::from(PAD + EDIT_W / 2.0), bottom - f64::from(PAD + CONTROL_H / 2.0)]
}

/// A point of the toolbar's body (box: centre, size) between its Edit toggle and its next control,
/// at the row's middle height: in edit mode a press there selects and moves the toolbar (its box is
/// its body in edit mode only, stage DS-38); outside edit mode it passes through.
fn body_gap(centre: [f64; 2], size: [f32; 2]) -> [f64; 2] {
    use lince_workspace::toolbar::{EDIT_W, PAD, ROW_H};
    let (left, bottom) = (centre[0] - f64::from(size[0]) / 2.0, centre[1] + f64::from(size[1]) / 2.0);
    [left + f64::from(PAD + EDIT_W) + 3.0, bottom - f64::from(ROW_H) / 2.0]
}

/// The item that has the keyboard, as the Stage has it.
fn keyboard_focus(ctl: &mut lince_wire::Sender<StageCtl>) -> Option<u32> {
    let (reply, answer) = mpsc::channel();
    ctl.send(StageCtl::HitProbe { item: 0, reply });
    ctl.flush();
    answer.recv_timeout(Duration::from_secs(1)).ok().and_then(|p| p.focus_item)
}

/// Whether item `item` is drawn from Content's rows on the first output: it has a hit map from a
/// Content turn that the last flipped frame contained.
fn live_on_screen(ctl: &mut lince_wire::Sender<StageCtl>, item: u32) -> bool {
    let (reply, answer) = mpsc::channel();
    ctl.send(StageCtl::HitProbe { item, reply });
    ctl.flush();
    answer.recv_timeout(Duration::from_secs(1)).ok().is_some_and(|p| p.flipped_turn.first().is_some_and(|&f| p.maps.iter().any(|(turn, _)| *turn <= f)))
}

/// The first output's size in logical px, as the Stage has it now (the host compositor may have
/// resized the window since the start).
fn logical_output(ctl: &mut lince_wire::Sender<StageCtl>) -> Option<[f32; 2]> {
    let (reply, answer) = mpsc::channel();
    ctl.send(StageCtl::Outputs { reply });
    ctl.flush();
    let outputs = answer.recv_timeout(Duration::from_secs(1)).ok()?;
    let o = outputs.first()?;
    let s = o.scale.max(1e-3);
    Some([o.width as f32 / s, o.height as f32 / s])
}

/// The default elements as the Stage holds them: each one's kind and box (centre and size,
/// logical px) and, for one pinned to the screen without filling it, where its saved pin puts it
/// on the output as it is now and whether it is there (the restart check, P-31).
fn elements_record(ctl: &mut lince_wire::Sender<StageCtl>, placed: &[crate::elements::Placed], saved: &[crate::elements::Saved]) -> serde_json::Value {
    let Some(size) = logical_output(ctl) else {
        return serde_json::Value::Null;
    };
    let area = [0.0, 0.0, size[0], size[1]];
    let mut all = true;
    let list: Vec<serde_json::Value> = placed
        .iter()
        .map(|p| {
            let at = item_box(ctl, p.item);
            let pinned_at = saved.iter().find(|s| s.pid == p.pid).filter(|s| !s.flags.has(lince_scene::PlacementFlags::MAXIMISED) && !s.flags.has(lince_scene::PlacementFlags::FULLSCREEN)).and_then(|s| s.pin.map(|pin| pin.place(s.natural, area))).map(|b| [f64::from(b[0] + b[2] / 2.0), f64::from(b[1] + b[3] / 2.0)]);
            let as_saved = pinned_at.map(|e| at.is_some_and(|(c, _)| (c[0] - e[0]).abs() < 0.5 && (c[1] - e[1]).abs() < 0.5));
            all &= as_saved != Some(false);
            serde_json::json!({ "kind": crate::elements::kind_name(p.kind), "centre": at.map(|b| b.0), "size": at.map(|b| b.1), "pinned_at": pinned_at, "as_saved": as_saved })
        })
        .collect();
    serde_json::json!({ "output": size, "pinned_as_saved": all, "list": list })
}

/// The boxes without their items.
fn strip(boxes: &[(u32, CardBox)]) -> Vec<CardBox> {
    boxes.iter().map(|(_, b)| *b).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sweep_goes_back_and_forth_at_its_speed() {
        let at = |t: f64| triangle(t, 750.0, 600.0);
        assert_eq!(at(0.0), 0.0);
        assert!((at(0.4) - 300.0).abs() < 1e-9);
        assert!((at(0.8) - 600.0).abs() < 1e-9);
        assert!(at(1.6).abs() < 1e-9);
        assert!((at(2.4) + 600.0).abs() < 1e-9);
        assert!(at(3.2).abs() < 1e-9, "one period is 4 × 600 / 750 s");
    }

    #[test]
    fn pointer_positions_come_from_the_cards_boxes() {
        let card = |x: f64, y: f64| -> CardBox { ([x, y], [280.0, 112.0]) };
        let s = Screen { size: [1_600, 900], scale: 1.0 };
        // A card under the screen's centre: the background point is beside it.
        let p = s.background(&[card(0.0, 0.0)], [0.0, 0.0], 1.0).expect("a free point");
        let w = s.to_world(p, [0.0, 0.0], 1.0);
        assert!(w[0].abs() > 148.0 || w[1].abs() > 64.0, "{w:?}");
        assert_eq!(s.to_screen(s.to_world([100.0, 200.0], [5.0, 6.0], 0.5), [5.0, 6.0], 0.5), [100.0, 200.0]);
        let near = s.card_near(&[card(-200.0, 0.0), card(300.0, 0.0)], [0.0, 0.0], 1.0, [1_100.0, 450.0]);
        assert_eq!(near, Some([1_100.0, 450.0]));
        let cards = [card(-100.0, 0.0), card(100.0, 40.0), card(30.0, -10.0)];
        assert_eq!(centroid(&cards), Some([10.0, 10.0]));
        assert_eq!(nearest(&cards, [10.0, 10.0]).map(|c| c.0), Some([30.0, -10.0]));
        assert_eq!(centroid(&[]), None);
    }

    #[test]
    fn rest_is_a_settled_stretch_held_long_enough() {
        const S: u64 = 1_000_000_000;
        let hold = REST_HOLD_NS;
        // Awake from 1 s, at rest from 5 s: rest at 5 s once it has held half a second.
        let log = [(0, false), (S, true), (5 * S, false)];
        assert_eq!(rested(&log, 2 * S, 5 * S + hold - 1, hold), None, "not held yet");
        assert_eq!(rested(&log, 2 * S, 5 * S + hold, hold), Some(5 * S));
        // A short rest that ends in a wake does not count; the next one does.
        let log = [(0, true), (2 * S, false), (2 * S + hold / 2, true), (3 * S, false)];
        assert_eq!(rested(&log, S, 10 * S, hold), Some(3 * S));
        // At rest already when asked, and staying so: from the moment asked.
        let log = [(0, false)];
        assert_eq!(rested(&log, 4 * S, 4 * S + hold, hold), Some(4 * S));
        // At rest when asked but awake soon after (the event came late): the later rest.
        let log = [(0, false), (4 * S + 1_000_000, true), (6 * S, false)];
        assert_eq!(rested(&log, 4 * S, 7 * S, hold), Some(6 * S));
        // Never at rest.
        assert_eq!(rested(&[(0, true)], S, 60 * S, hold), None);
    }

    #[test]
    fn the_sweep_formula_is_the_stages() {
        // From the middle of a 3,000-unit span at 750 units a second: out to the end in 2 s, back
        // to the middle at 4 s, to the start at 6 s.
        let at = |t: f64| sweep_at(-1_500.0, 1_500.0, 750.0, 0.0, t);
        assert!(at(0.0).abs() < 1e-9);
        assert!((at(2.0) - 1_500.0).abs() < 1e-9);
        assert!(at(4.0).abs() < 1e-9);
        assert!((at(6.0) + 1_500.0).abs() < 1e-9);
        // A start outside the span begins at its nearer end.
        assert!((sweep_at(0.0, 100.0, 10.0, 500.0, 0.0) - 100.0).abs() < 1e-9);
    }

    #[test]
    fn colours_go_from_the_scenes_order_to_the_wires_literal() {
        // 0xRRGGBBAA → r | g << 8 | b << 16 | a << 24.
        assert_eq!(literal_colour(0x1122_3344), 0x4433_2211);
        assert_eq!(literal_colour(0x2A2A_2EFF).to_le_bytes(), [0x2A, 0x2A, 0x2E, 0xFF]);
    }

    #[test]
    fn a_new_members_record_is_named_by_its_uid() {
        let uids = Mutex::new(Interner::default());
        let key = uids.lock().expect("interner").id("r-uid-1");
        let (ws, owner) = (Pid::generate(), Pid::generate());
        let new = |key: u64, record: &str| {
            let p = lince_scene::Placement::new(Pid::generate(), ws, lince_scene::Content::Member { owner, key, record: record.into() }, lince_scene::WorldPos::from_units([1.0, 2.0, 0.0]), [10.0, 10.0]);
            SceneOp::AddPlacement(Box::new(lince_scene::NewPlacement { placement: p, at: lince_scene::ZAt::Bottom, area: None, settings: Vec::new() }))
        };
        // Named by key only: filled; already named, or a key the map does not know: left alone.
        let mut batch = Batch { group: 1, ops: vec![new(key, ""), new(key, "kept"), new(key ^ 1, "")] };
        fill_member_records(&mut batch, &uids);
        let records: Vec<String> = batch
            .ops
            .iter()
            .map(|op| match op {
                SceneOp::AddPlacement(np) => match &np.placement.content {
                    lince_scene::Content::Member { record, .. } => record.to_string(),
                    _ => unreachable!(),
                },
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(records, ["r-uid-1", "kept", ""]);
    }

    /// The relation Area and its saved members go onto the Stage with their ids and their whole
    /// flags (P-80; stage DS-86), on the real Stage's null host: a member saved maximised fills
    /// the work rectangle at load, and a state the user then changes, on a member or on the Area
    /// itself, is saved as that placement's flags. Before, a saved state was not applied, and a
    /// change lasted for the run only.
    #[test]
    fn the_relation_area_and_its_saved_members_keep_their_flags() {
        use lince_scene::{PlacementFlags as F, PlacementValue};
        use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
        use lince_stage::stage::proto::StageCtl;
        use lince_wire::screen::command;
        use std::sync::mpsc;
        use std::time::{Duration, Instant};
        const PATIENCE: Duration = Duration::from_secs(30);
        type Box2 = ([f64; 2], [f32; 2]);
        struct ToTest(mpsc::Sender<Batch>);
        impl lince_scene::BatchSink for ToTest {
            fn push(&mut self, batch: Batch) {
                let _ = self.0.send(batch);
            }
            fn pump(&mut self) -> bool {
                true
            }
        }
        fn wait_box(stage: &mut StageHandle, item: u32, what: &str, want: Box2) {
            let deadline = Instant::now() + PATIENCE;
            loop {
                let (tx, rx) = mpsc::channel();
                stage.send(StageCtl::ItemBox { item, reply: tx });
                let b: Option<Box2> = rx.recv_timeout(PATIENCE).expect("reply");
                if b.is_some_and(|(c, s)| (c[0] - want.0[0]).abs() < 0.01 && (c[1] - want.0[1]).abs() < 0.01 && (s[0] - want.1[0]).abs() < 0.01 && (s[1] - want.1[1]).abs() < 0.01) {
                    return;
                }
                assert!(Instant::now() < deadline, "{what}: {b:?}, want {want:?}");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        fn focus(stage: &mut StageHandle, item: u32) {
            stage.send(StageCtl::Focus { item });
            let deadline = Instant::now() + PATIENCE;
            loop {
                let (tx, rx) = mpsc::channel();
                stage.send(StageCtl::HitProbe { item, reply: tx });
                if rx.recv_timeout(PATIENCE).expect("probe").focus_item == Some(item) {
                    return;
                }
                assert!(Instant::now() < deadline, "the keyboard on {item}");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        // The flags saved for a placement, in order, until `want` of them came.
        fn flags_saved(batches: &mpsc::Receiver<Batch>, want: usize) -> Vec<(Pid, u32)> {
            let mut got = Vec::new();
            while got.len() < want {
                let batch = batches.recv_timeout(PATIENCE).expect("a saved batch");
                got.extend(batch.ops.into_iter().filter_map(|op| match op {
                    SceneOp::SetPlacement { pid, value: PlacementValue::Flags(f) } => Some((pid, f.0)),
                    _ => None,
                }));
            }
            got
        }
        let (ends, mut content, _dynamics) = lince_wire::channels().expect("channels");
        let (tx, batches) = mpsc::channel();
        let (ws_pid, area_pid, maxed_pid, plain_pid) = (Pid::generate(), Pid::generate(), Pid::generate(), Pid::generate());
        // An 800 × 480 output, the camera on the origin at zoom 1.
        let (mut stage, _grants, (area, maxed, plain)) = spawn_null(NullStageConfig::default(), ends, move |s| {
            let ws = s.add_workspace();
            let v = s.add_view(0, ws);
            s.set_camera(v, [0.0, 0.0], 1.0);
            s.set_workspace_pid(ws, ws_pid);
            s.set_batch_sink(Box::new(ToTest(tx)));
            let mut placed = HashMap::new();
            let members = vec![(7, maxed_pid, [-100.0, 0.0], [120.0, 80.0], 0xFF20_2020, F(F::MAXIMISED)), (8, plain_pid, [100.0, 0.0], [120.0, 80.0], 0xFF20_2020, F(0))];
            let area = place_relation(s, ws, ([0.0, 0.0], [600.0, 400.0], 0xFF20_2020, area_pid, F(0)), members, &mut placed).expect("the Area");
            (area, placed[&maxed_pid], placed[&plain_pid])
        })
        .expect("the null host starts");
        assert!(stage.settle(Duration::from_millis(20), PATIENCE));
        // At load: the member saved maximised fills the work rectangle; the other stands where
        // it was saved. Nothing was saved for either.
        wait_box(&mut stage, maxed, "the member saved maximised", ([400.0, 240.0], [800.0, 480.0]));
        wait_box(&mut stage, plain, "the other member", ([100.0, 0.0], [120.0, 80.0]));
        assert!(batches.try_recv().is_err(), "placing saved placements saves nothing");
        // The user's changes are saved as each placement's flags: the maximised member given
        // back, the other member maximised, then the Area itself.
        let mut turn = 0;
        let mut press = |stage: &mut StageHandle, item: u32, cmd: u32| {
            focus(stage, item);
            turn += 1;
            content.txn_tx.send(Box::new(lince_wire::Txn { turn, shell: vec![lince_wire::ShellRequest::Command { command: cmd }], ..Default::default() }));
            content.txn_tx.flush();
        };
        press(&mut stage, maxed, command::TOGGLE_MAXIMISED);
        wait_box(&mut stage, maxed, "the member given back", ([-100.0, 0.0], [120.0, 80.0]));
        press(&mut stage, plain, command::TOGGLE_MAXIMISED);
        wait_box(&mut stage, plain, "the other member maximised", ([400.0, 240.0], [800.0, 480.0]));
        press(&mut stage, plain, command::TOGGLE_MAXIMISED);
        wait_box(&mut stage, plain, "and given back", ([100.0, 0.0], [120.0, 80.0]));
        press(&mut stage, area, command::TOGGLE_MAXIMISED);
        wait_box(&mut stage, area, "the Area maximised", ([400.0, 240.0], [800.0, 480.0]));
        assert_eq!(flags_saved(&batches, 4), vec![(maxed_pid, 0), (plain_pid, F::MAXIMISED), (plain_pid, 0), (area_pid, F::MAXIMISED)]);
        stage.stop().expect("a clean stop");
    }

    #[test]
    fn requests_before_the_adapter_wait_and_go_first_in_order() {
        let mut held = Held::default();
        held.send(Request::Unsubscribe { sub: 1 });
        held.send(Request::CancelFetch { id: 2 });
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        held.connect(tx);
        held.send(Request::Unsubscribe { sub: 3 });
        let got: Vec<String> = std::iter::from_fn(|| rx.try_recv().ok()).map(|r| format!("{r:?}")).collect();
        assert_eq!(got, ["Unsubscribe { sub: 1 }", "CancelFetch { id: 2 }", "Unsubscribe { sub: 3 }"]);
        assert!(held.queued.is_empty());
    }

    /// The pictures' camera never goes below the scale Content draws pictures at: the whole grid
    /// when it fits (a large screen), else its top-left part, counting the pictures shown whole.
    #[test]
    fn the_pictures_camera_keeps_them_drawn() {
        let (_, z, shown) = images_camera(100, [3_840.0, 2_160.0]);
        assert!(z >= IMAGES_MIN_ZOOM && shown == 100, "{z} {shown}");
        let (c, z, shown) = images_camera(100, [1_366.0, 740.0]);
        assert_eq!((z, shown), (IMAGES_MIN_ZOOM, 56), "8 columns of 7 rows at 0.5");
        assert_eq!(c, [IMAGES_AT[0] + 1_366.0, IMAGES_AT[1] + 740.0]);
    }

    /// The UI face and the monospace face keep faces 0 and 1; Content finds the UI family's bold,
    /// italic and bold italic among the rest (content C-101), and a face without them keeps its own.
    #[test]
    fn bold_and_italic_are_the_ui_familys_own_faces() {
        use lince_content::text::{TextSys, face_bits::{BOLD, ITALIC}};
        let db = font_db().expect("fonts");
        assert_eq!(db.faces.len(), usize::from(SCRIPT_FACE) + 1, "the UI three, the fallbacks and the script face after 0 and 1");
        let (_, fonts) = lince_wire::PlainTable::new::<lince_wire::FontInstGpu>(256);
        let (_, glyphs) = lince_wire::PlainTable::new::<lince_wire::GlyphInfo>(1024);
        let mut t = TextSys::new(db, fonts, glyphs).expect("text");
        assert_eq!((t.family(0), t.family(MONO_FACE)), ("Lato", "DejaVu Sans Mono"));
        assert_eq!([t.styled_face(0, BOLD), t.styled_face(0, ITALIC), t.styled_face(0, BOLD | ITALIC)], [2, 3, 4]);
        assert_eq!(t.styled_face(MONO_FACE, BOLD | ITALIC), MONO_FACE);
    }
}
