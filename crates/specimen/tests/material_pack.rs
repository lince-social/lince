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
