//! Workbench: a seat, a jumper's attachment, a moved end, a reshape and a solder bridge are
//! accepted through `lince_ecad::prototype::Prototype::accept` over the project's own sheet, and
//! written back to `bench/contacts.csv` and `bench/layout.json` as one guarded edit; a refusal
//! by the prototype or by the contact table writes nothing.
//!
//! The project is the published divider card: J1, R1 and R2 on its sheet, and its contact table
//! (J1 in A1 to A3, R1 in B1 and B6, R2 in D2 and D7, jumpers W1 C2–C6 and W2 C3–C7). The
//! layout is the Commodity strip board (A to E across, rows 1 to 7) plus two perfboard lands.

use std::collections::BTreeMap;
use std::path::Path;

use lince_ailuros_package::Limits;
use lince_ailuros_package::manifest::Role;
use lince_ailuros_package::read::Archive;
use lince_ailuros_package::write::Expectation;
use lince_ailuros_project::bench::{
    self, Command, Contacts, JumperDoc, LayoutDoc, Occurrence, SheetEdit, Surface, SymbolChoice,
    Tip,
};
use lince_ailuros_project::objects::Discipline;
use lince_ailuros_project::session::{Edit, Session};
use lince_ecad::kicad::circuit::{ProjectSheet, Projection};
use tempfile::tempdir;

const CARD: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
);
const PITCH: i64 = 2_540_000;

/// The strip board the card's contact table names, its two jumpers and a third not yet attached,
/// and two adjacent perfboard lands to the right of it.
fn layout() -> LayoutDoc {
    let mut layout =
        LayoutDoc::strips("divider-board", 7, "ABCDE", PITCH).expect("the strips are well formed");
    for (id, part) in [(1, "W1"), (2, "W2"), (3, "W3")] {
        layout
            .define_jumper(
                id,
                JumperDoc {
                    part: part.to_owned(),
                    bends: Vec::new(),
                    rgb: [200, 30, 30],
                },
            )
            .expect("each jumper is declared once");
    }
    for (name, column) in [("P1", 10), ("P2", 11)] {
        layout
            .define_hole(name, name, [column * PITCH, 0], Surface::Perfboard)
            .expect("a new land");
    }
    layout
}

