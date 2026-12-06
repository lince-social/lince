//! Supports and the named selections kept on them (stage 013; D04.3, 04.T01, 04.T04, R0147 to
//! R0149).
//!
//! A placement may carry a [`Support`]: a source whose faces have stable ids, kept as the edits
//! made to it since its base ([`SourceEdit`]), and the named selections made on it. The source's
//! revision is the count of its edits. A [`NamedSelection`] holds:
//!
//! - its faces by **stable id**, never by triangle index: a pick names a triangle of the
//!   buffers as they stand, and the id of the face there is what is kept, so a reordering of the
//!   buffers leaves the selection as it was;
//! - the cardinality its selector declares ([`Cardinality`]): one face, or any number;
//! - the source revision it last resolved at, which is where its correspondence starts;
//! - its last pose: where its faces stood, in the support's frame, when it last resolved, so a
//!   selection whose faces have no single successor keeps a place to be repaired from.
//!
//! The geometry and the resolution through the maps the source's operators return are
//! `lince-journal`'s `model::selections`; this module holds and checks the data. Every change is
//! one [`super::DocOp::Support`] of the whole support, guarded by what it replaces.

use super::{DocError, Pose, valid_text};
use crate::model::Text;

/// The most edits a support's source keeps.
pub const MAX_SOURCE_EDITS: usize = 32;
/// The most named selections one support holds.
pub const MAX_NAMED: usize = 16;
/// The most faces one named selection holds.
pub const MAX_NAMED_FACES: usize = 64;

/// One edit of a support's source, replayed in order over its base.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SourceEdit {
    /// The faces' order in the buffers turns by `by` places and reverses: every face keeps its
    /// id, so the edit is harmless to a selection.
    Reorder { by: u32 },
    /// The face with stable id `face` is cut into three around its centroid; the pieces get new
    /// ids.
    Split { face: u32 },
}

/// How many faces a selector names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cardinality {
    /// Exactly one face: a split of it has no single successor, and the selection waits for
    /// repair.
    One,
    /// One face or more: a split member is followed into all its pieces.
    Many,
}

/// A named selection on a support.
#[derive(Clone, Debug, PartialEq)]
pub struct NamedSelection {
    pub name: Text,
    /// Its faces by stable id, ascending.
    pub faces: Vec<u32>,
    pub cardinality: Cardinality,
    /// The source revision it last resolved at.
    pub revision: u32,
    /// Where its faces stood when it last resolved, in the support's frame.
    pub last: Pose,
}

/// A placement's source with stable face ids, and the named selections on it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Support {
    /// The source's edits since its base, in order.
    pub edits: Vec<SourceEdit>,
    /// The named selections on it, by name, ascending.
    pub named: Vec<NamedSelection>,
}

impl Support {
    /// The source's revision: how many edits it has had.
    pub fn revision(&self) -> u32 {
        u32::try_from(self.edits.len()).unwrap_or(u32::MAX)
    }

    /// The named selection called `name`.
    pub fn named(&self, name: &str) -> Option<&NamedSelection> {
        self.named.iter().find(|n| &*n.name == name)
    }

    /// The same support with `selection` in place of the one of its name, or added.
    pub fn with(&self, selection: NamedSelection) -> Support {
        let mut out = self.clone();
        match out.named.binary_search_by(|n| n.name.cmp(&selection.name)) {
            Ok(at) => out.named[at] = selection,
            Err(at) => out.named.insert(at, selection),
        }
        out
    }

    /// The same support without the named selection called `name`.
    pub fn without(&self, name: &str) -> Support {
        let mut out = self.clone();
        out.named.retain(|n| &*n.name != name);
        out
    }

    /// The same support after one more source edit.
    pub fn edited(&self, edit: SourceEdit) -> Support {
        let mut out = self.clone();
        out.edits.push(edit);
        out
    }
}

