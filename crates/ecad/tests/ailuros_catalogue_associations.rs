//! Ailuros 09 components, box 2: explicit terminal associations through the catalogue. A part
//! whose symbol is split in two units, with its ground drawn on pins 3 and 5, and whose footprint
//! has pads 1 to 5 and an exposed pad, is associated by the catalogue's pin map
//! `1=1 2=2 3+5=3,5,EP =4`. It is inspected, imported, pinned, reopened and compared without
//! losing a symbol pin, a pad, a unit or an unused contact. The Lince parts fixture
//! (`tests/support/parts.rs`) is built in a scratch directory and its connector row is
//! pointed at the part.
#[path = "support/parts.rs"]
mod fixture;

use lince_ecad::catalogue::{
    Catalogue, Fetched, Fork, Key, MappingSource, ModelPin, Outcome, Package, PinField,
};
use lince_ecad::{Board, Design, Document, Id, Module, Part, Role};
use sqlx::{Connection, SqliteConnection, sqlite::SqliteConnectOptions};
use std::collections::BTreeMap;
use std::path::Path;

/// The split symbol and its package, as `tests/ailuros_pads.rs` imports them directly.
const U_SYMBOL: &str = r#"(kicad_symbol_lib (version 20260206) (generator "lince")
  (symbol "U_Test"
    (symbol "U_Test_1_1"
      (pin input line (at 0 0 0) (length 2.54) (name "IN") (number "1"))
      (pin output line (at 0 2.54 0) (length 2.54) (name "OUT") (number "2")))
    (symbol "U_Test_2_1"
      (pin power_in line (at 0 0 0) (length 2.54) (name "GND") (number "3"))
      (pin power_in line (at 0 2.54 0) (length 2.54) (name "GND") (number "5")))))"#;

const U_FOOTPRINT: &str = r#"(footprint "U_Test"
  (version 20260206)
  (generator "lince")
  (layer "F.Cu")
  (attr smd)
  (pad "1" smd rect (at -1.5 -1) (size 0.6 0.4) (layers "F.Cu" "F.Mask" "F.Paste"))
  (pad "2" smd rect (at -1.5 1) (size 0.6 0.4) (layers "F.Cu" "F.Mask" "F.Paste"))
  (pad "3" smd rect (at 1.5 1) (size 0.6 0.4) (layers "F.Cu" "F.Mask" "F.Paste"))
  (pad "4" smd rect (at 1.5 0) (size 0.6 0.4) (layers "F.Cu" "F.Mask" "F.Paste"))
  (pad "5" smd rect (at 1.5 -1) (size 0.6 0.4) (layers "F.Cu" "F.Mask" "F.Paste"))
  (pad "EP" smd rect (at 0 0) (size 1.6 2) (layers "F.Cu" "F.Mask")))"#;

/// Ground on two symbol pins and three contacts, the exposed pad among them; pad 4 left open.
const MAP: &str = "1=1 2=2 3+5=3,5,EP =4";
const LIBRARY: &str = "Connectors";
const KEY: &str = "CONN-1X02-254";
const PART: Id = 1;

