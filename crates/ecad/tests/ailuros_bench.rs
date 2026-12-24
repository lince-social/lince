//! Ailuros Workbench and 10: project-defined layouts, provisional placements, partitions by pin
//! identity and authored cables.
use lince_ecad::{
    Pin,
    prototype::{
        Cable, Command, Conductor, DIVIDER, Jumper, Layout, Prototype, Seat, Tip, divider_bench,
        divider_layout, divider_sheet,
    },
    wiring::{Comparison, Fault, partitions},
};
use std::collections::BTreeSet;

fn pin(instance: u64, terminal: u64) -> Pin {
    Pin { instance, terminal }
}
fn group(pins: &[(u64, u64)]) -> BTreeSet<Pin> {
    pins.iter().map(|(i, t)| pin(*i, *t)).collect()
}
/// The three intended groups of the divider: VIN, SENSE and RET, by pin identity alone.
fn expected() -> Vec<BTreeSet<Pin>> {
    vec![
        group(&[(1, 1), (2, 1)]),
        group(&[(1, 2), (2, 2), (3, 1)]),
        group(&[(1, 3), (3, 2)]),
    ]
}

/// `bench_wrong_row` at the ecad layer: the three partitions agree, moving W1 from C6 to E3
/// shorts SENSE to RET and strands R1.2 on the prototype only, a selected discrepancy traces to
/// both sockets, and undo restores the partitions.
#[test]
fn bench_wrong_row() {
    let (d, mut p) = divider_bench().expect("the wired divider");
    let before = partitions(&d, &p).expect("three partitions");
    assert_eq!(before.intended, expected(), "as drawn");
    assert_eq!(before.realized, expected(), "as wired");
    assert_eq!(
        before.routed, None,
        "the Commodity sheet has no copper to extract"
    );
    assert!(
        Comparison::inspect(&d, &p, true).unwrap().findings.is_empty(),
        "the wired bench matches the sheet"
    );

    let source_revision = d.revision();
    let undo = p
        .accept(
            &d,
            p.revision(),
            &Command::Reconnect {
                id: 1,
                tip: Tip::End,
                hole: "E3".into(),
            },
        )
        .expect("W1 moves to the wrong row");
    let after = partitions(&d, &p).expect("partitions after the move");
    assert_eq!(
        after.realized,
        vec![
            group(&[(1, 1), (2, 1)]),
            group(&[(1, 2), (1, 3), (3, 1), (3, 2)]),
            group(&[(2, 2)]),
        ],
        "SENSE is joined to RET and R1.2 is stranded"
    );
    assert_eq!(
        after.intended,
        expected(),
        "the unedited sheet still states the three nets"
    );
    assert_eq!(d.revision(), source_revision, "the fault is on the prototype only");

    let comparison = Comparison::inspect(&d, &p, true).expect("inspected");
    let short = comparison
        .findings
        .iter()
        .find(|f| f.kind == Fault::Short)
        .expect("the short between SENSE and RET");
    let traced = comparison.trace(short);
    let sockets: BTreeSet<&str> = traced
        .iter()
        .filter_map(|l| l.contact.as_deref())
        .collect();
    assert!(
        sockets.contains("A2") && sockets.contains("A3"),
        "a selected discrepancy reaches both sockets: {sockets:?}"
    );
    assert!(
        comparison.findings.iter().any(|f| f.kind == Fault::Open),
        "and the stranded lead is an open connection"
    );

    p.undo(&d, &undo).expect("undo the move");
    let restored = partitions(&d, &p).expect("partitions after undo");
    assert_eq!(restored.realized, expected());
    assert!(Comparison::inspect(&d, &p, true).unwrap().findings.is_empty());
}

/// A provisional placement is previewed, not accepted: it stays out of the topology until an
/// explicit seat, and Escape removes it entirely.
#[test]
fn a_provisional_placement_is_staged_until_accepted() {
    let d = divider_sheet().unwrap();
    let mut p = Prototype::on(DIVIDER, &d, divider_layout());
    let pose = Seat {
        anchor_terminal: 1,
        anchor_hole: "A1".into(),
        quarter_turns: 0,
    };
    p.accept(
        &d,
        p.revision(),
        &Command::Provisional {
            instance: 1,
            pose: pose.clone(),
        },
    )
    .expect("stage the placement");
    assert_eq!(p.provisional().len(), 1);
    assert!(p.seats().is_empty());
    assert!(
        p.topology(&d).unwrap().pin_hole.is_empty(),
        "a staged pose occupies no hole"
    );

    p.accept(&d, p.revision(), &Command::Cancel { instance: 1 })
        .expect("Escape cancels it");
    assert!(p.provisional().is_empty());
    assert!(
        p.accept(&d, p.revision(), &Command::Cancel { instance: 1 })
            .is_err(),
        "there is nothing left to cancel"
    );

    p.accept(
        &d,
        p.revision(),
        &Command::Provisional {
            instance: 1,
            pose: pose.clone(),
        },
    )
    .unwrap();
    p.accept(
        &d,
        p.revision(),
        &Command::Seat {
            instance: 1,
            pose: pose.clone(),
        },
    )
    .expect("accept the staged pose");
    assert!(p.provisional().is_empty(), "acceptance consumes the stage");
    assert_eq!(p.topology(&d).unwrap().pin_hole[&pin(1, 1)], "A1");
}

