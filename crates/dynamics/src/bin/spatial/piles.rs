//! The spatial piles bench's machinery (HANDOFF next steps; `04d` §8 #7 kept rapier for spatial
//! worlds), shared by `dynamics-spatial` (the bench's room, `src/bin/spatial.rs`) and
//! `dynamics-rooms` (the product's room, the `lince-dynamics-rooms` package, which includes this
//! file): N cards of the product's sizes (160–320 × 80–200, the world's slab of 16 deep) dropped in
//! layers at random orientations into a room of static colliders sent as the Stage sends World's
//! model (`StaticShape`, `WorldCmd::SetStatic`, D-35), settling under gravity.
//!
//! World-only (the default): the world stepped as fast as it goes, deterministic. Timed per
//! step: `World::step`, and the snapshot (`drain_changed`, sorted, merged for a reader at 60 Hz
//! as in `dynamics-h1`). Reported: when the world rests (simulated time), the steps until then
//! (mean, p50, p99, max), the cards awake over time (`series`, every `--every` seconds), when
//! half and 95 % of them sleep, the share of a core at 120 Hz while settling. `--diag`: once a
//! second, the cards still moving faster than the sleep test allows, and where they are.
//! `--drag S`: once the world rests, the card nearest the room's centre is held and dragged
//! 1,000 units along x through the pile over S seconds, then dropped; reported: the steps
//! during the drag and until the world rests again, and how many cards woke.
//!
//! `--thread`: the same commands to the real thread, in real time, snapshots read at 60 Hz;
//! reported: when the settled snapshot arrives, the thread's CPU until then, and its CPU over
//! the `--after` seconds after it (per second: zero when nothing works at rest).
//!
//! Options: `[--bodies N] [--max S] [--gravity G] [--damping C] [--sleep-speed V] [--slab D]
//! [--iterations I] [--friction F] [--no-lone] [--wake-speed V] [--every S] [--diag] [--drag S]
//! [--thread [--after S]] [--without boxes,meshes,grids] [--grid-tolerance T] [--no-ground]
//! [--mover-reach R] [--corrective V] [--seed S] [--still-time S] [--sleep-under-load]
//! [--contact-hz F] [--static-hz F] [--settle-time S] [--no-ccd]
//! [--arrive N [--every-ticks T]]
//! [--json]` (the world's settings and the spatial
//! tuning of D-49: friction, whether a card at
//! rest sleeps on its own, and how fast a card must move to wake the sleepers it reaches;
//! `--without`: the room without those kinds of static collider; D-51's tolerance of height
//! grids met at a coarser resolution, 0 for the full grids; D-52's ground off).
//!
//! Every run counts the cards that left the world (fell 200 units below every static
//! collider's box: `fallen`); `--diag` also prints, once a second, rapier's narrow phase by what
//! the cards touch (`World::census`: pairs, convex tests, tests that touch, contact points) and,
//! for each card that leaves the world, its height and vertical speed over its last half second.

use lince_dynamics::engine::{Census, Phases};
use lince_dynamics::{
    BodyKind, BodySpec, Config, DynCmd, Outbox, Pose, StaticShape, Tuning, World, WorldCmd,
    WorldSettings, local_links, spawn,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A room to drop the cards into.
pub struct Room {
    /// For the reports: `bench` or `h2`.
    pub name: &'static str,
    /// Its static colliders, with their ids.
    pub statics: Vec<(u64, Arc<StaticShape>)>,
    pub drop: Drop,
    /// The part of the room a point is in, for `--diag`.
    pub region: fn([f64; 3]) -> &'static str,
}

/// Where the cards are dropped: grids of places, each layer 340 above the last from `z0`.
pub struct Drop {
    /// (first place's x, y, columns, rows, spacing) of each grid.
    pub grids: Vec<(f64, f64, u32, u32, f64)>,
    pub z0: f64,
}

impl Drop {
    fn per_layer(&self) -> u32 {
        self.grids.iter().map(|g| g.2 * g.3).sum()
    }

    /// The `i`-th card's place before its jitter.
    fn place(&self, i: u32) -> [f64; 3] {
        let per = self.per_layer();
        let (layer, mut k) = (i / per, i % per);
        for &(x0, y0, cols, rows, step) in &self.grids {
            if k < cols * rows {
                return [
                    x0 + f64::from(k % cols) * step,
                    y0 + f64::from(k / cols) * step,
                    self.z0 + f64::from(layer) * 340.0,
                ];
            }
            k -= cols * rows;
        }
        unreachable!("k < per layer")
    }
}

struct Lcg(u64);

impl Lcg {
    fn f(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64) / ((1u64 << 53) as f64)
    }
}

fn arg(name: &str) -> Option<String> {
    std::env::args().skip_while(|a| a != name).nth(1)
}

fn flag(name: &str) -> bool {
    std::env::args().any(|a| a == name)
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
    let (u1, u2, u3) = (
        rng.f(),
        rng.f() * std::f64::consts::TAU,
        rng.f() * std::f64::consts::TAU,
    );
    let (a, b) = ((1.0 - u1).sqrt(), u1.sqrt());
    [
        (a * u2.sin()) as f32,
        (a * u2.cos()) as f32,
        (b * u3.sin()) as f32,
        (b * u3.cos()) as f32,
    ]
}

