use std::collections::BTreeMap;

use super::{
    Coordinate, Decimal, Definition, DefinitionKind, DocError, DocOp, Document, FrameUnit,
    MAX_SCALE, Placement, Pose,
};
use crate::ids::{ObjectId, RevisionId, SlotId};
use crate::model::Text;

pub const POINT: Decimal = Decimal {
    mantissa: 1,
    scale: 9,
};
pub const PROBE_A: Decimal = Decimal {
    mantissa: 4,
    scale: 1,
};
pub const PROBE_B: Decimal = Decimal {
    mantissa: 40_002,
    scale: 5,
};

pub const DISPLAY_UNITS: [(&str, FrameUnit); 4] = [
    (
        "nm",
        FrameUnit::of(Decimal {
            mantissa: 1,
            scale: 9,
        }),
    ),
    (
        "pm",
        FrameUnit::of(Decimal {
            mantissa: 1,
            scale: 12,
        }),
    ),
    (
        "Å",
        FrameUnit::of(Decimal {
            mantissa: 1,
            scale: 10,
        }),
    ),
    (
        "m",
        FrameUnit::of(Decimal {
            mantissa: 1,
            scale: 0,
        }),
    ),
];

pub fn display_unit(name: &str) -> Option<FrameUnit> {
    DISPLAY_UNITS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, u)| *u)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Specimen {
    pub specimen: SlotId,
    pub point: SlotId,
    pub probes: [SlotId; 2],
}

pub const SPECIMEN_PARTS: [&str; 4] = ["Specimen", "Point fixture", "Probe A", "Probe B"];

fn named(doc: &Document, name: &str) -> Option<SlotId> {
    doc.placements
        .iter()
        .find(|(_, p)| {
            doc.definitions
                .get(&p.definition)
                .is_some_and(|d| &*d.name == name)
        })
        .map(|(slot, _)| *slot)
}

impl Specimen {
    pub fn find(doc: &Document) -> Option<Specimen> {
        Some(Specimen {
            specimen: named(doc, SPECIMEN_PARTS[0])?,
            point: named(doc, SPECIMEN_PARTS[1])?,
            probes: [
                named(doc, SPECIMEN_PARTS[2])?,
                named(doc, SPECIMEN_PARTS[3])?,
            ],
        })
    }

    pub fn occurrences(&self) -> [SlotId; 3] {
        [self.point, self.probes[0], self.probes[1]]
    }
}

fn part(name: &str) -> Definition {
    Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind: DefinitionKind::Part,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots: BTreeMap::new(),
    }
}

fn typed(mantissa: i128, scale: u8) -> Coordinate {
    Coordinate::typed(Decimal { mantissa, scale })
}

pub fn specimen() -> (Document, Specimen) {
    let mut doc = Document::new();
    let mut define = |name: &str| {
        let key = RevisionId::generate();
        doc.definitions.insert(key, part(name));
        key
    };
    let defs = SPECIMEN_PARTS.map(&mut define);
    let ids = Specimen {
        specimen: SlotId::generate(),
        point: SlotId::generate(),
        probes: [SlotId::generate(), SlotId::generate()],
    };
    let zero = typed(0, 0);
    let placements = [
        (
            ids.specimen,
            defs[0],
            Pose::at([typed(25, 2), typed(75, 2), typed(1, 0)]),
            None,
            Some(FrameUnit::power_of_ten(-9)),
        ),
        (
            ids.point,
            defs[1],
            Pose::at([typed(40, 0), typed(25, 0), zero]),
            Some(ids.specimen),
            None,
        ),
        (
            ids.probes[0],
            defs[2],
            Pose::at([Coordinate::typed(PROBE_A), typed(10, 0), zero]),
            Some(ids.specimen),
            None,
        ),
        (
            ids.probes[1],
            defs[3],
            Pose::at([Coordinate::typed(PROBE_B), typed(14, 0), zero]),
            Some(ids.specimen),
            None,
        ),
    ];
    for (slot, definition, pose, parent, unit) in placements {
        doc.placements.insert(
            slot,
            Placement {
                parent,
                unit,
                ..Placement::new(definition, pose)
            },
        );
    }
    (doc, ids)
}

pub fn convert(value: Decimal, from: FrameUnit, to: FrameUnit) -> Option<Decimal> {
    let (a, b) = (from.metres, to.metres);
    if a.mantissa <= 0 || b.mantissa <= 0 {
        return None;
    }
    let mut num = value.mantissa.checked_mul(a.mantissa)?;
    let mut scale = i32::from(value.scale) + i32::from(a.scale) - i32::from(b.scale);
    while num.checked_rem(b.mantissa)? != 0 {
        num = num.checked_mul(10)?;
        scale = scale.checked_add(1)?;
        if scale > i32::from(MAX_SCALE) {
            return None;
        }
    }
    let mut mantissa = num.checked_div(b.mantissa)?;
    while scale < 0 {
        mantissa = mantissa.checked_mul(10)?;
        scale = scale.checked_add(1)?;
    }
    while scale > 0 && mantissa.checked_rem(10)? == 0 {
        mantissa = mantissa.checked_div(10)?;
        scale = scale.checked_sub(1)?;
    }
    let scale = u8::try_from(scale).ok().filter(|s| *s <= MAX_SCALE)?;
    Some(Decimal { mantissa, scale })
}

