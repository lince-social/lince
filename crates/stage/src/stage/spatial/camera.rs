use super::Spatial;
use crate::geom::{IRect, Rect};
use crate::host::Host;
use crate::input::camera::{SLIDE_OMEGA, Spring, WHEEL_STEP};
use crate::input::camera3d::CameraInput;
use crate::input::gesture::Mode;
use crate::shell::placements::{Row, pl_flags};
use crate::stage::Stage;
use crate::time::{Ns, now_ns};
use lince_wire::UiEvent;
use lince_wire::screen::{SpatialTravel, command};
use lince_world::camera::{Camera, yaw_pitch_orient};
use lince_world::collide::{CAMERA_RADIUS, Colliders, NO_CLEAR_POSITION};
use lince_world::field::UNITS_PER_METRE;
use lince_world::math::{DVec3, Quat, Vec3};

pub const FLY_UNITS_PER_S: f64 = 400.0;
pub const TURN_RAD_PER_S: f32 = 1.5;
pub const LOOK_RAD_PER_PX: f32 = 0.005;
pub const PITCH_LIMIT: f32 = 1.5;
pub const MAX_STEP_NS: Ns = 50_000_000;
pub const DOLLY_STEP: f64 = WHEEL_STEP;
pub(crate) const DOLLY_REACH: f64 = 100_000.0;
pub(crate) const DOLLY_DEFAULT: f64 = 1_000.0;
const DOLLY_MAX_STEPS: f32 = 16.0;
const DOCK_FILL: f64 = 0.8;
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

#[derive(Debug, Default)]
pub(crate) struct Controller {
    pub(super) travel: Option<(SpatialTravel, f64)>,
    anchor: Option<DVec3>,
    pub(super) settle: bool,
    last_clear: Option<DVec3>,
    clear_at: Option<(DVec3, u64)>,
    blocked: bool,
    follow: Option<Follow>,
    linear: DVec3,
    angular: DVec3,
    flight_since: Ns,
    vertical: f64,
    pub(crate) drive: DVec3,
    level_roll: bool,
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
    pub(super) fn accept_pose(&mut self) {
        self.settle = false;
        self.vertical = 0.;
        self.level_roll = false;
        self.last_clear = None;
        self.clear_at = None;
        self.blocked = false;
    }

    pub(super) fn coasting(&self) -> bool {
        self.vertical != 0.
            || self.drive != DVec3::ZERO
            || self.linear != DVec3::ZERO
            || self.angular != DVec3::ZERO
    }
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

#[derive(Clone, Copy, Debug)]
struct Follow {
    row: Row,
    to: (DVec3, Quat),
    depth: f64,
    pos: [Spring; 3],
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Step {
    pub orient: Quat,
    pub fly: DVec3,
    pub dolly: f32,
}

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

pub(crate) fn dolly(distance: f64, steps: f32) -> f64 {
    distance - distance * DOLLY_STEP.powf(steps as f64)
}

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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CameraProbe {
    pub camera: Option<Camera>,
    pub following: bool,
    pub calls: u64,
    pub worked: u64,
    pub moved: u64,
    pub slid: u64,
    pub blocked_starts: u64,
    pub ns_p50: u32,
    pub ns_p99: u32,
    pub ns_max: u64,
    pub picks: u64,
    pub pick_ns_last: u64,
    pub pick_ns_mean: u64,
    pub pick_ns_max: u64,
}

impl super::SpatialView {
    pub(in crate::stage) fn face_damage(
        &self,
        view: &crate::shell::view::View,
        pose: &lince_wire::Pose,
        half: [f32; 3],
        area: &Rect,
        pad: i32,
    ) -> IRect {
        let eye = super::navigate::reach::Eye {
            camera: self.camera,
            target: view.target,
            px_per_logical: view.px_per_logical,
        };
        let centre = DVec3::from_array(pose.pos);
        let rot = Quat::from_array(pose.rot);
        let mut r = IRect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for x in [area.x0, area.x1] {
            for y in [area.y0, area.y1] {
                let local = Vec3::new(x - half[0], y - half[1], 0.0) * pose.scale;
                let Some([u, v]) = eye.screen(centre + rot.rotate(local).as_dvec3()) else {
                    return view.target;
                };
                r.x0 = r.x0.min((u.floor() as i32).saturating_sub(pad));
                r.y0 = r.y0.min((v.floor() as i32).saturating_sub(pad));
                r.x1 = r.x1.max((u.ceil() as i32).saturating_add(pad));
                r.y1 = r.y1.max((v.ceil() as i32).saturating_add(pad));
            }
        }
        r.intersect(&view.target)
    }
}

fn floor_eye(c: Option<&Colliders>, p: DVec3) -> f64 {
    let height = c
        .and_then(|c| c.ground.as_ref())
        .map_or(0., |f| f.height(p.x, p.y));
    height + f64::from(super::navigate::Horizon::default().eye) * UNITS_PER_METRE
}

fn drive(velocity: &mut DVec3, requested: DVec3, dt: f64, rate: f64) -> DVec3 {
    if dt <= 0. {
        return DVec3::ZERO;
    }
    let target = requested / dt;
    let delta = target - *velocity;
    let duration = delta.length() / rate;
    let ramp = dt.min(duration);
    let end = if duration > dt {
        *velocity + delta * (dt / duration)
    } else {
        target
    };
    let step = (*velocity + end) * (0.5 * ramp) + end * (dt - ramp);
    *velocity = end;
    step
}

fn walk_motion(cam: &Camera, input: &CameraInput, dt: f32, speed: f64) -> DVec3 {
    let on = |b: u16| if input.held & b != 0 { 1. } else { 0. };
    let local = Vec3::new(on(RIGHT) - on(LEFT), 0., on(BACK) - on(FORWARD)).normalize_or_zero();
    let yaw = yaw_pitch(cam).0;
    let rate = f64::from(super::navigate::InputSettings::default().walk_speed) * UNITS_PER_METRE;
    yaw_pitch_orient(yaw, 0.).rotate(local).as_dvec3() * (rate * speed * f64::from(dt))
}

impl<H: Host> Stage<H> {
    pub(crate) fn toggle_flight(&mut self, view: u32) {
        let Some(sv) = self.spatial.view(view) else {
            return;
        };
        let (mode, speed) = sv.ctl.travel.unwrap_or((SpatialTravel::Fly, 1.));
        let next = match mode {
            SpatialTravel::Walk => SpatialTravel::Fly,
            SpatialTravel::Fly => SpatialTravel::Walk,
            SpatialTravel::Orbit => return,
        };
        self.spatial_travel(view, next, speed);
    }

