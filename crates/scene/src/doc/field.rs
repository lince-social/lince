//! What an op reads and what it writes, field by field (D02.6, M1.R2, M1.R3, stage 005d).
//!
//! The authority accepts an edit when no field it read was written since the version it read,
//! in place of comparing one revision of the whole document: two edits that touch different
//! fields both apply, and two that write the same field give one accepted edit and one
//! conflict. The store keeps the version of each field (the log position that last wrote it);
//! this module only says which fields an op touches.

use super::{DocOp, SlotPath};
use crate::ids::{RevisionId, SlotId};

/// One field of a model document: the unit an edit reads and writes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Field {
    /// A definition, whole.
    Definition(RevisionId),
    /// Whether a placement exists, and which definition it places.
    Placed(SlotId),
    /// A placement's pose.
    Pose(SlotId),
    /// A placement's frame parent.
    Parent(SlotId),
    /// The Record bound to a placement.
    Record(SlotId),
    /// A placement's local override of the occurrence at a path below it.
    Override(SlotId, SlotPath),
    /// The document's link to a canvas item.
    Link,
    /// The behavior model a placement's occurrence at a path below it selects (stage 006).
    Behavior(SlotId, SlotPath),
    /// The unit a placement's frame declares (stage 007).
    Unit(SlotId),
    /// The document's canvas calibration (stage 007).
    Calibration,
    /// Whether a placement hides its occurrence at a path below it (stage 076).
    Hidden(SlotId, SlotPath),
    /// A placement's support: its source edits and its named selections (stage 013).
    Support(SlotId),
    /// A placement's mount on a face of another (stage 022).
    Mount(SlotId),
    /// A placement's relations to its frame parent: its joints and mates (stage 034).
    Relations(SlotId),
    /// A placement's exact part history (stage 062).
    Shape(SlotId),
    /// A placement's analytic wall (stage 028).
    Wall(SlotId),
    /// The mates between the occurrences below a placement (stage 05).
    Mate(SlotId),
    /// The serialized physical unit fitted at a placement, and its interval (stage 01).
    Installation(SlotId),
    /// The harness a placement carries (stage 05).
    Harness(SlotId),
    /// What a placement keeps of the units that stood there: earlier intervals and wear
    /// readings (stage 01).
    Service(SlotId),
    /// A placement's local key, the name other editors bind its ports by (stage 02).
    Key(SlotId),
}

impl Field {
    /// The placement this field belongs to, if it belongs to one.
    pub fn slot(&self) -> Option<SlotId> {
        match self {
            Field::Placed(s)
            | Field::Pose(s)
            | Field::Parent(s)
            | Field::Record(s)
            | Field::Override(s, _)
            | Field::Behavior(s, _)
            | Field::Unit(s)
            | Field::Hidden(s, _)
            | Field::Support(s)
            | Field::Mount(s)
            | Field::Wall(s)
            | Field::Relations(s)
            | Field::Mate(s)
            | Field::Installation(s)
            | Field::Harness(s)
            | Field::Service(s)
            | Field::Key(s)
            | Field::Shape(s) => Some(*s),
            Field::Definition(_) | Field::Link | Field::Calibration => None,
        }
    }
}

/// Every field of a placement as `placement` holds it: what placing or removing it writes.
fn whole(slot: SlotId, placement: &super::Placement, out: &mut Vec<Field>) {
    out.extend([
        Field::Placed(slot),
        Field::Pose(slot),
        Field::Parent(slot),
        Field::Record(slot),
        Field::Unit(slot),
    ]);
    out.extend(
        placement
            .overrides
            .iter()
            .map(|o| Field::Override(slot, o.path.clone())),
    );
    out.extend(
        placement
            .behaviors
            .iter()
            .map(|s| Field::Behavior(slot, s.path.clone())),
    );
    out.extend(
        placement
            .hidden
            .iter()
            .map(|path| Field::Hidden(slot, path.clone())),
    );
    if placement.support.is_some() {
        out.push(Field::Support(slot));
    }
    if placement.mount.is_some() {
        out.push(Field::Mount(slot));
    }
    if placement.wall.is_some() {
        out.push(Field::Wall(slot));
    }
    if !placement.relations.is_empty() {
        out.push(Field::Relations(slot));
    }
    if placement.shape.is_some() {
        out.push(Field::Shape(slot));
    }
    if !placement.mates.is_empty() {
        out.push(Field::Mate(slot));
    }
    if placement.installation.is_some() {
        out.push(Field::Installation(slot));
    }
    if placement.harness.is_some() {
        out.push(Field::Harness(slot));
    }
    if !placement.service.is_empty() {
        out.push(Field::Service(slot));
    }
    if placement.key.is_some() {
        out.push(Field::Key(slot));
    }
}

