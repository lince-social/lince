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
//! Usage: `dynamics-view [--cards N] [--links M] [--ticks K] [--resize-window S | --no-resize]
//! [--drag S [--drop]] [--max S] [--world-only] [--json]`
//! With `LINCE_DYNAMICS_TRACE=1` the thread prints its trace (heat, restarts by cause, commands).

use lince_dynamics::{AreaSpec, BodyKind, BodySpec, Config, DynCmd, DynEvent, GraphLayout, Outbox, Pose, Reach, World, WorldCmd, WorldSettings, local_links, spawn};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Lcg(u64);

impl Lcg {
    fn f(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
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
/// card owning three times its box with clearance.
fn seeds(n: usize, size: [f64; 2], clearance: f64) -> Vec<[f64; 2]> {
    const GOLDEN: f64 = 2.399_963_229_728_653;
    let area = (size[0] + clearance) * (size[1] + clearance);
    let c = (3.0 * area / std::f64::consts::PI).sqrt();
    (0..n)
        .map(|k| {
            let r = c * (k as f64 + 0.5).sqrt();
            let a = k as f64 * GOLDEN;
            [r * a.cos(), r * a.sin()]
        })
        .collect()
}

/// Pairs of cards whose boxes overlap beyond `slop`: count, deepest, mean (shallower axis).
fn overlaps(all: &[(u32, Pose, lince_dynamics::Vel)], half: [f64; 2], slop: f64) -> (usize, f64, f64) {
    let (mut count, mut max, mut sum) = (0usize, 0.0f64, 0.0f64);
    for i in 0..all.len() {
        for j in (i + 1)..all.len() {
            let ox = 2.0 * half[0] - (all[i].1.pos[0] - all[j].1.pos[0]).abs();
            let oy = 2.0 * half[1] - (all[i].1.pos[1] - all[j].1.pos[1]).abs();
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
fn world_only(cards: u32, ticks: u32, l: Vec<(u32, u32)>, bodies: Vec<(u32, BodySpec)>, spec: AreaSpec, max_s: f64, resizes: &[(f64, u32, [f64; 2])]) {
    let mut w = World::new(1, WorldSettings { physics: true, ..WorldSettings::default() });
    let mut out = Outbox::default();
    w.apply(WorldCmd::SetArea { area: 7, spec: Box::new(spec) }, &mut out);
    w.apply(WorldCmd::SettleBatch { batch: 1, bodies, ticks }, &mut out);
    w.apply(WorldCmd::SetLinks { links: Arc::from(l) }, &mut out);
    let mut all = Vec::new();
    loop {
        if !w.run_batches(64).is_empty() {
            w.apply(WorldCmd::ApplyBatch { batch: 1 }, &mut out);
            break;
        }
    }
    w.all_poses(&mut all);
    let o = overlaps(&all, [140.0, 56.0], 0.5);
    eprintln!("joined: {} cards; overlaps beyond the slop {} (deepest {:.1}, mean {:.1})", all.len(), o.0, o.1, o.2);
    let t = std::time::Instant::now();
    let mut next = 0;
    for step in 1..=(max_s * 120.0) as u64 {
        while next < resizes.len() && resizes[next].0 <= (step - 1) as f64 / 120.0 {
            let (_, row, size) = resizes[next];
            w.apply(WorldCmd::Resize { row, size }, &mut out);
            next += 1;
        }
        w.step(&mut out);
        out.clear();
        let rest = w.at_rest();
        if step % 120 == 0 || rest {
            w.all_poses(&mut all);
            let o = overlaps(&all, [140.0, 56.0], 0.5);
            let vmax = all.iter().map(|e| (e.2.lin[0] * e.2.lin[0] + e.2.lin[1] * e.2.lin[1]).sqrt()).fold(0.0f32, f32::max);
            let fast = all.iter().filter(|e| (e.2.lin[0] * e.2.lin[0] + e.2.lin[1] * e.2.lin[1]).sqrt() > 2.0).count();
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
            break;
        }
    }
    eprintln!("{cards} cards, {:.2} s of wall time", t.elapsed().as_secs_f64());
}

/// The CPU time of this process's thread named `name`, seconds (user + system, from the kernel).
fn thread_cpu_s(name: &str) -> Option<f64> {
    let tick = 100.0; // USER_HZ
    for e in std::fs::read_dir("/proc/self/task").ok()?.flatten() {
        let comm = std::fs::read_to_string(e.path().join("comm")).unwrap_or_default();
        if comm.trim() != name {
            continue;
        }
        let stat = std::fs::read_to_string(e.path().join("stat")).ok()?;
        // Fields after the command's closing parenthesis: state is field 3; utime 14, stime 15.
        let rest = &stat[stat.rfind(')')? + 2..];
        let f: Vec<&str> = rest.split_whitespace().collect();
        let (u, s): (f64, f64) = (f.get(11)?.parse().ok()?, f.get(12)?.parse().ok()?);
        return Some((u + s) / tick);
    }
    None
}

fn main() {
    let cards: u32 = arg("--cards").and_then(|v| v.parse().ok()).unwrap_or(1_000);
    let links: u32 = arg("--links").and_then(|v| v.parse().ok()).unwrap_or(2 * cards);
    let ticks: u32 = arg("--ticks").and_then(|v| v.parse().ok()).unwrap_or(120);
    let window: f64 = arg("--resize-window").and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let max_s: f64 = arg("--max").and_then(|v| v.parse().ok()).unwrap_or(90.0);
    // `--drag S`: once the view rests, the card nearest its centre is held where it is and
    // dragged 1,200 units along a diagonal over S seconds at 60 Hz (as the Program's drag through
    // the cluster), then let go.
    let drag_s: f64 = arg("--drag").and_then(|v| v.parse().ok()).unwrap_or(0.0);
    // `--drop`: the pointer stops at the end and the card is let go a quarter second later (no
    // throw); without it the card is let go moving (thrown, D-10).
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
    let size = [280.0, 112.0];
    let bodies: Vec<_> = seeds(cards as usize, size, layout.clearance)
        .into_iter()
        .enumerate()
        .map(|(k, p)| {
            (k as u32, BodySpec { pose: Pose::flat(p[0], p[1]), size, kind: BodyKind::Dynamic, group: None, record: Some(k as u64), source: Some(area), flags: 0 })
        })
        .collect();
    let cluster = 20u32.min(cards.max(1));
    let clusters = cards.div_ceil(cluster);
    let mut l: Vec<(u32, u32)> = Vec::with_capacity(links as usize);
    while (l.len() as u32) < links {
        let a = rng.below(cards);
        let b = if (l.len() as u32) < links * 4 / 5 { ((a / cluster) * cluster + rng.below(cluster)).min(cards - 1) } else { (rng.below(clusters) * cluster + rng.below(cluster)).min(cards - 1) };
        if a != b {
            l.push((a, b));
        }
    }
    // Each card's natural size, at a random moment of the window after the cards appear: its
    // height somewhere between 80 and 160 (a card's content laid out). `--no-resize`: none.
    let mut resizes: Vec<(f64, u32, [f64; 2])> = if std::env::args().any(|a| a == "--no-resize") {
        Vec::new()
    } else {
        (0..cards).map(|k| (rng.f() * window, k, [280.0, 80.0 + (rng.f() * 80.0).round()])).collect()
    };
    resizes.sort_by(|a, b| a.0.total_cmp(&b.0));
    if std::env::args().any(|a| a == "--world-only") {
        world_only(cards, ticks, l, bodies, spec, max_s, &resizes);
        return;
    }

    let (thread_links, mut ends) = local_links();
    let join = spawn(Config::default(), thread_links);
    ends.cmd.send(DynCmd::World { world, settings: WorldSettings { physics: true, ..WorldSettings::default() } });
    ends.cmd.send(DynCmd::SetArea { world, area, spec: Box::new(spec) });
    let t0 = Instant::now();
    ends.cmd.send(DynCmd::SettleBatch { world, batch: 1, bodies, ticks });
    ends.cmd.send(DynCmd::SetLinks { world, links: Arc::from(l) });
    ends.cmd.flush();

    let mut next_resize = 0;

    let mut placed_s: Option<f64> = None;
    let mut last_resize_s: Option<f64> = None;
    let mut rest_s: Option<f64> = None;
    // The latest pose of every card, from the snapshots.
    let mut at: Vec<[f64; 2]> = vec![[0.0; 2]; cards as usize];
    // The drag: (row, start, began at), and when it was let go; the rest after it.
    let mut drag: Option<(u32, [f64; 2], f64)> = None;
    let mut released_s: Option<f64> = None;
    let mut rest_after_release_s: Option<f64> = None;
    // From the drag's start to the rest after it: the cards that moved, the thread's CPU.
    let mut moved_in_drag: std::collections::HashSet<u32> = std::collections::HashSet::new();
    let mut cpu_at_drag = f64::NAN;
    let mut frames_moving_in_drag = 0u64;
    let (mut frames, mut moving_frames, mut moved_bodies) = (0u64, 0u64, 0u64);
    let mut last_motion_s = 0.0;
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
            ends.cmd.send(DynCmd::Hold { row, target: Pose::flat(from[0] + 848.5 * t, from[1] + 848.5 * t) });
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
                    // The card nearest the cards' centre.
                    let n = at.len().max(1) as f64;
                    let c = [at.iter().map(|p| p[0]).sum::<f64>() / n, at.iter().map(|p| p[1]).sum::<f64>() / n];
                    let row = (0..at.len()).min_by(|&a, &b| {
                        let da = (at[a][0] - c[0]).powi(2) + (at[a][1] - c[1]).powi(2);
                        let db = (at[b][0] - c[0]).powi(2) + (at[b][1] - c[1]).powi(2);
                        da.total_cmp(&db)
                    });
                    if let Some(row) = row {
                        // Held where it is, as the Stage holds a card under the pointer.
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
        "{{\"cards\":{cards},\"links\":{links},\"ticks\":{ticks},\"resize_window_s\":{window},\"profile\":\"{}\",\"placed_s\":{p:.3},\"last_resize_s\":{after:.3},\"rest_s\":{rest:.3},\"rest_after_last_change_s\":{:.3},\"drag_s\":{drag_s},\"rest_after_release_s\":{after_release:.3},\"drag_cards_moved\":{drag_moved},\"drag_frames_with_motion\":{frames_moving_in_drag},\"drag_thread_cpu_s\":{drag_cpu:.2},\"last_motion_s\":{last_motion_s:.3},\"frames\":{frames},\"frames_with_motion\":{moving_frames},\"bodies_moved_per_frame\":{:.1},\"steps\":{},\"late_ticks\":{},\"step_mean_ms\":{mean_step:.4},\"step_max_ms\":{:.3},\"step_time_s\":{:.3},\"thread_cpu_s\":{cpu:.2},\"snapshots\":{}}}",
        if cfg!(debug_assertions) { "debug" } else { "release" },
        rest - after,
        moved_bodies as f64 / moving_frames.max(1) as f64,
        report.steps,
        report.late_ticks,
        report.step_ns_max as f64 / 1e6,
        report.step_ns_total as f64 / 1e9,
        report.snapshots,
    );
    eprintln!(
        "placed at {p:.2} s; last resize at {after:.2} s; rest at {rest:.2} s ({:.2} s after the last change); rest {after_release:.2} s after the drag's release ({drag_moved} cards moved, {frames_moving_in_drag} frames with motion, thread CPU {drag_cpu:.2} s from the drag's start); frames with motion {moving_frames} of {frames}; steps {} (late ticks {}), step mean {mean_step:.3} ms, max {:.2} ms; thread step time {:.2} s, thread CPU {cpu:.2} s",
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
