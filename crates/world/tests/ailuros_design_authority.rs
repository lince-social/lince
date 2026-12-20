//! Ailuros 04 · "Treat the native Lince journal of sketches, dimensions and ordered features as
//! the design authority. Use `lince_world::cad_history` to reuse unaffected results. Preview broken
//! references on insertion, suppression and reordering. Preserve unique face matches, highlight
//! split descendants and journal the user's choice when intent is ambiguous."
//!
//! Every part here is built through the Part editor's own changes and previewed as the editor
//! previews them. The part used throughout, numbered as the editor numbers it:
//!   1 the base plane · 2 a drawing of the 80 × 40 mm outline (x 0 to 80, y 0 to 40) ·
//!   3 that drawing extruded 8 mm, named `plate` · 4 a Ø10 hole through `plate`'s top at (40, 20).
//! The hole reads `3/face:top`, so the hole depends on the plate.
//!
//! What the kernel answers about a split face (the descendants themselves) is checked in
//! `crates/laboratory/tests/ailuros_cad_workers.rs`, in the `cad-workers` job.

use lince_world::cad::edit::{self, Change};
use lince_world::cad::history::{
    self as cad, FeatureId, History, Rebuilds, Reference, Reuse, from_json,
};
use lince_world::cad::sketch;
use lince_world::cad::solid::Program;

fn add(history: &mut History, change: Change) -> FeatureId {
    let id = history.next_id();
    let preview = edit::preview(history, &change).expect("a change the part can take");
    assert!(preview.acceptable(), "{preview}");
    *history = preview.candidate;
    id
}

fn carrier() -> History {
    let mut part = edit::new_part("carrier").expect("a blank part");
    let outline = add(&mut part, Change::Drawing { plane: FeatureId(1) });
    for op in ["line 0,0 80,0", "line 80,0 80,40", "line 80,40 0,40", "line 0,40 0,0"] {
        add(
            &mut part,
            Change::Draw {
                drawing: outline,
                op: sketch::parse_op(op).expect(op),
                suppress: Vec::new(),
            },
        );
    }
    for command in ["extrude 2 8 as plate", "drill plate/face:top 10 at 40,20"] {
        let change = edit::parse_solid(&part, command).expect(command);
        add(&mut part, change);
    }
    part
}

fn order(history: &History) -> Vec<u32> {
    history.features.iter().map(|f| f.id.0).collect()
}

/// Why the preview of `command` (a `Feature order` command) fails, after checking it does.
fn broken(history: &History, command: &str) -> String {
    let change = edit::parse_order(history, command).expect(command);
    let preview = edit::preview(history, &change).expect(command);
    assert!(!preview.acceptable(), "{command} should break a reference: {preview}");
    cad::describe(preview.failures())
}

fn top() -> Reference {
    Reference::new(FeatureId(3), "face", "top")
}

#[test]
fn reordering_suppressing_and_inserting_preview_the_references_they_break() {
    let part = carrier();
    assert_eq!(order(&part), [1, 2, 3, 4]);

    // Moving the hole before the plate it is drilled into breaks its one input, by name.
    let why = broken(&part, "move 4 before 3");
    assert!(
        why.contains("its input 3/face:top comes from feature 3, which comes after it in the order"),
        "{why}"
    );
    // Suppressing the plate breaks the hole the same way, naming the suppression.
    let why = broken(&part, "suppress plate");
    assert!(why.contains("its input 3/face:top comes from feature 3, which is suppressed"), "{why}");
    // Inserting a hole on the plate before the plate breaks the new hole.
    let why = broken(&part, "insert before 3 drill plate/face:top 6 at 10,10");
    assert!(why.contains("comes after it in the order"), "{why}");

    // What breaks nothing is accepted and lands where it was put.
    let mut next = part.clone();
    let datum = add(
        &mut next,
        edit::parse_order(&part, "insert before 4 datum plane side at 0,20,0 tilt 90")
            .expect("an insertion"),
    );
    assert_eq!(datum, FeatureId(5));
    assert_eq!(order(&next), [1, 2, 3, 5, 4]);
    let change = edit::parse_order(&next, "move 5 to end").expect("a move");
    add(&mut next, change);
    assert_eq!(order(&next), [1, 2, 3, 4, 5]);
    let change = edit::parse_order(&next, "suppress 4").expect("a suppression");
    add(&mut next, change);
    assert!(next.feature(FeatureId(4)).expect("kept").suppressed);
    let change = edit::parse_order(&next, "restore 4").expect("a restore");
    add(&mut next, change);
    assert!(!next.feature(FeatureId(4)).expect("kept").suppressed);

    // A change that changes nothing, or names nothing, is refused before any evaluation.
    for refused in ["restore 4", "move 5 to end", "move 4 before 4", "move 9 before 1"] {
        let change = edit::parse_order(&next, refused);
        assert!(
            change.and_then(|c| edit::propose(&next, &c)).is_err(),
            "{refused} is refused"
        );
    }
    // An insertion places a new feature: a rename adds none.
    let rename = edit::parse_order(&next, "insert before 4 name 4 bore").expect("it reads");
    assert!(edit::propose(&next, &rename).is_err());
}

