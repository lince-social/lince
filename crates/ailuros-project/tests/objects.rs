//! The text form of a reference: what it spells, what it refuses and what it never loses.
//!
//! `ObjectRef` has no `serde` derive and must not gain one. Its scene ids are `lince-scene`
//! newtypes whose on-disk encoding is hand-written in `lince-journal` as a compatibility
//! contract, and a derived reader would admit the empty component and the nil id
//! [`ObjectRef::new`] refuses. So the form is written out, and these tests hold it to the three
//! things that makes it worth having: it round-trips every reachable value, a separator inside a
//! key component survives it, and every malformed line is refused by the name of the field that
//! failed.

use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::{Error, ProjectId};
use lince_scene::Pid;
use lince_scene::ids::{RevisionId as SceneRevisionId, SlotId};

/// The project every reference below belongs to.
fn project() -> ProjectId {
    ProjectId("ailuros-divider".to_string())
}

/// A reference with no occurrence path on the given key.
fn reference(discipline: Discipline, key: ObjectKey) -> ObjectRef {
    ObjectRef::new(project(), Vec::new(), discipline, key).expect("every component is an identity")
}

/// The reference `text` spells, or a panic naming the refusal.
fn read(text: &str) -> ObjectRef {
    ObjectRef::from_text(text).unwrap_or_else(|why| panic!("{text:?} was refused: {why}"))
}

/// The refusal `from_text` answers `text` with, or a panic naming what it accepted instead.
fn refusal(text: &str) -> String {
    match ObjectRef::from_text(text) {
        Err(Error::Refused(why)) => why,
        other => panic!("{text:?} was not refused: {other:?}"),
    }
}

/// A representative value of every one of the fourteen key variants.
fn every_key() -> Vec<(Discipline, ObjectKey)> {
    vec![
        (
            Discipline::Electronics,
            ObjectKey::SheetPin {
                sheet_path: "/9a510d2b-744a-40a6-aaeb-000000000001/".to_string(),
                symbol: "9a510d2b-744a-40a6-aaeb-000000000002".to_string(),
                pin: "2".to_string(),
            },
        ),
        (
            Discipline::Electronics,
            ObjectKey::BoardPad {
                board: "divider.kicad_pcb".to_string(),
                footprint: "9a510d2b-744a-40a6-aaeb-000000000003".to_string(),
                pad: "A1".to_string(),
            },
        ),
        (
            Discipline::Bench,
            ObjectKey::Contact {
                hole: "e14".to_string(),
            },
        ),
        (
            Discipline::Assembly,
            ObjectKey::Definition(SceneRevisionId::generate()),
        ),
        (
            Discipline::Assembly,
            ObjectKey::Placement(SlotId::generate()),
        ),
        (
            Discipline::Evidence,
            ObjectKey::Unit {
                serial: "pod-0007".to_string(),
            },
        ),
        (
            Discipline::Assembly,
            ObjectKey::Port {
                occurrence: "head-test".to_string(),
                port: "sense".to_string(),
            },
        ),
        (
            Discipline::Experiments,
            ObjectKey::Source {
                path: "experiments/divider.cir".to_string(),
            },
        ),
        (
            Discipline::Experiments,
            ObjectKey::Experiment {
                id: "divider-op".to_string(),
            },
        ),
        (
            Discipline::Evidence,
            ObjectKey::Result {
                experiment: "divider-op".to_string(),
                digest: "0123456789abcdef".to_string(),
            },
        ),
        (
            Discipline::Requirements,
            ObjectKey::Dependency {
                id: "ngspice".to_string(),
            },
        ),
        (
            Discipline::Requirements,
            ObjectKey::Criterion {
                requirement: "R0120".to_string(),
                criterion: "a".to_string(),
            },
        ),
        (
            Discipline::Bench,
            ObjectKey::Conductor {
                part: "W1".to_string(),
            },
        ),
        (
            Discipline::Electronics,
            ObjectKey::Copper {
                board: "electronics/divider.kicad_pcb".to_string(),
                uuid: "5a1f3c2e-0d4b-4c8e-9f7a-2b6d1e0c3a49".to_string(),
            },
        ),
    ]
}

