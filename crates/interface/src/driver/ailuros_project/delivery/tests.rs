//! 19 · the delivery Prepare handoff presents, on the published divider example.
//!
//! Worked by hand from `19-manufacturing.lingua` and the example's board: J1 on the front at
//! (10, 5) mm, R1 and R2 on the back; three plated component holes at 1 mm and one via at 0.4 mm;
//! three connected groups, VIN, SENSE and RET; seven terminals.

use super::*;
use lince_ailuros_package::Role;

pub(super) fn example() -> Session {
    super::super::validated(super::super::EXAMPLE.to_vec(), super::super::EXAMPLE_NAME)
        .expect("the embedded example opens")
        .session
}

const BOARD: &str = "electronics/divider.kicad_pcb";

/// An inspected and accepted release for the independent repair report.
pub(in super::super) fn accepted_board() -> Session {
    let mut session = example();
    let prepared = prepare(&session, "board", None, "m").expect("prepared");
    inspect(&mut session, &prepared);
    accepted::accept(&mut session, &prepared, "2026-12-18T12:00:00Z").expect("accepted");
    session
}

/// The board delivery presents every section together, reads the accepted layout back from its
/// own IPC-2581C bytes, and writes nothing; no material and no recorded inspection block it.
#[test]
fn the_board_delivery_presents_every_section_and_reads_the_accepted_layout_back() {
    let session = example();
    let prepared = prepare(&session, "", None, "m").expect("the one board is delivered");
    assert_eq!(prepared.target, format!("board {BOARD}"));
    assert_eq!(prepared.delivery.kind, DeliveryKind::Board);
    assert_eq!(prepared.delivery.revision, revision(&session));

    // Readback: the Record's counts, and agreement with the accepted layout in one frame.
    let observed = prepared.delivery.readback.clone().expect("read back");
    assert_eq!(
        (
            observed.placements,
            observed.component_holes,
            observed.vias,
            observed.groups
        ),
        (3, 3, 1, 3)
    );
    assert!(prepared.findings.is_empty(), "{:?}", prepared.findings);
    assert!(prepared.unread.is_empty(), "{:?}", prepared.unread);
    let expected = accepted(
        &BoardFile::parse("divider.kicad_pcb", session.bytes_of(BOARD).expect("board"))
            .expect("reads"),
    )
    .expect("the accepted reconstruction");
    assert_eq!(expected.geometry.pads.len(), 7, "seven terminals");
    assert_eq!(expected.geometry.islands.len(), 3);
    let faces: Vec<(String, Side, bool)> = prepared
        .delivery
        .placements
        .iter()
        .map(|p| (p.reference.clone(), p.side, p.mirrored))
        .collect();
    assert_eq!(
        faces,
        vec![
            ("J1".to_owned(), Side::Top, false),
            ("R1".to_owned(), Side::Bottom, false),
            ("R2".to_owned(), Side::Bottom, false),
        ]
    );

    // Parts from the three placements; materials through the 06 seam; the opening's fit.
    let parts = &prepared.delivery.parts;
    assert_eq!(parts.iter().map(|l| l.quantity).sum::<u32>(), 3);
    assert!(parts.iter().any(|l| l.reference.starts_with("Ailuros:J1_Test") && l.quantity == 1));
    // A bare board is no 04 region: it lists no 06 material and is not blocked for one.
    assert!(prepared.materials.is_empty(), "{:?}", prepared.materials);
    let fit = &prepared.delivery.tolerances;
    assert_eq!(fit.len(), 1, "the plug within the opening");
    assert_eq!((fit[0].nominal.value, fit[0].limits.1.value), (5.0, 6.0));

    // Inspection steps, none observed yet.
    let steps: Vec<&str> = prepared.delivery.inspection.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(steps, vec!["continuity", "faces", "drills"]);
    assert!(prepared.delivery.inspection.iter().all(|s| s.evidence.is_none()));

    // The recipient preview, before anything is written.
    let preview = prepared.delivery.preview();
    assert_eq!(preview.files.len(), 1);
    assert_eq!(preview.files[0].0.as_str(), "release/divider.xml");
    assert_eq!(preview.files[0].1, Role::Derived);
    assert_eq!(preview.files[0].2, PRODUCER);
    assert!(
        !session.sources().keys().any(|p| p.starts_with(release::DIRECTORY)),
        "preparing writes nothing"
    );

    let reasons = blocking(&session, &prepared);
    assert!(!reasons.iter().any(|r| r.contains("no material")), "{reasons:?}");
    assert!(
        reasons
            .iter()
            .any(|r| r.starts_with("continuity has no recorded observation")),
        "{reasons:?}"
    );
    let said = lines(&session, &prepared);
    let names: Vec<&str> = said.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        names,
        vec![
            "Delivery target",
            "Delivery parts",
            "Delivery materials",
            "Delivery tolerances",
            "Delivery inspection",
            "Delivery basis",
            "Delivery exceptions",
            "Delivery readback",
            "Delivery dependencies",
            "Delivery drawing",
            "Delivery preview",
            "Delivery blocked",
        ]
    );
    assert!(said[7].1.contains("agrees with the accepted layout"), "{}", said[7].1);
}

/// A recorded observation holds its step; a source changed after preparation is named as
/// changed, and the observation made on the earlier board no longer holds; editing goes on
/// throughout.
#[test]
fn an_observation_holds_its_step_and_a_later_edit_shows_the_source_changed() {
    let mut session = example();
    let prepared = prepare(&session, "board", None, "m").expect("prepared");
    assert!(prepared.delivery.inspection[0].evidence.is_none());
    let said = inspection::record(&mut session, &prepared, "continuity", "3, 0",&setup("continuity"))
        .expect("an observation records");
    assert!(said.contains("the step holds"), "{said}");
    assert_eq!(
        session
            .sources()
            .get("evidence/inspection/continuity.json")
            .map(|s| s.role),
        Some(Role::Evidence)
    );
    let continuity = &current(&session, &prepared).inspection[0];
    assert!(continuity.evidence.is_some());
    let reasons = blocking(&session, &prepared);
    assert!(
        !reasons.iter().any(|r| r.starts_with("continuity")),
        "{reasons:?}"
    );

    let mut bytes = session.bytes_of(BOARD).expect("board").to_vec();
    bytes.push(b'\n');
    session
        .stage_source(BOARD, bytes, Role::Source)
        .expect("the board is edited after preparation");
    let reasons = blocking(&session, &prepared);
    assert!(
        reasons
            .iter()
            .any(|r| r.starts_with(&format!("{BOARD} was inspected at"))),
        "{reasons:?}"
    );
    assert!(
        reasons.contains(&format!(
            "continuity: observed on an earlier {BOARD}: inspect this revision again"
        )),
        "{reasons:?}"
    );
}

/// Each kind is chosen by name or by the selection; an unknown one is refused; a programmed unit
/// with no firmware and a mount with no board say so.
#[test]
fn the_target_follows_the_typed_kind_or_the_selection() {
    let session = example();
    let pad = ObjectKey::BoardPad {
        board: BOARD.to_owned(),
        footprint: "9a510d2b-744a-40a6-aaeb-000000000100".to_owned(),
        pad: "1".to_owned(),
    };
    assert_eq!(
        target(&session, "", Some(&pad)),
        Ok((DeliveryKind::Board, Some(BOARD.to_owned())))
    );
    let plate = ObjectKey::Source {
        path: "mechanical/plate.json".to_owned(),
    };
    assert_eq!(target(&session, "", Some(&plate)), Ok((DeliveryKind::Mount, None)));
    let why = target(&session, "crate", None).expect_err("not a delivery");
    assert!(why.contains("is not a delivery"), "{why}");

    let unit = prepare(&session, "programmed-unit", None, "m").expect("prepared");
    assert!(unit.delivery.firmware.is_none());
    assert!(
        blocking(&session, &unit)
            .iter()
            .any(|r| r.starts_with("release.firmware-artifact has no recorded observation")),
    );
    let mount = prepare(&session, "mount", None, "m").expect("prepared");
    assert!(mount.delivery.readback.is_none());
    assert_eq!(lines(&session, &mount)[7].1, "no board in this delivery");
}