/// What the bench runs: the world's settings and tuning, the room and the cards.
struct Scene {
    settings: WorldSettings,
    tuning: Tuning,
    statics: Vec<(u64, Arc<StaticShape>)>,
    bodies: Vec<(u32, BodySpec)>,
    /// Each card's farthest point from its centre (half the diagonal of its collider).
    reach: Vec<f64>,
    /// The part of the room a point is in.
    region: fn([f64; 3]) -> &'static str,
}

fn scene(n: u32, settings: WorldSettings, tuning: Tuning, room: Room, seed: u64) -> Scene {
    let Room {
        statics,
        drop,
        region,
        ..
    } = room;
    let mut rng = Lcg(seed);
    let mut bodies = Vec::with_capacity(n as usize);
    let mut reach = Vec::with_capacity(n as usize);
    for i in 0..n {
        let p = drop.place(i);
        let pos = [
            p[0] + (rng.f() - 0.5) * 60.0,
            p[1] + (rng.f() - 0.5) * 60.0,
            p[2],
        ];
        let size = [
            160.0 + (rng.f() * 160.0).round(),
            80.0 + (rng.f() * 120.0).round(),
        ];
        let spec = BodySpec {
            pose: Pose {
                pos,
                rot: random_rotation(&mut rng),
                scale: 1.0,
            },
            size,
            kind: BodyKind::Dynamic,
            group: None,
            record: Some(u64::from(i)),
            source: None,
            flags: 0,
        };
        reach.push(
            ((size[0] * 0.5).powi(2) + (size[1] * 0.5).powi(2) + (settings.slab * 0.5).powi(2))
                .sqrt(),
        );
        bodies.push((i, spec));
    }
    Scene {
        settings,
        tuning,
        statics,
        bodies,
        reach,
        region,
    }
}

/// How fast a card's farthest point moves, units/s: the speed rapier's sleep test reads.
fn point_speed(w: &World, row: u32, reach: f64) -> f64 {
    let Some(v) = w.vel(row) else { return 0.0 };
    let l = v
        .lin
        .iter()
        .map(|x| f64::from(*x).powi(2))
        .sum::<f64>()
        .sqrt();
    let a = v
        .ang
        .iter()
        .map(|x| f64::from(*x).powi(2))
        .sum::<f64>()
        .sqrt();
    l + a * reach
}

/// Parses the options and runs the bench in `room`.
pub fn run(room: Room) {
    let n: u32 = arg("--bodies").and_then(|v| v.parse().ok()).unwrap_or(500);
    let gravity: f64 = arg("--gravity")
        .and_then(|v| v.parse().ok())
        .unwrap_or(9_810.0);
    let damping: f64 = arg("--damping").and_then(|v| v.parse().ok()).unwrap_or(0.5);
    let d = WorldSettings::default();
    let sleep_speed: f64 = arg("--sleep-speed")
        .and_then(|v| v.parse().ok())
        .unwrap_or(d.sleep_speed);
    let slab: f64 = arg("--slab").and_then(|v| v.parse().ok()).unwrap_or(d.slab);
    let iterations: u8 = arg("--iterations")
        .and_then(|v| v.parse().ok())
        .unwrap_or(d.solver_iterations);
    let settings = WorldSettings {
        physics: true,
        spatial: true,
        gravity: [0.0, 0.0, -gravity],
        damping,
        sleep_speed,
        slab,
        solver_iterations: iterations,
        ..d
    };
    let t = Tuning::default();
    let friction: f64 = arg("--friction")
        .and_then(|v| v.parse().ok())
        .unwrap_or(t.spatial_friction);
    let lone = !flag("--no-lone");
    let wake_speed: f64 = arg("--wake-speed")
        .and_then(|v| v.parse().ok())
        .unwrap_or(t.lone_wake_speed);
    let grid_tolerance: f64 = arg("--grid-tolerance")
        .and_then(|v| v.parse().ok())
        .unwrap_or(t.grid_tolerance);
    let ground = !flag("--no-ground");
    let mover_reach: f64 = arg("--mover-reach")
        .and_then(|v| v.parse().ok())
        .unwrap_or(t.mover_reach);
    let corrective: f64 = arg("--corrective")
        .and_then(|v| v.parse().ok())
        .unwrap_or(t.corrective_speed);
    let still_time: f64 = arg("--still-time")
        .and_then(|v| v.parse().ok())
        .unwrap_or(t.still_time);
    let under_load = flag("--sleep-under-load") || t.sleep_under_load;
    let contact_hz: f64 = arg("--contact-hz")
        .and_then(|v| v.parse().ok())
        .unwrap_or(t.contact_hz);
    let ccd = !flag("--no-ccd") && t.ccd;
    let static_hz: f64 = arg("--static-hz")
        .and_then(|v| v.parse().ok())
        .unwrap_or(t.static_hz);
    let settle_time: f64 = arg("--settle-time")
        .and_then(|v| v.parse().ok())
        .unwrap_or(t.settle_time);
    let tuning = Tuning {
        spatial_friction: friction,
        lone_sleep: lone,
        lone_wake_speed: wake_speed,
        grid_tolerance,
        spatial_ground: ground,
        mover_reach,
        corrective_speed: corrective,
        still_time,
        sleep_under_load: under_load,
        contact_hz,
        ccd,
        static_hz,
        settle_time,
        ..t
    };
    let name = room.name;
    let without = arg("--without").unwrap_or_default();
    let mut room = room;
    room.statics.retain(|(_, s)| {
        let kind = match **s {
            StaticShape::Box { .. } => "boxes",
            StaticShape::Mesh { .. } => "meshes",
            StaticShape::Heights { .. } => "grids",
        };
        !without.split(',').any(|w| w == kind)
    });
    let seed: u64 = arg("--seed")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0x5eed_0003);
    let sc = scene(n, settings, tuning, room, seed);
    let label = format!(
        "\"bodies\":{n},\"engine\":\"rapier3d-f64\",\"profile\":\"{}\",\"sleep_speed\":{sleep_speed},\"slab\":{slab},\"iterations\":{iterations},\"gravity\":{gravity},\"damping\":{damping},\"friction\":{friction},\"lone_sleep\":{lone},\"wake_speed\":{wake_speed}",
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    );
    let label = format!(
        "{label},\"room\":\"{name}\",\"without\":\"{without}\",\"grid_tolerance\":{grid_tolerance},\"ground\":{ground},\"mover_reach\":{mover_reach},\"corrective\":{corrective},\"seed\":{seed}"
    );
    let label = format!(
        "{label},\"still_time\":{still_time},\"sleep_under_load\":{under_load},\"contact_hz\":{contact_hz},\"ccd\":{ccd},\"static_hz\":{static_hz},\"settle_time\":{settle_time}"
    );
    if flag("--thread") {
        threaded(sc, &label);
    } else {
        world_only(sc, &label);
    }
}