#[test]
fn rebuilds_reuse_every_feature_a_change_leaves_alone() {
    let part = carrier();
    let mut rebuilds = Rebuilds::new();
    let first = rebuilds.evaluate(&part).expect("the carrier evaluates");
    assert_eq!(first, cad::evaluate(&part).expect("in full"));
    assert_eq!(rebuilds.last(), Reuse { evaluated: 4, features: 4 });
    // Unchanged: nothing is evaluated again.
    assert_eq!(rebuilds.evaluate(&part).expect("again"), first);
    assert_eq!(rebuilds.last().evaluated, 0);

    // The hole's diameter: only the hole is evaluated again.
    let wider = edit::propose(&part, &edit::parse_edit(&part, "4/diameter_mm=12 mm").expect("an edit"))
        .expect("a wider hole");
    assert_eq!(
        rebuilds.evaluate(&wider).expect("the wider hole"),
        cad::evaluate(&wider).expect("in full")
    );
    assert_eq!(rebuilds.last(), Reuse { evaluated: 1, features: 4 });
    // The plate's height: the plate and the hole on it.
    let taller = edit::propose(&part, &edit::parse_edit(&part, "3/height_mm=10 mm").expect("an edit"))
        .expect("a taller plate");
    assert_eq!(
        rebuilds.evaluate(&taller).expect("the taller plate"),
        cad::evaluate(&taller).expect("in full")
    );
    assert_eq!(rebuilds.last(), Reuse { evaluated: 2, features: 4 });
    // A preview through the checkpoints answers what the plain preview answers.
    let change = edit::parse_edit(&part, "4/diameter_mm=8 mm").expect("an edit");
    let reused = edit::preview_with(&part, &change, &mut rebuilds).expect("a preview");
    assert_eq!(reused, edit::preview(&part, &change).expect("a preview"));
    assert_eq!(rebuilds.last(), Reuse { evaluated: 1, features: 4 });
    // A failing part fails the same way through the checkpoints.
    let moved = edit::propose(&part, &edit::parse_order(&part, "move 4 before 3").expect("a move"))
        .expect("moved");
    assert_eq!(rebuilds.evaluate(&moved), cad::evaluate(&moved));
    assert!(rebuilds.held().0 > 0);
}

#[test]
fn a_choice_among_descendants_is_journaled_with_the_part_and_goes_stale_when_the_face_moves() {
    let part = carrier();
    let built = cad::evaluate(&part).expect("the carrier evaluates");
    // The hole's face is watched through the kernel, with its outline as made.
    let watch = built
        .program
        .faces
        .iter()
        .find(|w| w.reference == "3/face:top")
        .expect("the top is watched");
    assert_eq!(watch.body, cad::body_key(FeatureId(3)));
    assert_eq!((watch.frame.origin[2], watch.frame.normal), (8., [0., 0., 1.]));
    assert!((watch.region.area() - 3_200.).abs() < 1e-9);
    assert!(watch.region.contains([60., 30.]) && !watch.region.contains([90., 30.]));
    assert_eq!(watch.chosen, None);

    // A point on the top is accepted as the choice; one off it is refused.
    let chosen = edit::propose(
        &part,
        &Change::Choose {
            reference: top(),
            at_mm: Some([60., 30., 8.]),
        },
    )
    .expect("a point on the top");
    for off in [[60., 30., 9.], [90., 30., 8.]] {
        let refused = edit::propose(
            &part,
            &Change::Choose {
                reference: top(),
                at_mm: Some(off),
            },
        );
        assert!(refused.is_err(), "{off:?} is not on the top");
    }
    let built = cad::evaluate(&chosen).expect("it evaluates");
    assert_eq!(built.anchor_mm(&top()), Some([60., 30., 8.]));
    assert!(built.stale_choices.is_empty());
    let watch = built
        .program
        .faces
        .iter()
        .find(|w| w.reference == "3/face:top")
        .expect("watched");
    assert_eq!(watch.chosen, Some([60., 30., 8.]));
    // The program the kernel reads carries it, and reads back.
    let program: Program = serde_json::from_slice(&built.program.to_json()).expect("it reads");
    assert_eq!(program, built.program);

    // Journaled with the part: saved and reopened byte for byte.
    let bytes = chosen.to_json();
    let reopened = from_json(&bytes).expect("the part reads back");
    assert_eq!(reopened, chosen);
    assert_eq!(reopened.to_json(), bytes);
    // A part without a choice keeps its bytes: no `choices` field is written.
    assert!(!String::from_utf8_lossy(&part.to_json()).contains("choices"));

    // Raising the plate to 10 mm moves the top off the chosen point: the choice is stale and the
    // top's own anchor, its centre, is used again.
    let raised = edit::propose(&chosen, &edit::parse_edit(&chosen, "3/height_mm=10 mm").expect("an edit"))
        .expect("a taller plate");
    let built = cad::evaluate(&raised).expect("it evaluates");
    assert_eq!(built.stale_choices, vec![top()]);
    assert_eq!(built.anchor_mm(&top()), Some([40., 20., 10.]));

    // Cleared, it is gone; clearing it again is refused.
    let cleared = edit::propose(
        &chosen,
        &Change::Choose {
            reference: top(),
            at_mm: None,
        },
    )
    .expect("cleared");
    assert!(cleared.choices.is_empty());
    assert!(
        edit::propose(
            &cleared,
            &Change::Choose {
                reference: top(),
                at_mm: None
            }
        )
        .is_err()
    );
}
