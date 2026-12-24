//! 05 `connector_clearance` on the published divider example, through the session the app uses.
//!
//! Every expected value is worked by hand from `05-assembly.lingua` and the example's files, not
//! read back from this module:
//!
//! - the opening is 6 mm wide at x = 10 mm, so its walls stand at x = 7 and 13 mm; the plug is
//!   5 mm wide and centred on J1's origin;
//! - J1 stands at (10, 5) mm, so the plug spans 7.5 to 12.5 mm and each gap is +0.500 mm;
//! - J1 moved to (11, 5) mm spans 8.5 to 13.5 mm: right gap 13 − 13.5 = −0.500 mm;
//! - the opening moved to x = 11 mm has its right wall at 14 mm: +0.500 mm again;
//! - the copper: VIN runs (10, 5)–(21, 5), RET (10, 10.08)–(30, 10.08) and SENSE (10, 7.54)–(16,
//!   7.54), the via at 16 mm, then on to R1.2 and R2.1. Every track leaves J1 rightwards past the
//!   moved pads' centres, so the seven pads stay in the same three groups after the move.

use super::*;
use lince_ailuros_package::Limits;
use lince_ailuros_package::read::Archive;
use lince_ailuros_project::scene::parse_decimal;
use lince_ailuros_project::session::{Expectation, SaveOutcome};

/// The divider the plan publishes, as `Open example` opens it.
const EXAMPLE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
));
const PCB: &str = "electronics/divider.kicad_pcb";
/// J1's footprint, by the UUID `assembly/bindings.json` binds `head-test/sense` to.
const J1: &str = "9a510d2b-744a-40a6-aaeb-000000000100";
/// 05 reads nominal coordinates within 0.001 mm.
const NOMINAL_MM: f64 = 0.001;
/// The seven terminals and the copper that joins them, worked from the example's tracks.
const GROUPS: &str = "7 pads · 3 connected group(s): J1.1 R1.1 on VIN | J1.2 R1.2 R2.1 on SENSE \
                      | J1.3 R2.2 on RET · 0 pad(s) alone";
const PLACED: &str =
    "occurrence 1 (electronics/divider.kicad_pcb) at (0, 0, 2) mm, turned 0° about z";

fn open(bytes: Vec<u8>) -> Session {
    let mut archive = Archive::from_bytes(bytes).expect("a readable archive");
    Session::open(&mut archive, Limits::DEFAULT)
        .expect("the archive opens as a project")
        .0
}

/// Preview and apply one edit, as `apply_edit` does: the sources it restaged.
fn apply(session: &mut Session, edit: Edit) -> Vec<String> {
    let preview = session.preview(&edit).expect("the edit previews");
    let sources = preview.sources.clone();
    session.apply(preview).expect("the edit applies");
    sources
}

/// The right gap and J1's x, read from the session's files now.
fn read_now(session: &Session) -> (f64, f64) {
    let opening = opening_of(session).expect("the opening");
    let plug = plug_of(session, &opening).expect("the plug");
    assert_eq!((plug.reference.as_str(), plug.uuid.as_str()), ("J1", J1));
    assert_eq!(plug.board, PCB);
    (gap(&opening, plug.x_mm, Wall::Right).gap_mm, plug.x_mm)
}

fn decimal(text: &str) -> lince_scene::doc::Decimal {
    parse_decimal(text).expect("a decimal")
}

#[test]
fn copper_groups_are_available_before_the_first_opening_or_binding() {
    use lince_ailuros_project::session::Seed;

    let (mut session, _) = Session::new_project("Head", Seed::Sheet).unwrap();
    assert_eq!(terminals_text(&session), "This project has no board yet.");
    let bytes = open(EXAMPLE.to_vec()).bytes_of(PCB).unwrap().to_vec();
    for path in [PCB, "electronics/second.kicad_pcb"] {
        apply(&mut session, Edit::Source { path: path.into(), bytes: bytes.clone() });
        assert!(opening_of(&session).is_err());
        assert!(bindings_of(&session).is_err());
        let copper = terminals_text(&session);
        assert_eq!(copper.lines().next().unwrap(), format!("{PCB}: {GROUPS}"));
        assert_eq!(copper.lines().last().unwrap(), format!("{path}: {GROUPS}"));
    }
}

