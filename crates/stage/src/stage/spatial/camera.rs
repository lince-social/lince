//! The 3D camera's controller (design: `05g` §15, `02e` §11 "Camera control", C9.6; the shell
//! gathers its input, DS-68; this workstream's DW-18).
//!
//! At the start of each frame of a spatial view the controller takes what the shell gathered for
//! it ([`Stage::take_camera_input`]) and moves the camera:
//! - **turn**: a look drag at 0.005 rad per logical px, the turn commands at 1.5 rad/s; the pitch
//!   stays within ±1.5 rad (a camera already beyond it, like the default one looking straight
//!   down, only comes back towards it — no jump at the first key);
//! - **fly**: the fly commands combined and normalised in the camera's own axes, 400 units/s, pitch
//!   included; the wheel dollies along the view, the distance to what lies ahead × 1.2 a step (the
//!   flat zoom's step), towards it for steps away from the user;
//! - integrated over dt = this frame's presentation time − the last take, capped at 50 ms: the
//!   camera shown is where it is when the frame is seen, and a steady hold moves it by the same
//!   step every frame;
//! - **collision** in normal mode when not following: the 8-unit sphere slides along the static
//!   geometry (`lince_world::collide`); a camera that starts inside is pushed out, else goes back
//!   to its last clear position, else to the first free of C9.6's 32 candidates; when none is free
//!   it stays, and edit mode opens with the product's message (once per blocked start);
//! - while the workspace's models are being imported the camera does not fly (it could enter one
//!   that is not solid yet); it still turns;
//! - **follow** (a focus that follows, in 3D): the camera docks in front of the item's face —
//!   looking along its normal with its up, the face filling 80 % of the view — on springs of the
//!   flat slide's ω, and tracks the item; any fly, turn, look or wheel input lets it go.
//!
//! Cost: at rest, one take of the shell's input; flying, a few µs (the slide's sphere queries).

use super::Spatial;
use crate::host::Host;
use crate::input::camera::{SLIDE_OMEGA, Spring, WHEEL_STEP};
use crate::input::camera3d::CameraInput;
use crate::input::gesture::Mode;
use crate::shell::placements::{Row, pl_flags};
use crate::stage::Stage;
use crate::time::{Ns, now_ns};
use lince_wire::UiEvent;
use lince_wire::screen::command;
use lince_world::camera::{Camera, yaw_pitch_orient};
use lince_world::collide::{CAMERA_RADIUS, Colliders, NO_CLEAR_POSITION};
use lince_world::math::{DVec3, Quat, Vec3};

/// Flight speed, units per second (the product's).
pub const FLY_UNITS_PER_S: f64 = 400.0;
/// Turn rate of the turn commands, radians per second (the product's).
pub const TURN_RAD_PER_S: f32 = 1.5;
/// Look rate of a drag on the background, radians per logical px (the product's).
pub const LOOK_RAD_PER_PX: f32 = 0.005;
/// The pitch stays within ± this many radians (about 86°; the product's).
pub const PITCH_LIMIT: f32 = 1.5;
/// The longest step one frame integrates (`05g` §15).
pub const MAX_STEP_NS: Ns = 50_000_000;
/// The wheel's step: the distance to what lies ahead changes by this factor a step.
pub const DOLLY_STEP: f64 = WHEEL_STEP;
/// How far the wheel looks for what lies ahead, and the distance it assumes when nothing does.
pub(crate) const DOLLY_REACH: f64 = 100_000.0;
pub(crate) const DOLLY_DEFAULT: f64 = 1_000.0;
/// Wheel steps one frame takes at most (a flood of steps moves the camera at most this far).
const DOLLY_MAX_STEPS: f32 = 16.0;
/// A docked camera shows its face at this share of the view's width or height.
const DOCK_FILL: f64 = 0.8;
/// Controller times kept for measurements.
const SAMPLES: usize = 8192;

const fn bit(cmd: u32) -> u16 {
    match command::camera_bit(cmd) {
        Some(b) => b,
        None => 0,
    }
}
pub(crate) const FORWARD: u16 = bit(command::CAMERA_FORWARD);
pub(crate) const BACK: u16 = bit(command::CAMERA_BACK);
pub(crate) const LEFT: u16 = bit(command::CAMERA_LEFT);
pub(crate) const RIGHT: u16 = bit(command::CAMERA_RIGHT);
pub(crate) const DOWN: u16 = bit(command::CAMERA_DOWN);
pub(crate) const UP: u16 = bit(command::CAMERA_UP);
pub(crate) const TURN_LEFT: u16 = bit(command::CAMERA_TURN_LEFT);
pub(crate) const TURN_RIGHT: u16 = bit(command::CAMERA_TURN_RIGHT);
pub(crate) const TURN_UP: u16 = bit(command::CAMERA_TURN_UP);
pub(crate) const TURN_DOWN: u16 = bit(command::CAMERA_TURN_DOWN);
const ROLL_LEFT: u16 = bit(command::CAMERA_ROLL_LEFT);
const ROLL_RIGHT: u16 = bit(command::CAMERA_ROLL_RIGHT);
const ROLL_INPUT: u16 = ROLL_LEFT | ROLL_RIGHT;
const LINEAR_LIMIT: f64 = 4_000.0;
const ANGULAR_LIMIT: f64 = 720.0;

