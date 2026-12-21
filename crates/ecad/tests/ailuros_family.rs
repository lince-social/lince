//! Ailuros 09 and Behavior: `family_update`. An upstream model change arrives while a local
//! package and tolerance correction stands; every affected placement and verdict is listed before
//! adoption; one update is rejected and another adopted in the same review; the previously built
//! revision stays reproducible; and a revoked library connection leaves the pinned copy readable.
#[path = "support/parts.rs"]
mod fixture;

use lince_ecad::catalogue::{
    self, Catalogue, Choice, Fork, Key, LocalEdit, Outcome, Package, PinField,
};
use lince_ecad::{Board, Design, Document, Instance, Module, Net, Pin, prototype::j1_test};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const PART: u64 = 1;
const OTHER: u64 = 2;
const GND: u64 = 1;

async fn led(dir: &Path) -> Result<Package, String> {
    let mut cat = Catalogue::open(
        &dir.join("parts.kicad_dbl"),
        fixture::profile().unwrap(),
        fixture::roots(dir),
    )
    .await?;
    let fetched = cat.fetch("Diodes", "LED-RED-0603").await?;
    cat.close().await?;
    Ok(fetched.package())
}

fn circuit() -> Design {
    Design {
        parts: BTreeMap::new(),
        instances: BTreeMap::new(),
        modules: BTreeMap::from([(
            1,
            Module {
                parent: None,
                ports: BTreeMap::new(),
            },
        )]),
        nets: BTreeMap::from([(
            GND,
            Net {
                name: "GND".into(),
                pins: BTreeSet::new(),
            },
        )]),
        wires: BTreeMap::new(),
        board: Board {
            min: [0, 0],
            max: [30_000_000, 14_000_000],
            copper: BTreeMap::new(),
        },
    }
}

fn pin(instance: u64, terminal: u64) -> Pin {
    Pin { instance, terminal }
}
fn some(v: &str) -> Option<String> {
    Some(v.to_string())
}
fn field(name: &str) -> Key {
    Key::Field(name.into())
}

/// Pin K becomes 3 in the supplier's actual symbol, pad and database row.
/// Matching the text K must never move an existing wire to the new number.
#[tokio::test]
async fn a_renumbered_pin_needs_a_decision_and_cannot_take_the_old_connection() {
    let dir = tempfile::tempdir().unwrap();
    fixture::build(dir.path()).await.unwrap();
    let mut fork = Fork::new(led(dir.path()).await.unwrap()).unwrap();
    let old = fork.ids()["1"];
    let other = fork.ids()["2"];
    let mut doc = Document::new(2581, circuit()).unwrap();
    let part = fork.part().unwrap();
    doc.edit(1, |d| {
        catalogue::place(
            d, PART, part.clone(), 1,
            Instance::placed(PART, 1, "D1".into(), [10_000_000, 5_000_000], [10_000_000, 7_000_000]),
        )?;
        d.connect(pin(1, old), GND)
    }).unwrap();

    let symbol = dir.path().join("symbols/Lince_Passive.kicad_sym");
    let source = std::fs::read_to_string(&symbol).unwrap();
    let (before, diode) = source.split_once("(symbol \"LED\"").unwrap();
    let updated = diode.replacen("(number \"1\"", "(number \"3\"", 1);
    assert_ne!(diode, updated);
    std::fs::write(symbol, format!("{before}(symbol \"LED\"{updated}")).unwrap();
    let footprint = dir.path().join("footprints/Lince_Round.pretty/LED_0603_Round.kicad_mod");
    let source = std::fs::read_to_string(&footprint).unwrap();
    std::fs::write(footprint, source.replace("(pad \"1\"", "(pad \"3\"")).unwrap();
    catalogue::mirror::write_rows(
        &dir.path().join("parts.sqlite"),
        "UPDATE diodes SET revision='3', pin_map='3=3 2=2' WHERE part_id='LED-RED-0603';",
    ).await.unwrap();
    let upstream = led(dir.path()).await.unwrap();
    let mut review = fork.review(&upstream, &doc, PART).unwrap();
    assert!(review.needs_terminal_decision());
    assert!(review.notices.iter().any(|n| n.contains("pin 3 (K) added")));
    assert!(review.confirm_distinct_terminals());
    assert!(review.problems().iter().any(|p| p.contains("disconnect it first")));
    assert!(fork.accept(review, &mut doc).is_err());
    assert!(doc.design().nets[&GND].pins.contains(&pin(1, old)));

    doc.edit(doc.revision(), |d| {
        d.disconnect(pin(1, old));
        Ok(())
    }).unwrap();
    let mut review = fork.review(&upstream, &doc, PART).unwrap();
    let before = fork.save().unwrap();
    assert!(review.preview().is_err());
    assert!(fork.accept(review.clone(), &mut doc).is_err());
    assert_eq!(fork.save().unwrap(), before);
    assert!(review.confirm_distinct_terminals());
    assert!(!review.confirm_distinct_terminals());
    assert!(review.problems().is_empty(), "{:?}", review.problems());
    for expected in ["schematic", "fit", "routing", "electrical rules", "simulation"] {
        assert!(review.affected().results.iter().any(|r| r == expected));
    }
    let accepted = fork.accept(review, &mut doc).unwrap();
    let fresh = fork.ids()["3"];
    assert_ne!(fresh, old);
    assert_eq!(fork.ids()["2"], other);
    assert!(!fork.ids().contains_key("1"));
    assert!(!doc.design().nets.values().any(|n| n.pins.contains(&pin(1, fresh))));
    let reopened = Fork::reopen(&fork.save().unwrap()).unwrap();
    assert_eq!(reopened.ids()["3"], fresh);
    fork.undo(accepted, &mut doc).unwrap();
    assert_eq!(fork.ids()["1"], old);
    assert_eq!(fork.pin().revision, "1");
}