#[test]
fn moving_j1_closes_the_right_gap_and_changing_only_the_opening_reopens_it() {
    let mut session = open(EXAMPLE.to_vec());

    // Initial fit: +0.50 mm on each side.
    let (right, x) = read_now(&session);
    assert!((x - 10.0).abs() <= NOMINAL_MM, "J1 at x = {x} mm");
    assert!((right - 0.5).abs() <= NOMINAL_MM, "{right}");
    let opening = opening_of(&session).expect("the opening");
    assert!(gap(&opening, x, Wall::Right).clear());
    assert!((gap(&opening, x, Wall::Left).gap_mm - 0.5).abs() <= NOMINAL_MM);
    assert_eq!(
        gap_text(&session, Wall::Right),
        "+0.500 mm · clear · right wall x 13 mm − plug right edge x 12.5 mm · J1 x 10 mm"
    );
    assert_eq!(
        gap_text(&session, Wall::Left),
        "+0.500 mm · clear · plug left edge x 7.5 mm − left wall x 7 mm · J1 x 10 mm"
    );
    assert_eq!(
        opening_text(&session),
        "mechanical/opening.json · occurrence head-test · frame board-top · port sense · opening \
         centre x 10 mm, 6 mm wide · plug 5 mm wide"
    );
    assert_eq!(
        plug_text(&session),
        format!(
            "J1 on {PCB} at x 10 mm, read from the board now · footprint {J1} bound to \
             head-test/sense in assembly/bindings.json"
        )
    );
    assert_eq!(terminals_text(&session), format!("{PCB}: {GROUPS}"));

    // The board takes its place in the assembly, 2 mm up.
    assert_eq!(
        placement_text(&session),
        "The project has no assembly yet: the board has no place in one."
    );
    let (ops, _) = model::add_occurrence(
        session.scene(),
        PCB,
        ["0", "0", "2"].map(decimal),
        decimal("0"),
    )
    .expect("the board's occurrence");
    apply(&mut session, Edit::Scene(ops));
    assert_eq!(placement_text(&session), PLACED);

    // Move J1 right 1 mm with the Board editor's own move: −0.50 mm, an interference.
    let board = BoardFile::parse("divider.kicad_pcb", session.bytes_of(PCB).expect("the board"))
        .expect("the board reads");
    let moved = super::super::super::board::move_part(
        &board,
        "divider.kicad_pcb",
        "J1",
        [11_000_000, 5_000_000],
    )
    .expect("J1 moves");
    // Its three track starts move with it, as one edit of the board.
    assert_eq!(moved.len(), 4, "J1's placement and its three track starts");
    let moved = Edit::Batch(moved.into_iter().map(Edit::Sheet).collect());
    assert_eq!(apply(&mut session, moved), vec![PCB.to_owned()]);
    let (right, x) = read_now(&session);
    assert!((x - 11.0).abs() <= NOMINAL_MM, "J1 at x = {x} mm");
    assert!((right + 0.5).abs() <= NOMINAL_MM, "{right}");
    let opening = opening_of(&session).expect("the opening");
    assert!(gap(&opening, x, Wall::Right).interfering());
    assert!(gap_text(&session, Wall::Right).starts_with("\u{2212}0.500 mm · interference · "));
    assert_eq!(terminals_text(&session), format!("{PCB}: {GROUPS}"));
    let moved_trace = impact::trace(&session).expect("connector comparison");
    assert!(moved_trace.contains("Cutout right · +0.500 mm → −0.500 mm interference"));
    assert!(moved_trace.contains("Copper before") && moved_trace.contains("Copper now"));
    assert!(moved_trace.contains("J1.2 · SENSE → SENSE"));
    assert!(moved_trace.contains("Firmware · ") && moved_trace.contains("Cable · "));
    let board_bytes = session.bytes_of(PCB).expect("the board").to_vec();

    // Change only the opening: one source restaged, the board's bytes and place untouched.
    let typed = Typed {
        centre: "11".to_owned(),
        ..Typed::default()
    };
    let bytes = edited(session.bytes_of(opening::PATH), &typed).expect("the edited opening");
    assert_eq!(
        apply(
            &mut session,
            Edit::Source {
                path: opening::PATH.to_owned(),
                bytes,
            }
        ),
        vec![opening::PATH.to_owned()]
    );
    let (right, _) = read_now(&session);
    assert!((right - 0.5).abs() <= NOMINAL_MM, "{right}");
    assert_eq!(session.bytes_of(PCB), Some(board_bytes.as_slice()));
    let repaired = impact::trace(&session).expect("follow just the opening edit");
    assert!(repaired.contains("Cutout right · +0.500 mm → −0.500 mm interference · now +0.500 mm clear"));
    session.undo().expect("undo the repair");
    assert_eq!(impact::trace(&session).unwrap(), moved_trace);
    session.redo().expect("redo the repair");
    assert_eq!(impact::trace(&session).unwrap(), repaired);

    // Save, reopen from the archive alone: +0.50 mm, J1 still at 11 mm, the board where it was
    // placed and every terminal on the copper it started on.
    let dir = tempfile::tempdir().expect("a scratch directory");
    let path = dir.path().join("Clearance.ailuros");
    assert!(matches!(
        session.save_revision(&path, Expectation::absent()),
        Ok(SaveOutcome::Saved { .. })
    ));
    drop(session);
    let reopened = open(std::fs::read(&path).expect("the archive"));
    let (right, x) = read_now(&reopened);
    assert!((right - 0.5).abs() <= NOMINAL_MM, "{right}");
    assert!((x - 11.0).abs() <= NOMINAL_MM, "J1 at x = {x} mm");
    assert_eq!(reopened.bytes_of(PCB), Some(board_bytes.as_slice()));
    assert_eq!(placement_text(&reopened), PLACED);
    assert_eq!(terminals_text(&reopened), format!("{PCB}: {GROUPS}"));
    assert_eq!(
        gap_text(&reopened, Wall::Right),
        "+0.500 mm · clear · right wall x 14 mm − plug right edge x 13.5 mm · J1 x 11 mm"
    );
}

