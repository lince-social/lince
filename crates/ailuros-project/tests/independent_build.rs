use lince_ailuros_package::{Archive, Inventory, Item, Limits};
use lince_ailuros_project::{
    dependencies::{
        Change, Decision, Obligation, ObligationKind, Phase, Review,
        replacement::{METHOD, OPERATION, Procedure, Trial},
    },
    objects::{Discipline, ObjectKey, ObjectRef},
    session::{Edit, Session},
};
const SERVICE: &str = "hosted-divider";

fn edit(s: &mut Session, e: Edit) {
    let p = s.preview(&e).unwrap();
    s.apply(p).unwrap();
}
fn change(s: &mut Session, c: Change) {
    edit(s, Edit::Dependency(c))
}
fn service() -> Item {
    Item {
        id: SERVICE.into(),
        kind: "service".into(),
        revision: "1".into(),
        source: "unavailable".into(),
        origin: "declared in the Dependencies panel".into(),
        license: "proprietary".into(),
        affects: vec![OPERATION.into()],
        alternative: Some(METHOD.into()),
        redistribution: "prohibited".into(),
        sha256: None,
        reason: None,
        digest_scope: None,
        included: false,
    }
}
fn fixture() -> (Session, Procedure) {
    let mut a = Archive::from_bytes(
        include_bytes!("../../../institute/trails/reference/ailuros/examples/Divider.ailuros").to_vec(),
    )
    .unwrap();
    let mut s = Session::open(&mut a, Limits::DEFAULT).unwrap().0;
    change(&mut s, Change::Add(Box::new(service())));
    let mut d = Decision::accept(SERVICE, "builder");
    d.obligations.push(Obligation::new(
        ObligationKind::Subscription,
        &[OPERATION],
        "Requires subscription",
    ));
    change(&mut s, Change::Record(Box::new(d)));
    let model = Procedure {
        service: SERVICE.into(),
        revision: "local-1".into(),
        sheet: "electronics/divider.kicad_sch".into(),
        connector: "J1".into(),
        high: "R1".into(),
        low: "R2".into(),
        volts: 5.,
        meter_ohm: 1000.,
        expected_v: [5. / 2., 5. / 3.],
        tolerance_v: 0.001,
    };
    (s, model)
}

#[test]
fn only_the_named_model_on_the_recorded_inputs_can_replace_the_service() {
    let (mut s, mut model) = fixture();
    let blocked = |s: &Session| s.verified_review().adoptable(Phase::Custom).is_err();
    assert!(blocked(&s));
    let p = model.edit(&s).unwrap();
    edit(&mut s, p);
    let (at, t) = Trial::execute(&mut s, SERVICE).unwrap();
    assert!(t.passed);
    for (v, expected) in t.observed_v.into_iter().zip([2.5, 5. / 3.]) {
        assert!((v - expected).abs() < 1e-9)
    }
    assert!(blocked(&s));
    let citation = Trial::cite(&s, SERVICE, &at).unwrap();
    edit(&mut s, citation);
    assert!(!blocked(&s));
    let original = s.sources().clone();
    let temp = tempfile::tempdir().unwrap();
    let archive = temp.path().join("shared.ailuros");
    let recipient = lince_ailuros_project::session::Recipient {
        id: "independent".into(),
        operations: vec![OPERATION.into()],
        services: false,
        local_libraries: false,
        tokens: false,
    };
    let delivery = s.prepare_handoff(&recipient).unwrap();
    assert!(delivery.blocked.is_empty());
    assert_ne!(
        delivery.operations[0].status,
        lince_ailuros_project::check::Status::Blocked
    );
    let receipt = s.save_recipient(&archive).unwrap();
    assert_eq!(delivery.revision.0, receipt.revision);
    assert_eq!(s.sources(), &original);
    model.revision = "local-2".into();
    let next = model.edit(&s).unwrap();
    edit(&mut s, next);
    assert!(blocked(&s));
    assert!(Trial::cite(&s, SERVICE, &at).is_err());
    let next_delivery = s.prepare_handoff(&recipient).unwrap();
    assert_ne!(delivery.revision, next_delivery.revision);
    assert_eq!(
        next_delivery.operations[0].status,
        lince_ailuros_project::check::Status::Blocked
    );
    let mut saved = Archive::open_path(&archive).unwrap();
    let reopened = Session::open(&mut saved, Limits::DEFAULT).unwrap().0;
    assert!(!blocked(&reopened));
    assert_eq!(Trial::read(&reopened, SERVICE, &at).unwrap(), t);
}

#[test]
fn a_miss_or_an_unrelated_source_cannot_authorize_an_independent_operation() {
    let (mut s, mut model) = fixture();
    let mut d = s.review().decision(SERVICE).unwrap().clone();
    d.evidence
        .push(ObjectRef::source(s.project(), &model.sheet).unwrap());
    change(&mut s, Change::Record(Box::new(d)));
    assert!(s.verified_review().adoptable(Phase::Custom).is_err());
    model.expected_v[1] = 1.60;
    let p = model.edit(&s).unwrap();
    edit(&mut s, p);
    let (at, t) = Trial::execute(&mut s, SERVICE).unwrap();
    assert!(!t.passed);
    assert!(Trial::cite(&s, SERVICE, &at).is_err());
    model.expected_v[1] = 5. / 3.;
    assert!(model.edit(&s).is_err());
}

#[test]
fn a_supplier_or_terms_change_with_the_same_payload_drops_only_consumers() {
    let mut source = service();
    source.id = "library".into();
    source.sha256 = Some("a".repeat(64));
    let mut unrelated = source.clone();
    unrelated.id = "notice".into();
    let mut r = Review::from_inventory(&Inventory::new(vec![service(), source.clone(), unrelated]));
    let mut d = Decision::accept(SERVICE, "builder");
    d.evidence.push(
        ObjectRef::new(
            lince_ailuros_project::ProjectId("Head".into()),
            vec![],
            Discipline::Requirements,
            ObjectKey::Dependency {
                id: source.id.clone(),
            },
        )
        .unwrap(),
    );
    r.record(d).unwrap();
    r.record(Decision::accept(&source.id, "builder")).unwrap();
    r.record(Decision::accept("notice", "builder")).unwrap();
    let mut restored = r.clone();
    source.source = "another supplier".into();
    let dropped = r.apply(Change::Add(Box::new(source.clone()))).unwrap();
    assert_eq!(dropped, ["hosted-divider", "library"]);
    assert!(r.decision("notice").is_some());
    source.license = "new terms".into();
    assert_eq!(
        restored.apply(Change::Add(Box::new(source))).unwrap(),
        dropped
    );
    assert_eq!(restored.decision("notice"), r.decision("notice"));
}
