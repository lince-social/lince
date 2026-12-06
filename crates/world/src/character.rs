//! Character detail policy (stage 042; D11.10, D05.5; tasks 11.T10, 11.T11): one character's
//! occurrence kept controllable while each viewer selects its own anatomical coverage, appearance
//! and calculation, and detail is admitted and released on shared demand.
//!
//! **Shared and per occurrence.** The rig (stage 038), its bound surface, the sampled clips
//! (stage 039) and the anatomy pack's header (stage 040) are shared and never rewritten; the
//! occurrence's pose and controller live in the [`Motion`] domain; annotations are the
//! reference's.
//!
//! **Independent selection** ([`Profile`]): coverage (the surface, or the anatomy too),
//! appearance (a low proxy or the full skinned surface) and calculation (whether the view needs
//! the pose kept at the full rate) are chosen per view, apart from each other.
//!
//! **Shared demand and admission** ([`Slabs`], D05.5): payloads take slots of a fixed-capacity
//! slab pool, so admission asks only whether a slot is free; a payload already resident gains a
//! demand instead of a second copy, and is released on its last demand. Closing the last view
//! with anatomy coverage hides the reference's detail; what is released is measured
//! ([`Released`]).
//!
//! **Authority** (016's grants): a viewer's [`Grant`] says whether it may see the anatomy,
//! private notes, and control the occurrence. Seeing a representation never gives control: only
//! the occurrence's owner with control drives it.
//!
//! **Budgets** (D11.10, [`Budgets`]): bytes per skinned vertex, joints per character, and the
//! occurrences updated at the full rate, on the fixture and at ten times its count.
//!
//! The edited pose has a text form ([`pose_text`], [`read_pose`]) tied to the rig revision, so it
//! is recovered with the annotations after a reopen.

use std::fmt::{self, Write};

use lince_wire::stepping::{Stepping, Time};

use crate::anatomy::{self, Annotation, Located, Reference, Target, View};
use crate::math::Quat;
use crate::motion::{self, Motion, Rate};
use crate::skin::gpu::Budget;
use crate::skin::{self, Pose, Revision, Rig};

/// The occurrence's name in the motion domain.
pub const OCCURRENCE: &str = "walker";
/// The low proxy's vertices: three rings of eight.
pub const LOW_VERTICES: usize = 24;
/// The slab pool: slots, and bytes a slot.
pub const SLOTS: usize = 4;
pub const SLOT_BYTES: usize = 16 * 1024;
/// The most viewers and views.
pub const MAX_VIEWERS: usize = 16;
pub const MAX_VIEWS: usize = 64;
/// Where an occurrence no kinematic view needs is put, in metres: beyond the full-rate reach.
pub const UNWATCHED: f32 = motion::play::FAR * 2.0;
const POSE_HEAD: &str = "lince-pose 1";

/// What a view covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coverage {
    Surface,
    Anatomy,
}

/// How a view shows the surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    Low,
    High,
}

/// Whether a view needs the pose kept at the full rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Calculation {
    None,
    Kinematic,
}

/// A view's three independent choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Profile {
    pub coverage: Coverage,
    pub appearance: Appearance,
    pub calculation: Calculation,
}

/// A payload admitted on demand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Payload {
    LowProxy,
    Skinned,
    Anatomy,
}

impl Payload {
    pub fn name(self) -> &'static str {
        match self {
            Payload::LowProxy => "low proxy",
            Payload::Skinned => "skinned surface",
            Payload::Anatomy => "anatomy detail",
        }
    }
}

impl Profile {
    /// The payloads it needs, in admission order.
    pub fn payloads(&self) -> Vec<Payload> {
        let mut out = vec![match self.appearance {
            Appearance::Low => Payload::LowProxy,
            Appearance::High => Payload::Skinned,
        }];
        if self.coverage == Coverage::Anatomy {
            out.push(Payload::Anatomy);
        }
        out
    }
}

