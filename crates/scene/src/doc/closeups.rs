//! Fixture B13 of contract 03, as stage 007 uses it: a sparse astronomical parent with two
//! distant tiny inspection views, as a model document whose frames each declare a unit; and a
//! chain of sixteen nested frames to measure through. Every number is here; none of it is an
//! engine category.
//!
//! | Placement | Frame parent | Its frame's unit | Pose, in its parent's unit |
//! | --- | --- | --- | --- |
//! | Sparse parent | the root | 1 km | the origin |
//! | Carrier | Sparse parent | 1 m | 149,597,870.7 km along x, turned 20° about z |
//! | Inspection A | Carrier | 1 µm | (4,000,000,000.25, 1,000, −250) m |
//! | Inspection B | Carrier | 1 nm | (−4,000,000,000.5, −750, 300) m, turned 45° about x |
//! | Gauge start, Gauge end | Inspection A | — | (1,000, 2,000, 0) and (1,007, 2,000, 0) µm: 7 µm apart |
//! | Gap start, Gap end | Inspection B | — | (500, 0, 0) and (500.25, 0, 0) nm: 0.25 nm apart |
//!
//! The two close-ups are 8,000 km apart, 1 AU from the parent's origin. The chain
//! ([`nested_chain`]) adds sixteen nested frames under the root, the first of 100 m and each a
//! tenth of its parent, every one about 3.4·10⁵ of its parent's units from its parent's origin
//! and turned; the deepest (0.1 pm) holds two step marks 7 units apart, sixteen levels
//! below the chain's first frame and seventeen below the root.

use std::collections::BTreeMap;

use super::{
    Coordinate, Decimal, Definition, DefinitionKind, DocOp, Document, FrameUnit, Placement, Pose,
    from_degrees,
};
use crate::ids::{ObjectId, RevisionId, SlotId};
use crate::model::Text;

/// The gauge's length in Inspection A's units (µm), as authored.
pub const GAUGE: Decimal = Decimal {
    mantissa: 7,
    scale: 0,
};
/// The gap's width in Inspection B's units (nm), as authored.
pub const GAP: Decimal = Decimal {
    mantissa: 25,
    scale: 2,
};
/// The step's length in the deepest nested frame's units (0.1 pm), as authored.
pub const STEP: Decimal = Decimal {
    mantissa: 7,
    scale: 0,
};
/// Nested frames in the chain.
pub const CHAIN_LEVELS: usize = 16;

/// The placements of fixture B13 by role.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DistantCloseups {
    pub parent: SlotId,
    /// The moving parent of both close-ups.
    pub carrier: SlotId,
    pub a: SlotId,
    pub b: SlotId,
    pub gauge: [SlotId; 2],
    pub gap: [SlotId; 2],
}

/// The chain's placements: its nested frames, outermost first, and the step's two marks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NestedChain {
    pub frames: Vec<SlotId>,
    pub step: [SlotId; 2],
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

fn whole(mantissa: i128) -> Coordinate {
    typed(mantissa, 0)
}

/// The first placement of a definition named `name`, in key order.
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

/// Levels of frame parents above placement `slot`.
fn depth(doc: &Document, slot: SlotId) -> usize {
    let mut n = 0;
    let mut at = doc.placements.get(&slot).and_then(|p| p.parent);
    while let Some(p) = at {
        n += 1;
        if n > super::MAX_DEPTH + 1 {
            break;
        }
        at = doc.placements.get(&p).and_then(|p| p.parent);
    }
    n
}

impl DistantCloseups {
    /// The fixture's placements in `doc`, found by their definitions' names: what a reopened
    /// store gives back.
    pub fn find(doc: &Document) -> Option<DistantCloseups> {
        Some(DistantCloseups {
            parent: named(doc, "Sparse parent")?,
            carrier: named(doc, "Carrier")?,
            a: named(doc, "Inspection A")?,
            b: named(doc, "Inspection B")?,
            gauge: [named(doc, "Gauge start")?, named(doc, "Gauge end")?],
            gap: [named(doc, "Gap start")?, named(doc, "Gap end")?],
        })
    }
}

impl NestedChain {
    /// The chain in `doc`, if it was added: its frames by depth and its marks.
    pub fn find(doc: &Document) -> Option<NestedChain> {
        let nested = doc
            .definitions
            .iter()
            .find(|(_, d)| &*d.name == "Nested frame")
            .map(|(k, _)| *k)?;
        let mut frames: Vec<SlotId> = doc
            .placements
            .iter()
            .filter(|(_, p)| p.definition == nested)
            .map(|(s, _)| *s)
            .collect();
        frames.sort_by_key(|s| depth(doc, *s));
        let step = [named(doc, "Step start")?, named(doc, "Step end")?];
        (frames.len() == CHAIN_LEVELS).then_some(NestedChain { frames, step })
    }
}

