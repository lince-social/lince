//! Observe and Follow on ordinary selections (Workspace stage 043; EXP.T01, EXP.T02, DEX.5).
//!
//! A selected subject ([`Observed`]) is any object: its bounds in its own frame, and an authored
//! viewpoint when it declares one. Nothing is inferred from its name; no character, rig or body
//! is needed. The [`Navigator`] then drives its one camera from the subject:
//!
//! - **Observe** looks out from the subject: from its declared viewpoint, or else from the
//!   bounds-based anchor ([`anchor`]): the centre of the top of its bounds, [`ABOVE`] units over
//!   it, looking along the subject's own −Y and level in its frame (the Stage's heading 0).
//! - **Follow** stands behind the subject (its +Y side) and above it, at [`FOLLOW_RADII`] bounding
//!   radii (within [`FOLLOW_NEAR`] and [`FOLLOW_FAR`]), looking at its centre: a useful distance
//!   at the subject's scale.
//!
//! Either keeps its anchor **object-relative** (the camera turns with the subject) or
//! **world-relative** (the offset and the orientation taken when looking began stay fixed in the
//! world; the camera only moves with the subject). Each frame the host gives the subject's
//! current pose ([`Sighting::At`]), read from wherever it moves (a simulation, a moving frame): the
//! navigator reads it and never writes it, so looking changes no accepted byte (DEX.5). The same
//! pose twice moves nothing: an observed subject at rest asks for no frame. A subject that goes
//! ([`Sighting::Gone`]) or whose access is withdrawn ([`Sighting::Denied`]) holds the view where it
//! was and says why; [`Navigator::release`] returns to the view before looking began, exactly,
//! in the mode it was in. While looking the navigation input is held.
//!
//! Units: world units (100 a metre), z up. The fixture: [`moving_box`] going round [`circuit`],
//! and [`lamp`] with a declared viewpoint, in stage 023's first room.

use super::{FOCUS_LOST, Mode, Navigator};
use lince_world::camera::{Camera, yaw_pitch_orient};
use lince_world::math::{DVec3, Quat, Vec3};

/// The status after the subject went.
pub const SUBJECT_GONE: &str =
    "The subject is gone: the view holds where it was; release to return.";
/// The status after access to the subject was withdrawn.
pub const ACCESS_LOST: &str =
    "Access to the subject was withdrawn: the view holds where it was; release to return.";
/// How far above the top of a subject's bounds the fallback anchor stands, units.
pub const ABOVE: f64 = 10.0;
/// Follow's distance in bounding radii, and its bounds, units.
pub const FOLLOW_RADII: f64 = 4.0;
pub const FOLLOW_NEAR: f64 = 60.0;
pub const FOLLOW_FAR: f64 = 4_000.0;
/// Follow's height over the subject's centre, as a share of its distance behind it.
pub const FOLLOW_RISE: f64 = 0.35;
/// The largest half extent a subject may declare, units.
const MAX_HALF: f32 = 1.0e7;

/// An authored viewpoint: a position in the subject's frame (units) and a heading and elevation
/// in that frame, as `Camera::from_yaw_pitch` counts them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewpoint {
    pub at: DVec3,
    pub yaw: f32,
    pub pitch: f32,
}

/// A selected subject as observation sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observed {
    /// Its occurrence's identity.
    pub id: u64,
    /// Its bounds' half extents in its own frame, units, about its origin.
    pub half: Vec3,
    pub viewpoint: Option<Viewpoint>,
}

impl Observed {
    /// The radius of its bounding sphere, units.
    pub fn radius(&self) -> f64 {
        self.half.as_dvec3().length()
    }

    fn valid(&self) -> bool {
        let half = [self.half.x, self.half.y, self.half.z];
        half.iter()
            .all(|h| h.is_finite() && *h > 0.0 && *h <= MAX_HALF)
            && self
                .viewpoint
                .is_none_or(|v| v.at.is_finite() && v.yaw.is_finite() && v.pitch.is_finite())
    }
}

/// Observe looks out from the subject; Follow looks at it from behind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Observe,
    Follow,
}

impl Look {
    pub fn name(self) -> &'static str {
        match self {
            Look::Observe => "Observe",
            Look::Follow => "Follow",
        }
    }
}

/// Whether the camera turns with the subject.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
    Object,
    World,
}

impl Orientation {
    pub fn name(self) -> &'static str {
        match self {
            Orientation::Object => "object-relative",
            Orientation::World => "world-relative",
        }
    }
}

