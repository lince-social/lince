//! 01-project and 11-boards: **Add board from sheet** on a project that has only its sheet and
//! its bench map, then routing the divider as the Record routes it.
//!
//! The expected board is the one the plan publishes (`examples/Divider.ailuros`, written by the
//! script in `Divider.lingua`), read by the KiCad codec; the expected groups are the sheet's own.
//! Neither comes from the code under test.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use lince_ailuros_package::Limits;
use lince_ailuros_package::read::Archive;
use lince_ailuros_package::write::Expectation;
use lince_ailuros_project::Error;
use lince_ailuros_project::session::{BoardPlan, Edit, PlannedPlacement, Session};
use lince_ecad::kicad::Side;
use lince_ecad::kicad::board::BoardFile;
use lince_ecad::kicad::edit::{Change, Edit as KicadEdit, Target};
use lince_ecad::rules::Object;
use tempfile::tempdir;

const CARD: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/ailuros/examples/Divider.ailuros"
);
const BOARD: &str = "electronics/divider.kicad_pcb";

fn card_board() -> Vec<u8> {
    use lince_ailuros_package::read::Source as _;
    use std::io::Read as _;
    let mut archive = Archive::open_path(Path::new(CARD)).expect("the card opens");
    let mut bytes = Vec::new();
    archive
        .open(BOARD)
        .expect("the card carries its board")
        .read_to_end(&mut bytes)
        .expect("it reads");
    bytes
}

