//! Openness · the four acts, privacy boundary and affected generated files.
use lince_ailuros_package::{Inventory, Item, Role};
use lince_ailuros_project::{
    dependencies::{
        Change, Decision, Obligation, ObligationKind, Permissions, Purpose, privacy::public_text,
    },
    session::{Edit, Seed, Session, sha256_hex},
};

const FILE: &str = "electronics/vendor/sample.dat";
const INPUT: &[u8] = b"table of observations\n";
const TOOL: &str = "electronics/tools/plot.wasm";
const MODULE: &[u8] = b"opaque tool specimen";
const INV: &str = "requirements/dependencies.json";
const DEC: &str = "requirements/decisions.json";

fn sample(id: &str, kind: &str, bytes: &[u8]) -> Item {
    Item {
        id: id.to_owned(),
        kind: kind.to_owned(),
        included: true,
        license: "MIT".into(),
        redistribution: "permitted".into(),
        revision: "4".into(),
        origin: "catalogue".into(),
        source: "upstream".into(),
        reason: None,
        alternative: None,
        digest_scope: Some("project member".into()),
        sha256: Some(sha256_hex(bytes)),
        affects: vec!["plot the sample".into()],
    }
}
fn decide(s: &mut Session, i: Item, d: Decision, p: Permissions) {
    let batch = Edit::Batch(vec![
        Edit::Dependency(Change::Add(Box::new(i))),
        Edit::Dependency(Change::Authorize(Box::new(d), p)),
    ]);
    let pending = s.preview(&batch).unwrap();
    s.apply(pending).unwrap();
    s.reload_review().unwrap();
}
fn draft() -> Session {
    let mut s = Session::new_project("Meter", Seed::Sheet).unwrap().0;
    s.stage_source(FILE, INPUT.into(), Role::Source).unwrap();
    s.stage_source(TOOL, MODULE.into(), Role::Source).unwrap();
    s
}
#[test]
fn project_permission_does_not_approve_tools_or_sending_to_a_factory() {
    let mut s = draft();
    let tool = sample("plot", "tool-binary", MODULE);
    let local = sample("sample", "table", INPUT);
    let accept = |id| Decision::accept(id, "builder");
    decide(&mut s, tool.clone(), accept("plot"), Permissions::default());
    decide(
        &mut s,
        local.clone(),
        accept("sample"),
        Permissions::parse("project").unwrap(),
    );
    let r = s.verified_review();
    assert!(r.approved("plot", Purpose::Private));
    assert!(!r.approved("plot", Purpose::Bundle));
    assert!(r.approved("sample", Purpose::Project));
    assert!(r.manufacturing_block("sample").is_some());
    assert!(s.recipient_copy().members.contains_key(FILE));
    assert!(!s.recipient_with_tools(true).members.contains_key(TOOL));
    decide(
        &mut s,
        tool,
        accept("plot"),
        Permissions::parse("bundle").unwrap(),
    );
    decide(
        &mut s,
        local,
        accept("sample"),
        Permissions::parse("manufacture").unwrap(),
    );
    let before = s.sources().clone();
    let copy = s.recipient_with_tools(true);
    assert!(copy.refusals.is_empty(), "{:?}", copy.refusals);
    assert!(copy.members.contains_key(TOOL));
    assert!(!copy.members.contains_key(FILE));
    assert!(!s.recipient_copy().members.contains_key(TOOL));
    assert!(s.verified_review().manufacturing_block("sample").is_none());
    assert_eq!(s.sources(), &before);
}
#[test]
fn confidential_inventory_fields_decisions_and_notices_do_not_travel() {
    for marker in [
        "/srv/person/example",
        "X:\\Users\\Builder",
        "https://user:pass@host/",
        "https://example.invalid?access_token=ABC",
        "confidential vendor condition",
        "-----BEGIN PRIVATE KEY-----",
        "Bearer token",
        "NDA",
    ] {
        assert!(!public_text(marker), "{marker}");
    }
    let mut s = draft();
    let mut i = sample("sample", "contract", INPUT);
    i.source = "https://supplier.invalid/list?token=never-disclose".into();
    i.reason = Some("Confidential rate sheet".into());
    let mut d = Decision::accept("sample", "reviewer");
    d.obligations.push(Obligation::new(
        ObligationKind::RetainNotice,
        &[FILE],
        "Confidential vendor note",
    ));
    decide(
        &mut s,
        i,
        d,
        Permissions::parse("project,bundle,manufacture").unwrap(),
    );
    let before = s.sources().clone();
    let copy = s.recipient_with_tools(true);
    assert!(copy.refusals.is_empty(), "{:?}", copy.refusals);
    assert!(copy.notices.is_empty());
    assert!(!copy.members.contains_key(FILE));
    let inventory = Inventory::from_json(&copy.members[INV].bytes).unwrap();
    assert_eq!(inventory.items[0].kind, "withheld");
    for path in [INV, DEC] {
        let text = std::str::from_utf8(&copy.members[path].bytes).unwrap();
        for secret in [
            "Confidential",
            "never-disclose",
            "supplier.invalid",
            "reviewer",
            "sample",
        ] {
            assert!(!text.contains(secret), "{text}");
        }
    }
    assert_eq!(s.sources(), &before);
}
#[test]
fn downstream_results_require_review_even_when_only_their_grandparent_is_withheld() {
    let mut s = draft();
    let fit = "evidence/fit/curve.txt";
    let plot = "evidence/fit/plot.txt";
    let mut i = sample("sample", "table", INPUT);
    i.redistribution = "permitted with attribution".into();
    let p = Permissions::parse("project").unwrap();
    let mut d = Decision::accept("sample", "builder");
    decide(&mut s, i.clone(), d.clone(), p);
    s.stage_derived(fit, b"fit".to_vec(), vec![FILE.into()], "fit 1".into())
        .unwrap();
    s.stage_derived(plot, b"plot".to_vec(), vec![fit.into()], "plot 2".into())
        .unwrap();
    let copy = s.recipient_copy();
    assert!(!copy.members.contains_key(FILE));
    assert!(!copy.members.contains_key(plot));
    assert_eq!(copy.derived_review[plot], fit);
    assert_eq!(copy.derived_review[fit], FILE);
    assert_eq!(
        s.verified_review().bindings(&s).inputs_for(plot),
        std::collections::BTreeSet::from(["sample".to_owned()])
    );
    d.obligations.push(Obligation::new(
        ObligationKind::Attribution,
        &[FILE],
        "Example contributors",
    ));
    decide(&mut s, i, d, p);
    let copy = s.recipient_copy();
    assert_eq!(copy.notices.len(), 1);
    assert!(copy.members.contains_key(plot));
    assert!(copy.derived_review.is_empty());
}