/// Where a subject stands now: its origin (units) and its rotation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SubjectPose {
    pub pos: DVec3,
    pub rot: Quat,
}

impl SubjectPose {
    fn valid(&self) -> bool {
        let r = self.rot;
        self.pos.is_finite()
            && [r.x, r.y, r.z, r.w].iter().all(|v| v.is_finite())
            && (r.length() - 1.0).abs() < 1e-3
    }
}

/// What the host saw of the subject this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sighting {
    At(SubjectPose),
    /// It was removed, or is no longer resolved.
    Gone,
    /// The participant may no longer read it.
    Denied,
}

/// Where an anchor came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The subject's authored viewpoint.
    Declared,
    /// The top of its bounds.
    Bounds,
    /// Behind and above it, by its size.
    Follow,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::Declared => "its declared viewpoint",
            Source::Bounds => "the top of its bounds",
            Source::Follow => "behind and above it",
        }
    }
}

/// The camera's place in the subject's frame: its position (units) and orientation (camera axes
/// in the subject's frame). Inspectable: it is what the view is built from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub at: DVec3,
    pub orient: Quat,
    pub source: Source,
}

/// The anchor `how` takes on `subject`.
pub fn anchor(subject: &Observed, how: Look) -> Anchor {
    match (how, subject.viewpoint) {
        (Look::Observe, Some(v)) => Anchor {
            at: v.at,
            orient: yaw_pitch_orient(v.yaw, v.pitch),
            source: Source::Declared,
        },
        (Look::Observe, None) => Anchor {
            at: DVec3::new(0.0, 0.0, f64::from(subject.half.z) + ABOVE),
            orient: yaw_pitch_orient(0.0, 0.0),
            source: Source::Bounds,
        },
        (Look::Follow, _) => {
            let d = (subject.radius() * FOLLOW_RADII).clamp(FOLLOW_NEAR, FOLLOW_FAR);
            let at = DVec3::new(0.0, d, d * FOLLOW_RISE);
            // Towards the subject's centre, its origin.
            let to = -at;
            let flat = (to.x * to.x + to.y * to.y).sqrt();
            Anchor {
                at,
                orient: yaw_pitch_orient(to.x.atan2(-to.y) as f32, to.z.atan2(flat) as f32),
                source: Source::Follow,
            }
        }
    }
}

/// Why the subject is no longer tracked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loss {
    Gone,
    Denied,
}

/// An observation under way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Looking {
    pub subject: u64,
    pub how: Look,
    pub orientation: Orientation,
    pub anchor: Anchor,
    /// The subject's last pose read.
    pub last: SubjectPose,
    pub lost: Option<Loss>,
    /// World-relative: the camera's offset from the subject and its orientation, from when
    /// looking began.
    world: (DVec3, Quat),
    /// The view to return to: the mode, the camera and Walk's feet.
    before: (Mode, Camera, Option<Vec3>),
}

/// Why an observation did not start or end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookRefusal {
    /// The subject's bounds or viewpoint are not finite and positive.
    NoBounds,
    /// The subject's pose is not finite or its rotation not a unit.
    NoPose,
    /// Release with nothing observed.
    NotLooking,
}

impl LookRefusal {
    pub fn reason(self) -> &'static str {
        match self {
            LookRefusal::NoBounds => "The subject has no usable bounds or viewpoint.",
            LookRefusal::NoPose => "The subject's pose cannot be read.",
            LookRefusal::NotLooking => "Nothing is observed or followed.",
        }
    }
}

/// The camera `l` puts at subject pose `p`.
fn view(cam: &Camera, l: &Looking, p: SubjectPose) -> Camera {
    let (pos, orient) = match l.orientation {
        Orientation::Object => (
            p.pos + p.rot.rotate_d(l.anchor.at),
            (p.rot * l.anchor.orient).normalize(),
        ),
        Orientation::World => (p.pos + l.world.0, l.world.1),
    };
    Camera {
        pos,
        orient,
        ..*cam
    }
}

impl Navigator {
    /// The observation under way.
    pub fn looking(&self) -> Option<&Looking> {
        self.looking.as_ref()
    }

