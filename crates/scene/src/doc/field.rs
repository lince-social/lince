use super::{DocOp, SlotPath};
use crate::ids::{RevisionId, SlotId};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Field {
    Definition(RevisionId),
    Placed(SlotId),
    Pose(SlotId),
    Parent(SlotId),
    Record(SlotId),
    Override(SlotId, SlotPath),
    Link,
    Behavior(SlotId, SlotPath),
    Unit(SlotId),
    Calibration,
    Hidden(SlotId, SlotPath),
    Support(SlotId),
    Mount(SlotId),
    Relations(SlotId),
    Shape(SlotId),
    Wall(SlotId),
    Mate(SlotId),
    Installation(SlotId),
    Harness(SlotId),
    Service(SlotId),
    Key(SlotId),
}

impl Field {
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
            DocOp::Install { slot, .. } => {
                out.extend([
                    Field::Placed(*slot),
                    Field::Installation(*slot),
                    Field::Service(*slot),
                ]);
            }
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
            DocOp::Key { slot, .. } => {
                out.extend([Field::Placed(*slot), Field::Key(*slot)]);
            }
        }
        tidy(out)
    }
}

pub fn writes(ops: &[DocOp]) -> Vec<Field> {
    tidy(ops.iter().flat_map(DocOp::writes).collect())
}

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
