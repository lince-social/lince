//! Orbit, Fly and Walk in a standalone room (Workspace stage 023; R0479, R0481, D05.6).
//!
//! A [`Navigator`] drives one spatial camera (the Stage's own [`Camera`]) with one of three native
//! controllers, chosen explicitly — never by altitude or by what lies under the camera:
//! - **Fly** is the spatial view's flight (`camera::step`: the turn, the flight in the camera's
//!   axes and the wheel's dolly, the camera's 8-unit sphere sliding along the room's static
//!   geometry), at the room's declared speed and look rate. With the default settings it moves
//!   the camera exactly as the live controller does.
//! - **Orbit** turns the camera rigidly about the selected subject: a look drag, the turn keys and
//!   left/right and up/down change its heading and elevation, and its position goes round the
//!   subject by the same turn, so a camera looking at the subject keeps looking at it from the
//!   same distance. The wheel and forward/back change that distance by the flat zoom's step.
//! - **Walk** stands an upright capsule on the room's declared support, stage 032a's distance
//!   field: each step asks the span voxelisation for a walkable floor within a step up or down,
//!   then lowers the capsule onto the material there (`field::query::walk`). The eye stays at
//!   the room's declared height over the feet and the pitch within its declared horizon. The
//!   walker is query-only: it makes no Dynamics body, collider or island and wakes nothing (D05.6:
//!   no solver start).
//!
//! **Switching** keeps the camera's pose, the selected subject and the view; only entering Walk
//! moves the camera, down to the eye over its feet. Walk refuses to start, keeping the current
//! mode and saying why, where the room declares no support, where no walkable floor lies under
//! the camera, or where the capsule would overlap a wall (R0479: no teleport). While walking, a
//! support that goes away pauses the walk with its reason rather than letting the camera fall
//! (R0481). Losing the focus lets go of the input until it comes back, in the same mode with the
//! same subject and pose. Each switch keeps the viewpoint it left; [`Navigator::back`] returns to
//! it (and keeps the one it left in turn).
//!
//! Units: the camera's world units (100 a metre), z up; the support's field in metres, its axes
//! the world's, its origin at [`Support::origin`].
//!
//! **Observe and Follow** ([`observe`], stage 043) drive the same camera from a selected subject:
//! from its declared viewpoint or a bounds-based anchor in its frame, or behind it at a distance
//! its size gives; release returns to the view before, exactly.
//!
//! The fixture, a room with a doorway into a second room, is [`room`]. The content mounted in it,
//! used from inside it as the viewer approaches, is [`reach`] (stage 024).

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

/// Observe and Follow a selected object from a declared viewpoint or its bounds, and release
/// back to the view before (Workspace stage 043).
pub mod observe;
/// Content used from inside the room: readable panels take the pointer and the keys, distant and
/// hidden ones get no frame (Workspace stage 024).
pub mod reach;
pub mod room;

/// The status while the focus is away.
pub const FOCUS_LOST: &str = "Focus lost: navigation waits for it to come back.";
/// The status of a walk whose support went away.
pub const SUPPORT_MISSING: &str = "Walk paused: the room's support is missing here.";

/// Orbit's nearest and farthest distance from its subject, units.
pub const ORBIT_MIN: f64 = 20.0;
pub const ORBIT_MAX: f64 = DOLLY_REACH;
/// Forward/back in Orbit: wheel steps a second.
pub const ORBIT_KEY_STEPS_PER_S: f32 = 4.0;

/// The native controllers.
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

/// What a room declares to walk on: its support field, that field's collision products, and the
/// walking figure.
#[derive(Clone, Debug)]
pub struct Support {
    pub field: DistanceField,
    pub products: Products,
    /// Where the field's origin stands, world units (its axes are the world's).
    pub origin: DVec3,
    pub figure: Figure,
}

impl Support {
    /// A world position in the field's metres.
    pub fn metres(&self, p: DVec3) -> Vec3 {
        ((p - self.origin) * (1.0 / UNITS_PER_METRE)).as_vec3()
    }

    /// A field point in world units.
    pub fn units(&self, p: Vec3) -> DVec3 {
        self.origin + p.as_dvec3() * UNITS_PER_METRE
    }
}

/// Where a walking camera's eye is and how far it may look up or down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Horizon {
    /// The eye over the feet, metres.
    pub eye: f32,
    /// While walking the pitch stays within ± this many radians (at most the flight's limit), so
    /// the horizon stays in view.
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

/// A room's input settings, each held within its bounds ([`InputSettings::bounded`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputSettings {
    /// Flight speed, units per second.
    pub fly_speed: f64,
    /// Walking speed, metres per second.
    pub walk_speed: f32,
    /// A look drag's rate in every controller, radians per logical px.
    pub look_rate: f32,
}

impl Default for InputSettings {
    /// The live controller's flight and look, and a walking pace.
    fn default() -> InputSettings {
        InputSettings {
            fly_speed: FLY_UNITS_PER_S,
            walk_speed: 1.4,
            look_rate: LOOK_RAD_PER_PX,
        }
    }
}

impl InputSettings {
    /// The bounds of each setting.
    pub const FLY_SPEED: (f64, f64) = (25.0, 4_000.0);
    pub const WALK_SPEED: (f32, f32) = (0.2, 3.0);
    pub const LOOK_RATE: (f32, f32) = (0.001, 0.02);