/// 06's assignment is the delivery's material: a mount lists each part from 04 with the revision
/// assigned to it. Unassigned, the plate blocks release by name; assigned through the material
/// library exactly as `Accept material` publishes it, it reads back as steel at revision 1.
#[test]
fn a_mount_lists_each_part_with_the_material_06_assigned_it() {
    use lince_ailuros_project::session::Edit;
    use lince_specimen::properties::library::{self as materials, Assigned, Change, Library};
    use lince_specimen::properties::material::{MaterialRevision, Property, Source};

    const PLATE: &str = "mechanical/plate.json";
    let mut session = example();
    let mount = prepare(&session, "mount", None, "m").expect("the mount is prepared");
    assert_eq!(mount.materials, vec![(PLATE.to_owned(), None)]);
    assert_eq!(lines(&session, &mount)[2].1, format!("{PLATE}: no material assigned"));
    assert!(
        blocking(&session, &mount).contains(&format!("{PLATE}: no material assigned")),
        "{:?}",
        blocking(&session, &mount)
    );

    let mut steel = MaterialRevision::new("steel", "1").expect("an identity");
    steel
        .accept(
            Property::new(
                "density",
                "kg/m3",
                7850.,
                20.,
                (200., 400.),
                Source::Supplier {
                    reference: "datasheet S235".into(),
                },
                "1",
            )
            .expect("a whole value"),
        )
        .expect("accepted");
    let mut library =
        Library::read_or_empty(session.bytes_of(materials::PATH)).expect("the library reads");
    library.apply(&Change::Start(steel)).expect("started");
    library
        .apply(&Change::Assign {
            region: PLATE.into(),
            assigned: Assigned::parse("steel@1").expect("an identity"),
        })
        .expect("assigned");
    let preview = session
        .preview(&Edit::Source {
            path: materials::PATH.into(),
            bytes: library.write(),
        })
        .expect("the assignment previews");
    session.apply(preview).expect("the assignment applies");

    let mount = prepare(&session, "mount", None, "m").expect("prepared again");
    let (region, found) = &mount.materials[0];
    assert_eq!(region, PLATE);
    let found = found.as_ref().expect("the plate has its material");
    assert_eq!(
        (found.material.as_str(), found.revision.as_str()),
        ("steel", "1")
    );
    assert_eq!(found.region.path(), Some(PLATE));
    assert_eq!(lines(&session, &mount)[2].1, format!("{PLATE}: steel at revision 1"));
    assert!(
        !blocking(&session, &mount).iter().any(|r| r.contains("no material")),
        "{:?}",
        blocking(&session, &mount)
    );
}

/// What each inspection step takes, judged against values worked by hand from the example: three
/// copper groups; J1 on top, R1 and R2 on the bottom; three 1 mm holes and one 0.4 mm via.
#[test]
fn an_inspection_entry_is_judged_against_its_acceptance() {
    use super::inspection::{Judged, judge};
    let expected = inspection::Expected {
        groups: 3,
        unpopulated: BTreeSet::new(),
        faces: [("J1", Side::Top), ("R1", Side::Bottom), ("R2", Side::Bottom)]
            .into_iter()
            .map(|(r, s)| (r.to_owned(), s))
            .collect(),
        drills: vec![1.0, 1.0, 1.0, 0.4],
    };
    let meets = |id: &str, text: &str| {
        matches!(judge(id, text, &expected), Ok(Judged::Meets(_)))
    };
    let fails = |id: &str, text: &str| {
        matches!(judge(id, text, &expected), Ok(Judged::Fails(_)))
    };
    assert!(meets("continuity", "3, 0"));
    assert!(fails("continuity", "2, 0"), "an open");
    assert!(fails("continuity", "3, 1"), "a short");
    assert!(judge("continuity", "3", &expected).is_err(), "one number is no measurement");
    assert!(judge("continuity", "3.5, 0", &expected).is_err());

    assert!(meets("faces", "J1 top, R1 bottom, R2 back"));
    assert!(fails("faces", "J1 top, R1 top, R2 bottom"), "R1 reflected");
    assert!(fails("faces", "J1 top, R2 bottom"), "R1 not seen");
    assert!(judge("faces", "J1 sideways", &expected).is_err());

    // Within ±0.08 mm each, in any order.
    assert!(meets("drills", "0.45, 1.05, 0.98, 1 mm"));
    assert!(fails("drills", "1, 1, 1, 0.5"), "0.1 mm over the via");
    assert!(fails("drills", "1, 1, 1"), "a drill missing");
    assert!(judge("drills", "1, 1, 1, 0", &expected).is_err());

    assert!(meets("fit", "0.4, 0.6"));
    assert!(fails("fit", "1.0, 0"), "no clearance on one side");
    assert!(judge("fit", "0.5", &expected).is_err(), "one side is not each side");

    assert!(judge(inspection::FIRMWARE, "booted", &expected).is_err(), "never typed");
}

#[test]
fn drill_tolerance_and_inspection_counts_use_the_exact_typed_endpoints() {
    use super::inspection::{Expected, Judged, judge, read_setup};

    let e = Expected {
        groups: 3,
        drills: vec![1., 0.4],
        ..Expected::default()
    };
    for within in ["1.08 mm, 0.32", "0.48, .92", "4e-1, 1.080000000000000000"] {
        assert!(
            matches!(judge("drills", within, &e), Ok(Judged::Meets(_))),
            "{within}"
        );
    }
    for outside in ["1.080000000000000001, 0.4", "0.319999999999999999, 1"] {
        assert!(
            matches!(judge("drills", outside, &e), Ok(Judged::Fails(_))),
            "{outside}"
        );
    }
    for malformed in ["1, ,0.4", "1 mm mm, 0.4", "1, 1e-400"] {
        assert!(judge("drills", malformed, &e).is_err(), "{malformed}");
    }
    for invalid in ["3.000000000000000001, 0", "3 mm, 0", "3, 1e-400"] {
        assert!(judge("continuity", invalid, &e).is_err(), "{invalid}");
    }
    let read = |error: &str| read_setup("micrometer", "drills", "1734000000000", error, "mm");
    assert_eq!(read("1e-2").unwrap().uncertainty, 0.01);
    assert!(read("0.0100000000000000001").is_err());
    assert!(read("1e-400").is_err());

    let mut s = example();
    let delivery = prepare(&s, "board", None, "m").unwrap();
    let mut setup = read("0.01").unwrap();
    for (i, (observed, verdict)) in [
        ("1.070000000000000001,1,1,0.4", "inconclusive"),
        ("1.07,1,1,0.33", "the step holds"),
    ]
    .into_iter()
    .enumerate()
    {
        setup.at_unix_ms += 1;
        let said = inspection::record(&mut s, &delivery, "drills", observed, &setup).unwrap();
        assert!(said.contains(verdict), "{said}");
        let checked = current(&s, &delivery);
        let drill = checked
            .inspection
            .iter()
            .find(|step| step.id == "drills")
            .unwrap();
        assert_eq!(drill.evidence.is_some(), i == 1);
    }
}

fn setup(step:&str) -> lince_ailuros_project::study::measurement::Setup {
    lince_ailuros_project::study::measurement::Setup::read(
        "synthetic inspection bench","reference board","1734000000000",
        if step=="drills" {"0.01"} else {"0"},inspection::unit(step)
    ).unwrap()
}

