//! Workspace stage 114: update a library part without losing local work. The Lince parts fixture
//! (`lince_ecad::catalogue::fixture`) is built in a scratch directory; its LED is fetched, pinned
//! and forked, placed twice, one local mapping is changed, and the fixture's upstream update
//! (revision 2: pins renamed, `Sim.Pins` swapped) is published and reviewed three-way.
use lince_ecad::catalogue::{
    self, Catalogue, Choice, Fork, Key, LocalEdit, Outcome, Package, PinField, fixture,
};
use lince_ecad::{Board, Design, Document, Instance, Module, Net, Pin};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const PART: u64 = 1;
const GND: u64 = 1;

async fn led(dir: &Path) -> Package {
    let mut cat = Catalogue::open(
        &dir.join("parts.kicad_dbl"),
        fixture::profile().unwrap(),
        fixture::roots(dir),
    )
    .await
    .unwrap();
    let fetched = cat.fetch("Diodes", "LED-RED-0603").await.unwrap();
    cat.close().await.unwrap();
    fetched.package()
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

fn instance(label: &str, x: i64) -> Instance {
    Instance {
        part: PART,
        module: 1,
        label: label.into(),
        schematic_at: [x, 5_000_000],
        board_at: [x, 7_000_000],
        quarter_turns: 0,
    }
}

fn pin(instance: u64, terminal: u64) -> Pin {
    Pin { instance, terminal }
}

/// Model pins of both instances' terminals 1 and 2.
fn model_pins(doc: &Document) -> Vec<Option<String>> {
    [pin(1, 1), pin(1, 2), pin(2, 1), pin(2, 2)]
        .into_iter()
        .map(|p| doc.design().select(p).unwrap().model_pin.map(String::from))
        .collect()
}

fn labels(doc: &Document) -> Vec<String> {
    doc.design().parts[&PART]
        .terminals
        .values()
        .map(|t| t.label.clone())
        .collect()
}

fn some(v: &str) -> Option<String> {
    Some(v.to_string())
}

/// The fixture built, the LED pinned and forked, placed as D1 and D2 with both cathodes on GND,
/// pin 1 mapped locally to model pin K; then the upstream update published and fetched.
async fn setup(dir: &Path) -> (Fork, Document, Package) {
    fixture::build(dir).await.unwrap();
    let pinned = led(dir).await;
    let mut fork = Fork::new(pinned).unwrap();
    let pin_ = fork.pin();
    assert_eq!(pin_.source, "Lince parts/Diodes/LED-RED-0603");
    assert_eq!(pin_.revision, "1");
    assert!(pin_.catalogue_revision.starts_with("sha256:"));
    let part = fork.part().unwrap();
    assert_eq!(
        serde_json::to_value(&part).unwrap(),
        serde_json::to_value(fork.pinned().part().unwrap()).unwrap(),
        "the untouched fork is the pinned part"
    );

    // Two instances of one definition.
    let mut doc = Document::new(114, circuit()).unwrap();
    doc.edit(1, |d| {
        catalogue::place(d, PART, part.clone(), 1, instance("D1", 10_000_000))?;
        catalogue::place(d, PART, part.clone(), 2, instance("D2", 20_000_000))?;
        d.connect(pin(1, 1), GND)?;
        d.connect(pin(2, 1), GND)
    })
    .unwrap();
    assert_eq!(doc.revision(), 2);
    assert_eq!(
        model_pins(&doc),
        [None, some("A"), None, some("A")],
        "the pinned revision maps only the anode"
    );

    // One local mapping: the cathode to model pin K. Both instances see it.
    let revision = fork
        .edit(
            &mut doc,
            PART,
            LocalEdit::ModelPin {
                pin: "1".into(),
                model_pin: some("K"),
            },
        )
        .unwrap();
    assert_eq!(revision, 3);
    assert_eq!(
        model_pins(&doc),
        [some("K"), some("A"), some("K"), some("A")]
    );
    assert_eq!(doc.design().parts[&PART].version, "1 + local");
    assert_eq!(
        fork.local_changes(),
        ["pin 1 model pin: pinned none → local K"]
    );
    assert!(
        fork.edit(
            &mut doc,
            PART,
            LocalEdit::ModelPin {
                pin: "9".into(),
                model_pin: some("X"),
            },
        )
        .is_err(),
        "a pin the part lacks"
    );
    assert_eq!(doc.revision(), 3);

    // The source publishes revision 2.
    fixture::upstream(dir).await.unwrap();
    let upstream = led(dir).await;
    assert_eq!(upstream.entry.revision.as_deref(), Some("2"));
    (fork, doc, upstream)
}

/// The completion check, resolved: the conflict is settled for the local mapping, the review
/// refuses a merged mapping that maps one model pin twice, and the accept writes one revision that
/// both instances see, with their connections kept by terminal identity.
#[tokio::test]
async fn a_conflicting_refresh_is_resolved_without_remapping_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let (mut fork, mut doc, upstream) = setup(dir.path()).await;

    let mut review = fork.review(&upstream, &doc, PART).unwrap();
    let model = |p: &str| Key::Pin(p.into(), PinField::ModelPin);
    let one = review.change(&model("1")).unwrap();
    assert_eq!(
        (
            one.base.clone(),
            one.upstream.clone(),
            one.local.clone(),
            one.outcome
        ),
        (None, some("A"), some("K"), Outcome::Conflict)
    );
    assert_eq!(
        one.describe(),
        "pin 1 model pin: pinned none · upstream A · local K · conflict: choose upstream or local"
    );
    let two = review.change(&model("2")).unwrap();
    assert_eq!(
        (
            two.base.clone(),
            two.upstream.clone(),
            two.local.clone(),
            two.outcome
        ),
        (some("A"), some("K"), some("A"), Outcome::Upstream)
    );
    let revision = review.change(&Key::Field("Revision".into())).unwrap();
    assert_eq!(
        (
            revision.base.clone(),
            revision.upstream.clone(),
            revision.outcome
        ),
        (some("1"), some("2"), Outcome::Upstream)
    );
    assert_eq!(
        review
            .change(&Key::Field("Forward Voltage".into()))
            .unwrap()
            .outcome,
        Outcome::Upstream
    );
    assert_eq!(
        review.change(&Key::SymbolFile).unwrap().outcome,
        Outcome::Upstream
    );
    assert!(
        review.change(&Key::FootprintFile).is_none(),
        "unchanged fields are not listed"
    );
    assert!(
        review
            .change(&Key::Pin("1".into(), PinField::Pad))
            .is_none()
    );
    assert_eq!(review.conflicts().count(), 1);

    // Renamed pins keep their terminals: matched by number, not by name.
    assert_eq!(
        review.renamed,
        [
            "pin 1 renamed K → CATHODE upstream: still terminal 1, matched by its number, not its name",
            "pin 2 renamed A → ANODE upstream: still terminal 2, matched by its number, not its name",
        ]
    );
    assert!(review.added.is_empty() && review.removed.is_empty());

    // Unsettled: refused, nothing written.
    assert_eq!(
        review.problems(),
        ["choose upstream or local for pin 1 model pin"]
    );
    let refused = fork.accept(review.clone(), &mut doc).unwrap_err();
    assert!(refused.contains("choose upstream or local for pin 1 model pin"));
    assert_eq!(doc.revision(), 3);
    assert!(
        review.choose(&Key::SymbolFile, Choice::Local).is_err(),
        "source files are not forked locally"
    );

    // Keeping the local cathode while taking upstream's anode would map K twice.
    review.choose(&model("1"), Choice::Local).unwrap();
    assert_eq!(
        review.problems(),
        ["model pin K is mapped from pins 1 and 2"]
    );
    review.choose(&model("2"), Choice::Local).unwrap();
    assert!(review.problems().is_empty(), "{:?}", review.problems());
    assert_eq!(
        review.change(&model("2")).unwrap().describe(),
        "pin 2 model pin: pinned A · upstream K · local A · taken from upstream, overridden: local chosen"
    );
    let preview = review.preview().unwrap();
    assert_eq!(preview.version, "2 + local");
    assert_eq!(doc.revision(), 3, "a preview writes nothing");

    let accepted = fork.accept(review, &mut doc).unwrap();
    assert_eq!(accepted.revision, 4);
    assert_eq!(doc.revision(), 4, "one revision");
    assert_eq!(
        model_pins(&doc),
        [some("K"), some("A"), some("K"), some("A")]
    );
    assert_eq!(labels(&doc), ["CATHODE", "ANODE"]);
    for d in [1, 2] {
        assert_eq!(
            doc.design().select(pin(d, 1)).unwrap().net,
            Some(GND),
            "D{d}'s cathode keeps its net"
        );
    }
    assert_eq!(fork.pin().revision, "2");
    assert_eq!(
        fork.local_changes(),
        [
            "pin 1 model pin: pinned A → local K",
            "pin 2 model pin: pinned K → local A"
        ]
    );
    assert_eq!(
        serde_json::to_value(fork.part().unwrap()).unwrap(),
        serde_json::to_value(&doc.design().parts[&PART]).unwrap()
    );

    // The fork reopens offline with its pin and its local layer.
    let saved = fork.save().unwrap();
    let reopened = Fork::reopen(&saved).unwrap();
    assert_eq!(reopened.pin(), fork.pin());
    assert_eq!(reopened.local(), fork.local());
    // A packed file whose hash no longer matches is refused.
    let marker = "\"sha256\":\"";
    let at = String::from_utf8_lossy(&saved)
        .rfind(marker)
        .expect("the saved fork holds its packed files' hashes")
        + marker.len();
    let mut damaged = saved.clone();
    damaged[at] = if damaged[at] == b'0' { b'1' } else { b'0' };
    assert!(Fork::reopen(&damaged).is_err());

    // Refreshing against the same upstream again only lists the kept local mappings.
    let again = fork.review(&upstream, &doc, PART).unwrap();
    assert_eq!(again.changes.len(), 2, "{:?}", again.changes);
    assert!(again.changes.iter().all(|c| c.outcome == Outcome::Local));
    assert!(again.problems().is_empty() && again.renamed.is_empty());
}