#[test]
fn every_key_variant_round_trips() {
    let keys = every_key();
    assert_eq!(keys.len(), 14, "all fourteen variants are represented");
    for (discipline, key) in keys {
        let object = reference(discipline, key);
        let text = object.to_text();
        assert_eq!(read(&text), object, "{text}");
        assert_eq!(
            read(&text).key.kind(),
            object.key.kind(),
            "the kind is carried, not inferred"
        );
        assert!(
            text.starts_with("ref1|"),
            "the version marker leads every line: {text}"
        );
        assert!(!text.contains('\n'), "a reference is one line: {text}");
    }
}

#[test]
fn an_occurrence_path_of_zero_one_and_several_slots_round_trips() {
    for depth in [0, 1, 2, 5] {
        let occurrence: Vec<SlotId> = (0..depth).map(|_| SlotId::generate()).collect();
        let object = ObjectRef::new(
            project(),
            occurrence.clone(),
            Discipline::Assembly,
            ObjectKey::Port {
                occurrence: "head-test".to_string(),
                port: "sense".to_string(),
            },
        )
        .expect("a port is an identity");
        let read_back = read(&object.to_text());
        assert_eq!(read_back, object);
        assert_eq!(
            read_back.occurrence, occurrence,
            "the slots keep their order, outermost first"
        );
    }
}

#[test]
fn a_path_holding_the_separator_the_escape_a_space_and_a_non_ascii_character_survives() {
    let path = "experiments/a|b %c déjà vu.cir";
    let object = reference(
        Discipline::Experiments,
        ObjectKey::Source {
            path: path.to_string(),
        },
    );
    let text = object.to_text();
    assert!(
        !text.contains("a|b"),
        "the separator inside the path is escaped: {text}"
    );
    assert!(text.contains("a%7Cb"), "{text}");
    assert!(
        text.contains("%25c"),
        "the escape itself is escaped: {text}"
    );
    assert!(text.contains("déjà vu"), "nothing else is escaped: {text}");
    assert_eq!(read(&text).path(), Some(path), "byte for byte");
    assert_eq!(read(&text), object);
}

#[test]
fn the_worked_example_of_the_documentation_reads_back() {
    let object = read("ref1|ailuros-divider||experiments|source|experiments/a%7Cb.cir");
    assert_eq!(object.project, project());
    assert!(object.occurrence.is_empty());
    assert_eq!(object.discipline, Discipline::Experiments);
    assert_eq!(object.path(), Some("experiments/a|b.cir"));
}

#[test]
fn an_empty_component_is_refused_by_its_field_name() {
    let empty_path = refusal("ref1|ailuros-divider||experiments|source|");
    assert!(empty_path.contains("path"), "{empty_path}");

    let empty_pin = refusal("ref1|ailuros-divider||electronics|sheet-pin|/a/|sym|");
    assert!(empty_pin.contains("pin"), "{empty_pin}");

    let empty_project = refusal("ref1|||experiments|source|experiments/divider.cir");
    assert!(empty_project.contains("project"), "{empty_project}");
}

#[test]
fn a_nil_scene_id_is_refused_wherever_it_stands() {
    let nil = SlotId::NIL.to_string();
    let key = refusal(&format!("ref1|ailuros-divider||assembly|placement|{nil}"));
    assert!(key.contains("placement"), "{key}");

    let path = refusal(&format!(
        "ref1|ailuros-divider|{nil}|experiments|source|experiments/divider.cir"
    ));
    assert!(path.contains("occurrence slot 0"), "{path}");
}