/// Why something was refused.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// The viewer's grant does not allow it.
    Denied(&'static str),
    /// No such viewer or view.
    Unknown,
    /// No slab slot is free, or the payload is larger than a slot.
    Full(Payload),
    Anatomy(anatomy::Refused),
    Motion(String),
    Text {
        line: usize,
        why: &'static str,
    },
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Denied(why) => write!(f, "denied: {why}"),
            Refusal::Unknown => f.write_str("no such viewer or view"),
            Refusal::Full(p) => write!(f, "no slot is free for the {}", p.name()),
            Refusal::Anatomy(why) => fmt::Display::fmt(why, f),
            Refusal::Motion(why) => f.write_str(why),
            Refusal::Text { line, why } => write!(f, "line {line}: {why}"),
        }
    }
}

impl std::error::Error for Refusal {}

/// A resident payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Resident {
    payload: Payload,
    bytes: usize,
    demand: u32,
}

/// A slab pool of fixed capacity: one payload a slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slabs {
    slot_bytes: usize,
    slots: Vec<Option<Resident>>,
}

impl Slabs {
    pub fn new(slots: usize, slot_bytes: usize) -> Slabs {
        Slabs {
            slot_bytes,
            slots: vec![None; slots],
        }
    }

    /// Admits `payload` of `bytes`: a new demand on it if resident, else a free slot. True when
    /// it became resident.
    pub fn admit(&mut self, payload: Payload, bytes: usize) -> Result<bool, Refusal> {
        if let Some(r) = self
            .slots
            .iter_mut()
            .flatten()
            .find(|r| r.payload == payload)
        {
            r.demand = r.demand.saturating_add(1);
            return Ok(false);
        }
        if bytes > self.slot_bytes {
            return Err(Refusal::Full(payload));
        }
        let slot = self
            .slots
            .iter_mut()
            .find(|s| s.is_none())
            .ok_or(Refusal::Full(payload))?;
        *slot = Some(Resident {
            payload,
            bytes,
            demand: 1,
        });
        Ok(true)
    }

    /// Drops a demand on `payload`; on its last, frees its slot and gives the bytes released.
    pub fn release(&mut self, payload: Payload) -> Option<usize> {
        let slot = self
            .slots
            .iter_mut()
            .find(|s| s.is_some_and(|r| r.payload == payload))?;
        let r = slot.as_mut()?;
        r.demand = r.demand.saturating_sub(1);
        if r.demand > 0 {
            return Some(0);
        }
        let bytes = r.bytes;
        *slot = None;
        Some(bytes)
    }

    pub fn demand(&self, payload: Payload) -> u32 {
        self.slots
            .iter()
            .flatten()
            .find(|r| r.payload == payload)
            .map_or(0, |r| r.demand)
    }

    pub fn resident_bytes(&self) -> usize {
        self.slots
            .iter()
            .flatten()
            .fold(0usize, |sum, r| sum.saturating_add(r.bytes))
    }

    pub fn free(&self) -> usize {
        self.slots.iter().filter(|s| s.is_none()).count()
    }
}

/// What a viewer may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grant {
    pub anatomy: bool,
    pub private: bool,
    pub control: bool,
}

/// A participant looking at the character.
#[derive(Clone, Debug, PartialEq)]
pub struct Viewer {
    pub name: String,
    pub grant: Grant,
}

/// An open view.
#[derive(Clone, Debug, PartialEq)]
pub struct Open {
    pub viewer: String,
    pub profile: Profile,
    /// Metres from the occurrence.
    pub distance: f32,
}

/// What closing a view released.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Released {
    pub bytes: usize,
    pub slots: usize,
    /// The reference's detail was hidden.
    pub detail: bool,
}

/// D11.10's figures.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Budgets {
    pub bytes_per_vertex: usize,
    /// Every byte of the bound surface (streams, morph offsets, palette) per vertex.
    pub all_per_vertex: f64,
    pub joints: usize,
    pub occurrences: usize,
    pub full_rate: usize,
}

