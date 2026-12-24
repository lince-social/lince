use super::camera::{
    BACK, DOLLY_DEFAULT, DOLLY_REACH, DOLLY_STEP, DOWN, FLY_UNITS_PER_S, FORWARD, LEFT,
    LOOK_RAD_PER_PX, MAX_STEP_NS, PITCH_LIMIT, RIGHT, TURN_DOWN, TURN_LEFT, TURN_RAD_PER_S,
    TURN_RIGHT, TURN_UP, UP, clear_start, dolly, step, yaw_pitch,
};
use crate::input::camera3d::CameraInput;
use crate::time::Ns;
use lince_world::camera::{Camera, yaw_pitch_orient};
use lince_world::collide::{CAMERA_RADIUS, Colliders, NO_CLEAR_POSITION};
use lince_world::field::extract::Products;
use lince_world::field::query::{Figure, Route, drop_figure, walk};
use lince_world::field::{DistanceField, UNITS_PER_METRE};
use lince_world::math::{DVec3, Vec3};

pub mod observe;
pub mod reach;
pub mod room;

pub const FOCUS_LOST: &str = "Focus lost: navigation waits for it to come back.";
pub const SUPPORT_MISSING: &str = "Walk paused: the room's support is missing here.";

pub const ORBIT_MIN: f64 = 20.0;
pub const ORBIT_MAX: f64 = DOLLY_REACH;
pub const ORBIT_KEY_STEPS_PER_S: f32 = 4.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    Orbit,
    #[default]
    Fly,
    Walk,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Orbit => "Orbit",
            Mode::Fly => "Fly",
            Mode::Walk => "Walk",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Support {
    pub field: DistanceField,
    pub products: Products,
    pub origin: DVec3,
    pub figure: Figure,
}

impl Support {
    pub fn metres(&self, p: DVec3) -> Vec3 {
        ((p - self.origin) * (1.0 / UNITS_PER_METRE)).as_vec3()
    }

