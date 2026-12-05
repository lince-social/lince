//! A model document's frames as the one frame forest (stage 007; M3.R1, M3.R4, D03.1, D03.2).
//!
//! Every placement of a `lince_scene::doc::Document` is a frame: its pose to its frame parent
//! (or to the document's root) is the placement's pose, a cell and an offset as in `WorldPos`,
//! an `f64` quaternion and a uniform scale, written in the parent's unit; its own unit is the one
//! it declares, else one metre. The document's root is a frame of one metre. Nothing here is a
//! second frame model: the forest is [`Frames`], relative poses go through the nearest common
//! ancestor ([`Frames::rel`]) and their error is stated per level ([`Frames::budget`]).
//!
//! A measurement between two placements is taken in a chosen frame — the local frame of the
//! feature, normally — and never passes through one absolute origin (M3.R6).

use super::frame::{DQuat, Decimal, FrameId, FrameKey, FramePose, Frames, PathError, Point, Unit};
use crate::math::DVec3;
use lince_scene::doc::{self, Document, FrameUnit};
use lince_scene::ids::SlotId;
use std::collections::HashMap;

/// The key of a document's root frame.
pub const ROOT_KEY: FrameKey = FrameKey(0);
/// How much room a frame's reach leaves around what it holds.
const REACH_MARGIN: f64 = 1.25;

/// A placement's frame key: its slot's 16 bytes folded to 8.
pub fn key(slot: SlotId) -> FrameKey {
    let bits = slot.0.0;
    FrameKey((bits as u64) ^ ((bits >> 64) as u64))
}

/// The world's form of a declared unit: the same exact decimal and the same binary value, so a
/// unit is rounded once, in the document.
pub fn unit(declared: FrameUnit) -> Unit {
    let d: doc::Decimal = declared.metres;
    Unit {
        authored: Decimal::new(
            i64::try_from(d.mantissa).unwrap_or(i64::MAX),
            -i32::from(d.scale),
        ),
        metres: declared.to_metres(),
    }
}

/// A distance between two points, measured in one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measured {
    /// In the measuring frame's units.
    pub units: f64,
    pub metres: f64,
    /// The stated error of the distance, measuring frame's units: both points' budgets.
    pub budget: f64,
    /// The longer of the two points' paths into the measuring frame.
    pub levels: usize,
}

/// A document's frames: the forest, its root, and each placement's frame.
#[derive(Clone, Debug)]
pub struct DocFrames {
    pub frames: Frames,
    pub root: FrameId,
    slots: HashMap<SlotId, FrameId>,
}

impl DocFrames {
    /// The frames of `doc`. A placement whose frame parent is not placed is left out.
    pub fn of(doc: &Document) -> DocFrames {
        let mut frames = Frames::new();
        let root = frames.add(
            ROOT_KEY,
            "root",
            None,
            Unit::metre(),
            FramePose::at(DVec3::ZERO),
            f64::INFINITY,
        );
        let mut slots: HashMap<SlotId, FrameId> = HashMap::with_capacity(doc.placements.len());
        let mut pending: Vec<SlotId> = doc.placements.keys().copied().collect();
        // Parents before their children: at most one pass per level of nesting.
        loop {
            let before = pending.len();
            pending.retain(|slot| {
                let Some(p) = doc.placements.get(slot) else {
                    return false;
                };
                let parent = match p.parent {
                    None => Some(root),
                    Some(s) => slots.get(&s).copied(),
                };
                let Some(parent) = parent else {
                    return true;
                };
                let name = doc
                    .definitions
                    .get(&p.definition)
                    .map(|d| d.name.to_string())
                    .unwrap_or_default();
                let [x, y, z, w] = p.pose.rotation;
                let pose = FramePose {
                    at: p.pose.at,
                    rot: DQuat { x, y, z, w },
                    scale: p.pose.scale,
                };
                let id = frames.add(
                    key(*slot),
                    &name,
                    Some(parent),
                    unit(p.frame_unit()),
                    pose,
                    0.0,
                );
                slots.insert(*slot, id);
                false
            });
            if pending.is_empty() || pending.len() == before {
                break;
            }
        }
        // Each frame's reach holds its children's origins and reaches; children come after
        // their parents, so the last frames are settled first.
        let ids: Vec<FrameId> = frames.iter().map(|(id, _)| id).collect();
        for &id in ids.iter().rev() {
            if id == root {
                continue;
            }
            let reach = frames
                .get(id)
                .children
                .iter()
                .map(|&c| {
                    let t = frames.to_parent(c);
                    t.trans.length() + frames.get(c).reach * t.scale
                })
                .fold(0.0f64, f64::max);
            frames.set_reach(id, reach * REACH_MARGIN);
        }
        DocFrames {
            frames,
            root,
            slots,
        }
    }

    /// The frame of placement `slot`.
    pub fn frame(&self, slot: SlotId) -> Option<FrameId> {
        self.slots.get(&slot).copied()
    }

    /// The frame of `slot`, or the root for `None`.
    pub fn frame_or_root(&self, slot: Option<SlotId>) -> Option<FrameId> {
        match slot {
            None => Some(self.root),
            Some(s) => self.frame(s),
        }
    }

    /// The distance between the origins of frames `a` and `b`, measured in frame `within`, with
    /// its stated error. Past [`super::frame::MAX_LEVELS`] levels it reports the limit.
    pub fn measure(&self, a: FrameId, b: FrameId, within: FrameId) -> Result<Measured, PathError> {
        let at = |frame| Point {
            frame,
            at: DVec3::ZERO,
        };
        let (units, metres) = self.frames.measure(at(a), at(b), within)?;
        let ba = self.frames.budget(a, within, DVec3::ZERO)?;
        let bb = self.frames.budget(b, within, DVec3::ZERO)?;
        Ok(Measured {
            units,
            metres,
            budget: ba.units + bb.units,
            levels: ba.levels.max(bb.levels),
        })
    }
}
