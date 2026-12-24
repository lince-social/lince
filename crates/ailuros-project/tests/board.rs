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
    "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
);
const BOARD: &str = "electronics/divider.kicad_pcb";
/// J1.2's binding record, which names the card board's footprint and pad.
const BINDING: &str = "assembly/bindings.json";

/// What the board proposal restages on the card without its board: the board, and J1.2's
/// binding, rebound to it in the same edit.
fn board_and_binding() -> Vec<String> {
    vec![BINDING.to_owned(), BOARD.to_owned()]
}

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

    // Add the board: one new source and J1.2's binding rebound to it, the bench map retained as
    // the earlier implementation.
    let preview = session
        .add_board_from_sheet_with(&record_plan())
        .expect("the board is proposed");
    assert_eq!(preview.sources, board_and_binding());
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

    // The binding follows the new board: the card's footprint and pad UUIDs are gone, and J1.2's
    // sheet binding now reaches J1's new footprint and its pad 2, found through the symbol.
    let rebound = session
        .bytes_of(BINDING)
        .expect("J1.2's binding")
        .to_vec();
    let record = lince_ailuros_project::bindings::Binding::read(&rebound).expect("it reads");
    let before = lince_ailuros_project::bindings::Binding::read(&binding).expect("it reads");
    let new_board = BoardFile::parse("divider.kicad_pcb", &proposed).expect("the board parses");
    let j1 = new_board
        .placements()
        .iter()
        .find(|p| p.reference() == Some("J1"))
        .expect("J1 is placed");
    let pad2 = j1
        .footprint
        .pads
        .iter()
        .find(|pad| pad.number == "2")
        .and_then(|pad| pad.uuid.clone())
        .expect("pad 2 has a UUID");
    assert_eq!(record.board.as_deref(), Some("divider.kicad_pcb"));
    assert_eq!(record.footprint_uuid.as_deref(), Some(j1.uuid.as_str()));
    assert_eq!(record.pad_uuids, vec![pad2]);
    assert_ne!(record.footprint_uuid, before.footprint_uuid, "no stale UUID is kept");
    assert_eq!(
        (&record.sheet_path, &record.symbol_uuid, &record.pin),
        (&before.sheet_path, &before.symbol_uuid, &before.pin),
        "the sheet binding is unchanged"
    );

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
        Some(rebound.as_slice())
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
    assert_eq!(preview.sources, board_and_binding());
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
    // The card supplies the contact table. The experiment supplies the
    // conductive strips, plus one unused row for the disconnected lead.
    let mut strips = LayoutDoc::strips("divider-board", 8, "ABCDE", 2_540_000).unwrap();
    // The card connects rows 2 to 6 and 3 to 7 with these two wires.
    // Contact rows alone are endpoints and do not short strips.
    for (id, part) in [(1, "W1"), (2, "W2")] {
        strips.define_jumper(id, lince_ailuros_project::bench::JumperDoc {
            part: part.to_owned(),
            bends: Vec::new(),
            rgb: [200, 0, 0],
        }).expect("the card's jumper");
    }
    session.stage_source("bench/layout.json", strips.write().unwrap(), lince_ailuros_package::Role::Source)
        .expect("the conductive strips stage");
    let commodity = session.implementations().expect("the sheet compares");
    assert!(commodity[0].differences.is_empty(), "{:?}", commodity[0].differences);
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

