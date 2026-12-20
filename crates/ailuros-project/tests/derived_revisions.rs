//! One snapshot contains one graph. Equal bytes alone do not make two
//! derivations interchangeable.
use lince_ailuros_package::{
    Archive, Limits, Package, PackagePath, Role,
    write::{Snapshot, write_snapshot},
};
use lince_ailuros_project::{
    RevisionId,
    session::{Edit, Expectation, Seed, Session, revision_of, sha256_hex},
    sources::{ModelSelection, write_model_selections},
};
use std::{collections::BTreeMap, path::Path};

const A: &str = "experiments/source.txt";
const B: &str = "experiments/other.txt";
const DECK: &str = "experiments/netlist.txt";
const TRACE: &str = "experiments/volts.txt";
const FIT: &str = "experiments/fit.txt";
const GEOMETRY: &str = "mechanical/outline.txt";

fn edit(s: &mut Session, e: Edit) {
    let p = s.preview(&e).unwrap();
    s.apply(p).unwrap();
}
fn derive(s: &mut Session, path: &str, input: &str, producer: &str) {
    s.stage_derived(
        path,
        b"same output".to_vec(),
        vec![input.to_owned()],
        producer.into(),
    )
    .unwrap()
}
fn source(s: &mut Session, path: &str, text: &str) {
    s.stage_source(path, text.as_bytes().to_vec(), Role::Source)
        .unwrap();
}
fn graph() -> Session {
    let mut s = Session::new_project("Board", Seed::Sheet).unwrap().0;
    source(&mut s, A, "10 kOhm");
    source(&mut s, B, "10 kOhm");
    derive(&mut s, DECK, A, "netlist 1");
    derive(&mut s, TRACE, DECK, "solve 2");
    derive(&mut s, FIT, TRACE, "fit 3");
    s
}
fn save(s: &mut Session, p: &Path) -> RevisionId {
    let outcome = s.save_revision(p, Expectation::absent()).unwrap();
    RevisionId(outcome.receipt().unwrap().revision.clone())
}
fn open(path: &Path) -> Session {
    Session::open(&mut Archive::open_path(path).unwrap(), Limits::DEFAULT)
        .unwrap()
        .0
}
#[test]
fn unrelated_geometry_survives_but_a_dependent_chain_stays_with_its_exact_revision() {
    let mut s = graph();
    let scratch = tempfile::tempdir().unwrap();
    let original = scratch.path().join("A.ailuros");
    let a = save(&mut s, &original);
    source(&mut s, GEOMETRY, "cut 17 mm");
    assert!(s.stale_derivations().is_empty());
    let revised = scratch.path().join("B.ailuros");
    let b = save(&mut s, &revised);
    assert_ne!(a, b);
    source(&mut s, A, "15 kOhm");
    let stale = s.stale_derivations();
    assert_eq!(stale.len(), 3);
    for path in [DECK, TRACE, FIT] {
        assert!(stale.contains_key(path));
        assert!(s.require_current(path).is_err());
        assert!(!s.recipient_copy().members.contains_key(path));
    }
    assert!(
        s.stage_derived(
            "evidence/new.txt",
            vec![1],
            vec![FIT.into()],
            "more 1".into()
        )
        .is_err()
    );
    let clean = scratch.path().join("C.ailuros");
    save(&mut s, &clean);
    assert!(s.unsaved().is_empty());
    assert_eq!(s.earlier_derivations()[FIT], b);
    let current = open(&clean);
    for path in [DECK, TRACE, FIT] {
        assert!(!current.sources().contains_key(path));
    }
    assert_eq!(current.bytes_of(A), Some("15 kOhm".as_bytes()));
    let old = scratch.path().join("Old.ailuros");
    s.export_revision(&b, &old, Expectation::absent()).unwrap();
    let mut original = open(&old);
    assert_eq!(original.exported(), Some(&b));
    assert_eq!(original.bytes_of(A), Some("10 kOhm".as_bytes()));
    assert!(original.stale_derivations().is_empty());
    assert!(original.require_current(FIT).is_ok());
    source(&mut original, A, "22 kOhm");
    assert!(original.refresh().iter().any(
        |r| matches!(&r.key,lince_ailuros_project::objects::ObjectKey::Experiment{id} if id==FIT)
    ));
}
#[test]
fn changing_one_edge_or_tool_revises_identical_bytes_and_expires_consumers() {
    let mut s = graph();
    let stamp = |s: &Session| revision_of(s.project(), s.entry(), s.sources());
    let v = stamp(&s);
    derive(&mut s, DECK, B, "netlist 1");
    let w = stamp(&s);
    assert_ne!(v, w);
    assert_eq!(s.stale_derivations().len(), 2);
    derive(&mut s, TRACE, DECK, "solve 2");
    assert!(s.require_current(FIT).is_err());
    derive(&mut s, FIT, TRACE, "fit 3");
    assert!(s.stale_derivations().is_empty());
    derive(&mut s, DECK, B, "netlist 2");
    assert_ne!(w, stamp(&s));
    assert!(s.require_current(FIT).is_err());
    let pick = s.choose_producer(DECK, Some("netlist 3")).unwrap();
    edit(&mut s, pick);
    assert_eq!(s.stale_derivations().len(), 3);
    assert!(
        s.stage_derived(DECK, vec![2], vec![B.into()], "netlist 2".into())
            .is_err()
    );
    derive(&mut s, DECK, B, "netlist 3");
    assert_eq!(s.stale_derivations().len(), 2);
    assert!(
        s.stage_derived(DECK, vec![1], vec![DECK.into()], "netlist 3".into())
            .is_err()
    );
}
#[test]
fn a_selected_models_override_changes_the_derivation_but_another_model_does_not() {
    let mut s = graph();
    let selected = |path: &str, amount: f64| ModelSelection {
        occurrence: "R1".into(),
        variant: "resistor".into(),
        interface_revision: "1".into(),
        model: "ohmic".into(),
        model_revision: "1".into(),
        file: path.into(),
        digest: sha256_hex(b"10 kOhm"),
        ports: BTreeMap::new(),
        overrides: BTreeMap::from([("ohms".into(), amount)]),
    };
    let select = |s: &mut Session, d: ModelSelection| {
        let bytes = write_model_selections(&[d]).unwrap();
        s.stage_source("assembly/model-selections.json", bytes, Role::Source)
            .unwrap()
    };
    select(&mut s, selected(B, 2000.));
    assert!(s.stale_derivations().is_empty());
    select(&mut s, selected(A, 2000.));
    assert!(s.stale_derivations().contains_key(DECK));
    derive(&mut s, DECK, A, "netlist 1");
    select(&mut s, selected(A, 3000.));
    assert!(s.stale_derivations().contains_key(DECK));
}
#[test]
fn the_same_label_cannot_cover_a_rewritten_producer_or_embedded_input_digest() {
    let mut s = graph();
    let folder = tempfile::tempdir().unwrap();
    let original = folder.path().join("Board.ailuros");
    save(&mut s, &original);
    let mut zip = Archive::open_path(&original).unwrap();
    let package = Package::validate(&mut zip, Limits::DEFAULT).unwrap();
    let mut rewritten = Snapshot::from_package(&package, &mut zip).unwrap();
    rewritten
        .members
        .get_mut(&PackagePath::new(TRACE).unwrap())
        .unwrap()
        .producer = Some("solve 3".into());
    let output = folder.path().join("Elsewhere.ailuros");
    write_snapshot(&rewritten, &output, &Expectation::absent(), Limits::DEFAULT).unwrap();
    let mut zip = Archive::open_path(&output).unwrap();
    let listing = Session::inspect(&mut zip, Limits::DEFAULT).unwrap();
    assert!(s.conflict_with(&listing).is_some());
    assert!(Session::open(&mut zip, Limits::DEFAULT).is_err());
    let field = serde_json::json!({"schema":"ailuros.field/1","data":{},"producer":"bar 1",
        "inputs":{(A):sha256_hex(b"wrong value")}});
    assert!(
        s.stage_derived("experiments.ignored", vec![1], vec![A.into()], "bad".into())
            .is_err()
    );
    assert!(
        s.stage_derived(
            "experiments/heat.bar.field.json",
            serde_json::to_vec(&field).unwrap(),
            vec![A.into()],
            "bar 1".into()
        )
        .is_err()
    );
}