fn strings(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

/// The fixture built in `dir`, with the split part's files beside the fixture's.
async fn build(dir: &Path) {
    fixture::build(dir).await.unwrap();
    std::fs::write(dir.join("symbols/Ailuros.kicad_sym"), U_SYMBOL).unwrap();
    let pretty = dir.join("footprints/Ailuros.pretty");
    std::fs::create_dir_all(&pretty).unwrap();
    std::fs::write(pretty.join("U_Test.kicad_mod"), U_FOOTPRINT).unwrap();
}

/// The source publishes the connector row as the split part with this pin map. Lince's catalogue
/// only ever reads it.
async fn publish(dir: &Path, map: &str) {
    let opts = SqliteConnectOptions::new().filename(dir.join("parts.sqlite"));
    let mut db = SqliteConnection::connect_with(&opts).await.unwrap();
    sqlx::query::<sqlx::Sqlite>(
        "UPDATE connectors SET symbol = 'Ailuros:U_Test', footprint = 'Ailuros:U_Test', \
         pin_map = ? WHERE part_id = 'CONN-1X02-254'",
    )
    .bind(map.to_string())
    .execute(&mut db)
    .await
    .unwrap();
    db.close().await.unwrap();
}

async fn fetch(dir: &Path) -> Fetched {
    let mut cat = Catalogue::open(
        &dir.join("parts.kicad_dbl"),
        fixture::profile().unwrap(),
        fixture::roots(dir),
    )
    .await
    .unwrap();
    let fetched = cat.fetch(LIBRARY, KEY).await.unwrap();
    cat.close().await.unwrap();
    fetched
}

/// A document holding the pinned part, so a refresh can be reviewed against it.
fn document(part: Part) -> Document {
    let design = Design {
        parts: BTreeMap::from([(PART, part)]),
        instances: BTreeMap::new(),
        modules: BTreeMap::from([(
            1,
            Module {
                parent: None,
                ports: BTreeMap::new(),
            },
        )]),
        nets: BTreeMap::new(),
        wires: BTreeMap::new(),
        board: Board {
            min: [0, 0],
            max: [30_000_000, 14_000_000],
            copper: BTreeMap::new(),
        },
    };
    Document::new(2, design).unwrap()
}

/// The completion check: every association of the pin map is inspected, imported, pinned and
/// compared as stated, none inferred from a matching number.
#[tokio::test]
async fn a_split_symbol_with_repeated_grounds_and_an_unused_contact_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    build(dir.path()).await;
    publish(dir.path(), MAP).await;
    let fetched = fetch(dir.path()).await;
    let ins = &fetched.inspection;
    assert_eq!(ins.mapping, MappingSource::Field);
    assert_eq!(ins.import, Ok(()), "{:?}", ins.notices);
    assert!(ins.unmapped_pads.is_empty(), "{:?}", ins.unmapped_pads);

    // Four terminals, not five symbol pins or six contacts.
    let rows: Vec<_> = ins
        .pins
        .iter()
        .map(|p| {
            (
                p.terminal,
                p.pins.clone(),
                p.pads.clone(),
                p.unit,
                p.unused,
                p.role.clone(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                1,
                strings(&["1"]),
                strings(&["1"]),
                Some(1),
                false,
                Some(Role::Input)
            ),
            (
                2,
                strings(&["2"]),
                strings(&["2"]),
                Some(1),
                false,
                Some(Role::Output)
            ),
            (
                3,
                strings(&["3", "5"]),
                strings(&["3", "5", "EP"]),
                Some(2),
                false,
                Some(Role::Reference)
            ),
            (
                4,
                Vec::new(),
                strings(&["4"]),
                None,
                true,
                Some(Role::Passive)
            ),
        ]
    );
    // The one-to-one mirrors: the first pin and the first pad.
    let ground = &ins.pins[2];
    assert_eq!(
        (ground.symbol_pin.as_str(), ground.pad.as_deref(), ground.name.as_str()),
        ("3", Some("3"), "GND")
    );
    let open = &ins.pins[3];
    assert_eq!(
        (open.symbol_pin.as_str(), open.pad.as_deref()),
        ("", Some("4"))
    );
    assert_eq!(open.model_pin, ModelPin::NoModel);

    // The importer took every association as stated.
    let part = fetched
        .part
        .as_ref()
        .unwrap_or_else(|why| panic!("U_Test imports: {why}"));
    assert_eq!(part.terminals.len(), 4);
    let ground = &part.terminals[&3];
    assert_eq!(ground.symbol_pins(), ["3", "5"]);
    assert_eq!(ground.pads(), ["3", "5", "EP"]);
    assert_eq!(ground.unit, Some(2));
    assert_eq!(part.terminals[&1].unit, Some(1));
    assert!(part.terminals[&4].unused);
    assert!(part.terminals[&4].symbol_pins().is_empty());
    assert!(!part.terminals[&4].required);

    // The packed closure reopens offline with the same inspection.
    let package = fetched.package();
    let reopened = Package::reopen(&package.save().unwrap()).unwrap();
    assert_eq!(reopened.inspection, fetched.inspection);

    // Pinned: the definition keeps every association, keyed by the first pin, or by `=` and the
    // first pad for the unused contact.
    let mut fork = Fork::new(package).expect("the part pins");
    assert_eq!(
        fork.ids().keys().map(String::as_str).collect::<Vec<_>>(),
        ["1", "2", "3", "=4"]
    );
    let base = fork.base();
    let field =
        |pin: &str, f: PinField| base.fields.get(&Key::Pin(pin.into(), f)).map(String::as_str);
    assert_eq!(field("1", PinField::Pad), Some("1"), "one pad reads as before");
    assert_eq!(field("1", PinField::Pins), None, "one pin needs no list");
    assert_eq!(field("1", PinField::Unit), Some("1"));
    assert_eq!(field("3", PinField::Pad), Some("3,5,EP"));
    assert_eq!(field("3", PinField::Pins), Some("3+5"));
    assert_eq!(field("3", PinField::Unit), Some("2"));
    assert_eq!(field("3", PinField::Role), Some("Reference"));
    assert_eq!(field("=4", PinField::Pad), Some("4"));
    assert_eq!(field("=4", PinField::Unused), Some("yes"));
    assert_eq!(field("=4", PinField::Pins), None);
    assert_eq!(base.names.get("=4").map(String::as_str), Some("unused 4"));
    // The definition rebuilds the same part: nothing was dropped on the way.
    assert_eq!(
        serde_json::to_value(fork.part().unwrap()).unwrap(),
        serde_json::to_value(part).unwrap()
    );
    let saved = Fork::reopen(&fork.save().unwrap()).expect("the fork reopens");
    assert_eq!(saved.base(), fork.base());
    assert_eq!(saved.ids(), fork.ids());

    // Upstream splits the ground: pin 3 keeps pad 3 and the exposed pad, pin 5 becomes its own
    // terminal. The changed pads and pins are fields in the compare; the new terminal is added.
    let mut doc = document(part.clone());
    publish(dir.path(), "1=1 2=2 3=3,EP 5=5 =4").await;
    let upstream = fetch(dir.path()).await;
    assert_eq!(upstream.inspection.import, Ok(()));
    let review = fork
        .review(&upstream.package(), &doc, PART)
        .expect("three-way review");
    let pads = review
        .change(&Key::Pin("3".into(), PinField::Pad))
        .expect("the ground's pads changed");
    assert_eq!(
        (
            pads.base.as_deref(),
            pads.upstream.as_deref(),
            pads.local.as_deref(),
            pads.outcome
        ),
        (Some("3,5,EP"), Some("3,EP"), Some("3,5,EP"), Outcome::Upstream)
    );
    assert_eq!(
        pads.describe(),
        "pin 3 pad: pinned 3,5,EP · upstream 3,EP · local 3,5,EP · taken from upstream"
    );
    let pins = review
        .change(&Key::Pin("3".into(), PinField::Pins))
        .expect("the ground's pins changed");
    assert_eq!(
        (pins.base.as_deref(), pins.upstream.as_deref()),
        (Some("3+5"), None)
    );
    assert!(
        review
            .change(&Key::Pin("=4".into(), PinField::Unused))
            .is_none(),
        "the unused contact did not change"
    );
    assert_eq!(
        review.added,
        ["pin 5 (GND) added upstream as terminal 5"]
    );
    assert!(review.removed.is_empty());
    assert!(review.problems().is_empty(), "{:?}", review.problems());
    let merged = review.preview().expect("the merged part");
    assert_eq!(merged.terminals[&3].pads(), ["3", "EP"]);
    assert_eq!(merged.terminals[&3].symbol_pins(), ["3"]);
    assert_eq!(merged.terminals[&5].symbol_pins(), ["5"]);
    assert_eq!(merged.terminals[&5].unit, Some(2));
    assert!(merged.terminals[&4].unused);
    fork.accept(review, &mut doc).expect("one revision");
    assert_eq!(doc.design().parts[&PART].terminals.len(), 5);
}

/// A pin map that leaves the exposed pad out is refused naming it; the part stays inspectable.
#[tokio::test]
async fn a_contact_left_out_of_the_pin_map_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    build(dir.path()).await;
    publish(dir.path(), "1=1 2=2 3+5=3,5 =4").await;
    let fetched = fetch(dir.path()).await;
    let ins = &fetched.inspection;
    assert_eq!(ins.unmapped_pads, ["EP"]);
    let why = ins.import.clone().unwrap_err();
    assert!(why.contains("\"EP\""), "{why}");
    assert!(fetched.part.is_err());
    assert_eq!(ins.pins.len(), 4, "the stated terminals are still shown");
}

/// A symbol pin named twice is refused by name, before any association is guessed.
#[tokio::test]
async fn a_pin_named_twice_in_the_pin_map_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    build(dir.path()).await;
    publish(dir.path(), "3=3 3=5").await;
    let fetched = fetch(dir.path()).await;
    let ins = &fetched.inspection;
    let why = ins.import.clone().unwrap_err();
    assert!(why.contains("symbol pin 3 twice"), "{why}");
    assert!(fetched.part.is_err());
    // Every symbol pin is still listed, none of them mapped.
    assert_eq!(ins.pins.len(), 4);
    assert!(ins.pins.iter().all(|p| p.pad.is_none()));
}
