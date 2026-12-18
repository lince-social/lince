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
    self, Command, Contacts, JumperDoc, LayoutDoc, Surface, Tip,
};
use lince_ailuros_project::objects::Discipline;
use lince_ailuros_project::session::{Edit, Session};
use lince_ecad::kicad::circuit::{ProjectSheet, Projection};
use tempfile::tempdir;

const CARD: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/ailuros/examples/Divider.ailuros"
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

/// The instance and pin-1 terminal of `reference`.
fn anchor(projection: &Projection, reference: &str) -> (lince_ecad::Id, lince_ecad::Id) {
    let instance = projection
        .instance_named(reference)
        .unwrap_or_else(|| panic!("{reference} is on the sheet"));
    let design = projection.document.design();
    let part = &design.parts[&design.instances[&instance].part];
    let terminal = part
        .terminals
        .iter()
        .find(|(_, t)| t.pin == "1")
        .map(|(&id, _)| id)
        .expect("pin 1");
    (instance, terminal)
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
    let projected = projection(&session);
    let (r2, r2_pin1) = anchor(&projected, "R2");

    // Seat: R2 leaves D2 and D7 and is seated rigidly with pin 1 in E4; both files are restaged
    // in one edit, and pin 2 lands one pitch from pin 1, where the footprint puts it.
    let sources = apply(
        &mut session,
        Command::Seat {
            instance: r2,
            anchor_terminal: r2_pin1,
            anchor_hole: "E4".to_owned(),
            quarter_turns: 0,
        },
    );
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
    let why = refused(
        &session,
        Command::Seat {
            instance: r2,
            anchor_terminal: r2_pin1,
            anchor_hole: "A1".to_owned(),
            quarter_turns: 0,
        },
    );
    assert!(why.contains("A1"), "{why}");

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
    let why = refused(&session, Command::Unseat { instance: r2 });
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
    assert!(built.seats().contains_key(&r2), "R2 is seated rigidly");
    assert!(!bent.contains(&"R2".to_owned()), "{bent:?}");
    assert_eq!(built.jumpers()[&3].ends, ["B3".to_owned(), "B5".to_owned()]);
}