#[test]
fn a_draft_keeps_the_operators_roles_and_removals_over_an_older_export() {
    let scratch = tempfile::tempdir().unwrap();
    let home = scratch.path().join("editing");
    let (mut s, _) = Session::new_project_in(&home, "Board", Seed::Sheet).unwrap();
    source(&mut s, A, "same inputs");
    source(&mut s, B, "remove");
    derive(&mut s, DECK, A, "netlist 1");
    derive(&mut s, TRACE, DECK, "solve 1");
    save(&mut s, &scratch.path().join("Base.ailuros"));
    s.unstage_source(B).unwrap();
    s.stage_source(DECK, b"same output".to_vec(), Role::Reference)
        .unwrap();
    assert!(
        s.stage_derived(
            DECK,
            b"regenerated".to_vec(),
            vec![A.into()],
            "netlist 2".into()
        )
        .is_err()
    );
    assert!(s.require_current(TRACE).is_err());
    drop(s);
    let (s, recovery) = Session::recover_in(&home, Limits::DEFAULT).unwrap();
    assert_eq!(s.sources()[DECK].role, Role::Reference);
    assert_eq!(s.bytes_of(DECK), Some("same output".as_bytes()));
    assert!(s.bytes_of(B).is_none());
    assert!(s.bytes_of(TRACE).is_none());
    assert!(recovery.dropped.iter().any(|path| path == TRACE));
}