/// Fixture B13 as a document.
pub fn distant_closeups() -> (Document, DistantCloseups) {
    let mut doc = Document::new();
    let mut define = |name: &str| {
        let key = RevisionId::generate();
        doc.definitions.insert(key, part(name));
        key
    };
    let defs = [
        "Sparse parent",
        "Carrier",
        "Inspection A",
        "Inspection B",
        "Gauge start",
        "Gauge end",
        "Gap start",
        "Gap end",
    ]
    .map(&mut define);
    let ids = DistantCloseups {
        parent: SlotId::generate(),
        carrier: SlotId::generate(),
        a: SlotId::generate(),
        b: SlotId::generate(),
        gauge: [SlotId::generate(), SlotId::generate()],
        gap: [SlotId::generate(), SlotId::generate()],
    };
    let zero = whole(0);
    let mut place = |slot: SlotId,
                     definition: RevisionId,
                     pose: Pose,
                     parent: Option<SlotId>,
                     unit: Option<FrameUnit>| {
        doc.placements.insert(
            slot,
            Placement {
                parent,
                unit,
                ..Placement::new(definition, pose)
            },
        );
    };
    place(
        ids.parent,
        defs[0],
        Pose::IDENTITY,
        None,
        Some(FrameUnit::power_of_ten(3)),
    );
    place(
        ids.carrier,
        defs[1],
        Pose::at([typed(1_495_978_707, 1), zero, zero]).turned_to(from_degrees([0.0, 0.0, 20.0])),
        Some(ids.parent),
        Some(FrameUnit::METRE),
    );
    place(
        ids.a,
        defs[2],
        Pose::at([typed(400_000_000_025, 2), whole(1_000), whole(-250)]),
        Some(ids.carrier),
        Some(FrameUnit::power_of_ten(-6)),
    );
    place(
        ids.b,
        defs[3],
        Pose::at([typed(-40_000_000_005, 1), whole(-750), whole(300)])
            .turned_to(from_degrees([45.0, 0.0, 0.0])),
        Some(ids.carrier),
        Some(FrameUnit::power_of_ten(-9)),
    );
    place(
        ids.gauge[0],
        defs[4],
        Pose::at([whole(1_000), whole(2_000), zero]),
        Some(ids.a),
        None,
    );
    place(
        ids.gauge[1],
        defs[5],
        Pose::at([whole(1_007), whole(2_000), zero]),
        Some(ids.a),
        None,
    );
    place(
        ids.gap[0],
        defs[6],
        Pose::at([whole(500), zero, zero]),
        Some(ids.b),
        None,
    );
    place(
        ids.gap[1],
        defs[7],
        Pose::at([typed(50_025, 2), zero, zero]),
        Some(ids.b),
        None,
    );
    (doc, ids)
}