/// One character, its occurrence, its viewers and their views.
#[derive(Debug)]
pub struct Character {
    pub rig: Rig,
    pub budget: Budget,
    pub motion: Motion,
    pub reference: Reference,
    pub slabs: Slabs,
    /// The occurrence's owner: the only viewer that may drive it, with control.
    pub owner: String,
    viewers: Vec<Viewer>,
    views: Vec<Option<Open>>,
}

impl Character {
    /// The fixture arm with its clips and its anatomy pack, one occurrence idling, owned by
    /// `owner`; no viewer yet.
    pub fn fixture(owner: &str) -> Result<Character, Refusal> {
        let rig = skin::fixture::rig();
        let arm = skin::fixture::arm();
        let bind = skin::fixture::bind(&rig, &arm).map_err(|e| Refusal::Motion(e.to_string()))?;
        let budget = Budget::of(&bind, &arm.surface);
        let clips = motion::fixture::sampled(&rig).map_err(|e| Refusal::Motion(e.to_string()))?;
        let mut motion = Motion::new("character", rig.len(), clips)
            .map_err(|e| Refusal::Motion(format!("{e:?}")))?;
        motion
            .add(
                OCCURRENCE,
                motion::fixture::IDLE,
                motion::fixture::TRANSITION,
                UNWATCHED,
            )
            .map_err(|e| Refusal::Motion(format!("{e:?}")))?;
        let reference = Reference::open(&anatomy::pack_text()).map_err(Refusal::Anatomy)?;
        Ok(Character {
            rig,
            budget,
            motion,
            reference,
            slabs: Slabs::new(SLOTS, SLOT_BYTES),
            owner: owner.to_string(),
            viewers: Vec::new(),
            views: Vec::new(),
        })
    }

    pub fn add_viewer(&mut self, name: &str, grant: Grant) -> Result<(), Refusal> {
        if self.viewers.len() >= MAX_VIEWERS || self.viewers.iter().any(|v| v.name == name) {
            return Err(Refusal::Denied(
                "a viewer of that name is here, or too many",
            ));
        }
        self.viewers.push(Viewer {
            name: name.to_string(),
            grant,
        });
        Ok(())
    }

    fn viewer(&self, name: &str) -> Result<&Viewer, Refusal> {
        self.viewers
            .iter()
            .find(|v| v.name == name)
            .ok_or(Refusal::Unknown)
    }

    /// The bytes payload `p` takes when resident.
    pub fn bytes(&self, p: Payload) -> usize {
        let palette = Budget::MATRIX.saturating_mul(self.budget.joints);
        match p {
            Payload::LowProxy => self
                .budget
                .gpu_per_vertex()
                .saturating_mul(LOW_VERTICES)
                .saturating_add(palette),
            Payload::Skinned => self
                .budget
                .gpu_per_vertex()
                .saturating_mul(self.budget.vertices)
                .saturating_add(Budget::OFFSET.saturating_mul(self.budget.morph_offsets))
                .saturating_add(palette),
            Payload::Anatomy => self.reference.detail_bytes(),
        }
    }

    /// The open views.
    pub fn views(&self) -> impl Iterator<Item = (usize, &Open)> {
        self.views
            .iter()
            .enumerate()
            .filter_map(|(i, v)| v.as_ref().map(|v| (i, v)))
    }