/// The completion check, undone: upstream's swapped mapping is chosen and accepted, then the
/// accept is undone as a new revision that restores the local mapping and the pinned revision.
#[tokio::test]
async fn an_accepted_refresh_is_undone_as_a_new_revision() {
    let dir = tempfile::tempdir().unwrap();
    let (mut fork, mut doc, upstream) = setup(dir.path()).await;
    let before = serde_json::to_value(&doc.design().parts[&PART]).unwrap();

    let mut review = fork.review(&upstream, &doc, PART).unwrap();
    review
        .choose(&Key::Pin("1".into(), PinField::ModelPin), Choice::Upstream)
        .unwrap();
    assert!(review.problems().is_empty(), "{:?}", review.problems());
    let accepted = fork.accept(review, &mut doc).unwrap();
    assert_eq!(doc.revision(), 4);
    assert_eq!(
        model_pins(&doc),
        [some("A"), some("K"), some("A"), some("K")]
    );
    assert_eq!(doc.design().parts[&PART].version, "2");
    assert!(fork.local_changes().is_empty());

    let revision = fork.undo(accepted, &mut doc).unwrap();
    assert_eq!(revision, 5, "the inverse is a new revision");
    assert_eq!(
        serde_json::to_value(&doc.design().parts[&PART]).unwrap(),
        before
    );
    assert_eq!(
        model_pins(&doc),
        [some("K"), some("A"), some("K"), some("A")]
    );
    assert_eq!(labels(&doc), ["K", "A"]);
    assert_eq!(fork.pin().revision, "1");
    assert_eq!(
        fork.local_changes(),
        ["pin 1 model pin: pinned none → local K"]
    );
    assert_eq!(doc.design().select(pin(2, 1)).unwrap().net, Some(GND));
}

