//! H1 on the physics thread's world: 1,000 cards and 2,000 links under the relation view's graph
//! layout (`01` §13.1, `04d` §1, `05o` H1). Measures the time of each step (`World::step`) and
//! of assembling the snapshot.
//!
//! Scene (`04d` §1, `05o`): cards of 280 × 112 units, one graph Area with the default settings
//! and unlimited reach, 2,000 links (50 clusters of 20 cards: 1,600 links inside clusters and
//! 400 between them), cards starting at random in an 8,000 × 5,000 box. Phases: the layout runs
//! for 10 s (1,200 steps); then one card is dragged along a 1,200-unit diagonal through the
//! cluster over 4 s (480 steps). Everything is deterministic: the same binary does the same work.
//!
//! Usage: `dynamics-h1 [--cards N] [--links M] [--iterations K] [--json]`
//! Output: a summary on stderr; with `--json`, one JSON object on stdout.

use lince_dynamics::{AreaSpec, BodySpec, GraphLayout, Outbox, Pose, World, WorldCmd, WorldSettings};
use std::time::Instant;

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

#[derive(Default)]
struct Phase {
    step_ns: Vec<u64>,
    forces_ns: u64,
    solver_ns: u64,
    after_ns: u64,
    snapshot_ns: Vec<u64>,
    awake: u64,
    pairs: u64,
    contacts: Vec<usize>,
}

