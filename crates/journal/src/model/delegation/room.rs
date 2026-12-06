//! Furnishing a room (stage 041; D02.7, D04.8; task 07.T08): a delegation whose scope is one room
//! frame, the box an Actor may place in and the supplied assets it may place there.
//!
//! A [`Room`] names the room's frame placement, the box (in that frame's coordinates) every piece
//! an Actor places, copies or moves in it must stand in, and the definitions it may place there:
//! real assets of the document, here supplied by a furniture catalogue. [`super::Desk::furnish`]
//! grants it; the Actor then sees, beside its scope's targets, the [`super::Asset`]s it may place
//! and an [`super::Operation::Place`] for each, in the room's frame, through the same offer, the
//! same command and the same receipts as the native controls. The room's own placement is
//! readable, never editable by the Actor.
//!
//! [`furnished_room`] is the fixture: a living room four metres wide, 2.7 high and five deep with
//! a rug in it, a hall beside it, and a catalogue of a sofa, a table, a lamp and a piano, the
//! piano supplied but not permitted ([`grant`]).

use std::collections::BTreeMap;

use lince_scene::doc::{
    Coordinate, Decimal, Definition, DefinitionKind, Document, Placement, Pose,
};
use lince_scene::ids::{DocumentId, ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;

use crate::codec::{Codec, Decoded, Reader, Writer};

/// The most assets one room grant permits.
pub const MAX_ASSETS: usize = 32;

/// The room a furnishing delegation covers: its frame, the box pieces stand in and the assets
/// it permits.
#[derive(Clone, Debug, PartialEq)]
pub struct Room {
    /// The room's placement, whose frame the pieces are posed in.
    pub frame: SlotId,
    /// The box every piece stands in, in the room frame's coordinates, lowest corner first.
    pub min: [f64; 3],
    pub max: [f64; 3],
    /// The definitions the Actor may place there, in the order granted.
    pub assets: Vec<RevisionId>,
}

impl Room {
    /// Whether the box is finite and not empty.
    pub fn valid(&self) -> bool {
        (0..3).all(|i| {
            self.min[i].is_finite() && self.max[i].is_finite() && self.min[i] < self.max[i]
        })
    }

    /// Whether `at`, in the room frame's coordinates, stands in the box.
    pub fn contains(&self, at: &[Coordinate; 3]) -> bool {
        (0..3).all(|i| at[i].valid() && at[i].metres >= self.min[i] && at[i].metres <= self.max[i])
    }

    /// The box's sides, in the room frame's coordinates.
    pub fn size(&self) -> [f64; 3] {
        [0, 1, 2].map(|i| self.max[i] - self.min[i])
    }
}

impl Codec for Room {
    fn put(&self, w: &mut Writer<'_>) {
        w.put(&self.frame);
        for v in self.min.iter().chain(self.max.iter()) {
            w.f64(*v);
        }
        w.put(&self.assets);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let frame = r.get()?;
        let mut min = [0.0; 3];
        let mut max = [0.0; 3];
        for v in min.iter_mut().chain(max.iter_mut()) {
            *v = r.f64()?;
        }
        Ok(Room {
            frame,
            min,
            max,
            assets: r.get()?,
        })
    }
}

/// A room granted to the Actor of one delegation.
#[derive(Clone, Debug, PartialEq)]
pub struct Furnishing {
    pub delegation: Text,
    pub room: Room,
}

impl Codec for Furnishing {
    fn put(&self, w: &mut Writer<'_>) {
        w.text(&self.delegation);
        self.room.put(w);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Furnishing {
            delegation: r.text()?,
            room: r.get()?,
        })
    }
}

/// The lowest corner of the fixture's living room, and its highest, in metres of its frame.
pub const ROOM_MIN: [f64; 3] = [0.0, 0.0, 0.0];
pub const ROOM_MAX: [f64; 3] = [4.0, 2.7, 5.0];

/// The identities of the furnished room fixture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoomFixture {
    /// The catalogue document that supplies the furniture.
    pub catalogue: DocumentId,
    /// "Room", placed twice: the living room and the hall.
    pub room_part: RevisionId,
    pub sofa: RevisionId,
    pub table: RevisionId,
    pub lamp: RevisionId,
    pub rug_part: RevisionId,
    /// Supplied by the catalogue, not permitted by the grant.
    pub piano: RevisionId,
    /// The living room, at the root's origin.
    pub room: SlotId,
    /// The hall, six metres along X, outside the grant.
    pub hall: SlotId,
    /// The rug, in the living room's frame.
    pub rug: SlotId,
}

fn definition(name: &str, source: Option<DocumentId>) -> Definition {
    Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind: DefinitionKind::Part,
        source,
        requires: Vec::new(),
        local_only: false,
        slots: BTreeMap::new(),
    }
}

/// A coordinate typed as `mantissa` tenths of a metre.
pub fn tenths(mantissa: i128) -> Coordinate {
    Coordinate::typed(Decimal { mantissa, scale: 1 })
}

/// A new document holding the furnished room fixture, and its identities.
pub fn furnished_room() -> (Document, RoomFixture) {
    let ids = RoomFixture {
        catalogue: DocumentId::generate(),
        room_part: RevisionId::generate(),
        sofa: RevisionId::generate(),
        table: RevisionId::generate(),
        lamp: RevisionId::generate(),
        rug_part: RevisionId::generate(),
        piano: RevisionId::generate(),
        room: SlotId::generate(),
        hall: SlotId::generate(),
        rug: SlotId::generate(),
    };
    let mut doc = Document::new();
    let supplied = Some(ids.catalogue);
    doc.definitions
        .insert(ids.room_part, definition("Room", None));
    for (key, name) in [
        (ids.sofa, "Sofa"),
        (ids.table, "Table"),
        (ids.lamp, "Lamp"),
        (ids.rug_part, "Rug"),
        (ids.piano, "Piano"),
    ] {
        doc.definitions.insert(key, definition(name, supplied));
    }
    doc.placements.insert(
        ids.room,
        Placement::new(ids.room_part, Pose::at([tenths(0); 3])),
    );
    doc.placements.insert(
        ids.hall,
        Placement::new(ids.room_part, Pose::at([tenths(60), tenths(0), tenths(0)])),
    );
    let mut rug = Placement::new(ids.rug_part, Pose::at([tenths(20), tenths(0), tenths(25)]));
    rug.parent = Some(ids.room);
    doc.placements.insert(ids.rug, rug);
    (doc, ids)
}

/// The fixture's grant: the living room's box, with the sofa, the table and the lamp permitted.
pub fn grant(ids: &RoomFixture) -> Room {
    Room {
        frame: ids.room,
        min: ROOM_MIN,
        max: ROOM_MAX,
        assets: vec![ids.sofa, ids.table, ids.lamp],
    }
}

#[cfg(test)]
mod tests;