#[test]
fn a_shared_installation_cannot_lose_its_power_down_record() {
    use lince_ailuros_project::{scene, service};
    use lince_scene::{
        doc::{Definition, DefinitionKind, DocOp, Placement, Pose},
        ids::{ObjectId, RevisionId, SlotId},
    };
    for excluded in [service::PATH, scene::PATH] {
        let mut s = draft();
        let design = RevisionId::generate();
        let slot = SlotId::generate();
        for action in [
            Edit::Scene(vec![
                DocOp::Define {
                    key: design,
                    definition: Definition {
                        part: ObjectId::generate(),
                        name: "Power module".into(),
                        kind: DefinitionKind::Part,
                        source: None,
                        requires: Vec::new(),
                        local_only: false,
                        slots: Default::default(),
                    },
                },
                DocOp::Place {
                    slot,
                    placement: Placement::new(design, Pose::IDENTITY),
                },
            ]),
            Edit::Service {
                slot,
                at: 1,
                action: service::Action::Fit("test-001".into()),
            },
            Edit::Service {
                slot,
                at: 2,
                action: service::Action::PowerDown,
            },
        ] {
            let preview = s.preview(&action).unwrap();
            s.apply(preview).unwrap();
        }
        assert!(s.recipient_copy().members.contains_key(service::PATH));
        let item = sample("visit", "asset", s.bytes_of(excluded).unwrap());
        decide(
            &mut s,
            item,
            Decision::accept("visit", "installer"),
            Permissions::default(),
        );
        let before = s.sources().clone();
        let copy = s.recipient_copy();
        assert!(copy.refusals.is_empty(), "{:?}", copy.refusals);
        assert!(!copy.members.contains_key(service::PATH));
        assert!(!copy.members.contains_key(scene::PATH));
        assert_eq!(s.sources(), &before);
        assert_eq!(
            s.service_phase(slot).unwrap(),
            Some(service::Phase::PoweredDown)
        );
    }
}