/// The card with its board removed: a project with a sheet and a bench map, entering Custom.
fn sheet_only() -> Session {
    let mut archive = Archive::open_path(Path::new(CARD)).expect("the card opens");
    let (mut session, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
    session.unstage_source(BOARD).expect("the board was staged");
    session
}

/// The placements 11-boards.lingua states: J1 on the front at (10, 5) mm, both resistors on the
/// back at (21, 5) and (30, 7.54) mm, on a 40 × 25 mm two-layer card.
fn record_plan() -> BoardPlan {
    let mut plan = BoardPlan::two_sided([40_000_000, 25_000_000]);
    for (reference, at, side) in [
        ("J1", [10_000_000, 5_000_000], Side::Front),
        ("R1", [21_000_000, 5_000_000], Side::Back),
        ("R2", [30_000_000, 7_540_000], Side::Back),
    ] {
        plan.placements.insert(
            reference.to_owned(),
            PlannedPlacement {
                at,
                rotation_mdeg: 0,
                side,
            },
        );
    }
    plan
}

fn segment(start: [i64; 2], end: [i64; 2], layer: &str, net: &str, uuid: &str) -> Edit {
    Edit::Sheet(KicadEdit {
        file: "divider.kicad_pcb".to_owned(),
        target: Target::Root,
        change: Change::AddSegment {
            start,
            end,
            width: 250_000,
            layer: layer.to_owned(),
            net: Some(net.to_owned()),
            uuid: uuid.to_owned(),
        },
    })
}

const VIA: &str = "81140804-fca9-47b0-9d1b-18d864c4baf9";

fn via() -> Edit {
    Edit::Sheet(KicadEdit {
        file: "divider.kicad_pcb".to_owned(),
        target: Target::Root,
        change: Change::AddVia {
            at: [16_000_000, 7_540_000],
            size: 800_000,
            drill: 400_000,
            layers: ("F.Cu".to_owned(), "B.Cu".to_owned()),
            net: Some("SENSE".to_owned()),
            uuid: VIA.to_owned(),
        },
    })
}

/// The Record's routing: VIN and RET on the back, SENSE from J1.2 on the front to the via and
/// on along the back to R1.2 and R2.1.
fn record_routing() -> Edit {
    Edit::Batch(vec![
        segment(
            [10_000_000, 5_000_000],
            [21_000_000, 5_000_000],
            "B.Cu",
            "VIN",
            "9a510d2b-744a-40a6-aaeb-000000000150",
        ),
        segment(
            [10_000_000, 10_080_000],
            [30_000_000, 10_080_000],
            "B.Cu",
            "RET",
            "9a510d2b-744a-40a6-aaeb-000000000151",
        ),
        segment(
            [10_000_000, 7_540_000],
            [16_000_000, 7_540_000],
            "F.Cu",
            "SENSE",
            "44d2b429-3273-4095-97bc-96f064971140",
        ),
        via(),
        segment(
            [16_000_000, 7_540_000],
            [21_000_000, 7_540_000],
            "B.Cu",
            "SENSE",
            "f6d207da-20a5-4e1d-a8bf-c285913c14c3",
        ),
        segment(
            [21_000_000, 7_540_000],
            [30_000_000, 7_540_000],
            "B.Cu",
            "SENSE",
            "9a510d2b-744a-40a6-aaeb-000000000154",
        ),
    ])
}

/// The terminal groups the copper actually forms, read from the board bytes by the ECAD layout
/// reader and island builder, each with the number of nets it carries.
fn copper_groups(bytes: &[u8]) -> Vec<(BTreeSet<String>, usize)> {
    let board = BoardFile::parse("divider.kicad_pcb", bytes).expect("the board parses");
    let layout = lince_ecad::kicad::layout::design(&board).expect("the board reads as a design");
    let design = &layout.design;
    let mut groups: Vec<(BTreeSet<String>, usize)> =
        lince_ecad::routing::islands(design, &layout.layers)
            .into_iter()
            .filter_map(|island| {
                let pins: BTreeSet<String> = island
                    .objects
                    .iter()
                    .filter_map(|object| match object {
                        Object::Pin(pin) => {
                            let instance = &design.instances[&pin.instance];
                            let pad = &design.parts[&instance.part].terminals[&pin.terminal].pad;
                            Some(format!("{}.{pad}", instance.label))
                        }
                        Object::Copper(_) => None,
                    })
                    .collect();
                (!pins.is_empty()).then_some((pins, island.nets.len()))
            })
            .collect();
    groups.sort();
    groups
}

fn group(pins: &[&str]) -> BTreeSet<String> {
    pins.iter().map(|pin| (*pin).to_owned()).collect()
}

/// Each placement by reference: side, anchor, and every pad's board centre and net.
type Placed = BTreeMap<String, (bool, [i64; 2], BTreeMap<String, ([i64; 2], String)>)>;

fn placed(bytes: &[u8]) -> Placed {
    let board = BoardFile::parse("divider.kicad_pcb", bytes).expect("the board parses");
    board
        .placements()
        .iter()
        .map(|placement| {
            let pads = placement
                .footprint
                .pads
                .iter()
                .map(|pad| {
                    (
                        pad.number.clone(),
                        (
                            placement.pad_at(pad),
                            placement.nets.get(&pad.number).cloned().unwrap_or_default(),
                        ),
                    )
                })
                .collect();
            (
                placement.reference().expect("a reference").to_owned(),
                (placement.mirror, placement.at, pads),
            )
        })
        .collect()
}

#[test]
fn board_from_sheet() {
    let mut session = sheet_only();
    let contacts = session
        .bytes_of("bench/contacts.csv")
        .expect("the bench map")
        .to_vec();
    let binding = session
        .bytes_of("assembly/bindings.json")
        .expect("J1.2's binding")
        .to_vec();
    let sheet = session
        .bytes_of("electronics/divider.kicad_sch")
        .expect("the sheet")
        .to_vec();

    // Add the board: one new source, the bench map retained as the earlier implementation.
    let preview = session
        .add_board_from_sheet_with(&record_plan())
        .expect("the board is proposed");
    assert_eq!(preview.sources, vec![BOARD.to_owned()]);
    assert!(
        preview
            .findings
            .iter()
            .any(|finding| finding.id == "board.bench-map.passed"),
        "{:?}",
        preview.findings
    );
    session.apply(preview).expect("the board is adopted");
    let proposed = session
        .bytes_of(BOARD)
        .expect("the board is staged")
        .to_vec();

    // Before routing, every pin is its own island: nets are attributes, not copper.
    assert_eq!(
        copper_groups(&proposed).len(),
        7,
        "seven unrouted terminals"
    );

    // The placements, pads and nets equal the board the plan publishes.
    let published = placed(&card_board());
    assert_eq!(
        placed(&proposed),
        published,
        "the proposal is the Record's card"
    );

    // Route as the Record does; the copper then forms exactly the sheet's three groups.
    let preview = session
        .preview(&record_routing())
        .expect("the routing previews");
    assert_eq!(preview.sources, vec![BOARD.to_owned()]);
    session.apply(preview).expect("the routing applies");
    let routed = session.bytes_of(BOARD).expect("the board").to_vec();
    let expected = vec![
        (group(&["J1.1", "R1.1"]), 1),
        (group(&["J1.2", "R1.2", "R2.1"]), 1),
        (group(&["J1.3", "R2.2"]), 1),
    ];
    let mut sorted = expected.clone();
    sorted.sort();
    assert_eq!(
        copper_groups(&routed),
        sorted,
        "three groups from copper alone"
    );
    assert_eq!(
        copper_groups(&routed),
        copper_groups(&card_board()),
        "and the published card forms the same ones"
    );

    // Delete the SENSE via: J1.2 is isolated from R1.2 and R2.1.
    let preview = session
        .preview(&Edit::Sheet(KicadEdit {
            file: "divider.kicad_pcb".to_owned(),
            target: Target::Via {
                uuid: VIA.to_owned(),
            },
            change: Change::RemoveVia,
        }))
        .expect("removing the via previews");
    session.apply(preview).expect("the via is removed");
    let open = copper_groups(session.bytes_of(BOARD).expect("the board"));
    assert!(open.contains(&(group(&["J1.2"]), 1)), "{open:?}");
    assert!(open.contains(&(group(&["R1.2", "R2.1"]), 1)), "{open:?}");

    // Restore it, then bridge SENSE to RET at R1.2 (Divider.lingua): one island, two nets.
    session.undo().expect("the via is restored");
    assert_eq!(session.bytes_of(BOARD), Some(routed.as_slice()));
    let preview = session
        .preview(&segment(
            [21_000_000, 7_540_000],
            [21_000_000, 10_080_000],
            "B.Cu",
            "SENSE",
            "9a510d2b-744a-40a6-aaeb-0000000001ff",
        ))
        .expect("the bridge previews");
    session.apply(preview).expect("the bridge applies");
    let shorted = copper_groups(session.bytes_of(BOARD).expect("the board"));
    assert!(
        shorted.contains(&(group(&["J1.2", "J1.3", "R1.2", "R2.1", "R2.2"]), 2)),
        "SENSE and RET share copper: {shorted:?}"
    );
    session.undo().expect("the bridge is removed");

    // Reopen after the repair: the board, the original bench map, the sheet and J1.2's binding.
    let scratch = tempdir().expect("a scratch directory");
    let destination = scratch.path().join("Divider.ailuros");
    session
        .save_revision(&destination, Expectation::absent())
        .expect("the save runs")
        .receipt()
        .expect("a receipt");
    let mut archive = Archive::open_path(&destination).expect("the saved revision opens");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    assert_eq!(reopened.bytes_of(BOARD), Some(routed.as_slice()));
    assert_eq!(
        reopened.bytes_of("bench/contacts.csv"),
        Some(contacts.as_slice())
    );
    assert_eq!(
        reopened.bytes_of("assembly/bindings.json"),
        Some(binding.as_slice())
    );
    assert_eq!(
        reopened.bytes_of("electronics/divider.kicad_sch"),
        Some(sheet.as_slice())
    );
    let bottom: BTreeSet<String> = placed(&routed)
        .into_iter()
        .filter(|(_, (mirror, _, _))| *mirror)
        .map(|(reference, _)| reference)
        .collect();
    assert_eq!(bottom, group(&["R1", "R2"]), "both resistors on the back");
}

#[test]
fn a_board_is_not_proposed_from_what_the_sheet_does_not_say() {
    let session = sheet_only();
    // A symbol the plan does not place is refused by name, and so is a placement for a part the
    // sheet does not carry.
    let mut plan = record_plan();
    plan.placements.remove("R2");
    match session.add_board_from_sheet_with(&plan) {
        Err(Error::Unsupported { reason, .. }) => assert!(reason.contains("R2"), "{reason}"),
        other => panic!("expected a refusal naming R2, got {other:?}"),
    }
    let mut plan = record_plan();
    plan.placements.insert(
        "R9".to_owned(),
        PlannedPlacement {
            at: [1_000_000, 1_000_000],
            rotation_mdeg: 0,
            side: Side::Front,
        },
    );
    match session.add_board_from_sheet_with(&plan) {
        Err(Error::Unsupported { reason, .. }) => assert!(reason.contains("R9"), "{reason}"),
        other => panic!("expected a refusal naming R9, got {other:?}"),
    }
    // A board that already exists is not proposed twice.
    let mut archive = Archive::open_path(Path::new(CARD)).expect("the card opens");
    let (with_board, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
    assert!(matches!(
        with_board.add_board_from_sheet(),
        Err(Error::Unsupported { reason, .. }) if reason.contains("already carries a board")
    ));
    // The default proposal places every symbol on the front, one row, and stays editable.
    let preview = session
        .add_board_from_sheet()
        .expect("a starting layout is proposed");
    assert_eq!(preview.sources, vec![BOARD.to_owned()]);
}

/// PCB presence is optional, and a sheet with nothing placed yet still gets its board: the
/// two-layer stack and the outline, read back by the KiCad codec.
#[test]
fn a_sheet_with_no_parts_gets_a_blank_board() {
    use lince_ailuros_project::session::Seed;
    let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a blank project");
    assert!(
        session
            .sources()
            .keys()
            .all(|path| !path.ends_with(".kicad_pcb")),
        "a project starts without a board"
    );
    let preview = session.add_board_from_sheet().expect("a board is proposed");
    assert_eq!(
        preview.sources,
        vec!["electronics/Head.kicad_pcb".to_owned()]
    );
    session.apply(preview).expect("it is adopted");
    let board = BoardFile::parse(
        "Head.kicad_pcb",
        session
            .bytes_of("electronics/Head.kicad_pcb")
            .expect("the board is staged"),
    )
    .expect("the board parses");
    assert!(board.placements().is_empty());
    assert_eq!(
        board.copper_layers(),
        vec!["F.Cu".to_owned(), "B.Cu".to_owned()]
    );
    assert_eq!(board.edge_cuts().len(), 1, "one outline");
}

/// 01-project.lingua line 37: start with the sheet and the protoboard (Commodity), add the board
/// (Custom) keeping the contact map, move one resistor lead on the protoboard, and check each
/// physical implementation against the same sheet on its own: the move changes the protoboard's
/// answer, names the lead, and leaves the board's answer as it was.
#[test]
fn each_physical_implementation_is_checked_against_the_sheet_on_its_own() {
    use lince_ailuros_project::bench::{Command, Contacts, LayoutDoc};
    use lince_ailuros_project::objects::Discipline;

    let mut session = sheet_only();
    session.install_writer(Discipline::Bench, lince_ailuros_project::bench::writer);
    let commodity = session.implementations().expect("the sheet compares");
    assert_eq!(
        commodity.iter().map(|i| i.kind).collect::<Vec<_>>(),
        vec!["protoboard"],
        "no board yet: PCB presence is optional"
    );
    let contacts = session
        .bytes_of("bench/contacts.csv")
        .expect("the bench map")
        .to_vec();

    // Custom: the board joins the same project; the contact map is retained.
    let preview = session
        .add_board_from_sheet_with(&record_plan())
        .expect("the board is proposed");
    session.apply(preview).expect("the board is adopted");
    let preview = session.preview(&record_routing()).expect("routes");
    session.apply(preview).expect("routed");
    assert_eq!(
        session.bytes_of("bench/contacts.csv"),
        Some(contacts.as_slice())
    );
    let custom = session.implementations().expect("both compare");
    assert_eq!(
        custom.iter().map(|i| i.kind).collect::<Vec<_>>(),
        vec!["protoboard", "board"]
    );
    assert_eq!(custom[0].differences, commodity[0].differences, "the board moved nothing");
    assert_eq!(custom[0].sheet_digest, custom[1].sheet_digest, "one sheet, one revision");
    let board_before = custom[1].differences.clone();

    // Move R2's second lead to a strip nothing else occupies.
    let layout = LayoutDoc::read(session.bytes_of("bench/layout.json").expect("the layout"))
        .expect("the layout reads");
    let table = Contacts::read(&contacts).expect("the map reads");
    let occupied = table.occupied();
    let empty = layout
        .conductive_groups()
        .into_values()
        .find(|holes| holes.iter().all(|hole| !occupied.contains_key(hole)))
        .and_then(|holes| holes.into_iter().next().map(str::to_owned))
        .expect("an empty strip");
    let preview = session
        .preview(&Edit::Batch(vec![
            Edit::Bench(Command::Vacate {
                part: "R2".to_owned(),
                pin: "2".to_owned(),
            }),
            Edit::Bench(Command::Occupy {
                part: "R2".to_owned(),
                pin: "2".to_owned(),
                socket: empty.clone(),
            }),
        ]))
        .expect("the move previews");
    session.apply(preview).expect("the lead moves");
    let moved = Contacts::read(session.bytes_of("bench/contacts.csv").expect("the map"))
        .expect("it reads");
    assert_eq!(moved.socket_of("R2", "2"), Some(empty.as_str()), "its observed contact moved");

    let after = session.implementations().expect("both compare");
    assert_ne!(after[0].differences, custom[0].differences);
    assert!(
        after[0].differences.iter().any(|d| d.contains("R2.2")),
        "the moved lead is named: {:?}",
        after[0].differences
    );
    assert_eq!(after[1].differences, board_before, "the board's answer is its own");
}