pub(super) struct AreaJump {
    view: u32,
    from: u8,
    to: u8,
    camera: Camera,
    linear: DVec3,
    angular: DVec3,
    level_roll: bool,
}
const FLY: u16 = FORWARD | BACK | LEFT | RIGHT | DOWN | UP;

/// A spatial view's camera controller.
#[derive(Debug, Default)]
pub(crate) struct Controller {
    /// Where the camera's sphere was last clear (the product's fallback for a blocked start).
    last_clear: Option<DVec3>,
    /// Where the last slide ended known clear, against which colliders' version: a move from
    /// there skips the start's query.
    clear_at: Option<(DVec3, u64)>,
    /// A blocked start opened edit mode; not again until the camera moves once more.
    blocked: bool,
    follow: Option<Follow>,
    /// Velocity added to the regular movement keys by the last Area crossing.
    linear: DVec3,
    /// World axes, degrees per second.
    angular: DVec3,
    flight_since: Ns,
    /// Rolls introduced by manual flight or an Area ease back toward the horizon.
    level_roll: bool,
    /// Measurements: the controller's time in each frame that had input or a follow (ns, the
    /// last [`SAMPLES`]), the frames that moved the camera, those whose motion collision changed,
    /// the blocked starts.
    samples: Vec<u32>,
    next: usize,
    calls: u64,
    worked: u64,
    moved: u64,
    slid: u64,
    blocked_starts: u64,
    max_ns: u64,
}

impl Controller {
    fn note(&mut self, ns: u64) {
        self.worked += 1;
        if !cfg!(feature = "measure") {
            return;
        }
        self.max_ns = self.max_ns.max(ns);
        let v = ns.min(u32::MAX as u64) as u32;
        if self.samples.len() < SAMPLES {
            self.samples.push(v);
        } else {
            self.samples[self.next] = v;
            self.next = (self.next + 1) % SAMPLES;
        }
    }
}

/// A camera docking in front of a face and tracking it.
#[derive(Clone, Copy, Debug)]
struct Follow {
    row: Row,
    /// The pose it moves to, as last found, and its distance from the face.
    to: (DVec3, Quat),
    depth: f64,
    pos: [Spring; 3],
    /// The turn from `from` to `to.1`, 0 → 1.
    turn: Spring,
    from: Quat,
    landed: bool,
}

impl Follow {
    fn new(row: Row, cam: &Camera, t: Ns) -> Follow {
        let s = |x: f64| Spring {
            x0: x,
            v0: 0.0,
            to: x,
            omega: SLIDE_OMEGA,
            t0: t,
        };
        Follow {
            row,
            to: (cam.pos, cam.orient),
            depth: 1.0,
            pos: [s(cam.pos.x), s(cam.pos.y), s(cam.pos.z)],
            turn: Spring {
                x0: 1.0,
                v0: 0.0,
                to: 1.0,
                omega: SLIDE_OMEGA,
                t0: t,
            },
            from: cam.orient,
            landed: false,
        }
    }

    /// The pose at `t`.
    fn at(&self, t: Ns) -> (DVec3, Quat) {
        let p = DVec3::new(
            self.pos[0].at(t).0,
            self.pos[1].at(t).0,
            self.pos[2].at(t).0,
        );
        (
            p,
            nlerp(
                self.from,
                self.to.1,
                self.turn.at(t).0.clamp(0.0, 1.0) as f32,
            ),
        )
    }

    /// Towards a new pose from `t`, continuous in position and velocity; the turn starts again
    /// from the orientation shown at `t`.
    fn retarget(&mut self, t: Ns, to: (DVec3, Quat)) {
        let (_, shown) = self.at(t);
        for (s, v) in self.pos.iter_mut().zip([to.0.x, to.0.y, to.0.z]) {
            *s = s.retarget(t, v);
        }
        self.from = shown;
        self.turn = Spring {
            x0: 0.0,
            v0: 0.0,
            to: 1.0,
            omega: SLIDE_OMEGA,
            t0: t,
        };
        self.to = to;
        self.landed = false;
    }
}

/// Normalised linear interpolation along the shorter arc.
fn nlerp(a: Quat, b: Quat, t: f32) -> Quat {
    let d = a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w;
    let b = if d < 0.0 {
        Quat::from_xyzw(-b.x, -b.y, -b.z, -b.w)
    } else {
        b
    };
    Quat::from_xyzw(
        a.x + (b.x - a.x) * t,
        a.y + (b.y - a.y) * t,
        a.z + (b.z - a.z) * t,
        a.w + (b.w - a.w) * t,
    )
    .normalize()
}

