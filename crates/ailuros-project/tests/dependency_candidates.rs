//! Synthetic format-version 1 output. No Cargo installation, job, network or disk registry.
use lince_ailuros_package::Role;
use lince_ailuros_project::{
    dependencies::{
        cargo::{self, Graph},
        discovery::Catalog,
    },
    session::{Seed, Session},
};
use serde_json::json;

const ROOT: &str = "firmware/head/Cargo.toml";
const TARGET: &str = "riscv32imc-unknown-none-elf";

fn project() -> Session {
    let mut s = Session::new_project("Review graph", Seed::Sheet).unwrap().0;
    for (file, text) in [
        (ROOT, "[package]\nname=\"head\""),
        ("firmware/head/Cargo.lock", "version = 4"),
        ("firmware/head/src/main.rs", "fn main(){}"),
    ] {
        s.stage_source(file, text.as_bytes().to_owned(), Role::Source)
            .unwrap();
    }
    s
}
fn raw(directory: &str, feature: &str) -> serde_json::Value {
    json!({"version":1,"workspace_root":directory,"workspace_members":["Opaque root ID"],
    "packages":[
        {"id":"Opaque root ID","name":"head","version":"1.0.0","manifest_path":format!("{directory}/Cargo.toml")},
        {"id":"Opaque dependency ID","name":"relay","version":"2.3.4","source":"registry+https://private:key@example.invalid/catalogue","license":"MIT OR Apache-2.0","manifest_path":"/tmp/member/Cargo.toml"}
    ],"resolve":{"nodes":[
        {"id":"Opaque root ID","features":["default"],"deps":[{"pkg":"Opaque dependency ID"}]},
        {"id":"Opaque dependency ID","features":[feature],"deps":[{"pkg":"third, missing"}]}
    ]}})
}
fn parse(s: &Session, raw: serde_json::Value) -> Result<Graph, String> {
    Graph::project(
        &serde_json::to_vec(&raw).unwrap(),
        ROOT,
        TARGET,
        "1.93.0",
        &"f".repeat(64),
        false,
        &cargo::inputs(s, ROOT, false)?,
    )
}
#[test]
fn locked_features_transitive_gaps_and_source_identity_survive_relocation() {
    let mut s = project();
    let g = parse(&s, raw("/home/owner/work", "timer")).unwrap();
    assert_eq!(g, parse(&s, raw("/scratch/review", "timer")).unwrap());
    assert_ne!(g, parse(&s, raw("/scratch/review", "serial")).unwrap());
    let text = String::from_utf8(g.encode().unwrap()).unwrap();
    for private in [
        "home/owner",
        "private:key",
        "/tmp/member",
        "Opaque",
        "example.invalid",
    ] {
        assert!(!text.contains(private))
    }
    let path = cargo::report_path(ROOT, TARGET);
    s.stage_derived(
        &path,
        text.into_bytes(),
        cargo::inputs(&s, ROOT, false)
            .unwrap()
            .into_keys()
            .collect(),
        g.producer(),
    )
    .unwrap();
    let found = Catalog::scan(&s);
    let id = g.roots.first().unwrap();
    let leaf = found.candidates[id].requires.first().unwrap();
    let c = &found.candidates[leaf];
    assert_eq!(c.hint.as_deref(), Some("MIT OR Apache-2.0"));
    assert!(c.item.is_unresolved());
    assert!(c.features.contains("timer"));
    assert!(
        found
            .gaps
            .iter()
            .any(|g| g.contains(leaf) && g.contains("missing-"))
    );
    assert!(found.unresolved.contains(id));
    assert!(found.uncovered.contains(leaf));
    s.stage_source(
        "firmware/head/Cargo.lock",
        b"version = 4\n".to_vec(),
        Role::Source,
    )
    .unwrap();
    assert!(Graph::read(&s, &path).is_err());
    assert!(!Catalog::scan(&s).candidates.contains_key(leaf));
}
#[test]
fn no_resolution_is_inferred_from_a_manifest_or_an_incomplete_report() {
    let s = project();
    assert!(Catalog::scan(&s).gaps.iter().any(|x| x.contains(ROOT)));
    let mut bad = raw("/workspace", "feature");
    bad["resolve"] = serde_json::Value::Null;
    assert!(parse(&s, bad).is_err());
    let mut bad = raw("/workspace", "feature");
    bad["packages"][0]["manifest_path"] = json!("/outside/Cargo.toml");
    assert!(parse(&s, bad).is_err());
    let mut bad = raw("/workspace", "feature");
    bad["resolve"]["nodes"][1]["id"] = json!("Opaque root ID");
    assert!(parse(&s, bad).is_err());
}