/// One interval of `--every` seconds: its end, awake bodies at its last step, asleep, mean and
/// largest step (ms), contacts, lone sleep's movers per step, woken and slept in it.
type Interval = (f64, u32, u32, f64, f64, usize, f64, u64, u64);

/// The world stepped as fast as it goes until it rests or `--max` seconds of simulated time.
fn world_only(sc: Scene, label: &str) {
    let max_s: f64 = arg("--max").and_then(|v| v.parse().ok()).unwrap_or(30.0);
    let every: f64 = arg("--every").and_then(|v| v.parse().ok()).unwrap_or(0.5);
    let diag = flag("--diag");
    let json = flag("--json");
    let n = sc.bodies.len() as u32;
    let sleep_test = 2.0 * sc.settings.sleep_speed;
    let mut w = World::new(1, sc.settings);
    w.set_tuning(sc.tuning);
    let mut out = Outbox::default();
    let triangles: usize = sc
        .statics
        .iter()
        .map(|(_, s)| {
            if let StaticShape::Mesh { triangles, .. } = &**s {
                triangles.len()
            } else {
                0
            }
        })
        .sum();
    let bottom = sc
        .statics
        .iter()
        .map(|(_, s)| s.bounds().0[2] - 200.0)
        .reduce(f64::min)
        .unwrap_or(f64::NEG_INFINITY);
    for (id, shape) in sc.statics {
        w.apply(
            WorldCmd::SetStatic {
                id,
                shape: Some(shape),
            },
            &mut out,
        );
    }
    let group: usize = arg("--arrive")
        .and_then(|v| v.parse().ok())
        .filter(|&g: &usize| g > 0)
        .unwrap_or(usize::MAX);
    let group_ticks: u64 = arg("--every-ticks")
        .and_then(|v| v.parse().ok())
        .unwrap_or(1)
        .max(1);
    let mut arriving = sc.bodies.into_iter().peekable();
    arrive(&mut w, &mut out, &mut arriving, group);
    let (statics, run_by_engine) = w.static_counts();

    let mut step_ns: Vec<u64> = Vec::new();
    let mut snap_ns: Vec<u64> = Vec::new();
    let mut merge_ns: Vec<u64> = Vec::new();
    let (mut poses, mut unread, mut scratch) = (Vec::new(), Vec::new(), Vec::new());
    let gone: std::collections::HashSet<u32> = std::collections::HashSet::new();
    let (mut half_asleep, mut most_asleep, mut rest_s) = (f64::NAN, f64::NAN, f64::NAN);
    let (mut awake_sum, mut contacts_max) = (0u64, 0usize);
    let mut series: Vec<Interval> = Vec::new();
    let (mut movers_acc, mut woken_at, mut slept_at) = (0u64, 0u64, 0u64);
    let (mut wake_ns, mut sleep_ns) = (0u64, 0u64);
    let per = ((every * 120.0).round() as u64).max(1);
    let (mut acc_ns, mut acc_max, mut acc_n) = (0u64, 0u64, 0u64);
    let mut before: Vec<[f64; 3]> = Vec::new();
    let mut fallen: Vec<Option<f64>> = vec![None; n as usize];
    let landing: f64 = arg("--landing").and_then(|v| v.parse().ok()).unwrap_or(2.0);
    let mut after_ns: Vec<u64> = Vec::new();
    let (mut phase_sum, mut phase_after, mut phase_n, mut phase_after_n) =
        (Phases::default(), Phases::default(), 0u32, 0u32);
    let mut slow: Vec<(f64, u64, Phases, Option<Census>)> = Vec::new();
    let mut trail: Vec<[(f32, f32); 60]> = if diag {
        vec![[(0.0, 0.0); 60]; n as usize]
    } else {
        Vec::new()
    };
    let t_all = Instant::now();
    for k in 0..(max_s * 120.0) as u64 {
        if k > 0 && k % group_ticks == 0 {
            arrive(&mut w, &mut out, &mut arriving, group);
        }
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
        let ns = (t1 - t0).as_nanos() as u64;
        step_ns.push(ns);
        snap_ns.push((t2 - t1).as_nanos() as u64);
        (acc_ns, acc_max, acc_n) = (acc_ns + ns, acc_max.max(ns), acc_n + 1);
        let s_now = (k + 1) as f64 / 120.0;
        if s_now > landing {
            after_ns.push(ns);
        }
        if let Some(ph) = w.phases() {
            add_phases(&mut phase_sum, &ph);
            phase_n += 1;
            if s_now > landing {
                add_phases(&mut phase_after, &ph);
                phase_after_n += 1;
            }
            if ns > 8_333_333 {
                slow.push((s_now, ns, ph, w.census()));
            }
        }
        let lone = w.lone_seen().unwrap_or_default();
        movers_acc += u64::from(lone.movers);
        (wake_ns, sleep_ns) = (wake_ns + lone.wake_ns, sleep_ns + lone.sleep_ns);
        let awake = w.stats().awake;
        awake_sum += u64::from(awake);
        let s = (k + 1) as f64 / 120.0;
        let rest = w.at_rest() && arriving.peek().is_none();
        if k % 60 == 59 {
            contacts_max = contacts_max.max(w.contact_count());
        }
        if k % 12 == 11 || rest {
            let asleep = (0..n).filter(|&r| w.is_sleeping(r) == Some(true)).count() as u32;
            if half_asleep.is_nan() && asleep * 2 >= n {
                half_asleep = s;
            }
            if most_asleep.is_nan() && asleep * 20 >= n * 19 {
                most_asleep = s;
            }
        }
        if (k + 1) % per == 0 || rest {
            let asleep = (0..n).filter(|&r| w.is_sleeping(r) == Some(true)).count() as u32;
            series.push((
                s,
                awake,
                asleep,
                acc_ns as f64 / acc_n.max(1) as f64 / 1e6,
                acc_max as f64 / 1e6,
                w.contact_count(),
                movers_acc as f64 / acc_n.max(1) as f64,
                lone.woken - woken_at,
                lone.slept - slept_at,
            ));
            (acc_ns, acc_max, acc_n) = (0, 0, 0);
            (movers_acc, woken_at, slept_at) = (0, lone.woken, lone.slept);
        }
        for r in 0..n {
            let i = r as usize;
            if fallen[i].is_some() {
                continue;
            }
            let Some(p) = w.pose(r) else { continue };
            if diag {
                trail[i][(k % 60) as usize] = (p.pos[2] as f32, w.vel(r).map_or(0.0, |v| v.lin[2]));
            }
            if p.pos[2] < bottom {
                fallen[i] = Some(s);
                if diag {
                    let seq: Vec<String> = (0..10)
                        .map(|j| trail[i][((k + 1 + j * 6) % 60) as usize])
                        .map(|(z, vz)| format!("{z:.0}/{vz:.0}"))
                        .collect();
                    eprintln!(
                        "    card {r} left the world at {s:.2} s over ({:.0}, {:.0}), the {}: z/vz over its last 0.5 s: {}",
                        p.pos[0],
                        p.pos[1],
                        (sc.region)(p.pos),
                        seq.join(" ")
                    );
                }
            }
        }
        if diag && k % 120 == 107 {
            before = (0..n)
                .map(|r| w.pose(r).map_or([0.0; 3], |p| p.pos))
                .collect();
        }
        if k % 120 == 119 {
            let l = series.last().copied();
            eprintln!(
                "t={s:>5.1}s awake={awake:>5} step {:.3} ms contacts {}; lone sleep: {} asleep, movers {:.0}/step, woken {}, slept {} (last interval), wake {:.3} ms, sleep {:.3} ms per step",
                step_ns.last().copied().unwrap_or(0) as f64 / 1e6,
                w.contact_count(),
                lone.asleep,
                l.map_or(0.0, |e| e.6),
                l.map_or(0, |e| e.7),
                l.map_or(0, |e| e.8),
                wake_ns as f64 / 120.0 / 1e6,
                sleep_ns as f64 / 120.0 / 1e6,
            );
            (wake_ns, sleep_ns) = (0, 0);
            if diag {
                if let Some(c) = w.census() {
                    let f = |w: lince_dynamics::engine::ContactWork| {
                        format!(
                            "{} pairs, {} tests, {} touching, {} points",
                            w.pairs, w.tests, w.touching, w.points
                        )
                    };
                    eprintln!(
                        "    narrow phase: cards {}; boxes {}; meshes {}; grids {}",
                        f(c.cards),
                        f(c.boxes),
                        f(c.meshes),
                        f(c.grids)
                    );
                }
                let l = series.last().copied();
                eprintln!(
                    "    steps in the last interval: mean {:.3} ms, max {:.3} ms; left the world so far: {}",
                    l.map_or(0.0, |e| e.3),
                    l.map_or(0.0, |e| e.4),
                    fallen.iter().flatten().count()
                );
                diagnose(&w, n, &sc.reach, sleep_test, sc.region);
                going(&w, n, &before, sc.region);
            }
        }
        if rest {
            rest_s = s;
            break;
        }
    }
    let elapsed = t_all.elapsed().as_secs_f64();
    after_ns.sort_unstable();
    let phases_json = if phase_n > 0 {
        let mut worst: Vec<&(f64, u64, Phases, Option<Census>)> =
            slow.iter().filter(|e| e.0 > landing).collect();
        worst.sort_by_key(|e| std::cmp::Reverse(e.1));
        let worst: Vec<String> = worst
            .iter()
            .take(5)
            .map(|e| {
                format!(
                    "{{\"t\":{:.3},\"ms\":{:.3},\"phases\":{},\"census\":{}}}",
                    e.0,
                    e.1 as f64 / 1e6,
                    phases_json(&e.2, 1),
                    e.3.map_or("null".into(), |c| census_json(&c))
                )
            })
            .collect();
        let landing_slow: Vec<&(f64, u64, Phases, Option<Census>)> =
            slow.iter().filter(|e| e.0 <= landing).collect();
        let mut land = Phases::default();
        for e in &landing_slow {
            add_phases(&mut land, &e.2);
        }
        format!(
            ",\"phases_mean\":{},\"phases_after_mean\":{},\"slow_steps\":{},\"landing_slow_mean\":{},\"worst_after\":[{}]",
            phases_json(&phase_sum, phase_n),
            phases_json(&phase_after, phase_after_n),
            slow.len(),
            phases_json(&land, landing_slow.len() as u32),
            worst.join(",")
        )
    } else {
        String::new()
    };
    let drag = arg("--drag")
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|_| !rest_s.is_nan())
        .map(|d| drag_through(&mut w, n, d));
    let steps = step_ns.len();
    let mut sorted = step_ns.clone();
    sorted.sort_unstable();
    let mean = sorted.iter().sum::<u64>() as f64 / steps.max(1) as f64;
    let snap = snap_ns.iter().sum::<u64>() as f64 / snap_ns.len().max(1) as f64;
    let merge = merge_ns.iter().sum::<u64>() as f64 / merge_ns.len().max(1) as f64;
    let loadavg = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let series_json: Vec<String> = series
        .iter()
        .map(|e| {
            format!(
                "[{:.2},{},{},{:.3},{:.3},{},{:.1},{},{}]",
                e.0, e.1, e.2, e.3, e.4, e.5, e.6, e.7, e.8
            )
        })
        .collect();
    let summary = format!(
        "{{{label},\"mode\":\"world\",\"statics\":{statics},\"statics_in_engine\":{run_by_engine},\"mesh_triangles\":{triangles},\"steps\":{steps},\"mean_ms\":{:.4},\"p50_ms\":{:.4},\"p95_ms\":{:.4},\"p99_ms\":{:.4},\"max_ms\":{:.4},\"snapshot_mean_ms\":{:.4},\"merge_mean_ms\":{:.4},\"awake_mean\":{:.1},\"contacts_max\":{contacts_max},\"half_asleep_s\":{half_asleep:.3},\"asleep_95_s\":{most_asleep:.3},\"rest_s\":{rest_s:.3},\"fallen\":{},\"lifted\":{},\"cpu_share_settling\":{:.4},\"cpu_s_to_rest\":{:.3},\"landing_s\":{landing},\"after_steps\":{},\"p50_after_ms\":{:.4},\"p99_after_ms\":{:.4},\"max_after_ms\":{:.4},\"elapsed_s\":{elapsed:.2},\"loadavg_end\":\"{}\",\"series\":[{}]{}}}",
        mean / 1e6,
        quantile(&sorted, 0.5) / 1e6,
        quantile(&sorted, 0.95) / 1e6,
        quantile(&sorted, 0.99) / 1e6,
        sorted.last().copied().unwrap_or(0) as f64 / 1e6,
        snap / 1e6,
        merge / 1e6,
        awake_sum as f64 / steps.max(1) as f64,
        fallen.iter().flatten().count(),
        w.lifted(),
        mean / 1e9 * 120.0,
        sorted.iter().sum::<u64>() as f64 / 1e9,
        after_ns.len(),
        quantile(&after_ns, 0.5) / 1e6,
        quantile(&after_ns, 0.99) / 1e6,
        after_ns.last().copied().unwrap_or(0) as f64 / 1e6,
        loadavg.trim(),
        series_json.join(","),
        drag.as_ref()
            .map_or(String::new(), |d| format!(",\"drag\":{}", d.json()))
            + &phases_json,
    );
    eprintln!(
        "{n} bodies, {statics} static colliders ({triangles} mesh triangles): {steps} steps, step mean {:.3} ms p50 {:.3} p95 {:.3} p99 {:.3} max {:.3}; snapshot {:.4} ms, merge {:.4} ms; awake mean {:.0}; half asleep at {half_asleep:.2} s, 95 % at {most_asleep:.2} s, at rest at {rest_s:.2} s; {} left the world ({} put back by the net); {:.1} % of a core while settling, {:.2} s of steps to rest",
        mean / 1e6,
        quantile(&sorted, 0.5) / 1e6,
        quantile(&sorted, 0.95) / 1e6,
        quantile(&sorted, 0.99) / 1e6,
        sorted.last().copied().unwrap_or(0) as f64 / 1e6,
        snap / 1e6,
        merge / 1e6,
        awake_sum as f64 / steps.max(1) as f64,
        fallen.iter().flatten().count(),
        w.lifted(),
        mean / 1e9 * 120.0 * 100.0,
        sorted.iter().sum::<u64>() as f64 / 1e9,
    );
    eprintln!(
        "after the landing ({landing} s): {} steps, p50 {:.3} ms p99 {:.3} max {:.3}",
        after_ns.len(),
        quantile(&after_ns, 0.5) / 1e6,
        quantile(&after_ns, 0.99) / 1e6,
        after_ns.last().copied().unwrap_or(0) as f64 / 1e6
    );
    if let Some(d) = &drag {
        eprintln!(
            "drag through the rested pile: {} steps while held, mean {:.3} ms p99 {:.3}, awake mean {:.0}; rest {:.2} s after the drop ({} steps, mean {:.3} ms); {} cards woke",
            d.held_steps,
            d.held_mean_ms,
            d.held_p99_ms,
            d.held_awake_mean,
            d.rest_after_s,
            d.after_steps,
            d.after_mean_ms,
            d.woke
        );
    }
    if json {
        println!("{summary}");
    }
}