fn quantile(sorted: &[u64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let pos = q * (sorted.len() - 1) as f64;
    let (lo, hi) = (pos.floor() as usize, pos.ceil() as usize);
    sorted[lo] as f64 * (1.0 - (pos - lo as f64)) + sorted[hi] as f64 * (pos - lo as f64)
}

impl Phase {
    fn summary(&self, name: &str) -> String {
        let mut s = self.step_ns.clone();
        s.sort_unstable();
        let n = s.len().max(1) as f64;
        let mean = s.iter().sum::<u64>() as f64 / n;
        let mut snap = self.snapshot_ns.clone();
        snap.sort_unstable();
        format!(
            "{{\"phase\":\"{name}\",\"steps\":{},\"mean_ms\":{:.4},\"p50_ms\":{:.4},\"p95_ms\":{:.4},\"p99_ms\":{:.4},\"max_ms\":{:.4},\"forces_mean_ms\":{:.4},\"solver_mean_ms\":{:.4},\"after_mean_ms\":{:.4},\"snapshot_mean_ms\":{:.4},\"awake_mean\":{:.1},\"layout_pairs_mean\":{:.0}}}",
            s.len(),
            mean / 1e6,
            quantile(&s, 0.5) / 1e6,
            quantile(&s, 0.95) / 1e6,
            quantile(&s, 0.99) / 1e6,
            s.last().copied().unwrap_or(0) as f64 / 1e6,
            self.forces_ns as f64 / n / 1e6,
            self.solver_ns as f64 / n / 1e6,
            self.after_ns as f64 / n / 1e6,
            snap.iter().sum::<u64>() as f64 / snap.len().max(1) as f64 / 1e6,
            self.awake as f64 / n,
            self.pairs as f64 / n,
        )
    }
}

fn main() {
    let cards: u32 = arg("--cards").and_then(|v| v.parse().ok()).unwrap_or(1_000);
    let links: u32 = arg("--links").and_then(|v| v.parse().ok()).unwrap_or(2 * cards);
    let iterations: u8 = arg("--iterations").and_then(|v| v.parse().ok()).unwrap_or(4);
    let json = std::env::args().any(|a| a == "--json");
    // `spread`: the cards far apart on a grid, no layout, kept awake by a faint pull: the solver's
    // cost per awake body with no contacts (an exploratory floor, not H1).
    let spread = arg("--scene").as_deref() == Some("spread");

    let mut w = World::new(1, WorldSettings { solver_iterations: iterations, ..WorldSettings::default() });
    let mut out = Outbox::default();
    let mut rng = Lcg(0x5eed_0001);
    let mut g = AreaSpec::rect([0.0, 0.0], [200_000.0, 200_000.0]);
    if spread {
        g.forces.push(lince_dynamics::Force { kind: lince_dynamics::ForceKind::Attract, law: lince_dynamics::ForceLaw::Simple, strength: 50.0, target: None });
        g.selector = Some(std::sync::Arc::new(lince_dynamics::RecordSet::from_query_order(0..cards as u64)));
    } else {
        g.graph = Some(GraphLayout::default());
    }
    w.apply(WorldCmd::SetArea { area: 1, spec: Box::new(g) }, &mut out);
    let side = (cards as f64).sqrt().ceil() as u32;
    for i in 0..cards {
        let mut spec = if spread {
            BodySpec::card((i % side) as f64 * 1_000.0 - 50_000.0, (i / side) as f64 * 1_000.0 - 50_000.0, 280.0, 112.0)
        } else {
            BodySpec::card(rng.f() * 8_000.0 - 4_000.0, rng.f() * 5_000.0 - 2_500.0, 280.0, 112.0)
        };
        spec.record = Some(i as u64);
        w.apply(WorldCmd::AddBody { row: i, spec }, &mut out);
    }
    let cluster = 20u32.min(cards.max(1));
    let clusters = cards.div_ceil(cluster);
    let inside = links * 4 / 5;
    let mut l: Vec<(u32, u32)> = Vec::with_capacity(links as usize);
    while (l.len() as u32) < links {
        let a = rng.below(cards);
        let b = if (l.len() as u32) < inside {
            let c = a / cluster;
            (c * cluster + rng.below(cluster)).min(cards - 1)
        } else {
            (rng.below(clusters) * cluster + rng.below(cluster)).min(cards - 1)
        };
        if a != b {
            l.push((a, b));
        }
    }
    if !spread {
        w.apply(WorldCmd::SetLinks { links: l.into() }, &mut out);
    }

    let mut poses = Vec::new();
    let mut run = |w: &mut World, phase: &mut Phase, steps: usize, drive: &mut dyn FnMut(&mut World, usize, &mut Outbox)| {
        for k in 0..steps {
            drive(w, k, &mut out);
            let t0 = Instant::now();
            w.step(&mut out);
            let t1 = Instant::now();
            poses.clear();
            w.drain_changed(&mut poses);
            poses.sort_unstable_by_key(|e| e.0);
            let t2 = Instant::now();
            out.clear();
            phase.step_ns.push((t1 - t0).as_nanos() as u64);
            phase.snapshot_ns.push((t2 - t1).as_nanos() as u64);
            let s = w.stats();
            phase.forces_ns += s.forces_ns;
            phase.solver_ns += s.solver_ns;
            phase.after_ns += s.after_ns;
            phase.awake += s.awake as u64;
            phase.pairs += s.pairs;
            if k % 60 == 59 {
                phase.contacts.push(w.contact_count());
            }
        }
    };

    let t_all = Instant::now();
    let mut layout = Phase::default();
    run(&mut w, &mut layout, 1_200, &mut |_, _, _| {});
    let heat_after_layout = w.heat(1).unwrap_or(0.0);

    // The card nearest the cluster's centre, dragged along a 1,200-unit diagonal over 4 s.
    let mut all = Vec::new();
    w.all_poses(&mut all);
    let n = all.len().max(1) as f64;
    let c = [all.iter().map(|e| e.1.pos[0]).sum::<f64>() / n, all.iter().map(|e| e.1.pos[1]).sum::<f64>() / n];
    let dragged = all.iter().min_by(|a, b| {
        let da = (a.1.pos[0] - c[0]).powi(2) + (a.1.pos[1] - c[1]).powi(2);
        let db = (b.1.pos[0] - c[0]).powi(2) + (b.1.pos[1] - c[1]).powi(2);
        da.total_cmp(&db)
    });
    let (row, start) = dragged.map(|e| (e.0, e.1.pos)).unwrap_or((0, [0.0; 3]));
    let from = [start[0] - 424.0, start[1] - 424.0];
    let mut drag = Phase::default();
    run(&mut w, &mut drag, 480, &mut |w, k, out| {
        let t = k as f64 / 479.0;
        let target = Pose::flat(from[0] + 848.0 * t, from[1] + 848.0 * t);
        w.apply(WorldCmd::Hold { row, target }, out);
        if k == 479 {
            w.apply(WorldCmd::Release { row, vel: None, cancel: false }, out);
        }
    });
    let mut both = Phase::default();
    for p in [&layout, &drag] {
        both.step_ns.extend_from_slice(&p.step_ns);
        both.snapshot_ns.extend_from_slice(&p.snapshot_ns);
        both.forces_ns += p.forces_ns;
        both.solver_ns += p.solver_ns;
        both.after_ns += p.after_ns;
        both.awake += p.awake;
        both.pairs += p.pairs;
    }
    let elapsed = t_all.elapsed().as_secs_f64();
    let loadavg = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let summary = format!(
        "{{\"cards\":{cards},\"links\":{links},\"engine\":\"{}\",\"block_solver\":{},\"solver_iterations\":{iterations},\"profile\":\"{}\",\"avx2\":{},\"heat_after_layout\":{heat_after_layout:.4},\"elapsed_s\":{elapsed:.2},\"loadavg_end\":\"{}\",\"phases\":[{},{},{}]}}",
        if cfg!(feature = "plane") {
            "planar engine (flat world of unturned cards)"
        } else if cfg!(feature = "f32") {
            "rapier3d f32, workspace-local frame"
        } else {
            "rapier3d-f64"
        },
        cfg!(feature = "block-solver"),
        if cfg!(debug_assertions) { "debug" } else { "release" },
        cfg!(target_feature = "avx2"),
        loadavg.trim(),
        layout.summary("layout_10s"),
        drag.summary("drag_4s"),
        both.summary("all"),
    );
    for (name, p) in [("layout 10 s", &layout), ("drag 4 s", &drag), ("all", &both)] {
        let mut s = p.step_ns.clone();
        s.sort_unstable();
        let mean = s.iter().sum::<u64>() as f64 / s.len().max(1) as f64;
        eprintln!(
            "{name:<12} step mean {:.3} ms  p50 {:.3}  p95 {:.3}  p99 {:.3}  max {:.3} | forces {:.3} solver {:.3} after {:.3} | awake {:.0} pairs {:.0} | contacts {:?}",
            mean / 1e6,
            quantile(&s, 0.5) / 1e6,
            quantile(&s, 0.95) / 1e6,
            quantile(&s, 0.99) / 1e6,
            s.last().copied().unwrap_or(0) as f64 / 1e6,
            p.forces_ns as f64 / s.len().max(1) as f64 / 1e6,
            p.solver_ns as f64 / s.len().max(1) as f64 / 1e6,
            p.after_ns as f64 / s.len().max(1) as f64 / 1e6,
            p.awake as f64 / s.len().max(1) as f64,
            p.pairs as f64 / s.len().max(1) as f64,
            p.contacts,
        );
    }
    if json {
        println!("{summary}");
    }
}