/// `Save opening` keeps every field it is not given, needs all six for a new file, and refuses an
/// unreadable file, a bad number and an edit that changes nothing; the session refuses an
/// opening of another layout.
#[test]
fn save_opening_changes_only_what_is_typed_and_refuses_the_rest() {
    let session = open(EXAMPLE.to_vec());
    let current = session.bytes_of(opening::PATH).expect("the example's opening");
    let record = String::from_utf8(current.to_vec()).expect("UTF-8");

    let wider = edited(
        Some(current),
        &Typed {
            width: "6.5 mm".to_owned(),
            ..Typed::default()
        },
    )
    .expect("a wider opening");
    assert_eq!(
        String::from_utf8(wider).expect("UTF-8"),
        record.replace("\"opening_width_mm\": 6,", "\"opening_width_mm\": 6.5,")
    );
    let unchanged = edited(Some(current), &Typed::default()).unwrap_err();
    assert!(unchanged.contains("unchanged"), "{unchanged}");
    let same = edited(
        Some(current),
        &Typed {
            centre: "10".to_owned(),
            ..Typed::default()
        },
    );
    assert!(same.is_err());
    for (bad, said) in [
        (
            Typed {
                width: "0".to_owned(),
                ..Typed::default()
            },
            "opening_width_mm",
        ),
        (
            Typed {
                centre: "ten".to_owned(),
                ..Typed::default()
            },
            "Opening centre x",
        ),
    ] {
        let why = edited(Some(current), &bad).unwrap_err();
        assert!(why.contains(said), "{why}");
    }
    let tampered = record.replace("\"plug_width_mm\": 5", "\"plug_width_mm\": 5, \"mystery\": 1");
    let why = edited(
        Some(tampered.as_bytes()),
        &Typed {
            centre: "11".to_owned(),
            ..Typed::default()
        },
    )
    .unwrap_err();
    assert!(why.contains("kept as it is"), "{why}");

    // A new file needs every field.
    let partial = edited(
        None,
        &Typed {
            centre: "10".to_owned(),
            ..Typed::default()
        },
    )
    .unwrap_err();
    assert!(
        partial.contains("Opening width, Plug width, Opening occurrence, Opening frame, Opening port"),
        "{partial}"
    );
    let whole = edited(
        None,
        &Typed {
            centre: "10".to_owned(),
            width: "6".to_owned(),
            plug: "5".to_owned(),
            occurrence: "head-test".to_owned(),
            frame: "board-top".to_owned(),
            port: "sense".to_owned(),
        },
    )
    .expect("a whole new opening");
    assert_eq!(whole, current, "the Record's file, byte for byte");

    // The session takes the opening only whole.
    assert!(
        session
            .preview(&Edit::Source {
                path: opening::PATH.to_owned(),
                bytes: tampered.into_bytes(),
            })
            .is_err()
    );
}

/// The gap's words: a sign and three decimals, a true minus sign for an interference.
#[test]
fn a_gap_is_signed_to_a_thousandth() {
    assert_eq!(signed(0.5), "+0.500 mm");
    assert_eq!(signed(-0.5), "\u{2212}0.500 mm");
    assert_eq!(signed(0.0004), "0.000 mm");
    assert_eq!(signed(-0.0004), "0.000 mm");
    assert_eq!(signed(12.3456), "+12.346 mm");
}