    /// Opens a view of `viewer` with `profile`, `distance` metres from the occurrence: its
    /// payloads are admitted together or not at all.
    pub fn open(
        &mut self,
        viewer: &str,
        profile: Profile,
        distance: f32,
    ) -> Result<usize, Refusal> {
        let grant = self.viewer(viewer)?.grant;
        if profile.coverage == Coverage::Anatomy && !grant.anatomy {
            return Err(Refusal::Denied("this viewer may not see the anatomy"));
        }
        if !distance.is_finite() || distance < 0.0 {
            return Err(Refusal::Denied("a view stands at a finite distance"));
        }
        if self.views.iter().flatten().count() >= MAX_VIEWS {
            return Err(Refusal::Denied("too many views"));
        }
        let mut admitted = Vec::new();
        for p in profile.payloads() {
            let bytes = self.bytes(p);
            match self.slabs.admit(p, bytes) {
                Ok(_) => admitted.push(p),
                Err(why) => {
                    for a in admitted {
                        self.slabs.release(a);
                    }
                    return Err(why);
                }
            }
        }
        if profile.coverage == Coverage::Anatomy
            && let Err(why) = self.reference.show()
        {
            for a in admitted {
                self.slabs.release(a);
            }
            return Err(Refusal::Anatomy(why));
        }
        self.views.push(Some(Open {
            viewer: viewer.to_string(),
            profile,
            distance,
        }));
        self.rate()?;
        Ok(self.views.len() - 1)
    }

    /// Closes view `id`: its payloads lose a demand, and those it was the last demand of are
    /// released; the reference's detail is hidden with the last anatomy view.
    pub fn close(&mut self, id: usize) -> Result<Released, Refusal> {
        let open = self
            .views
            .get_mut(id)
            .and_then(Option::take)
            .ok_or(Refusal::Unknown)?;
        let mut released = Released::default();
        for p in open.profile.payloads() {
            if let Some(bytes) = self.slabs.release(p)
                && bytes > 0
            {
                released.bytes = released.bytes.saturating_add(bytes);
                released.slots = released.slots.saturating_add(1);
            }
        }
        if self.slabs.demand(Payload::Anatomy) == 0 && self.reference.shown() {
            self.reference.hide();
            released.detail = true;
        }
        self.rate()?;
        Ok(released)
    }

    /// Keeps the occurrence at the full rate while a kinematic view is near it.
    fn rate(&mut self) -> Result<Rate, Refusal> {
        let near = self
            .views()
            .filter(|(_, v)| v.profile.calculation == Calculation::Kinematic)
            .map(|(_, v)| v.distance)
            .fold(UNWATCHED, f32::min);
        self.motion
            .set_distance(0, near)
            .map_err(|e| Refusal::Motion(format!("{e:?}")))
    }

    /// `viewer` asks the occurrence to enter clip `clip`: only its owner, with control.
    pub fn control(&mut self, viewer: &str, clip: usize) -> Result<bool, Refusal> {
        let grant = self.viewer(viewer)?.grant;
        if !grant.control || viewer != self.owner {
            return Err(Refusal::Denied(
                "seeing the character gives no control of it",
            ));
        }
        self.motion
            .transition(0, clip)
            .map_err(|e| Refusal::Motion(format!("{e:?}")))
    }

    /// Advances the occurrence to `t` on the kernel's clock.
    pub fn advance(&mut self, t: Time) -> u32 {
        self.motion.advance_to(t).work
    }

    /// The occurrence's pose now.
    pub fn pose(&self) -> Pose {
        self.motion
            .occurrences()
            .first()
            .map_or_else(|| Pose::rest(self.rig.len()), |o| o.pose.clone())
    }

    /// The occurrence's updates so far.
    pub fn updates(&self) -> u64 {
        self.motion.occurrences().first().map_or(0, |o| o.updates)
    }

    /// View `id` finds structure `what` from the side, on the occurrence's current pose: it
    /// needs anatomy coverage.
    pub fn inspect(&self, id: usize, what: &str) -> Result<Located, Refusal> {
        let open = self
            .views
            .get(id)
            .and_then(Option::as_ref)
            .ok_or(Refusal::Unknown)?;
        if open.profile.coverage != Coverage::Anatomy {
            return Err(Refusal::Denied("the view does not cover the anatomy"));
        }
        self.reference
            .locate(&self.rig, &self.pose(), View::Side, what)
            .map_err(Refusal::Anatomy)
    }

