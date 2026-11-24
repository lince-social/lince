//! Rigid-body step cost for a dense cluster of card-shaped boxes (U12).
//!
//! Scene: N boxes of 280 x 112 x 16 units, no gravity, every body pulled toward the origin (so the cluster is
//! pressed together and contacts are dense), linear and angular damping. dt = 1/120 s, single-threaded step,
//! default solver settings with `length_unit = 100`. After the cluster has formed, three consecutive windows of
//! 400 steps each are timed with sleeping disabled, so every body is awake and the cost per awake body is the
//! step time divided by N. The figure of a scenario is the median of the three window means; the spread between
//! the windows shows how much the surrounding load disturbed it.
//!
//! Lock modes: `free` (full 3D), `planar` (translation in the plane, rotation about its normal only) and
//! `planar_no_rotation` (the design's default for cards in a flat workspace).
//!
//! The compile-time configuration decides which engines are in this binary (see Cargo.toml and
//! scripts/build.sh); the result records it. Output: one JSON document on stdout, progress on stderr.

use serde_json::{Value, json};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lock {
    Free,
    Planar,
    PlanarNoRotation,
}

impl Lock {
    fn label(self) -> &'static str {
        match self {
            Lock::Free => "free",
            Lock::Planar => "planar",
            Lock::PlanarNoRotation => "planar_no_rotation",
        }
    }
}

pub struct Scenario {
    pub bodies: usize,
    pub lock: Lock,
    pub max_formation_steps: usize,
    pub measured_steps: usize,
    pub drag: bool,
    /// False: no central pull. The bodies stay on their loose starting grid, awake and without contacts
    /// (the floor of the step cost: integration and broad phase only).
    pub pull: bool,
}

pub struct Outcome {
    pub formation_steps: usize,
    pub step_ns: Vec<f64>,
    pub force_ns: Vec<f64>,
    pub awake: Vec<usize>,
    pub contact_pairs_active: usize,
    pub contact_points: usize,
    pub cluster_radius: f64,
    pub mean_speed_at_start_of_window: f64,
    pub mean_speed_at_end: f64,
}

pub struct Lcg(pub u64);
impl Lcg {
    pub fn f(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64) / ((1u64 << 53) as f64)
    }
}

pub const HALF: [f64; 3] = [140.0, 56.0, 8.0];
pub const PULL: f64 = 6.0; // acceleration toward the centre per unit of distance, 1/s^2
pub const DT: f64 = 1.0 / 120.0;