/// Heading and elevation from the look direction, independent of the roll.
pub(crate) fn yaw_pitch(cam: &Camera) -> (f32, f32) {
    let f = cam.forward();
    let yaw = if f.x.hypot(f.y) > 1e-5 {
        f.x.atan2(-f.y)
    } else {
        let r = cam.right();
        r.y.atan2(r.x)
    };
    (yaw, f.z.clamp(-1.0, 1.0).asin())
}

fn roll(cam: &Camera, yaw: f32, pitch: f32) -> f32 {
    let right = yaw_pitch_orient(yaw, pitch).conjugate().rotate(cam.right());
    right.y.atan2(right.x)
}

fn orientation(yaw: f32, pitch: f32, roll: f32) -> Quat {
    (yaw_pitch_orient(yaw, pitch) * Quat::from_axis_angle(Vec3::Z, roll)).normalize()
}

fn angular_velocity(from: Quat, to: Quat, dt: f32) -> DVec3 {
    if dt <= 0.0 {
        return DVec3::ZERO;
    }
    let rotation = (to * from.conjugate()).normalize();
    let direction = DVec3::new(
        f64::from(rotation.x),
        f64::from(rotation.y),
        f64::from(rotation.z),
    );
    let length = direction.length();
    let degrees = (2.0 * length.atan2(f64::from(rotation.w.abs()))).to_degrees();
    let sign = if rotation.w < 0.0 { -1.0 } else { 1.0 };
    direction.normalize_or_zero() * (sign * degrees / f64::from(dt))
}

fn bounded_velocity(v: DVec3, max: f64) -> DVec3 {
    let speed = v.length();
    if !speed.is_finite() || speed < 0.01 {
        DVec3::ZERO
    } else if speed > max {
        v * (max / speed)
    } else {
        v
    }
}

/// What one frame of input asks of a camera, before collision.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Step {
    /// The camera's orientation after the turn (unchanged when it did not turn).
    pub orient: Quat,
    /// The flight, units.
    pub fly: DVec3,
    /// Wheel steps to dolly by (positive away from what lies ahead), clamped.
    pub dolly: f32,
}

/// The turn and flight `input` asks of `cam` over `dt_s` seconds; a look drag in device px, at
/// `px_per_logical` device px a logical px.
pub(crate) fn step(cam: &Camera, input: &CameraInput, dt_s: f32, px_per_logical: f32) -> Step {
    let held = input.held;
    let on = |b: u16| if held & b != 0 { 1.0f32 } else { 0.0 };
    let (yaw0, pitch0) = yaw_pitch(cam);
    let ppl = px_per_logical.max(1e-3);
    let yaw = yaw0
        + input.look[0] / ppl * LOOK_RAD_PER_PX
        + (on(TURN_RIGHT) - on(TURN_LEFT)) * TURN_RAD_PER_S * dt_s;
    let pitch = pitch0 - input.look[1] / ppl * LOOK_RAD_PER_PX
        + (on(TURN_UP) - on(TURN_DOWN)) * TURN_RAD_PER_S * dt_s;
    let pitch = pitch.clamp((-PITCH_LIMIT).min(pitch0), PITCH_LIMIT.max(pitch0));
    let turn_roll = (on(ROLL_RIGHT) - on(ROLL_LEFT)) * TURN_RAD_PER_S * dt_s;
    let orient = if yaw != yaw0 || pitch != pitch0 || turn_roll != 0.0 {
        orientation(yaw, pitch, roll(cam, yaw0, pitch0) + turn_roll)
    } else {
        cam.orient
    };
    let local = Vec3::new(
        on(RIGHT) - on(LEFT),
        on(DOWN) - on(UP),
        on(BACK) - on(FORWARD),
    )
    .normalize_or_zero();
    let fly = orient.rotate(local).as_dvec3() * (FLY_UNITS_PER_S * dt_s as f64);
    let dolly = if input.wheel.is_finite() {
        input.wheel.clamp(-DOLLY_MAX_STEPS, DOLLY_MAX_STEPS)
    } else {
        0.0
    };
    Step { orient, fly, dolly }
}

/// The motion along `forward` a dolly of `steps` makes when what lies ahead is `distance` away:
/// the distance becomes `distance · 1.2^steps`.
pub(crate) fn dolly(distance: f64, steps: f32) -> f64 {
    distance - distance * DOLLY_STEP.powf(steps as f64)
}

/// Where a move may start: the camera itself when its sphere is clear; else pushed out; else its
/// last clear position; else the first free of C9.6's 32 candidates. `None`: nothing is free.
pub(crate) fn clear_start(
    c: &Colliders,
    pos: DVec3,
    forward: Vec3,
    last_clear: Option<DVec3>,
) -> Option<DVec3> {
    if c.is_clear(pos, CAMERA_RADIUS) {
        return Some(pos);
    }
    c.push_out(pos, CAMERA_RADIUS)
        .or_else(|| last_clear.filter(|p| c.is_clear(*p, CAMERA_RADIUS)))
        .or_else(|| c.clear_spot(pos, forward, CAMERA_RADIUS))
}