/// The card, opened with the bench writer and the layout above.
fn card() -> Session {
    let mut archive = Archive::open_path(Path::new(CARD)).expect("the card opens");
    let (mut session, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
    session.install_writer(Discipline::Bench, bench::writer);
    // The Custom card's SMD resistors cannot be plugged into sockets.
    // Supply leaded parts of the same pitch for the Commodity experiment.
    let path = "electronics/Ailuros.pretty/R_Test.kicad_mod";
    let body = std::str::from_utf8(session.bytes_of(path).unwrap()).unwrap()
        .replace("(attr smd)", "(attr through_hole)")
        .replace("smd rect", "thru_hole circle")
        .replace(r#"(layers "F.Cu" "F.Paste" "F.Mask")"#, r#"(drill 0.6) (layers "*.Cu" "*.Mask")"#);
    session.stage_source(path, body.into_bytes(), Role::Source).expect("leaded resistor");
    session
        .stage_source(
            bench::LAYOUT_PATH,
            layout().write().expect("the layout writes"),
            Role::Source,
        )
        .expect("the layout stages");
    session
}

/// The session's sheet, projected as the prototype sees it.
fn projection(session: &Session) -> Projection {
    let files: BTreeMap<String, Vec<u8>> = session
        .sources()
        .iter()
        .filter_map(|(path, staged)| {
            path.strip_prefix("electronics/")
                .map(|name| (name.to_owned(), staged.bytes.clone()))
        })
        .collect();
    ProjectSheet::read(&files)
        .and_then(|sheet| sheet.project(&files, 1))
        .unwrap_or_else(|why| panic!("the card's sheet projects: {why}"))
}

/// The projected instance number of `reference`: positional, so never stored in a command.
fn instance(projection: &Projection, reference: &str) -> lince_ecad::Id {
    projection
        .instance_named(reference)
        .unwrap_or_else(|| panic!("{reference} is on the sheet"))
}

/// The seat of `reference` with pin 1 in `hole`, unturned.
fn seat(reference: &str, hole: &str) -> Command {
    Command::Seat {
        occurrence: Occurrence::Reference(reference.to_owned()),
        anchor_pin: "1".to_owned(),
        anchor_hole: hole.to_owned(),
        quarter_turns: 0,
    }
}

fn contacts(session: &Session) -> Contacts {
    Contacts::read(session.bytes_of(bench::CONTACTS_PATH).expect("the table")).expect("it reads")
}

fn layout_of(session: &Session) -> LayoutDoc {
    LayoutDoc::read(session.bytes_of(bench::LAYOUT_PATH).expect("the layout")).expect("it reads")
}

/// Preview and apply one command, answering the sources it restaged.
fn apply(session: &mut Session, command: Command) -> Vec<String> {
    let preview = session
        .preview(&Edit::Bench(command.clone()))
        .unwrap_or_else(|why| panic!("{command:?} previews: {why}"));
    let sources = preview.sources.clone();
    session.apply(preview).expect("the preview applies");
    sources
}

/// A refused command changes neither file, and says why.
fn refused(session: &Session, command: Command) -> String {
    let before = (
        session.bytes_of(bench::CONTACTS_PATH).map(<[u8]>::to_vec),
        session.bytes_of(bench::LAYOUT_PATH).map(<[u8]>::to_vec),
    );
    let generation = session.generation();
    let why = match session.preview(&Edit::Bench(command.clone())) {
        Err(why) => why.to_string(),
        Ok(preview) => panic!("{command:?} is refused, but previewed {:?}", preview.sources),
    };
    assert_eq!(session.generation(), generation);
    assert_eq!(
        (
            session.bytes_of(bench::CONTACTS_PATH).map(<[u8]>::to_vec),
            session.bytes_of(bench::LAYOUT_PATH).map(<[u8]>::to_vec),
        ),
        before,
        "{command:?} wrote nothing"
    );
    why
}

#[test]
fn seat_attach_reconnect_reshape_and_solder_go_through_the_prototype() {
    let mut session = card();

    // Seat: R2 leaves D2 and D7 and is seated rigidly with pin 1 in E4; both files are restaged
    // in one edit, and pin 2 lands one pitch from pin 1, where the footprint puts it.
    let sources = apply(&mut session, seat("R2", "E4"));
    let mut sources = sources;
    sources.sort();
    assert_eq!(
        sources,
        vec![bench::CONTACTS_PATH.to_owned(), bench::LAYOUT_PATH.to_owned()],
        "one edit restages both bench files"
    );
    let table = contacts(&session);
    assert_eq!(table.socket_of("R2", "1"), Some("E4"));
    let pin2 = table.socket_of("R2", "2").expect("pin 2 is seated").to_owned();
    // R_Test's pad 2 is 2.54 mm from pad 1: one pitch, so a neighbour of E4.
    assert!(
        ["E3", "E5", "D4"].contains(&pin2.as_str()),
        "one pitch from E4: {pin2}"
    );
    assert!(
        table.rows().iter().all(|row| row.socket != "D2" && row.socket != "D7"),
        "R2's old holes are free"
    );
    assert_eq!(table.socket_of("J1", "2"), Some("A2"), "no other row moved");

    // Guard: a seat whose anchor is J1's hole is refused, and nothing is written.
    let why = refused(&session, seat("R2", "A1"));
    assert!(why.contains("A1"), "{why}");
    // A reference the sheet does not hold names no occurrence.
    let why = refused(&session, seat("R9", "E5"));
    assert!(why.contains("R9"), "{why}");
    // Staging writes nothing: it is previewed with bench::stage, never written.
    let staging = Command::Provisional {
        occurrence: Occurrence::Reference("R2".to_owned()),
        anchor_pin: "1".to_owned(),
        anchor_hole: "E5".to_owned(),
        quarter_turns: 0,
    };
    let why = refused(&session, staging);
    assert!(why.contains("bench::stage"), "{why}");

    // Attach: W3, declared with no rows, takes B3 and B4 with its bends and colour.
    apply(
        &mut session,
        Command::Attach {
            id: 3,
            ends: ["B3".to_owned(), "B4".to_owned()],
            bends: vec![[PITCH, 3 * PITCH]],
            rgb: [20, 20, 220],
        },
    );
    let table = contacts(&session);
    assert_eq!(table.socket_of("W3", "1"), Some("B3"));
    assert_eq!(table.socket_of("W3", "2"), Some("B4"));
    assert_eq!(layout_of(&session).jumpers[&3].rgb, [20, 20, 220]);

    // Guard: a jumper end on a hole a lead holds is refused.
    let why = refused(
        &session,
        Command::Reconnect {
            id: 3,
            tip: Tip::End,
            hole: "B6".to_owned(),
        },
    );
    assert!(why.contains("B6"), "{why}");

    // Reconnect: W3's end moves to B5; its start stays.
    apply(
        &mut session,
        Command::Reconnect {
            id: 3,
            tip: Tip::End,
            hole: "B5".to_owned(),
        },
    );
    let table = contacts(&session);
    assert_eq!(table.socket_of("W3", "1"), Some("B3"));
    assert_eq!(table.socket_of("W3", "2"), Some("B5"));

    // Reshape: appearance only, kept by jumper ID.
    apply(
        &mut session,
        Command::Reshape {
            id: 3,
            bends: vec![[2 * PITCH, 4 * PITCH], [2 * PITCH, 5 * PITCH]],
            rgb: [30, 160, 30],
        },
    );
    let kept = layout_of(&session);
    assert_eq!(
        kept.jumpers[&3].bends,
        vec![[2 * PITCH, 4 * PITCH], [2 * PITCH, 5 * PITCH]]
    );
    assert_eq!(kept.jumpers[&3].rgb, [30, 160, 30]);

    // Solder: two adjacent perfboard lands are bridged, in name order whichever end is given.
    apply(
        &mut session,
        Command::Solder {
            ends: ["P2".to_owned(), "P1".to_owned()],
            connected: true,
        },
    );
    assert!(
        layout_of(&session)
            .bridges
            .contains(&["P1".to_owned(), "P2".to_owned()])
    );

    // Guard: breadboard holes are not solder lands.
    let why = refused(
        &session,
        Command::Solder {
            ends: ["E6".to_owned(), "E7".to_owned()],
            connected: true,
        },
    );
    assert!(why.contains("perfboard"), "{why}");

    // Guard: an undeclared jumper has no contact reference to write.
    let why = refused(
        &session,
        Command::Attach {
            id: 9,
            ends: ["E6".to_owned(), "E7".to_owned()],
            bends: Vec::new(),
            rgb: [0, 0, 0],
        },
    );
    assert!(why.contains("jumper 9") && why.contains("DefineJumper"), "{why}");

    // Lifting a part is still refused by name.
    let why = refused(
        &session,
        Command::Unseat {
            occurrence: Occurrence::Reference("R2".to_owned()),
        },
    );
    assert!(why.contains("Vacate"), "{why}");

    // Saved and reopened: both files carry every accepted command, and the prototype the
    // reopened files state still holds R2's seat, W3 and the bridge.
    let scratch = tempdir().expect("a scratch directory");
    let destination = scratch.path().join("Divider.ailuros");
    session
        .save_revision(&destination, Expectation::absent())
        .expect("the save runs")
        .receipt()
        .expect("a receipt");
    let mut archive = Archive::open_path(&destination).expect("the saved revision opens");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    let (layout, table) = (layout_of(&reopened), contacts(&reopened));
    assert_eq!(layout, layout_of(&session));
    assert_eq!(table.socket_of("R2", "1"), Some("E4"));
    let (built, bent) = bench::derive_prototype(&projection(&reopened), &layout, &table)
        .expect("the reopened bench holds together");
    let r2 = instance(&projection(&reopened), "R2");
    assert!(built.seats().contains_key(&r2), "R2 is seated rigidly");
    assert!(!bent.contains(&"R2".to_owned()), "{bent:?}");
    assert_eq!(built.jumpers()[&3].ends, ["B3".to_owned(), "B5".to_owned()]);
}

/// A seat names its occurrence by symbol UUID, so a symbol added in the same batch, which shifts
/// the projection's positional numbering, still seats the part it means. J0 sorts before J1, so
/// once it is drawn it takes the number J1 had: a seat carrying that number would have moved J1.
#[test]
fn a_new_symbol_that_shifts_the_numbering_seats_the_part_it_names() {
    let mut session = card();
    // The card's sheet defines J1_Test with no footprint (only its J1 instance names one), and a
    // placed symbol takes the definition's: give the definition the instance's footprint, so a
    // new J0 projects with its pads.
    let sheet = "electronics/divider.kicad_sch";
    let text = String::from_utf8(session.bytes_of(sheet).expect("the sheet").to_vec())
        .expect("the sheet is text");
    let definition =
        r#"(property "Reference" "J" (at 0 10.16 0) (effects (font (size 1.27 1.27))))"#;
    assert_eq!(
        text.matches(definition).count(),
        1,
        "one J1_Test definition"
    );
    let footprinted = text.replacen(
        definition,
        &format!(r#"{definition} (property "Footprint" "Ailuros:J1_Test" (at 0 0 0) (hide yes))"#),
        1,
    );
    session
        .stage_source(sheet, footprinted.into_bytes(), Role::Source)
        .expect("the sheet stages");
    let before = projection(&session);
    let j1_before = instance(&before, "J1");
    // J1 sits rigidly down column A, pin 1 to 3 in A1 to A3. J0 is the same package in the same
    // turn, so with pin 1 in E4 it lies down column E, E4 to E6, three free holes on three strips.
    let (built, _) = bench::derive_prototype(&before, &layout_of(&session), &contacts(&session))
        .expect("the card's bench holds together");
    let turn = built
        .seats()
        .get(&j1_before)
        .expect("J1 is seated rigidly")
        .quarter_turns;

    // Staged first: R2, whose leads are bent across D2 and D7 and so not rigidly seated, at E5,
    // previewed, held and then cancelled whole.
    let (layout, table) = (layout_of(&session), contacts(&session));
    let staging = Command::Provisional {
        occurrence: Occurrence::Reference("R2".to_owned()),
        anchor_pin: "1".to_owned(),
        anchor_hole: "E5".to_owned(),
        quarter_turns: 0,
    };
    let placement = bench::stage(&before, &layout, &table, &staging).expect("R2 stages at E5");
    assert!(
        placement
            .preview
            .changes
            .iter()
            .any(|(_, _, to)| to.as_deref() == Some("E5")),
        "the preview puts pin 1 in E5: {:?}",
        placement.preview.changes
    );
    assert_eq!(placement.prototype.provisional().len(), 1);
    assert_eq!(placement.seat(), Some(seat("R2", "E5")));
    let cancelled = placement.cancel(&before).expect("Escape cancels it");
    assert!(cancelled.provisional().is_empty(), "nothing stays staged");
    assert_eq!(contacts(&session), table, "staging wrote nothing");

    let mut identities = lince_ecad::kicad::Identities::seeded("bench-prototype-shift");
    let place = SheetEdit::PlaceSymbol {
        file: "divider.kicad_sch".to_owned(),
        part: "J0".to_owned(),
        symbol: None,
        choice: Some(SymbolChoice {
            lib_id: "Ailuros:J1_Test".to_owned(),
            footprint: None,
            value: "J1_Test".to_owned(),
            unit: 1,
        }),
        at: [30_480_000, 101_600_000],
        rotation_mdeg: 0,
    }
    .to_kicad(&mut identities)
    .expect("the codec places J0");
    let minted = place
        .change
        .mints()
        .expect("an added symbol mints its UUID")
        .to_owned();
    let edit = Edit::Batch(vec![
        Edit::Sheet(place),
        Edit::Bench(Command::Seat {
            occurrence: Occurrence::Symbol(minted),
            anchor_pin: "1".to_owned(),
            anchor_hole: "E4".to_owned(),
            quarter_turns: turn,
        }),
    ]);
    let preview = session
        .preview(&edit)
        .unwrap_or_else(|why| panic!("J0 is drawn and seated in one edit: {why}"));
    session.apply(preview).expect("it applies");

    let after = projection(&session);
    assert_eq!(
        instance(&after, "J0"),
        j1_before,
        "J0 took the number J1 had"
    );
    assert_ne!(instance(&after, "J1"), j1_before, "J1's number moved");
    let table = contacts(&session);
    for (pin, hole) in [("1", "E4"), ("2", "E5"), ("3", "E6")] {
        assert_eq!(
            table.socket_of("J0", pin),
            Some(hole),
            "J0 lies down column E"
        );
    }
    for (pin, hole) in [("1", "A1"), ("2", "A2"), ("3", "A3")] {
        assert_eq!(table.socket_of("J1", pin), Some(hole), "J1 did not move");
    }
}

/// The card's sheet with each `(from, to)` rewritten as KiCad writes a rename: the Reference
/// field and the instance's reference together, each written once.
fn renamed_sheet(session: &Session, renames: &[(&str, &str)]) -> Vec<u8> {
    let sheet = "electronics/divider.kicad_sch";
    let mut text = String::from_utf8(session.bytes_of(sheet).expect("the sheet").to_vec())
        .expect("the sheet is text");
    // Through placeholders, so a swap does not rename one reference twice.
    for (n, (from, _)) in renames.iter().enumerate() {
        let field = format!("(property \"Reference\" \"{from}\"");
        let instance = format!("(reference \"{from}\")");
        assert_eq!(
            (
                text.matches(&field).count(),
                text.matches(&instance).count()
            ),
            (1, 1),
            "{from} is written once as a field and once as an instance"
        );
        text = text
            .replace(&field, &format!("(property \"Reference\" \"@{n}\""))
            .replace(&instance, &format!("(reference \"@{n}\")"));
    }
    for (n, (_, to)) in renames.iter().enumerate() {
        text = text
            .replace(
                &format!("(property \"Reference\" \"@{n}\""),
                &format!("(property \"Reference\" \"{to}\""),
            )
            .replace(
                &format!("(reference \"@{n}\")"),
                &format!("(reference \"{to}\")"),
            );
    }
    text.into_bytes()
}

/// 02, "Rename J1, save and reopen. Resolve the same contact": a rename rewrites the contact
/// table's labels in the same edit, by symbol UUID, so J5 keeps the sockets J1 held, through a
/// save and a reopen. A swap moves both parts' labels; a rename onto a reference another seated
/// part already carries is refused whole.
#[test]
fn a_renamed_reference_keeps_its_sockets_in_the_same_edit() {
    let mut session = card();
    let sheet = "electronics/divider.kicad_sch";
    let edit = Edit::Source {
        path: sheet.to_owned(),
        bytes: renamed_sheet(&session, &[("J1", "J5")]),
    };
    let preview = session
        .preview(&edit)
        .unwrap_or_else(|why| panic!("the rename previews: {why}"));
    assert!(
        preview
            .sources
            .iter()
            .any(|path| path == bench::CONTACTS_PATH),
        "the contact table is restaged by the same edit: {:?}",
        preview.sources
    );
    session.apply(preview).expect("it applies");
    let table = contacts(&session);
    for (pin, hole) in [("1", "A1"), ("2", "A2"), ("3", "A3")] {
        assert_eq!(
            table.socket_of("J5", pin),
            Some(hole),
            "J5 keeps J1's sockets"
        );
        assert_eq!(table.socket_of("J1", pin), None, "no row still says J1");
    }
    assert_eq!(
        table.socket_of("W1", "1"),
        Some("C2"),
        "a jumper's rows are untouched"
    );

    let scratch = tempdir().expect("a scratch directory");
    let destination = scratch.path().join("Divider.ailuros");
    session
        .save_revision(&destination, Expectation::absent())
        .expect("the save runs")
        .receipt()
        .expect("a receipt");
    let mut archive = Archive::open_path(&destination).expect("the saved revision opens");
    let (mut reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    reopened.install_writer(Discipline::Bench, bench::writer);
    assert_eq!(contacts(&reopened).socket_of("J5", "2"), Some("A2"));

    // A swap: R1's rows become R2's and R2's become R1's, each keeping its sockets.
    let swap = Edit::Source {
        path: sheet.to_owned(),
        bytes: renamed_sheet(&reopened, &[("R1", "R2"), ("R2", "R1")]),
    };
    let preview = reopened
        .preview(&swap)
        .unwrap_or_else(|why| panic!("the swap previews: {why}"));
    reopened.apply(preview).expect("it applies");
    let table = contacts(&reopened);
    assert_eq!(table.socket_of("R2", "1"), Some("B1"));
    assert_eq!(table.socket_of("R2", "2"), Some("B6"));
    assert_eq!(table.socket_of("R1", "1"), Some("D2"));
    assert_eq!(table.socket_of("R1", "2"), Some("D7"));

    // R2 renamed R1 while R1 stays R1: two parts would claim R1.1, so nothing is written.
    let before = contacts(&reopened);
    let clash = Edit::Source {
        path: sheet.to_owned(),
        bytes: renamed_sheet(&reopened, &[("R2", "R1")]),
    };
    let generation = reopened.generation();
    let why = match reopened.preview(&clash) {
        Err(why) => why.to_string(),
        Ok(_) => panic!("a rename onto a seated part's reference is refused"),
    };
    assert!(why.contains("would meet"), "{why}");
    assert_eq!(reopened.generation(), generation);
    assert_eq!(contacts(&reopened), before);
}

#[test]
fn a_solder_bridge_and_a_jumper_share_one_contact_graph() {
    let mut board = layout();
    let mut contacts = Contacts::new();
    for (part, pin, socket) in [
        ("R1", "1", "P1"),
        ("W1", "1", "P2"),
        ("W1", "2", "A3"),
        ("U1", "2", "C3"),
    ] {
        contacts.occupy(part, pin, socket).unwrap();
    }
    assert_eq!(bench::groups(&board, &contacts).len(), 2);
    let bridge = ["P1".to_owned(), "P2".to_owned()];
    board.bridges.insert(bridge.clone());
    let mut back = LayoutDoc::read(&board.write().unwrap()).unwrap();
    let strips = back.conductors(None);
    assert_eq!(strips["P1"], strips["P2"]);
    assert_ne!(strips["P1"], strips["C3"]);
    let all = back.conductors(Some(&contacts));
    assert_eq!(all["P1"], all["C3"]);
    assert_eq!(bench::groups(&back, &contacts), vec![std::collections::BTreeSet::from([
        "R1.1".to_owned(), "U1.2".to_owned(),
    ])]);
    assert!(bench::propose_sheet(&back, &contacts).open.is_empty());
    back.bridges.remove(&bridge);
    assert_eq!(bench::groups(&back, &contacts).len(), 2);
    assert_eq!(bench::propose_sheet(&back, &contacts).open, ["R1.1", "U1.2"]);
    back.bridges.insert(["A1".to_owned(), "A2".to_owned()]);
    assert!(back.write().is_err());
}