/// The ops that add the chain to `doc` as one edit: the definitions "Nested frame", "Step
/// start" and "Step end", sixteen nested frames under the root (frame `k`, from 1, declaring
/// `10^(3−k)` m), and the step's marks [`STEP`] units apart in the deepest.
pub fn nested_chain() -> (Vec<DocOp>, NestedChain) {
    let mut ops = Vec::new();
    let mut define = |name: &str| {
        let key = RevisionId::generate();
        ops.push(DocOp::Define {
            key,
            definition: part(name),
        });
        key
    };
    let [nested, start, end] = ["Nested frame", "Step start", "Step end"].map(&mut define);
    let frames: Vec<SlotId> = (0..CHAIN_LEVELS).map(|_| SlotId::generate()).collect();
    for (i, slot) in frames.iter().enumerate() {
        let k = i as i32 + 1;
        let pose = Pose::at([
            typed(300_000_125, 3),
            typed(-1_500_005, 1),
            typed(2_500_025, 2),
        ])
        .turned_to(from_degrees([
            7.0 * f64::from(k),
            -5.0 * f64::from(k),
            11.0 * f64::from(k),
        ]));
        ops.push(DocOp::Place {
            slot: *slot,
            placement: Placement {
                parent: i.checked_sub(1).map(|p| frames[p]),
                unit: Some(FrameUnit::power_of_ten(3 - k)),
                ..Placement::new(nested, pose)
            },
        });
    }
    let step = [SlotId::generate(), SlotId::generate()];
    let deepest = frames[CHAIN_LEVELS - 1];
    for (slot, definition, x) in [(step[0], start, 10_000), (step[1], end, 10_007)] {
        ops.push(DocOp::Place {
            slot,
            placement: Placement {
                parent: Some(deepest),
                ..Placement::new(
                    definition,
                    Pose::at([whole(x), whole(20_000), whole(30_000)]),
                )
            },
        });
    }
    (ops, NestedChain { frames, step })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{DocError, Field, apply_all, inverses};

    fn close(a: [f64; 3], b: [f64; 3], tol: f64) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() <= tol)
    }

    #[test]
    fn the_fixture_is_valid_and_found_by_name() {
        let (doc, ids) = distant_closeups();
        assert_eq!(doc.validate(), Ok(()));
        assert_eq!(DistantCloseups::find(&doc), Some(ids));
        assert_eq!(doc.placements[&ids.a].frame_unit().symbol(), "µm");
        assert_eq!(doc.pose_unit(ids.gauge[0]).symbol(), "µm");
        assert_eq!(doc.pose_unit(ids.parent), FrameUnit::METRE);
        assert_eq!(doc.unit_metres(ids.parent), 1_000.0);
        // In the root's metres the gauge's start is about 1 AU out: its own pose reads 1,000
        // µm, carried through a µm frame, a metre frame turned 20° and a km frame.
        let start = doc.frame(ids.gauge[0]).expect("framed").metres();
        assert!(close(start, [149_597_870_700.0, 0.0, 0.0], 8_100_000_000.0));
    }

    #[test]
    fn declaring_a_unit_and_calibrating_are_ops_with_their_inverses() {
        let (mut doc, ids) = distant_closeups();
        let before = doc.clone();
        let ops = [
            DocOp::Declare {
                slot: ids.a,
                from: Some(FrameUnit::power_of_ten(-6)),
                to: Some(FrameUnit::power_of_ten(-3)),
            },
            DocOp::Calibrate {
                from: doc.calibration,
                to: crate::doc::Calibration {
                    magnification: Decimal {
                        mantissa: 1_000_000,
                        scale: 0,
                    },
                    ..doc.calibration
                },
            },
        ];
        assert_eq!(
            ops[0].writes(),
            vec![Field::Unit(ids.a)],
            "a unit is one field"
        );
        assert_eq!(ops[1].writes(), vec![Field::Calibration]);
        let undo = apply_all(&mut doc, &ops).expect("applies");
        assert_eq!(undo, inverses(&ops));
        assert_eq!(doc.placements[&ids.a].frame_unit().symbol(), "mm");
        // The gauge's marks keep their numbers, now read in millimetres.
        assert_eq!(
            doc.placements[&ids.gauge[0]],
            before.placements[&ids.gauge[0]]
        );
        assert_eq!(doc.calibration.units_per_metre(), 100_000_000.0);
        assert_eq!(doc.validate(), Ok(()));
        apply_all(&mut doc, &undo).expect("undone");
        assert_eq!(doc, before);

        let stale = DocOp::Declare {
            slot: ids.a,
            from: None,
            to: Some(FrameUnit::METRE),
        };
        assert_eq!(stale.apply(&mut doc), Err(DocError::Changed(ids.a.pid())));
        let tiny = DocOp::Declare {
            slot: ids.a,
            from: Some(FrameUnit::power_of_ten(-6)),
            to: Some(FrameUnit::power_of_ten(-16)),
        };
        assert!(matches!(tiny.apply(&mut doc), Err(DocError::Invalid(_))));
        assert_eq!(doc, before);
    }

    #[test]
    fn the_chain_nests_sixteen_frames_and_no_more() {
        let (mut doc, _) = distant_closeups();
        let (ops, chain) = nested_chain();
        apply_all(&mut doc, &ops).expect("the chain is placed");
        assert_eq!(doc.validate(), Ok(()));
        assert_eq!(NestedChain::find(&doc), Some(chain.clone()));
        assert_eq!(
            doc.placements[&chain.frames[CHAIN_LEVELS - 1]]
                .frame_unit()
                .to_metres(),
            1e-13
        );
        assert_eq!(depth(&doc, chain.step[0]), CHAIN_LEVELS);
        // A mark below the step's would be a seventeenth frame parent: refused.
        let deeper = DocOp::Place {
            slot: SlotId::generate(),
            placement: Placement {
                parent: Some(chain.step[0]),
                ..doc.placements[&chain.step[0]].clone()
            },
        };
        assert_eq!(
            deeper.apply(&mut doc),
            Err(DocError::Invalid("frame parents nest at most 16 levels"))
        );
    }
}