/// A project-defined layout states its conductive groups, reveals the joined holes and labels
/// every break. A rail is one conductor only where the project says so.
#[test]
fn project_defined_groups_rails_and_breaks() {
    let layout = divider_layout();
    assert_eq!(
        layout.group_members("row1"),
        ["A1", "B1", "C1", "D1", "E1"],
        "A through E of one row are one strip"
    );
    let breaks = layout.breaks();
    let between = |a: &str, b: &str| {
        breaks
            .iter()
            .find(|k| k.between == [a.to_string(), b.to_string()])
    };
    let isolated = between("A1", "A2").expect("rows are isolated");
    assert!(
        isolated.label.contains("row1") && isolated.label.contains("row2"),
        "{}",
        isolated.label
    );
    assert!(
        between("A1", "B1").is_none(),
        "one strip has no break inside it"
    );
    assert!(
        Layout::from_groups(Default::default(), 2_540_000).is_err(),
        "a board with no holes is refused"
    );

    // A split rail: the project says where the conductor ends, not the printed colour.
    let d = divider_sheet().unwrap();
    let mut p = Prototype::on(DIVIDER, &d, divider_layout());
    let whole = p.topology(&d).unwrap();
    for (group, split_at) in [
        ("missing", None),
        ("rail.plus", Some("A1")),
        ("rail.plus", Some("plus1")),
        ("rail.plus", Some("plus4b")),
    ] {
        let invalid = Command::Rail {
            group: group.into(),
            split_at: split_at.map(str::to_owned),
        };
        assert!(p.preview(&d, p.revision(), &invalid).is_err());
        assert!(p.accept(&d, p.revision(), &invalid).is_err());
        assert_eq!(p.revision(), whole.revision);
        assert!(p.rails().is_empty());
    }
    assert_eq!(
        whole.hole_net["plus1"], whole.hole_net["plus8"],
        "one printed rail, one conductor"
    );
    p.accept(
        &d,
        p.revision(),
        &Command::Rail {
            group: "rail.plus".into(),
            split_at: Some("plus5".into()),
        },
    )
    .expect("split the rail");
    let split = p.topology(&d).unwrap();
    assert_eq!(split.hole_net["plus1"], split.hole_net["plus4"]);
    assert_ne!(
        split.hole_net["plus4"], split.hole_net["plus5"],
        "the split rail is two conductors"
    );
    assert_eq!(split.hole_net["plus5"], split.hole_net["plus8"]);
    assert_eq!(
        p.rails().get("rail.plus"),
        Some(&Some("plus5".to_string()))
    );
}

/// Compatible, blocked and incompatible seats are all shown before anything is committed.
#[test]
fn suggested_seats_name_the_blocked_and_the_incompatible() {
    let (d, p) = divider_bench().unwrap();
    let suggestions = p.seats_for(&d, 2);
    assert!(!suggestions.is_empty());
    let at = |hole: &str| {
        suggestions
            .iter()
            .find(|s| s.anchor_hole == hole)
            .unwrap_or_else(|| panic!("no suggestion for {hole}"))
    };
    let blocked = at("A1");
    assert_eq!(
        blocked.blocked.as_deref(),
        Some("A1"),
        "J1 already occupies that hole"
    );
    assert!(blocked.incompatible.is_none());
    let incompatible = at("A7");
    assert!(
        incompatible
            .incompatible
            .as_deref()
            .is_some_and(|why| why.contains("no hole at its rotated span")),
        "{incompatible:?}"
    );
    assert!(
        suggestions
            .iter()
            .any(|s| s.blocked.is_none() && s.incompatible.is_none()),
        "and a compatible seat is offered"
    );
}

/// An authored cable produces its continuity checklist: one leg per conductor, split at a
/// splice, plus the shield's own run.
#[test]
fn a_cable_states_its_continuity_checklist() {
    let conductor = |from: &str, to: &str, splice: Option<&str>, return_of: Option<&str>| {
        Conductor {
            from: from.into(),
            to: to.into(),
            splice: splice.map(str::to_owned),
            return_of: return_of.map(str::to_owned),
        }
    };
    let mut cable = Cable {
        face: "J1".into(),
        cavities: [
            ("1".to_string(), conductor("J1.1", "R1.1", None, None)),
            (
                "2".to_string(),
                conductor("J1.3", "R2.2", Some("S1"), Some("1")),
            ),
        ]
        .into_iter()
        .collect(),
        length_nm: 150_000_000,
        shield: true,
    };
    cable.validate().expect("the cable is well formed");
    assert_eq!(
        cable.continuity_checklist(),
        vec![
            ("J1.1".to_string(), "R1.1".to_string()),
            ("J1.3".to_string(), "S1".to_string()),
            ("S1".to_string(), "R2.2".to_string()),
            ("J1 shield".to_string(), "shield return".to_string()),
        ]
    );
    cable.cavities.get_mut("2").unwrap().return_of = Some("9".into());
    let err = cable.validate().expect_err("the returned conductor is absent");
    assert!(err.contains("absent conductor 9"), "{err}");
}

/// The bench accepts arbitrary jumpers and solder bridges without the sheet changing: what
/// touches is derived from the authored groups, never from the requested nets.
#[test]
fn an_extra_jumper_shorts_only_the_prototype() {
    let (d, mut p) = divider_bench().unwrap();
    p.accept(
        &d,
        p.revision(),
        &Command::Attach {
            id: 3,
            wire: Jumper {
                ends: ["E1".into(), "E2".into()],
                bends: vec![],
                rgb: [0, 0, 0],
            },
        },
    )
    .expect("a jumper across two strips");
    let after = partitions(&d, &p).unwrap();
    assert_eq!(
        after.realized,
        vec![
            group(&[(1, 1), (1, 2), (2, 1), (2, 2), (3, 1)]),
            group(&[(1, 3), (3, 2)]),
        ],
        "VIN and SENSE are now one conductor"
    );
    assert_eq!(after.intended, expected());
    assert!(
        Comparison::inspect(&d, &p, true)
            .unwrap()
            .findings
            .iter()
            .any(|f| f.kind == Fault::Short)
    );
}