/// The next `group` cards of a staggered drop (`--arrive`).
fn arrive(
    w: &mut World,
    out: &mut Outbox,
    cards: &mut std::iter::Peekable<std::vec::IntoIter<(u32, BodySpec)>>,
    group: usize,
) {
    for (row, spec) in cards.by_ref().take(group) {
        w.apply(WorldCmd::AddBody { row, spec }, out);
    }
}

/// What a drag through the rested pile cost.
struct Drag {
    held_steps: usize,
    held_mean_ms: f64,
    held_p99_ms: f64,
    held_awake_mean: f64,
    rest_after_s: f64,
    after_steps: usize,
    after_mean_ms: f64,
    woke: usize,
}

impl Drag {
    fn json(&self) -> String {
        format!(
            "{{\"held_steps\":{},\"held_mean_ms\":{:.4},\"held_p99_ms\":{:.4},\"held_awake_mean\":{:.1},\"rest_after_s\":{:.3},\"after_steps\":{},\"after_mean_ms\":{:.4},\"woke\":{}}}",
            self.held_steps,
            self.held_mean_ms,
            self.held_p99_ms,
            self.held_awake_mean,
            self.rest_after_s,
            self.after_steps,
            self.after_mean_ms,
            self.woke
        )
    }
}

/// `--drag S`: the card nearest the room's centre held and dragged 1,000 units along x at its
/// height over `s` seconds, then dropped; the world stepped until it rests again (at most 30 s).
fn drag_through(w: &mut World, n: u32, s: f64) -> Drag {
    let mut out = Outbox::default();
    let row = (0..n).min_by(|&a, &b| {
        let (pa, pb) = (w.pose(a).expect("card").pos, w.pose(b).expect("card").pos);
        (pa[0] * pa[0] + pa[1] * pa[1]).total_cmp(&(pb[0] * pb[0] + pb[1] * pb[1]))
    });
    let row = row.expect("cards");
    let from = w.pose(row).expect("card");
    let steps = (s * 120.0).round().max(1.0) as u32;
    let mut woke = std::collections::HashSet::new();
    let mut held_ns = Vec::new();
    let mut awake_sum = 0u64;
    for k in 1..=steps {
        let mut to = from;
        to.pos[0] += 1_000.0 * f64::from(k) / f64::from(steps);
        w.apply(WorldCmd::Hold { row, target: to }, &mut out);
        let t = Instant::now();
        w.step(&mut out);
        held_ns.push(t.elapsed().as_nanos() as u64);
        awake_sum += u64::from(w.stats().awake);
        woke.extend(w.awake_rows());
        out.clear();
    }
    w.apply(
        WorldCmd::Release {
            row,
            vel: Some([0.0; 3]),
            cancel: false,
        },
        &mut out,
    );
    let mut after_ns = Vec::new();
    while !w.at_rest() && after_ns.len() < 30 * 120 {
        let t = Instant::now();
        w.step(&mut out);
        after_ns.push(t.elapsed().as_nanos() as u64);
        woke.extend(w.awake_rows());
        out.clear();
    }
    let mut sorted = held_ns.clone();
    sorted.sort_unstable();
    let mean = |v: &[u64]| v.iter().sum::<u64>() as f64 / v.len().max(1) as f64 / 1e6;
    Drag {
        held_steps: held_ns.len(),
        held_mean_ms: mean(&held_ns),
        held_p99_ms: quantile(&sorted, 0.99) / 1e6,
        held_awake_mean: awake_sum as f64 / held_ns.len().max(1) as f64,
        rest_after_s: if w.at_rest() {
            after_ns.len() as f64 / 120.0
        } else {
            f64::NAN
        },
        after_steps: after_ns.len(),
        after_mean_ms: mean(&after_ns),
        woke: woke.len(),
    }
}