    /// `viewer` annotates `target` on `pose`.
    pub fn annotate(
        &mut self,
        viewer: &str,
        pose: &Pose,
        target: &Target,
        note: &str,
        private: bool,
    ) -> Result<Annotation, Refusal> {
        let grant = self.viewer(viewer)?.grant;
        if !grant.anatomy || (private && !grant.private) {
            return Err(Refusal::Denied("this viewer may not annotate the anatomy"));
        }
        self.reference
            .annotate(&self.rig, pose, target, None, note, private)
            .cloned()
            .map_err(Refusal::Anatomy)
    }

    /// What Fiote is told for `viewer`: the anatomy context, private notes only with the grant.
    pub fn context(&self, viewer: &str) -> Result<Vec<String>, Refusal> {
        let grant = self.viewer(viewer)?.grant;
        if !grant.anatomy {
            return Err(Refusal::Denied("this viewer may not see the anatomy"));
        }
        Ok(self.reference.context(grant.private))
    }

    /// D11.10's figures for this character with `occurrences` occurrences five metres apart
    /// from the viewer: how many update at the full rate.
    pub fn budgets(&self, occurrences: usize) -> Result<Budgets, Refusal> {
        let clips =
            motion::fixture::sampled(&self.rig).map_err(|e| Refusal::Motion(e.to_string()))?;
        let mut m = Motion::new("budget", self.rig.len(), clips)
            .map_err(|e| Refusal::Motion(format!("{e:?}")))?;
        let mut full = 0usize;
        for k in 0..occurrences {
            let distance = k as f32 * 5.0;
            m.add(
                &format!("o{k}"),
                motion::fixture::WALK,
                motion::fixture::TRANSITION,
                distance,
            )
            .map_err(|e| Refusal::Motion(format!("{e:?}")))?;
            if Rate::Full.at(distance) == Rate::Full {
                full = full.saturating_add(1);
            }
        }
        Ok(Budgets {
            bytes_per_vertex: self.budget.gpu_per_vertex(),
            all_per_vertex: self.budget.all_per_vertex(),
            joints: self.rig.len(),
            occurrences: m.occurrences().len(),
            full_rate: full,
        })
    }
}

/// An edited pose's text: the rig revision, then each joint's rotation.
pub fn pose_text(rig: &Rig, pose: &Pose) -> String {
    let mut out = String::from(POSE_HEAD);
    let _ = write!(out, "\nrig {}\n", rig.revision());
    for q in &pose.rotations {
        let [x, y, z, w] = q.to_array();
        let _ = writeln!(out, "q {x} {y} {z} {w}");
    }
    out
}

/// Reads an edited pose back, with the rig revision it was made on.
pub fn read_pose(text: &str) -> Result<(Revision, Pose), Refusal> {
    let mut lines = text.lines();
    if lines.next() != Some(POSE_HEAD) {
        return Err(Refusal::Text {
            line: 1,
            why: "not a pose",
        });
    }
    let rig = lines
        .next()
        .and_then(|l| l.strip_prefix("rig "))
        .and_then(Revision::parse)
        .ok_or(Refusal::Text {
            line: 2,
            why: "rig REVISION",
        })?;
    let mut rotations = Vec::new();
    for (i, l) in lines.enumerate() {
        let line = i.saturating_add(3);
        let words: Vec<&str> = l.split_whitespace().collect();
        let ["q", x, y, z, w] = words.as_slice() else {
            return Err(Refusal::Text {
                line,
                why: "q X Y Z W",
            });
        };
        let mut v = [0.0f32; 4];
        for (o, s) in v.iter_mut().zip([x, y, z, w]) {
            *o = s
                .parse::<f32>()
                .ok()
                .filter(|f| f.is_finite())
                .ok_or(Refusal::Text {
                    line,
                    why: "not a finite number",
                })?;
        }
        if rotations.len() >= skin::rig::MAX_JOINTS {
            return Err(Refusal::Text {
                line,
                why: "too many joints",
            });
        }
        rotations.push(Quat::from_array(v));
    }
    Ok((rig, Pose { rotations }))
}

#[cfg(test)]
mod tests;
