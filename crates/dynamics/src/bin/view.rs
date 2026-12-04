//! The relation view as the Stage drives it (`crates/stage/src/stage/cards.rs`, `spawn_bodies`
//! and `card_natural_size`), on the real thread in real time.
//!
//! The owner's Area with the graph layout (its own cards, unlimited reach); its cards seeded on
//! the Stage's sunflower spiral and settled in a batch (`SpawnMode::AfterPhysics`); the links;
//! then each card's natural size arriving at a random moment within a window, one `Resize` per
//! card. Snapshots are read every 1/60 s, as a compositor would. Measures when the cards appear
//! (`Placed`), the last layout restart, when the view comes to rest (the settled snapshot), the
//! frames with motion, and the thread's steps.
//!
//! `--varied`: each card its own natural size (240–360 × 80–240, as the product's cards), the
//! seeds from their mean area as the Stage's `graph_seeds` takes them; with `--cards 112` and
//! `--drag 4`, the Program's cards run (`crates/interface/src/window.rs`).
//!
//! Usage (built with `--features measure`): `dynamics-view [--cards N] [--links M] [--varied] [--ticks K] [--resize-window S | --no-resize |
//! --open] [--drag S [--drop]] [--no-prelayout] [--pre-iterations I] [--pre-coarse W] [--max S]
//! [--world-only [--converge] [--diag] [--global-heat]] [--json]`
//! With `LINCE_DYNAMICS_TRACE=1` the thread prints its trace (heat, restarts by cause, commands).

use lince_dynamics::{
    AreaSpec, BodyKind, BodySpec, Config, DynCmd, DynEvent, GraphLayout, Outbox, Pose, Reach,
    Tuning, World, WorldCmd, WorldSettings, local_links, spawn,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Lcg(u64);

impl Lcg {
    fn f(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64) / ((1u64 << 53) as f64)
    }

    fn below(&mut self, n: u32) -> u32 {
        (self.f() * n as f64) as u32 % n.max(1)
    }
}

fn arg(name: &str) -> Option<String> {
    std::env::args().skip_while(|a| a != name).nth(1)
}

/// The Stage's seeds (`lince_stage::shell::arrange::graph_seeds`): a golden-angle spiral, each
/// card owning three times the mean box with clearance.
fn seeds(sizes: &[[f64; 2]], clearance: f64) -> Vec<[f64; 2]> {
    const GOLDEN: f64 = 2.399_963_229_728_653;
    let n = sizes.len();
    let area = sizes
        .iter()
        .map(|s| (s[0] + clearance) * (s[1] + clearance))
        .sum::<f64>()
        / n.max(1) as f64;
    let c = (3.0 * area / std::f64::consts::PI).sqrt();
    (0..n)
        .map(|k| {
            let r = c * (k as f64 + 0.5).sqrt();
            let a = k as f64 * GOLDEN;
            [r * a.cos(), r * a.sin()]
        })
        .collect()
}

/// Pairs of cards whose colliders overlap beyond `slop`: count, deepest, mean (shallower axis).
fn overlaps(w: &World, all: &[(u32, Pose, lince_dynamics::Vel)], slop: f64) -> (usize, f64, f64) {
    let half: Vec<[f64; 2]> = all
        .iter()
        .map(|e| w.collider_half(e.0).unwrap_or([0.0; 2]))
        .collect();
    let (mut count, mut max, mut sum) = (0usize, 0.0f64, 0.0f64);
    for i in 0..all.len() {
        for j in (i + 1)..all.len() {
            let ox = half[i][0] + half[j][0] - (all[i].1.pos[0] - all[j].1.pos[0]).abs();
            let oy = half[i][1] + half[j][1] - (all[i].1.pos[1] - all[j].1.pos[1]).abs();
            let d = ox.min(oy);
            if ox > 0.0 && oy > 0.0 && d > slop {
                count += 1;
                sum += d;
                max = max.max(d);
            }
        }
    }
    (count, max, if count > 0 { sum / count as f64 } else { 0.0 })
}

