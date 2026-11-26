//! A spatial physics bench on rapier3d-f64 (HANDOFF next steps; `04d` §8 #7 kept rapier for
//! spatial worlds): N rigid bodies settling under gravity in a room of static colliders sent as
//! the Stage will send World's model (`StaticShape`, `WorldCmd::SetStatic`, D-35).
//!
//! The room: a floor and four walls (boxes), a ramp and a table (meshes), a dome of 352
//! triangles (a model), a terrain tile of 41 × 41 heights. The bodies: cards of the product's
//! sizes (160–320 × 80–200, the world's slab of 16 deep), dropped in layers above the room at
//! random orientations. Timed per step: `World::step`, and the snapshot (`drain_changed`, sorted,
//! merged for a reader at 60 Hz as in `dynamics-h1`). Reported: step mean and quantiles, snapshot
//! cost, when the bodies sleep (half, 95 %, all), and the share of a core at 120 Hz while awake.
//!
//! Usage: `dynamics-spatial [--bodies N] [--max S] [--gravity G] [--damping C] [--sleep-speed V]
//! [--slab D] [--iterations I] [--json]` (the last three: the world's settings, for item 2 of
//! HANDOFF's next steps: piles of thin cards that do not rest).

use lince_dynamics::{BodyKind, BodySpec, Outbox, Pose, StaticShape, World, WorldCmd, WorldSettings};
use std::sync::Arc;
use std::time::Instant;

struct Lcg(u64);

impl Lcg {
    fn f(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64) / ((1u64 << 53) as f64)
    }
}

fn arg(name: &str) -> Option<String> {
    std::env::args().skip_while(|a| a != name).nth(1)
}