/// 11-boards: "Select the stack, outline and footprints." The fields typed in the board view make
/// the plan: every part starts in one row, a chosen footprint replaces the one the symbol names
/// only when every pin still lands on a pad of it, and a part that does not fit is refused.
#[test]
fn a_typed_plan_chooses_the_stack_the_outline_and_each_footprint() {
    let mut session = sheet_only();
    // A second footprint for a resistor, through-hole and 5.08 mm long, in the project's library.
    let alternative = "(footprint \"R_Alt\" (version 20260206) (generator \"lince\")\n  \
        (layer \"F.Cu\")\n  \
        (property \"Reference\" \"REF**\" (at 0 -2 0) (layer \"F.SilkS\")\n    \
        (effects (font (size 1 1) (thickness 0.15))))\n  \
        (property \"Value\" \"R_Alt\" (at 0 7 0) (layer \"F.Fab\")\n    \
        (effects (font (size 1 1) (thickness 0.15))))\n  \
        (attr through_hole)\n  \
        (fp_rect (start -1.2 -1.2) (end 1.2 6.28) (stroke (width 0.05) (type default)) \
        (fill no) (layer \"F.CrtYd\"))\n  \
        (pad \"1\" thru_hole circle (at 0 0) (size 1.6 1.6) (drill 0.8) (layers \"*.Cu\" \"*.Mask\"))\n  \
        (pad \"2\" thru_hole circle (at 0 5.08) (size 1.6 1.6) (drill 0.8) (layers \"*.Cu\" \"*.Mask\")))\n";
    let staged = session
        .preview(&Edit::Source {
            path: "electronics/Ailuros.pretty/R_Alt.kicad_mod".to_owned(),
            bytes: alternative.as_bytes().to_vec(),
        })
        .expect("the footprint previews");
    session.apply(staged).expect("the footprint is staged");

    // Refusals, each naming the part: a footprint J1's three pins do not all land on, a part the
    // sheet does not carry, an outline too narrow for the first part of the row, a third stack.
    for (fields, named) in [
        (["2", "60", "25", "J1=Ailuros:R_Test"], "J1"),
        (["2", "60", "25", "R9=Ailuros:R_Test"], "R9"),
        (["2", "8", "25", ""], "J1"),
    ] {
        let plan = BoardPlan::typed(fields[0], fields[1], fields[2], fields[3]).expect("it parses");
        match session.add_board_from_sheet_with(&plan) {
            Err(Error::Unsupported { reason, .. }) => {
                assert!(reason.contains(named), "{fields:?}: {reason}")
            }
            other => panic!("{fields:?}: expected a refusal naming {named}, got {other:?}"),
        }
    }
    assert!(BoardPlan::typed("3", "60", "25", "").is_err(), "a board has 2 or 4 layers");

    let plan = BoardPlan::typed("4 layers", "60", "25", "R1=Ailuros:R_Alt").expect("it parses");
    let preview = session
        .add_board_from_sheet_with(&plan)
        .expect("the typed plan is proposed");
    session.apply(preview).expect("it is adopted");
    let bytes = session.bytes_of(BOARD).expect("the board").to_vec();
    let board = BoardFile::parse("divider.kicad_pcb", &bytes).expect("the board parses");
    assert_eq!(
        board.copper_layers().into_iter().collect::<BTreeSet<_>>(),
        group(&["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"]),
        "the four-layer stack"
    );
    let footprints: BTreeMap<String, String> = board
        .placements()
        .iter()
        .map(|p| (p.reference().expect("a reference").to_owned(), p.lib_id.clone()))
        .collect();
    assert_eq!(
        footprints,
        BTreeMap::from([
            ("J1".to_owned(), "Ailuros:J1_Test".to_owned()),
            ("R1".to_owned(), "Ailuros:R_Alt".to_owned()),
            ("R2".to_owned(), "Ailuros:R_Test".to_owned()),
        ])
    );
    let ours = placed(&bytes);
    // J1's lands reach 0.9 mm around pads at y 0 to 5.08 mm: the row starts 5 mm in, so its anchor
    // is 5.9 mm from the left, and the lands are centred on the 25 mm outline's middle.
    assert_eq!(ours["J1"].1, [5_900_000, 9_960_000]);
    assert!(ours.values().all(|(mirror, ..)| !mirror), "the row is on the front");
    assert!(
        ours["J1"].1[0] < ours["R1"].1[0] && ours["R1"].1[0] < ours["R2"].1[0],
        "in reference order"
    );
    // The chosen footprint is copied whole: its courtyard travels with it.
    let text = String::from_utf8(bytes.clone()).expect("the board is text");
    assert_eq!(
        text.matches("(layer \"F.CrtYd\")").count(),
        1,
        "R_Alt's courtyard is on the board"
    );
    // The chosen footprint carries the nets the published board gives R1's pins.
    let nets = |p: &Placed, r: &str| -> BTreeMap<String, String> {
        p[r].2.iter().map(|(pad, (_, net))| (pad.clone(), net.clone())).collect()
    };
    assert_eq!(nets(&ours, "R1"), nets(&placed(&card_board()), "R1"));
}