macro_rules! physics_backend {
    (
        mod $name:ident; crate $rp:ident; real $real:ty;
        vec |$x:ident, $y:ident, $z:ident| $vec:expr;
        step |$pipeline:ident, $gravity:ident, $params:ident, $islands:ident, $broad:ident, $narrow:ident, $bodies:ident, $colliders:ident, $ij:ident, $mj:ident, $ccd:ident, $extra:ident| $step:expr;
        extra $extra_init:expr;
        active |$pair:ident| $active:expr;
        points |$pair2:ident| $points:expr;
    ) => {
        pub mod $name {
            use super::{DT, HALF, Lcg, Lock, Outcome, PULL, Scenario};
            use std::time::Instant;
            use $rp::prelude::*;
            type R = $real;

            pub fn run(sc: &Scenario) -> Outcome {
                let v3 = |$x: R, $y: R, $z: R| $vec;
                let mut $pipeline = PhysicsPipeline::new();
                let $gravity = v3(0.0, 0.0, 0.0);
                let mut $params = IntegrationParameters::default();
                $params.dt = DT as R;
                $params.length_unit = 100.0;
                let mut $islands = IslandManager::new();
                let mut $broad = BroadPhaseBvh::new();
                let mut $narrow = NarrowPhase::new();
                let mut $bodies = RigidBodySet::new();
                let mut $colliders = ColliderSet::new();
                let mut $ij = ImpulseJointSet::new();
                let mut $mj = MultibodyJointSet::new();
                let mut $ccd = CCDSolver::new();
                #[allow(unused_mut, unused_variables, clippy::let_unit_value)]
                let mut $extra = $extra_init;

                let axes = match sc.lock {
                    Lock::Free => LockedAxes::empty(),
                    Lock::Planar => LockedAxes::TRANSLATION_LOCKED_Z | LockedAxes::ROTATION_LOCKED_X | LockedAxes::ROTATION_LOCKED_Y,
                    Lock::PlanarNoRotation => LockedAxes::TRANSLATION_LOCKED_Z | LockedAxes::ROTATION_LOCKED,
                };
                // Start on a loose grid (2D in the plane, or 3D) with jitter, so the pull has to pack it.
                let mut rng = Lcg(0x1234_5678_9ABC_DEF0 ^ sc.bodies as u64);
                let n = sc.bodies;
                let planar = sc.lock != Lock::Free;
                let side = if planar { (n as f64).sqrt().ceil() as usize } else { (n as f64).cbrt().ceil() as usize };
                let pitch = [HALF[0] * 2.0 * 1.5, HALF[1] * 2.0 * 1.5, if planar { 0.0 } else { HALF[1] * 2.0 * 1.5 }];
                let mut handles = Vec::with_capacity(n);
                for i in 0..n {
                    let (ix, iy, iz) = (i % side, (i / side) % side, i / (side * side));
                    let centre = (side as f64 - 1.0) * 0.5;
                    let p = [
                        (ix as f64 - centre) * pitch[0] + (rng.f() - 0.5) * 40.0,
                        (iy as f64 - centre) * pitch[1] + (rng.f() - 0.5) * 40.0,
                        if planar { 0.0 } else { (iz as f64 - centre) * pitch[2] + (rng.f() - 0.5) * 40.0 },
                    ];
                    let body = RigidBodyBuilder::dynamic()
                        .translation(v3(p[0] as R, p[1] as R, p[2] as R))
                        .linear_damping(2.5)
                        .angular_damping(2.5)
                        .can_sleep(false)
                        .locked_axes(axes)
                        .build();
                    let h = $bodies.insert(body);
                    let collider = ColliderBuilder::cuboid(HALF[0] as R, HALF[1] as R, HALF[2] as R).density(1.0).friction(0.4).build();
                    $colliders.insert_with_parent(collider, h, &mut $bodies);
                    handles.push(h);
                }
                // The dragged body of the "drag" variant: kinematic, pushed through the cluster in the window.
                let dragged = if sc.drag {
                    let body = RigidBodyBuilder::kinematic_position_based().translation(v3(-6000.0, 30.0, 0.0)).build();
                    let h = $bodies.insert(body);
                    let collider = ColliderBuilder::cuboid(HALF[0] as R, HALF[1] as R, HALF[2] as R).build();
                    $colliders.insert_with_parent(collider, h, &mut $bodies);
                    Some(h)
                } else {
                    None
                };

                let pull = sc.pull;
                let forces = |bodies: &mut RigidBodySet| {
                    if !pull {
                        return;
                    }
                    for h in &handles {
                        let b = &mut bodies[*h];
                        if b.is_sleeping() {
                            continue;
                        }
                        let (px, py, pz, m) = {
                            let p = b.translation();
                            (p.x, p.y, p.z, b.mass())
                        };
                        let k = -(PULL as R) * m;
                        b.reset_forces(false);
                        b.add_force(v3(px * k, py * k, pz * k), false);
                    }
                };
                let speed = |bodies: &RigidBodySet| -> f64 {
                    let mut s = 0.0;
                    for h in &handles {
                        let v = bodies[*h].linvel();
                        s += ((v.x * v.x + v.y * v.y + v.z * v.z) as f64).sqrt();
                    }
                    s / handles.len() as f64
                };

                // Formation: until the mean speed has stayed under 2 units/s for one second, or the step limit.
                let mut formation_steps = 0;
                let mut calm = 0;
                while pull && formation_steps < sc.max_formation_steps {
                    forces(&mut $bodies);
                    $step;
                    formation_steps += 1;
                    if formation_steps % 20 == 0 {
                        if speed(&$bodies) < 2.0 {
                            calm += 20;
                        } else {
                            calm = 0;
                        }
                        if calm >= 120 {
                            break;
                        }
                    }
                }
                let mean_speed_at_start_of_window = speed(&$bodies);

                if sc.drag {
                    // The drag variant lets the settled cluster sleep first, then wakes what the dragged body touches.
                    for h in &handles {
                        let b = &mut $bodies[*h];
                        b.activation_mut().normalized_linear_threshold = 0.4;
                        b.activation_mut().angular_threshold = 0.5;
                        b.activation_mut().time_until_sleep = 0.5;
                    }
                    for _ in 0..240 {
                        forces(&mut $bodies);
                        $step;
                    }
                }

                // Measured window.
                let mut step_ns = Vec::with_capacity(sc.measured_steps);
                let mut force_ns = Vec::with_capacity(sc.measured_steps);
                let mut awake = Vec::with_capacity(sc.measured_steps);
                for s in 0..sc.measured_steps {
                    if let Some(h) = dragged {
                        // 1,200 units per second through the centre of the cluster.
                        let x = -6000.0 + s as f64 * DT * 1200.0 * 2.0;
                        $bodies[h].set_next_kinematic_translation(v3(x as R, 30.0, 0.0));
                    }
                    let t0 = Instant::now();
                    forces(&mut $bodies);
                    let t1 = Instant::now();
                    $step;
                    let t2 = Instant::now();
                    force_ns.push((t1 - t0).as_nanos() as f64);
                    step_ns.push((t2 - t1).as_nanos() as f64);
                    awake.push(handles.iter().filter(|h| !$bodies[**h].is_sleeping()).count());
                }

                let mut contact_pairs_active = 0;
                let mut contact_points = 0;
                for $pair in $narrow.contact_pairs() {
                    let $pair2 = $pair;
                    if $active {
                        contact_pairs_active += 1;
                        contact_points += $points;
                    }
                }
                let mut radius: f64 = 0.0;
                for h in &handles {
                    let p = $bodies[*h].translation();
                    radius = radius.max(((p.x * p.x + p.y * p.y + p.z * p.z) as f64).sqrt());
                }
                Outcome {
                    formation_steps,
                    step_ns,
                    force_ns,
                    awake,
                    contact_pairs_active,
                    contact_points,
                    cluster_radius: radius,
                    mean_speed_at_start_of_window,
                    mean_speed_at_end: speed(&$bodies),
                }
            }
        }
    };
}

