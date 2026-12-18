//! Ailuros 03 **Bind device** through Authoring: `bench/devices.json` is the `bench-devices`
//! source family. The first binding is written whole through `Edit::Source`, lands on the undo
//! stack and in the journal, and undo and redo take it out and put it back. The reader refuses,
//! by file name, every record the binder's own rules refuse.
//!
//! The valid record is written out by hand in the form `lince_ailuros::bench::Bindings::bytes`
//! gives; each broken one changes one rule.

use lince_ailuros_project::bench_devices::{self, PATH};
use lince_ailuros_project::session::{Edit, Seed, Session};
use lince_ailuros_project::sources::Registry;
use serde_json::{Value, json};

fn record() -> Value {
    json!({
        "schema": "lince.bench-devices/1",
        "bindings": [{
            "placement": "p1", "device": "e_1", "unit": "A", "signal": "r_e_1",
            "kind": "camera", "session": 1, "retention": "nothing"
        }],
        "interfaces": [{
            "placement": "p1", "kind": "camera", "content_type": "image/jpeg",
            "max_age_ms": 100, "max_frame": [1920, 1080]
        }]
    })
}

fn bytes(value: &Value) -> Vec<u8> {
    serde_json::to_vec_pretty(value).expect("serializes")
}

#[test]
fn the_reader_keeps_the_binders_rules() {
    let devices = bench_devices::read(PATH, &bytes(&record())).expect("the binder's record reads");
    assert_eq!(devices.bindings.len(), 1);
    assert_eq!(devices.bindings[0].unit, "A");
    assert_eq!(devices.interfaces[0].max_age_ms, 100);
    // A record with no binding yet is valid: a project before its first Bind device.
    let empty = json!({ "schema": "lince.bench-devices/1", "bindings": [] });
    assert!(bench_devices::read(PATH, &bytes(&empty)).is_ok());

    let broken: Vec<(&str, Box<dyn Fn(&mut Value)>)> = vec![
        ("schema", Box::new(|v: &mut Value| v["schema"] = "lince.bench-devices/2".into())),
        ("unknown field", Box::new(|v: &mut Value| v["token"] = "secret".into())),
        ("blank unit", Box::new(|v: &mut Value| v["bindings"][0]["unit"] = " ".into())),
        ("session 0", Box::new(|v: &mut Value| v["bindings"][0]["session"] = 0.into())),
        ("scalar kind", Box::new(|v: &mut Value| v["bindings"][0]["kind"] = "scalar".into())),
        (
            "retention",
            Box::new(|v: &mut Value| v["bindings"][0]["retention"] = "everything".into()),
        ),
        (
            "placement twice",
            Box::new(|v: &mut Value| {
                let first = v["bindings"][0].clone();
                let mut second = first.clone();
                second["device"] = "e_2".into();
                v["bindings"] = json!([first, second]);
            }),
        ),
        (
            "device twice",
            Box::new(|v: &mut Value| {
                let first = v["bindings"][0].clone();
                let mut second = first.clone();
                second["placement"] = "p2".into();
                v["bindings"] = json!([first, second]);
                let mut interface = v["interfaces"][0].clone();
                interface["placement"] = "p2".into();
                v["interfaces"].as_array_mut().expect("a list").push(interface);
            }),
        ),
        ("no interface", Box::new(|v: &mut Value| v["interfaces"] = json!([]))),
        ("zero age", Box::new(|v: &mut Value| v["interfaces"][0]["max_age_ms"] = 0.into())),
        ("no frame", Box::new(|v: &mut Value| v["interfaces"][0]["max_frame"] = json!([0, 1080]))),
        (
            "interface twice",
            Box::new(|v: &mut Value| {
                let interface = v["interfaces"][0].clone();
                v["interfaces"].as_array_mut().expect("a list").push(interface);
            }),
        ),
    ];
    for (rule, change) in broken {
        let mut value = record();
        change(&mut value);
        let why = bench_devices::read(PATH, &bytes(&value))
            .expect_err(rule)
            .to_string();
        assert!(why.contains(PATH), "{rule}: the refusal names the file: {why}");
    }
}

#[test]
fn the_first_binding_goes_through_a_source_edit_and_undoes() {
    let registry = Registry::standard();
    assert_eq!(registry.family_of(PATH), Some("bench-devices"));

    let (mut session, _) = Session::new_project("Head", Seed::Protoboard).expect("a project");
    assert!(
        session.has("editor.bench-devices"),
        "the family's editor is offered"
    );
    assert_eq!(session.bytes_of(PATH), None, "nothing is bound yet");

    let first = bytes(&record());
    let preview = session
        .preview(&Edit::Source {
            path: PATH.to_owned(),
            bytes: first.clone(),
        })
        .expect("the first binding previews");
    assert_eq!(preview.sources, vec![PATH.to_owned()]);
    session.apply(preview).expect("the first binding applies");
    assert_eq!(session.bytes_of(PATH), Some(first.as_slice()));
    assert_eq!(
        session.journal_sources().expect("the journal reads").get(PATH),
        Some(&first),
        "the binding is in the journal with the edit"
    );

    session.undo().expect("the binding undoes");
    assert_eq!(session.bytes_of(PATH), None, "undo takes the binding out");
    assert!(
        !session.journal_sources().expect("the journal reads").contains_key(PATH),
        "and out of the journal"
    );
    session.redo().expect("the binding redoes");
    assert_eq!(session.bytes_of(PATH), Some(first.as_slice()));

    // A record the binder would refuse is refused before anything is staged.
    let mut broken = record();
    broken["bindings"][0]["session"] = 0.into();
    let refused = session.preview(&Edit::Source {
        path: PATH.to_owned(),
        bytes: bytes(&broken),
    });
    assert!(refused.is_err(), "a session 0 binding is refused");
    assert_eq!(session.bytes_of(PATH), Some(first.as_slice()));
}