/// A module placed twice: R1 in `pod-left`, R2 in `pod-right`, its pin 1 on the shared global
/// `V5` and its pin 2 on the pod's own hierarchical `FB`.
const POD_SHEET: &str = r#"(kicad_sch (version 20260306) (generator "lince")
  (uuid "11111111-0000-4000-8000-000000000001") (paper "A4")
  (lib_symbols
    (symbol "Ailuros:R_Test" (pin_names (hide yes)) (in_bom yes) (on_board yes)
      (property "Reference" "R" (at 5.08 1.27 0))
      (symbol "R_Test_1_1"
        (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
        (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2")))))
  (symbol (lib_id "Ailuros:R_Test") (at 100 50 0) (unit 1)
    (uuid "11111111-0000-4000-8000-00000000000a")
    (property "Reference" "R1" (at 105 49 0))
    (property "Value" "1k" (at 105 52 0))
    (property "Footprint" "Ailuros:R_Test" (at 100 50 0) (hide yes))
    (pin "1" (uuid "11111111-0000-4000-8000-00000000000b"))
    (pin "2" (uuid "11111111-0000-4000-8000-00000000000c"))
    (instances (project "divider"
      (path "/22222222-0000-4000-8000-000000000001/22222222-0000-4000-8000-0000000000a1"
        (reference "R1") (unit 1))
      (path "/22222222-0000-4000-8000-000000000001/22222222-0000-4000-8000-0000000000a2"
        (reference "R2") (unit 1)))))
  (wire (pts (xy 100 46.19) (xy 110 46.19)) (uuid "11111111-0000-4000-8000-000000000010"))
  (global_label "V5" (shape passive) (at 110 46.19 0) (uuid "11111111-0000-4000-8000-000000000011"))
  (wire (pts (xy 100 53.81) (xy 110 53.81)) (uuid "11111111-0000-4000-8000-000000000020"))
  (hierarchical_label "FB" (shape passive) (at 110 53.81 0) (uuid "11111111-0000-4000-8000-000000000021"))
  (sheet_instances (path "/" (page "1"))))
"#;

/// The root: the pod placed twice, and R3 and R4 joined by a bare wire, a net no label names.
const TOP_SHEET: &str = r#"(kicad_sch (version 20260306) (generator "lince")
  (uuid "22222222-0000-4000-8000-000000000001") (paper "A4")
  (lib_symbols
    (symbol "Ailuros:R_Test" (pin_names (hide yes)) (in_bom yes) (on_board yes)
      (property "Reference" "R" (at 5.08 1.27 0))
      (symbol "R_Test_1_1"
        (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
        (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2")))))
  (symbol (lib_id "Ailuros:R_Test") (at 150 50 0) (unit 1)
    (uuid "22222222-0000-4000-8000-0000000000c3")
    (property "Reference" "R3" (at 155 49 0))
    (property "Value" "10k" (at 155 52 0))
    (property "Footprint" "Ailuros:R_Test" (at 150 50 0) (hide yes))
    (instances (project "divider"
      (path "/22222222-0000-4000-8000-000000000001" (reference "R3") (unit 1)))))
  (symbol (lib_id "Ailuros:R_Test") (at 150 70 0) (unit 1)
    (uuid "22222222-0000-4000-8000-0000000000c4")
    (property "Reference" "R4" (at 155 69 0))
    (property "Value" "10k" (at 155 72 0))
    (property "Footprint" "Ailuros:R_Test" (at 150 70 0) (hide yes))
    (instances (project "divider"
      (path "/22222222-0000-4000-8000-000000000001" (reference "R4") (unit 1)))))
  (wire (pts (xy 150 53.81) (xy 150 66.19)) (uuid "22222222-0000-4000-8000-0000000000d1"))
  (sheet (at 20 20) (size 20 20) (uuid "22222222-0000-4000-8000-0000000000a1")
    (property "Sheetname" "pod-left") (property "Sheetfile" "pod.kicad_sch")
    (pin "FB" passive (at 40 25 0) (uuid "22222222-0000-4000-8000-0000000000b1")))
  (sheet (at 20 60) (size 20 20) (uuid "22222222-0000-4000-8000-0000000000a2")
    (property "Sheetname" "pod-right") (property "Sheetfile" "pod.kicad_sch")
    (pin "FB" passive (at 40 65 0) (uuid "22222222-0000-4000-8000-0000000000b2")))
  (sheet_instances
    (path "/" (page "1"))
    (path "/22222222-0000-4000-8000-0000000000a1" (page "2"))
    (path "/22222222-0000-4000-8000-0000000000a2" (page "3"))))
"#;

/// 11-boards, a hierarchical sheet: the module placed twice becomes two placements, each with the
/// instance path KiCad cross-probes through, and every pad carries the net the sheet gives its
/// pin, named as the board view names it: a global label by its text, a sub-sheet's
/// hierarchical label qualified by its sheet instance path, and an unlabelled group `Net-<n>`,
/// its place among the connected groups ordered by their smallest terminal.
#[test]
fn a_hierarchical_sheet_becomes_a_board_with_the_board_views_nets() {
    let mut session = sheet_only();
    let staged = session
        .preview(&Edit::Batch(vec![
            Edit::Source {
                path: "electronics/divider.kicad_sch".to_owned(),
                bytes: TOP_SHEET.as_bytes().to_vec(),
            },
            Edit::Source {
                path: "electronics/pod.kicad_sch".to_owned(),
                bytes: POD_SHEET.as_bytes().to_vec(),
            },
        ]))
        .expect("the hierarchy previews");
    session.apply(staged).expect("the hierarchy is staged");

    let plan = BoardPlan::typed("2", "100", "40", "").expect("the plan parses");
    let preview = session
        .add_board_from_sheet_with(&plan)
        .expect("the hierarchy is proposed");
    // J1's symbol is not on the new hierarchy, so J1.2's binding cannot follow the board: it is
    // reported by name and its layout fields are cleared rather than left naming the card's pad.
    assert_eq!(preview.sources, board_and_binding());
    let lost = preview
        .findings
        .iter()
        .find(|finding| finding.id == "board.binding.lost")
        .expect("the lost binding is reported");
    assert!(lost.text.contains("head-test.sense"), "{}", lost.text);
    session.apply(preview).expect("it is adopted");
    let bytes = session.bytes_of(BOARD).expect("the board").to_vec();

    // Per placement: its footprint, its instance path and its pads' nets.
    type Summary = BTreeMap<String, (String, Option<String>, BTreeMap<String, String>)>;
    let ours: Summary = BoardFile::parse("divider.kicad_pcb", &bytes)
        .expect("the board parses")
        .placements()
        .iter()
        .map(|p| {
            (
                p.reference().expect("a reference").to_owned(),
                (p.lib_id.clone(), p.path.clone(), p.nets.clone()),
            )
        })
        .collect();

    // Read off the two sheets by hand. The connected groups, by smallest terminal (sheet path,
    // symbol UUID, pin): pod-left's FB at the root's sheet port a1, pod-right's at a2, the bare
    // wire at R3.2 (c3), then V5, whose terminals all sit in the pods. R3.1 and R4.2 touch
    // nothing and carry no net. So the bare wire is the third group: `Net-3`.
    const ROOT: &str = "22222222-0000-4000-8000-000000000";
    const POD_R: &str = "11111111-0000-4000-8000-00000000000a";
    let left = format!("/{ROOT}0a1");
    let right = format!("/{ROOT}0a2");
    let nets = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(pad, net)| ((*pad).to_owned(), (*net).to_owned()))
            .collect()
    };
    let left_fb = format!("{left}/FB");
    let right_fb = format!("{right}/FB");
    let resistor = "Ailuros:R_Test".to_owned();
    let expected: Summary = BTreeMap::from([
        (
            "R1".to_owned(),
            (
                resistor.clone(),
                Some(format!("{left}/{POD_R}")),
                nets(&[("1", "V5"), ("2", left_fb.as_str())]),
            ),
        ),
        (
            "R2".to_owned(),
            (
                resistor.clone(),
                Some(format!("{right}/{POD_R}")),
                nets(&[("1", "V5"), ("2", right_fb.as_str())]),
            ),
        ),
        (
            "R3".to_owned(),
            (
                resistor.clone(),
                Some(format!("/{ROOT}0c3")),
                nets(&[("2", "Net-3")]),
            ),
        ),
        (
            "R4".to_owned(),
            (resistor, Some(format!("/{ROOT}0c4")), nets(&[("1", "Net-3")])),
        ),
    ]);
    assert_eq!(ours, expected);
}