/// Record what the recipient's three board steps observed, by hand from the example.
fn inspect(session: &mut Session, prepared: &Prepared) {
    for (step, observed) in [
        ("continuity", "3, 0"),
        ("faces", "J1 top, R1 bottom, R2 bottom"),
        ("drills", "1, 1, 1, 0.4"),
    ] {
        let said = inspection::record(session, prepared, step, observed,&setup(step))
            .unwrap_or_else(|why| panic!("{step}: {why}"));
        assert!(said.contains("the step holds"), "{said}");
    }
}

/// `workshop_delivery` (19, "Test `workshop_delivery` with the example below. Require three
/// placements, three plated component holes, one via and the three connected groups. Mirror the
/// bottom placement or change the source after review and block publication. Restore the last
/// accepted delivery.").
///
/// Through the functions the Delivery controls call: Prepare handoff, Record inspection, Publish
/// delivery, the board editor's Flip part and turn, Undo and Restore delivery. Every number is the
/// page's own script or worked by hand from the example board (`ailuros-board-edit.case`):
/// placements J1 (10, −5) on F.Cu and R1 (21, −5), R2 (30, −7.54) on B.Cu in the export's frame;
/// three plated 1 mm holes and one 0.4 mm via; VIN {J1.1, R1.1}, SENSE {J1.2, R1.2, R2.1}, RET
/// {J1.3, R2.2}. In the board frame of 11 the seven pads sit at J1.1 (10, 5), J1.2 (10, 7.54),
/// J1.3 (10, 10.08), R1.1 (21, 5), R1.2 (21, 7.54), R2.1 (30, 7.54) and R2.2 (30, 10.08) mm.
#[test]
fn workshop_delivery() {
    use super::super::board::{flip_part, pose_part};
    use lince_ailuros_project::session::Edit;

    let mut session = example();
    let project = session.project().clone();
    let edit = |session: &mut Session, edit: Edit| {
        let preview = session.preview(&edit).expect("the edit previews");
        session.apply(preview).expect("the edit applies");
    };
    let board = |session: &Session| {
        BoardFile::parse("divider.kicad_pcb", session.bytes_of(BOARD).expect("the board"))
            .expect("the board reads")
    };

    // Review: Prepare handoff on the board, read back from its own IPC-2581C bytes.
    let prepared = prepare(&session, "board", None, "m").expect("the board delivery");
    keep(&project, prepared.clone());
    let observed = prepared.delivery.readback.clone().expect("read back");
    let summaries = |r: &ReadbackResult| (r.placements, r.component_holes, r.vias, r.groups);
    assert_eq!(summaries(&observed), (3, 3, 1, 3));
    assert!(observed.mismatches.is_empty(), "{:?}", observed.mismatches);
    assert_eq!(
        observed.geometry.islands,
        BTreeSet::from([
            Geometry::island(&["J1.1", "R1.1"]),
            Geometry::island(&["J1.2", "R1.2", "R2.1"]),
            Geometry::island(&["J1.3", "R2.2"]),
        ]),
        "three groups from the copper itself, each pin once"
    );
    let in_board = observed.geometry.in_board_frame();
    for (pin, x, y, side) in [
        ("J1.1", 10.0, 5.0, Side::Top),
        ("J1.2", 10.0, 7.54, Side::Top),
        ("J1.3", 10.0, 10.08, Side::Top),
        ("R1.1", 21.0, 5.0, Side::Bottom),
        ("R1.2", 21.0, 7.54, Side::Bottom),
        ("R2.1", 30.0, 7.54, Side::Bottom),
        ("R2.2", 30.0, 10.08, Side::Bottom),
    ] {
        let found = in_board.pads.get(pin).unwrap_or_else(|| panic!("{pin} read back"));
        assert!(
            (found.x_mm - x).abs() <= 0.001 && (found.y_mm - y).abs() <= 0.001,
            "{pin} at ({}, {}) mm, not ({x}, {y})",
            found.x_mm,
            found.y_mm
        );
        assert_eq!(found.side, side, "{pin}");
    }
    assert_eq!(in_board.pads.len(), 7);
    let mut drills: Vec<(f64, bool, &str, &str)> = observed
        .geometry
        .drills
        .iter()
        .map(|d| (d.diameter_mm, d.plated, d.from_layer.as_str(), d.to_layer.as_str()))
        .collect();
    drills.sort_by(|a, b| b.0.total_cmp(&a.0));
    assert_eq!(
        drills,
        vec![
            (1.0, true, "F.Cu", "B.Cu"),
            (1.0, true, "F.Cu", "B.Cu"),
            (1.0, true, "F.Cu", "B.Cu"),
            (0.4, true, "F.Cu", "B.Cu"),
        ]
    );
    assert!(prepared.findings.is_empty(), "{:?}", prepared.findings);

    // The two deliberate faults fail while the script's summaries still match: R1 reflected across
    // the horizontal axis through its unchanged origin (y = −5 in the export), and the SENSE copper
    // cut between R1.2 and R2.1 with no net attribute changed.
    let accepted_layout = accepted(&board(&session)).expect("the accepted layout");
    let mut reflected = observed.clone();
    let r1_2 = reflected.geometry.pads.get_mut("R1.2").expect("R1.2");
    r1_2.y_mm = 2.0 * -5.0 - r1_2.y_mm;
    assert_eq!(summaries(&reflected), summaries(&observed));
    assert!(
        release::check_readback(&accepted_layout, &reflected)
            .iter()
            .any(|f| f.id == "workshop_delivery.pad-centre.failed" && f.text.contains("R1.2")),
        "the reflected R1 fails"
    );
    let mut broken = observed.clone();
    broken.geometry.islands = BTreeSet::from([
        Geometry::island(&["J1.1", "R1.1"]),
        Geometry::island(&["J1.2", "R1.2"]),
        Geometry::island(&["R2.1"]),
        Geometry::island(&["J1.3", "R2.2"]),
    ]);
    assert_eq!(summaries(&broken), summaries(&observed));
    assert!(
        release::check_readback(&accepted_layout, &broken)
            .iter()
            .any(|f| f.id == "workshop_delivery.islands.failed"),
        "the broken path fails"
    );

    // Uninspected, the reviewed delivery is not published and nothing is written.
    let refused = accepted::publish(&mut session, &project).expect_err("uninspected");
    assert!(refused.contains("continuity has no recorded observation"), "{refused}");
    assert!(refused.contains("No delivery has been accepted"), "{refused}");
    assert!(!session.sources().keys().any(|p| p.starts_with(release::DIRECTORY)));

    // Every output states what its numbers mean, and an exception needs who approved it and why.
    let said = lines(&session, &prepared);
    assert_eq!(said[5].0, "Delivery basis");
    assert!(said[5].1.contains("release/divider.xml: mm"), "{}", said[5].1);
    assert!(said[5].1.contains("origin at the source origin"), "{}", said[5].1);
    assert_eq!(said[6].1, "none");
    let exception = release::Exception {
        what: "R2 sits 0.1 mm inside the courtyard clearance".to_owned(),
        approved_by: "builder".to_owned(),
        reason: "hand-placed and checked on the first unit".to_owned(),
    };
    let unexplained = release::Exception {
        approved_by: String::new(),
        ..exception.clone()
    };
    assert!(approve(&project, unexplained).is_err());
    assert_eq!(approve(&project, exception.clone()), Ok(1));
    let held = last(&project).expect("still prepared");
    assert!(lines(&session, &held)[6].1.contains("approved by builder"));

    // Inspected, it is published: the exported bytes and the record, under release/.
    inspect(&mut session, &prepared);
    assert_eq!(blocking(&session, &prepared), Vec::<String>::new());
    let said = accepted::publish(&mut session, &project).expect("published");
    assert!(said.starts_with(&format!("Published board {BOARD} at revision ")), "{said}");
    let shipped = &prepared.delivery.files[&lince_ailuros_package::path::PackagePath::new(
        "release/divider.xml",
    )
    .expect("a path")];
    let staged = session.sources().get("release/divider.xml").expect("published");
    assert_eq!(staged.role, Role::Derived);
    assert_eq!(staged.digest, shipped.sha256, "the bytes that were read back");
    assert_eq!(staged.inputs, [BOARD, "electronics/divider.kicad_sch", "electronics/divider.kicad_pro"]);
    let first = accepted::read(&session).expect("reads").expect("a record");
    assert_eq!(first.revision, prepared.delivery.revision);
    assert_eq!(first.exceptions, vec![exception.text()], "the exception travels with the set");
    assert!(first.files.iter().all(|f| f.basis.starts_with("mm")), "{:?}", first.files);
    assert_eq!(first.history.len(), 1);
    let read_again = release::read_back(
        Some(&release::Ipc2581::two_sided()),
        session.bytes_of("release/divider.xml").expect("the release"),
    )
    .expect("the published file reads back");
    assert_eq!(summaries(&read_again), (3, 3, 1, 3));
    let release_bytes = session.bytes_of("release/divider.xml").expect("release").to_vec();
    let record_bytes = session.bytes_of(accepted::RECORD).expect("record").to_vec();
    let unchanged = |session: &Session| {
        session.bytes_of("release/divider.xml") == Some(release_bytes.as_slice())
            && session.bytes_of(accepted::RECORD) == Some(record_bytes.as_slice())
    };

    // The same delivery again is refused: it is already the accepted one.
    keep(&project, prepare(&session, "board", None, "m").expect("reviewed again"));
    let again = accepted::publish(&mut session, &project).expect_err("already accepted");
    assert!(again.contains("already the accepted one"), "{again}");

    // Mirror the bottom placement after review: Flip part turns R1 onto the front.
    let (_, flip) = flip_part(&board(&session), "divider.kicad_pcb", "R1").expect("R1 flips");
    edit(&mut session, Edit::Sheet(flip));
    let refused = accepted::publish(&mut session, &project).expect_err("R1 is mirrored");
    assert!(
        refused.contains("R1 on the bottom face is reflected relative to the accepted layout"),
        "{refused}"
    );
    assert!(refused.contains(&format!("{BOARD} was inspected at")), "{refused}");
    assert!(refused.contains("editing stays available"), "{refused}");
    assert!(unchanged(&session), "a blocked publication writes nothing");

    // Restore the last accepted delivery: intact, and the edit is named.
    let restored = accepted::restore(&session, &project).expect("restored");
    assert!(
        restored.starts_with(&format!(
            "Restored the last accepted delivery: board {BOARD} at revision {}",
            first.revision
        )),
        "{restored}"
    );
    assert!(restored.contains("1 file(s) intact under release/"), "{restored}");
    assert!(
        restored.contains(&format!("the project has changed since: {BOARD}")),
        "{restored}"
    );
    assert!(accepted::showing(&project));
    let shown = accepted::lines(&session, &first);
    assert!(shown[0].1.starts_with("accepted "), "{}", shown[0].1);
    assert!(shown[11].1.starts_with("published: the recipient holds this delivery"));

    // Change the source after review: Undo the flip, review again, then turn R2 where it stands.
    session.undo().expect("the flip is undone");
    keep(&project, prepare(&session, "board", None, "m").expect("reviewed again"));
    let turned = pose_part(
        &board(&session),
        "divider.kicad_pcb",
        "R2",
        [30_000_000, 7_540_000],
        30_000,
    )
    .expect("R2 turns where it stands");
    edit(&mut session, Edit::Batch(turned.into_iter().map(Edit::Sheet).collect()));
    let refused = accepted::publish(&mut session, &project).expect_err("the board changed");
    assert!(refused.contains(&format!("{BOARD} was inspected at")), "{refused}");
    assert!(
        !refused.contains("is reflected relative to the accepted layout"),
        "R2 stays on its face: {refused}"
    );
    assert!(unchanged(&session));
    let restored = accepted::restore(&session, &project).expect("restored again");
    assert!(restored.contains(&first.revision.to_string()), "{restored}");
    assert_eq!(
        release::last_accepted(&accepted::read(&session).unwrap().unwrap().history),
        first.history.last()
    );
}