/// `--diag`: the cards that move faster than the sleep test allows, by part of the room, and
/// the fastest five.
fn diagnose(
    w: &World,
    n: u32,
    reach: &[f64],
    sleep_test: f64,
    region: fn([f64; 3]) -> &'static str,
) {
    let mut by: std::collections::BTreeMap<&'static str, (u32, u32)> =
        std::collections::BTreeMap::new();
    let mut fast: Vec<(f64, u32)> = Vec::new();
    for r in 0..n {
        let Some(p) = w.pose(r) else { continue };
        let e = by.entry(region(p.pos)).or_default();
        e.0 += 1;
        if w.is_sleeping(r) == Some(true) {
            continue;
        }
        let v = point_speed(w, r, reach[r as usize]);
        if v >= sleep_test {
            e.1 += 1;
            fast.push((v, r));
        }
    }
    fast.sort_by(|a, b| b.0.total_cmp(&a.0));
    let parts: Vec<String> = by
        .iter()
        .map(|(k, (all, moving))| format!("{k} {moving}/{all}"))
        .collect();
    eprintln!(
        "    moving faster than {sleep_test} units/s: {} — by part (moving/all): {}",
        fast.len(),
        parts.join(", ")
    );
    for (v, r) in fast.iter().take(5) {
        let p = w.pose(*r).expect("card").pos;
        let vel = w.vel(*r).expect("card");
        let lin = vel
            .lin
            .iter()
            .map(|x| f64::from(*x).powi(2))
            .sum::<f64>()
            .sqrt();
        let ang = vel
            .ang
            .iter()
            .map(|x| f64::from(*x).powi(2))
            .sum::<f64>()
            .sqrt();
        eprintln!(
            "      card {r}: {v:.1} units/s (linear {lin:.1}, angular {ang:.3} rad/s) at ({:.0}, {:.0}, {:.0}) on the {}",
            p[0],
            p[1],
            p[2],
            region(p)
        );
    }
}

