use super::frame::{DQuat, Decimal, FrameId, FrameKey, FramePose, Frames, PathError, Point, Unit};
use crate::math::DVec3;
use lince_scene::doc::{self, Document, FrameUnit};
use lince_scene::ids::SlotId;
use std::collections::HashMap;

pub const ROOT_KEY: FrameKey = FrameKey(0);
const REACH_MARGIN: f64 = 1.25;

pub fn key(slot: SlotId) -> FrameKey {
    let bits = slot.0.0;
    FrameKey((bits as u64) ^ ((bits >> 64) as u64))
}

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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measured {
    pub units: f64,
    pub metres: f64,
    pub budget: f64,
    pub levels: usize,
}

#[derive(Clone, Debug)]
pub struct DocFrames {
    pub frames: Frames,
    pub root: FrameId,
    slots: HashMap<SlotId, FrameId>,
}

impl DocFrames {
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

    pub fn frame(&self, slot: SlotId) -> Option<FrameId> {
        self.slots.get(&slot).copied()
    }

    pub fn frame_or_root(&self, slot: Option<SlotId>) -> Option<FrameId> {
        match slot {
            None => Some(self.root),
            Some(s) => self.frame(s),
        }
    }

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