fn quantile(sorted: &[u64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let pos = q * (sorted.len() - 1) as f64;
    let (lo, hi) = (pos.floor() as usize, pos.ceil() as usize);
    sorted[lo] as f64 * (1.0 - (pos - lo as f64)) + sorted[hi] as f64 * (pos - lo as f64)
}

/// A random unit quaternion (x, y, z, w), uniform over orientations.
fn random_rotation(rng: &mut Lcg) -> [f32; 4] {
    let (u1, u2, u3) = (rng.f(), rng.f() * std::f64::consts::TAU, rng.f() * std::f64::consts::TAU);
    let (a, b) = ((1.0 - u1).sqrt(), u1.sqrt());
    [(a * u2.sin()) as f32, (a * u2.cos()) as f32, (b * u3.sin()) as f32, (b * u3.cos()) as f32]
}

fn boxed(centre: [f64; 3], half: [f32; 3]) -> StaticShape {
    StaticShape::Box { centre, rot: Pose::IDENTITY_ROT, half }
}

/// The room's static colliders, as World's model would describe them.
fn room() -> Vec<StaticShape> {
    let mut v = vec![
        // Floor and walls: a 6,000 × 6,000 room, walls 1,200 high.
        boxed([0.0, 0.0, -50.0], [3_100.0, 3_100.0, 50.0]),
        boxed([3_050.0, 0.0, 600.0], [50.0, 3_100.0, 600.0]),
        boxed([-3_050.0, 0.0, 600.0], [50.0, 3_100.0, 600.0]),
        boxed([0.0, 3_050.0, 600.0], [3_100.0, 50.0, 600.0]),
        boxed([0.0, -3_050.0, 600.0], [3_100.0, 50.0, 600.0]),
    ];
    // A ramp: a wedge 1,200 long rising to 500, in the +x +y quarter.
    let ramp: Vec<[f32; 3]> = vec![[0.0, 0.0, 0.0], [1_200.0, 0.0, 0.0], [1_200.0, 800.0, 0.0], [0.0, 800.0, 0.0], [1_200.0, 0.0, 500.0], [1_200.0, 800.0, 500.0]];
    let ramp_tris: Vec<[u32; 3]> = vec![[0, 1, 4], [0, 4, 5], [0, 5, 3], [3, 5, 2], [1, 2, 5], [1, 5, 4], [0, 3, 2], [0, 2, 1]];
    v.push(StaticShape::Mesh { pose: Pose { pos: [600.0, 900.0, 0.0], rot: Pose::IDENTITY_ROT, scale: 1.0 }, vertices: ramp.into(), triangles: ramp_tris.into() });
    // A table: a closed box mesh 900 × 600 × 400, in the −x +y quarter.
    let (hx, hy, hz) = (450.0f32, 300.0f32, 200.0f32);
    let tv: Vec<[f32; 3]> = (0..8).map(|i| [if i & 1 == 0 { -hx } else { hx }, if i & 2 == 0 { -hy } else { hy }, if i & 4 == 0 { -hz } else { hz }]).collect();
    let tt: Vec<[u32; 3]> = vec![[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]];
    v.push(StaticShape::Mesh { pose: Pose { pos: [-1_600.0, 1_500.0, 200.0], rot: Pose::IDENTITY_ROT, scale: 1.0 }, vertices: tv.into(), triangles: tt.into() });
    // A dome: half a UV sphere of radius 500, 6 rings of 32 segments closed by a fan at the top
    // (352 triangles), in the +x −y quarter.
    let (seg, rings, r) = (32u32, 6u32, 500.0f32);
    let mut dv: Vec<[f32; 3]> = Vec::new();
    for j in 0..rings {
        let phi = std::f32::consts::FRAC_PI_2 * j as f32 / rings as f32;
        for i in 0..seg {
            let th = std::f32::consts::TAU * i as f32 / seg as f32;
            dv.push([r * phi.cos() * th.cos(), r * phi.cos() * th.sin(), r * phi.sin()]);
        }
    }
    let apex = dv.len() as u32;
    dv.push([0.0, 0.0, r]);
    let mut dt: Vec<[u32; 3]> = Vec::new();
    for j in 0..rings {
        for i in 0..seg {
            let (a, b) = (j * seg + i, j * seg + (i + 1) % seg);
            if j + 1 < rings {
                let (c, d) = (a + seg, b + seg);
                dt.push([a, b, d]);
                dt.push([a, d, c]);
            } else {
                dt.push([a, b, apex]);
            }
        }
    }
    v.push(StaticShape::Mesh { pose: Pose { pos: [1_500.0, -1_500.0, 0.0], rot: Pose::IDENTITY_ROT, scale: 1.0 }, vertices: dv.into(), triangles: dt.into() });
    // A terrain tile: 41 × 41 heights 50 apart, gentle hills up to 240, in the −x −y quarter.
    let (cols, rows, step) = (41u32, 41u32, 50.0);
    let heights: Vec<f32> = (0..rows)
        .flat_map(|y| (0..cols).map(move |x| (120.0 + 120.0 * (x as f64 * step / 300.0).sin() * (y as f64 * step / 250.0).cos()) as f32))
        .collect();
    v.push(StaticShape::Heights { origin: [-2_900.0, -2_900.0, 0.0], step, columns: cols, rows, heights: heights.into() });
    v
}

fn main() {
    let n: u32 = arg("--bodies").and_then(|v| v.parse().ok()).unwrap_or(500);
    let max_s: f64 = arg("--max").and_then(|v| v.parse().ok()).unwrap_or(30.0);
    let gravity: f64 = arg("--gravity").and_then(|v| v.parse().ok()).unwrap_or(9_810.0);
    let damping: f64 = arg("--damping").and_then(|v| v.parse().ok()).unwrap_or(0.5);
    let json = std::env::args().any(|a| a == "--json");
    let d = WorldSettings::default();
    let sleep_speed: f64 = arg("--sleep-speed").and_then(|v| v.parse().ok()).unwrap_or(d.sleep_speed);
    let slab: f64 = arg("--slab").and_then(|v| v.parse().ok()).unwrap_or(d.slab);
    let iterations: u8 = arg("--iterations").and_then(|v| v.parse().ok()).unwrap_or(d.solver_iterations);

    let settings = WorldSettings { physics: true, spatial: true, gravity: [0.0, 0.0, -gravity], damping, sleep_speed, slab, solver_iterations: iterations, ..d };
    let mut w = World::new(1, settings);
    let mut out = Outbox::default();
    let shapes = room();
    let triangles: usize = shapes.iter().map(|s| if let StaticShape::Mesh { triangles, .. } = s { triangles.len() } else { 0 }).sum();
    for (id, s) in shapes.into_iter().enumerate() {
        w.apply(WorldCmd::SetStatic { id: id as u64 + 1, shape: Some(Arc::new(s)) }, &mut out);
    }
    // Layers of up to 18 × 18 cards, 320 apart in the plane and 340 apart in height, from 400 up.
    let mut rng = Lcg(0x5eed_0003);
    let per = 18u32;
    for i in 0..n {
        let layer = i / (per * per);
        let (cx, cy) = ((i % per) as f64, ((i / per) % per) as f64);
        let pos = [-2_720.0 + cx * 320.0 + (rng.f() - 0.5) * 60.0, -2_720.0 + cy * 320.0 + (rng.f() - 0.5) * 60.0, 400.0 + f64::from(layer) * 340.0];
        let size = [160.0 + (rng.f() * 160.0).round(), 80.0 + (rng.f() * 120.0).round()];
        let spec = BodySpec { pose: Pose { pos, rot: random_rotation(&mut rng), scale: 1.0 }, size, kind: BodyKind::Dynamic, group: None, record: Some(u64::from(i)), source: None, flags: 0 };
        w.apply(WorldCmd::AddBody { row: i, spec }, &mut out);
    }
    let (statics, run_by_engine) = w.static_counts();

    let mut step_ns: Vec<u64> = Vec::new();
    let mut snap_ns: Vec<u64> = Vec::new();
    let mut merge_ns: Vec<u64> = Vec::new();
    let (mut poses, mut unread, mut scratch) = (Vec::new(), Vec::new(), Vec::new());
    let gone: std::collections::HashSet<u32> = std::collections::HashSet::new();
    let (mut half_asleep, mut most_asleep, mut rest_s) = (f64::NAN, f64::NAN, f64::NAN);
    let (mut awake_sum, mut contacts_max) = (0u64, 0usize);
    let t_all = Instant::now();
    for k in 0..(max_s * 120.0) as u64 {
        let t0 = Instant::now();
        w.step(&mut out);
        let t1 = Instant::now();
        poses.clear();
        w.drain_changed(&mut poses);
        poses.sort_unstable_by_key(|e| e.0);
        let t2 = Instant::now();
        if k % 2 == 1 {
            let t3 = Instant::now();
            lince_wire_merge(&mut poses, &unread, &gone, &mut scratch);
            merge_ns.push((Instant::now() - t3).as_nanos() as u64);
        } else {
            unread.clear();
            unread.extend_from_slice(&poses);
        }
        out.clear();
        step_ns.push((t1 - t0).as_nanos() as u64);
        snap_ns.push((t2 - t1).as_nanos() as u64);
        let awake = w.stats().awake;
        awake_sum += u64::from(awake);
        let s = (k + 1) as f64 / 120.0;
        if k % 60 == 59 {
            contacts_max = contacts_max.max(w.contact_count());
        }
        // Bodies asleep, counted every tenth of a second (rapier's active set is empty before its
        // first step, so the step's awake count cannot say when bodies sleep).
        let asleep = if k % 12 == 11 { (0..n).filter(|&r| w.is_sleeping(r) == Some(true)).count() as u32 } else { 0 };
        if half_asleep.is_nan() && k % 12 == 11 && asleep * 2 >= n {
            half_asleep = s;
        }
        if most_asleep.is_nan() && k % 12 == 11 && asleep * 20 >= n * 19 {
            most_asleep = s;
        }
        if k % 120 == 119 {
            eprintln!("t={s:>5.1}s awake={awake:>5} step {:.3} ms contacts {}", step_ns.last().copied().unwrap_or(0) as f64 / 1e6, w.contact_count());
        }
        if w.at_rest() {
            rest_s = s;
            break;
        }
    }
    let elapsed = t_all.elapsed().as_secs_f64();
    let steps = step_ns.len();
    let mut sorted = step_ns.clone();
    sorted.sort_unstable();
    let mean = sorted.iter().sum::<u64>() as f64 / steps.max(1) as f64;
    let snap = snap_ns.iter().sum::<u64>() as f64 / snap_ns.len().max(1) as f64;
    let merge = merge_ns.iter().sum::<u64>() as f64 / merge_ns.len().max(1) as f64;
    let loadavg = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let summary = format!(
        "{{\"bodies\":{n},\"engine\":\"rapier3d-f64\",\"profile\":\"{}\",\"sleep_speed\":{sleep_speed},\"slab\":{slab},\"iterations\":{iterations},\"statics\":{statics},\"statics_in_engine\":{run_by_engine},\"mesh_triangles\":{triangles},\"gravity\":{gravity},\"damping\":{damping},\"steps\":{steps},\"mean_ms\":{:.4},\"p50_ms\":{:.4},\"p95_ms\":{:.4},\"p99_ms\":{:.4},\"max_ms\":{:.4},\"snapshot_mean_ms\":{:.4},\"merge_mean_ms\":{:.4},\"awake_mean\":{:.1},\"contacts_max\":{contacts_max},\"half_asleep_s\":{half_asleep:.3},\"asleep_95_s\":{most_asleep:.3},\"rest_s\":{rest_s:.3},\"cpu_share_awake\":{:.4},\"elapsed_s\":{elapsed:.2},\"loadavg_end\":\"{}\"}}",
        if cfg!(debug_assertions) { "debug" } else { "release" },
        mean / 1e6,
        quantile(&sorted, 0.5) / 1e6,
        quantile(&sorted, 0.95) / 1e6,
        quantile(&sorted, 0.99) / 1e6,
        sorted.last().copied().unwrap_or(0) as f64 / 1e6,
        snap / 1e6,
        merge / 1e6,
        awake_sum as f64 / steps.max(1) as f64,
        mean / 1e9 * 120.0,
        loadavg.trim(),
    );
    eprintln!(
        "{n} bodies, {statics} static colliders ({triangles} mesh triangles): {steps} steps, step mean {:.3} ms p50 {:.3} p95 {:.3} p99 {:.3} max {:.3}; snapshot {:.4} ms, merge {:.4} ms; awake mean {:.0}; half asleep at {half_asleep:.2} s, 95 % at {most_asleep:.2} s, at rest at {rest_s:.2} s; {:.1} % of a core while awake",
        mean / 1e6,
        quantile(&sorted, 0.5) / 1e6,
        quantile(&sorted, 0.95) / 1e6,
        quantile(&sorted, 0.99) / 1e6,
        sorted.last().copied().unwrap_or(0) as f64 / 1e6,
        snap / 1e6,
        merge / 1e6,
        awake_sum as f64 / steps.max(1) as f64,
        mean / 1e9 * 120.0 * 100.0,
    );
    if json {
        println!("{summary}");
    }
}

/// The thread's merge of a skipped snapshot into the next (`lince_wire::merge_unread`).
fn lince_wire_merge(poses: &mut Vec<(u32, Pose, lince_dynamics::Vel)>, unread: &[(u32, Pose, lince_dynamics::Vel)], gone: &std::collections::HashSet<u32>, scratch: &mut Vec<(u32, Pose, lince_dynamics::Vel)>) {
    lince_wire::merge_unread(poses, unread, |row| !gone.contains(&row), scratch);
}