/// `--world-only`: the same sequence on a `World` directly, stepped as fast as it goes, with a
/// line every second of simulated time: heat, awake bodies, the fastest, contacts, overlaps.
fn world_only(
    cards: u32,
    ticks: u32,
    l: Vec<(u32, u32)>,
    bodies: Vec<(u32, BodySpec)>,
    spec: AreaSpec,
    max_s: f64,
    resizes: &[(f64, u32, [f64; 2])],
) {
    let mut w = World::new(
        1,
        WorldSettings {
            physics: true,
            ..WorldSettings::default()
        },
    );
    let mut t = w.tuning();
    let num = |name: &str, d: f64| arg(name).and_then(|v| v.parse().ok()).unwrap_or(d);
    t.layout_max_acc = num("--max-acc", t.layout_max_acc);
    t.layout_max_speed = num("--max-speed", t.layout_max_speed);
    t.grow_speed = num("--grow", t.grow_speed);
    t.fade_damping = num("--fade-damping", t.fade_damping);
    t.size_hold = num("--hold", t.size_hold);
    if std::env::args().any(|a| a == "--no-prelayout") {
        t.prelayout_iterations = 0;
    }
    t.prelayout_heat = num("--pre-heat", t.prelayout_heat);
    t.prelayout_iterations = num("--pre-iterations", f64::from(t.prelayout_iterations)) as u32;
    t.prelayout_coarse_work = num("--pre-coarse", t.prelayout_coarse_work);
    w.set_tuning(t);
    let json = std::env::args().any(|a| a == "--json");
    let mut summary: Vec<String> = vec![
        format!("\"cards\":{cards}"),
        "\"mode\":\"world-only\"".to_string(),
    ];
    eprintln!("tuning: {t:?}");
    let mut out = Outbox::default();
    let spec_again = spec.clone();
    w.apply(
        WorldCmd::SetArea {
            area: 7,
            spec: Box::new(spec),
        },
        &mut out,
    );
    w.apply(
        WorldCmd::SettleBatch {
            batch: 1,
            bodies,
            ticks,
        },
        &mut out,
    );
    w.apply(
        WorldCmd::SetLinks {
            links: Arc::from(l),
        },
        &mut out,
    );
    let mut all = Vec::new();
    let tb = std::time::Instant::now();
    loop {
        if !w.run_batches(64).is_empty() {
            w.apply(WorldCmd::ApplyBatch { batch: 1 }, &mut out);
            break;
        }
    }
    let batch_ms = tb.elapsed().as_secs_f64() * 1e3;
    w.all_poses(&mut all);
    let radius = all
        .iter()
        .map(|e| e.1.pos[0].hypot(e.1.pos[1]))
        .fold(0.0f64, f64::max);
    eprintln!(
        "batch: {batch_ms:.1} ms of work (pre-layout and {ticks} steps); the cards within {radius:.0} of the centre"
    );
    if let Some(r) = w.last_batch() {
        eprintln!(
            "batch report: pre-layout {:.1} ms, iterations by level (cards first) {:?}, projection {:?}; {} physical steps {:.1} ms; settled {}",
            r.prelayout_ns as f64 / 1e6,
            r.prelayout_iterations,
            r.projection,
            r.steps,
            r.steps_ns as f64 / 1e6,
            r.settled
        );
        summary.push(format!(
            "\"prelayout_ms\":{:.2},\"levels\":{},\"fine_iterations\":{},\"batch_steps\":{},\"batch_steps_ms\":{:.2},\"settled\":{}",
            r.prelayout_ns as f64 / 1e6,
            r.prelayout_iterations.first().map_or(0, Vec::len),
            r.prelayout_iterations.first().and_then(|v| v.first()).copied().unwrap_or(0),
            r.steps,
            r.steps_ns as f64 / 1e6,
            r.settled
        ));
    }
    summary.push(format!("\"batch_ms\":{batch_ms:.2},\"radius\":{radius:.0}"));
    w.all_poses(&mut all);
    let o = overlaps(&w, &all, 0.5);
    eprintln!(
        "joined: {} cards; overlaps beyond the slop {} (deepest {:.1}, mean {:.1})",
        all.len(),
        o.0,
        o.1,
        o.2
    );
    summary.push(format!(
        "\"joined_overlaps\":{},\"joined_deepest\":{:.2}",
        o.0, o.1
    ));
    if std::env::args().any(|a| a == "--converge") {
        let mut nudged = spec_again.clone();
        if let Some(g) = &mut nudged.graph {
            g.cooling *= 0.9999;
        }
        w.apply(
            WorldCmd::SetArea {
                area: 7,
                spec: Box::new(nudged),
            },
            &mut out,
        );
        let mut n = 0;
        while !w.at_rest() && n < 120 * 60 {
            w.step(&mut out);
            out.clear();
            n += 1;
        }
        w.all_poses(&mut all);
        let o = overlaps(&w, &all, 0.5);
        let r = all
            .iter()
            .map(|e| e.1.pos[0].hypot(e.1.pos[1]))
            .fold(0.0f64, f64::max);
        eprintln!(
            "converged in {:.1} s: radius {r:.0}; overlaps beyond the slop {} (deepest {:.1}, mean {:.1})",
            n as f64 / 120.0,
            o.0,
            o.1,
            o.2
        );
    }
    let t = std::time::Instant::now();
    let mut next = 0;
    let (mut last_resize, mut peak, mut peak_after) = (0.0f64, 0.0f32, 0.0f32);
    let mut cpu_steps = 0u64;
    let diag = std::env::args().any(|a| a == "--diag");
    let mut hist = History::new();
    let mut events = 0u32;
    for step in 1..=(max_s * 120.0) as u64 {
        while next < resizes.len() && resizes[next].0 <= (step - 1) as f64 / 120.0 {
            let (_, row, size) = resizes[next];
            w.apply(WorldCmd::Resize { row, size }, &mut out);
            last_resize = (step - 1) as f64 / 120.0;
            next += 1;
        }
        w.step(&mut out);
        cpu_steps += 1;
        out.clear();
        w.all_poses(&mut all);
        if diag {
            diagnose(&w, &all, step, &mut hist, &mut events);
        }
        let vmax = all
            .iter()
            .map(|e| (e.2.lin[0] * e.2.lin[0] + e.2.lin[1] * e.2.lin[1]).sqrt())
            .fold(0.0f32, f32::max);
        peak = peak.max(vmax);
        if next == resizes.len() {
            peak_after = peak_after.max(vmax);
        }
        let rest = w.at_rest();
        if step % 120 == 0 || rest {
            let o = overlaps(&w, &all, 0.5);
            let vmax = all
                .iter()
                .map(|e| (e.2.lin[0] * e.2.lin[0] + e.2.lin[1] * e.2.lin[1]).sqrt())
                .fold(0.0f32, f32::max);
            let fast = all
                .iter()
                .filter(|e| (e.2.lin[0] * e.2.lin[0] + e.2.lin[1] * e.2.lin[1]).sqrt() > 2.0)
                .count();
            let heat = w.heats().map(|h| h.1).fold(0.0, f64::max);
            let seen = w.seen().unwrap_or_default();
            eprintln!(
                "t={:>5.1}s heat={heat:.3} awake={:>4} restless={:>4} fastest={:>7.1} faster-than-sleep={fast:>4} vmax={vmax:>7.1} contacts={:>5} deep={:>4} overlaps={:>4} deepest={:>6.1} mean={:>5.1}{}",
                step as f64 / 120.0,
                w.stats().awake,
                seen.restless,
                seen.fastest,
                w.contact_count(),
                seen.deep,
                o.0,
                o.1,
                o.2,
                if rest { "  AT REST" } else { "" }
            );
        }
        if rest && next == resizes.len() {
            eprintln!(
                "at rest at {:.2} s of simulated time: {:.2} s after the last resize; peak speed {peak:.1} (after the last resize {peak_after:.1}); {cpu_steps} steps",
                step as f64 / 120.0,
                step as f64 / 120.0 - last_resize
            );
            summary.push(format!(
                "\"rest_s\":{:.3},\"rest_after_last_change_s\":{:.3},\"peak_speed\":{peak:.1}",
                step as f64 / 120.0,
                step as f64 / 120.0 - last_resize
            ));
            break;
        }
    }
    if std::env::args().any(|a| a == "--global-heat") && w.at_rest() {
        w.all_poses(&mut all);
        let start: Vec<[f64; 3]> = all.iter().map(|e| e.1.pos).collect();
        let mut nudged = spec_again.clone();
        if let Some(g) = &mut nudged.graph {
            g.cooling *= 0.9998;
        }
        w.apply(
            WorldCmd::SetArea {
                area: 7,
                spec: Box::new(nudged),
            },
            &mut out,
        );
        let t0 = std::time::Instant::now();
        let (mut n, mut top) = (0u64, 0.0f32);
        let mut changed = Vec::new();
        while (n == 0 || !w.at_rest()) && n < 120 * 60 {
            w.step(&mut out);
            out.clear();
            n += 1;
            changed.clear();
            w.drain_changed(&mut changed);
            top = changed
                .iter()
                .map(|e| (e.2.lin[0] * e.2.lin[0] + e.2.lin[1] * e.2.lin[1]).sqrt())
                .fold(top, f32::max);
        }
        let ms = t0.elapsed().as_secs_f64() * 1e3;
        w.all_poses(&mut all);
        let d: Vec<f64> = all
            .iter()
            .zip(&start)
            .map(|(e, s)| (e.1.pos[0] - s[0]).hypot(e.1.pos[1] - s[1]))
            .collect();
        let mean = d.iter().sum::<f64>() / d.len().max(1) as f64;
        let max = d.iter().fold(0.0f64, |m, &x| m.max(x));
        let moved = d.iter().filter(|&&x| x > 1.0).count();
        let o = overlaps(&w, &all, 0.5);
        eprintln!(
            "global heat: rest {:.2} s later; cards moved mean {mean:.1}, max {max:.1} units, {moved} more than a unit; peak speed {top:.1}; {n} steps, {:.3} ms each; overlaps at rest {} (deepest {:.1})",
            n as f64 / 120.0,
            ms / n.max(1) as f64,
            o.0,
            o.1
        );
        summary.push(format!("\"global_rest_s\":{:.2},\"global_mean\":{mean:.1},\"global_max\":{max:.1},\"global_peak\":{top:.1},\"global_overlaps\":{}", n as f64 / 120.0, o.0));
    }
    let drag_s: f64 = arg("--drag").and_then(|v| v.parse().ok()).unwrap_or(0.0);
    if drag_s > 0.0 && w.at_rest() {
        let drop = std::env::args().any(|a| a == "--drop");
        w.all_poses(&mut all);
        let n = all.len().max(1) as f64;
        let c = [
            all.iter().map(|e| e.1.pos[0]).sum::<f64>() / n,
            all.iter().map(|e| e.1.pos[1]).sum::<f64>() / n,
        ];
        let row = all
            .iter()
            .min_by(|a, b| {
                (a.1.pos[0] - c[0])
                    .hypot(a.1.pos[1] - c[1])
                    .total_cmp(&(b.1.pos[0] - c[0]).hypot(b.1.pos[1] - c[1]))
            })
            .map_or(0, |e| e.0);
        let from = w.pose(row).expect("dragged card").pos;
        let start: Vec<[f64; 3]> = all.iter().map(|e| e.1.pos).collect();
        let (drag_steps, hold_steps) = ((drag_s * 120.0) as u64, if drop { 30 } else { 0 });
        let (mut moved, mut busy, mut top) = (std::collections::HashSet::new(), 0u64, 0.0f32);
        let mut step = 0u64;
        let mut released = None;
        let mut changed = Vec::new();
        let t0 = std::time::Instant::now();
        while step < drag_steps + hold_steps + 120 * 30 {
            if step <= drag_steps + hold_steps && step.is_multiple_of(2) && released.is_none() {
                let k = (step.min(drag_steps)) as f64 / drag_steps as f64;
                w.apply(
                    WorldCmd::Hold {
                        row,
                        target: Pose::flat(from[0] + 848.5 * k, from[1] + 848.5 * k),
                    },
                    &mut out,
                );
            }
            if step == drag_steps + hold_steps && released.is_none() {
                w.apply(
                    WorldCmd::Release {
                        row,
                        vel: None,
                        cancel: false,
                    },
                    &mut out,
                );
                released = Some(step);
            }
            w.step(&mut out);
            out.clear();
            busy += 1;
            changed.clear();
            w.drain_changed(&mut changed);
            for e in &changed {
                moved.insert(e.0);
                if e.0 != row {
                    top = top.max((e.2.lin[0] * e.2.lin[0] + e.2.lin[1] * e.2.lin[1]).sqrt());
                }
            }
            step += 1;
            if released.is_some() && w.at_rest() {
                break;
            }
        }
        w.all_poses(&mut all);
        let o = overlaps(&w, &all, 0.5);
        let far = all
            .iter()
            .zip(&start)
            .filter(|(e, s)| e.0 != row && (e.1.pos[0] - s[0]).hypot(e.1.pos[1] - s[1]) > 1.0)
            .count();
        let after = released.map_or(f64::NAN, |r| (step - r) as f64 / 120.0);
        eprintln!(
            "drag: rest {after:.2} s after the release; {} cards published moving, {far} moved more than a unit; fastest other card {top:.1}; {busy} steps, {:.3} ms of step time each; overlaps at rest {} (deepest {:.1})",
            moved.len(),
            t0.elapsed().as_secs_f64() * 1e3 / busy.max(1) as f64,
            o.0,
            o.1
        );
    }
    eprintln!(
        "{cards} cards, {:.2} s of wall time",
        t.elapsed().as_secs_f64()
    );
    if json {
        println!("{{{}}}", summary.join(","));
    }
}