    pub(crate) fn spatial_travel(&mut self, view: u32, mode: SpatialTravel, speed: f64) {
        if !speed.is_finite() {
            return;
        }
        let Some(sv) = self.spatial.view_mut(view) else {
            return;
        };
        let speed = speed.clamp(0.25, 4.);
        let switched = sv.ctl.travel.unwrap_or_default().0 != mode;
        if switched {
            sv.ctl.vertical = 0.;
        }
        sv.ctl.travel = Some((mode, speed));
        sv.ctl.anchor = None;
        sv.ctl.settle = true;
        sv.ctl.drive = DVec3::ZERO;
        sv.ctl.linear = DVec3::ZERO;
        sv.ctl.angular = DVec3::ZERO;
        sv.ctl.follow = None;
        sv.path = None;
        sv.last_move = now_ns();
        let o = self.shell.views[view as usize].output as usize;
        self.outputs[o].dirty = true;
        if switched && self.seat.camera3d.view == Some(view) {
            self.camera_keys_released();
        }
        self.send_ui(UiEvent::TravelChanged {
            workspace: self.shell.views[view as usize].workspace,
            mode,
            speed,
        });
    }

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
        let mut input = self.take_camera_input(vi, t_present);
        let local_input = self.seat.camera3d.view == Some(vi);
        let jump = local_input && std::mem::take(&mut self.seat.camera3d.jump);
        let fast = local_input && self.seat.camera3d.sprint;
        if input.held & bit(command::CAMERA_JUMP) != 0 {
            input.held |= UP;
        }
        let workspace = self.shell.views[vi as usize].workspace;
        let edit = self.workspace_mode(workspace) == Mode::Edit;
        if local_input {
            let mods = if input.held & FLY != 0 { self.seat.mods.0 } else { 0 };
            let factor = self.seat.camera3d.pace(t_present, mods);
            let ctl = &mut self.spatial.views[k].ctl;
            let (mode, before) = ctl.travel.unwrap_or((SpatialTravel::Fly, 1.));
            let speed = (before * factor).clamp(0.25, 4.);
            if speed != before && mode != SpatialTravel::Orbit {
                ctl.travel = Some((mode, speed));
                self.send_ui(UiEvent::TravelChanged { workspace, mode, speed });
            }
        }
        let Spatial {
            views,
            worlds,
            scale,
            ..
        } = &mut self.spatial;
        let sv = &mut views[k];
        let surface = scale
            .secondary
            .get(&vi)
            .or_else(|| scale.floors.get(&sv.world))
            .filter(|s| !s.samples.is_empty());
        if let Some(field) = surface {
            input.look = input.look.map(|p| p * field.sensitivity.clamp(0.25, 3.));
        }
        let pixel = self.seat.pos;
        let pointer = super::pick::ray(&sv.camera, self.shell.views[vi as usize].target, pixel)
            .1
            .as_dvec3();
        sv.ctl.calls += 1;
        if aspect.is_finite() && aspect > 0.0 && sv.camera.aspect != aspect {
            sv.camera.aspect = aspect;
            sv.last_move = now;
        }
        let any = jump || input.held != 0 || input.look != [0.0; 2] || input.wheel != 0.0;
        let since = if sv.ctl.flight_since == 0 || any {
            input.since.max(sv.ctl.flight_since)
        } else {
            sv.ctl.flight_since
        };
        sv.ctl.flight_since = t_present;
        let coasting = sv.ctl.coasting();
        let settle = std::mem::take(&mut sv.ctl.settle);
        if !any && !coasting && !sv.ctl.level_roll && !settle {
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
        let (mut mode, speed) = sv.ctl.travel.unwrap_or((SpatialTravel::Fly, 1.));
        let mut transitioned = false;
        if surface.is_some() && s.dolly != 0. && mode == SpatialTravel::Walk {
            mode = SpatialTravel::Fly;
            sv.ctl.travel = Some((mode, speed));
            sv.ctl.vertical = 0.;
            transitioned = true;
        }
        let scale_speed = surface.map_or(1., |field| {
            (1. + (cam.pos.z - super::surface::height(field, cam.pos)).max(0.) * 0.0006).min(1e7)
        });
        let base_speed = speed;
        let speed = if fast && mode != SpatialTravel::Orbit {
            speed * 3.
        } else {
            speed
        };
        let mut motion = match mode {
            SpatialTravel::Fly => {
                let mut direction = s.fly;
                if input.held & (UP | DOWN) != 0 {
                    let vertical = f64::from(u8::from(input.held & UP != 0))
                        - f64::from(u8::from(input.held & DOWN != 0));
                    let mut horizontal = input;
                    horizontal.held &= !(UP | DOWN);
                    direction = (step(&cam, &horizontal, dt, px_per_logical).fly
                        + DVec3::Z * (vertical * FLY_UNITS_PER_S * f64::from(dt)))
                    .normalize_or_zero()
                        * (FLY_UNITS_PER_S * f64::from(dt));
                }
                direction * (speed * scale_speed)
            }
            SpatialTravel::Walk => walk_motion(&cam, &input, dt, speed),
            SpatialTravel::Orbit => {
                if input.wheel != 0.
                    && let Some(field) = surface
                    && let Some(hit) = super::surface::intersect(field, previous.pos, pointer)
                {
                    sv.ctl.anchor = Some(hit);
                }
                let anchor = *sv.ctl.anchor.get_or_insert_with(|| {
                    if let Some(field) = surface
                        && let Some(hit) = super::surface::intersect(
                            field,
                            previous.pos,
                            previous.forward().as_dvec3(),
                        )
                    {
                        return hit;
                    }
                    let fwd = previous.forward();
                    let depth = colliders
                        .and_then(|c| c.ray(previous.pos, fwd, DOLLY_REACH))
                        .unwrap_or(DOLLY_DEFAULT)
                        .max(super::navigate::ORBIT_MIN);
                    previous.pos + fwd.as_dvec3() * depth
                });
                let (to, orient) = super::navigate::orbit_target(
                    previous,
                    anchor,
                    &input,
                    dt * speed as f32,
                    px_per_logical,
                );
                cam.orient = orient;
                to - cam.pos
            }
        };
        if mode != SpatialTravel::Orbit && sv.ctl.travel.is_some() {
            let z = motion.z;
            motion.z = 0.;
            let rate = if motion == DVec3::ZERO { 7500. } else { 4800. };
            let scale = if mode == SpatialTravel::Fly {
                scale_speed
            } else {
                1.
            };
            motion = drive(
                &mut sv.ctl.drive,
                motion,
                f64::from(dt),
                rate * scale * speed,
            );
            motion.z = z;
        } else {
            sv.ctl.drive = DVec3::ZERO;
        }
        motion += linear * f64::from(dt);
        if s.dolly != 0.0 && mode == SpatialTravel::Fly {
            if let Some(field) = surface {
                let height = (cam.pos.z - super::surface::height(field, cam.pos)).max(25.);
                let hit = super::surface::intersect(field, cam.pos, pointer);
                let ray = hit.map_or(pointer * height * 2., |p| p - cam.pos);
                motion += ray * (1. - DOLLY_STEP.powf(s.dolly as f64));
                if s.dolly > 0. && ray.z >= -height * 0.2 {
                    motion.z = height * (DOLLY_STEP.powf(s.dolly as f64) - 1.);
                }
            } else {
                let fwd = cam.forward();
                let ahead = colliders
                    .and_then(|c| c.ray(cam.pos, fwd, DOLLY_REACH))
                    .unwrap_or(DOLLY_DEFAULT);
                motion += fwd.as_dvec3() * dolly(ahead, s.dolly);
            }
        }
        if mode == SpatialTravel::Walk && !edit {
            let eye = |p| {
                surface.map_or_else(
                    || floor_eye(colliders, p),
                    |f| super::surface::height(f, p) + 168.,
                )
            };
            let current = eye(cam.pos);
            let mut floor = eye(cam.pos + motion);
            if floor - current > motion.x.hypot(motion.y).max(0.35 * UNITS_PER_METRE) {
                motion = DVec3::ZERO;
                sv.ctl.drive = DVec3::ZERO;
                floor = current;
            }
            let dt = f64::from(dt);
            if jump && cam.pos.z <= current + 0.01 && sv.ctl.vertical == 0. {
                sv.ctl.vertical = 4.3 * UNITS_PER_METRE;
            }
            let g = 9.81 * UNITS_PER_METRE;
            let height = cam.pos.z + (sv.ctl.vertical - 0.5 * g * dt) * dt;
            if height <= floor {
                sv.ctl.vertical = 0.;
                motion.z = floor - cam.pos.z;
            } else {
                sv.ctl.vertical -= g * dt;
                motion.z = height - cam.pos.z;
            }
        }
        if let Some(field) = surface
            && mode != SpatialTravel::Walk
            && !edit
        {
            let clearance = if mode == SpatialTravel::Fly {
                168.
            } else {
                12.
            };
            motion.z = motion
                .z
                .max(super::surface::height(field, cam.pos + motion) + clearance - cam.pos.z);
        }
        if let Some(field) = surface
            && !edit
            && !field.volumes.is_empty()
        {
            let allowed = super::surface::sweep(field, cam.pos, motion);
            if allowed.z < motion.z {
                sv.ctl.vertical = 0.;
            }
            motion = allowed;
        }
        if loading && !edit {
            cam.pos = previous.pos;
            sv.ctl.drive = DVec3::ZERO;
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
            sv.ctl.drive = DVec3::ZERO;
            sv.ctl.vertical = 0.;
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
            self.set_workspace_edit_mode(workspace, true);
            self.send_ui(UiEvent::CommandRefused {
                command: cmd,
                reason: NO_CLEAR_POSITION.into(),
            });
        }
        if transitioned {
            self.send_ui(UiEvent::TravelChanged {
                workspace,
                mode,
                speed: base_speed,
            });
        }
        if !edit
            && let Some((effect, destination)) =
                self.player_area_entry(workspace, previous.pos, cam.pos)
        {
            if let Some(lince_wire::cards::AreaDestination::Hosted(target)) = effect.destination {
                self.send_ui(UiEvent::VisitWorkspace { workspace, target });
            }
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

    pub(crate) fn player_area_jumps_due(&mut self) -> bool {
        let jumps = std::mem::take(&mut self.spatial.area_jumps);
        let mut changed = false;
        for jump in jumps {
            if self.shell.views.get(jump.view as usize).is_some_and(|v| v.workspace == jump.from)
                && self.is_spatial(jump.view)
            {
                changed |= self.apply_area_jump(jump);
            }
        }
        changed
    }

    pub fn enter_door(
        &mut self,
        view: u32,
        from: u8,
        to: u8,
        pose: lince_wire::scale::SurfacePose,
    ) -> bool {
        if !pose.position.iter().all(|a| a.is_finite())
            || !pose.rotation.iter().all(|a| a.is_finite())
            || !(0.001..std::f32::consts::PI).contains(&pose.fov)
            || self
                .shell
                .views
                .get(view as usize)
                .is_none_or(|v| v.workspace != from)
        {
            return false;
        }
        let Some(mut camera) = self.workspace_spatial_camera(to) else {
            return false;
        };
        camera.pos = DVec3::from_array(pose.position);
        camera.orient = Quat::from_array(pose.rotation).normalize();
        camera.fov_y = pose.fov;
        let mut drive = DVec3::ZERO;
        let (linear, angular) = self
            .spatial
            .view(view)
            .map_or((DVec3::ZERO, DVec3::ZERO), |sv| {
                let q = camera.orient * sv.camera.orient.conjugate();
                drive = q.rotate_d(sv.ctl.drive);
                (q.rotate_d(sv.ctl.linear), q.rotate_d(sv.ctl.angular))
            });
        let input = (self.seat.camera3d.view == Some(view) && from != to)
            .then(|| std::mem::take(&mut self.seat.camera3d));
        let entered = self.apply_area_jump(AreaJump {
            view,
            from,
            to,
            camera,
            linear,
            angular,
            level_roll: false,
        });
        if entered {
            self.spatial_travel(view, pose.travel, pose.speed);
            if let Some(sv) = self.spatial.view_mut(view) {
                sv.ctl.accept_pose();
                sv.ctl.drive = drive;
                sv.ctl.linear = linear;
                sv.ctl.angular = angular;
            }
        }
        if let Some(mut input) = input {
            if entered {
                input.looking = false;
                input.look = [0.; 2];
                input.wheel = 0.;
                input.jump = false;
                input.since = now_ns();
            }
            self.seat.camera3d = input;
        }
        entered
    }

    pub fn enter_workspace_at(
        &mut self,
        view: u32,
        from: u8,
        to: u8,
        position: [f64; 3],
    ) -> bool {
        if !position.into_iter().all(f64::is_finite)
            || self.shell.views.get(view as usize).is_none_or(|v| v.workspace != from)
        {
            return false;
        }
        let Some(mut camera) = self.workspace_spatial_camera(to) else {
            if !self.set_view_workspace(view, to) {
                return false;
            }
            self.set_camera(view, [position[0], position[1]], 1.);
            return true;
        };
        camera.pos = DVec3::from_array(position);
        self.apply_area_jump(AreaJump {
            view,
            from,
            to,
            camera,
            linear: DVec3::ZERO,
            angular: DVec3::ZERO,
            level_roll: false,
        })
    }

    fn apply_area_jump(&mut self, jump: AreaJump) -> bool {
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
                return false;
            };
            camera.pos = centre;
        }
        if jump.to != jump.from && !self.set_view_workspace(jump.view, jump.to) {
            return false;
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
        true
    }

    pub(crate) fn spatial_may_leave_edit(&mut self, workspace: u8) -> bool {
        let now = now_ns();
        let mut stuck = false;
        let mut moved: Vec<u32> = Vec::new();
        let Spatial { views, worlds, .. } = &mut self.spatial;
        for sv in views.iter_mut() {
            if self.shell.views[sv.view as usize].workspace != workspace {
                continue;
            }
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
    fn walking_projects_held_input_to_the_ground_and_follows_topology() {
        let camera = cam(0., 1.);
        let motion = walk_motion(&camera, &input(FORWARD | UP, [0.; 2], 0.), 1., 1.);
        assert!(close(motion, DVec3::new(0., -345., 0.), 1e-4));
        let diagonal = walk_motion(&camera, &input(FORWARD | RIGHT, [0.; 2], 0.), 1., 3.);
        assert!((diagonal.length() - 1035.).abs() < 0.001);
        assert!(diagonal.x > 0. && diagonal.y < 0. && diagonal.z.abs() < 1e-4);
        let mut ground = lince_world::terrain::Field::default();
        ground.effects.push(lince_world::terrain::Effect::preset(
            lince_world::terrain::Preset::Hill,
            [0.; 2],
            73.,
            [100.; 2],
        ));
        let world = Colliders {
            ground: Some(ground),
            ..Default::default()
        };
        assert!((floor_eye(Some(&world), camera.pos) - 233.).abs() < 1e-4);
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
    fn acceleration_and_release_do_not_depend_on_refresh_rate() {
        for hz in [20, 30, 60, 90, 144] {
            let dt = 1. / f64::from(hz);
            let mut v = DVec3::ZERO;
            let mut p = DVec3::ZERO;
            for _ in 0..hz {
                p += drive(&mut v, DVec3::X * (345. * dt), dt, 4800.);
            }
            for _ in 0..hz {
                p += drive(&mut v, DVec3::ZERO, dt, 7500.);
            }
            assert_eq!(v, DVec3::ZERO);
            assert!((p.x - (345. - 0.5 * 345. * 345. * (1. / 4800. - 1. / 7500.))).abs() < 1e-6);
        }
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