/// The accepted delivery is part of the project: saved, reopened from the archive alone, read
/// by its registered families and restored intact.
#[test]
fn the_accepted_delivery_is_saved_reopened_and_restored() {
    use lince_ailuros_package::write::Expectation;

    let mut session = example();
    let project = session.project().clone();
    let prepared = prepare(&session, "board", None, "m").expect("prepared");
    keep(&project, prepared.clone());
    inspect(&mut session, &prepared);
    let record = accepted::accept(&mut session, &prepared, "2026-12-18T12:00:00Z")
        .expect("accepted");
    let registry = lince_ailuros_project::sources::Registry::standard();
    assert_eq!(registry.family_of("release/divider.xml"), Some("release-ipc2581"));
    assert_eq!(registry.family_of(accepted::RECORD), Some("release-record"));

    let dir = tempfile::tempdir().expect("a scratch directory");
    let path = dir.path().join("Delivered.ailuros");
    let saved = session
        .save_revision(&path, Expectation::absent())
        .expect("the project saves");
    assert!(
        matches!(saved, lince_ailuros_project::session::SaveOutcome::Saved { .. }),
        "{saved:?}"
    );
    let bytes = std::fs::read(&path).expect("the saved archive");
    let reopened = super::super::validated(bytes, "Delivered.ailuros")
        .expect("it reopens")
        .session;
    let again = accepted::read(&reopened).expect("reads").expect("kept");
    assert_eq!(again, record);
    assert_eq!(again.at, "2026-12-18T12:00:00Z");
    let restored = accepted::restore(&reopened, reopened.project()).expect("restored");
    assert!(restored.contains("1 file(s) intact under release/"), "{restored}");
    assert!(restored.contains("its sources are unchanged since"), "{restored}");
}

/// Stage `history` as the part `path`, as `New part` and `Accept change` publish it.
fn stage_part(session: &mut Session, path: &str, history: &lince_world::cad::history::History) {
    use lince_ailuros_project::session::Edit;
    session.install_writer(Discipline::Mechanical, super::super::part::writer);
    let preview = session
        .preview(&Edit::Part {
            path: path.to_owned(),
            features: history.to_json(),
        })
        .expect("the part previews");
    session.apply(preview).expect("the part is published");
}

/// Assign steel@1 to `region` through the material library, as `Accept material` publishes it.
fn assign_steel(session: &mut Session, region: &str) {
    use lince_ailuros_project::session::Edit;
    use lince_specimen::properties::library::{self as materials, Assigned, Change, Library};
    use lince_specimen::properties::material::{MaterialRevision, Property, Source};
    let mut steel = MaterialRevision::new("steel", "1").expect("an identity");
    steel
        .accept(
            Property::new(
                "density",
                "kg/m3",
                7850.,
                20.,
                (200., 400.),
                Source::Supplier {
                    reference: "datasheet S235".into(),
                },
                "1",
            )
            .expect("a whole value"),
        )
        .expect("accepted");
    let mut library =
        Library::read_or_empty(session.bytes_of(materials::PATH)).expect("the library reads");
    library.apply(&Change::Start(steel)).expect("started");
    library
        .apply(&Change::Assign {
            region: region.into(),
            assigned: Assigned::parse("steel@1").expect("an identity"),
        })
        .expect("assigned");
    let preview = session
        .preview(&Edit::Source {
            path: materials::PATH.into(),
            bytes: library.write(),
        })
        .expect("the assignment previews");
    session.apply(preview).expect("the assignment applies");
}

