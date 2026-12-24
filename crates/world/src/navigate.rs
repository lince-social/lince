use std::collections::BTreeMap;

use lince_scene::doc::Document;
use lince_scene::doc::character::{self, Starter};
use lince_scene::ids::SlotId;

use crate::field::extract::Products;
use crate::field::query::{Figure, Route, drop_figure, walk};
use crate::field::{DistanceField, Edit, Frame, Op, Shape};
use crate::math::Vec3;

pub const SAMPLE: f32 = 0.125;
pub const MAX_DT: f32 = 0.1;
pub const FALL: f32 = 0.5;
pub const CAMERA_MARGIN: f32 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Participant(pub u64);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchors {
    pub forward: [f32; 2],
    pub up: Vec3,
    pub eye: f32,
    pub foot: f32,
}

impl Anchors {
    pub fn of_starter(doc: &Document) -> Option<Anchors> {
        let ids = Starter::ids();
        let character = doc.definitions.get(&ids.character)?;
        let head = character.slots.get(&ids.head)?.pose.metres();
        let back = character.slots.get(&ids.back)?.pose.metres();
        let body = character.slots.get(&ids.body_slot)?.pose.metres();
        let (bx, by) = (back[0] as f32, back[1] as f32);
        let n = (bx * bx + by * by).sqrt();
        if n < 1e-6 {
            return None;
        }
        Some(Anchors {
            forward: [-bx / n, -by / n],
            up: Vec3::Z,
            eye: (head[2] - body[2]) as f32,
            foot: body[2] as f32,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub speed: f32,
    pub accel: f32,
    pub turn: f32,
    pub step: f32,
    pub slope: f32,
    pub radius: f32,
    pub height: f32,
}

pub const STARTER_LIMITS: Limits = Limits {
    speed: 1.4,
    accel: 3.0,
    turn: 120.0,
    step: 0.35,
    slope: 45.0,
    radius: 0.25,
    height: 1.7,
};

impl Limits {
    fn figure(&self) -> Figure {
        Figure {
            radius: self.radius,
            height: self.height,
            step: self.step,
            min_up: self.slope.to_radians().cos(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    Standing,
    Blocked(&'static str),
    Missing,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    pub occurrence: SlotId,
    pub feet: Vec3,
    pub heading: f32,
    pub velocity: [f32; 2],
    pub support: Support,
}

impl Body {
    pub fn forward(&self) -> [f32; 2] {
        [self.heading.cos(), self.heading.sin()]
    }

    pub fn presentation(&self) -> &'static str {
        let v = self.velocity;
        if (v[0] * v[0] + v[1] * v[1]).sqrt() > 0.05 {
            "walking (no clip supplied: the supplied pose)"
        } else {
            "standing"
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Intent {
    pub forward: f32,
    pub strafe: f32,
    pub turn: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    NotACharacter,
    NotOwner { owner: Participant },
    Unclaimed,
    BadInput,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::NotACharacter => f.write_str("not a copy of the supplied character"),
            Refused::NotOwner { owner } => write!(f, "participant {} moves it", owner.0),
            Refused::Unclaimed => f.write_str("nobody controls it"),
            Refused::BadInput => f.write_str("the intent is not finite"),
        }
    }
}

pub struct Room {
    field: DistanceField,
    products: Products,
    pub blocks: Vec<(&'static str, Vec3, Vec3, bool)>,
}

impl std::fmt::Debug for Room {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Room")
            .field("blocks", &self.blocks)
            .finish_non_exhaustive()
    }
}

impl Room {
    pub fn new(blocks: Vec<(&'static str, Vec3, Vec3, bool)>) -> Room {
        let mut field = DistanceField::new(Frame::default(), SAMPLE);
        for (_, centre, half, _) in blocks.iter().filter(|b| b.3) {
            field.apply(Edit {
                op: Op::Add,
                shape: Shape::Box {
                    centre: *centre,
                    half: *half,
                },
            });
        }
        for (_, centre, half, _) in blocks.iter().filter(|b| !b.3) {
            field.apply(Edit {
                op: Op::Protect,
                shape: Shape::Box {
                    centre: *centre,
                    half: *half,
                },
            });
        }
        let mut products = Products::new();
        products.update(&mut field);
        Room {
            field,
            products,
            blocks,
        }
    }

    pub fn starter() -> Room {
        Room::new(vec![
            (
                "floor",
                Vec3::new(0.0, 2.0, -0.3),
                Vec3::new(3.0, 5.0, 0.3),
                true,
            ),
            (
                "dividing wall",
                Vec3::new(0.0, 2.0, 1.5),
                Vec3::new(3.0, 0.15, 1.5),
                true,
            ),
            (
                "step",
                Vec3::new(0.0, 4.5, 0.1),
                Vec3::new(1.0, 0.5, 0.1),
                true,
            ),
            (
                "doorway",
                Vec3::new(0.0, 2.0, 1.1),
                Vec3::new(0.6, 0.4, 1.1),
                false,
            ),
        ])
    }

    pub fn field(&self) -> &DistanceField {
        &self.field
    }

    fn rest(&self, figure: &Figure, at: Vec3) -> Option<Vec3> {
        drop_figure(
            &self.field,
            &self.products,
            figure,
            at + Vec3::Z * figure.step,
            figure.step + FALL,
        )
        .map(|r| r.feet)
    }
}

const NO_FLOOR: &str = "no walkable floor within a step";

fn step_over(room: &Room, figure: &Figure, from: Vec3, toward: [f32; 2]) -> Option<Vec3> {
    let (dx, dy) = (toward[0] - from.x, toward[1] - from.y);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-6 {
        return None;
    }
    let (ux, uy) = (dx / len, dy / len);
    let sample = room.field.sample();
    let most = (len + sample * 0.5).min(sample * 1.5);
    for k in 1..=6u8 {
        let reach = sample * 0.25 * f32::from(k);
        if reach > most {
            break;
        }
        let (x, y) = (from.x + ux * reach, from.y + uy * reach);
        let floor = room
            .field
            .walkable(x, y, figure)
            .iter()
            .any(|s| (from.z - FALL..=from.z + figure.step).contains(&s.floor));
        if !floor {
            continue;
        }
        if let Some(rest) = drop_figure(
            &room.field,
            &room.products,
            figure,
            Vec3::new(x, y, from.z + figure.step),
            figure.step + FALL,
        ) {
            return Some(rest.feet);
        }
    }
    None
}

#[derive(Debug)]
pub struct Navigation {
    anchors: Anchors,
    limits: Limits,
    owners: BTreeMap<SlotId, Participant>,
    bodies: BTreeMap<SlotId, Body>,
    seq: u64,
    pub solver_starts: u64,
}

impl Navigation {
    pub fn new(anchors: Anchors, limits: Limits) -> Navigation {
        Navigation {
            anchors,
            limits,
            owners: BTreeMap::new(),
            bodies: BTreeMap::new(),
            seq: 0,
            solver_starts: 0,
        }
    }

    pub fn anchors(&self) -> &Anchors {
        &self.anchors
    }

    pub fn owner(&self, occurrence: SlotId) -> Option<Participant> {
        self.owners.get(&occurrence).copied()
    }

    pub fn body(&self, occurrence: SlotId) -> Option<&Body> {
        self.bodies.get(&occurrence)
    }

    pub fn claim(
        &mut self,
        doc: &Document,
        room: &Room,
        who: Participant,
        occurrence: SlotId,
    ) -> Result<Body, Refused> {
        if !character::copies(doc).contains(&occurrence) {
            return Err(Refused::NotACharacter);
        }
        if let Some(owner) = self.owner(occurrence)
            && owner != who
        {
            return Err(Refused::NotOwner { owner });
        }
        let pose = doc.frame(occurrence).map_err(|_| Refused::NotACharacter)?;
        let at = pose.metres();
        let q = pose.rotation;
        let yaw = (2.0 * (q[3] * q[2] + q[0] * q[1])).atan2(1.0 - 2.0 * (q[1] * q[1] + q[2] * q[2]))
            as f32;
        let heading = self.anchors.forward[1].atan2(self.anchors.forward[0]) + yaw;
        let feet = Vec3::new(at[0] as f32, at[1] as f32, at[2] as f32 + self.anchors.foot);
        let figure = self.limits.figure();
        let (feet, support) = match room.rest(&figure, feet) {
            Some(rest) => (rest, Support::Standing),
            None => (feet, Support::Missing),
        };
        let body = Body {
            occurrence,
            feet,
            heading,
            velocity: [0.0; 2],
            support,
        };
        self.owners.insert(occurrence, who);
        self.bodies.insert(occurrence, body);
        Ok(body)
    }

    pub fn release(&mut self, who: Participant, occurrence: SlotId) -> Result<(), Refused> {
        match self.owner(occurrence) {
            None => Err(Refused::Unclaimed),
            Some(owner) if owner != who => Err(Refused::NotOwner { owner }),
            Some(_) => {
                self.owners.remove(&occurrence);
                self.bodies.remove(&occurrence);
                Ok(())
            }
        }
    }

    pub fn drive(
        &mut self,
        room: &Room,
        who: Participant,
        occurrence: SlotId,
        intent: Intent,
        dt: f32,
    ) -> Result<Body, Refused> {
        let owner = self.owner(occurrence).ok_or(Refused::Unclaimed)?;
        if owner != who {
            return Err(Refused::NotOwner { owner });
        }
        let parts = [intent.forward, intent.strafe, intent.turn, dt];
        if parts.iter().any(|v| !v.is_finite()) {
            return Err(Refused::BadInput);
        }
        let limits = self.limits;
        let figure = limits.figure();
        let body = self.bodies.get_mut(&occurrence).ok_or(Refused::Unclaimed)?;
        if body.support == Support::Missing {
            body.velocity = [0.0; 2];
            return Ok(*body);
        }
        let dt = dt.clamp(0.0, MAX_DT);
        let turn = intent.turn.clamp(-1.0, 1.0) * limits.turn.to_radians() * dt;
        body.heading = wrap(body.heading + turn);
        let [fx, fy] = body.forward();
        let (rx, ry) = (fy, -fx);
        let (f, s) = (
            intent.forward.clamp(-1.0, 1.0),
            intent.strafe.clamp(-1.0, 1.0),
        );
        let mut want = [fx * f + rx * s, fy * f + ry * s];
        let n = (want[0] * want[0] + want[1] * want[1]).sqrt();
        if n > 1.0 {
            want = [want[0] / n, want[1] / n];
        }
        let want = [want[0] * limits.speed, want[1] * limits.speed];
        let dv = [want[0] - body.velocity[0], want[1] - body.velocity[1]];
        let dn = (dv[0] * dv[0] + dv[1] * dv[1]).sqrt();
        let most = limits.accel * dt;
        let k = if dn > most && dn > 0.0 {
            most / dn
        } else {
            1.0
        };
        body.velocity = [body.velocity[0] + dv[0] * k, body.velocity[1] + dv[1] * k];
        let to = [
            body.feet.x + body.velocity[0] * dt,
            body.feet.y + body.velocity[1] * dt,
        ];
        let w = walk(
            &room.field,
            &room.products,
            &figure,
            &Route {
                from: [body.feet.x, body.feet.y],
                to,
                start_z: body.feet.z,
                stride: SAMPLE * 0.4,
                fall: FALL,
            },
        );
        if let Some(rest) = w.path.last() {
            body.feet = rest.feet;
        }
        let mut blocked = w.blocked;
        if blocked == Some(NO_FLOOR)
            && let Some(feet) = step_over(room, &figure, body.feet, to)
        {
            body.feet = feet;
            blocked = None;
        }
        body.support = match blocked {
            Some(why) => {
                body.velocity = [0.0; 2];
                Support::Blocked(why)
            }
            None => Support::Standing,
        };
        Ok(*body)
    }

    pub fn presence(&mut self, occurrence: SlotId) -> Option<Presence> {
        let owner = self.owner(occurrence)?;
        let body = *self.bodies.get(&occurrence)?;
        self.seq = self.seq.saturating_add(1);
        let v = body.velocity;
        Some(Presence {
            occurrence,
            owner,
            seq: self.seq,
            feet: body.feet.to_array(),
            heading: body.heading,
            walking: (v[0] * v[0] + v[1] * v[1]).sqrt() > 0.05,
        })
    }
}

fn wrap(a: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    let r = a.rem_euclid(tau);
    if r > std::f32::consts::PI { r - tau } else { r }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Presence {
    pub occurrence: SlotId,
    pub owner: Participant,
    pub seq: u64,
    pub feet: [f32; 3],
    pub heading: f32,
    pub walking: bool,
}

impl Presence {
    pub const BYTES: usize = 16 + 8 + 8 + 12 + 4 + 1;

    pub fn encode(&self) -> [u8; Presence::BYTES] {
        let mut out = [0u8; Presence::BYTES];
        out[..16].copy_from_slice(&self.occurrence.0.0.to_le_bytes());
        out[16..24].copy_from_slice(&self.owner.0.to_le_bytes());
        out[24..32].copy_from_slice(&self.seq.to_le_bytes());
        for (i, v) in self.feet.iter().enumerate() {
            out[32 + 4 * i..36 + 4 * i].copy_from_slice(&v.to_le_bytes());
        }
        out[44..48].copy_from_slice(&self.heading.to_le_bytes());
        out[48] = u8::from(self.walking);
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Presence> {
        if bytes.len() != Presence::BYTES {
            return None;
        }
        let f = |at: usize| -> Option<f32> {
            let v = f32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?);
            v.is_finite().then_some(v)
        };
        let walking = match bytes[48] {
            0 => false,
            1 => true,
            _ => return None,
        };
        Some(Presence {
            occurrence: SlotId(lince_scene::pid::Pid(u128::from_le_bytes(
                bytes[..16].try_into().ok()?,
            ))),
            owner: Participant(u64::from_le_bytes(bytes[16..24].try_into().ok()?)),
            seq: u64::from_le_bytes(bytes[24..32].try_into().ok()?),
            feet: [f(32)?, f(36)?, f(40)?],
            heading: f(44)?,
            walking,
        })
    }
}

#[derive(Debug, Default)]
pub struct Remote {
    seen: BTreeMap<SlotId, Presence>,
    pub applied: u64,
    pub dropped: u64,
}

impl Remote {
    pub fn apply(&mut self, bytes: &[u8]) -> bool {
        let Some(p) = Presence::decode(bytes) else {
            self.dropped = self.dropped.saturating_add(1);
            return false;
        };
        if self.seen.get(&p.occurrence).is_some_and(|q| q.seq >= p.seq) {
            self.dropped = self.dropped.saturating_add(1);
            return false;
        }
        self.seen.insert(p.occurrence, p);
        self.applied = self.applied.saturating_add(1);
        true
    }

    pub fn get(&self, occurrence: SlotId) -> Option<&Presence> {
        self.seen.get(&occurrence)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    FirstPerson,
    ThirdPerson { distance: f32, height: f32 },
    Fly,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub mode: Mode,
    pub at: Vec3,
    pub look: Vec3,
    pub obstructed: bool,
}

impl View {
    pub fn new(mode: Mode, at: Vec3, look: Vec3) -> View {
        View {
            mode,
            at,
            look: look.normalize_or_zero(),
            obstructed: false,
        }
    }

    pub fn switch(&mut self, mode: Mode) {
        self.mode = mode;
    }

    pub fn fly(&mut self, by: Vec3) {
        if self.mode == Mode::Fly {
            self.at += by;
        }
    }

    pub fn follow(&mut self, room: &Room, body: &Body, anchors: &Anchors) {
        let [fx, fy] = body.forward();
        let forward = Vec3::new(fx, fy, 0.0);
        let head = body.feet + anchors.up * anchors.eye;
        match self.mode {
            Mode::Fly => {}
            Mode::FirstPerson => {
                self.at = head;
                self.look = forward;
                self.obstructed = false;
            }
            Mode::ThirdPerson { distance, height } => {
                let wanted = head - forward * distance + anchors.up * height;
                let span = wanted - head;
                let length = span.length();
                let dir = span.normalize_or_zero();
                match room.field.ray(head, dir, length) {
                    Some((t, _)) => {
                        self.at = head + dir * (t - CAMERA_MARGIN).max(0.0);
                        self.obstructed = true;
                    }
                    None => {
                        self.at = wanted;
                        self.obstructed = false;
                    }
                }
                self.look = (head - self.at).normalize_or_zero();
            }
        }
    }
}

#[cfg(test)]
mod tests;