/// The support an attached mount stands on: a placement it refers to.
fn support(mount: Option<&super::Mount>) -> Option<Field> {
    mount
        .filter(|m| m.attached)
        .map(|m| Field::Placed(m.support))
}

fn tidy(mut fields: Vec<Field>) -> Vec<Field> {
    fields.sort();
    fields.dedup();
    fields
}

impl DocOp {
    /// The fields this op writes, ascending.
    pub fn writes(&self) -> Vec<Field> {
        let mut out = Vec::new();
        match self {
            DocOp::Define { key, .. } | DocOp::Undefine { key, .. } => {
                out.push(Field::Definition(*key));
            }
            DocOp::Place { slot, placement } => whole(*slot, placement, &mut out),
            DocOp::Remove { slot, was } => whole(*slot, was, &mut out),
            DocOp::Move { slot, .. } => out.push(Field::Pose(*slot)),
            DocOp::Reparent { slot, .. } => out.push(Field::Parent(*slot)),
            DocOp::Override { slot, path, .. } => out.push(Field::Override(*slot, path.clone())),
            DocOp::Select { slot, path, .. } => out.push(Field::Behavior(*slot, path.clone())),
            DocOp::Bind { slot, .. } => out.push(Field::Record(*slot)),
            DocOp::Mount { slot, .. } => out.push(Field::Mount(*slot)),
            DocOp::Link { .. } => out.push(Field::Link),
            DocOp::Declare { slot, .. } => out.push(Field::Unit(*slot)),
            DocOp::Hide { slot, path, .. } => out.push(Field::Hidden(*slot, path.clone())),
            DocOp::Calibrate { .. } => out.push(Field::Calibration),
            DocOp::Support { slot, .. } => out.push(Field::Support(*slot)),
            DocOp::Wall { slot, .. } => out.push(Field::Wall(*slot)),
            DocOp::Relate { slot, .. } => out.push(Field::Relations(*slot)),
            DocOp::Shape { slot, .. } => out.push(Field::Shape(*slot)),
            DocOp::Mate { slot, .. } => out.push(Field::Mate(*slot)),
            DocOp::Install { slot, .. } => out.push(Field::Installation(*slot)),
            DocOp::Harness { slot, .. } => out.push(Field::Harness(*slot)),
            DocOp::Service { slot, .. } => out.push(Field::Service(*slot)),
            DocOp::Key { slot, .. } => out.push(Field::Key(*slot)),
        }
        tidy(out)
    }