/// `--diag`'s memory: per overlapping pair, its last steps as (step, overlap x, overlap y,
/// relative speed).
type History = std::collections::HashMap<(u32, u32), Vec<(u64, f64, f64, f64)>>;

/// One step of `--diag`: every pair of overlapping colliders (sweep along x), its overlap along
/// x and y kept for the last 40 steps; a pair passing 30 units deep for the first time is printed
/// with that history and both cards' state.
fn diagnose(
    w: &World,
    all: &[(u32, Pose, lince_dynamics::Vel)],
    step: u64,
    hist: &mut History,
    events: &mut u32,
) {
    let half: Vec<[f64; 2]> = all
        .iter()
        .map(|e| w.collider_half(e.0).unwrap_or([0.0; 2]))
        .collect();
    let mut order: Vec<usize> = (0..all.len()).collect();
    order.sort_by(|&a, &b| {
        (all[a].1.pos[0] - half[a][0]).total_cmp(&(all[b].1.pos[0] - half[b][0]))
    });
    let mut seen_now = std::collections::HashSet::new();
    for (k, &i) in order.iter().enumerate() {
        let right = all[i].1.pos[0] + half[i][0];
        for &j in &order[k + 1..] {
            if all[j].1.pos[0] - half[j][0] >= right {
                break;
            }
            let ox = half[i][0] + half[j][0] - (all[i].1.pos[0] - all[j].1.pos[0]).abs();
            let oy = half[i][1] + half[j][1] - (all[i].1.pos[1] - all[j].1.pos[1]).abs();
            if ox <= 0.5 || oy <= 0.5 {
                continue;
            }
            let key = (all[i].0.min(all[j].0), all[i].0.max(all[j].0));
            seen_now.insert(key);
            let h = hist.entry(key).or_default();
            let was = h.last().map_or(0.0, |e| e.1.min(e.2));
            let rel = {
                let (a, b) = (all[i].2.lin, all[j].2.lin);
                (f64::from(a[0] - b[0])).hypot(f64::from(a[1] - b[1]))
            };
            h.push((step, ox, oy, rel));
            if h.len() > 40 {
                h.remove(0);
            }
            let now = ox.min(oy);
            if was <= 30.0 && now > 30.0 && *events < 12 {
                *events += 1;
                let (a, b) = (key.0, key.1);
                let (ia, ib) = if all[i].0 == a { (i, j) } else { (j, i) };
                eprintln!(
                    "DIAG step {step} t={:.3}s pair {a}-{b}: overlap x {ox:.1} y {oy:.1}",
                    step as f64 / 120.0
                );
                for (r, ix) in [(a, ia), (b, ib)] {
                    let e = &all[ix];
                    eprintln!(
                        "  card {r}: at ({:.1}, {:.1}) v ({:.1}, {:.1}) collider half ({:.1}, {:.1}) asleep {:?}",
                        e.1.pos[0],
                        e.1.pos[1],
                        e.2.lin[0],
                        e.2.lin[1],
                        half[ix][0],
                        half[ix][1],
                        w.is_sleeping(r)
                    );
                }
                let line: Vec<String> = h
                    .iter()
                    .map(|e| format!("{}:{:.0}/{:.0}@{:.0}", e.0, e.1, e.2, e.3))
                    .collect();
                eprintln!("  history (step:ox/oy@relative speed): {}", line.join(" "));
            }
        }
    }
    hist.retain(|k, _| seen_now.contains(k));
}