/// 19, "Produce dimensioned views, sections, tolerances, material and finish callouts, inspection
/// points, cut lists and process-specific geometry from the accepted parts." A carrier made
/// through the Part group's changes (an 80 × 40 mm sketch, 8 mm extruded, a 6 mm hole at (20, 10)
/// on the top face, a 2 mm chamfer on the left-front edge) and assigned steel@1 is drawn by the
/// mount's delivery. Every limit is worked by hand from ISO 2768-1 class m: Table 1 gives ±0.3 mm
/// over 30–120 mm, ±0.2 mm over 6–30 mm and ±0.1 mm over 3–6 mm; Table 2 gives ±0.2 mm for a
/// 0.5–3 mm chamfer height. Class c gives ±0.8 mm to the 80 mm width. Each length spans its
/// nominal between its endpoints, from the dimensions typed. The example's parametric plate is no
/// feature history and blocks release by name.
#[test]
fn dimensioned_views_from_the_accepted_parts() {
    use lince_world::cad::edit::{self as part_edit, Change};
    use lince_world::cad::history::Parameter;

    const CARRIER: &str = "mechanical/carrier.json";
    let mm = |v: f64| Parameter::of(v, "mm").expect("a length");
    let mut part = part_edit::new_part("carrier").expect("a new part");
    let plane = part.features[0].id;
    for change in [
        Change::Sketch {
            plane,
            width: mm(80.),
            depth: mm(40.),
        },
        Change::Extrude { height: mm(8.) },
        Change::Hole {
            face: "top".into(),
            diameter: mm(6.),
            x: mm(20.),
            y: mm(10.),
        },
        Change::Chamfer {
            edge: "left-front".into(),
            distance: mm(2.),
        },
    ] {
        part = part_edit::propose(&part, &change).expect("a change the part takes");
    }
    let mut session = example();
    stage_part(&mut session, CARRIER, &part);
    assign_steel(&mut session, CARRIER);

    let mount = prepare(&session, "mount", None, "m").expect("the mount is prepared");
    let drawings = &mount.drawings;
    assert_eq!(drawings.class, drawing::Class::Medium);
    let sheet = drawings
        .sheets
        .iter()
        .find(|s| s.part == CARRIER)
        .expect("the carrier is drawn");
    assert_eq!(sheet.drawing.sheet, "carrier");
    assert_eq!(sheet.drawing.views, vec!["front", "plan", "section A-A"]);

    // (label, view, nominal, low, high, endpoints), by hand.
    type Want = (&'static str, &'static str, f64, f64, f64, Option<[f64; 4]>);
    let want: [Want; 7] = [
        ("feature 2 sketch depth", "plan", 40., 39.7, 40.3, Some([40., -20., 40., 20.])),
        ("feature 2 sketch width", "plan", 80., 79.7, 80.3, Some([-40., -20., 40., -20.])),
        ("feature 3 extrude height", "front", 8., 7.8, 8.2, Some([40., 0., 40., 8.])),
        ("feature 4 hole diameter", "plan", 6., 5.9, 6.1, Some([17., 10., 23., 10.])),
        ("feature 4 hole x", "plan", 20., 19.8, 20.2, Some([0., 10., 20., 10.])),
        ("feature 4 hole y", "plan", 10., 9.8, 10.2, Some([20., 0., 20., 10.])),
        ("feature 5 chamfer distance", "plan", 2., 1.8, 2.2, None),
    ];
    assert_eq!(sheet.lengths.len(), want.len(), "{:#?}", sheet.lengths);
    for (label, view, nominal, low, high, endpoints) in want {
        let l = sheet
            .lengths
            .iter()
            .find(|l| l.label == label)
            .unwrap_or_else(|| panic!("{label} is dimensioned: {:#?}", sheet.lengths));
        assert_eq!(l.view, view, "{label}");
        assert_eq!(l.note.nominal.unit, "mm", "{label}");
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(close(l.note.nominal.value, nominal), "{label}: {:?}", l.note);
        assert!(close(l.note.limits.0.value, low), "{label}: {:?}", l.note);
        assert!(close(l.note.limits.1.value, high), "{label}: {:?}", l.note);
        assert_eq!(l.endpoints, endpoints, "{label}");
        assert_eq!(l.note.feature.path(), Some(CARRIER));
    }
    assert_eq!(sheet.drawing.dimensions.len(), 7);

    // The callouts, the drill table, an inspection point per dimension and the cut list.
    let notes = &sheet.drawing.notes;
    assert!(notes.contains(&"general tolerances ISO 2768-m unless stated".to_owned()));
    assert!(notes.contains(&"material: steel at revision 1 (06)".to_owned()), "{notes:#?}");
    // steel@1 links no grade, so its finish is said to be unstated, not left out (06 line 12).
    assert!(
        notes.contains(
            &"finish: not stated: the material's revision links no grade (06)".to_owned()
        ),
        "{notes:#?}"
    );
    assert!(
        notes.contains(&"drill table: ⌀6 at (20, 10) on 3/face:top, through".to_owned()),
        "{notes:#?}"
    );
    assert_eq!(
        notes.iter().filter(|n| n.starts_with("inspection point ")).count(),
        7
    );
    assert!(
        notes.iter().any(|n| n.starts_with("inspection point ")
            && n.contains("feature 4 hole diameter 6 mm within 5.9 mm to 6.1 mm on plan, by pin gauge")),
        "{notes:#?}"
    );
    assert_eq!(
        sheet.cut,
        format!("{CARRIER} ×1: steel at revision 1 · stock 80 × 40 × 8 mm (its extent)")
    );

    // The section is shown with every other, and the example's plate blocks release by name.
    let said = lines(&session, &mount);
    let (name, text) = &said[9];
    assert_eq!(*name, "Delivery drawing");
    assert!(text.starts_with("general tolerances ISO 2768-m · "), "{text}");
    assert!(
        text.contains("feature 2 sketch width 80 mm within 79.7 mm to 80.3 mm on plan (-40, -20)–(40, -20)"),
        "{text}"
    );
    assert!(text.contains(&format!("cut list: {}", sheet.cut)), "{text}");
    let reasons = blocking(&session, &mount);
    assert!(
        reasons.iter().any(|r| r.starts_with(
            "drawing: mechanical/plate.json: no drawing: it is not a part's feature history (04)"
        )),
        "{reasons:?}"
    );
    assert!(!reasons.iter().any(|r| r.contains(CARRIER)), "{reasons:?}");

    // Another class is another set of limits; a class that is none is refused by name.
    let coarse = prepare(&session, "mount", None, "ISO 2768-c").expect("class c");
    let width = coarse
        .drawings
        .sheets
        .iter()
        .find(|s| s.part == CARRIER)
        .and_then(|s| s.lengths.iter().find(|l| l.label == "feature 2 sketch width"))
        .expect("the width");
    assert_eq!((width.note.limits.0.value, width.note.limits.1.value), (79.2, 80.8));
    let why = prepare(&session, "mount", None, "h7").expect_err("no ISO 2768-1 class");
    assert!(why.contains("is no ISO 2768-1 class"), "{why}");

    // A bare board carries no part: its drawings are its fabrication files.
    let board = prepare(&session, "board", None, "m").expect("the board");
    assert!(board.drawings.sheets.is_empty());
    assert_eq!(
        drawing::text(&board.drawings),
        "no 04 part in this delivery: a board's drawings are its fabrication files"
    );
}