/// What the controller of a spatial view has done (tests and measurements;
/// `WorldCtl::Camera`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CameraProbe {
    pub camera: Option<Camera>,
    pub following: bool,
    /// Frames the controller ran in, frames it had input or a follow, frames it moved the camera,
    /// frames collision changed the motion, blocked starts.
    pub calls: u64,
    pub worked: u64,
    pub moved: u64,
    pub slid: u64,
    pub blocked_starts: u64,
    /// The controller's time in a frame with input or a follow, ns: the median, the 99th
    /// percentile and the longest of the last 8,192 such frames, and the longest ever (0
    /// without the `measure` feature).
    pub ns_p50: u32,
    pub ns_p99: u32,
    pub ns_max: u64,
    /// Picks in 3D across the Stage (DW-19): how many, and the last, the mean and the longest, ns
    /// (the times 0 without the `measure` feature).
    pub picks: u64,
    pub pick_ns_last: u64,
    pub pick_ns_mean: u64,
    pub pick_ns_max: u64,
}

impl<H: Host> Stage<H> {
    /// The controller of spatial view `vi` (the `k`-th spatial view) at the start of one of its
    /// frames, before its cull (DW-18): the input taken at the frame's presentation time
    /// `t_present`, the camera turned and moved, or a follow advanced. `now` stamps a move.
    pub(super) fn camera_frame(
        &mut self,
        k: usize,
        vi: u32,
        t_present: Ns,
        now: Ns,
        px_per_logical: f32,
        size: [f32; 2],
    ) {
        #[cfg(feature = "measure")]
        let t0 = now_ns();
        let aspect = size[0] / size[1].max(1.0);
        let input = self.take_camera_input(vi, t_present);
        let edit = self.seat.mode == Mode::Edit;
        let Spatial { views, worlds, .. } = &mut self.spatial;
        let sv = &mut views[k];
        sv.ctl.calls += 1;
        if aspect.is_finite() && aspect > 0.0 && sv.camera.aspect != aspect {
            sv.camera.aspect = aspect;
            sv.last_move = now;
        }
        let any = input.held != 0 || input.look != [0.0; 2] || input.wheel != 0.0;
        let since = if sv.ctl.flight_since == 0 || any {
            input.since.max(sv.ctl.flight_since)
        } else {
            sv.ctl.flight_since
        };
        sv.ctl.flight_since = t_present;
        let coasting = sv.ctl.linear != DVec3::ZERO || sv.ctl.angular != DVec3::ZERO;
        if !any && !coasting && !sv.ctl.level_roll {
            if sv.ctl.follow.is_some() {
                self.follow_frame(k, t_present, now, size[1]);
                #[cfg(feature = "measure")]
                let ns = now_ns().saturating_sub(t0);
                #[cfg(not(feature = "measure"))]
                let ns = 0;
                self.spatial.views[k].ctl.note(ns);
            }
            return;
        }
        sv.ctl.follow = None;
        sv.path = None;
        let dt = (t_present.saturating_sub(since).min(MAX_STEP_NS) as f64 * 1e-9) as f32;
        let s = step(&sv.camera, &input, dt, px_per_logical);
        let previous = sv.camera;
        let workspace = self.shell.views[vi as usize].workspace;
        let scene = worlds.get(sv.world);
        let colliders = scene.and_then(|w| w.colliders.as_deref());
        let loading = scene
            .and_then(|w| w.records.as_deref())
            .is_some_and(|r| r.sync.models_pending());
        let mut cam = sv.camera;
        cam.orient = s.orient;
        let spin = sv.ctl.angular;
        if spin != DVec3::ZERO {
            let axis = spin.normalize_or_zero().to_array().map(|v| v as f32);
            let angle = (spin.length().to_radians() * f64::from(dt)) as f32;
            cam.orient =
                (Quat::from_axis_angle(Vec3::from_array(axis), angle) * cam.orient).normalize();
        }
        let rolling = input.held & ROLL_INPUT != 0;
        if rolling || spin != DVec3::ZERO {
            sv.ctl.level_roll = true;
        }
        if !rolling && sv.ctl.level_roll {
            let (yaw, pitch) = yaw_pitch(&cam);
            let next = roll(&cam, yaw, pitch) * (-1.25 * dt).exp();
            let tilted = next.abs() > 0.002;
            sv.ctl.level_roll = tilted || spin != DVec3::ZERO;
            cam.orient = orientation(yaw, pitch, if tilted { next } else { 0.0 });
        }
        let decay = (-1.2 * f64::from(dt)).exp();
        let linear = sv.ctl.linear;
        sv.ctl.linear = bounded_velocity(linear * decay, LINEAR_LIMIT);
        sv.ctl.angular = bounded_velocity(spin * decay, ANGULAR_LIMIT);
        let mut motion = s.fly + linear * f64::from(dt);
        if s.dolly != 0.0 {
            let fwd = cam.forward();
            let ahead = colliders
                .and_then(|c| c.ray(cam.pos, fwd, DOLLY_REACH))
                .unwrap_or(DOLLY_DEFAULT);
            motion += fwd.as_dvec3() * dolly(ahead, s.dolly);
        }
        if loading && !edit {
            motion = DVec3::ZERO;
        }
        let mut blocked = false;
        if motion != DVec3::ZERO {
            match colliders.filter(|_| !edit) {
                Some(c) => {
                    let known = sv.ctl.clear_at == Some((cam.pos, c.version));
                    match if known {
                        Some(cam.pos)
                    } else {
                        clear_start(c, cam.pos, cam.forward(), sv.ctl.last_clear)
                    } {
                        Some(start) => {
                            let (to, clear) = c.slide_clear(start, motion, CAMERA_RADIUS);
                            if (to - (start + motion)).length_squared() > 1e-12 || start != cam.pos
                            {
                                sv.ctl.slid += 1;
                            }
                            cam.pos = to;
                            sv.ctl.last_clear = Some(to);
                            sv.ctl.clear_at = clear.then_some((to, c.version));
                            if linear != DVec3::ZERO
                                && (to - start - motion).length_squared() > 1e-12
                            {
                                let direction = (to - start).normalize_or_zero();
                                sv.ctl.linear =
                                    direction * (linear.dot(direction).max(0.0) * decay);
                            }
                            sv.ctl.blocked = false;
                        }
                        None => blocked = true,
                    }
                }
                None => {
                    cam.pos += motion;
                    sv.ctl.blocked = false;
                }
            }
        }
        if cam != sv.camera {
            sv.camera = cam;
            sv.last_move = now;
            sv.ctl.moved += 1;
        }
        let refuse = blocked && !sv.ctl.blocked;
        if blocked {
            sv.ctl.blocked = true;
        }
        if refuse {
            sv.ctl.blocked_starts += 1;
            let held = input.held & FLY;
            let cmd = if held == 0 {
                command::CAMERA_FORWARD
            } else {
                command::CAMERA_FORWARD + held.trailing_zeros()
            };
            self.set_edit_mode(true);
            self.send_ui(UiEvent::CommandRefused {
                command: cmd,
                reason: NO_CLEAR_POSITION.into(),
            });
        }
        if !edit
            && let Some((effect, destination)) =
                self.player_area_entry(workspace, previous.pos, cam.pos)
        {
            let sv = &mut self.spatial.views[k];
            if let Some(change) = effect.linear {
                let by_key = if dt > 0.0 {
                    s.fly * (1.0 / f64::from(dt))
                } else {
                    DVec3::ZERO
                };
                let incoming = by_key + linear;
                let outgoing = DVec3::from_array(change.apply(incoming.to_array()));
                sv.ctl.linear = bounded_velocity(outgoing - by_key, LINEAR_LIMIT);
            }
            if let Some(change) = effect.angular {
                let by_input = angular_velocity(previous.orient, s.orient, dt);
                let incoming = spin + by_input;
                let outgoing = DVec3::from_array(change.apply(incoming.to_array()));
                sv.ctl.angular = bounded_velocity(outgoing - by_input, ANGULAR_LIMIT);
                sv.ctl.level_roll = true;
            }
            if let Some([yaw, pitch, roll]) = effect.rotation {
                cam.orient = orientation(
                    yaw.to_radians() as f32,
                    pitch.to_radians() as f32,
                    roll.to_radians() as f32,
                );
                sv.camera = cam;
                sv.ctl.level_roll = true;
            }
            if let Some((to, landing)) = destination {
                self.spatial.area_jumps.push(AreaJump {
                    view: vi,
                    from: workspace,
                    to,
                    camera: Camera {
                        pos: landing,
                        ..cam
                    },
                    linear: sv.ctl.linear,
                    angular: sv.ctl.angular,
                    level_roll: sv.ctl.level_roll,
                });
            }
        }
        #[cfg(feature = "measure")]
        let ns = now_ns().saturating_sub(t0);
        #[cfg(not(feature = "measure"))]
        let ns = 0;
        self.spatial.views[k].ctl.note(ns);
    }

