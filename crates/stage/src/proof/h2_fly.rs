//! `h2-fly`: the 3D camera's controller under H2 (`04d` §2; the 3D workstream's DW-18). The H2
//! scene on the reference output E, its camera driven by input as a user drives it — keys and a
//! look drag through the Stage's input boundary and its binding table, not a scripted camera:
//! - **fly** (`--seconds`, 40 by default): `W` held throughout, steered with the turn keys (the
//!   arrows, 1.5 rad/s) along the H2 fly-through's course by a pilot that reads the camera 30 times
//!   a second and aims at the course 300 units ahead: down from above the room, in through the
//!   doorway, round the statue, over the hills, into the grove; collision on (normal mode);
//! - **look** (half as long, at least 5 s): the camera parked in the grove, a look drag sweeping
//!   ±1.5 rad of heading at 0.4 Hz (up to 3.8 rad/s) and ±0.3 rad of pitch.
//!
//! Reports per phase: the frames (on time, late, the longest run of misses), the governor's tiers,
//! the controller's time per frame with input (median, 99th percentile, longest), the frames it
//! moved and slid the camera, and each thread's CPU.

use super::procfs::{self, TaskStat};
use super::scenarios::{Options, Resources, frame_stats, resource_fields, round};
use crate::measure::FrameRec;
use crate::proof::h2::FOV_Y;
use crate::shell::workspaces::WorkspacesCtl;
use crate::stage::PointerCtl;
use crate::stage::proto::StageCtl;
use crate::stage::spatial::{CameraProbe, WorldCtl};
use crate::time::{Ns, now_ns};
use lince_wire::screen::command;
use lince_wire::{Mods, button};
use lince_world::camera::Camera;
use serde_json::{Value, json};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Evdev codes and keysyms of the keys the pilot holds.
const KEY_W: u32 = 17;
const KEY_UP: u32 = 103;
const KEY_LEFT: u32 = 105;
const KEY_RIGHT: u32 = 106;
const KEY_DOWN: u32 = 108;
const XK_W: u32 = 0x77;
const XK_LEFT: u32 = 0xff51;
const XK_UP: u32 = 0xff52;
const XK_RIGHT: u32 = 0xff53;
const XK_DOWN: u32 = 0xff54;
/// The pilot aims at the course this far ahead of the camera, and turns once off by more than
/// this.
const AHEAD: f64 = 300.0;
const DEADBAND: f32 = 0.04;
/// The pilot's reading rate, and the look drag's motion rate (a mouse's).
const PILOT_HZ: f64 = 30.0;
const MOUSE_HZ: f64 = 120.0;