physics_backend! {
    mod new64; crate rapier3d_f64; real f64;
    vec |x, y, z| Vector::new(x, y, z);
    step |pipeline, gravity, params, islands, broad, narrow, bodies, colliders, ij, mj, ccd, soft|
        pipeline.step(gravity, &params, &mut islands, &mut broad, &mut narrow, &mut bodies, &mut colliders, &mut ij, &mut mj, &mut soft, &mut ccd, &(), &());
    extra SoftBodySet::new();
    active |pair| pair.has_any_active_contact();
    points |pair| pair.manifolds().iter().map(|m| m.points.len()).sum::<usize>();
}

physics_backend! {
    mod new32; crate rapier3d; real f32;
    vec |x, y, z| Vector::new(x, y, z);
    step |pipeline, gravity, params, islands, broad, narrow, bodies, colliders, ij, mj, ccd, soft|
        pipeline.step(gravity, &params, &mut islands, &mut broad, &mut narrow, &mut bodies, &mut colliders, &mut ij, &mut mj, &mut soft, &mut ccd, &(), &());
    extra SoftBodySet::new();
    active |pair| pair.has_any_active_contact();
    points |pair| pair.manifolds().iter().map(|m| m.points.len()).sum::<usize>();
}

physics_backend! {
    mod legacy64; crate rapier_legacy; real f64;
    vec |x, y, z| vector![x, y, z];
    step |pipeline, gravity, params, islands, broad, narrow, bodies, colliders, ij, mj, ccd, soft|
        pipeline.step(&gravity, &params, &mut islands, &mut broad, &mut narrow, &mut bodies, &mut colliders, &mut ij, &mut mj, &mut ccd, &(), &());
    extra ();
    active |pair| pair.has_any_active_contact;
    points |pair| pair.manifolds.iter().map(|m| m.points.len()).sum::<usize>();
}

