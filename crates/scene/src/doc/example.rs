//! The bracket assembly of stage 005c: an assembly that is a definition, placed twice.
//!
//! "Bracket" and "Screw" are parts. "Bracket assembly" holds the bracket in a slot at its
//! origin, and the screw in a slot parented to the bracket's: four centimetres above it,
//! turned a quarter about X. The assembly is placed twice in the document, half a metre
//! apart, so the screw has two occurrences that one slot path tells apart from the placement.

use std::collections::BTreeMap;

use super::{
    Coordinate, Decimal, Definition, DefinitionKind, Document, Placement, Pose, Slot, from_degrees,
};
use crate::ids::{ObjectId, RevisionId, SlotId};
use crate::model::Text;

/// The turn of the screw in the assembly, in degrees about X, Y and Z.
pub const SCREW_TURN: [f64; 3] = [90.0, 0.0, 0.0];

/// The identities of the bracket assembly's document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BracketAssembly {
    pub bracket: RevisionId,
    pub screw: RevisionId,
    pub assembly: RevisionId,
    /// The assembly's slot of the bracket.
    pub plate: SlotId,
    /// The assembly's slot of the screw, parented to the plate's.
    pub bolt: SlotId,
    /// The two placements of the assembly.
    pub first: SlotId,
    pub second: SlotId,
}

fn part(name: &str, slots: BTreeMap<SlotId, Slot>) -> Definition {
    Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind: DefinitionKind::Part,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots,
    }
}

fn typed(mantissa: i128, scale: u8) -> Coordinate {
    Coordinate::typed(Decimal { mantissa, scale })
}

/// A new document holding the bracket assembly placed twice, and its identities.
pub fn bracket_assembly() -> (Document, BracketAssembly) {
    let ids = BracketAssembly {
        bracket: RevisionId::generate(),
        screw: RevisionId::generate(),
        assembly: RevisionId::generate(),
        plate: SlotId::generate(),
        bolt: SlotId::generate(),
        first: SlotId::generate(),
        second: SlotId::generate(),
    };
    let zero = Coordinate::binary(0.0);
    let mut doc = Document::new();
    doc.definitions
        .insert(ids.bracket, part("Bracket", BTreeMap::new()));
    doc.definitions
        .insert(ids.screw, part("Screw", BTreeMap::new()));
    let slots = BTreeMap::from([
        (
            ids.plate,
            Slot {
                definition: ids.bracket,
                pose: Pose::IDENTITY,
                parent: None,
            },
        ),
        (
            ids.bolt,
            Slot {
                definition: ids.screw,
                pose: Pose::at([zero, zero, typed(4, 2)]).turned_to(from_degrees(SCREW_TURN)),
                parent: Some(ids.plate),
            },
        ),
    ]);
    doc.definitions
        .insert(ids.assembly, part("Bracket assembly", slots));
    doc.placements
        .insert(ids.first, Placement::new(ids.assembly, Pose::at([zero; 3])));
    doc.placements.insert(
        ids.second,
        Placement::new(ids.assembly, Pose::at([typed(5, 1), zero, zero])),
    );
    (doc, ids)
}