    pub fn units(&self, p: Vec3) -> DVec3 {
        self.origin + p.as_dvec3() * UNITS_PER_METRE
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Horizon {
    pub eye: f32,
    pub pitch: f32,
}

impl Default for Horizon {
    fn default() -> Horizon {
        Horizon {
            eye: 1.6,
            pitch: 1.2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputSettings {
    pub fly_speed: f64,
    pub walk_speed: f32,
    pub look_rate: f32,
}

impl Default for InputSettings {
    fn default() -> InputSettings {
        InputSettings {
            fly_speed: FLY_UNITS_PER_S,
            walk_speed: 1.4,
            look_rate: LOOK_RAD_PER_PX,
        }
    }
}

impl InputSettings {
    pub const FLY_SPEED: (f64, f64) = (25.0, 4_000.0);
    pub const WALK_SPEED: (f32, f32) = (0.2, 3.0);
    pub const LOOK_RATE: (f32, f32) = (0.001, 0.02);

    pub fn bounded(self) -> InputSettings {
        let d = InputSettings::default();
        let (f, w, l) = (Self::FLY_SPEED, Self::WALK_SPEED, Self::LOOK_RATE);
        InputSettings {
            fly_speed: if self.fly_speed.is_nan() {
                d.fly_speed
            } else {
                self.fly_speed.clamp(f.0, f.1)
            },
            walk_speed: if self.walk_speed.is_nan() {
                d.walk_speed
            } else {
                self.walk_speed.clamp(w.0, w.1)
            },
            look_rate: if self.look_rate.is_nan() {
                d.look_rate
            } else {
                self.look_rate.clamp(l.0, l.1)
            },
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Room {
    pub colliders: Colliders,
    pub support: Option<Support>,
    pub horizon: Horizon,
    pub input: InputSettings,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Subject {
    pub id: u64,
    pub at: DVec3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NoSubject,
    NoSupport,
    NoFloor,
    Wall,
    NoPrevious,
}

impl Refusal {
    pub fn reason(self) -> &'static str {
        match self {
            Refusal::NoSubject => "Orbit needs a selected subject: select an item first.",
            Refusal::NoSupport => "Walk needs support: this room declares none.",
            Refusal::NoFloor => "Walk needs a walkable floor under the camera.",
            Refusal::Wall => "Walk cannot start here: the walker would overlap a wall.",
            Refusal::NoPrevious => "There is no previous viewpoint to return to.",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Navigator {
    mode: Mode,
    camera: Camera,
    subject: Option<Subject>,
    feet: Option<Vec3>,
    previous: Option<(Mode, Camera)>,
    focused: bool,
    last_clear: Option<DVec3>,
    status: Option<&'static str>,
    moved: u64,
    stopped: u64,
    looking: Option<observe::Looking>,
}

impl Navigator {
    pub fn new(camera: Camera) -> Navigator {
        Navigator {
            mode: Mode::Fly,
            camera,
            subject: None,
            feet: None,
            previous: None,
            focused: true,
            last_clear: None,
            status: None,
            moved: 0,
            stopped: 0,
            looking: None,
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn camera(&self) -> Camera {
        self.camera
    }

    pub fn subject(&self) -> Option<Subject> {
        self.subject
    }

    pub fn feet(&self) -> Option<Vec3> {
        self.feet
    }

    pub fn previous(&self) -> Option<(Mode, Camera)> {
        self.previous
    }

    pub fn focused(&self) -> bool {
        self.focused
    }

    pub fn status(&self) -> Option<&'static str> {
        self.status
    }

    pub fn moved(&self) -> u64 {
        self.moved
    }

    pub fn stopped(&self) -> u64 {
        self.stopped
    }

    pub fn select(&mut self, subject: Option<Subject>) {
        self.subject = subject;
    }

    pub fn set_focus(&mut self, on: bool) {
        self.focused = on;
        if !on {
            self.status = Some(FOCUS_LOST);
        } else if self.status == Some(FOCUS_LOST) {
            self.status = None;
        }
    }

    pub fn switch(&mut self, room: &Room, to: Mode) -> Result<(), Refusal> {
        if to == self.mode {
            return Ok(());
        }
        let feet = match self.admit(room, to, &self.camera) {
            Ok(feet) => feet,
            Err(r) => return Err(self.refuse(r)),
        };
        self.previous = Some((self.mode, self.camera));
        if let (Some(f), Some(s)) = (feet, room.support.as_ref()) {
            self.camera = walking_camera(&self.camera, s, &room.horizon, f);
        }
        self.enter(to, feet);
        Ok(())
    }

    pub fn back(&mut self, room: &Room) -> Result<(), Refusal> {
        let Some((mode, camera)) = self.previous else {
            return Err(self.refuse(Refusal::NoPrevious));
        };
        let feet = match self.admit(room, mode, &camera) {
            Ok(feet) => feet,
            Err(r) => return Err(self.refuse(r)),
        };
        self.previous = Some((self.mode, self.camera));
        self.camera = camera;
        self.enter(mode, feet);
        Ok(())
    }

    fn admit(&self, room: &Room, mode: Mode, camera: &Camera) -> Result<Option<Vec3>, Refusal> {
        match mode {
            Mode::Orbit if self.subject.is_none() => Err(Refusal::NoSubject),
            Mode::Walk => stand(room, camera).map(Some),
            Mode::Orbit | Mode::Fly => Ok(None),
        }
    }

    fn refuse(&mut self, r: Refusal) -> Refusal {
        self.status = Some(r.reason());
        r
    }

    fn enter(&mut self, mode: Mode, feet: Option<Vec3>) {
        self.looking = None;
        self.mode = mode;
        self.feet = feet;
        self.status = (!self.focused).then_some(FOCUS_LOST);
    }

    pub fn frame(
        &mut self,
        room: &Room,
        input: &CameraInput,
        t_present: Ns,
        px_per_logical: f32,
    ) -> bool {
        if !self.focused || self.looking.is_some() {
            return false;
        }
        if input.held == 0 && input.look == [0.0; 2] && input.wheel == 0.0 {
            return false;
        }
        let dt = (t_present.saturating_sub(input.since).min(MAX_STEP_NS) as f64 * 1e-9) as f32;
        let ppl = px_per_logical.max(1e-3);
        let set = room.input.bounded();
        let k = set.look_rate / LOOK_RAD_PER_PX;
        let input = CameraInput {
            look: [input.look[0] * k, input.look[1] * k],
            ..*input
        };
        let before = self.camera;
        match self.mode {
            Mode::Fly => self.fly_frame(room, &input, dt, ppl, set.fly_speed),
            Mode::Orbit => self.orbit_frame(room, &input, dt, ppl),
            Mode::Walk => self.walk_frame(room, &input, dt, ppl, set.walk_speed),
        }
        let moved = self.camera != before;
        if moved {
            self.moved = self.moved.saturating_add(1);
        }
        moved
    }

    fn fly_frame(&mut self, room: &Room, input: &CameraInput, dt: f32, ppl: f32, speed: f64) {
        let s = step(&self.camera, input, dt, ppl);
        let c = &room.colliders;
        let mut cam = self.camera;
        cam.orient = s.orient;
        let mut motion = s.fly * (speed / FLY_UNITS_PER_S);
        if s.dolly != 0.0 {
            let fwd = cam.forward();
            let ahead = c.ray(cam.pos, fwd, DOLLY_REACH).unwrap_or(DOLLY_DEFAULT);
            motion += fwd.as_dvec3() * dolly(ahead, s.dolly);
        }
        if motion != DVec3::ZERO {
            cam.pos = self.slide(c, &cam, cam.pos + motion);
        }
        self.camera = cam;
    }

    fn slide(&mut self, c: &Colliders, cam: &Camera, to: DVec3) -> DVec3 {
        match clear_start(c, cam.pos, cam.forward(), self.last_clear) {
            Some(start) => {
                let (at, _) = c.slide_clear(start, to - start, CAMERA_RADIUS);
                self.last_clear = Some(at);
                self.status = None;
                at
            }
            None => {
                self.status = Some(NO_CLEAR_POSITION);
                cam.pos
            }
        }
    }

    fn orbit_frame(&mut self, room: &Room, input: &CameraInput, dt: f32, ppl: f32) {
        let Some(subject) = self.subject else {
            self.status = Some(Refusal::NoSubject.reason());
            return;
        };
        let held = input.held;
        let on = |b: u16| if held & b != 0 { 1.0f32 } else { 0.0 };
        let cam = self.camera;
        let (yaw0, pitch0) = yaw_pitch(&cam);
        let yaw = yaw0
            + input.look[0] / ppl * LOOK_RAD_PER_PX
            + (on(TURN_RIGHT) + on(RIGHT) - on(TURN_LEFT) - on(LEFT)) * TURN_RAD_PER_S * dt;
        let pitch = pitch0 - input.look[1] / ppl * LOOK_RAD_PER_PX
            + (on(TURN_UP) + on(UP) - on(TURN_DOWN) - on(DOWN)) * TURN_RAD_PER_S * dt;
        let pitch = pitch.clamp((-PITCH_LIMIT).min(pitch0), PITCH_LIMIT.max(pitch0));
        let orient = if yaw != yaw0 || pitch != pitch0 {
            yaw_pitch_orient(yaw, pitch)
        } else {
            cam.orient
        };
        let offset = if orient != cam.orient {
            (orient * cam.orient.conjugate())
                .normalize()
                .rotate_d(cam.pos - subject.at)
        } else {
            cam.pos - subject.at
        };
        let wheel = if input.wheel.is_finite() {
            input.wheel.clamp(-16.0, 16.0)
        } else {
            0.0
        };
        let steps = wheel + (on(BACK) - on(FORWARD)) * ORBIT_KEY_STEPS_PER_S * dt;
        let dist = offset.length();
        let offset = if dist > 1e-9 && steps != 0.0 {
            let want = (dist * DOLLY_STEP.powf(steps as f64)).clamp(ORBIT_MIN, ORBIT_MAX);
            offset * (want / dist)
        } else {
            offset
        };
        let to = subject.at + offset;
        let pos = if (to - cam.pos).length_squared() > 0.0 {
            self.slide(&room.colliders, &cam, to)
        } else {
            cam.pos
        };
        self.camera = Camera { pos, orient, ..cam };
    }

    fn walk_frame(&mut self, room: &Room, input: &CameraInput, dt: f32, ppl: f32, speed: f32) {
        let held = input.held;
        let on = |b: u16| if held & b != 0 { 1.0f32 } else { 0.0 };
        let limit = room.horizon.pitch.clamp(0.0, PITCH_LIMIT);
        let (yaw0, pitch0) = yaw_pitch(&self.camera);
        let yaw = yaw0
            + input.look[0] / ppl * LOOK_RAD_PER_PX
            + (on(TURN_RIGHT) - on(TURN_LEFT)) * TURN_RAD_PER_S * dt;
        let pitch = pitch0 - input.look[1] / ppl * LOOK_RAD_PER_PX
            + (on(TURN_UP) - on(TURN_DOWN)) * TURN_RAD_PER_S * dt;
        let pitch = pitch.clamp((-limit).min(pitch0), limit.max(pitch0));
        if yaw != yaw0 || pitch != pitch0 {
            self.camera.orient = yaw_pitch_orient(yaw, pitch);
        }
        let (Some(feet), Some(s)) = (self.feet, room.support.as_ref()) else {
            self.status = Some(SUPPORT_MISSING);
            return;
        };
        let (sy, cy) = yaw.sin_cos();
        let ahead = Vec3::new(sy, -cy, 0.0);
        let right = Vec3::new(cy, sy, 0.0);
        let d = (ahead * (on(FORWARD) - on(BACK)) + right * (on(RIGHT) - on(LEFT)))
            .normalize_or_zero()
            * (speed * dt);
        if d == Vec3::ZERO {
            return;
        }
        let to = feet + d;
        let route = Route {
            from: [feet.x, feet.y],
            to: [to.x, to.y],
            start_z: feet.z,
            stride: s.field.sample().min(d.length()).max(1e-4),
            fall: s.figure.step,
        };
        let w = walk(&s.field, &s.products, &s.figure, &route);
        if let Some(rest) = w.path.last() {
            self.feet = Some(rest.feet);
            self.camera.pos = eye(s, &room.horizon, rest.feet);
        }
        match w.blocked {
            Some(why) => {
                self.stopped = self.stopped.saturating_add(1);
                self.status = Some(why);
            }
            None => self.status = None,
        }
    }
}

fn stand(room: &Room, camera: &Camera) -> Result<Vec3, Refusal> {
    let s = room.support.as_ref().ok_or(Refusal::NoSupport)?;
    let p = s.metres(camera.pos);
    let spans = s.field.walkable(p.x, p.y, &s.figure);
    let span = spans
        .iter()
        .find(|sp| sp.floor <= p.z && p.z < sp.ceiling)
        .ok_or(Refusal::NoFloor)?;
    let top = (span.floor + s.figure.step)
        .min(span.ceiling - s.figure.height)
        .max(span.floor);
    let fall = top - span.floor + s.figure.step;
    drop_figure(
        &s.field,
        &s.products,
        &s.figure,
        Vec3::new(p.x, p.y, top),
        fall,
    )
    .map(|rest| rest.feet)
    .ok_or(Refusal::Wall)
}

fn eye(s: &Support, horizon: &Horizon, feet: Vec3) -> DVec3 {
    s.units(feet) + DVec3::Z * (horizon.eye as f64 * UNITS_PER_METRE)
}

fn walking_camera(cam: &Camera, s: &Support, horizon: &Horizon, feet: Vec3) -> Camera {
    let (yaw, pitch) = yaw_pitch(cam);
    let limit = horizon.pitch.clamp(0.0, PITCH_LIMIT);
    Camera {
        pos: eye(s, horizon, feet),
        orient: yaw_pitch_orient(yaw, pitch.clamp(-limit, limit)),
        ..*cam
    }
}
