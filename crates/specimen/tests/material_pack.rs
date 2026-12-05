use lince_specimen::properties::pack::*;
#[test]
fn offline_choices_keep_evidence() {
    let pack = Pack::import(include_bytes!("data/offline-materials.json")).unwrap();
    assert!(
        matches!(pack.resolve("fixture solid",Kind::Density,298.,101325.),Resolution::Conflict(c) if c.len()==2)
    );
    assert!(matches!(
        pack.resolve("fixture solid", Kind::Elastic, 298., 101325.),
        Resolution::Incomplete
    ));
    assert!(matches!(
        pack.resolve("fixture solid", Kind::Density, 100., 101325.),
        Resolution::OutOfDomain(_)
    ));
    assert!(pack.choose("test-1", "unit-error", 298., 101325.).is_err());
    assert!(pack.choose("wrong", "first", 298., 101325.).is_err());
    assert_eq!(
        pack.choose("test-1", "first", 298., 101325.)
            .unwrap()
            .evidence
            .value
            .si()
            .unwrap(),
        [2400.]
    );
}

#[test]
fn offline_decision_restores_its_revision_and_nominal_evidence_is_inspectable_only() {
    let (pack, _) = open(include_bytes!("data/offline-materials.json")).unwrap();
    let c = pack.choose("test-1", "alternative", 293., 101325.).unwrap();
    let bytes = save(&pack, Some(&c)).unwrap();
    let (reopened, selected) = open(&bytes).unwrap();
    assert_eq!(reopened.revision, "test-1");
    assert_eq!(selected.unwrap().evidence.id, "alternative");
    let mut tampered: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    tampered["selection"]["revision"] = "changed".into();
    assert!(open(&serde_json::to_vec(&tampered).unwrap()).is_err());
    let (nist, _) = open(include_bytes!("data/nist-silicon.json")).unwrap();
    assert_eq!(nist.inspect()[0].value.si().unwrap(), [2330.]);
    assert!(matches!(
        nist.resolve("Silicon", Kind::Density, 293., 101325.),
        Resolution::OutOfDomain(_)
    ));
}