    /// Switch after the frame that found the crossing, when no render pass holds the old view.
    pub(crate) fn player_area_jumps_due(&mut self) -> bool {
        let jumps = std::mem::take(&mut self.spatial.area_jumps);
        let mut changed = false;
        for jump in jumps {
            let Some(view) = self.shell.views.get(jump.view as usize) else {
                continue;
            };
            if view.workspace != jump.from || !self.is_spatial(jump.view) {
                continue;
            }
            let mut camera = jump.camera;
            let target_world = if jump.from == jump.to {
                self.spatial.view(jump.view).map(|view| view.world)
            } else {
                self.shell
                    .workspaces
                    .get(jump.to as usize)
                    .and_then(|ws| ws.spatial.map(|entry| entry.world))
            };
            if let Some(colliders) = target_world
                .and_then(|world| self.spatial.worlds.get(world))
                .and_then(|world| world.colliders.as_deref())
            {
                let Some(centre) = clear_start(colliders, camera.pos, camera.forward(), None)
                else {
                    continue;
                };
                camera.pos = centre;
            }
            if jump.to != jump.from && !self.set_view_workspace(jump.view, jump.to) {
                continue;
            }
            if let Some(sv) = self.spatial.view_mut(jump.view) {
                camera.aspect = sv.camera.aspect;
                sv.ctl.linear = jump.linear;
                sv.ctl.angular = jump.angular;
                sv.ctl.level_roll = jump.level_roll;
                sv.ctl.last_clear = None;
                sv.ctl.clear_at = None;
                self.set_spatial_camera(jump.view, camera);
            } else if let Some((_, zoom)) = self.view_camera(jump.view) {
                self.set_camera(jump.view, [camera.pos.x, camera.pos.y], zoom);
            }
            changed = true;
        }
        changed
    }

