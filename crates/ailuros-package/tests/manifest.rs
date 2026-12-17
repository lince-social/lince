//! Shape of the published manifest schema, and the checks the typed reader adds on top of it.

use lince_ailuros_package::manifest::{FORMAT, VERSION, probe_version};
use lince_ailuros_package::{Error, FileEntry, MANIFEST_SCHEMA, Manifest, PackagePath, Role};
use serde_json::Value;

/// A digest shaped the way the schema demands, distinguished by its first character.
fn digest(seed: char) -> String {
    let mut text = String::from(seed);
    text.push_str(&"0".repeat(63));
    text
}

/// One well-formed manifest, as text.
fn manifest_text(files: &str, entry: &str) -> String {
    format!(
        r#"{{"entry": "{entry}", "files": [{files}], "format": "ailuros",
           "project": "ailuros-divider", "revision": "card-2", "version": 1}}"#
    )
}

/// One well-formed source entry, as text.
fn source_text(path: &str) -> String {
    format!(
        r#"{{"path": "{path}", "role": "source", "sha256": "{}"}}"#,
        digest('a')
    )
}

#[test]
fn schema_parses_as_json() {
    let schema: Value = serde_json::from_str(MANIFEST_SCHEMA).expect("the schema parses");
    assert_eq!(
        schema["$schema"],
        Value::from("https://json-schema.org/draft/2020-12/schema")
    );
    assert_eq!(schema["type"], Value::from("object"));
    assert_eq!(schema["additionalProperties"], Value::from(false));
}

#[test]
fn schema_requires_the_six_manifest_fields() {
    let schema: Value = serde_json::from_str(MANIFEST_SCHEMA).expect("the schema parses");
    let required: Vec<&str> = schema["required"]
        .as_array()
        .expect("required is an array")
        .iter()
        .map(|value| value.as_str().expect("required names are strings"))
        .collect();
    assert_eq!(
        required,
        ["format", "version", "project", "revision", "entry", "files"]
    );
    assert_eq!(schema["properties"]["format"]["const"], Value::from(FORMAT));
    assert_eq!(
        schema["properties"]["version"]["const"],
        Value::from(VERSION)
    );
    assert_eq!(schema["properties"]["files"]["minItems"], Value::from(1));
}

#[test]
fn schema_file_entry_requires_path_role_and_digest() {
    let schema: Value = serde_json::from_str(MANIFEST_SCHEMA).expect("the schema parses");
    let file = &schema["$defs"]["file"];
    let required: Vec<&str> = file["required"]
        .as_array()
        .expect("required is an array")
        .iter()
        .map(|value| value.as_str().expect("required names are strings"))
        .collect();
    assert_eq!(required, ["path", "role", "sha256"]);
    assert_eq!(file["additionalProperties"], Value::from(false));
    assert_eq!(
        file["properties"]["sha256"]["pattern"],
        Value::from("^[a-f0-9]{64}$")
    );
    assert_eq!(file["properties"]["inputs"]["uniqueItems"], Value::from(true));
}

#[test]
fn schema_role_enum_names_the_four_roles() {
    let schema: Value = serde_json::from_str(MANIFEST_SCHEMA).expect("the schema parses");
    let roles: Vec<&str> = schema["$defs"]["file"]["properties"]["role"]["enum"]
        .as_array()
        .expect("role is an enum")
        .iter()
        .map(|value| value.as_str().expect("role names are strings"))
        .collect();
    assert_eq!(roles, ["source", "reference", "evidence", "derived"]);
    for (role, name) in [
        (Role::Source, "source"),
        (Role::Reference, "reference"),
        (Role::Evidence, "evidence"),
        (Role::Derived, "derived"),
    ] {
        assert_eq!(role.as_str(), name);
        assert!(roles.contains(&name));
    }
}

#[test]
fn schema_derived_entries_require_inputs_and_producer() {
    let schema: Value = serde_json::from_str(MANIFEST_SCHEMA).expect("the schema parses");
    let file = &schema["$defs"]["file"];
    assert_eq!(file["if"]["properties"]["role"]["const"], Value::from("derived"));
    let then: Vec<&str> = file["then"]["required"]
        .as_array()
        .expect("then requires fields")
        .iter()
        .map(|value| value.as_str().expect("required names are strings"))
        .collect();
    assert_eq!(then, ["inputs", "producer"]);
}