pub fn run(opts: &Options) -> Result<Value, String> {
    use crate::proof::device::spawn_headless;
    let hz = opts
        .headless_hz
        .unwrap_or(if opts.unpaced { 1000.0 } else { 60.0 });
    let period = (1e9 / hz).round() as u64;
    let mut out = crate::host::headless::HeadlessOutput::reference_e();
    out.period_ns = period;
    let (w, h) = (out.width as f64, out.height as f64);
    let (stage_ends, content, _dynamics) = lince_wire::channels().map_err(|e| e.to_string())?;
    std::mem::forget(content);
    let scene_opts = if opts.small_scene {
        lince_world::fixture::H2Options::small()
    } else {
        lince_world::fixture::H2Options::default()
    };
    let t_build = Instant::now();
    let n_effects: usize = std::env::var("LINCE_PROOF_EFFECTS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let effect = super::flat_splats::effect_source(
        std::env::var("LINCE_PROOF_EFFECT_OPS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(200),
    );
    let (mut stage, _grants, (built, effects)) = spawn_headless(
        vec![out],
        crate::stage::StageConfig {
            unpaced: opts.unpaced,
            ..Default::default()
        },
        stage_ends,
        move |s| {
            let b = crate::proof::h2::build(s, 0, &scene_opts);
            let effects: Vec<_> = b
                .faces
                .iter()
                .take(n_effects)
                .filter_map(|&f| {
                    s.show_effect(
                        b.view,
                        f,
                        &effect,
                        crate::stage::spatial::Cadence::EveryFrame,
                        None,
                    )
                })
                .collect();
            s.set_camera(b.view, [1.0e7, 1.0e7], 1.0);
            for (keysym, cmd) in [
                (XK_W, command::CAMERA_FORWARD),
                (XK_LEFT, command::CAMERA_TURN_LEFT),
                (XK_RIGHT, command::CAMERA_TURN_RIGHT),
                (XK_UP, command::CAMERA_TURN_UP),
                (XK_DOWN, command::CAMERA_TURN_DOWN),
            ] {
                s.set_binding(Mods(0), keysym, Some(cmd));
            }
            (b, effects)
        },
    )?;
    let build_s = t_build.elapsed().as_secs_f64();
    let view = built.view;
    let stage_drm: Vec<u64> = procfs::drm_clients().iter().map(|c| c.id).collect();
    let send = |stage: &mut crate::proof::device::DeviceStage, ctl: StageCtl| stage.send(ctl);
    let key = |stage: &mut crate::proof::device::DeviceStage, code: u32, pressed: bool| {
        stage.send(StageCtl::RawKey {
            code,
            pressed,
            t_dev: now_ns(),
        })
    };
    let pose = |stage: &mut crate::proof::device::DeviceStage| -> Option<Camera> {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::World(WorldCtl::Pose { view, reply: tx }));
        rx.recv_timeout(Duration::from_secs(5)).ok().flatten()
    };
    let probe = |stage: &mut crate::proof::device::DeviceStage, reset: bool| -> CameraProbe {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::World(WorldCtl::Camera {
            view,
            reset,
            reply: tx,
        }));
        rx.recv_timeout(Duration::from_secs(5)).unwrap_or_default()
    };
    std::thread::sleep(Duration::from_secs(3));
    send(
        &mut stage,
        StageCtl::Pointer {
            output: 0,
            pos: [w * 0.5, h * 0.5],
            kind: PointerCtl::Motion,
        },
    );

    let fly_s = opts.seconds.max(1.0);
    let path = built.path.clone();
    let course = path.duration();
    probe(&mut stage, true);
    let effects_probe = |stage: &mut crate::proof::device::DeviceStage| {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::World(WorldCtl::Effects { reply: tx }));
        rx.recv_timeout(Duration::from_secs(5)).unwrap_or_default()
    };
    let images = || {
        effects
            .iter()
            .map(|s| s.images.load(std::sync::atomic::Ordering::Relaxed))
            .collect::<Vec<u64>>()
    };
    let (fx0, im0) = (effects_probe(&mut stage), images());
    let (res0, tasks0, t0) = (
        Resources::now(Some(&stage.status)),
        procfs::tasks(),
        now_ns(),
    );
    key(&mut stage, KEY_W, true);
    let start = Instant::now();
    let mut tau = 0.0f32;
    let mut held = [false; 4];
    let mut ticks = 0u32;
    while start.elapsed().as_secs_f64() < fly_s {
        ticks += 1;
        std::thread::sleep(Duration::from_secs_f64(1.0 / PILOT_HZ));
        let Some(cam) = pose(&mut stage) else {
            continue;
        };
        tau = tau.max(start.elapsed().as_secs_f32() / 3.0).min(course);
        while tau < course && (path.at(tau).0 - cam.pos).length() < AHEAD {
            tau += 0.02;
        }
        let d = (path.at(tau.min(course)).0 - cam.pos)
            .as_vec3()
            .normalize_or_zero();
        let (yaw, pitch) = (d.x.atan2(-d.y), d.z.clamp(-1.0, 1.0).asin());
        let (r, f) = (cam.right(), cam.forward());
        let (cyaw, cpitch) = (r.y.atan2(r.x), f.z.clamp(-1.0, 1.0).asin());
        let mut e = yaw - cyaw;
        while e > std::f32::consts::PI {
            e -= std::f32::consts::TAU;
        }
        while e < -std::f32::consts::PI {
            e += std::f32::consts::TAU;
        }
        let ep = pitch - cpitch;
        let want = [e < -DEADBAND, e > DEADBAND, ep > DEADBAND, ep < -DEADBAND];
        for (k, code) in [KEY_LEFT, KEY_RIGHT, KEY_UP, KEY_DOWN]
            .into_iter()
            .enumerate()
        {
            if want[k] != held[k] {
                key(&mut stage, code, want[k]);
                held[k] = want[k];
            }
        }
    }
    key(&mut stage, KEY_W, false);
    for (k, code) in [KEY_LEFT, KEY_RIGHT, KEY_UP, KEY_DOWN]
        .into_iter()
        .enumerate()
    {
        if held[k] {
            key(&mut stage, code, false);
        }
    }
    let t1 = now_ns();
    let (fx1, im1) = (effects_probe(&mut stage), images());
    let (res1, tasks1) = (Resources::now(Some(&stage.status)), procfs::tasks());
    let fly_probe = probe(&mut stage, true);
    let fly_end = pose(&mut stage);

    let look_s = (fly_s * 0.5).max(5.0);
    let park = path.camera(36.5, FOV_Y, (w / h) as f32);
    send(
        &mut stage,
        StageCtl::Workspaces(WorkspacesCtl::SpatialCamera { view, camera: park }),
    );
    std::thread::sleep(Duration::from_secs(2));
    probe(&mut stage, true);
    let (res2, tasks2, t2) = (
        Resources::now(Some(&stage.status)),
        procfs::tasks(),
        now_ns(),
    );
    let centre = [w * 0.5, h * 0.5];
    send(
        &mut stage,
        StageCtl::Pointer {
            output: 0,
            pos: centre,
            kind: PointerCtl::Press {
                button: button::LEFT,
            },
        },
    );
    let start = Instant::now();
    while start.elapsed().as_secs_f64() < look_s {
        std::thread::sleep(Duration::from_secs_f64(1.0 / MOUSE_HZ));
        let t = start.elapsed().as_secs_f64();
        let pos = [
            centre[0] + 300.0 * (std::f64::consts::TAU * 0.4 * t).sin(),
            centre[1] + 60.0 * (std::f64::consts::TAU * 0.25 * t).sin(),
        ];
        send(
            &mut stage,
            StageCtl::Pointer {
                output: 0,
                pos,
                kind: PointerCtl::Motion,
            },
        );
    }
    send(
        &mut stage,
        StageCtl::Pointer {
            output: 0,
            pos: centre,
            kind: PointerCtl::Release {
                button: button::LEFT,
            },
        },
    );
    let t3 = now_ns();
    let (res3, tasks3) = (Resources::now(Some(&stage.status)), procfs::tasks());
    let look_probe = probe(&mut stage, false);
    let terms: Vec<Value> = {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::World(WorldCtl::Terms { view, reply: tx }));
        rx.recv_timeout(Duration::from_secs(5)).unwrap_or_default().iter().map(|t| {
            json!({ "serial": t.serial, "tier": t.tier, "layer": t.layer, "over": t.over, "triangles": t.triangles, "fill_px": t.fill_px, "taps": t.taps,
                    "splats": t.splats, "splat_px": t.splat_px, "maps": t.maps, "caster_triangles": t.caster_triangles, "map_texels": t.map_texels,
                    "view_px": t.view_px, "predicted": t.predicted, "kappa": t.kappa, "measured": t.measured })
        }).collect()
    };
    let report = stage.stop()?;
    if let Some(path) = &opts.records {
        let v = json!({ "frames": report.frames, "inputs": report.inputs, "terms": terms });
        std::fs::write(path, serde_json::to_vec(&v).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    }
    let frames = &report.frames[0];
    let phase = |a: Ns,
                 b: Ns,
                 p: &CameraProbe,
                 ta: &[TaskStat],
                 tb: &[TaskStat],
                 ra: &Resources,
                 rb: &Resources|
     -> Value {
        json!({
            "measured_s": round((b - a) as f64 / 1e9, 2),
            "frames": frame_stats(frames, a, b, period),
            "spatial_tiers": tiers(frames, a, b),
            "controller": controller(p),
            "threads": cpu_by_thread(ta, tb, (b - a) as f64 * 1e-9),
            "resources": resource_fields(ra, rb, &stage_drm),
        })
    };
    let mut fly = phase(t0, t1, &fly_probe, &tasks0, &tasks1, &res0, &res1);
    fly["course_reached_s"] = json!(round(tau as f64, 2));
    fly["pilot_ticks"] = json!(ticks);
    fly["camera_at_end"] =
        json!(fly_end.map(|c| [round(c.pos.x, 1), round(c.pos.y, 1), round(c.pos.z, 1)]));
    if !effects.is_empty() {
        let d: Vec<u64> = im0.iter().zip(&im1).map(|(a, b)| b - a).collect();
        fly["effects"] = super::flat_splats::effects_delta(&fx0, &fx1, &d, (t1 - t0) as f64 / 1e9);
        fly["effects"]["count"] = json!(effects.len());
        fly["effects"]["ops_bound"] = json!(
            effects[0]
                .ops_bound
                .load(std::sync::atomic::Ordering::Relaxed)
        );
        fly["effects"]["res_pct"] = json!(
            effects
                .iter()
                .map(|s| s.res_pct.load(std::sync::atomic::Ordering::Relaxed))
                .collect::<Vec<_>>()
        );
    }
    Ok(json!({
        "scenario": "h2-fly",
        "host": "headless",
        "output": { "width": w, "height": h, "hz": hz },
        "faces": built.faces.len(),
        "scene_build_s": round(build_s, 2),
        "fly": fly,
        "look": phase(t2, t3, &look_probe, &tasks2, &tasks3, &res2, &res3),
        "queue_priority": report.queue_priority,
        "counters": report.counters,
    }))
}

/// The governor's tiers of the frames latched in `[a, b)`.
fn tiers(frames: &[FrameRec], a: Ns, b: Ns) -> [u32; 5] {
    let mut t = [0u32; 5];
    for r in frames.iter().filter(|r| r.t_latch >= a && r.t_latch < b) {
        t[(r.tier as usize).min(4)] += 1;
    }
    t
}

fn controller(p: &CameraProbe) -> Value {
    json!({
        "frames": p.calls,
        "with_input": p.worked,
        "moved": p.moved,
        "slid": p.slid,
        "blocked_starts": p.blocked_starts,
        "us_p50": round(p.ns_p50 as f64 * 1e-3, 2),
        "us_p99": round(p.ns_p99 as f64 * 1e-3, 2),
        "us_max": round(p.ns_max as f64 * 1e-3, 2),
    })
}

/// CPU of every thread of the process between two readings, by name, as a share of one core.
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