    /// C9.6 before edit mode ends (shell's `set_edit_mode(false)` asks first): each spatial view's
    /// camera sphere is tested against its World's colliders, and a camera inside geometry moves
    /// to the first free of C9.6's candidates (backwards along the view and upwards, at most 32
    /// sphere queries, `Colliders::clear_spot`). When some camera has none free, edit mode stays:
    /// Content hears the product's message once (`UiEvent::CommandRefused` with
    /// `NO_CLEAR_POSITION`; leaving edit mode has no command of its own in the screen table, so
    /// the command is 0) and this returns false. The camera therefore never starts normal
    /// navigation inside geometry (before, its next move found that out, DW-18).
    pub(crate) fn spatial_may_leave_edit(&mut self) -> bool {
        let now = now_ns();
        let mut stuck = false;
        let mut moved: Vec<u32> = Vec::new();
        let Spatial { views, worlds, .. } = &mut self.spatial;
        for sv in views.iter_mut() {
            let Some(c) = worlds.get(sv.world).and_then(|w| w.colliders.as_deref()) else {
                continue;
            };
            if c.is_clear(sv.camera.pos, CAMERA_RADIUS) {
                continue;
            }
            match c.clear_spot(sv.camera.pos, sv.camera.forward(), CAMERA_RADIUS) {
                Some(p) => {
                    sv.camera.pos = p;
                    sv.last_move = now;
                    (sv.ctl.last_clear, sv.ctl.clear_at) = (Some(p), Some((p, c.version)));
                    moved.push(sv.view);
                }
                None => stuck = true,
            }
        }
        for v in moved {
            if let Some(o) = self.shell.views.get(v as usize).map(|v| v.output as usize) {
                self.outputs[o].damage.add_full();
                self.outputs[o].dirty = true;
            }
        }
        if stuck {
            self.send_ui(UiEvent::CommandRefused {
                command: 0,
                reason: NO_CLEAR_POSITION.into(),
            });
        }
        !stuck
    }

    /// A focus that follows (`Stage::set_focus` with follow) on spatial view `view`: its camera
    /// docks in front of row `row`'s face and tracks it until input lets it go (`05g` §15).
    pub(crate) fn follow_row_3d(&mut self, view: u32, row: Row) {
        let now = now_ns();
        let Some(sv) = self.spatial.view_mut(view) else {
            return;
        };
        let cam = sv.camera;
        sv.ctl.follow = Some(Follow::new(row, &cam, now));
        sv.path = None;
        sv.last_move = now;
        if let Some(v) = self.shell.views.get(view as usize) {
            let o = v.output as usize;
            self.outputs[o].dirty = true;
        }
    }

    /// The pose in front of row `row`'s face for a camera like `cam`: on its normal, looking at its
    /// centre with its up, far enough that the face fills 80 % of the view; and that distance.
    /// `None` for a row the workspace does not show.
    fn dock(&self, workspace: u8, row: Row, cam: &Camera) -> Option<((DVec3, Quat), f64)> {
        let pl = &self.shell.placements;
        let i = row as usize;
        if i >= pl.resolved.len()
            || pl.flags[i] & (pl_flags::HIDDEN | pl_flags::REMOVED) != 0
            || pl.workspace[i] != workspace
        {
            return None;
        }
        let p = pl.resolved[i];
        let h = pl.half_ext[i];
        let rot = Quat::from_array(p.rot).normalize();
        let t = (cam.fov_y as f64 * 0.5).tan().max(1e-3);
        let s = p.scale as f64;
        let d = (h[0] as f64 * s / (t * cam.aspect.max(1e-3) as f64)).max(h[1] as f64 * s / t)
            / DOCK_FILL;
        let d = d.max(4.0 * cam.near as f64 + CAMERA_RADIUS as f64);
        Some((
            (
                DVec3::new(p.pos[0], p.pos[1], p.pos[2]) + rot.rotate(Vec3::Z).as_dvec3() * d,
                rot,
            ),
            d,
        ))
    }