fn quantile(sorted: &[f64], q: f64) -> f64 {
    let pos = q * (sorted.len() - 1) as f64;
    let (lo, hi) = (pos.floor() as usize, pos.ceil() as usize);
    sorted[lo] * (1.0 - (pos - lo as f64)) + sorted[hi] * (pos - lo as f64)
}

/// Number of measured windows per scenario and steps per window.
const WINDOWS: usize = 3;
const WINDOW_STEPS: usize = 400;

/// Per-window statistics of the step times, the median of the window means, and the spread between windows
/// ((max - min) / median of the window means).
fn windows(step_ns: &[f64], bodies_awake: f64) -> (Value, f64, f64, f64) {
    let mut means = Vec::new();
    let mut rows = Vec::new();
    for w in step_ns.chunks(WINDOW_STEPS) {
        let mut s = w.to_vec();
        s.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mean = s.iter().sum::<f64>() / s.len() as f64;
        means.push(mean);
        rows.push(json!({ "steps": s.len(), "mean_us": mean / 1e3, "p95_us": quantile(&s, 0.95) / 1e3, "worst_us": s[s.len() - 1] / 1e3,
                          "us_per_awake_body": mean / 1e3 / bodies_awake }));
    }
    let mut sorted = means.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let median = quantile(&sorted, 0.5);
    let spread = (sorted[sorted.len() - 1] - sorted[0]) / median;
    (json!(rows), median, spread, sorted[sorted.len() - 1])
}

fn summary(v: &[f64]) -> Value {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mean = s.iter().sum::<f64>() / s.len() as f64;
    json!({ "mean": mean / 1e3, "median": quantile(&s, 0.5) / 1e3, "p95": quantile(&s, 0.95) / 1e3, "p99": quantile(&s, 0.99) / 1e3,
            "worst": s[s.len() - 1] / 1e3, "best": s[0] / 1e3, "n": s.len() })
}

struct Engine {
    label: &'static str,
    crate_name: &'static str,
    version: &'static str,
    precision: &'static str,
    solver: &'static str,
    run: fn(&Scenario) -> Outcome,
}

