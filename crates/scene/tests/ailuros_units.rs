//! 01-project, in the design document itself: a design revision, a placement and a serialized
//! physical unit stay apart. Each placement keeps the intervals of the units that stood there and
//! the wear read from them; one unit stands in one place at a time; and an edit that breaks
//! either rule is refused whole, whoever sends it.
//!
//! The intervals and readings are typed here; nothing expected is read back from the code under
//! test before it is asserted.

use lince_scene::doc::mount::{Installation, Service, Wear};
use lince_scene::doc::{
    Coordinate, Decimal, Definition, DefinitionKind, DocError, DocOp, Document, Placement, Pose,
    apply_all,
};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;

const TWO_PLACES: &str = "a physical unit is installed in one place at a time";

fn interval(unit: &str, from: u64, to: Option<u64>) -> Installation {
    Installation {
        unit: Text::from(unit),
        from,
        to,
        calibration: None,
    }
}

fn hours(unit: &str, at: u64, mantissa: i128) -> Wear {
    Wear {
        unit: Text::from(unit),
        at,
        quantity: Text::from("running hours"),
        value: Decimal { mantissa, scale: 1 },
        symbol: Text::from("h"),
    }
}

/// One drive-pod design placed twice, at `a` and `b`, with no unit anywhere.
fn two_pods() -> (Document, RevisionId, SlotId, SlotId) {
    let mut doc = Document::new();
    let design = RevisionId::generate();
    let (a, b) = (SlotId::generate(), SlotId::generate());
    let ops = [
        DocOp::Define {
            key: design,
            definition: Definition {
                part: ObjectId::generate(),
                name: Text::from("Drive pod"),
                kind: DefinitionKind::Part,
                source: None,
                requires: Vec::new(),
                local_only: false,
                slots: Default::default(),
            },
        },
        DocOp::Place {
            slot: a,
            placement: Placement::new(design, Pose::IDENTITY),
        },
        DocOp::Place {
            slot: b,
            placement: Placement::new(design, Pose::IDENTITY),
        },
    ];
    apply_all(&mut doc, &ops).expect("the design places");
    (doc, design, a, b)
}

fn install(slot: SlotId, from: Option<Installation>, to: Option<Installation>) -> DocOp {
    DocOp::Install { slot, from, to }
}

fn service(slot: SlotId, from: Service, to: Service) -> DocOp {
    DocOp::Service { slot, from, to }
}

