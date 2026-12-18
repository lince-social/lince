//! Ailuros 03 **Bind device** through Authoring: `bench/devices.json` is the `bench-devices`
//! source family. The first binding is written whole through `Edit::Source`, lands on the undo
//! stack and in the journal, and undo and redo take it out and put it back. The reader refuses,
//! by file name, every record the binder's own rules refuse.
//!
//! The valid records, one of each schema, are written out by hand in the form
//! `lince_ailuros::bench::Bindings::bytes` gives; each broken one changes one rule.

use lince_ailuros_project::bench_devices::{self, Kind, PATH, Profile};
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
        ("schema", Box::new(|v: &mut Value| v["schema"] = "lince.bench-devices/3".into())),
        (
            "profile in schema 1",
            Box::new(|v: &mut Value| v["bindings"][0]["profile"] = "esp32c3".into()),
        ),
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

/// A schema 2 record as the binder writes it: a USB camera of the Workspace computer at `cam`, an
/// ESP32-C3 scalar head at `head`, each with the interface `Interface::expected` states.
fn record_2() -> Value {
    json!({
        "schema": "lince.bench-devices/2",
        "bindings": [
            {
                "placement": "cam", "profile": "usb-camera", "camera": "USB Camera", "unit": "A",
                "kind": "camera", "session": 1, "retention": "nothing"
            },
            {
                "placement": "head", "profile": "esp32c3", "device": "e_1", "signal": "r_e_1",
                "unit": "T", "kind": "scalar", "session": 1, "retention": "nothing"
            }
        ],
        "interfaces": [
            {
                "placement": "cam", "kind": "camera", "content_type": "image/jpeg",
                "max_age_ms": 100, "max_frame": [1920, 1080]
            },
            {
                "placement": "head", "kind": "scalar", "content_type": "text/decimal",
                "max_age_ms": 2000
            }
        ]
    })
}

#[test]
fn a_schema_1_record_still_reads_as_the_camera_board() {
    let devices = bench_devices::read(PATH, &bytes(&record())).expect("the /1 record reads");
    let binding = &devices.bindings[0];
    assert_eq!(binding.profile, Profile::GoouuuEsp32S3Cam, "no profile means goouuu");
    assert_eq!(binding.kind, Kind::Camera);
    assert_eq!(binding.device.as_deref(), Some("e_1"));
    assert_eq!(binding.signal.as_deref(), Some("r_e_1"));
    assert_eq!(binding.camera, None);
    assert_eq!(devices.interfaces[0].max_frame, Some([1920, 1080]));
}

