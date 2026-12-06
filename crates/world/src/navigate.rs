//! Navigating as a supplied character (Workspace stage 035: Character starter 05.T14, D05.6,
//! DEX.2).
//!
//! ```text
//! a participant claims a copy of the starter character ── Navigation: the movement owner
//!     drive(intent) ── bounded speed, acceleration and turn ── a capsule walked against the
//!     room's distance field (stage 032a's query-only support: step-up, slope limit, snap to
//!     the floor; no solver island, no rigid body)
//!     presence() ── a bounded update (Presence::BYTES) for the others
//! each participant's own View ── first person, third person (pulled in front of whatever
//!     stands between the head and the camera) or free fly; it reads a body, never moves one
//! a remote participant's Remote ── the owner's presence, latest by sequence, nonphysical
//! ```
//!
//! The camera, the movement owner and the remote presence are three separate things: switching a
//! view or flying it moves no body; only the owner's intents move the body; applying a presence
//! update moves neither the observer's camera nor anything that collides.
//!
//! **D05.6.** The selected design names Rapier's kinematic character controller against
//! query-only colliders, *or a capsule against the distance field of stage 032a*. This module
//! takes the second: [`crate::field::query::walk`] and `drop_figure` are the controller (capsule,
//! step-up, slope limit, snap to ground), and nothing is added to a physics world, so the count
//! of new solver starts is zero by construction.

use std::collections::BTreeMap;

use lince_scene::doc::Document;
use lince_scene::doc::character::{self, Starter};
use lince_scene::ids::SlotId;

use crate::field::extract::Products;
use crate::field::query::{Figure, Route, drop_figure, walk};
use crate::field::{DistanceField, Edit, Frame, Op, Shape};
use crate::math::Vec3;

/// The room's sample, metres.
pub const SAMPLE: f32 = 0.125;
/// The longest turn a drive takes, seconds.
pub const MAX_DT: f32 = 0.1;
/// How far a body may fall in one turn before it counts as unsupported, metres.
pub const FALL: f32 = 0.5;
/// What a third-person camera keeps between itself and what it was pulled in front of, metres.
pub const CAMERA_MARGIN: f32 = 0.1;

/// Someone in the place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Participant(pub u64);

/// The character's source-defined anchors (05.T14), in its own frame: the horizontal forward,
/// up, the eye's height and the feet's height above its origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchors {
    pub forward: [f32; 2],
    pub up: Vec3,
    pub eye: f32,
    pub foot: f32,
}

impl Anchors {
    /// The supplied starter character's anchors, read from its definition in `doc`: the eye at
    /// its head anchor's height, forward away from its back anchor, the feet at its body's origin,
    /// up along +Z (the document's up). `None` when the document does not hold the character.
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

/// The bounded movement settings (05.T14).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// Metres a second.
    pub speed: f32,
    /// Metres a second, a second.
    pub accel: f32,
    /// Degrees a second.
    pub turn: f32,
    pub step: f32,
    /// The steepest floor, degrees.
    pub slope: f32,
    pub radius: f32,
    pub height: f32,
}

/// The starter character's settings: a walk, not a run.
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

/// Whether a body stands on something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    Standing,
    /// It stopped: the reason the walk gave.
    Blocked(&'static str),
    /// Nothing to stand on where it is: shown as such, never invented (05.T14's visible
    /// reconciliation). It does not move until it is placed on support again.
    Missing,
}

/// A controlled character's body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    pub occurrence: SlotId,
    pub feet: Vec3,
    /// Radians from +X about +Z.
    pub heading: f32,
    pub velocity: [f32; 2],
    pub support: Support,
}

impl Body {
    /// Its horizontal forward.
    pub fn forward(&self) -> [f32; 2] {
        [self.heading.cos(), self.heading.sin()]
    }

    /// What it shows: walking or standing. The supplied character brings no clips, so either
    /// is its supplied pose (05.T14: presentation only where clips support it).
    pub fn presentation(&self) -> &'static str {
        let v = self.velocity;
        if (v[0] * v[0] + v[1] * v[1]).sqrt() > 0.05 {
            "walking (no clip supplied: the supplied pose)"
        } else {
            "standing"
        }
    }
}