/// ISO 2768-1, read against its published tables: Table 1 (linear), Table 2 (radii and chamfer
/// heights) and Table 3 (angles by the shorter leg), at the edges of their ranges, and each
/// dimension a class gives no tolerance to refused.
#[test]
fn general_tolerances_follow_iso_2768_1() {
    use drawing::Class::{Coarse, Fine, Medium, VeryCoarse};
    let close = |a: f64, b: f64| (a - b).abs() < 1e-12;
    for (class, nominal, deviation) in [
        (Fine, 0.5, 0.05),
        (Fine, 3., 0.05),
        (Fine, 30., 0.1),
        (Fine, 30.01, 0.15),
        (Fine, 2000., 0.5),
        (Medium, 6., 0.1),
        (Medium, 6.5, 0.2),
        (Medium, 120., 0.3),
        (Medium, 400., 0.5),
        (Medium, 1000., 0.8),
        (Medium, 4000., 2.),
        (Coarse, 3., 0.2),
        (Coarse, 4., 0.3),
        (Coarse, 400.5, 2.),
        (VeryCoarse, 6., 0.5),
        (VeryCoarse, 30., 1.),
        (VeryCoarse, 2000., 6.),
    ] {
        let got = class.linear(nominal).expect("a covered length");
        assert!(close(got, deviation), "{class:?} {nominal}: {got}");
    }
    assert!(Medium.linear(0.4).is_err(), "below 0.5 mm");
    assert!(Medium.linear(4000.5).is_err(), "past 4000 mm");
    assert!(VeryCoarse.linear(2.).is_err(), "v has no 0.5–3 mm row");
    assert!(Fine.linear(2500.).is_err(), "f has no 2000–4000 mm row");

    for (class, nominal, deviation) in [
        (Fine, 3., 0.2),
        (Medium, 6., 0.5),
        (Medium, 6.5, 1.),
        (Coarse, 1., 0.4),
        (VeryCoarse, 5., 1.),
        (VeryCoarse, 10., 2.),
    ] {
        let got = class.radius(nominal).expect("a covered radius");
        assert!(close(got, deviation), "{class:?} R{nominal}: {got}");
    }
    assert!(Medium.radius(0.3).is_err());

    // Degrees: 1° = 60′.
    for (class, leg, minutes) in [
        (Medium, Some(10.), 60.),
        (Medium, Some(20.), 30.),
        (Medium, Some(120.), 20.),
        (Medium, Some(400.), 10.),
        (Medium, Some(401.), 5.),
        (Coarse, Some(5.), 90.),
        (Coarse, Some(50.), 60.),
        (VeryCoarse, Some(100.), 60.),
        (VeryCoarse, None, 20.),
    ] {
        let got = class.angular(leg);
        assert!(close(got, minutes / 60.), "{class:?} {leg:?}: {got}");
    }
}

/// A sheet-metal part is drawn flat: its blank and bend line from its own stock and flanges.
/// Worked by hand: 2 mm stock 20 mm wide, K 0.44, a 30 mm flange, then a 90° bend about a 2 mm
/// inside radius and a 20 mm flange. The bend allowance is (2 + 0.44 × 2) × π/2 = 4.523893 mm,
/// so the blank is 30 + 20 + 4.523893 = 54.523893 mm long and the bend line sits at
/// 30 + 4.523893 / 2 = 32.261947 mm. ISO 2768-m: the blank ±0.3 mm, the 90° bend, whose shorter
/// leg is 20 mm, ±0°30′.
#[test]
fn a_sheet_part_is_drawn_flat_with_its_bend_lines() {
    use lince_world::cad::history::{FeatureKind, History, Parameter, Reference};
    use std::collections::BTreeMap;

    const BRACKET: &str = "mechanical/bracket.json";
    let p = |v: f64, unit: &str| Parameter::of(v, unit).expect("a value");
    let mut part = History {
        name: Some("bracket".into()),
        ..History::default()
    };
    let plane = part
        .push(FeatureKind::Plane, Vec::new(), BTreeMap::new())
        .expect("the base plane");
    let sheet = part
        .push(
            FeatureKind::Sheet,
            vec![Reference::new(plane, "plane", "base")],
            BTreeMap::from([
                ("thickness_mm".into(), p(2., "mm")),
                ("width_mm".into(), p(20., "mm")),
                ("length_mm".into(), p(30., "mm")),
                ("k_factor".into(), p(0.44, "1")),
            ]),
        )
        .expect("the sheet");
    part.push(
        FeatureKind::Flange,
        vec![Reference::new(sheet, "edge", "end")],
        BTreeMap::from([
            ("length_mm".into(), p(20., "mm")),
            ("radius_mm".into(), p(2., "mm")),
            ("angle_deg".into(), p(90., "deg")),
        ]),
    )
    .expect("the flange");
    let mut session = example();
    stage_part(&mut session, BRACKET, &part);
    assign_steel(&mut session, BRACKET);

    let mount = prepare(&session, "mount", None, "m").expect("the mount");
    let drawn = mount
        .drawings
        .sheets
        .iter()
        .find(|s| s.part == BRACKET)
        .expect("the bracket is drawn");
    let allowance = (2. + 0.44 * 2.) * std::f64::consts::FRAC_PI_2;
    let blank = 50. + allowance;
    let station = 30. + allowance / 2.;
    let find = |label: &str| {
        drawn
            .lengths
            .iter()
            .find(|l| l.label == label)
            .unwrap_or_else(|| panic!("{label}: {:#?}", drawn.lengths))
    };
    let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let length = find("feature 2 sheet flat blank length");
    assert_eq!(length.view, "flat pattern");
    assert!(close(length.note.nominal.value, blank), "{:?}", length.note);
    assert!(close(length.note.limits.1.value - length.note.nominal.value, 0.3));
    let width = find("feature 2 sheet width");
    assert_eq!(width.view, "flat pattern");
    let [x0, y0, x1, y1] = width.endpoints.expect("drawn across the blank's far edge");
    assert!(close(x0, blank) && close(y0, 0.) && close(x1, blank) && close(y1, 20.));
    let bend = find("feature 2 sheet bend line 1");
    assert!(close(bend.note.nominal.value, station), "{:?}", bend.note);
    let angle = find("feature 3 flange angle");
    assert_eq!(angle.note.nominal.unit, "°");
    assert!(close(angle.note.limits.0.value, 89.5) && close(angle.note.limits.1.value, 90.5));
    let radius = find("feature 3 flange radius");
    assert!(close(radius.note.limits.1.value, 2.2), "Table 2: ±0.2 mm");
    assert!(
        drawn.drawing.notes.iter().any(|n| n.contains("flat pattern: blank 54.523893 × 20 × 2 mm")
            && n.contains("bend 1 at 32.261947 mm, 90° about inside radius 2 mm, allowance 4.523893 mm")),
        "{:#?}",
        drawn.drawing.notes
    );
    assert_eq!(
        drawn.cut,
        format!("{BRACKET} ×1: steel at revision 1 · stock 54.523893 × 20 × 2 mm (flat blank)")
    );
}