#[test]
fn reader_enforces_the_derived_condition() {
    let derived = format!(
        r#"{{"path": "evidence/op.csv", "role": "derived", "sha256": "{}"}}"#,
        digest('b')
    );
    let text = manifest_text(
        &format!("{}, {derived}", source_text("electronics/divider.kicad_pro")),
        "electronics/divider.kicad_pro",
    );
    assert_eq!(
        Manifest::from_json(text.as_bytes()),
        Err(Error::RoleFields("evidence/op.csv".to_owned()))
    );
}

#[test]
fn reader_refuses_role_fields_on_a_source() {
    let source = format!(
        r#"{{"path": "a.txt", "role": "source", "sha256": "{}", "producer": "x"}}"#,
        digest('a')
    );
    let text = manifest_text(&source, "a.txt");
    assert_eq!(
        Manifest::from_json(text.as_bytes()),
        Err(Error::RoleFields("a.txt".to_owned()))
    );
}

#[test]
fn reader_refuses_a_missing_required_field() {
    let text =
        r#"{"files": [], "format": "ailuros", "project": "p", "revision": "r", "version": 1}"#;
    assert!(matches!(
        Manifest::from_json(text.as_bytes()),
        Err(Error::MalformedManifest(_))
    ));
}

#[test]
fn reader_refuses_an_unknown_field() {
    let text = format!(
        r#"{{"entry": "a.txt", "extra": 1, "files": [{}], "format": "ailuros",
            "project": "p", "revision": "r", "version": 1}}"#,
        source_text("a.txt")
    );
    assert!(matches!(
        Manifest::from_json(text.as_bytes()),
        Err(Error::MalformedManifest(_))
    ));
}

#[test]
fn reader_refuses_a_foreign_format_and_version() {
    let files = source_text("a.txt");
    let foreign = format!(
        r#"{{"entry": "a.txt", "files": [{files}], "format": "other",
            "project": "p", "revision": "r", "version": 1}}"#
    );
    assert_eq!(
        Manifest::from_json(foreign.as_bytes()),
        Err(Error::UnsupportedFormat)
    );
    let later = format!(
        r#"{{"entry": "a.txt", "files": [{files}], "format": "ailuros",
            "project": "p", "revision": "r", "version": 2}}"#
    );
    assert_eq!(
        Manifest::from_json(later.as_bytes()),
        Err(Error::UnsupportedVersion(2))
    );
    assert_eq!(probe_version(later.as_bytes()), Ok(2));
}

#[test]
fn reader_refuses_a_malformed_digest() {
    let entry = r#"{"path": "a.txt", "role": "source", "sha256": "ABC"}"#;
    let text = manifest_text(entry, "a.txt");
    assert!(matches!(
        Manifest::from_json(text.as_bytes()),
        Err(Error::MalformedManifest(_))
    ));
    let uppercase = format!(
        r#"{{"path": "a.txt", "role": "source", "sha256": "{}"}}"#,
        "A".repeat(64)
    );
    let text = manifest_text(&uppercase, "a.txt");
    assert!(matches!(
        Manifest::from_json(text.as_bytes()),
        Err(Error::MalformedManifest(_))
    ));
}

#[test]
fn published_manifest_sorts_every_key_and_ends_with_a_newline() {
    // The derived entry sorts first, so the key order of one file object is visible in the text.
    let path = PackagePath::new("mechanical/plate.json").expect("a usable path");
    let derived = PackagePath::new("evidence/op.csv").expect("a usable path");
    let manifest = Manifest::new(
        "ailuros-divider".to_owned(),
        "study-3".to_owned(),
        path.clone(),
        vec![
            FileEntry::derived(
                derived,
                digest('b'),
                vec![path.clone()],
                "ngspice-45".to_owned(),
            ),
            FileEntry::plain(path, Role::Source, digest('a')),
        ],
    );
    let text = manifest.to_json().expect("the manifest serializes");
    assert!(text.ends_with("}\n"));
    let keys: Vec<&str> = text
        .lines()
        .filter_map(|line| line.trim().strip_prefix('"'))
        .filter_map(|line| line.split('"').next())
        .collect();
    assert_eq!(keys.first(), Some(&"entry"));
    assert!(
        text.find("\"format\"") < text.find("\"project\""),
        "top level keys are sorted: {text}"
    );
    assert!(
        text.find("\"inputs\"") < text.find("\"path\""),
        "file entry keys are sorted: {text}"
    );
    assert!(
        text.find("\"producer\"") < text.find("\"role\""),
        "file entry keys are sorted: {text}"
    );
    let round_trip = Manifest::from_json(text.as_bytes()).expect("the manifest reads back");
    assert_eq!(round_trip, manifest);
    assert_eq!(round_trip.to_json().expect("it serializes again"), text);
}