/// `Opening occurrence` takes J1's reference or the selected J1 and stores the bindings key it
/// resolves to, `head-test`, never the label; a reference nothing binds and a selection that names
/// no part are refused by name, and nothing typed or selected resolves nothing.
#[test]
fn the_opening_occurrence_is_resolved_once_from_a_reference_or_the_selection_to_its_key() {
    let session = open(EXAMPLE.to_vec());
    assert_eq!(
        occurrence_key(&session, "head-test", None),
        Ok(Some("head-test".to_owned())),
        "a key a binding holds is that key"
    );
    assert_eq!(
        occurrence_key(&session, " J1 ", None),
        Ok(Some("head-test".to_owned())),
        "J1's footprint is bound to head-test"
    );
    let pad = ObjectKey::BoardPad {
        board: PCB.to_owned(),
        footprint: J1.to_owned(),
        pad: "2".to_owned(),
    };
    assert_eq!(
        occurrence_key(&session, "", Some(&pad)),
        Ok(Some("head-test".to_owned())),
        "a selected pad of J1 answers for J1"
    );
    assert_eq!(occurrence_key(&session, "", None), Ok(None));

    let why = occurrence_key(&session, "R9", None).expect_err("no part is R9");
    assert!(why.contains("reference R9 answers to no occurrence"), "{why}");
    let contact = ObjectKey::Contact {
        hole: "A1".to_owned(),
    };
    let why = occurrence_key(&session, "", Some(&contact)).expect_err("a contact is no part");
    assert!(why.contains("the selection is no placement"), "{why}");

    // A new opening made from the reference stores the key.
    let key = occurrence_key(&session, "J1", None)
        .expect("resolved")
        .expect("an occurrence");
    let bytes = edited(
        None,
        &Typed {
            centre: "10".to_owned(),
            width: "6".to_owned(),
            plug: "5".to_owned(),
            occurrence: key,
            frame: "board-top".to_owned(),
            port: "sense".to_owned(),
        },
    )
    .expect("a whole new opening");
    let made = opening::read(&bytes).expect("it reads");
    assert_eq!(made.occurrence, "head-test");
    let plug = plug_of(&session, &made).expect("the plug resolves through the stored key");
    assert_eq!((plug.reference.as_str(), plug.uuid.as_str()), ("J1", J1));
}

#[test]
fn connector_clearance_corrections() {
    use correction::{Owner, preview, select_plug};

    let mut session = open(EXAMPLE.to_vec());
    let selected = select_plug(&session).unwrap();
    assert_eq!(
        selected.key,
        ObjectKey::BoardPad {
            board: PCB.into(),
            footprint: J1.into(),
            pad: "2".into(),
        }
    );
    let original = session.bytes_of(opening::PATH).unwrap().to_vec();
    let file = BoardFile::parse("divider.kicad_pcb", session.bytes_of(PCB).unwrap()).unwrap();
    let shift = super::super::super::board::move_part(
        &file,
        "divider.kicad_pcb",
        "J1",
        [11_000_000, 5_000_000],
    )
    .unwrap();
    apply(
        &mut session,
        Edit::Batch(shift.into_iter().map(Edit::Sheet).collect()),
    );
    let shifted = session.bytes_of(PCB).unwrap().to_vec();
    assert!(preview(&session, Owner::Board, ["90", "0", "0"]).is_err());
    for x in ["", "10", "10.5", "90"] {
        assert!(preview(&session, Owner::Housing, [x, "0", "0"]).is_err());
    }
    for (limit, offset) in [("-1", "0"), ("0.5", "0"), ("0.1", "-0.4"), ("0", "0.7")] {
        assert!(preview(&session, Owner::Housing, ["11", limit, offset]).is_err());
    }
    let opening_fields = ["11", "0.1", "-0.2"];
    let layout_fields = ["10", "0", "0"];
    let stale = preview(&session, Owner::Housing, opening_fields).unwrap();
    let changed = preview(&session, Owner::Board, layout_fields).unwrap();
    assert!(changed.publish(&session, ["10", "0.5", "0"]).is_err());
    let board = preview(&session, Owner::Board, layout_fields).unwrap();
    assert!(board.text.contains("left +0.500 mm · right +0.500 mm"));
    assert_eq!(read_now(&session), (-0.5, 11.0), "previews publish nothing");
    let edit = board.publish(&session, layout_fields).unwrap();
    assert_eq!(apply(&mut session, edit), [PCB]);
    assert_eq!(read_now(&session), (0.5, 10.0));
    assert_eq!(session.bytes_of(opening::PATH), Some(original.as_slice()));
    assert_eq!(terminals_text(&session), format!("{PCB}: {GROUPS}"));
    assert!(
        stale.publish(&session, opening_fields).is_err(),
        "a stale proposal cannot land"
    );

    session.undo().unwrap();
    let housing = preview(&session, Owner::Housing, opening_fields).unwrap();
    assert!(
        housing
            .text
            .contains("minimum gap +0.200 mm to +0.400 mm · clear")
    );
    let edit = housing.publish(&session, opening_fields).unwrap();
    assert_eq!(apply(&mut session, edit), [opening::PATH]);
    assert_eq!(read_now(&session), (0.5, 11.0));
    assert_eq!(session.bytes_of(PCB), Some(shifted.as_slice()));
    assert_eq!(terminals_text(&session), format!("{PCB}: {GROUPS}"));
}