fn main() {
    let quick = std::env::args().any(|a| a == "--quick");
    let only: Option<String> = std::env::args().skip_while(|a| a != "--only").nth(1);
    let wide = cfg!(feature = "physics-wide");
    let determinism = cfg!(feature = "physics-determinism");
    let legacy_simd = wide;
    let avx = cfg!(target_feature = "avx");

    let new_solver = if determinism {
        "4-lane batched solver, enhanced-determinism (libm, scalar glam)"
    } else if avx {
        "4-lane batched solver (always on), AVX code"
    } else {
        "4-lane batched solver (always on), SSE2 code: each 4-lane double vector is two 128-bit halves"
    };
    let new32_solver = if determinism {
        "4-lane batched solver, enhanced-determinism"
    } else if wide {
        if avx { "8-lane batched solver (simd8), AVX code" } else { "8-lane batched solver (simd8), SSE2 code" }
    } else if avx {
        "4-lane batched solver, AVX code generation"
    } else {
        "4-lane batched solver (always on), SSE2 code"
    };
    let legacy_solver = if determinism {
        "scalar solver, enhanced-determinism (the first design's configuration)"
    } else if legacy_simd {
        if avx { "simd-stable: 4-lane solver, AVX code" } else { "simd-stable: 4-lane solver, SSE2 code" }
    } else {
        "scalar solver (no simd feature)"
    };
    let mut engines = vec![
        Engine { label: "rapier3d-f64 0.36.1", crate_name: "rapier3d-f64", version: "0.36.1", precision: "f64", solver: new_solver, run: new64::run },
        Engine { label: "rapier3d 0.36.1", crate_name: "rapier3d", version: "0.36.1", precision: "f32", solver: new32_solver, run: new32::run },
        Engine { label: "rapier3d-f64 0.28.0", crate_name: "rapier3d-f64", version: "0.28.0", precision: "f64", solver: legacy_solver, run: legacy64::run },
    ];
    // In the wide build the double-precision engine is identical to the default build's; it is not repeated.
    if wide {
        engines.retain(|e| e.label != "rapier3d-f64 0.36.1");
    }

    let sizes: &[usize] = if quick { &[200] } else { &[200, 1000, 2000] };
    let drag = std::env::args().any(|a| a == "--drag");
    let (max_formation, measured) = if quick { (600, 3 * 40) } else { (1200, WINDOWS * WINDOW_STEPS) };
    let mut results = Vec::new();
    let t_all = Instant::now();
    for e in &engines {
        for lock in [Lock::Free, Lock::Planar, Lock::PlanarNoRotation] {
            // The brief's two lock modes for every engine; the design's default for cards (rotation locked as
            // well) only for the current double-precision engine.
            if lock == Lock::PlanarNoRotation && e.label != "rapier3d-f64 0.36.1" {
                continue;
            }
            for &n in sizes {
                let id = format!("{}/{}/{}", e.label, lock.label(), n);
                if let Some(o) = &only {
                    if !id.contains(o.as_str()) {
                        continue;
                    }
                }
                let sc = Scenario { bodies: n, lock, max_formation_steps: max_formation, measured_steps: measured, drag: false, pull: true };
                let out = (e.run)(&sc);
                let awake_mean = out.awake.iter().sum::<usize>() as f64 / out.awake.len() as f64;
                let (window_rows, mean, spread, _) = if quick { (json!([]), out.step_ns.iter().sum::<f64>() / out.step_ns.len() as f64, 0.0, 0.0) } else { windows(&out.step_ns, awake_mean) };
                let mut sorted = out.step_ns.clone();
                sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
                eprintln!(
                    "    {id:<48} step mean {:8.1} us (spread {:4.1} %)  p95 {:8.1}  worst {:8.1} | {:6.3} us per awake body | contacts: {} pairs, {} points | formed in {} steps, speed {:.2} -> {:.2}, radius {:.0}",
                    mean / 1e3,
                    spread * 100.0,
                    quantile(&sorted, 0.95) / 1e3,
                    sorted[sorted.len() - 1] / 1e3,
                    mean / 1e3 / awake_mean,
                    out.contact_pairs_active,
                    out.contact_points,
                    out.formation_steps,
                    out.mean_speed_at_start_of_window,
                    out.mean_speed_at_end,
                    out.cluster_radius
                );
                results.push(json!({
                    "engine": e.label, "crate": e.crate_name, "version": e.version, "precision": e.precision, "solver": e.solver,
                    "lock": lock.label(), "bodies": n, "variant": "all_awake",
                    "dt": DT, "formation_steps": out.formation_steps, "measured_steps": out.step_ns.len(),
                    "step_us": summary(&out.step_ns), "centre_pull_us": summary(&out.force_ns),
                    "windows": window_rows, "step_mean_us_median_of_windows": mean / 1e3, "spread_between_windows": spread,
                    "awake_bodies_mean": awake_mean, "us_per_awake_body_mean": mean / 1e3 / awake_mean,
                    "us_per_awake_body_p95": quantile(&sorted, 0.95) / 1e3 / awake_mean,
                    "contact_pairs_active": out.contact_pairs_active, "contact_points": out.contact_points,
                    "contact_pairs_per_body": out.contact_pairs_active as f64 / n as f64,
                    "cluster_radius": out.cluster_radius,
                    "mean_speed_at_start_of_window": out.mean_speed_at_start_of_window, "mean_speed_at_end": out.mean_speed_at_end,
                    "raw_step_ns": out.step_ns,
                }));
            }
        }
        // The floor: the same bodies awake on a loose grid with no pull, so nothing touches.
        for lock in [Lock::Free, Lock::Planar] {
            let n = if quick { 200 } else { 1000 };
            let id = format!("{}/{}/{}/spread", e.label, lock.label(), n);
            if only.as_ref().map(|o| id.contains(o.as_str())).unwrap_or(true) {
                let sc = Scenario { bodies: n, lock, max_formation_steps: 0, measured_steps: measured, drag: false, pull: false };
                let out = (e.run)(&sc);
                let (window_rows, mean, spread, _) = if quick { (json!([]), out.step_ns.iter().sum::<f64>() / out.step_ns.len() as f64, 0.0, 0.0) } else { windows(&out.step_ns, n as f64) };
                let mut sorted = out.step_ns.clone();
                sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
                eprintln!(
                    "    {id:<48} step mean {:8.1} us (spread {:4.1} %)  p95 {:8.1}  worst {:8.1} | {:6.3} us per awake body | contacts: {} pairs",
                    mean / 1e3,
                    spread * 100.0,
                    quantile(&sorted, 0.95) / 1e3,
                    sorted[sorted.len() - 1] / 1e3,
                    mean / 1e3 / n as f64,
                    out.contact_pairs_active
                );
                results.push(json!({
                    "engine": e.label, "crate": e.crate_name, "version": e.version, "precision": e.precision, "solver": e.solver,
                    "lock": lock.label(), "bodies": n, "variant": "spread_no_contacts",
                    "windows": window_rows, "step_mean_us_median_of_windows": mean / 1e3, "spread_between_windows": spread,
                    "dt": DT, "measured_steps": out.step_ns.len(), "step_us": summary(&out.step_ns),
                    "us_per_awake_body_mean": mean / 1e3 / n as f64, "us_per_awake_body_p95": quantile(&sorted, 0.95) / 1e3 / n as f64,
                    "contact_pairs_active": out.contact_pairs_active, "raw_step_ns": out.step_ns,
                }));
            }
        }
        // H1's event: the settled cluster of 1,000 planar cards is asleep, and a held card is dragged through it.
        if drag && !quick {
            let id = format!("{}/planar/1000/drag", e.label);
            if only.as_ref().map(|o| id.contains(o.as_str())).unwrap_or(true) {
                let sc = Scenario { bodies: 1000, lock: Lock::Planar, max_formation_steps: max_formation, measured_steps: 1200, drag: true, pull: true };
                let out = (e.run)(&sc);
                let total: f64 = out.step_ns.iter().sum();
                let awake_total: usize = out.awake.iter().sum();
                let awake_max = out.awake.iter().copied().max().unwrap_or(0);
                let mut sorted = out.step_ns.clone();
                sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
                let per_awake = if awake_total > 0 { total / 1e3 / awake_total as f64 } else { f64::NAN };
                eprintln!(
                    "    {id:<48} step mean {:8.1} us  p95 {:8.1}  worst {:8.1} | awake mean {:.0}, max {} of 1000 | {:6.3} us per awake body-step",
                    total / 1e3 / out.step_ns.len() as f64,
                    quantile(&sorted, 0.95) / 1e3,
                    sorted[sorted.len() - 1] / 1e3,
                    awake_total as f64 / out.awake.len() as f64,
                    awake_max,
                    per_awake
                );
                results.push(json!({
                    "engine": e.label, "crate": e.crate_name, "version": e.version, "precision": e.precision, "solver": e.solver,
                    "lock": "planar", "bodies": 1000, "variant": "drag_through_sleeping_cluster",
                    "dt": DT, "measured_steps": out.step_ns.len(), "step_us": summary(&out.step_ns),
                    "awake_bodies_mean": awake_total as f64 / out.awake.len() as f64, "awake_bodies_max": awake_max,
                    "us_per_awake_body_step": per_awake,
                    "raw_step_ns": out.step_ns, "raw_awake": out.awake,
                }));
            }
        }
    }
    let loadavg = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let doc = json!({
        "build": {
            "features": { "physics-wide": wide, "physics-determinism": determinism },
            "target_features": { "sse2": cfg!(target_feature = "sse2"), "avx": avx, "avx2": cfg!(target_feature = "avx2"), "fma": cfg!(target_feature = "fma"), "avx512f": cfg!(target_feature = "avx512f") },
            "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
        },
        "scene": { "half_extents": HALF, "centre_pull_per_s2": PULL, "linear_damping": 2.5, "angular_damping": 2.5, "friction": 0.4, "length_unit": 100.0,
                   "gravity": 0.0, "threads": 1, "windows": WINDOWS, "steps_per_window": WINDOW_STEPS, "note": "sleeping disabled in the all_awake variant" },
        "duration_s": t_all.elapsed().as_secs_f64(),
        "loadavg_at_end": loadavg.trim(),
        "results": results,
    });
    println!("{}", serde_json::to_string(&doc).unwrap());
}