    /// Each setting within its bounds; one that is not a number takes its default.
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

/// A standalone room as its navigation sees it: the static geometry Fly and Orbit slide along,
/// the support Walk stands on (`None`: the room declares none), its horizon and input settings.
#[derive(Clone, Debug, Default)]
pub struct Room {
    pub colliders: Colliders,
    pub support: Option<Support>,
    pub horizon: Horizon,
    pub input: InputSettings,
}

/// The selected subject: what Orbit turns about. Switching never changes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Subject {
    pub id: u64,
    /// Its centre, world units.
    pub at: DVec3,
}

/// Why a switch did not happen. The mode, the pose and the subject stay as they were.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Orbit with nothing selected.
    NoSubject,
    /// Walk in a room that declares no support.
    NoSupport,
    /// Walk where no walkable floor lies under the camera.
    NoFloor,
    /// Walk where the walker would overlap the room.
    Wall,
    /// Back with no previous viewpoint.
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

/// One camera's navigation in a room. It holds no physics: Fly and Orbit query the room's
/// colliders, Walk its support field.
#[derive(Clone, Debug)]
pub struct Navigator {
    mode: Mode,
    camera: Camera,
    subject: Option<Subject>,
    /// Walking: the feet, in the support's metres.
    feet: Option<Vec3>,
    /// The mode and camera the last switch (or return) left.
    previous: Option<(Mode, Camera)>,
    focused: bool,
    /// Where the camera's sphere was last clear.
    last_clear: Option<DVec3>,
    status: Option<&'static str>,
    moved: u64,
    stopped: u64,
    /// Observing or following a subject (stage 043): the navigation input is held meanwhile.
    looking: Option<observe::Looking>,
}

impl Navigator {
    /// Flying with `camera`, focused, nothing selected.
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

    /// Walking: where the feet stand, in the support's metres.
    pub fn feet(&self) -> Option<Vec3> {
        self.feet
    }

    /// The viewpoint [`Navigator::back`] returns to.
    pub fn previous(&self) -> Option<(Mode, Camera)> {
        self.previous
    }

    pub fn focused(&self) -> bool {
        self.focused
    }

    /// Why the last switch was refused, or why the last frame did not move as asked; `None`
    /// once a switch or a move succeeds.
    pub fn status(&self) -> Option<&'static str> {
        self.status
    }

    /// Frames that moved the camera.
    pub fn moved(&self) -> u64 {
        self.moved
    }

    /// Walking frames stopped by the support (a wall, no floor within a step).
    pub fn stopped(&self) -> u64 {
        self.stopped
    }

    /// Selects the subject Orbit turns about (the selection's, kept across switches).
    pub fn select(&mut self, subject: Option<Subject>) {
        self.subject = subject;
    }

    /// The focus came or went. Without it no input moves the camera; with it back, navigation
    /// goes on in the same mode, with the same subject, from the same pose.
    pub fn set_focus(&mut self, on: bool) {
        self.focused = on;
        if !on {
            self.status = Some(FOCUS_LOST);
        } else if self.status == Some(FOCUS_LOST) {
            self.status = None;
        }
    }

    /// Switches to `to`, keeping the pose and the subject (Walk: the camera goes to the eye over
    /// its feet, its heading kept, its pitch within the horizon). A refused switch changes
    /// nothing but the status.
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

    /// Returns to the viewpoint the last switch left: its mode and its camera exactly (Walk: the
    /// feet found again under it). The viewpoint left becomes the previous one.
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

    /// Whether `mode` may start at `camera`, and Walk's feet.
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
        // A controller chosen ends any observation; the camera stays where it is.
        self.looking = None;
        self.mode = mode;
        self.feet = feet;
        self.status = (!self.focused).then_some(FOCUS_LOST);
    }

    /// One frame of `input`, taken at the frame's presentation time `t_present` (the step is
    /// capped at 50 ms, as the live controller's); a look drag in device px at `px_per_logical`
    /// device px a logical px. Returns whether the camera moved.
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

    /// The live controller's flight at the room's speed.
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

    /// The camera's sphere from where it is towards `to`, sliding along the room; it stays where
    /// it is when no clear start exists.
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

    /// The camera turned rigidly about the subject, and its distance changed.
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

    /// The walker turned and stepped over the support.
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

/// Where a walker would stand under `camera`: on the floor of the open span the camera is in,
/// the capsule lowered onto it.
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

/// The eye over `feet`, world units.
fn eye(s: &Support, horizon: &Horizon, feet: Vec3) -> DVec3 {
    s.units(feet) + DVec3::Z * (horizon.eye as f64 * UNITS_PER_METRE)
}

/// `cam` standing at `feet`: at the eye, its heading kept, its pitch within the horizon.
fn walking_camera(cam: &Camera, s: &Support, horizon: &Horizon, feet: Vec3) -> Camera {
    let (yaw, pitch) = yaw_pitch(cam);
    let limit = horizon.pitch.clamp(0.0, PITCH_LIMIT);
    Camera {
        pos: eye(s, horizon, feet),
        orient: yaw_pitch_orient(yaw, pitch.clamp(-limit, limit)),
        ..*cam
    }
}