/// `--diag`: the cards whose centre went more than 2 units in the last tenth of a second (lone
/// sleep's movers go at least that far), by part of the room, and the farthest five.
fn going(w: &World, n: u32, before: &[[f64; 3]], region: fn([f64; 3]) -> &'static str) {
    let mut by: std::collections::BTreeMap<&'static str, u32> = std::collections::BTreeMap::new();
    let mut far: Vec<(f64, u32)> = Vec::new();
    for r in 0..n {
        let (Some(p), Some(b)) = (w.pose(r), before.get(r as usize)) else {
            continue;
        };
        let d = ((p.pos[0] - b[0]).powi(2) + (p.pos[1] - b[1]).powi(2) + (p.pos[2] - b[2]).powi(2))
            .sqrt();
        if d > 2.0 {
            *by.entry(region(p.pos)).or_default() += 1;
            far.push((d, r));
        }
    }
    far.sort_by(|a, b| b.0.total_cmp(&a.0));
    let parts: Vec<String> = by.iter().map(|(k, m)| format!("{k} {m}")).collect();
    eprintln!(
        "    gone more than 2 units in 0.1 s: {} — {}",
        far.len(),
        parts.join(", ")
    );
    for (d, r) in far.iter().take(5) {
        let p = w.pose(*r).expect("card").pos;
        eprintln!(
            "      card {r}: {d:.1} units at ({:.0}, {:.0}, {:.0}) on the {}{}",
            p[0],
            p[1],
            p[2],
            region(p),
            if w.is_sleeping(*r) == Some(true) {
                ", asleep"
            } else {
                ""
            }
        );
    }
}