#[test]
fn evidence_pins_survive_sharing_and_follow_only_their_own_inputs() {
    use lince_ailuros_package::{Archive, Limits};
    use lince_ailuros_project::objects::ObjectRef;
    let data = "experiments/independent.txt";
    let table = "evidence/fit/reading.txt";
    let mut s = draft();
    s.stage_source(data, b"calibration A".to_vec(), Role::Source)
        .unwrap();
    let compute = |s: &mut Session, producer: &str| {
        s.stage_derived(
            table,
            b"same observation".to_vec(),
            vec![data.into()],
            producer.into(),
        )
        .unwrap();
    };
    compute(&mut s, "meter 1");
    let mut d = Decision::accept("sample", "builder");
    d.evidence
        .push(ObjectRef::source(s.project(), table).unwrap());
    let p = Permissions::parse("project").unwrap();
    decide(&mut s, sample("sample", "table", INPUT), d, p);
    let mut dependent = Decision::accept("consumer", "builder");
    dependent.evidence.push(
        ObjectRef::new(
            s.project().clone(),
            vec![],
            lince_ailuros_project::objects::Discipline::Requirements,
            lince_ailuros_project::objects::ObjectKey::Dependency {
                id: "sample".into(),
            },
        )
        .unwrap(),
    );
    let mut c = sample("consumer", "table", b"downstream");
    c.included = false;
    decide(&mut s, c, dependent, p);
    let mut other = sample("other", "table", b"neighbour");
    other.included = false;
    decide(&mut s, other, Decision::accept("other", "builder"), p);
    let verify = |s: &Session, expected: bool| {
        let r = s.verified_review();
        assert_eq!(r.approved("sample", Purpose::Project), expected);
        assert_eq!(r.decision("consumer").is_some(), expected);
        assert!(r.decision("other").is_some());
        assert_eq!(s.recipient_copy().members.contains_key(FILE), expected);
    };
    verify(&s, true);
    let dir = tempfile::tempdir().unwrap();
    let saved = dir.path().join("meter.ailuros");
    s.save_recipient(&saved).unwrap();
    let mut s = Session::open(&mut Archive::open_path(&saved).unwrap(), Limits::DEFAULT)
        .unwrap()
        .0;
    verify(&s, true);
    compute(&mut s, "meter 2");
    verify(&s, false);
    compute(&mut s, "meter 1");
    verify(&s, true);
    s.stage_source(data, b"calibration B".to_vec(), Role::Source)
        .unwrap();
    compute(&mut s, "meter 1");
    verify(&s, false);
    let renew = s.review().decision("sample").unwrap().clone();
    let edit = Edit::Dependency(Change::Authorize(Box::new(renew), p));
    let preview = s.preview(&edit).unwrap();
    s.apply(preview).unwrap();
    let reviewed = s.verified_review();
    assert!(reviewed.approved("sample", Purpose::Project));
    assert!(reviewed.decision("consumer").is_none());
    assert!(reviewed.decision("other").is_some());
    s.unstage_source(FILE).unwrap();
    assert!(!s.verified_review().approved("sample", Purpose::Project));
}

#[test]
fn local_review_backups_neither_shadow_declarations_nor_travel_with_a_recipient() {
    use lince_ailuros_project::{
        dependencies::discovery::Catalog,
        objects::{Discipline, ObjectKey, ObjectRef},
        sources::Registry,
    };

    let mut s = draft();
    let registry = Registry::standard();
    let backups = [
        "requirements/a-dependencies.json",
        "requirements/a-decisions.json",
    ];
    for path in backups {
        assert_eq!(registry.family_of(path), None);
        s.stage_source(path, b"private earlier review".to_vec(), Role::Source).unwrap();
    }
    decide(
        &mut s,
        sample("sample", "table", INPUT),
        Decision::accept("sample", "builder"),
        Permissions::parse("project").unwrap(),
    );
    let item = ObjectRef::new(
        s.project().clone(),
        vec![],
        Discipline::Requirements,
        ObjectKey::Dependency { id: "sample".into() },
    ).unwrap();
    assert_eq!(s.resolve(&item).unwrap().object, item);
    assert!(s.verified_review().approved("sample", Purpose::Project));
    assert!(Catalog::scan(&s).inventory.contains_key("sample"));
    let before = s.sources().clone();
    for copy in [s.recipient_copy(), s.recipient_with_tools(true)] {
        assert!(copy.refusals.is_empty(), "{:?}", copy.refusals);
        assert_eq!(copy.members[FILE].bytes, INPUT);
        assert_eq!(Inventory::from_json(&copy.members[INV].bytes).unwrap().items[0].id, "sample");
        assert!(copy.members.contains_key(DEC));
        for path in backups {
            assert!(!copy.members.contains_key(path));
            assert!(copy.withheld.iter().any(|(name, _)| name == path));
            assert_eq!(s.bytes_of(path), Some(&b"private earlier review"[..]));
        }
    }
    assert_eq!(s.sources(), &before);
}