    /// A following camera's frame: towards the face it docks at (found again, so a moved item is
    /// tracked); landed once within half a pixel and a thousandth of its turn.
    fn follow_frame(&mut self, k: usize, t: Ns, now: Ns, height_px: f32) {
        let (vi, cam) = (self.spatial.views[k].view, self.spatial.views[k].camera);
        let Some(mut f) = self.spatial.views[k].ctl.follow else {
            return;
        };
        let ws = self.shell.views.get(vi as usize).map(|v| v.workspace);
        let Some((to, depth)) = ws.and_then(|ws| self.dock(ws, f.row, &cam)) else {
            self.spatial.views[k].ctl.follow = None;
            return;
        };
        if to != f.to {
            f.retarget(t, to);
        }
        f.depth = depth;
        if !f.landed {
            let focal = cam.focal_px(height_px).max(1.0) as f64;
            let eps = (0.5 * f.depth / focal).max(1e-4);
            let (pos, orient) = f.at(t);
            let landed = f.pos.iter().all(|s| s.settled(t, eps)) && f.turn.settled(t, 1e-3);
            let (pos, orient) = if landed { to } else { (pos, orient) };
            f.landed = landed;
            let sv = &mut self.spatial.views[k];
            if pos != sv.camera.pos || orient != sv.camera.orient {
                sv.camera.pos = pos;
                sv.camera.orient = orient;
                sv.last_move = now;
                sv.ctl.moved += 1;
            }
        }
        self.spatial.views[k].ctl.follow = Some(f);
    }

    /// Spatial view `view`'s controller's measurements start again (a scenario's next phase).
    pub fn camera_probe_reset(&mut self, view: u32) {
        if let Some(sv) = self.spatial.view_mut(view) {
            let c = &mut sv.ctl;
            c.samples.clear();
            (
                c.next,
                c.calls,
                c.worked,
                c.moved,
                c.slid,
                c.blocked_starts,
                c.max_ns,
            ) = (0, 0, 0, 0, 0, 0, 0);
        }
    }