/// This process's thread named `name`: its time on a CPU, nanoseconds (the kernel's schedstat).
fn thread_cpu_ns(name: &str) -> Option<u64> {
    for e in std::fs::read_dir("/proc/self/task").ok()?.flatten() {
        let comm = std::fs::read_to_string(e.path().join("comm")).unwrap_or_default();
        if comm.trim() != name {
            continue;
        }
        let stat = std::fs::read_to_string(e.path().join("schedstat")).ok()?;
        return stat.split_whitespace().next()?.parse().ok();
    }
    None
}

/// `--thread`: the real thread in real time; when the settled snapshot arrives, and what the
/// thread spends after it.
fn threaded(sc: Scene, label: &str) {
    let max_s: f64 = arg("--max").and_then(|v| v.parse().ok()).unwrap_or(60.0);
    let after_s: f64 = arg("--after").and_then(|v| v.parse().ok()).unwrap_or(3.0);
    let json = flag("--json");
    let n = sc.bodies.len();
    let (links, mut ends) = local_links();
    let join = spawn(
        Config {
            tuning: Some(sc.tuning),
            ..Config::default()
        },
        links,
    );
    let world = 1;
    let t0 = Instant::now();
    ends.cmd.send(DynCmd::World {
        world,
        settings: sc.settings,
    });
    for (id, shape) in sc.statics {
        ends.cmd.send(DynCmd::SetStatic {
            world,
            id,
            shape: Some(shape),
        });
    }
    for (row, body) in sc.bodies {
        ends.cmd.send(DynCmd::AddBody { world, row, body });
    }
    ends.cmd.flush();
    let frame = Duration::from_nanos(16_666_667);
    let mut next_frame = Instant::now();
    let (mut rest_s, mut cpu_at_rest) = (f64::NAN, 0u64);
    let (mut frames, mut moving_frames) = (0u64, 0u64);
    let (mut stale_frames, mut last_stale_s) = (0u64, 0.0f64);
    loop {
        let now = t0.elapsed().as_secs_f64();
        ends.cmd.flush();
        while ends.stage.recv().is_some() {}
        while ends.content.recv().is_some() {}
        frames += 1;
        let fresh = ends.snapshots.take();
        if fresh.as_ref().is_none_or(|s| s.poses.is_empty()) && rest_s.is_nan() && now > 0.05 {
            stale_frames += 1;
            last_stale_s = now;
        }
        if let Some(s) = fresh {
            if !s.poses.is_empty() {
                moving_frames += 1;
            }
            let settled = s.settled;
            ends.snapshots.give_back(s);
            if settled && rest_s.is_nan() && ends.cmd.spilled() == 0 {
                rest_s = now;
                cpu_at_rest = thread_cpu_ns("dynamics").unwrap_or(0);
            }
        }
        if (!rest_s.is_nan() && now >= rest_s + after_s) || now > max_s {
            break;
        }
        next_frame += frame;
        std::thread::sleep(next_frame.saturating_duration_since(Instant::now()));
    }
    let cpu_end = thread_cpu_ns("dynamics").unwrap_or(0);
    let watched = (t0.elapsed().as_secs_f64() - rest_s).max(1e-9);
    ends.cmd.send(DynCmd::Stop);
    ends.cmd.flush();
    let report = join.join().expect("the dynamics thread");
    let to_rest = cpu_at_rest as f64 / 1e9;
    let at_rest_ms_per_s = if rest_s.is_nan() {
        f64::NAN
    } else {
        (cpu_end - cpu_at_rest) as f64 / 1e6 / watched
    };
    let mean_step = report.step_ns_total as f64 / report.steps.max(1) as f64 / 1e6;
    eprintln!(
        "{n} bodies, real thread: settled snapshot at {rest_s:.2} s; thread CPU {to_rest:.2} s until then, {at_rest_ms_per_s:.3} ms per second over the {watched:.1} s after; {} steps (mean {mean_step:.3} ms, max {:.2} ms), {} late ticks, {} snapshots; frames with motion {moving_frames} of {frames}; {stale_frames} frames before rest without new poses, the last at {last_stale_s:.2} s",
        report.steps,
        report.step_ns_max as f64 / 1e6,
        report.late_ticks,
        report.snapshots,
    );
    if json {
        println!(
            "{{{label},\"mode\":\"thread\",\"rest_s\":{rest_s:.3},\"thread_cpu_to_rest_s\":{to_rest:.3},\"at_rest_cpu_ms_per_s\":{at_rest_ms_per_s:.4},\"after_s\":{watched:.2},\"steps\":{},\"step_mean_ms\":{mean_step:.4},\"step_max_ms\":{:.3},\"late_ticks\":{},\"snapshots\":{},\"frames\":{frames},\"frames_with_motion\":{moving_frames},\"stale_frames\":{stale_frames},\"last_stale_s\":{last_stale_s:.3}}}",
            report.steps,
            report.step_ns_max as f64 / 1e6,
            report.late_ticks,
            report.snapshots,
        );
    }
}

