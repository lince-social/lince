//! 19 · the delivery Prepare handoff presents, on the published divider example.
//!
//! Worked by hand from `19-manufacturing.lingua` and the example's board: J1 on the front at
//! (10, 5) mm, R1 and R2 on the back; three plated component holes at 1 mm and one via at 0.4 mm;
//! three connected groups, VIN, SENSE and RET; seven terminals.

use super::*;
use lince_ailuros_package::Role;

fn example() -> Session {
    super::super::validated(super::super::EXAMPLE.to_vec(), super::super::EXAMPLE_NAME)
        .expect("the embedded example opens")
        .session
}

const BOARD: &str = "electronics/divider.kicad_pcb";

/// The board delivery presents every section together, reads the accepted layout back from its
/// own IPC-2581C bytes, and writes nothing; no material and no recorded inspection block it.
#[test]
fn the_board_delivery_presents_every_section_and_reads_the_accepted_layout_back() {
    let session = example();
    let prepared = prepare(&session, "", None).expect("the one board is delivered");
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
            "Delivery readback",
            "Delivery dependencies",
            "Delivery preview",
            "Delivery blocked",
        ]
    );
    assert!(said[5].1.contains("agrees with the accepted layout"), "{}", said[5].1);
}

/// A recorded observation holds its step; a source changed after preparation is named as
/// changed, and the observation made on the earlier board no longer holds; editing goes on
/// throughout.
#[test]
fn an_observation_holds_its_step_and_a_later_edit_shows_the_source_changed() {
    let mut session = example();
    let prepared = prepare(&session, "board", None).expect("prepared");
    assert!(prepared.delivery.inspection[0].evidence.is_none());
    let said = inspection::record(&mut session, &prepared, "continuity", "3, 0")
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

    let unit = prepare(&session, "programmed-unit", None).expect("prepared");
    assert!(unit.delivery.firmware.is_none());
    assert!(
        blocking(&session, &unit)
            .iter()
            .any(|r| r.starts_with("release.firmware-artifact has no recorded observation")),
    );
    let mount = prepare(&session, "mount", None).expect("prepared");
    assert!(mount.delivery.readback.is_none());
    assert_eq!(lines(&session, &mount)[5].1, "no board in this delivery");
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
    let mount = prepare(&session, "mount", None).expect("the mount is prepared");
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

    let mount = prepare(&session, "mount", None).expect("prepared again");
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

/// Record what the recipient's three board steps observed, by hand from the example.
fn inspect(session: &mut Session, prepared: &Prepared) {
    for (step, observed) in [
        ("continuity", "3, 0"),
        ("faces", "J1 top, R1 bottom, R2 bottom"),
        ("drills", "1, 1, 1, 0.4"),
    ] {
        let said = inspection::record(session, prepared, step, observed)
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
    let prepared = prepare(&session, "board", None).expect("the board delivery");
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
    assert_eq!(staged.inputs, vec![BOARD.to_owned(), "electronics/divider.kicad_sch".to_owned()]);
    let first = accepted::read(&session).expect("reads").expect("a record");
    assert_eq!(first.revision, prepared.delivery.revision);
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
    keep(&project, prepare(&session, "board", None).expect("reviewed again"));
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
    assert!(shown[8].1.starts_with("published: the recipient holds this delivery"));

    // Change the source after review: Undo the flip, review again, then turn R2 where it stands.
    session.undo().expect("the flip is undone");
    keep(&project, prepare(&session, "board", None).expect("reviewed again"));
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
    let prepared = prepare(&session, "board", None).expect("prepared");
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