    /// What spatial view `view`'s controller has done (`WorldCtl::Camera`).
    pub fn camera_probe(&self, view: u32) -> CameraProbe {
        let Some(sv) = self.spatial.view(view) else {
            return CameraProbe::default();
        };
        let c = &sv.ctl;
        let mut ns = c.samples.clone();
        ns.sort_unstable();
        let pick = |q: f64| {
            ns.get(((ns.len() as f64 - 1.0) * q).round().max(0.0) as usize)
                .copied()
                .unwrap_or(0)
        };
        let picks = self.spatial.picks.get();
        CameraProbe {
            camera: Some(sv.camera),
            following: c.follow.is_some(),
            calls: c.calls,
            worked: c.worked,
            moved: c.moved,
            slid: c.slid,
            blocked_starts: c.blocked_starts,
            ns_p50: pick(0.5),
            ns_p99: pick(0.99),
            ns_max: c.max_ns,
            picks: picks.n,
            pick_ns_last: picks.last_ns,
            pick_ns_mean: picks.total_ns.checked_div(picks.n).unwrap_or(0),
            pick_ns_max: picks.max_ns,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_world::collide::Obb;

    fn cam(yaw: f32, pitch: f32) -> Camera {
        Camera::from_yaw_pitch(DVec3::new(0.0, 0.0, 100.0), yaw, pitch, 1.0, 0.5, 1.5)
    }

    fn input(held: u16, look: [f32; 2], wheel: f32) -> CameraInput {
        CameraInput {
            held,
            look,
            wheel,
            since: 0,
        }
    }

    fn close(a: DVec3, b: DVec3, eps: f64) -> bool {
        (a - b).length() < eps
    }

    #[test]
    fn fly_keys_combine_normalised_at_400_units_a_second_pitch_included() {
        let c = cam(0.0, 0.0);
        let s = step(&c, &input(FORWARD, [0.0; 2], 0.0), 0.1, 1.0);
        assert!(
            close(s.fly, DVec3::new(0.0, -40.0, 0.0), 1e-4),
            "north, 40 units: {:?}",
            s.fly
        );
        assert_eq!(s.orient, c.orient, "no turn, the same orientation");
        let s = step(&c, &input(FORWARD | RIGHT, [0.0; 2], 0.0), 0.1, 1.0);
        assert!(
            (s.fly.length() - 40.0).abs() < 1e-4 && s.fly.x > 28.0 && s.fly.y < -28.0,
            "normalised: {:?}",
            s.fly
        );
        let s = step(&c, &input(UP, [0.0; 2], 0.0), 0.1, 1.0);
        assert!(
            close(s.fly, DVec3::new(0.0, 0.0, 40.0), 1e-4),
            "up is the camera's up: {:?}",
            s.fly
        );
        let s = step(&cam(0.0, 0.5), &input(FORWARD, [0.0; 2], 0.0), 0.1, 1.0);
        assert!((s.fly.z - 40.0 * 0.5f64.sin()).abs() < 1e-3, "{:?}", s.fly);
        assert_eq!(
            step(&c, &input(FORWARD | BACK, [0.0; 2], 0.0), 0.1, 1.0).fly,
            DVec3::ZERO
        );
    }

    #[test]
    fn turns_by_key_and_by_look_per_logical_px_with_the_pitch_held_in_range() {
        let c = cam(0.0, 0.0);
        let s = step(&c, &input(0, [200.0, 0.0], 0.0), 0.016, 2.0);
        let (yaw, pitch) = yaw_pitch(&Camera {
            orient: s.orient,
            ..c
        });
        assert!(
            (yaw - 0.5).abs() < 1e-5 && pitch.abs() < 1e-5,
            "{yaw} {pitch}"
        );
        let s = step(&c, &input(TURN_LEFT | TURN_UP, [0.0, 20.0], 0.0), 0.2, 1.0);
        let (yaw, pitch) = yaw_pitch(&Camera {
            orient: s.orient,
            ..c
        });
        assert!(
            (yaw + 0.3).abs() < 1e-5 && (pitch - (0.3 - 0.1)).abs() < 1e-5,
            "{yaw} {pitch}"
        );
        let s = step(&cam(0.0, 1.4), &input(0, [0.0, -1000.0], 0.0), 0.016, 1.0);
        assert!(
            (yaw_pitch(&Camera {
                orient: s.orient,
                ..c
            })
            .1 - PITCH_LIMIT)
                .abs()
                < 1e-5
        );
        let down = Camera {
            orient: Quat::IDENTITY,
            ..c
        };
        let s = step(&down, &input(0, [0.0, 50.0], 0.0), 0.016, 1.0);
        assert!(
            (s.orient.rotate(Vec3::Z).z - 1.0).abs() < 1e-4,
            "still looking down"
        );
        let s = step(&down, &input(0, [0.0, -50.0], 0.0), 0.016, 1.0);
        let p = yaw_pitch(&Camera {
            orient: s.orient,
            ..c
        })
        .1;
        assert!(
            (p - (-std::f32::consts::FRAC_PI_2 + 0.25)).abs() < 1e-3,
            "{p}"
        );
    }

    #[test]
    fn the_wheel_dollies_by_the_flat_zooms_step() {
        assert!(
            (dolly(1200.0, -1.0) - 200.0).abs() < 1e-9,
            "one step in: 1/1.2 of the distance left"
        );
        assert!(
            (dolly(1000.0, 1.0) + 200.0).abs() < 1e-9,
            "one step out: 1.2 times"
        );
        assert_eq!(
            step(&cam(0.0, 0.0), &input(0, [0.0; 2], 1e9), 0.016, 1.0).dolly,
            DOLLY_MAX_STEPS
        );
        assert_eq!(
            step(&cam(0.0, 0.0), &input(0, [0.0; 2], f32::NAN), 0.016, 1.0).dolly,
            0.0
        );
    }

    #[test]
    fn a_blocked_start_finds_the_last_clear_position_or_a_candidate_or_nothing() {
        let mut c = Colliders::default();
        for i in -10..=10 {
            for j in -10..=10 {
                for k in -10..=10 {
                    c.add_box(Obb {
                        centre: DVec3::new(
                            i as f64 * 40.0,
                            j as f64 * 40.0,
                            1000.0 + k as f64 * 40.0,
                        ),
                        rot: Quat::IDENTITY,
                        half: Vec3::splat(20.0),
                    });
                }
            }
        }
        let inside = DVec3::new(3.0, -5.0, 1002.0);
        let fwd = Vec3::new(0.0, -1.0, 0.0);
        assert_eq!(clear_start(&c, inside, fwd, None), None, "nothing free");
        let clear = DVec3::new(0.0, 0.0, 2000.0);
        assert_eq!(
            clear_start(&c, inside, fwd, Some(clear)),
            Some(clear),
            "the last clear position"
        );
        assert_eq!(
            clear_start(&c, clear, fwd, None),
            Some(clear),
            "a clear camera starts where it is"
        );
        let mut one = Colliders::default();
        one.add_box(Obb {
            centre: DVec3::new(0.0, 0.0, 100.0),
            rot: Quat::IDENTITY,
            half: Vec3::new(10.0, 50.0, 50.0),
        });
        let out = clear_start(&one, DVec3::new(2.0, 0.0, 100.0), fwd, None).expect("pushed out");
        assert!(out.x > 10.0 + CAMERA_RADIUS as f64 - 0.1, "{out:?}");
    }

    #[test]
    fn nlerp_takes_the_shorter_arc() {
        let a = Quat::IDENTITY;
        let b = Quat::from_axis_angle(Vec3::Z, 1.0);
        let neg = Quat::from_xyzw(-b.x, -b.y, -b.z, -b.w);
        let m = nlerp(a, neg, 0.5);
        let half = Quat::from_axis_angle(Vec3::Z, 0.5);
        assert!(
            (m.x - half.x).abs()
                + (m.y - half.y).abs()
                + (m.z - half.z).abs()
                + (m.w - half.w).abs()
                < 1e-5,
            "{m:?}"
        );
    }
}