/// The thread's merge of a skipped snapshot into the next (`lince_wire::merge_unread`).
fn lince_wire_merge(
    poses: &mut Vec<(u32, Pose, lince_dynamics::Vel)>,
    unread: &[(u32, Pose, lince_dynamics::Vel)],
    gone: &std::collections::HashSet<u32>,
    scratch: &mut Vec<(u32, Pose, lince_dynamics::Vel)>,
) {
    lince_wire::merge_unread(poses, unread, |row| !gone.contains(&row), scratch);
}

fn add_phases(sum: &mut Phases, p: &Phases) {
    sum.step += p.step;
    sum.user_changes += p.user_changes;
    sum.broad += p.broad;
    sum.narrow += p.narrow;
    sum.islands += p.islands;
    sum.constraints += p.constraints;
    sum.solver += p.solver;
    sum.update += p.update;
    sum.ccd += p.ccd;
    sum.manifolds += p.manifolds;
    sum.points += p.points;
}

/// Phases summed over `n` steps, as their mean, ms (the solver's manifolds and points: per step).
fn phases_json(p: &Phases, n: u32) -> String {
    let d = f64::from(n.max(1));
    format!(
        "{{\"n\":{n},\"step\":{:.4},\"user_changes\":{:.4},\"broad\":{:.4},\"narrow\":{:.4},\"islands\":{:.4},\"constraints\":{:.4},\"solver\":{:.4},\"update\":{:.4},\"ccd\":{:.4},\"manifolds\":{:.0},\"points\":{:.0}}}",
        p.step / d,
        p.user_changes / d,
        p.broad / d,
        p.narrow / d,
        p.islands / d,
        p.constraints / d,
        p.solver / d,
        p.update / d,
        p.ccd / d,
        p.manifolds as f64 / d,
        p.points as f64 / d
    )
}

fn census_json(c: &Census) -> String {
    let w = |w: &lince_dynamics::engine::ContactWork| {
        format!("[{},{},{},{}]", w.pairs, w.tests, w.touching, w.points)
    };
    format!(
        "{{\"cards\":{},\"boxes\":{},\"meshes\":{},\"grids\":{}}}",
        w(&c.cards),
        w(&c.boxes),
        w(&c.meshes),
        w(&c.grids)
    )
}
