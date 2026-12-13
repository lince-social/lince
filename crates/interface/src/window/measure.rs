//! The window run's measured workloads (`--features measure`): the script's pointer, wheel and
//! key input, the phases it times, the layout's rest, the frames and overruns of each phase, the
//! per-second timeline of the programs' surfaces, and the threads' CPU from `/proc`.

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use lince_stage::measure::FrameRec;
use lince_stage::stage::StageStatus;
use lince_stage::stage::proto::StageCtl;
use lince_wire::Ns;

use crate::programs;

mod press;
pub(super) use press::PressTraces;

/// One scripted interaction and when it ran.
#[derive(Clone, Copy)]
pub(super) struct Phase {
    pub(super) name: &'static str,
    pub(super) start: lince_wire::Ns,
    pub(super) end: lince_wire::Ns,
}

pub(super) fn ms(ns: u64) -> f64 {
    ns as f64 / 1e6
}

pub(super) fn quantiles(mut v: Vec<f64>) -> serde_json::Value {
    if v.is_empty() {
        return serde_json::Value::Null;
    }
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v[((v.len() - 1) as f64 * q).round() as usize];
    serde_json::json!({ "p50": at(0.5), "p95": at(0.95), "p99": at(0.99), "max": at(1.0) })
}

/// Latch to flip at least this long with nothing presented: the nested host's timeout for a frame
/// the host compositor never acknowledged (its window was not being shown).
pub(super) const HIDDEN_FLIP_NS: u64 = 900_000_000;

/// The frames of `phase` the host compositor never showed (P-34): a phase with any measured
/// nothing about its frames, and the measuring script runs it again.
pub(super) fn hidden_frames(frames: &[FrameRec], phase: &Phase) -> usize {
    frames
        .iter()
        .filter(|r| {
            r.t_latch >= phase.start
                && r.t_latch <= phase.end
                && r.t_presented == 0
                && r.t_flip.saturating_sub(r.t_latch) >= HIDDEN_FLIP_NS
        })
        .count()
}