/// The CPU time of this process's thread named `name`, seconds (user + system, from the kernel).
fn thread_cpu_s(name: &str) -> Option<f64> {
    let tick = 100.0;
    for e in std::fs::read_dir("/proc/self/task").ok()?.flatten() {
        let comm = std::fs::read_to_string(e.path().join("comm")).unwrap_or_default();
        if comm.trim() != name {
            continue;
        }
        let stat = std::fs::read_to_string(e.path().join("stat")).ok()?;
        let rest = &stat[stat.rfind(')')? + 2..];
        let f: Vec<&str> = rest.split_whitespace().collect();
        let (u, s): (f64, f64) = (f.get(11)?.parse().ok()?, f.get(12)?.parse().ok()?);
        return Some((u + s) / tick);
    }
    None
}

fn main() {
    let cards: u32 = arg("--cards").and_then(|v| v.parse().ok()).unwrap_or(1_000);
    let links: u32 = arg("--links")
        .and_then(|v| v.parse().ok())
        .unwrap_or(2 * cards);
    let ticks: u32 = arg("--ticks").and_then(|v| v.parse().ok()).unwrap_or(120);
    let window: f64 = arg("--resize-window")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0);
    let max_s: f64 = arg("--max").and_then(|v| v.parse().ok()).unwrap_or(90.0);
    let drag_s: f64 = arg("--drag").and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let drop = std::env::args().any(|a| a == "--drop");
    let json = std::env::args().any(|a| a == "--json");

    let mut rng = Lcg(0x5eed_0002);
    let world = 1;
    let area = 7;
    let layout = GraphLayout::default();
    let mut spec = AreaSpec::rect([0.0, 0.0], [600.0, 400.0]);
    spec.graph = Some(layout);
    spec.own_cards_only = true;
    spec.reach = Reach::Unlimited;
    let varied = std::env::args().any(|a| a == "--varied");
    let mut size_rng = Lcg(0x5eed_0004);
    let sizes: Vec<[f64; 2]> = (0..cards)
        .map(|_| {
            if varied {
                [
                    240.0 + (size_rng.f() * 120.0).round(),
                    80.0 + (size_rng.f() * 160.0).round(),
                ]
            } else {
                [280.0, 112.0]
            }
        })
        .collect();
    let bodies: Vec<_> = seeds(&sizes, layout.clearance)
        .into_iter()
        .enumerate()
        .map(|(k, p)| {
            (
                k as u32,
                BodySpec {
                    pose: Pose::flat(p[0], p[1]),
                    size: sizes[k],
                    kind: BodyKind::Dynamic,
                    group: None,
                    record: Some(k as u64),
                    source: Some(area),
                    flags: 0,
                },
            )
        })
        .collect();
    let cluster = 20u32.min(cards.max(1));
    let clusters = cards.div_ceil(cluster);
    let mut l: Vec<(u32, u32)> = Vec::with_capacity(links as usize);
    while (l.len() as u32) < links {
        let a = rng.below(cards);
        let b = if (l.len() as u32) < links * 4 / 5 {
            ((a / cluster) * cluster + rng.below(cluster)).min(cards - 1)
        } else {
            (rng.below(clusters) * cluster + rng.below(cluster)).min(cards - 1)
        };
        if a != b {
            l.push((a, b));
        }
    }
    let mut resizes: Vec<(f64, u32, [f64; 2])> = if std::env::args().any(|a| a == "--no-resize") {
        Vec::new()
    } else if std::env::args().any(|a| a == "--open") {
        vec![(0.0, 0, [680.0, 400.0])]
    } else {
        (0..cards)
            .map(|k| {
                let t = rng.f() * window;
                let h = if varied {
                    (sizes[k as usize][1] * (0.8 + 0.4 * rng.f())).round()
                } else {
                    80.0 + (rng.f() * 80.0).round()
                };
                (t, k, [sizes[k as usize][0], h])
            })
            .collect()
    };
    resizes.sort_by(|a, b| a.0.total_cmp(&b.0));
    if std::env::args().any(|a| a == "--world-only") {
        world_only(cards, ticks, l, bodies, spec, max_s, &resizes);
        return;
    }

    let (thread_links, mut ends) = local_links();
    let mut tuning = Tuning::default();
    if std::env::args().any(|a| a == "--no-prelayout") {
        tuning.prelayout_iterations = 0;
    }
    if let Some(v) = arg("--pre-iterations").and_then(|v| v.parse().ok()) {
        tuning.prelayout_iterations = v;
    }
    if let Some(v) = arg("--pre-coarse").and_then(|v| v.parse().ok()) {
        tuning.prelayout_coarse_work = v;
    }
    let join = spawn(
        Config {
            tuning: Some(tuning),
            ..Config::default()
        },
        thread_links,
    );
    ends.cmd.send(DynCmd::World {
        world,
        settings: WorldSettings {
            physics: true,
            ..WorldSettings::default()
        },
    });
    ends.cmd.send(DynCmd::SetArea {
        world,
        area,
        spec: Box::new(spec),
    });
    let t0 = Instant::now();
    ends.cmd.send(DynCmd::SettleBatch {
        world,
        batch: 1,
        bodies,
        ticks,
    });
    ends.cmd.send(DynCmd::SetLinks {
        world,
        links: Arc::from(l),
    });
    ends.cmd.flush();

    let mut next_resize = 0;

    let mut placed_s: Option<f64> = None;
    let mut last_resize_s: Option<f64> = None;
    let mut rest_s: Option<f64> = None;
    let mut at: Vec<[f64; 2]> = vec![[0.0; 2]; cards as usize];
    let mut drag: Option<(u32, [f64; 2], f64)> = None;
    let mut released_s: Option<f64> = None;
    let mut rest_after_release_s: Option<f64> = None;
    let mut moved_in_drag: std::collections::HashSet<u32> = std::collections::HashSet::new();
    let mut cpu_at_drag = f64::NAN;
    let mut frames_moving_in_drag = 0u64;
    let (mut frames, mut moving_frames, mut moved_bodies) = (0u64, 0u64, 0u64);
    let mut last_motion_s = 0.0;
    let mut peak_speed = 0.0f32;
    let frame = Duration::from_nanos(16_666_667);
    let mut next_frame = Instant::now();
    loop {
        let now = t0.elapsed().as_secs_f64();
        while let Some(e) = ends.stage.recv() {
            if let DynEvent::Placed { .. } = e {
                placed_s.get_or_insert(now);
            }
        }
        while ends.content.recv().is_some() {}
        if let Some(p) = placed_s {
            while next_resize < resizes.len() && p + resizes[next_resize].0 <= now {
                let (_, row, size) = resizes[next_resize];
                ends.cmd.send(DynCmd::Resize { row, size });
                last_resize_s = Some(now);
                next_resize += 1;
            }
            ends.cmd.flush();
        }
        frames += 1;
        if let Some((row, from, began)) = drag
            && released_s.is_none()
        {
            let t = ((now - began) / drag_s).min(1.0);
            ends.cmd.send(DynCmd::Hold {
                row,
                target: Pose::flat(from[0] + 848.5 * t, from[1] + 848.5 * t),
            });
            if t >= 1.0 && (!drop || now - began >= drag_s + 0.25) {
                ends.cmd.send(DynCmd::Release { row });
                released_s = Some(now);
            }
            ends.cmd.flush();
        }
        if let Some(s) = ends.snapshots.take() {
            for e in &s.poses {
                if let Some(p) = at.get_mut(e.0 as usize) {
                    *p = [e.1.pos[0], e.1.pos[1]];
                }
                if placed_s.is_some() {
                    peak_speed =
                        peak_speed.max((e.2.lin[0] * e.2.lin[0] + e.2.lin[1] * e.2.lin[1]).sqrt());
                }
                if drag.is_some() {
                    moved_in_drag.insert(e.0);
                }
            }
            if drag.is_some() && !s.poses.is_empty() {
                frames_moving_in_drag += 1;
            }
            if !s.poses.is_empty() && placed_s.is_some() {
                moving_frames += 1;
                moved_bodies += s.poses.len() as u64;
                last_motion_s = now;
            }
            let settled = s.settled;
            ends.snapshots.give_back(s);
            if settled && placed_s.is_some() && next_resize == resizes.len() {
                if rest_s.is_none() {
                    rest_s = Some(now);
                }
                if released_s.is_some() {
                    rest_after_release_s = Some(now);
                    break;
                }
                if drag_s <= 0.0 {
                    break;
                }
                if drag.is_none() {
                    let n = at.len().max(1) as f64;
                    let c = [
                        at.iter().map(|p| p[0]).sum::<f64>() / n,
                        at.iter().map(|p| p[1]).sum::<f64>() / n,
                    ];
                    let row = (0..at.len()).min_by(|&a, &b| {
                        let da = (at[a][0] - c[0]).powi(2) + (at[a][1] - c[1]).powi(2);
                        let db = (at[b][0] - c[0]).powi(2) + (at[b][1] - c[1]).powi(2);
                        da.total_cmp(&db)
                    });
                    if let Some(row) = row {
                        let from = at[row];
                        drag = Some((row as u32, from, now));
                        cpu_at_drag = thread_cpu_s("dynamics").unwrap_or(f64::NAN);
                    }
                }
            }
        }
        if now > max_s {
            break;
        }
        next_frame += frame;
        let wait = next_frame.saturating_duration_since(Instant::now());
        std::thread::sleep(wait);
    }
    let cpu = thread_cpu_s("dynamics").unwrap_or(f64::NAN);
    ends.cmd.send(DynCmd::Stop);
    ends.cmd.flush();
    let report = join.join().expect("the dynamics thread");
    let p = placed_s.unwrap_or(f64::NAN);
    let after = last_resize_s.unwrap_or(p);
    let rest = rest_s.unwrap_or(f64::NAN);
    let after_release = match (released_s, rest_after_release_s) {
        (Some(r), Some(t)) => t - r,
        _ => f64::NAN,
    };
    let drag_cpu = cpu - cpu_at_drag;
    let drag_moved = moved_in_drag.len();
    let mean_step = report.step_ns_total as f64 / report.steps.max(1) as f64 / 1e6;
    let summary = format!(
        "{{\"cards\":{cards},\"links\":{links},\"ticks\":{ticks},\"resize_window_s\":{window},\"profile\":\"{}\",\"placed_s\":{p:.3},\"last_resize_s\":{after:.3},\"rest_s\":{rest:.3},\"rest_after_last_change_s\":{:.3},\"drag_s\":{drag_s},\"rest_after_release_s\":{after_release:.3},\"drag_cards_moved\":{drag_moved},\"drag_frames_with_motion\":{frames_moving_in_drag},\"drag_thread_cpu_s\":{drag_cpu:.2},\"last_motion_s\":{last_motion_s:.3},\"peak_speed\":{peak_speed:.1},\"frames\":{frames},\"frames_with_motion\":{moving_frames},\"bodies_moved_per_frame\":{:.1},\"steps\":{},\"late_ticks\":{},\"step_mean_ms\":{mean_step:.4},\"step_max_ms\":{:.3},\"step_time_s\":{:.3},\"thread_cpu_s\":{cpu:.2},\"snapshots\":{}}}",
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        rest - after,
        moved_bodies as f64 / moving_frames.max(1) as f64,
        report.steps,
        report.late_ticks,
        report.step_ns_max as f64 / 1e6,
        report.step_ns_total as f64 / 1e9,
        report.snapshots,
    );
    eprintln!(
        "placed at {p:.2} s; last resize at {after:.2} s; rest at {rest:.2} s ({:.2} s after the last change); rest {after_release:.2} s after the drag's release ({drag_moved} cards moved, {frames_moving_in_drag} frames with motion, thread CPU {drag_cpu:.2} s from the drag's start); frames with motion {moving_frames} of {frames}; peak speed {peak_speed:.1}; steps {} (late ticks {}), step mean {mean_step:.3} ms, max {:.2} ms; thread step time {:.2} s, thread CPU {cpu:.2} s",
        rest - after,
        report.steps,
        report.late_ticks,
        report.step_ns_max as f64 / 1e6,
        report.step_ns_total as f64 / 1e9,
    );
    if json {
        println!("{summary}");
    }
}