/// A participant's wish for its body this turn, each axis from −1 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Intent {
    pub forward: f32,
    pub strafe: f32,
    /// Positive turns left (counter-clockwise seen from above).
    pub turn: f32,
}

/// Why a navigation action was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The occurrence is not a copy of the supplied character.
    NotACharacter,
    /// Someone else moves it.
    NotOwner { owner: Participant },
    /// Nobody controls it.
    Unclaimed,
    /// An intent that is not finite.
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

/// The room's support: a distance field and its collision products, query only.
pub struct Room {
    field: DistanceField,
    products: Products,
    /// The blocks it was built from: name, centre, half size, support or opening.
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
    /// A room of `blocks` (centre, half size; `true` support, `false` an opening carved after).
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

    /// The starter's room (fixture B41's local subset): a floor from y = −3 to 7, a wall across
    /// it at y = 2 with a doorway 1.2 m wide and 2.2 m high, and a step 0.2 m high from y = 4 to 5.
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

    /// Where `figure` would rest at (`x`, `y`) from `z`, if anything holds it.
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

/// What [`walk`] says when a column along the way has no floor flat enough within a step.
const NO_FLOOR: &str = "no walkable floor within a step";

/// A vertical face lower than a step (a kerb, the step of the starter's room) leaves the column
/// at its edge without a floor flat enough, so [`walk`] stops there: the span voxelisation finds
/// only the face's slope. The figure steps over that one column when a column just past it, along
/// the way to `toward`, has a floor within a step up or a fall of `from`; it is lowered onto it.
/// The reach stays under the capsule's diameter, so no wall is stepped through: a resting capsule
/// stands at least its radius before any face, and must stand at least its radius past it.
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

/// The place's movement owners and their bodies: what the owner's process holds.
#[derive(Debug)]
pub struct Navigation {
    anchors: Anchors,
    limits: Limits,
    owners: BTreeMap<SlotId, Participant>,
    bodies: BTreeMap<SlotId, Body>,
    seq: u64,
    /// Bodies added to a physics world by navigation: none, ever (D05.6).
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

    /// `who` takes control of `occurrence`, a copy of the supplied character in `doc`. Its body
    /// starts where the copy stands, facing its source forward turned by the copy's pose, and is
    /// set on the floor; with nothing under it, it is `Missing`.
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
        // The copy's turn about +Z.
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

    /// `who` lets go of `occurrence`.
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

    /// One turn of `who`'s intent for `occurrence`, over `dt` seconds (at most [`MAX_DT`]).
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
            // Placed where nothing holds it: it waits, visibly, to be set on support.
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

    /// The owner's presence update for `occurrence`, numbered after the last one.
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

/// A body's presence for the others: bounded, nonphysical (05.T14's presence transport).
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
    /// Every update is this long.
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

/// A remote participant's picture of the others' characters: the latest update of each, by
/// sequence. It moves nothing that collides and no camera.
#[derive(Debug, Default)]
pub struct Remote {
    seen: BTreeMap<SlotId, Presence>,
    pub applied: u64,
    /// Updates older than or equal to one already seen, or malformed.
    pub dropped: u64,
}

impl Remote {
    /// Applies one update's bytes; `false` when it was dropped.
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

/// How a participant's own camera follows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    /// At the eye anchor, looking along the body's forward.
    FirstPerson,
    /// Behind and above the head, looking at it, pulled in front of what stands between.
    ThirdPerson { distance: f32, height: f32 },
    /// Free: moved by the participant alone; it follows no body.
    Fly,
}

/// A participant's own camera: local, never shared, never moving a body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub mode: Mode,
    pub at: Vec3,
    /// Unit.
    pub look: Vec3,
    /// The last follow pulled the camera in front of the room's geometry.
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

    /// Another way of following; the camera moves at the next follow, no body moves.
    pub fn switch(&mut self, mode: Mode) {
        self.mode = mode;
    }

    /// Moves a free camera; a following one stays.
    pub fn fly(&mut self, by: Vec3) {
        if self.mode == Mode::Fly {
            self.at += by;
        }
    }

    /// Follows `body` by its `anchors`, the camera kept on the near side of the room's geometry.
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
