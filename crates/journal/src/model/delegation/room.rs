use std::collections::BTreeMap;

use lince_scene::doc::{
    Coordinate, Decimal, Definition, DefinitionKind, Document, Placement, Pose,
};
use lince_scene::ids::{DocumentId, ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;

use crate::codec::{Codec, Decoded, Reader, Writer};

pub const MAX_ASSETS: usize = 32;

#[derive(Clone, Debug, PartialEq)]
pub struct Room {
    pub frame: SlotId,
    pub min: [f64; 3],
    pub max: [f64; 3],
    pub assets: Vec<RevisionId>,
}

impl Room {
    pub fn valid(&self) -> bool {
        (0..3).all(|i| {
            self.min[i].is_finite() && self.max[i].is_finite() && self.min[i] < self.max[i]
        })
    }

    pub fn contains(&self, at: &[Coordinate; 3]) -> bool {
        (0..3).all(|i| at[i].valid() && at[i].metres >= self.min[i] && at[i].metres <= self.max[i])
    }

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

pub const ROOM_MIN: [f64; 3] = [0.0, 0.0, 0.0];
pub const ROOM_MAX: [f64; 3] = [4.0, 2.7, 5.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoomFixture {
    pub catalogue: DocumentId,
    pub room_part: RevisionId,
    pub sofa: RevisionId,
    pub table: RevisionId,
    pub lamp: RevisionId,
    pub rug_part: RevisionId,
    pub piano: RevisionId,
    pub room: SlotId,
    pub hall: SlotId,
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

pub fn tenths(mantissa: i128) -> Coordinate {
    Coordinate::typed(Decimal { mantissa, scale: 1 })
}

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