    /// Observes or follows `subject`, standing at `at` now. Looking again while looking keeps the
    /// view to return to.
    pub fn look(
        &mut self,
        how: Look,
        orientation: Orientation,
        subject: &Observed,
        at: SubjectPose,
    ) -> Result<(), LookRefusal> {
        if !subject.valid() {
            self.status = Some(LookRefusal::NoBounds.reason());
            return Err(LookRefusal::NoBounds);
        }
        if !at.valid() {
            self.status = Some(LookRefusal::NoPose.reason());
            return Err(LookRefusal::NoPose);
        }
        let anchor = anchor(subject, how);
        let before = self
            .looking
            .map_or((self.mode, self.camera, self.feet), |l| l.before);
        let looking = Looking {
            subject: subject.id,
            how,
            orientation,
            anchor,
            last: at,
            lost: None,
            world: (
                at.rot.rotate_d(anchor.at),
                (at.rot * anchor.orient).normalize(),
            ),
            before,
        };
        self.camera = view(&self.camera, &looking, at);
        self.looking = Some(looking);
        self.status = None;
        Ok(())
    }

    /// One frame of the subject: the camera follows its pose, and moves only when that pose
    /// changed (returns whether it moved). A subject gone or denied holds the view and stops the
    /// tracking until release.
    pub fn track(&mut self, sighting: Sighting) -> bool {
        let Some(l) = self.looking.as_mut() else {
            return false;
        };
        if l.lost.is_some() {
            return false;
        }
        match sighting {
            Sighting::Gone => {
                l.lost = Some(Loss::Gone);
                self.status = Some(SUBJECT_GONE);
                false
            }
            Sighting::Denied => {
                l.lost = Some(Loss::Denied);
                self.status = Some(ACCESS_LOST);
                false
            }
            Sighting::At(p) if !p.valid() => false,
            Sighting::At(p) => {
                l.last = p;
                let cam = view(&self.camera, l, p);
                if cam == self.camera {
                    return false;
                }
                self.camera = cam;
                self.moved = self.moved.saturating_add(1);
                true
            }
        }
    }

    /// Ends the observation: the view before it, exactly, in the mode it was in.
    pub fn release(&mut self) -> Result<(), LookRefusal> {
        let Some(l) = self.looking.take() else {
            self.status = Some(LookRefusal::NotLooking.reason());
            return Err(LookRefusal::NotLooking);
        };
        let (mode, camera, feet) = l.before;
        self.mode = mode;
        self.camera = camera;
        self.feet = feet;
        self.status = (!self.focused).then_some(FOCUS_LOST);
        Ok(())
    }
}

/// The box going round the first room.
pub const BOX: u64 = 21;
/// The lamp standing in it.
pub const LAMP: u64 = 22;
/// The centre and radius of the box's round, units, and the radians it goes a frame.
pub const CIRCUIT_CENTRE: DVec3 = DVec3::new(-150.0, -250.0, 20.0);
pub const CIRCUIT_RADIUS: f64 = 120.0;
pub const CIRCUIT_STEP: f64 = 0.02;
/// Where the lamp stands (the centre of its bounds), units, and its heading, radians.
pub const LAMP_AT: DVec3 = DVec3::new(250.0, -300.0, 80.0);
pub const LAMP_TURN: f32 = 0.5;

/// A 40 cm box with no viewpoint: an ordinary object, no rig, no body.
pub fn moving_box() -> Observed {
    Observed {
        id: BOX,
        half: Vec3::new(20.0, 20.0, 20.0),
        viewpoint: None,
    }
}

/// A lamp-shaped object 1.6 m high whose author declared a viewpoint at its head, looking along
/// its −Y and a little down.
pub fn lamp() -> Observed {
    Observed {
        id: LAMP,
        half: Vec3::new(15.0, 15.0, 80.0),
        viewpoint: Some(Viewpoint {
            at: DVec3::new(0.0, -10.0, 70.0),
            yaw: 0.0,
            pitch: -0.3,
        }),
    }
}

/// The lamp's pose.
pub fn lamp_pose() -> SubjectPose {
    SubjectPose {
        pos: LAMP_AT,
        rot: Quat::from_axis_angle(Vec3::Z, LAMP_TURN),
    }
}

/// Where the box is at frame `frame` of its round: on the circle, heading along it.
pub fn circuit(frame: u64) -> SubjectPose {
    let a = frame as f64 * CIRCUIT_STEP;
    SubjectPose {
        pos: CIRCUIT_CENTRE + DVec3::new(a.cos(), a.sin(), 0.0) * CIRCUIT_RADIUS,
        // Its −Y, its heading, along the circle (anticlockwise seen from above).
        rot: Quat::from_axis_angle(Vec3::Z, (a + std::f64::consts::PI) as f32),
    }
}