    /// The fields this op reads, ascending: what it expects (its `from` or `was`) and what it
    /// refers to (a definition it places, a frame parent, a linked placement).
    pub fn reads(&self) -> Vec<Field> {
        let mut out = Vec::new();
        match self {
            DocOp::Define { key, definition } => {
                out.push(Field::Definition(*key));
                out.extend(definition.requires.iter().map(|r| Field::Definition(*r)));
                out.extend(
                    definition
                        .slots
                        .values()
                        .map(|s| Field::Definition(s.definition)),
                );
            }
            DocOp::Undefine { key, .. } => out.push(Field::Definition(*key)),
            DocOp::Place { slot, placement } => {
                out.push(Field::Placed(*slot));
                out.push(Field::Definition(placement.definition));
                out.extend(placement.parent.map(Field::Placed));
                out.extend(
                    placement
                        .behaviors
                        .iter()
                        .map(|s| Field::Definition(s.behavior.revision)),
                );
                out.extend(support(placement.mount.as_ref()));
            }
            DocOp::Remove { slot, was } => whole(*slot, was, &mut out),
            DocOp::Move { slot, .. } => {
                out.extend([Field::Placed(*slot), Field::Pose(*slot)]);
            }
            DocOp::Reparent { slot, to, .. } => {
                out.extend([Field::Placed(*slot), Field::Parent(*slot)]);
                out.extend(to.map(Field::Placed));
            }
            DocOp::Override { slot, path, .. } => {
                out.extend([Field::Placed(*slot), Field::Override(*slot, path.clone())]);
            }
            DocOp::Select { slot, path, to, .. } => {
                out.extend([Field::Placed(*slot), Field::Behavior(*slot, path.clone())]);
                out.extend(to.as_ref().map(|b| Field::Definition(b.revision)));
            }
            DocOp::Bind { slot, .. } => {
                out.extend([Field::Placed(*slot), Field::Record(*slot)]);
            }
            DocOp::Mount { slot, to, .. } => {
                out.extend([Field::Placed(*slot), Field::Mount(*slot)]);
                out.extend(support(to.as_ref()));
            }
            DocOp::Link { to, .. } => {
                out.push(Field::Link);
                out.extend(to.map(|l| Field::Placed(l.slot)));
            }
            DocOp::Hide { slot, path, .. } => {
                out.extend([Field::Placed(*slot), Field::Hidden(*slot, path.clone())]);
            }
            DocOp::Declare { slot, .. } => {
                out.extend([Field::Placed(*slot), Field::Unit(*slot)]);
            }
            DocOp::Calibrate { .. } => out.push(Field::Calibration),
            DocOp::Support { slot, .. } => {
                out.extend([Field::Placed(*slot), Field::Support(*slot)]);
            }
            DocOp::Wall { slot, .. } => {
                out.extend([Field::Placed(*slot), Field::Wall(*slot)]);
            }
            DocOp::Relate { slot, to, .. } => {
                // The relations, the frame parent they name and the pose they are checked at.
                out.extend([
                    Field::Placed(*slot),
                    Field::Relations(*slot),
                    Field::Parent(*slot),
                    Field::Pose(*slot),
                ]);
                out.extend(to.iter().map(|r| Field::Placed(r.with)));
            }
            DocOp::Shape { slot, .. } => {
                out.extend([Field::Placed(*slot), Field::Shape(*slot)]);
            }
            DocOp::Mate { slot, .. } => {
                out.extend([Field::Placed(*slot), Field::Mate(*slot)]);
            }
            // The one-place-at-a-time rule reads every other placement's installation when the
            // op applies; the fields named here are the placement's own: its installation, and
            // the history its wear readings must stay inside.
            DocOp::Install { slot, .. } => {
                out.extend([
                    Field::Placed(*slot),
                    Field::Installation(*slot),
                    Field::Service(*slot),
                ]);
            }
            // Its history is checked against the placement's current installation.
            DocOp::Service { slot, .. } => {
                out.extend([
                    Field::Placed(*slot),
                    Field::Service(*slot),
                    Field::Installation(*slot),
                ]);
            }
            DocOp::Harness { slot, .. } => {
                out.extend([Field::Placed(*slot), Field::Harness(*slot)]);
            }
            // Uniqueness reads every other placement's key when the op applies; the fields
            // named here are the placement's own.
            DocOp::Key { slot, .. } => {
                out.extend([Field::Placed(*slot), Field::Key(*slot)]);
            }
        }
        tidy(out)
    }
}

/// The fields `ops` write together, ascending.
pub fn writes(ops: &[DocOp]) -> Vec<Field> {
    tidy(ops.iter().flat_map(DocOp::writes).collect())
}

/// The fields `ops` read together, ascending.
pub fn reads(ops: &[DocOp]) -> Vec<Field> {
    tidy(ops.iter().flat_map(DocOp::reads).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Pose, bracket_assembly};

    #[test]
    fn moves_of_two_placements_touch_no_common_field() {
        let (doc, ids) = bracket_assembly();
        let mv = |slot: SlotId| DocOp::Move {
            slot,
            from: doc.placements[&slot].pose,
            to: Pose::IDENTITY,
        };
        let (a, b) = (mv(ids.first), mv(ids.second));
        assert_eq!(a.writes(), vec![Field::Pose(ids.first)]);
        assert_eq!(
            a.reads(),
            vec![Field::Placed(ids.first), Field::Pose(ids.first)]
        );
        assert!(
            a.writes()
                .iter()
                .all(|f| !b.reads().contains(f) && !b.writes().contains(f)),
            "neither reads what the other writes"
        );
        let bind = DocOp::Bind {
            slot: ids.first,
            from: None,
            to: Some(crate::ids::RecordId::generate()),
        };
        assert!(
            a.writes().iter().all(|f| !bind.reads().contains(f)),
            "a move and a binding of the same placement touch different fields"
        );
        assert_eq!(
            writes(&[a.clone(), a.inverse()]),
            vec![Field::Pose(ids.first)]
        );
        assert_eq!(
            reads(&[a, b]).len(),
            4,
            "each placement's existence and pose"
        );
    }
}