/// Frames of one phase: how many, how many on time (over frames, and over the vblanks of the
/// phase as the Stage counts it, stage D-34), Stage CPU and GPU time.
pub(super) fn phase_record(
    frames: &[FrameRec],
    overruns: &[lince_stage::watchdog::Overrun],
    phase: &Phase,
    period_ns: u64,
) -> serde_json::Value {
    let over: Vec<&lince_stage::watchdog::Overrun> = overruns
        .iter()
        .filter(|o| o.since >= phase.start && o.since <= phase.end)
        .collect();
    let f: Vec<&FrameRec> = frames
        .iter()
        .filter(|r| r.t_latch >= phase.start && r.t_latch <= phase.end)
        .collect();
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
    // An unset CPU timestamp is missing evidence for the whole distribution.
    let stage_cpu_ms = f
        .iter()
        .all(|r| r.cpu_ns != 0)
        .then(|| quantiles(f.iter().map(|r| ms(u64::from(r.cpu_ns))).collect()));
    let hidden = hidden_frames(frames, phase);
    serde_json::json!({
        "phase": phase.name,
        "hidden_frames": hidden,
        "void": hidden > 0,
        "seconds": ms(phase.end - phase.start) / 1e3,
        "vblanks": vblanks,
        "on_time_over_vblanks": if vblanks == 0 { 0.0 } else { on_time as f64 / vblanks as f64 },
        "frames": f.len(),
        "presented": presented,
        "late": late,
        "on_time_share": if f.is_empty() { 0.0 } else { on_time as f64 / f.len() as f64 },
        "longest_late_run": longest_late_run,
        "stage_cpu_ms": stage_cpu_ms,
        "gpu_ms": quantiles(f.iter().map(|r| r.gpu_total_ns as f64 / 1e6).collect()),
        "latch_to_presented_ms": quantiles(f.iter().filter(|r| r.t_presented > r.t_latch).map(|r| ms(r.t_presented - r.t_latch)).collect()),
        "latch_to_flip_ms": quantiles(f.iter().filter(|r| r.t_flip > r.t_latch).map(|r| ms(r.t_flip - r.t_latch)).collect()),
        "flip_to_presented_ms": quantiles(f.iter().filter(|r| r.t_presented > r.t_flip && r.t_flip != 0).map(|r| ms(r.t_presented - r.t_flip)).collect()),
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
pub(super) fn timeline(
    frames: &[FrameRec],
    overruns: &[lince_stage::watchdog::Overrun],
    glue: Option<&programs::GlueEvents>,
    t0: Ns,
) -> serde_json::Value {
    const S: u64 = 1_000_000_000;
    let busiest = glue.and_then(programs::GlueEvents::busiest);
    let end = frames.iter().map(|r| r.t_latch).max().unwrap_or(t0).max(
        glue.and_then(|g| g.commits.last().map(|c| c.0))
            .unwrap_or(t0),
    );
    let secs = (end.saturating_sub(t0) / S + 1).min(3_600);
    let in_sec = |t: Ns, k: u64| t >= t0 + k * S && t < t0 + (k + 1) * S;
    let mut by_latch: Vec<&FrameRec> = frames.iter().filter(|r| r.t_latch != 0).collect();
    by_latch.sort_unstable_by_key(|r| r.t_latch);
    let quant = |mut v: Vec<f64>| -> (Option<f64>, Option<f64>) {
        if v.is_empty() {
            return (None, None);
        }
        v.sort_by(f64::total_cmp);
        (
            Some((v[v.len() / 2] * 100.0).round() / 100.0),
            v.last().map(|x| (x * 100.0).round() / 100.0),
        )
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
pub(super) fn video_trace(
    frames: &[FrameRec],
    glue: Option<&programs::GlueEvents>,
    t0: Ns,
    period_ns: u64,
) -> serde_json::Value {
    let (Some(g), Some(sf)) = (glue, glue.and_then(programs::GlueEvents::busiest)) else {
        return serde_json::Value::Null;
    };
    let mut latches: Vec<(Ns, Ns)> = frames
        .iter()
        .filter(|r| r.t_latch != 0)
        .map(|r| (r.t_latch, r.target_vblank))
        .collect();
    latches.sort_unstable();
    let vblank = |t: Ns| (t.saturating_sub(t0) as f64 / period_ns.max(1) as f64).round() as i64;
    let at = |t: Ns| (ms(t.saturating_sub(t0)) * 100.0).round() / 100.0;
    let buffers: Vec<(Ns, u64)> = g
        .commits
        .iter()
        .filter(|c| c.1 == sf)
        .filter_map(|c| c.2.map(|b| (c.0, b)))
        .collect();
    let released: HashMap<(u64, Ns), Ns> = g
        .releases
        .iter()
        .filter(|r| r.0 == sf)
        .map(|r| ((r.1, r.2), r.3))
        .collect();
    let rows: Vec<serde_json::Value> = g
        .dones
        .iter()
        .filter(|d| d.1 == sf)
        .map(|&(td, _)| {
            let li = latches.partition_point(|l| l.0 <= td);
            let answered = li.checked_sub(1).map(|i| vblank(latches[i].1));
            let next_latch = latches.get(li).map(|l| l.0);
            let bi = buffers.partition_point(|b| b.0 < td);
            let (gap, lead, latched, prev) = match buffers.get(bi) {
                Some(&(tc, _)) => {
                    let lead = next_latch.map(|l| ((l as f64 - tc as f64) / 1e4).round() / 100.0);
                    let latched = latches
                        .get(latches.partition_point(|l| l.0 < tc))
                        .map(|l| vblank(l.1));
                    let prev = bi
                        .checked_sub(1)
                        .and_then(|i| released.get(&(buffers[i].1, buffers[i].0)))
                        .map(|&r| ((r as f64 - tc as f64) / 1e4).round() / 100.0);
                    (
                        Some(((tc - td) as f64 / 1e4).round() / 100.0),
                        lead,
                        latched,
                        prev,
                    )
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
pub(super) fn triangle(t: f64, speed: f64, amp: f64) -> f64 {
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
pub(super) type CardBox = ([f64; 2], [f32; 2]);

/// The window's output, for pointer positions: device px and the output's scale.
pub(super) struct Screen {
    pub(super) size: [u32; 2],
    pub(super) scale: f32,
}

impl Screen {
    pub(super) fn centre(&self) -> [f64; 2] {
        [f64::from(self.size[0]) / 2.0, f64::from(self.size[1]) / 2.0]
    }

    pub(super) fn px_per_unit(&self, zoom: f64) -> f64 {
        zoom * f64::from(self.scale)
    }

    pub(super) fn to_screen(&self, world: [f64; 2], camera: [f64; 2], zoom: f64) -> [f64; 2] {
        let c = self.centre();
        [
            c[0] + (world[0] - camera[0]) * self.px_per_unit(zoom),
            c[1] + (world[1] - camera[1]) * self.px_per_unit(zoom),
        ]
    }

    pub(super) fn to_world(&self, px: [f64; 2], camera: [f64; 2], zoom: f64) -> [f64; 2] {
        let c = self.centre();
        [
            camera[0] + (px[0] - c[0]) / self.px_per_unit(zoom),
            camera[1] + (px[1] - c[1]) / self.px_per_unit(zoom),
        ]
    }

    /// A point on screen over no card (the background: a press there pans), nearest the centre.
    pub(super) fn background(
        &self,
        cards: &[CardBox],
        camera: [f64; 2],
        zoom: f64,
    ) -> Option<[f64; 2]> {
        let clear = |w: [f64; 2]| {
            cards.iter().all(|(p, n)| {
                (w[0] - p[0]).abs() > f64::from(n[0]) / 2.0 + 8.0
                    || (w[1] - p[1]).abs() > f64::from(n[1]) / 2.0 + 8.0
            })
        };
        let c = self.centre();
        for r in 0..60 {
            for k in 0..(8 * r).max(1) {
                let a = k as f64 / (8 * r).max(1) as f64 * std::f64::consts::TAU;
                let px = [
                    c[0] + a.cos() * r as f64 * 10.0,
                    c[1] + a.sin() * r as f64 * 10.0,
                ];
                if px[0] < 20.0
                    || px[1] < 20.0
                    || px[0] > f64::from(self.size[0]) - 20.0
                    || px[1] > f64::from(self.size[1]) - 20.0
                {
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
    pub(super) fn card_near(
        &self,
        cards: &[CardBox],
        camera: [f64; 2],
        zoom: f64,
        aim: [f64; 2],
    ) -> Option<[f64; 2]> {
        cards
            .iter()
            .map(|(p, _)| self.to_screen(*p, camera, zoom))
            .min_by(|a, b| {
                let d = |p: &[f64; 2]| (p[0] - aim[0]).powi(2) + (p[1] - aim[1]).powi(2);
                d(a).total_cmp(&d(b))
            })
    }
}

/// Each wheel step: the first frame latched at or after it was sent — its latency to
/// presentation and whether it was late — with quantiles over the steps.
pub(super) fn zoom_steps(frames: &[FrameRec], sent: &[lince_wire::Ns]) -> serde_json::Value {
    let steps: Vec<(f64, bool)> = sent
        .iter()
        .filter_map(|t| {
            frames
                .iter()
                .filter(|r| r.t_latch >= *t && r.t_presented != 0)
                .min_by_key(|r| r.t_latch)
                .map(|r| (ms(r.t_presented - *t), r.late))
        })
        .collect();
    serde_json::json!({
        "steps": sent.len(),
        "shown": steps.len(),
        "late": steps.iter().filter(|(_, late)| *late).count(),
        "latency_ms": quantiles(steps.iter().map(|(l, _)| *l).collect()),
    })
}

/// The Stage's view of Dynamics: each change (awake, or at rest: a settled snapshot) and when it
/// came, for the time the layout takes to come to rest. The thread parks; the Stage unparks it on
/// each change (`StageStatus::dyn_watch`, P-34).
pub(super) struct RestWatch {
    log: Arc<Mutex<Vec<(Ns, bool)>>>,
    stop: Arc<AtomicBool>,
    join: thread::JoinHandle<()>,
}

impl RestWatch {
    pub(super) fn start(status: Arc<StageStatus>) -> io::Result<RestWatch> {
        let log: Arc<Mutex<Vec<(Ns, bool)>>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (log2, stop2) = (Arc::clone(&log), Arc::clone(&stop));
        let join = thread::Builder::new()
            .name("rest-watch".into())
            .spawn(move || {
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

    pub(super) fn log(&self) -> Vec<(Ns, bool)> {
        self.log.lock().map(|l| l.clone()).unwrap_or_default()
    }

    /// When the layout came to rest after `after` (see [`rested`]), waiting at most `cap`.
    pub(super) fn wait(&self, after: Ns, cap: Duration) -> Option<Ns> {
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

    pub(super) fn stop(self) -> Vec<(Ns, bool)> {
        self.stop.store(true, Ordering::Relaxed);
        self.join.thread().unpark();
        let _ = self.join.join();
        self.log.lock().map(|l| l.clone()).unwrap_or_default()
    }
}

/// At rest means at rest this long: a world that sleeps and wakes again at once has not settled.
pub(super) const REST_HOLD_NS: u64 = 500_000_000;

/// The first stretch at rest after `after` that lasted `hold_ns` (or lasts until `now` for that
/// long), from the log of changes; its start, or `after` when the stretch began before it.
pub(super) fn rested(log: &[(Ns, bool)], after: Ns, now: Ns, hold_ns: u64) -> Option<Ns> {
    let mut awake = log
        .iter()
        .rev()
        .find(|(t, _)| *t <= after)
        .is_some_and(|(_, a)| *a);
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
pub(super) fn card_boxes(
    ctl: &mut lince_wire::Sender<StageCtl>,
    skip: &[u32],
) -> Vec<(u32, CardBox)> {
    const CHUNK: u32 = 512;
    let mut out = Vec::new();
    let mut first = 0;
    loop {
        let (reply, answers) = mpsc::channel();
        for item in first..first + CHUNK {
            ctl.send(StageCtl::ItemBox {
                item,
                reply: reply.clone(),
            });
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
pub(super) fn nearest(cards: &[CardBox], aim: [f64; 2]) -> Option<CardBox> {
    cards.iter().copied().min_by(|(a, _), (b, _)| {
        let d = |p: &[f64; 2]| (p[0] - aim[0]).powi(2) + (p[1] - aim[1]).powi(2);
        d(a).total_cmp(&d(b))
    })
}

/// The centre of the cards' centres.
pub(super) fn centroid(cards: &[CardBox]) -> Option<[f64; 2]> {
    if cards.is_empty() {
        return None;
    }
    let n = cards.len() as f64;
    Some([
        cards.iter().map(|(p, _)| p[0]).sum::<f64>() / n,
        cards.iter().map(|(p, _)| p[1]).sum::<f64>() / n,
    ])
}

/// The camera's centre x under the Stage's sweep (`StageCtl::Sweep`) `t_s` seconds after it began
/// from `start`: back and forth between `x0` and `x1` at `speed` units a second.
pub(super) fn sweep_at(x0: f64, x1: f64, speed: f64, start: f64, t_s: f64) -> f64 {
    let span = (x1 - x0).abs().max(1e-9);
    let lo = x0.min(x1);
    let m = ((start - lo).clamp(0.0, span) + speed * t_s).rem_euclid(2.0 * span);
    lo + if m <= span { m } else { 2.0 * span - m }
}

/// The pictures of `--images`: a grid of 10 columns below the terminal and the editor, each
/// 320 × 180 units, 20 apart, from this top-left corner.
pub(super) const IMAGES_AT: [f64; 2] = [-1_700.0, 12_000.0];
pub(super) const IMAGE_SIZE: [f32; 2] = [320.0, 180.0];
pub(super) const IMAGE_COLUMNS: u32 = 10;

/// The centre of picture `i` of the grid.
pub(super) fn image_centre(i: u32) -> [f64; 2] {
    let (col, row) = (f64::from(i % IMAGE_COLUMNS), f64::from(i / IMAGE_COLUMNS));
    [
        IMAGES_AT[0] + col * 340.0 + 160.0,
        IMAGES_AT[1] + row * 200.0 + 90.0,
    ]
}

/// The least scale the pictures are shown at: above the Stage's Live threshold (its
/// `thresholds::LIVE_SCALE`, 0.45), where Content builds each picture whole; below it a summary
/// shows a thumbnail of at most 128 px (Content's C-107), which is not what this workload measures.
pub(super) const IMAGES_MIN_ZOOM: f64 = 0.5;

/// The camera on a grid of `n` pictures for a screen of `size` logical px: the whole grid when it
/// fits at a scale Content draws pictures at, else its top-left part at [`IMAGES_MIN_ZOOM`]; with
/// how many pictures the screen then shows whole.
pub(super) fn images_camera(n: u32, size: [f64; 2]) -> ([f64; 2], f64, u32) {
    let rows = n.div_ceil(IMAGE_COLUMNS).max(1);
    let (w, h) = (
        f64::from(IMAGE_COLUMNS.min(n.max(1))) * 340.0,
        f64::from(rows) * 200.0,
    );
    let z = ((size[0] / w).min(size[1] / h) * 0.9).max(IMAGES_MIN_ZOOM);
    let (vw, vh) = ((size[0] / z).min(w), (size[1] / z).min(h));
    let centre = [IMAGES_AT[0] + vw / 2.0, IMAGES_AT[1] + vh / 2.0];
    let (cols, shown_rows) = (
        ((vw / 340.0).floor() as u32).min(IMAGE_COLUMNS),
        (vh / 200.0).floor() as u32,
    );
    let shown = (0..n)
        .filter(|&i| i % IMAGE_COLUMNS < cols && i / IMAGE_COLUMNS < shown_rows)
        .count() as u32;
    (centre, z, shown.max(1))
}

/// The code editor of `--editor`: right of the terminal, unsaved.
pub(super) const EDITOR_AT: [f64; 2] = [1_500.0, 11_000.0];
pub(super) const EDITOR_SIZE: [f32; 2] = [1_000.0, 700.0];
/// Lines of the editor's generated document.
pub(super) const EDITOR_LINES: usize = 100_000;

/// A Rust-like document of `lines` lines (comments, functions, strings, numbers): the editor's
/// text-heavy workload.
pub(super) fn editor_text(lines: usize) -> String {
    let mut s = String::with_capacity(lines * 40);
    for i in 0..lines {
        match i % 8 {
            0 => s.push_str(&format!(
                "/// Step {i}: what this function does, in one line.\n"
            )),
            1 => s.push_str(&format!("pub fn step_{i}(input: &[u32]) -> u64 {{\n")),
            2 => s.push_str("    let mut total = 0u64;\n"),
            3 => s.push_str(&format!(
                "    for (k, v) in input.iter().enumerate() {{ total += u64::from(*v) * {}; }}\n",
                i % 97
            )),
            4 => s.push_str(&format!(
                "    let label = \"step {i}\"; // a string and a comment\n"
            )),
            5 => s.push_str("    if label.is_empty() { return 0; }\n"),
            6 => s.push_str("    total\n"),
            _ => s.push_str("}\n"),
        }
    }
    s
}

/// The terminal of `--terminal`: below the relation Area and the echo card, 100 × 30 cells of the
/// monospace face at 14 px (8.4 × 18.3 px each), unsaved.
pub(super) const TERM_AT: [f64; 2] = [0.0, 11_000.0];
pub(super) const TERM_SIZE: [f32; 2] = [860.0, 560.0];

/// The evdev code of a lowercase letter, a digit, a space or Return (`input-event-codes.h`).
pub(super) fn key_code(c: char) -> Option<u32> {
    const LETTERS: [u32; 26] = [
        30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17,
        45, 21, 44,
    ];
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
pub(super) fn press_key(ctl: &mut lince_wire::Sender<StageCtl>, keysym: u32, code: u32) {
    let text: Option<Box<str>> = (keysym == 0x20).then(|| " ".into());
    ctl.flush();
    ctl.send(StageCtl::KeyEvent {
        keysym,
        code,
        pressed: true,
        repeat: false,
        mods: lince_wire::Mods(0),
        text,
        t_dev: lince_wire::now_ns(),
    });
    ctl.flush();
    ctl.send(StageCtl::KeyEvent {
        keysym,
        code,
        pressed: false,
        repeat: false,
        mods: lince_wire::Mods(0),
        text: None,
        t_dev: lince_wire::now_ns(),
    });
}

/// One key pressed and released through the Stage's key path: a character as typed, or Return.
pub(super) fn type_key(ctl: &mut lince_wire::Sender<StageCtl>, ch: char) {
    let Some(code) = key_code(ch) else { return };
    let (keysym, text): (u32, Option<Box<str>>) = if ch == '\r' {
        (0xff0d, None)
    } else {
        (ch as u32, Some(ch.to_string().into()))
    };
    let t = lince_wire::now_ns();
    ctl.flush();
    ctl.send(StageCtl::KeyEvent {
        keysym,
        code,
        pressed: true,
        repeat: false,
        mods: lince_wire::Mods(0),
        text,
        t_dev: t,
    });
    ctl.flush();
    ctl.send(StageCtl::KeyEvent {
        keysym,
        code,
        pressed: false,
        repeat: false,
        mods: lince_wire::Mods(0),
        text: None,
        t_dev: lince_wire::now_ns(),
    });
}

/// Each keystroke: the first frame latched at or after it was sent — its latency to
/// presentation and whether it was late (local echo, `05o`: p95 ≤ 33.4 ms).
pub(super) fn echo_record(frames: &[FrameRec], sent: &[lince_wire::Ns]) -> serde_json::Value {
    zoom_steps(frames, sent)
}

/// How long the scripts wait for the layout to come to rest.
pub(super) const REST_CAP: Duration = Duration::from_secs(40);
/// `--switch`'s rest sample comes at least this long after the run's start: after the start-up
/// trim (P-58), so it shows the program at rest, not the start-up's garbage.
pub(super) const REST_AFTER_START_NS: u64 = 10_000_000_000;

/// The inputs of `phase` with their latency split, as the Stage traced them (DS-24).
pub(super) fn take_latency(
    ctl: &mut lince_wire::Sender<StageCtl>,
    phase: Option<&Phase>,
) -> (&'static str, lince_stage::input::latency::Traced) {
    let Some(phase) = phase else {
        return ("", Vec::new());
    };
    let (reply, answer) = mpsc::channel();
    ctl.send(StageCtl::Latency { reply });
    ctl.flush();
    let traced = answer
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_default();
    (
        phase.name,
        traced
            .into_iter()
            .filter(|(t, _)| t.t_dev >= phase.start && t.t_dev <= phase.end)
            .collect(),
    )
}

/// Per input class: how many inputs, how many reached a frame, each part of their latency, and
/// how many lost a whole period between submit and flip.
pub(super) fn latency_record(
    traced: &lince_stage::input::latency::Traced,
    period_ns: u64,
) -> serde_json::Value {
    let mut by: std::collections::BTreeMap<
        String,
        Vec<&(
            lince_stage::input::latency::InputTrace,
            Option<lince_stage::input::latency::LatencySplit>,
        )>,
    > = std::collections::BTreeMap::new();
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
    timers: std::collections::BTreeMap<String, u64>,
    workers: std::collections::BTreeMap<&'static str, u64>,
    deadlines: lince_stage::stage::presentation_meter::Deadlines,
    at: Instant,
    threads: Vec<(i32, String, u64, u64)>,
}

impl ProcSample {
    pub(crate) fn take() -> ProcSample {
        let mut threads = Vec::new();
        if let Ok(dir) = std::fs::read_dir("/proc/self/task") {
            for entry in dir.flatten() {
                let Some(tid) = entry
                    .file_name()
                    .to_str()
                    .and_then(|s| s.parse::<i32>().ok())
                else {
                    continue;
                };
                let read =
                    |f: &str| std::fs::read_to_string(entry.path().join(f)).unwrap_or_default();
                let name = read("comm").trim().to_string();
                let cpu_ns = read("schedstat")
                    .split_whitespace()
                    .next()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(0);
                let wakeups = read("status")
                    .lines()
                    .find_map(|l| l.strip_prefix("voluntary_ctxt_switches:"))
                    .and_then(|n| n.trim().parse().ok())
                    .unwrap_or(0);
                threads.push((tid, name, cpu_ns, wakeups));
            }
        }
        ProcSample {
            timers: lince_content::world::fired_timers(),
            workers: cell::sync_runner::pass_counts(),
            deadlines: lince_stage::stage::presentation_meter::Deadlines::now(),
            at: Instant::now(),
            threads,
        }
    }

    /// CPU milliseconds and wakeups per second since `before`, in all and by thread name (threads
    /// that existed at both samples). The program's own rest watch (it wakes only when the
    /// layout wakes or rests, P-34) is reported apart and left out of the totals.
    pub(crate) fn since(&self, before: &ProcSample) -> serde_json::Value {
        let secs = self.at.duration_since(before.at).as_secs_f64().max(1e-9);
        let mut by: std::collections::BTreeMap<String, (f64, f64)> =
            std::collections::BTreeMap::new();
        for (tid, name, cpu, wake) in &self.threads {
            if let Some((_, _, cpu0, wake0)) = before.threads.iter().find(|(t, ..)| t == tid) {
                let e = by.entry(name.clone()).or_default();
                e.0 += cpu.saturating_sub(*cpu0) as f64 / 1e6 / secs;
                e.1 += wake.saturating_sub(*wake0) as f64 / secs;
            }
        }
        let own = |n: &str| n != "rest-watch";
        fn increases<K: Ord + Clone>(
            before: &std::collections::BTreeMap<K, u64>,
            after: &std::collections::BTreeMap<K, u64>,
        ) -> std::collections::BTreeMap<K, u64> {
            after
                .iter()
                .filter_map(|(k, n)| {
                    let count = n.saturating_sub(before.get(k).copied().unwrap_or(0));
                    (count > 0).then(|| (k.clone(), count))
                })
                .collect()
        }
        serde_json::json!({
            "seconds": secs,
            "content_timers_by_site":increases(&before.timers,&self.timers),
            "cell_passes":increases(&before.workers,&self.workers),
            "stage_presentations":{
                "on_time":self.deadlines.on_time.wrapping_sub(before.deadlines.on_time),
                "late":self.deadlines.late.wrapping_sub(before.deadlines.late),
                "unknown":self.deadlines.unknown.wrapping_sub(before.deadlines.unknown)
            },
            "cpu_ms_per_s": by.iter().filter(|(n, _)| own(n)).map(|(_, v)| v.0).sum::<f64>(),
            "wakeups_per_s": by.iter().filter(|(n, _)| own(n)).map(|(_, v)| v.1).sum::<f64>(),
            "by_thread": by.iter().filter(|(_, v)| v.0 > 0.01 || v.1 > 0.1).map(|(n, v)| (n.clone(), serde_json::json!({ "cpu_ms_per_s": v.0, "wakeups_per_s": v.1 }))).collect::<serde_json::Map<String, serde_json::Value>>(),
        })
    }
}

/// The camera of the first view to `centre` at `zoom`.
pub(super) fn step_camera(ctl: &mut lince_wire::Sender<StageCtl>, centre: [f64; 2], zoom: f64) {
    ctl.flush();
    ctl.send(StageCtl::Camera {
        view: 0,
        centre,
        zoom,
    });
    ctl.flush();
}

/// One item's box now.
pub(super) fn item_box(ctl: &mut lince_wire::Sender<StageCtl>, item: u32) -> Option<CardBox> {
    let (reply, answer) = mpsc::channel();
    ctl.send(StageCtl::ItemBox { item, reply });
    ctl.flush();
    answer.recv_timeout(Duration::from_secs(1)).ok().flatten()
}

/// The first output's picture as the Stage last composed it, written as a binary PPM (`P6`) at
/// `path` (`--snapshot`): outside the measured phases (the Stage waits for its GPU to read it).
pub(super) fn snapshot(
    ctl: &mut lince_wire::Sender<StageCtl>,
    status: &StageStatus,
    path: &std::path::Path,
) -> io::Result<()> {
    let before = status.snapshot_count.load(Ordering::Relaxed);
    ctl.send(StageCtl::Snapshot { output: 0 });
    ctl.flush();
    let deadline = Instant::now() + Duration::from_secs(3);
    while status.snapshot_count.load(Ordering::Relaxed) == before && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    let image = status
        .snapshots
        .lock()
        .map_err(|_| io::Error::other("snapshots poisoned"))?
        .pop()
        .ok_or_else(|| io::Error::other("the host gave no picture"))?;
    let mut ppm = format!("P6\n{} {}\n255\n", image.width, image.height).into_bytes();
    ppm.reserve(image.bgra.len() / 4 * 3);
    for px in image.bgra.as_chunks::<4>().0 {
        ppm.extend_from_slice(&[px[2], px[1], px[0]]);
    }
    std::fs::write(path, ppm)
}

/// The centre of the toolbar's Edit toggle (its first control, 4 px in from its bottom-left) for
/// the toolbar's box (centre, size): where a press reaches the toolbar, which is transparent
/// between its controls.
pub(super) fn toggle_at(centre: [f64; 2], size: [f32; 2]) -> [f64; 2] {
    use lince_workspace::toolbar::{CONTROL_H, EDIT_W, PAD};
    let (left, bottom) = (
        centre[0] - f64::from(size[0]) / 2.0,
        centre[1] + f64::from(size[1]) / 2.0,
    );
    [
        left + f64::from(PAD + EDIT_W / 2.0),
        bottom - f64::from(PAD + CONTROL_H / 2.0),
    ]
}

/// A point of the toolbar's body (box: centre, size) between its Edit toggle and its next control,
/// at the row's middle height: in edit mode a press there selects and moves the toolbar (its box is
/// its body in edit mode only, stage DS-38); outside edit mode it passes through.
pub(super) fn body_gap(centre: [f64; 2], size: [f32; 2]) -> [f64; 2] {
    use lince_workspace::toolbar::{EDIT_W, PAD, ROW_H};
    let (left, bottom) = (
        centre[0] - f64::from(size[0]) / 2.0,
        centre[1] + f64::from(size[1]) / 2.0,
    );
    [
        left + f64::from(PAD + EDIT_W) + 3.0,
        bottom - f64::from(ROW_H) / 2.0,
    ]
}

/// The item that has the keyboard, as the Stage has it.
pub(super) fn keyboard_focus(ctl: &mut lince_wire::Sender<StageCtl>) -> Option<u32> {
    let (reply, answer) = mpsc::channel();
    ctl.send(StageCtl::HitProbe { item: 0, reply });
    ctl.flush();
    answer
        .recv_timeout(Duration::from_secs(1))
        .ok()
        .and_then(|p| p.focus_item)
}

/// The first output's size in logical px, as the Stage has it now (the host compositor may have
/// resized the window since the start).
pub(super) fn logical_output(ctl: &mut lince_wire::Sender<StageCtl>) -> Option<[f32; 2]> {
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
pub(super) fn elements_record(
    ctl: &mut lince_wire::Sender<StageCtl>,
    placed: &[crate::elements::Placed],
    saved: &[crate::elements::Saved],
) -> serde_json::Value {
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
pub(super) fn strip(boxes: &[(u32, CardBox)]) -> Vec<CardBox> {
    boxes.iter().map(|(_, b)| *b).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unconfirmed_frames_miss_the_deadline_and_missing_cpu_voids_the_quantiles() {
        let phase = Phase {
            name: "hold",
            start: 10,
            end: 100,
        };
        let frame = FrameRec {
            t_latch: 10,
            t_presented: 25,
            cpu_ns: 1_000_000,
            ..Default::default()
        };
        let mut frames = [
            frame,
            FrameRec {
                t_latch: 40,
                t_presented: 0,
                ..frame
            },
            FrameRec {
                t_latch: 70,
                t_presented: 98,
                late: true,
                ..frame
            },
        ];
        let record = phase_record(&frames, &[], &phase, 30);
        assert_eq!(record["presented"], 2);
        assert_eq!(record["late"], 1);
        assert_eq!(record["on_time_share"], 1.0 / 3.0);
        assert_eq!(record["on_time_over_vblanks"], 1.0 / 3.0);
        assert_eq!(record["stage_cpu_ms"]["p50"], 1.0);
        frames[1].cpu_ns = 0;
        assert!(phase_record(&frames, &[], &phase, 30)["stage_cpu_ms"].is_null());
        assert!(phase_record(&[], &[], &phase, 30)["stage_cpu_ms"].is_null());
    }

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
        let s = Screen {
            size: [1_600, 900],
            scale: 1.0,
        };
        let p = s
            .background(&[card(0.0, 0.0)], [0.0, 0.0], 1.0)
            .expect("a free point");
        let w = s.to_world(p, [0.0, 0.0], 1.0);
        assert!(w[0].abs() > 148.0 || w[1].abs() > 64.0, "{w:?}");
        assert_eq!(
            s.to_screen(s.to_world([100.0, 200.0], [5.0, 6.0], 0.5), [5.0, 6.0], 0.5),
            [100.0, 200.0]
        );
        let near = s.card_near(
            &[card(-200.0, 0.0), card(300.0, 0.0)],
            [0.0, 0.0],
            1.0,
            [1_100.0, 450.0],
        );
        assert_eq!(near, Some([1_100.0, 450.0]));
        let cards = [card(-100.0, 0.0), card(100.0, 40.0), card(30.0, -10.0)];
        assert_eq!(centroid(&cards), Some([10.0, 10.0]));
        assert_eq!(
            nearest(&cards, [10.0, 10.0]).map(|c| c.0),
            Some([30.0, -10.0])
        );
        assert_eq!(centroid(&[]), None);
    }

    #[test]
    fn rest_is_a_settled_stretch_held_long_enough() {
        const S: u64 = 1_000_000_000;
        let hold = REST_HOLD_NS;
        let log = [(0, false), (S, true), (5 * S, false)];
        assert_eq!(
            rested(&log, 2 * S, 5 * S + hold - 1, hold),
            None,
            "not held yet"
        );
        assert_eq!(rested(&log, 2 * S, 5 * S + hold, hold), Some(5 * S));
        let log = [
            (0, true),
            (2 * S, false),
            (2 * S + hold / 2, true),
            (3 * S, false),
        ];
        assert_eq!(rested(&log, S, 10 * S, hold), Some(3 * S));
        let log = [(0, false)];
        assert_eq!(rested(&log, 4 * S, 4 * S + hold, hold), Some(4 * S));
        let log = [(0, false), (4 * S + 1_000_000, true), (6 * S, false)];
        assert_eq!(rested(&log, 4 * S, 7 * S, hold), Some(6 * S));
        assert_eq!(rested(&[(0, true)], S, 60 * S, hold), None);
    }

    #[test]
    fn the_sweep_formula_is_the_stages() {
        let at = |t: f64| sweep_at(-1_500.0, 1_500.0, 750.0, 0.0, t);
        assert!(at(0.0).abs() < 1e-9);
        assert!((at(2.0) - 1_500.0).abs() < 1e-9);
        assert!(at(4.0).abs() < 1e-9);
        assert!((at(6.0) + 1_500.0).abs() < 1e-9);
        assert!((sweep_at(0.0, 100.0, 10.0, 500.0, 0.0) - 100.0).abs() < 1e-9);
    }

    /// The pictures' camera never goes below the scale Content draws pictures at: the whole grid
    /// when it fits (a large screen), else its top-left part, counting the pictures shown whole.
    #[test]
    fn the_pictures_camera_keeps_them_drawn() {
        let (_, z, shown) = images_camera(100, [3_840.0, 2_160.0]);
        assert!(z >= IMAGES_MIN_ZOOM && shown == 100, "{z} {shown}");
        let (c, z, shown) = images_camera(100, [1_366.0, 740.0]);
        assert_eq!(
            (z, shown),
            (IMAGES_MIN_ZOOM, 56),
            "8 columns of 7 rows at 0.5"
        );
        assert_eq!(c, [IMAGES_AT[0] + 1_366.0, IMAGES_AT[1] + 740.0]);
    }
}
