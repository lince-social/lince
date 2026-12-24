use super::{FOCUS_LOST, Mode, Navigator};
use lince_world::camera::{Camera, yaw_pitch_orient};
use lince_world::math::{DVec3, Quat, Vec3};

pub const SUBJECT_GONE: &str =
    "The subject is gone: the view holds where it was; release to return.";
pub const ACCESS_LOST: &str =
    "Access to the subject was withdrawn: the view holds where it was; release to return.";
pub const ABOVE: f64 = 10.0;
pub const FOLLOW_RADII: f64 = 4.0;
pub const FOLLOW_NEAR: f64 = 60.0;
pub const FOLLOW_FAR: f64 = 4_000.0;
pub const FOLLOW_RISE: f64 = 0.35;
const MAX_HALF: f32 = 1.0e7;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewpoint {
    pub at: DVec3,
    pub yaw: f32,
    pub pitch: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observed {
    pub id: u64,
    pub half: Vec3,
    pub viewpoint: Option<Viewpoint>,
}

impl Observed {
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sighting {
    At(SubjectPose),
    Gone,
    Denied,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Declared,
    Bounds,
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub at: DVec3,
    pub orient: Quat,
    pub source: Source,
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loss {
    Gone,
    Denied,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Looking {
    pub subject: u64,
    pub how: Look,
    pub orientation: Orientation,
    pub anchor: Anchor,
    pub last: SubjectPose,
    pub lost: Option<Loss>,
    world: (DVec3, Quat),
    before: (Mode, Camera, Option<Vec3>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookRefusal {
    NoBounds,
    NoPose,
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
    pub fn looking(&self) -> Option<&Looking> {
        self.looking.as_ref()
    }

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

pub const BOX: u64 = 21;
pub const LAMP: u64 = 22;
pub const CIRCUIT_CENTRE: DVec3 = DVec3::new(-150.0, -250.0, 20.0);
pub const CIRCUIT_RADIUS: f64 = 120.0;
pub const CIRCUIT_STEP: f64 = 0.02;
pub const LAMP_AT: DVec3 = DVec3::new(250.0, -300.0, 80.0);
pub const LAMP_TURN: f32 = 0.5;

pub fn moving_box() -> Observed {
    Observed {
        id: BOX,
        half: Vec3::new(20.0, 20.0, 20.0),
        viewpoint: None,
    }
}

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

pub fn lamp_pose() -> SubjectPose {
    SubjectPose {
        pos: LAMP_AT,
        rot: Quat::from_axis_angle(Vec3::Z, LAMP_TURN),
    }
}

pub fn circuit(frame: u64) -> SubjectPose {
    let a = frame as f64 * CIRCUIT_STEP;
    SubjectPose {
        pos: CIRCUIT_CENTRE + DVec3::new(a.cos(), a.sin(), 0.0) * CIRCUIT_RADIUS,
        rot: Quat::from_axis_angle(Vec3::Z, (a + std::f64::consts::PI) as f32),
    }
}
