use std::fmt::{self, Write};

use lince_wire::stepping::{Stepping, Time};

use crate::anatomy::{self, Annotation, Located, Reference, Target, View};
use crate::math::Quat;
use crate::motion::{self, Motion, Rate};
use crate::skin::gpu::Budget;
use crate::skin::{self, Pose, Revision, Rig};

pub const OCCURRENCE: &str = "walker";
pub const LOW_VERTICES: usize = 24;
pub const SLOTS: usize = 4;
pub const SLOT_BYTES: usize = 16 * 1024;
pub const MAX_VIEWERS: usize = 16;
pub const MAX_VIEWS: usize = 64;
pub const UNWATCHED: f32 = motion::play::FAR * 2.0;
const POSE_HEAD: &str = "lince-pose 1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coverage {
    Surface,
    Anatomy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    Low,
    High,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Calculation {
    None,
    Kinematic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Profile {
    pub coverage: Coverage,
    pub appearance: Appearance,
    pub calculation: Calculation,
}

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

#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    Denied(&'static str),
    Unknown,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Resident {
    payload: Payload,
    bytes: usize,
    demand: u32,
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grant {
    pub anatomy: bool,
    pub private: bool,
    pub control: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Viewer {
    pub name: String,
    pub grant: Grant,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Open {
    pub viewer: String,
    pub profile: Profile,
    pub distance: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Released {
    pub bytes: usize,
    pub slots: usize,
    pub detail: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Budgets {
    pub bytes_per_vertex: usize,
    pub all_per_vertex: f64,
    pub joints: usize,
    pub occurrences: usize,
    pub full_rate: usize,
}

#[derive(Debug)]
pub struct Character {
    pub rig: Rig,
    pub budget: Budget,
    pub motion: Motion,
    pub reference: Reference,
    pub slabs: Slabs,
    pub owner: String,
    viewers: Vec<Viewer>,
    views: Vec<Option<Open>>,
}

impl Character {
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

    pub fn views(&self) -> impl Iterator<Item = (usize, &Open)> {
        self.views
            .iter()
            .enumerate()
            .filter_map(|(i, v)| v.as_ref().map(|v| (i, v)))
    }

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

    pub fn advance(&mut self, t: Time) -> u32 {
        self.motion.advance_to(t).work
    }

    pub fn pose(&self) -> Pose {
        self.motion
            .occurrences()
            .first()
            .map_or_else(|| Pose::rest(self.rig.len()), |o| o.pose.clone())
    }

    pub fn updates(&self) -> u64 {
        self.motion.occurrences().first().map_or(0, |o| o.updates)
    }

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

    pub fn context(&self, viewer: &str) -> Result<Vec<String>, Refusal> {
        let grant = self.viewer(viewer)?.grant;
        if !grant.anatomy {
            return Err(Refusal::Denied("this viewer may not see the anatomy"));
        }
        Ok(self.reference.context(grant.private))
    }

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

pub fn pose_text(rig: &Rig, pose: &Pose) -> String {
    let mut out = String::from(POSE_HEAD);
    let _ = write!(out, "\nrig {}\n", rig.revision());
    for q in &pose.rotations {
        let [x, y, z, w] = q.to_array();
        let _ = writeln!(out, "q {x} {y} {z} {w}");
    }
    out
}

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