/// Checks a support's bounds and order. Whether its faces exist in the source is the
/// resolution's to say: a face the source lacks resolves as absent, visibly.
pub(super) fn check_support(support: &Support) -> Result<(), DocError> {
    if support.edits.len() > MAX_SOURCE_EDITS {
        return Err(DocError::Invalid(
            "a support's source keeps at most 32 edits",
        ));
    }
    if support.named.len() > MAX_NAMED || support.named.windows(2).any(|w| w[0].name >= w[1].name) {
        return Err(DocError::Invalid(
            "a support holds at most 16 named selections, in name order",
        ));
    }
    for n in &support.named {
        if !valid_text(&n.name) {
            return Err(DocError::Invalid(
                "a named selection needs a name of 1 to 128 bytes",
            ));
        }
        if n.faces.is_empty()
            || n.faces.len() > MAX_NAMED_FACES
            || n.faces.windows(2).any(|w| w[0] >= w[1])
        {
            return Err(DocError::Invalid(
                "a named selection holds 1 to 64 faces by stable id, ascending",
            ));
        }
        if n.cardinality == Cardinality::One && n.faces.len() != 1 {
            return Err(DocError::Invalid(
                "a one-face selection holds exactly one face",
            ));
        }
        if n.revision > support.revision() {
            return Err(DocError::Invalid(
                "a named selection resolved at a revision its source has had",
            ));
        }
        if !n.last.valid() {
            return Err(DocError::Invalid(
                "a named selection's last pose is finite, with a unit rotation",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Coordinate, DocOp, Field, Placement, grid};
    use crate::ids::SlotId;

    fn named(name: &str, faces: Vec<u32>, cardinality: Cardinality) -> NamedSelection {
        NamedSelection {
            name: Text::from(name),
            faces,
            cardinality,
            revision: 0,
            last: Pose::at([Coordinate::binary(0.1); 3]),
        }
    }

    #[test]
    fn named_selections_stay_in_name_order_and_bounds_are_checked() {
        let support = Support::default()
            .with(named("Upper band", vec![6, 7], Cardinality::Many))
            .with(named("Handle face", vec![7], Cardinality::One));
        assert_eq!(
            support.named.iter().map(|n| &*n.name).collect::<Vec<_>>(),
            ["Handle face", "Upper band"]
        );
        assert!(check_support(&support).is_ok());
        let replaced = support.with(named("Handle face", vec![12], Cardinality::One));
        assert_eq!(replaced.named.len(), 2);
        assert_eq!(
            replaced.named("Handle face").map(|n| n.faces.clone()),
            Some(vec![12])
        );
        assert_eq!(support.without("Upper band").named.len(), 1);

        let two = support.with(named("Handle face", vec![7, 8], Cardinality::One));
        assert!(
            check_support(&two).is_err(),
            "one face for a one-face selection"
        );
        let unsorted = support.with(named("Upper band", vec![8, 7], Cardinality::Many));
        assert!(check_support(&unsorted).is_err());
        let ahead = Support {
            named: vec![NamedSelection {
                revision: 1,
                ..named("Ahead", vec![1], Cardinality::One)
            }],
            ..Support::default()
        };
        assert!(
            check_support(&ahead).is_err(),
            "no revision the source has not had"
        );
        assert_eq!(
            check_support(&ahead.edited(SourceEdit::Reorder { by: 1 })),
            Ok(())
        );
    }

    #[test]
    fn a_support_edit_is_one_guarded_field_with_its_inverse() {
        let mut doc = grid(2, 1);
        let slot = *doc.placements.keys().next().expect("a placement");
        let to = Support::default().with(named("Handle face", vec![7], Cardinality::One));
        let op = DocOp::Support {
            slot,
            from: None,
            to: Some(to.clone()),
        };
        assert_eq!(op.writes(), vec![Field::Support(slot)]);
        assert_eq!(op.reads(), vec![Field::Placed(slot), Field::Support(slot)]);
        let before = doc.clone();
        let inverse = op.apply(&mut doc).expect("applied");
        assert_eq!(inverse, op.inverse());
        assert_eq!(doc.placements[&slot].support.as_ref(), Some(&to));
        assert!(doc.validate().is_ok());
        assert_eq!(
            op.apply(&mut doc),
            Err(DocError::Changed(slot.pid())),
            "a stale support edit is refused"
        );
        inverse.apply(&mut doc).expect("undone");
        assert_eq!(doc, before);

        let mut placed = Placement::new(doc.placements[&slot].definition, Pose::IDENTITY);
        placed.support = Some(to);
        let other = SlotId::generate();
        let place = DocOp::Place {
            slot: other,
            placement: placed,
        };
        assert!(place.writes().contains(&Field::Support(other)));
        place.apply(&mut doc).expect("placed with its support");
    }
}