#[test]
fn an_unknown_discipline_an_unknown_kind_and_an_unknown_version_are_each_named() {
    let discipline = refusal("ref1|ailuros-divider||astrology|source|a.cir");
    assert!(discipline.contains("astrology"), "{discipline}");

    let kind = refusal("ref1|ailuros-divider||experiments|label|Vout");
    assert!(kind.contains("label"), "{kind}");

    let version = refusal("ref2|ailuros-divider||experiments|source|a.cir");
    assert!(version.contains("ref2"), "{version}");
    assert!(
        version.contains("ref1"),
        "the refusal says what it does read: {version}"
    );
}

#[test]
fn a_truncated_line_and_a_line_with_too_many_fields_are_both_refused() {
    let truncated = refusal("ref1|ailuros-divider||experiments");
    assert!(truncated.contains("4 of those five"), "{truncated}");

    let empty = refusal("");
    assert!(empty.contains("leading fields"), "{empty}");

    let surplus = refusal("ref1|ailuros-divider||experiments|source|a.cir|b.cir");
    assert!(surplus.contains("key fields path"), "{surplus}");
    assert!(surplus.contains("carries 2"), "{surplus}");

    let short_key = refusal("ref1|ailuros-divider||electronics|sheet-pin|/a/|sym");
    assert!(
        short_key.contains("key fields sheet_path, symbol, pin"),
        "{short_key}"
    );
    assert!(short_key.contains("carries 2"), "{short_key}");
}

#[test]
fn a_malformed_escape_and_a_malformed_scene_id_are_refused_by_field() {
    let half = refusal("ref1|ailuros-divider||experiments|source|a%7");
    assert!(half.contains("path"), "{half}");

    let not_hex = refusal("ref1|ailuros-divider||experiments|source|a%zz");
    assert!(not_hex.contains("path"), "{not_hex}");

    let short_id = refusal("ref1|ailuros-divider||assembly|placement|0199-0000");
    assert!(short_id.contains("placement"), "{short_id}");

    let upper = SlotId(Pid::from_parts(0x0123_4567_89ab, 0xfff, u64::MAX))
        .to_string()
        .to_uppercase();
    let recased = refusal(&format!("ref1|ailuros-divider||assembly|placement|{upper}"));
    assert!(
        recased.contains("placement"),
        "one identity has one spelling: {recased}"
    );
}

#[test]
fn a_scene_id_keeps_every_one_of_its_bits() {
    let id = SlotId(Pid::from_parts(0x0123_4567_89ab, 0xfff, u64::MAX));
    let object = reference(Discipline::Assembly, ObjectKey::Placement(id));
    assert_eq!(read(&object.to_text()), object);
    match read(&object.to_text()).key {
        ObjectKey::Placement(slot) => assert_eq!(slot, id, "all 128 bits survive"),
        other => panic!("a placement read back as {other}"),
    }
}

#[test]
fn display_and_from_str_agree_with_to_text_and_from_text() {
    for (discipline, key) in every_key() {
        let object = reference(discipline, key);
        assert_eq!(object.to_string(), object.to_text());
        assert_eq!(
            object.to_string().parse::<ObjectRef>().expect("it parses"),
            ObjectRef::from_text(&object.to_text()).expect("it reads")
        );
        assert_eq!(
            object.to_string().parse::<ObjectRef>().expect("it parses"),
            object
        );
    }
    assert!("nonsense".parse::<ObjectRef>().is_err());
}

#[test]
fn the_derived_ordering_is_unchanged_by_the_round_trip() {
    let mut objects: Vec<ObjectRef> = every_key()
        .into_iter()
        .map(|(discipline, key)| reference(discipline, key))
        .collect();
    objects.push(
        ObjectRef::new(
            project(),
            vec![SlotId::generate()],
            Discipline::Assembly,
            ObjectKey::Port {
                occurrence: "head-test".to_string(),
                port: "sense".to_string(),
            },
        )
        .expect("a port is an identity"),
    );
    objects.sort();

    let mut round_tripped: Vec<ObjectRef> = objects.iter().map(|o| read(&o.to_text())).collect();
    round_tripped.sort();
    assert_eq!(
        round_tripped, objects,
        "the display order of a selection does not depend on having been saved"
    );
}