/// A review is an overlay over one document revision and one fork version: a later edit makes it
/// stale, and an undo is refused once the part changed after the accept.
#[tokio::test]
async fn stale_reviews_and_undos_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (mut fork, mut doc, upstream) = setup(dir.path()).await;
    let model = Key::Pin("1".into(), PinField::ModelPin);

    let mut review = fork.review(&upstream, &doc, PART).unwrap();
    review.choose(&model, Choice::Upstream).unwrap();
    fork.edit(
        &mut doc,
        PART,
        LocalEdit::Field {
            name: "Colour".into(),
            value: Some("deep red".into()),
        },
    )
    .unwrap();
    let stale = fork.accept(review, &mut doc).unwrap_err();
    assert!(stale.contains("compare again"), "{stale}");
    assert_eq!(doc.revision(), 4);

    // The local field edit stays local: it kept its value through the refresh.
    let mut review = fork.review(&upstream, &doc, PART).unwrap();
    let colour = review.change(&Key::Field("Colour".into())).unwrap();
    assert_eq!(colour.outcome, Outcome::Local);
    review.choose(&model, Choice::Upstream).unwrap();
    let accepted = fork.accept(review, &mut doc).unwrap();
    assert_eq!(doc.revision(), 5);
    assert_eq!(
        fork.local_changes(),
        ["field Colour: pinned red → local deep red"]
    );

    // A later local edit: the accept can no longer be undone blindly.
    fork.edit(
        &mut doc,
        PART,
        LocalEdit::ModelPin {
            pin: "1".into(),
            model_pin: None,
        },
    )
    .unwrap();
    let refused = fork.undo(accepted, &mut doc).unwrap_err();
    assert!(refused.contains("undo refused"), "{refused}");
    assert_eq!(doc.revision(), 6);

    // Another part is not this part's upstream.
    let mut cat = Catalogue::open(
        &dir.path().join("parts.kicad_dbl"),
        fixture::profile().unwrap(),
        fixture::roots(dir.path()),
    )
    .await
    .unwrap();
    let resistor = cat
        .fetch("Resistors", "R-10K-0805")
        .await
        .unwrap()
        .package();
    cat.close().await.unwrap();
    let other = fork.review(&resistor, &doc, PART).unwrap_err();
    assert!(
        other.contains("not Lince parts/Diodes/LED-RED-0603"),
        "{other}"
    );
}