/// `family_update`: the whole refresh, from the local correction to the adopted merge.
#[tokio::test]
async fn family_update() {
    let dir = tempfile::tempdir().unwrap();
    fixture::build(dir.path()).await.unwrap();
    let pinned = led(dir.path()).await.expect("the pinned revision");
    let mut fork = Fork::new(pinned).unwrap();
    let part = fork.part().unwrap();

    // Two placements of the family, and one unrelated occurrence beside them.
    let mut doc = Document::new(2581, circuit()).unwrap();
    doc.edit(1, |d| {
        catalogue::place(
            d,
            PART,
            part.clone(),
            1,
            Instance::placed(PART, 1, "D1".into(), [10_000_000, 5_000_000], [10_000_000, 7_000_000]),
        )?;
        catalogue::place(
            d,
            PART,
            part.clone(),
            2,
            Instance::placed(PART, 1, "D2".into(), [20_000_000, 5_000_000], [20_000_000, 7_000_000]),
        )?;
        d.parts.insert(OTHER, j1_test());
        d.instances.insert(
            3,
            Instance::placed(OTHER, 1, "J9".into(), [2_000_000, 2_000_000], [2_000_000, 2_000_000]),
        );
        d.connect(pin(1, 1), GND)?;
        d.connect(pin(2, 1), GND)
    })
    .unwrap();

    // A local package correction and a local tolerance correction, over the pinned revision.
    fork.edit_all(
        &mut doc,
        PART,
        [
            LocalEdit::ModelPin {
                pin: "1".into(),
                model_pin: some("K"),
            },
            LocalEdit::Field {
                name: "Forward Voltage Spread".into(),
                value: some("+/-2% measured on one unit"),
            },
        ],
    )
    .expect("the local layer");
    assert!(
        fork.local_changes()
            .iter()
            .any(|c| c.contains("Forward Voltage Spread")),
        "{:?}",
        fork.local_changes()
    );

    // The source publishes revision 2: the symbol file changes and both model pins move.
    fixture::upstream(dir.path()).await.unwrap();
    let upstream = led(dir.path()).await.expect("the upstream revision");
    let mut review = fork.review(&upstream, &doc, PART).expect("three-way review");

    // Every affected placement and verdict, before adoption.
    let before = review.affected();
    assert_eq!(before.placements, [1, 2], "both occurrences of the family");
    assert_eq!(before.unaffected, [3], "and nothing else in the document");
    assert!(
        before.results.contains(&"schematic".to_string()),
        "the symbol file changed: {:?}",
        before.results
    );
    assert!(
        before.results.contains(&"simulation".to_string()),
        "and a model terminal moved: {:?}",
        before.results
    );
    assert!(
        !before.results.contains(&"fit".to_string()),
        "the footprint did not change, so fit and routing stand: {:?}",
        before.results
    );

    // An ambiguous renumbering is never resolved on its own.
    assert_eq!(review.conflicts().count(), 1);
    assert!(
        review
            .unresolved()
            .any(|c| c.key == Key::Pin("1".into(), PinField::ModelPin)),
        "the conflicting pin waits for a decision"
    );
    assert!(!review.problems().is_empty(), "and blocks the adoption");
    // Both terminals of the upstream swap are shown.
    for number in ["1", "2"] {
        assert!(
            review
                .change(&Key::Pin(number.into(), PinField::ModelPin))
                .is_some(),
            "pin {number} is listed"
        );
    }
    assert_eq!(
        review.change(&field("Forward Voltage Spread")).map(|c| c.outcome),
        Some(Outcome::Local),
        "the local tolerance correction is kept"
    );

    // Reject one update and adopt another, in the same review.
    let adopted = review
        .change(&field("Revision"))
        .expect("the revision field")
        .clone();
    assert_eq!(adopted.outcome, Outcome::Upstream);
    assert_eq!((adopted.base.clone(), adopted.upstream.clone()), (some("1"), some("2")));
    let rejected = review
        .change(&field("Forward Voltage"))
        .expect("the forward voltage changed upstream")
        .clone();
    assert_eq!(rejected.outcome, Outcome::Upstream);
    assert_eq!(rejected.upstream, some("2.1V"));
    review
        .choose(&field("Forward Voltage"), Choice::Local)
        .expect("reject the forward voltage");
    review
        .choose(&Key::Pin("1".into(), PinField::ModelPin), Choice::Local)
        .expect("keep the local mapping");
    review
        .choose(&Key::Pin("2".into(), PinField::ModelPin), Choice::Local)
        .expect("and its partner, so one model pin is not mapped twice");
    assert!(review.problems().is_empty(), "{:?}", review.problems());
    let settled = review.affected();
    assert!(
        !settled
            .results
            .contains(&"field Forward Voltage".to_string()),
        "a rejected update invalidates nothing: {:?}",
        settled.results
    );
    assert!(
        settled.results.contains(&"field Revision".to_string()),
        "the adopted one does: {:?}",
        settled.results
    );

    let preview = review.preview().expect("the merged part");
    assert_eq!(preview.version, "2 + local");
    let accepted = fork.accept(review, &mut doc).expect("one revision");
    let merged = &doc.design().parts[&PART];
    assert_eq!(merged.version, "2 + local");
    assert_eq!(
        doc.design().select(pin(1, 1)).unwrap().model_pin,
        Some("K"),
        "the local correction survived the refresh"
    );
    for occurrence in [1, 2] {
        assert_eq!(
            doc.design().select(pin(occurrence, 1)).unwrap().net,
            Some(GND),
            "D{occurrence} keeps its net by terminal identity"
        );
    }
    assert!(
        fork.local_changes()
            .iter()
            .any(|c| c.contains("Forward Voltage Spread")),
        "and so did the tolerance correction: {:?}",
        fork.local_changes()
    );
    assert_eq!(
        doc.design().parts[&OTHER].terminals.len(),
        3,
        "the unrelated part is untouched"
    );

    // Accepting moves the pin: the fork now imports the revision it accepted, and the one it was
    // built from before is named by what the accept returned. Nothing is lost by moving — `undo`
    // just below puts the fork and the document back on it — so the previous build stays
    // reproducible without the fork having to stay behind to prove it.
    let now = fork.pinned().part().expect("the accepted revision imports");
    assert_eq!(now.version, "2", "the fork is pinned at what it accepted");
    assert_eq!(accepted.previous.version, "1 + local");
    assert!(
        fork.local_changes()
            .iter()
            .any(|c| c.contains("Forward Voltage")),
        "the rejected update is now a local value over the new base: {:?}",
        fork.local_changes()
    );

    // Undo restores the previous part and keeps the local layer.
    let revision = fork.undo(accepted, &mut doc).expect("undo the refresh");
    assert_eq!(doc.revision(), revision);
    assert_eq!(doc.design().parts[&PART].version, "1 + local");
    assert_eq!(
        doc.design().select(pin(1, 1)).unwrap().model_pin,
        Some("K"),
        "the local correction is still there after the undo"
    );
    assert!(
        fork.local_changes()
            .iter()
            .any(|c| c.contains("Forward Voltage Spread")
                && c.contains("+/-2% measured on one unit")),
        "and so is the tolerance correction: {:?}",
        fork.local_changes()
    );

    // Offline reopen: the fork keeps its pin and its local layer with no catalogue at all.
    let saved = fork.save().unwrap();
    std::fs::remove_file(dir.path().join("parts.sqlite")).unwrap();
    std::fs::remove_file(dir.path().join("parts.kicad_dbl")).unwrap();
    let revoked = led(dir.path()).await;
    assert!(revoked.is_err(), "the library connection is revoked");
    let reopened = Fork::reopen(&saved).expect("the pinned local copy is still readable");
    assert_eq!(reopened.pin(), fork.pin());
    assert_eq!(
        reopened.local_changes(),
        fork.local_changes(),
        "including the local corrections"
    );
    assert!(
        reopened
            .local_changes()
            .iter()
            .any(|c| c.contains("Forward Voltage Spread")
                && c.contains("+/-2% measured on one unit")),
        "the tolerance correction survives the offline reopen: {:?}",
        reopened.local_changes()
    );
    assert!(
        reopened.part().is_ok(),
        "and the part still resolves with no catalogue"
    );
    assert_eq!(
        doc.design().select(pin(2, 1)).unwrap().model_pin,
        Some("K"),
        "a revoked connection never fails the document"
    );
}