/// 19, "Reuse `crates/interface/src/driver/shop_drawing.rs` for the mechanical drawing view …
/// stage one coherent set under `release/`." The carrier (80 × 40 × 8 mm, a 6 mm hole at
/// (20, 10), steel@1) is drawn as `release/carrier.svg`, every length with endpoints in the
/// canonical dimensioned line Manufacturing drawing exchanges, and the assembly's sheet draws the
/// plug within the example's opening: centre 10 mm, plug 5 mm, opening 6 mm, so the edge runs
/// (7.5, 0)–(12.5, 0), nominal 5 mm, −5 / +1 mm (limits 0 and 6). Both files are read back by
/// shop_drawing's own reader and by the `release-drawing` family, and accepting the delivery
/// stages them as derived members with their inputs and producer.
#[test]
fn the_delivery_drawings_are_staged_under_release() {
    use super::super::super::shop_drawing;
    use lince_world::cad::edit::{self as part_edit, Change};
    use lince_world::cad::history::Parameter;

    const CARRIER: &str = "mechanical/carrier.json";
    let mm = |v: f64| Parameter::of(v, "mm").expect("a length");
    let mut part = part_edit::new_part("carrier").expect("a new part");
    let plane = part.features[0].id;
    for change in [
        Change::Sketch {
            plane,
            width: mm(80.),
            depth: mm(40.),
        },
        Change::Extrude { height: mm(8.) },
        Change::Hole {
            face: "top".into(),
            diameter: mm(6.),
            x: mm(20.),
            y: mm(10.),
        },
    ] {
        part = part_edit::propose(&part, &change).expect("a change the part takes");
    }
    let revision = part.revision();
    let rev = &revision[..12];
    let mut session = example();
    stage_part(&mut session, CARRIER, &part);
    assign_steel(&mut session, CARRIER);

    let mount = prepare(&session, "mount", None, "m").expect("the mount");
    let preview = mount.delivery.preview();
    let files: Vec<&str> = preview.files.iter().map(|(p, _, _)| p.as_str()).collect();
    assert_eq!(files, vec!["release/assembly.sheet.svg", "release/carrier.svg"]);
    assert!(preview.files.iter().all(|(_, role, producer)| {
        *role == Role::Derived && producer == drawing::SVG_PRODUCER
    }));

    // Every drawn line is the canonical dimension of its own source, read back by shop_drawing.
    let registry = lince_ailuros_project::sources::Registry::standard();
    let read = |path: &str| -> Vec<(String, [f64; 4], f64, f64, f64)> {
        let out = lince_ailuros_package::path::PackagePath::new(path).expect("a path");
        let bytes = &mount.delivery.files[&out].bytes;
        assert_eq!(registry.family_of(path), Some("release-drawing"));
        registry
            .validate(path, bytes)
            .unwrap_or_else(|why| panic!("{path} reads as a drawing: {why}"));
        let text = std::str::from_utf8(bytes).expect("text");
        text.lines()
            .filter_map(|line| {
                let source = line.split_once("<metadata>")?.1.split_once("</metadata>")?.0;
                assert_eq!(shop_drawing::exchange(source).as_deref(), Ok(line));
                let d = shop_drawing::dimension(source).expect("a dimension");
                Some((d.feature.to_owned(), d.endpoints, d.length, d.minus, d.plus))
            })
            .collect()
    };
    let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
    let carrier = read("release/carrier.svg");
    // Six lengths have endpoints on their views; none is drawn twice.
    assert_eq!(carrier.len(), 6, "{carrier:?}");
    let width = carrier
        .iter()
        .find(|(feature, ..)| *feature == format!("carrier.2.width_mm@{rev}"))
        .expect("the width is drawn");
    assert_eq!(width.1, [-40., -20., 40., -20.]);
    assert!(close(width.2, 80.) && close(width.3, 0.3) && close(width.4, 0.3), "{width:?}");
    let bore = carrier
        .iter()
        .find(|(feature, ..)| *feature == format!("carrier.4.diameter_mm@{rev}"))
        .expect("the bore is drawn");
    assert_eq!(bore.1, [17., 10., 23., 10.]);
    assert!(close(bore.2, 6.) && close(bore.3, 0.1) && close(bore.4, 0.1), "{bore:?}");
    let assembly = read("release/assembly.sheet.svg");
    let [(feature, edge, length, minus, plus)] = assembly.as_slice() else {
        panic!("the opening alone is drawn: {assembly:?}");
    };
    assert!(feature.starts_with("opening.plug_width_mm@"), "{feature}");
    assert_eq!(*edge, [7.5, 0., 12.5, 0.]);
    assert!(close(*length, 5.) && close(*minus, 5.) && close(*plus, 1.));
    // The notes travel as text: the callouts and every inspection point.
    let text = String::from_utf8(
        mount.delivery.files[&lince_ailuros_package::path::PackagePath::new("release/carrier.svg")
            .expect("a path")]
            .bytes
            .clone(),
    )
    .expect("text");
    assert!(text.contains("<text data-note=\"2\">material: steel at revision 1 (06)</text>"));
    assert!(text.contains(
        "<text data-note=\"3\">finish: not stated: the material's revision links no grade (06)</text>"
    ));
    assert_eq!(text.matches(">inspection point ").count(), 6, "{text}");
    assert!(text.contains("feature 3 extrude height 8 mm within 7.8 mm to 8.2 mm on front, by "));

    // Accepting the delivery stages both beside their inputs, with the producer that made them.
    let record = accepted::accept(&mut session, &mount, "2026-12-18T12:00:00Z")
        .expect("the reviewed set is staged");
    let staged = &session.sources()["release/carrier.svg"];
    assert_eq!(staged.role, Role::Derived);
    assert_eq!(staged.producer.as_deref(), Some(drawing::SVG_PRODUCER));
    assert!(staged.inputs.contains(&CARRIER.to_owned()), "{:?}", staged.inputs);
    assert!(
        staged.inputs.contains(&"materials/library.json".to_owned()),
        "{:?}",
        staged.inputs
    );
    assert!(
        session.sources()["release/assembly.sheet.svg"]
            .inputs
            .contains(&"mechanical/opening.json".to_owned())
    );
    assert!(record.files.iter().any(|f| f.path == "release/carrier.svg"));
}