#[test]
fn schema_2_bindings_follow_their_profile() {
    let devices = bench_devices::read(PATH, &bytes(&record_2())).expect("the /2 record reads");
    let [cam, head] = devices.bindings.as_slice() else {
        panic!("two bindings: {:?}", devices.bindings);
    };
    assert_eq!(cam.profile, Profile::UsbCamera);
    assert_eq!(cam.camera.as_deref(), Some("USB Camera"));
    assert_eq!((cam.device.as_deref(), cam.signal.as_deref()), (None, None));
    assert_eq!(head.profile, Profile::Esp32C3);
    assert_eq!(head.kind, Kind::Scalar);
    assert_eq!(head.device.as_deref(), Some("e_1"));
    assert_eq!(devices.interfaces[1].max_frame, None, "a scalar states no frame");

    // Every profile reads with the kind and sources it observes through.
    for (profile, kind, camera) in [
        ("usb-camera", "camera", true),
        ("esp32c3", "scalar", false),
        ("esp32s3", "scalar", false),
        ("goouuu-esp32s3-cam-v1.5", "camera", false),
    ] {
        let mut value = record_2();
        let mut one = json!({
            "placement": "p", "profile": profile, "unit": "U", "kind": kind, "session": 1
        });
        if camera {
            one["camera"] = "Camera".into();
        } else {
            one["device"] = "e_9".into();
            one["signal"] = "r_e_9".into();
        }
        let mut interface = if kind == "camera" {
            value["interfaces"][0].clone()
        } else {
            value["interfaces"][1].clone()
        };
        interface["placement"] = "p".into();
        value["bindings"].as_array_mut().expect("a list").push(one);
        value["interfaces"].as_array_mut().expect("a list").push(interface);
        bench_devices::read(PATH, &bytes(&value)).unwrap_or_else(|e| panic!("{profile}: {e}"));
    }

    // Two cameras of the Workspace computer name no device, so they are not compared as one.
    let mut value = record_2();
    let mut second = value["bindings"][0].clone();
    second["placement"] = "cam2".into();
    let mut interface = value["interfaces"][0].clone();
    interface["placement"] = "cam2".into();
    value["bindings"].as_array_mut().expect("a list").push(second);
    value["interfaces"].as_array_mut().expect("a list").push(interface);
    assert!(bench_devices::read(PATH, &bytes(&value)).is_ok(), "no device, no uniqueness");

    let broken: Vec<(&str, Box<dyn Fn(&mut Value)>)> = vec![
        (
            "no profile",
            Box::new(|v: &mut Value| {
                v["bindings"][1].as_object_mut().expect("a binding").remove("profile");
            }),
        ),
        (
            "unknown profile",
            Box::new(|v: &mut Value| v["bindings"][1]["profile"] = "esp8266".into()),
        ),
        (
            "camera with a device",
            Box::new(|v: &mut Value| v["bindings"][0]["device"] = "e_2".into()),
        ),
        (
            "camera with no camera",
            Box::new(|v: &mut Value| {
                v["bindings"][0].as_object_mut().expect("a binding").remove("camera");
            }),
        ),
        ("blank camera", Box::new(|v: &mut Value| v["bindings"][0]["camera"] = " ".into())),
        (
            "controller with a camera",
            Box::new(|v: &mut Value| v["bindings"][1]["camera"] = "C".into()),
        ),
        (
            "controller with no signal",
            Box::new(|v: &mut Value| {
                v["bindings"][1].as_object_mut().expect("a binding").remove("signal");
            }),
        ),
        (
            "kind against the profile",
            Box::new(|v: &mut Value| {
                v["bindings"][1]["profile"] = "goouuu-esp32s3-cam-v1.5".into();
            }),
        ),
        (
            "camera with no frame",
            Box::new(|v: &mut Value| {
                v["interfaces"][0].as_object_mut().expect("an interface").remove("max_frame");
            }),
        ),
        (
            "scalar with a frame",
            Box::new(|v: &mut Value| v["interfaces"][1]["max_frame"] = json!([320, 240])),
        ),
        (
            "zero frame",
            Box::new(|v: &mut Value| v["interfaces"][0]["max_frame"] = json!([1920, 0])),
        ),
        (
            "device twice",
            Box::new(|v: &mut Value| {
                let mut second = v["bindings"][1].clone();
                second["placement"] = "head2".into();
                let mut interface = v["interfaces"][1].clone();
                interface["placement"] = "head2".into();
                v["bindings"].as_array_mut().expect("a list").push(second);
                v["interfaces"].as_array_mut().expect("a list").push(interface);
            }),
        ),
    ];
    for (rule, change) in broken {
        let mut value = record_2();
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

/// 09 line 45: replacing the physical unit in a placement owes new installation evidence; the
/// same unit, or a first binding, owes none.
#[test]
fn a_replaced_unit_is_named_with_its_placement() {
    use lince_ailuros_project::parts::replaced_units;
    let before = bench_devices::read(PATH, &bytes(&record())).unwrap();
    assert!(replaced_units(&before, &before).is_empty());
    let mut swapped = record();
    swapped["bindings"][0]["unit"] = "B".into();
    let after = bench_devices::read(PATH, &bytes(&swapped)).unwrap();
    assert_eq!(
        replaced_units(&before, &after),
        [("p1".to_owned(), "A".to_owned(), "B".to_owned())]
    );
    let empty = json!({ "schema": "lince.bench-devices/1", "bindings": [] });
    let none = bench_devices::read(PATH, &bytes(&empty)).unwrap();
    assert!(replaced_units(&none, &before).is_empty(), "a first binding is no replacement");
}