#[test]
fn a_unit_stands_in_one_place_and_keeps_its_history_when_moved() {
    let (mut doc, design, a, b) = two_pods();
    assert_eq!(doc.placements[&a].definition, design);
    assert_eq!(doc.placements[&b].definition, design);
    assert!(doc.placements[&a].service.is_empty(), "a placement starts with no history");

    // PD-1 at A from 100, calibrated there, read at 150 and 190; PD-2 at B from 100.
    let calibrated = Installation {
        calibration: Some(Pose::at([
            Coordinate::typed(Decimal {
                mantissa: 15,
                scale: 4,
            }),
            Coordinate::binary(0.0),
            Coordinate::binary(0.0),
        ])),
        ..interval("PD-1", 100, None)
    };
    let read = Service {
        earlier: Vec::new(),
        wear: vec![hours("PD-1", 150, 125), hours("PD-1", 190, 310)],
        ratings: Vec::new(),
    };
    apply_all(
        &mut doc,
        &[
            install(a, None, Some(calibrated.clone())),
            service(a, Service::default(), read.clone()),
            install(b, None, Some(interval("PD-2", 100, None))),
        ],
    )
    .expect("two pods fitted");
    doc.validate().expect("valid");
    assert_eq!(doc.installed_at("PD-1"), Some(a));
    assert_eq!(doc.installed_at("PD-2"), Some(b));

    // PD-1 fitted at B while it still stands at A: refused, and nothing of the edit is kept.
    let before = doc.clone();
    let refused = apply_all(
        &mut doc,
        &[
            install(b, Some(interval("PD-2", 100, None)), None),
            install(b, None, Some(interval("PD-1", 200, None))),
        ],
    );
    assert!(
        matches!(&refused, Err((1, DocError::Invalid(why))) if *why == TWO_PLACES),
        "{refused:?}"
    );
    assert_eq!(doc, before, "a refused edit leaves the document as it was");

    // An earlier interval kept at a third placement that overlaps PD-1's interval at A is the
    // same refusal: a history cannot put the unit in two places either.
    let c = SlotId::generate();
    let third = DocOp::Place {
        slot: c,
        placement: Placement::new(design, Pose::IDENTITY),
    };
    apply_all(&mut doc, &[third]).expect("a third placement");
    let refused = apply_all(
        &mut doc,
        &[service(
            c,
            Service::default(),
            Service {
                earlier: vec![interval("PD-1", 50, Some(120))],
                wear: Vec::new(),
                ratings: Vec::new(),
            },
        )],
    );
    assert!(
        matches!(&refused, Err((0, DocError::Invalid(why))) if *why == TWO_PLACES),
        "{refused:?}"
    );

    // The move at 200: PD-1's interval at A ends and is kept with its calibration and wear;
    // PD-2's interval at B ends and is kept there; PD-1 starts at B uncalibrated.
    let moved_a = Service {
        earlier: vec![calibrated.ended(200)],
        wear: read.wear.clone(),
        ratings: Vec::new(),
    };
    let moved_b = Service {
        earlier: vec![interval("PD-2", 100, Some(200))],
        wear: Vec::new(),
        ratings: Vec::new(),
    };
    let ops = [
        install(a, Some(calibrated.clone()), None),
        service(a, read.clone(), moved_a.clone()),
        install(
            b,
            Some(interval("PD-2", 100, None)),
            Some(interval("PD-1", 200, None)),
        ),
        service(b, Service::default(), moved_b.clone()),
    ];
    let before_move = doc.clone();
    let undo = apply_all(&mut doc, &ops).expect("the move");
    doc.validate().expect("valid after the move");
    let history: Vec<(SlotId, u64, Option<u64>, bool)> = doc
        .history_of("PD-1")
        .into_iter()
        .map(|(slot, i)| (slot, i.from, i.to, i.calibration.is_some()))
        .collect();
    assert_eq!(
        history,
        vec![(a, 100, Some(200), true), (b, 200, None, false)]
    );
    let wear: Vec<(SlotId, u64)> = doc
        .wear_of("PD-1")
        .into_iter()
        .map(|(slot, w)| (slot, w.at))
        .collect();
    assert_eq!(wear, vec![(a, 150), (a, 190)]);
    assert_eq!(doc.installed_at("PD-2"), None);
    assert_eq!(doc.history_of("PD-2").len(), 1);

    // Undone, the document is exactly the one before the move.
    apply_all(&mut doc, &undo).expect("the undo");
    assert_eq!(doc, before_move);
}

#[test]
fn history_must_be_in_order_and_wear_read_while_installed() {
    let (mut doc, _, a, _) = two_pods();
    apply_all(&mut doc, &[install(a, None, Some(interval("PD-1", 100, None)))])
        .expect("fitted");

    // An earlier interval that has not ended, or ends after the current one began, is refused.
    for earlier in [
        interval("PD-0", 10, None),
        interval("PD-0", 10, Some(101)),
    ] {
        let refused = apply_all(
            &mut doc,
            &[service(
                a,
                Service::default(),
                Service {
                    earlier: vec![earlier],
                    wear: Vec::new(),
                    ratings: Vec::new(),
                },
            )],
        );
        assert!(matches!(refused, Err((0, DocError::Invalid(_)))), "{refused:?}");
    }

    // Readings out of order, or with a negative value, are refused.
    for wear in [
        vec![hours("PD-1", 190, 1), hours("PD-1", 150, 2)],
        vec![hours("PD-1", 150, -1)],
    ] {
        let refused = apply_all(
            &mut doc,
            &[service(
                a,
                Service::default(),
                Service {
                    earlier: Vec::new(),
                    wear,
                    ratings: Vec::new(),
                },
            )],
        );
        assert!(matches!(refused, Err((0, DocError::Invalid(_)))), "{refused:?}");
    }

    // A reading of PD-1 at 50, before it was fitted at 100, is no reading of its time here: the
    // document as the edit leaves it is invalid.
    apply_all(
        &mut doc,
        &[service(
            a,
            Service::default(),
            Service {
                earlier: Vec::new(),
                wear: vec![hours("PD-1", 50, 1)],
                ratings: Vec::new(),
            },
        )],
    )
    .expect("one op at a time does not judge the whole");
    assert_eq!(
        doc.validate(),
        Err(DocError::Invalid(
            "a wear reading is taken while its unit was installed at that placement"
        ))
    );
}