#[test]
fn workshop_delivery_preserves_voids_population_and_process_artwork() {
    use lince_ecad::fabrication::shop::prepare;
    use lince_ecad::fabrication_review::shop::received;
    let session=example();
    let mut text=std::str::from_utf8(session.bytes_of(BOARD).unwrap()).unwrap().to_string();
    text.insert_str(text.rfind(')').unwrap(),r#"
      (gr_rect (start 34 18) (end 37 21) (stroke (width 0.05) (type default)) (fill no)
        (layer "Edge.Cuts") (uuid "22222222-3333-4444-8555-111111111111"))
    "#);
    let file=BoardFile::parse("divider.kicad_pcb",text.as_bytes()).unwrap();
    let physical=Finished::read(&file,[0,0]).unwrap();
    let omitted=BTreeSet::from([file.placements().iter().find(|p|p.reference()==Some("R1")).unwrap().uuid.clone()]);
    let mut process=lince_ecad::rules::process::preset("2-layer standard").unwrap();
    let output=prepare(&physical,&process,&Default::default(),&omitted).unwrap();
    assert!(output.blocks.is_empty(),"{:?}",output.blocks);
    let xml=output.xml;
    assert!(xml.contains("<Cutout>"));
    assert!(xml.contains("name=\"R1\" populate=\"false\""));
    assert_eq!(xml.matches("<PhyNetPoint ").count(),10);
    let paste=xml.split_once("<LayerFeature layerRef=\"B.Paste\">").unwrap().1.split_once("</LayerFeature>").unwrap().0;
    assert_eq!(paste.matches("<Pad>").count(),2);
    assert!(paste.contains("x=\"30\""));
    assert!(!paste.contains("x=\"21\""));
    received(&xml,&physical,&process,&omitted).unwrap();
    for (before,after) in [
        ("x=\"34\"","x=\"35\""),("quantity=\"1\"","quantity=\"9\""),
        ("exposure=\"EXPOSED\"","exposure=\"COVERED\""),
        ("SOLDERPASTE","SOLDERMASK"),("lineWidth=\"0.15\"","lineWidth=\"0.10\""),
        ("fromLayer=\"F.Cu\"","fromLayer=\"B.Cu\""),("mirror=\"true\"","mirror=\"false\""),
    ]{
        let bad=xml.replacen(before,after,1);
        assert_ne!(xml,bad);
        assert!(received(&bad,&physical,&process,&omitted).is_err(),"{before}");
    }
    process.limits.min_drill=500_000;
    let narrow=prepare(&physical,&process,&Default::default(),&omitted).unwrap();
    assert!(narrow.blocks.iter().any(|s|s.contains("Drill")));
    let refusal = received(&xml, &physical, &process, &omitted).unwrap_err();
    assert!(refusal.contains("Drill"), "{refusal}");
}


#[test]
fn a_reinspection_keeps_the_first_observation_and_uncertainty_can_block_release() {
    let mut s = example();
    let p = prepare(&s, "board", None, "m").unwrap();
    let first = "evidence/inspection/drills.json";
    let second = "evidence/inspection/drills.000002.json";
    let mut caliper = setup("drills");
    let a = inspection::record(&mut s, &p, "drills", "1,1,1,0.46", &caliper).unwrap();
    assert!(a.contains("the step holds"));
    let original = s.sources()[first].clone();
    caliper.uncertainty = 0.03;
    caliper.at_unix_ms += 1;
    let b = inspection::record(&mut s, &p, "drills", "1,1,1,0.46", &caliper).unwrap();
    assert!(b.contains("inconclusive"));
    assert_eq!(s.sources()[first], original);
    let entry: serde_json::Value = serde_json::from_slice(s.bytes_of(second).unwrap()).unwrap();
    assert_eq!(entry["prior_sha256"], original.digest);
    assert_eq!(entry["acquisition"]["uncertainty"], 0.03);
    assert!(blocking(&s, &p).iter().any(|why| why.contains("inconclusive")));
    assert!(s.unstage_source(second).is_none());
    assert!(inspection::describe(&s, "drills").unwrap().contains("2 record(s)"));
}


/// An incomplete series must block its own step even when other inspections
/// have more recent readings or names that share the start of the step ID.
#[test]
fn inspection_histories_isolate_steps_and_refuse_a_gap_at_the_end_of_the_index() {
    let mut s = example();
    let p = prepare(&s, "board", None, "m").unwrap();
    inspect(&mut s, &p);
    let before = inspection::describe(&s, "drills").unwrap();
    assert!(before.contains("1 record(s)"));
    s.stage_source(
        "evidence/inspection/drills-extra.json",
        b"{}".to_vec(),
        Role::Evidence,
    )
    .unwrap();
    assert_eq!(inspection::describe(&s, "drills").unwrap(), before);

    let third = "evidence/inspection/drills.000003.json";
    s.stage_source(third, b"{}".to_vec(), Role::Evidence)
        .unwrap();
    let gap = inspection::describe(&s, "drills").unwrap_err();
    assert!(gap.contains("drills.000002.json"), "{gap}");
    let delivery = current(&s, &p);
    let held = |id: &str| {
        delivery
            .inspection
            .iter()
            .find(|step| step.id == id)
            .unwrap()
            .evidence
            .is_some()
    };
    assert!(!held("drills"));
    assert!(held("faces"));
    assert!(held("continuity"));
}

#[test]
fn unpopulated_positions_keep_their_copper_but_require_an_empty_site() {
    use super::inspection::{Expected, Judged, judge};

    let session = example();
    let board = BoardFile::parse("divider.kicad_pcb", session.bytes_of(BOARD).unwrap()).unwrap();
    let resistor = board.placements().iter().find(|p| p.reference() == Some("R1")).unwrap();
    let mut delivery = Delivery::new(&revision(&session), DeliveryKind::Kit);
    let mut expected = Expected::default();
    for (prefix, omit) in [
        ("B1/", BTreeSet::from([resistor.uuid.clone()])),
        ("B2/", BTreeSet::new()),
    ] {
        let read = read_board(&session, BOARD, &board, &omit).unwrap();
        assert!(read.findings.is_empty(), "{:?}", read.findings);
        include_board(
            &mut delivery, &mut expected, prefix,
            read.placements, &read.unpopulated, read.observed,
        );
    }
    let read = delivery.readback.unwrap();
    assert_eq!((read.placements, read.component_holes, read.vias, read.groups), (6, 6, 2, 6));
    assert_eq!(read.geometry.drills.len(), 8);
    assert_eq!(read.geometry.pads.len(), 14);
    assert_eq!(read.geometry.islands.len(), 6);
    assert_eq!(read.geometry.pads["B1/R1.1"], read.geometry.pads["B2/R1.1"]);
    assert_eq!(expected.unpopulated, BTreeSet::from(["B1/R1".to_owned()]));
    assert_eq!(expected.faces.len(), 5);
    let correct = "B1/J1 top, B1/R1 DNP, B1/R2 bottom, B2/J1 top, B2/R1 bottom, B2/R2 bottom";
    assert!(matches!(judge("faces", correct, &expected), Ok(Judged::Meets(_))));
    for wrong in [
        correct.replace("DNP", "bottom"),
        correct.replace("B1/R1 DNP, ", ""),
        correct.replace("B2/R1 bottom", "B2/R1 DNP"),
    ] {
        assert!(matches!(judge("faces", &wrong, &expected), Ok(Judged::Fails(_))), "{wrong}");
    }
    assert!(judge("faces", &format!("{correct}, B1/R1 bottom"), &expected).is_err());
}


/// Read the IPC payload after each change. A live or retained board read
/// must never let preparation publish the preceding revision's contacts.
#[test]
fn handoff_tracks_the_current_connector_after_move_and_undo() {
    use lince_ailuros_project::session::Edit;

    let mut session = example();
    let inspect = |s: &Session, x: f64| {
        let prepared = prepare(s, "board", None, "m").unwrap();
        let observed = prepared.delivery.readback.as_ref().unwrap();
        assert!(observed.mismatches.is_empty(), "{:?}", observed.mismatches);
        let geometry = observed.geometry.in_board_frame();
        assert_eq!((geometry.pads.len(), geometry.islands.len()), (7, 3));
        for (pin, y) in [("J1.1", 5.), ("J1.2", 7.54), ("J1.3", 10.08)] {
            let pad = &geometry.pads[pin];
            assert!((pad.x_mm - x).abs() <= 0.001 && (pad.y_mm - y).abs() <= 0.001);
        }
        assert_eq!(geometry.pads["R1.1"].x_mm, 21.);
        let board = prepared
            .delivery
            .sources
            .iter()
            .find(|c| c.path.as_str() == BOARD)
            .unwrap();
        assert_eq!(board.inspected, s.sources()[BOARD].digest);
        // Check every inspected member independently of the staging index.
        for check in &prepared.delivery.sources {
            let bytes = s.bytes_of(check.path.as_str()).unwrap();
            assert_eq!(check.inspected, release::digest(bytes));
            assert_eq!(check.found, check.inspected);
        }
        assert!(current(s, &prepared).changed_sources().is_empty());
        prepared
    };
    let old = session.board_file(BOARD).unwrap();
    let first = inspect(&session, 10.);
    let changes =
        super::super::board::move_part(&old, "divider.kicad_pcb", "J1", [11_000_000, 5_000_000])
            .unwrap();
    let edit = Edit::Batch(changes.into_iter().map(Edit::Sheet).collect());
    let preview = session.preview(&edit).unwrap();
    assert!(current(&session, &first).changed_sources().is_empty());
    session.apply(preview).unwrap();
    assert!(
        current(&session, &first)
            .changed_sources()
            .iter()
            .any(|c| c.path.as_str() == BOARD)
    );
    let moved = inspect(&session, 11.);
    session.undo().unwrap();
    assert!(
        current(&session, &moved)
            .changed_sources()
            .iter()
            .any(|c| c.path.as_str() == BOARD)
    );
    assert!(current(&session, &first).changed_sources().is_empty());
    inspect(&session, 10.);
}
