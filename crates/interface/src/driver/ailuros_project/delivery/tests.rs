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
    assert_eq!(prepared.materials, vec![(BOARD.to_owned(), None)]);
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
    assert!(reasons.contains(&format!("{BOARD}: no material assigned")), "{reasons:?}");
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
/// changed; editing goes on throughout.
#[test]
fn an_observation_holds_its_step_and_a_later_edit_shows_the_source_changed() {
    let mut session = example();
    session
        .stage_source(
            "evidence/inspection/continuity.json",
            b"{\"groups\": 3, \"unintended\": 0}\n".to_vec(),
            Role::Source,
        )
        .expect("an observation stages");
    let prepared = prepare(&session, "board", None).expect("prepared");
    let continuity = &prepared.delivery.inspection[0];
    assert!(continuity.evidence.is_some());
    let reasons = blocking(&session, &prepared);
    assert!(
        !reasons.iter().any(|r| r.starts_with("continuity ")),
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