pub fn same_value(a: Decimal, b: Decimal) -> bool {
    let scale = a.scale.max(b.scale);
    match (a.rescale(scale), b.rescale(scale)) {
        (Some(x), Some(y)) => x.mantissa == y.mantissa,
        _ => false,
    }
}

pub fn exact_metres(value: Decimal, unit: FrameUnit) -> Option<Decimal> {
    convert(value, unit, FrameUnit::METRE)
}

pub fn reexpress(doc: &Document, slot: SlotId, to: FrameUnit) -> Result<Vec<DocOp>, DocError> {
    let held = doc
        .placements
        .get(&slot)
        .ok_or(DocError::Missing(slot.pid()))?;
    if !to.valid() {
        return Err(DocError::Invalid(
            "a frame's unit is exact metres per unit, from a femtometre to 10^21 m",
        ));
    }
    let from = held.frame_unit();
    let ratio = from.to_metres() / to.to_metres();
    let mut ops = vec![DocOp::Declare {
        slot,
        from: held.unit,
        to: Some(to),
    }];
    for (child, p) in doc
        .placements
        .iter()
        .filter(|(_, p)| p.parent == Some(slot))
    {
        let mut coordinates = p.pose.coordinates();
        for c in &mut coordinates {
            *c = match c.typed {
                Some(d) => Coordinate::typed(convert(d, from, to).ok_or(DocError::Invalid(
                    "a typed coordinate has no exact decimal in the new unit",
                ))?),
                None => Coordinate::binary(c.metres * ratio),
            };
        }
        ops.push(DocOp::Move {
            slot: *child,
            from: p.pose,
            to: p.pose.moved_to(coordinates),
        });
    }
    Ok(ops)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{apply_all, inverses};

    fn d(mantissa: i128, scale: u8) -> Decimal {
        Decimal { mantissa, scale }
    }

    fn unit(name: &str) -> FrameUnit {
        display_unit(name).expect("a display unit")
    }

    #[test]
    fn the_specimen_is_valid_and_found_by_name() {
        let (doc, ids) = specimen();
        assert_eq!(doc.validate(), Ok(()));
        assert_eq!(Specimen::find(&doc), Some(ids));
        assert_eq!(doc.placements[&ids.specimen].frame_unit().symbol(), "nm");
        assert_eq!(doc.pose_unit(ids.probes[0]).symbol(), "nm");
        let [a, b] = ids.probes.map(|p| doc.placements[&p].pose.coordinates()[0]);
        assert_eq!(a.typed, Some(PROBE_A));
        assert_eq!(b.typed, Some(PROBE_B));
        assert_ne!(a.metres, b.metres, "two binary values");
    }

    #[test]
    fn units_convert_exactly_and_back() {
        let nm = unit("nm");
        assert_eq!(convert(PROBE_B, nm, unit("pm")), Some(d(40_002, 2)));
        assert_eq!(convert(PROBE_B, nm, unit("Å")), Some(d(40_002, 4)));
        assert_eq!(convert(PROBE_B, nm, unit("m")), Some(d(40_002, 14)));
        assert_eq!(convert(PROBE_A, nm, unit("pm")), Some(d(400, 0)));
        for (_, u) in DISPLAY_UNITS {
            for v in [PROBE_A, PROBE_B] {
                let there = convert(v, nm, u).expect("exact");
                let back = convert(there, u, nm).expect("exact");
                assert!(same_value(back, v), "{v} through {u:?}");
            }
            assert!(!same_value(
                convert(PROBE_A, nm, u).expect("exact"),
                convert(PROBE_B, nm, u).expect("exact")
            ));
        }
        let three = FrameUnit::of(d(3, 9));
        assert_eq!(convert(d(1, 0), nm, three), None);
        assert_eq!(
            convert(d(25, 2), nm, FrameUnit::of(d(5, 10))),
            Some(d(5, 1))
        );
        assert!(same_value(d(4, 1), d(400, 3)));
        assert!(!same_value(PROBE_A, PROBE_B));
    }

    #[test]
    fn reexpressing_the_specimen_keeps_every_authored_dimension() {
        let (mut doc, ids) = specimen();
        let before = doc.clone();
        let metres = |doc: &Document, slot: SlotId| {
            let unit = doc.pose_unit(slot);
            doc.placements[&slot]
                .pose
                .coordinates()
                .map(|c| exact_metres(c.typed.expect("typed"), unit).expect("exact"))
        };
        let exact: Vec<_> = ids.occurrences().iter().map(|s| metres(&doc, *s)).collect();
        let ops = reexpress(&doc, ids.specimen, unit("pm")).expect("exact");
        assert_eq!(ops.len(), 4);
        let undo = apply_all(&mut doc, &ops).expect("applies");
        assert_eq!(undo, inverses(&ops));
        assert_eq!(doc.validate(), Ok(()));
        assert_eq!(doc.placements[&ids.specimen].frame_unit().symbol(), "pm");
        assert_eq!(
            doc.placements[&ids.probes[1]].pose.coordinates()[0].typed,
            Some(d(40_002, 2))
        );
        for (slot, was) in ids.occurrences().iter().zip(&exact) {
            let now = metres(&doc, *slot);
            for (x, y) in now.iter().zip(was) {
                assert!(same_value(*x, *y), "{x} m against {y} m");
            }
        }
        apply_all(&mut doc, &undo).expect("undone");
        assert_eq!(doc, before);
        assert!(matches!(
            reexpress(&doc, ids.specimen, FrameUnit::of(d(3, 9))),
            Err(DocError::Invalid(_))
        ));
    }
}
