//! Ailuros 14 through Authoring: `firmware/<folder>/installation.json` and `enrollment.json` are
//! source families of their own, read by the rules of
//! `lince_ailuros::firmware::origin::ProjectRecord::read`, and a record never enables anything.
//! The records are the ones that module's own test writes; each broken copy changes one thing,
//! and every refusal names the file.

use lince_ailuros_project::firmware_records::{read_enrollment, read_installation};
use serde_json::{Value, json};

const INSTALLATION: &str = "firmware/head/installation.json";
const ENROLLMENT: &str = "firmware/head/enrollment.json";

fn installation() -> Value {
    json!({
        "schema": "ailuros.firmware-installation/1",
        "project": "project-1",
        "placement": "slot-1",
        "folder": "head",
        "revision": "rev-1",
        "board_revision": { "label": "head-c3 r2", "sha384": "cd".repeat(48) },
        "artifact_fingerprint": "f1",
        "chip": "esp32c3",
        "device_mac": "aa:bb",
        "images": [[0, "ab".repeat(48)], [65536, "ef".repeat(48)]],
        "started": "app_main started",
        "authorized": "probed",
        "evidence": "written",
        "at": "t"
    })
}

fn enrollment() -> Value {
    json!({
        "schema": "ailuros.firmware-enrollment/1",
        "project": "project-1",
        "placement": "slot-1",
        "folder": "head",
        "revision": "rev-1",
        "board_revision": { "label": "head-c3 r2", "sha384": "cd".repeat(48) },
        "device_uid": "e_a",
        "device_revision": 3,
        "public_key": "pk",
        "authorized": "this Cell",
        "evidence": "saved",
        "at": "t"
    })
}

fn bytes(value: &Value) -> Vec<u8> {
    serde_json::to_vec_pretty(value).expect("JSON")
}

/// Refused at `path`, naming it, with `why` in the reason.
fn refused(result: Result<(), lince_ailuros_project::Error>, path: &str, why: &str) {
    let text = result.expect_err("refused").to_string();
    assert!(
        text.contains(path) && text.contains(why),
        "{path}: expected {why:?} in {text}"
    );
}

#[test]
fn an_installation_record_reads_and_enables_nothing() {
    let record = read_installation(INSTALLATION, &bytes(&installation())).expect("it reads");
    assert_eq!(record.folder, "head");
    assert_eq!(record.revision.as_deref(), Some("rev-1"));
    assert_eq!(record.images.len(), 2);
    assert_eq!(record.images[1].0, 65536);
    assert_eq!(
        record.board_revision.map(|board| board.label),
        Some("head-c3 r2".to_owned())
    );
    // A folder exported before any save, on no bound board revision, that was not seen to start.
    let mut exported_before_saving = installation();
    exported_before_saving["revision"] = Value::Null;
    exported_before_saving["board_revision"] = Value::Null;
    exported_before_saving["images"] = json!([]);
    exported_before_saving["started"] = Value::Null;
    assert_eq!(
        read_installation(INSTALLATION, &bytes(&exported_before_saving))
            .expect("a folder exported before any save reads")
            .revision,
        None
    );

    let broken: [(Box<dyn Fn(&mut Value)>, &str); 11] = [
        (
            Box::new(|v: &mut Value| v["images"][0][1] = "AB".repeat(48).into()),
            "SHA-384",
        ),
        (
            Box::new(|v: &mut Value| v["board_revision"]["sha384"] = "cd".into()),
            "SHA-384",
        ),
        (
            Box::new(|v: &mut Value| v["board_revision"]["note"] = "x".into()),
            "unknown field",
        ),
        (
            Box::new(|v: &mut Value| v["images"] = json!([])),
            "names no image",
        ),
        (Box::new(|v: &mut Value| v["enabled"] = true.into()), "enables nothing"),
        (Box::new(|v: &mut Value| v["grant"] = "flash".into()), "enables nothing"),
        (Box::new(|v: &mut Value| v["token"] = "t".into()), "enables nothing"),
        (Box::new(|v: &mut Value| v["password"] = "p".into()), "enables nothing"),
        (Box::new(|v: &mut Value| v["note"] = "x".into()), "unknown field"),
        (Box::new(|v: &mut Value| v["folder"] = "other".into()), "folder"),
        (
            Box::new(|v: &mut Value| v["schema"] = "ailuros.firmware-enrollment/1".into()),
            "schema",
        ),
    ];
    for (change, why) in broken {
        let mut value = installation();
        change(&mut value);
        refused(
            read_installation(INSTALLATION, &bytes(&value)).map(|_| ()),
            INSTALLATION,
            why,
        );
    }
    // Only one folder deep, in its own folder.
    for path in [
        "firmware/installation.json",
        "firmware/a/head/installation.json",
    ] {
        refused(
            read_installation(path, &bytes(&installation())).map(|_| ()),
            path,
            "firmware/<folder>/installation.json",
        );
    }
    // No larger than a record may be.
    let mut large = installation();
    large["evidence"] = "x".repeat(64 * 1024).into();
    refused(
        read_installation(INSTALLATION, &bytes(&large)).map(|_| ()),
        INSTALLATION,
        "larger",
    );
}

#[test]
fn an_enrollment_record_names_a_public_key_and_never_a_private_one() {
    let record = read_enrollment(ENROLLMENT, &bytes(&enrollment())).expect("it reads");
    assert_eq!(record.device_uid, "e_a");
    assert_eq!(record.device_revision, 3);

    let mut value = enrollment();
    value["private_key"] = "k".into();
    refused(
        read_enrollment(ENROLLMENT, &bytes(&value)).map(|_| ()),
        ENROLLMENT,
        "enables nothing",
    );
    let mut value = enrollment();
    value["public_key"] = "-----BEGIN PRIVATE KEY-----".into();
    refused(
        read_enrollment(ENROLLMENT, &bytes(&value)).map(|_| ()),
        ENROLLMENT,
        "private key",
    );
    let mut value = enrollment();
    value["board_revision"]["sha384"] = "CD".repeat(48).into();
    refused(
        read_enrollment(ENROLLMENT, &bytes(&value)).map(|_| ()),
        ENROLLMENT,
        "SHA-384",
    );
    let mut value = enrollment();
    value["device_revision"] = "three".into();
    refused(
        read_enrollment(ENROLLMENT, &bytes(&value)).map(|_| ()),
        ENROLLMENT,
        "does not read",
    );
}
