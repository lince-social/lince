//! The Openness review: three independent decisions, what travels, what is withheld and what a
//! changed input invalidates.
//!
//! These are the `ailuros_independent_build` assertions at the crate level, with synthetic
//! evidence: an allowed notice travels with its notice, an unreviewed asset is withheld, a
//! required service blocks acceptance until the replacement run passes, and changing one input
//! invalidates only dependent decisions.

use lince_ailuros_package::dependencies::{Inventory, Item};
use lince_ailuros_project::dependencies::{
    Decision, Obligation, ObligationKind, Phase, Review, Tri,
};
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::{Error, ProjectId, RevisionId};

/// One inventory item. `source` is where the dependency itself can be obtained; `unavailable`
/// means it cannot.
fn item(id: &str, license: &str, redistribution: &str, affects: &[&str]) -> Item {
    Item {
        affects: affects.iter().map(|one| (*one).to_owned()).collect(),
        alternative: None,
        digest_scope: None,
        id: id.to_owned(),
        included: true,
        kind: "external-tool".to_owned(),
        license: license.to_owned(),
        origin: "synthetic review case".to_owned(),
        reason: None,
        redistribution: redistribution.to_owned(),
        revision: "1".to_owned(),
        sha256: None,
        source: "https://example.invalid/tool".to_owned(),
    }
}

/// A reference to one piece of synthetic evidence under `evidence/`.
fn evidence(project: &ProjectId, name: &str) -> ObjectRef {
    ObjectRef::new(
        project.clone(),
        Vec::new(),
        Discipline::Evidence,
        ObjectKey::Source {
            path: format!("evidence/{name}.json"),
        },
    )
    .expect("the evidence reference is complete")
}

/// A reference to another inventory item, which is how one decision depends on another.
fn depends_on(project: &ProjectId, id: &str) -> ObjectRef {
    ObjectRef::new(
        project.clone(),
        Vec::new(),
        Discipline::Requirements,
        ObjectKey::Dependency { id: id.to_owned() },
    )
    .expect("the dependency reference is complete")
}

#[test]
fn three_independent_decisions_are_never_one() {
    let project = ProjectId("Head".to_owned());
    let mut review = Review::from_inventory(&Inventory::new(vec![
        item(
            "kicad-cli",
            "GPL-3.0-or-later",
            "permitted",
            &["run the erc"],
        ),
        {
            let mut absent = item(
                "housing-thermal",
                "unknown",
                "unverified",
                &["repeat the housing temperature run"],
            );
            absent.included = false;
            absent.source = "unavailable".to_owned();
            absent
        },
    ]));

    // No decision has been recorded, so nothing is established — whatever the licence field says.
    // A detected licence name is evidence to review, not an acceptance.
    let before = review.status("kicad-cli");
    assert_eq!(before.included, Tri::Unknown);
    assert_eq!(before.available, Tri::Unknown);
    assert_eq!(before.independent, Tri::No);

    review
        .record(Decision {
            item: "kicad-cli".to_owned(),
            obligations: vec![Obligation::new(
                ObligationKind::RetainNotice,
                &["electronics/"],
                "retain the upstream copyright notice beside the generated files",
            )],
            accepted: true,
            recorded_by: "builder".to_owned(),
            evidence: vec![evidence(&project, "erc-independent-run")],
        })
        .expect("a complete decision records");

    let after = review.status("kicad-cli");
    assert_eq!(after.included, Tri::Yes);
    assert_eq!(after.available, Tri::Yes);
    assert_eq!(after.independent, Tri::Yes);

    // Availability is decided by the dependency itself, not by the decision: an accepted item
    // whose bytes and source are both absent is still unavailable.
    review
        .record(Decision::accept("housing-thermal", "builder"))
        .expect("a decision on an absent item is still a decision");
    let absent = review.status("housing-thermal");
    assert_eq!(absent.available, Tri::No);
    assert_eq!(absent.included, Tri::No, "its bytes do not travel");
    assert_eq!(absent.independent, Tri::No, "no replacement run has passed");
}

#[test]
fn an_allowed_notice_travels_with_its_notice() {
    let project = ProjectId("Head".to_owned());
    let mut review = Review::from_inventory(&Inventory::new(vec![item(
        "symbol-library",
        "CC-BY-SA-4.0",
        "permitted with attribution",
        &["open the sheet"],
    )]));
    let notice = Obligation::new(
        ObligationKind::RetainNotice,
        &["electronics/Ailuros.kicad_sym"],
        "keep the upstream copyright notice with the copied symbols",
    );
    review
        .record(Decision {
            item: "symbol-library".to_owned(),
            obligations: vec![notice.clone()],
            accepted: true,
            recorded_by: "builder".to_owned(),
            evidence: vec![evidence(&project, "symbol-provenance")],
        })
        .expect("the decision records");

    let shared = review.shareable();
    assert!(
        !shared.excluded.contains(&"symbol-library".to_owned()),
        "a permitted payload travels"
    );
    assert!(
        shared.notices.contains(&notice),
        "and its notice travels with it"
    );
    assert!(
        shared.needs_review.is_empty(),
        "nothing derived needs review"
    );
    review
        .adoptable(Phase::Custom)
        .expect("a duty that travels with the payload does not block adoption");
}

#[test]
fn an_unreviewed_asset_is_withheld() {
    let mut review = Review::from_inventory(&Inventory::new(vec![
        item("reviewed-part", "MIT", "permitted", &["build the board"]),
        item(
            "mystery-model",
            "unknown",
            "unverified",
            &["repeat the thermal run"],
        ),
    ]));
    review
        .record(Decision::accept("reviewed-part", "builder"))
        .expect("the reviewed part records");

    // The unreviewed asset is withheld from a shared copy, and the operation that depended on it
    // is named for review rather than quietly disappearing.
    let shared = review.shareable();
    assert!(shared.excluded.contains(&"mystery-model".to_owned()));
    assert!(!shared.excluded.contains(&"reviewed-part".to_owned()));
    assert!(
        shared
            .needs_review
            .contains(&"repeat the thermal run".to_owned())
    );

    let blocked = review
        .adoptable(Phase::Custom)
        .expect_err("unverified terms block adoption from Custom onward");
    assert!(blocked.iter().all(|one| one.item == "mystery-model"));
    assert!(
        blocked
            .iter()
            .any(|one| one.operation == "repeat the thermal run")
    );

    // Commodity blocks nothing: the equipment is used under its terms and the limits are recorded
    // for the next review.
    review
        .adoptable(Phase::Commodity)
        .expect("Commodity blocks nothing");
}

#[test]
fn a_required_service_blocks_acceptance_until_the_replacement_passes() {
    let project = ProjectId("Head".to_owned());
    let mut inventory = Inventory::new(vec![item(
        "vendor-thermal",
        "proprietary",
        "prohibited",
        &["repeat the housing temperature run"],
    )]);
    inventory.items[0].alternative =
        Some("native insulated-body comparison in stage 17".to_owned());
    let mut review = Review::from_inventory(&inventory);

    let subscription = Obligation::new(
        ObligationKind::Subscription,
        &["experiments/housing.json"],
        "the model only runs while the vendor subscription is active",
    );
    review
        .record(Decision {
            item: "vendor-thermal".to_owned(),
            obligations: vec![subscription.clone()],
            accepted: true,
            recorded_by: "builder".to_owned(),
            evidence: Vec::new(),
        })
        .expect("accepting the obligation is a decision, not an approval");

    let blocked = review
        .adoptable(Phase::Custom)
        .expect_err("a required subscription blocks adoption");
    let one = blocked
        .iter()
        .find(|one| one.operation == "repeat the housing temperature run")
        .expect("the affected operation is named");
    assert!(one.reason.contains("subscription"));
    assert_eq!(
        one.replacement.as_deref(),
        Some("native insulated-body comparison in stage 17"),
        "the replacement path is offered beside the block"
    );

    // The replacement run passes: the same obligation now carries evidence that an independent
    // procedure answers the same question.
    review
        .record(Decision {
            item: "vendor-thermal".to_owned(),
            obligations: vec![subscription],
            accepted: true,
            recorded_by: "builder".to_owned(),
            evidence: vec![evidence(&project, "insulated-body-comparison")],
        })
        .expect("the decision records again");
    review
        .adoptable(Phase::Custom)
        .expect("a tested replacement unblocks adoption");
    review
        .releasable(&RevisionId("head-2".to_owned()))
        .expect("and the release is against the exact selected revision");

    // A shared copy still withholds the payload: the terms prohibit redistribution.
    let shared = review.shareable();
    assert!(shared.excluded.contains(&"vendor-thermal".to_owned()));
}

#[test]
fn changing_one_input_invalidates_only_dependent_decisions() {
    let project = ProjectId("Head".to_owned());
    let mut review = Review::from_inventory(&Inventory::new(vec![
        item(
            "ngspice",
            "BSD-3-Clause",
            "permitted",
            &["compare the divider"],
        ),
        item(
            "deck-generator",
            "MIT",
            "permitted",
            &["compare the divider"],
        ),
        item("plate-steel", "MIT", "permitted", &["check the mount"]),
    ]));
    review
        .record(Decision::accept("ngspice", "builder"))
        .expect("records");
    // The deck generator's decision rests on the ngspice comparison, so it depends on it.
    review
        .record(Decision {
            item: "deck-generator".to_owned(),
            obligations: Vec::new(),
            accepted: true,
            recorded_by: "builder".to_owned(),
            evidence: vec![
                evidence(&project, "divider-comparison"),
                depends_on(&project, "ngspice"),
            ],
        })
        .expect("records");
    review
        .record(Decision::accept("plate-steel", "builder"))
        .expect("records");

    let invalidated = review.invalidate("ngspice");
    assert_eq!(
        invalidated,
        vec!["deck-generator".to_owned(), "ngspice".to_owned()],
        "the changed input and the decision that rested on it, and nothing else"
    );
    assert!(review.decision("ngspice").is_none());
    assert!(review.decision("deck-generator").is_none());
    assert!(
        review.decision("plate-steel").is_some(),
        "an unrelated decision is untouched"
    );
}

#[test]
fn a_private_contract_cannot_reach_the_portable_copy() {
    let mut review = Review::from_inventory(&Inventory::new(vec![item(
        "vendor-kit",
        "proprietary",
        "prohibited",
        &["read the kit"],
    )]));
    let error = review
        .record(Decision {
            item: "vendor-kit".to_owned(),
            obligations: vec![Obligation::new(
                ObligationKind::Approval,
                &["logic/"],
                "see the agreement at /home/builder/contracts/vendor-kit.pdf",
            )],
            accepted: true,
            recorded_by: "builder".to_owned(),
            evidence: Vec::new(),
        })
        .expect_err("an obligation carrying a local path is refused");
    match error {
        Error::Refused(reason) => {
            assert!(reason.contains("/home/builder/contracts/vendor-kit.pdf"));
        }
        other => panic!("expected a refusal naming the path, got {other:?}"),
    }
    assert!(review.decision("vendor-kit").is_none());
}

#[test]
fn an_item_outside_the_inventory_has_nothing_to_decide_about() {
    let mut review = Review::from_inventory(&Inventory::new(vec![item(
        "ngspice",
        "BSD-3-Clause",
        "permitted",
        &["compare the divider"],
    )]));
    let error = review
        .record(Decision::accept("not-declared", "builder"))
        .expect_err("a decision about an undeclared item is refused");
    assert!(matches!(error, Error::Refused(_)));

    let unnamed = review
        .record(Decision::accept("ngspice", "   "))
        .expect_err("a decision with no author is not a decision");
    assert!(matches!(unnamed, Error::Refused(_)));
}

/// 01-project: a draft whose required check depends on a subscription stays editable, saves, and
/// is blocked from adoption with the missing independent test named beside the operation; the
/// recorded decision survives a reopen; with the subscription service gone, citing a comparison
/// that never ran still blocks, and only the current result of the native alternative, run on
/// the same check, adopts the same draft.
#[test]
fn a_subscription_blocks_adoption_but_not_editing_until_an_alternative_is_verified() {
    use std::collections::BTreeMap;

    use lince_ailuros_package::Limits;
    use lince_ailuros_package::manifest::Role;
    use lince_ailuros_package::read::Archive;
    use lince_ailuros_package::write::Expectation;
    use lince_ailuros_project::dependencies::Change;
    use lince_ailuros_project::jobs::{self, Capability, JobKind, JobSpec, Jobs, Landed, Running};
    use lince_ailuros_project::session::{Edit, Local, SaveOutcome, Seed, Session};

    /// The runners left once the vendor service is removed: only the native heat solve.
    struct NativeOnly;

    impl Jobs for NativeOnly {
        fn capabilities(&self) -> Vec<Capability> {
            jobs::KINDS
                .into_iter()
                .map(|kind| {
                    if kind == JobKind::SteadyHeat {
                        Capability::available(kind.id())
                    } else {
                        Capability::unavailable(kind.id(), "the vendor service was removed")
                    }
                })
                .collect()
        }

        fn dispatch(&self, _spec: &JobSpec) -> Result<Running, Error> {
            Err(Error::Refused("this check is solved here".to_owned()))
        }

        fn cancel(&self, _running: &Running) -> Result<(), Error> {
            Ok(())
        }
    }

    let scratch = tempfile::tempdir().expect("a scratch directory");
    let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a blank project");
    let project = session.project().clone();
    let mut vendor = item(
        "vendor-thermal",
        "proprietary",
        "prohibited",
        &["repeat the housing temperature run"],
    );
    vendor.alternative = Some("native insulated-body comparison in stage 17".to_owned());
    let preview = session
        .preview(&Edit::Dependency(Change::Add(Box::new(vendor))))
        .expect("adding the tool previews");
    session.apply(preview).expect("the tool is declared");

    // Before adoption, its terms and replacement path stand beside the operation they affect.
    let undecided = session
        .review()
        .adoptable(Phase::Custom)
        .expect_err("an undecided tool blocks Custom");
    let one = undecided
        .iter()
        .find(|one| one.operation == "repeat the housing temperature run")
        .expect("the operation is named");
    assert_eq!(
        one.replacement.as_deref(),
        Some("native insulated-body comparison in stage 17")
    );
    assert_eq!(session.review().terms(&one.item), Some("proprietary"));
    assert_eq!(one.terms, "proprietary");
    let shown = one.to_string();
    for beside in [
        "repeat the housing temperature run",
        "terms: proprietary",
        "replacement: native insulated-body comparison in stage 17",
    ] {
        assert!(shown.contains(beside), "{beside} is not beside the operation: {shown}");
    }

    let subscription = Obligation::new(
        ObligationKind::Subscription,
        &["experiments/housing.json"],
        "the model only runs while the vendor subscription is active",
    );
    let preview = session
        .preview(&Edit::Dependency(Change::Record(Box::new(Decision {
            item: "vendor-thermal".to_owned(),
            obligations: vec![subscription.clone()],
            accepted: true,
            recorded_by: "builder".to_owned(),
            evidence: Vec::new(),
        }))))
        .expect("recording the decision previews");
    session.apply(preview).expect("the decision is recorded");

    // The draft saves; adoption is blocked and names the subscription and the replacement.
    let draft = scratch.path().join("Head.ailuros");
    let blocked = match session
        .save_revision(&draft, Expectation::absent())
        .expect("the save runs")
    {
        SaveOutcome::Blocked { receipt, blocked } => {
            assert!(receipt.is_some(), "the bytes are durable");
            blocked
        }
        other => panic!("expected a blocked adoption, got {other:?}"),
    };
    let one = blocked
        .iter()
        .find(|one| one.operation == "repeat the housing temperature run")
        .expect("the affected operation is named");
    assert!(one.reason.contains("subscription"), "{}", one.reason);
    assert!(
        one.reason
            .contains("no independent procedure has been shown to pass without it"),
        "the missing independent test is named: {}",
        one.reason
    );
    assert_eq!(
        one.replacement.as_deref(),
        Some("native insulated-body comparison in stage 17")
    );
    assert_eq!(session.base(), None, "nothing was adopted");

    // The draft stays editable while blocked.
    session
        .stage_source(
            "experiments/housing.json",
            b"{\n  \"schema\": \"ailuros.experiment/1\",\n  \"probes\": []\n}\n".to_vec(),
            Role::Source,
        )
        .expect("the draft takes another source");

    // Reopened elsewhere, the recorded subscription still blocks the same operation.
    let mut archive = Archive::open_path(&draft).expect("the draft opens");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    let decision = reopened
        .review()
        .decision("vendor-thermal")
        .expect("the decision travelled");
    assert_eq!(decision.obligations, vec![subscription.clone()]);
    assert!(
        reopened
            .review()
            .adoptable(Phase::Custom)
            .expect_err("still blocked after reopening")
            .iter()
            .any(|one| one.reason.contains("subscription"))
    );

    // The subscription service is removed. A cited comparison that never ran verifies nothing.
    session.offer(&NativeOnly);
    let unverified = scratch.path().join("Head-unverified.ailuros");
    let record = |session: &mut Session, evidence: ObjectRef| {
        let preview = session
            .preview(&Edit::Dependency(Change::Record(Box::new(Decision {
                item: "vendor-thermal".to_owned(),
                obligations: vec![subscription.clone()],
                accepted: true,
                recorded_by: "builder".to_owned(),
                evidence: vec![evidence],
            }))))
            .expect("recording the replacement previews");
        session.apply(preview).expect("the replacement is recorded");
    };
    record(&mut session, evidence(&project, "insulated-body-comparison"));
    match session
        .save_revision(&unverified, Expectation::absent())
        .expect("the save runs")
    {
        SaveOutcome::Blocked { blocked, .. } => assert!(
            blocked.iter().any(|one| {
                one.operation == "repeat the housing temperature run"
                    && one.reason.contains("no independent procedure")
            }),
            "a reference to a missing comparison still blocks: {blocked:?}"
        ),
        other => panic!("an unrun alternative must not adopt, got {other:?}"),
    }
    assert_eq!(session.base(), None, "nothing was adopted");

    // The native alternative runs on the same check here, and its current result is cited.
    let read = BTreeMap::from([(
        "experiments/housing.json".to_owned(),
        session.read_set()["experiments/housing.json"].clone(),
    )]);
    let spec = JobSpec::new(
        JobKind::SteadyHeat,
        read,
        serde_json::json!({ "experiment": "housing" }),
    );
    let result = match session
        .run_local(spec, |inputs| {
            assert!(inputs.contains_key("experiments/housing.json"));
            Ok(JobKind::SteadyHeat
                .outputs()
                .iter()
                .map(|name| ((*name).to_owned(), b"insulated body within limits\n".to_vec()))
                .collect())
        })
        .expect("the native alternative solves")
    {
        Local::Landed(Landed::Current { result }) => result,
        other => panic!("the alternative lands current, got {other:?}"),
    };
    record(&mut session, result);
    let adopted = scratch.path().join("Head-adopted.ailuros");
    match session
        .save_revision(&adopted, Expectation::absent())
        .expect("the save runs")
    {
        SaveOutcome::Saved { revision, .. } => {
            assert_eq!(session.base(), Some(&revision), "the draft is adopted");
        }
        other => panic!("expected the verified alternative to unblock adoption, got {other:?}"),
    }
    assert!(
        session.bytes_of("experiments/housing.json").is_some(),
        "the edit made while blocked is in the adopted revision"
    );
}

/// Openness line 79: the recipient copy is rebuilt from permitted assets only. A payload whose
/// terms are unreviewed is withheld by its exact bytes, naming its item; a derived member made
/// from it is named as broken, not shipped as if whole; the author's sources are untouched.
#[test]
fn a_recipient_copy_is_rebuilt_from_permitted_assets_and_its_references_checked_again() {
    use lince_ailuros_package::manifest::Role;
    use lince_ailuros_project::dependencies::Change;
    use lince_ailuros_project::session::{Edit, Seed, Session, sha256_hex};

    let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a blank project");
    let table = b"sample_id,length_mm,width_mm,thickness_mm,mass_g\nC1,100.00,20.00,2.00,10.00\n";
    let payload = "evidence/materials/coupon-c1.csv";
    session
        .stage_source(payload, table.to_vec(), Role::Source)
        .expect("the supplier's table stages");
    session
        .stage_derived(
            "evidence/fit/coupon-fit.txt",
            b"fitted from C1\n".to_vec(),
            vec![payload.to_owned()],
            "lince fit 1".to_owned(),
        )
        .expect("the fit stages");
    let mut supplied = item("supplier-table", "unknown", "unknown", &["fit the coupon model"]);
    supplied.sha256 = Some(sha256_hex(table));
    let preview = session
        .preview(&Edit::Dependency(Change::Add(Box::new(supplied.clone()))))
        .expect("declaring the table previews");
    session.apply(preview).expect("the table is declared");

    let before = session.sources().clone();
    let copy = session.recipient_copy();
    assert_eq!(copy.withheld, [(payload.to_owned(), "supplier-table".to_owned())]);
    assert!(!copy.members.contains_key(payload));
    assert!(
        copy.broken
            .iter()
            .any(|b| b.contains("evidence/fit/coupon-fit.txt") && b.contains(payload)),
        "{:?}",
        copy.broken
    );
    assert!(copy.needs_review.iter().any(|op| op == "fit the coupon model"));
    assert!(copy.members.keys().any(|p| p.ends_with(".kicad_sch")), "the sheet travels");
    assert_eq!(session.sources(), &before, "the author's copy is untouched");

    // A replacement also stays out if the first revision was never approved.
    let changed = b"sample_id,length_mm,width_mm,thickness_mm,mass_g\nC1,101.00,20.00,2.00,10.00\n";
    session.stage_source(payload, changed.to_vec(), Role::Source).unwrap();
    assert_eq!(session.recipient_copy().withheld, copy.withheld);
    session.stage_source(payload, table.to_vec(), Role::Source).unwrap();

    let change = |session: &mut Session, change| {
        let preview = session.preview(&Edit::Dependency(change)).unwrap();
        session.apply(preview).unwrap();
    };
    let accept = || Change::Record(Box::new(Decision::accept("supplier-table", "builder")));
    supplied.license = "CC0-1.0".into();
    supplied.redistribution = "permitted".into();
    change(&mut session, Change::Add(Box::new(supplied.clone())));
    change(&mut session, accept());
    assert!(session.recipient_copy().members.contains_key(payload));

    // The old approval still exists. Even after restoring the review from the project,
    // it covers only the old bytes. The fit needs review and the sheet is unaffected.
    session.stage_source(payload, changed.to_vec(), Role::Source).unwrap();
    session.reload_review().unwrap();
    let before = session.sources().clone();
    let copy = session.recipient_copy();
    assert_eq!(copy.withheld, [(payload.to_owned(), "supplier-table".to_owned())]);
    assert!(!copy.members.contains_key(payload));
    assert_eq!(copy.needs_review, ["fit the coupon model"]);
    assert!(copy.broken.iter().any(|why| why.contains("coupon-fit.txt") && why.contains(payload)));
    assert!(copy.members.keys().any(|path| path.ends_with(".kicad_sch")));
    assert_eq!(session.sources(), &before);

    supplied.sha256 = Some(sha256_hex(changed));
    change(&mut session, Change::Add(Box::new(supplied)));
    assert!(!session.recipient_copy().members.contains_key(payload));
    change(&mut session, accept());
    let copy = session.recipient_copy();
    assert_eq!(copy.members[payload].bytes.as_slice(), changed);
    assert!(copy.needs_review.is_empty());

    session.undo().unwrap();
    assert!(!session.recipient_copy().members.contains_key(payload));
    session.redo().unwrap();
    assert!(session.recipient_copy().members.contains_key(payload));
}

/// Openness line 85: a design uses a borrowed symbol, a separate library collection and a model
/// whose terms are unknown. Each takes its own decision and recording one moves no other. The
/// permitted symbol travels with its notice; the collection is accepted for use but carries a
/// royalty, so it runs locally and stays out of the copy; the unverified model is withheld, and
/// the operation it served is named as unavailable, both for the recipient and for adoption.
#[test]
fn a_symbol_a_collection_and_an_unknown_model_take_distinct_decisions() {
    use lince_ailuros_package::manifest::Role;
    use lince_ailuros_project::dependencies::Change;
    use lince_ailuros_project::session::{Edit, Seed, Session, sha256_hex};

    let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a blank project");
    let symbol: (&str, &[u8]) = ("electronics/vendor/regulator.symbol", b"regulator symbol, upstream rev 4\n");
    let collection: (&str, &[u8]) = ("electronics/vendor/passives.collection", b"passives collection 2026.1\n");
    let model: (&str, &[u8]) = ("electronics/vendor/regulator.cir", b"* regulator model, terms unknown\n");
    for (path, bytes) in [symbol, collection, model] {
        session
            .stage_source(path, bytes.to_vec(), Role::Source)
            .expect("the payload stages");
    }
    session
        .stage_derived(
            "experiments/regulator-sweep.result",
            b"swept with the vendor model\n".to_vec(),
            vec![model.0.to_owned()],
            "lince sweep 1".to_owned(),
        )
        .expect("the sweep stages");

    fn change(session: &mut Session, change: Change) {
        let preview = session
            .preview(&Edit::Dependency(change))
            .expect("the change previews");
        session.apply(preview).expect("the change applies");
    }
    for (id, license, redistribution, affects, bytes) in [
        ("regulator-symbol", "CC-BY-SA-4.0", "permitted with attribution", "open the sheet", symbol.1),
        ("passives-collection", "proprietary", "royalty per copy", "place the passives", collection.1),
        ("regulator-model", "unknown", "unverified", "run the regulator transient", model.1),
    ] {
        let mut declared = item(id, license, redistribution, &[affects]);
        declared.sha256 = Some(sha256_hex(bytes));
        change(&mut session, Change::Add(Box::new(declared)));
    }

    let notice = Obligation::new(
        ObligationKind::RetainNotice,
        &[symbol.0],
        "keep the upstream copyright notice with the regulator symbol",
    );
    let royalty = Obligation::new(
        ObligationKind::Royalty,
        &[collection.0],
        "a royalty is owed for every copy passed on",
    );
    let record = |session: &mut Session, decision: Decision| {
        change(session, Change::Record(Box::new(decision)));
    };
    record(&mut session, Decision {
        item: "regulator-symbol".to_owned(),
        obligations: vec![notice.clone()],
        accepted: true,
        recorded_by: "builder".to_owned(),
        evidence: Vec::new(),
    });
    let model_before = session.review().status("regulator-model");
    record(&mut session, Decision {
        item: "passives-collection".to_owned(),
        obligations: vec![royalty],
        accepted: true,
        recorded_by: "builder".to_owned(),
        evidence: Vec::new(),
    });

    // Three decisions, never one: the symbol and the collection are each decided, and deciding
    // them left the model exactly as undecided as it was.
    let review = session.review();
    assert_eq!(review.status("regulator-symbol").included, Tri::Yes);
    assert_eq!(review.status("passives-collection").available, Tri::Yes);
    assert_eq!(review.status("regulator-model"), model_before);
    assert_eq!(review.status("regulator-model").included, Tri::Unknown);
    assert!(review.decision("regulator-model").is_none());

    // The copy: the symbol travels with its notice; the collection and the model stay behind,
    // each naming its item; the sweep made from the model is named as broken.
    let copy = session.recipient_copy();
    assert!(copy.members.contains_key(symbol.0));
    assert!(copy.notices.contains(&notice));
    assert!(copy.withheld.contains(&(collection.0.to_owned(), "passives-collection".to_owned())));
    assert!(copy.withheld.contains(&(model.0.to_owned(), "regulator-model".to_owned())));
    assert!(
        copy.broken
            .iter()
            .any(|b| b.starts_with("experiments/regulator-sweep.result") && b.contains(model.0)),
        "{:?}",
        copy.broken
    );

    // The operation the model served is the one that becomes unavailable.
    assert!(copy.needs_review.iter().any(|op| op == "run the regulator transient"));
    assert!(!copy.needs_review.iter().any(|op| op == "open the sheet"));
    let blocked = session
        .review()
        .adoptable(Phase::Custom)
        .expect_err("an unverified model blocks adoption from Custom onward");
    let one = blocked
        .iter()
        .find(|one| one.item == "regulator-model")
        .expect("the model is named");
    assert_eq!(one.operation, "run the regulator transient");
    assert!(
        blocked.iter().all(|one| one.item != "regulator-symbol"),
        "the permitted symbol blocks nothing"
    );
}

/// Openness line 78: the published study's two external tool entries stay incomplete
/// inventories. Opening it reads both under `requirements/`, leaves each undecided rather than
/// accepted from its licence label, blocks adoption from Custom naming each tool's operation,
/// withholds neither less nor more than the review says, keeps the inventory's bytes as they
/// arrived, and refuses a decision nobody signed.
#[test]
fn the_published_study_keeps_its_two_tool_entries_as_incomplete_inventories() {
    use lince_ailuros_package::Limits;
    use lince_ailuros_package::read::Archive;
    use lince_ailuros_project::dependencies::Change;
    use lince_ailuros_project::session::{Edit, Session};

    const STUDY: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/trails/final/ailuros/examples/Divider-study.ailuros"
    );
    let mut archive = Archive::open_path(std::path::Path::new(STUDY)).expect("the study opens");
    let (session, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
    let inventory = session
        .bytes_of("requirements/dependencies.json")
        .expect("the inventory travelled")
        .to_vec();

    let review = session.review();
    assert_eq!(review.items(), ["kicad-cli", "ngspice"]);
    for tool in ["kicad-cli", "ngspice"] {
        assert!(review.decision(tool).is_none(), "{tool} carries no decision");
        let status = review.status(tool);
        assert_eq!(status.included, Tri::Unknown, "{tool}: a label is not an acceptance");
        assert_eq!(status.available, Tri::Unknown, "{tool}");
        assert_eq!(status.independent, Tri::No, "{tool}: no replacement has passed");
    }
    let blocked = review
        .adoptable(Phase::Custom)
        .expect_err("undecided tools block adoption from Custom");
    for (tool, operation) in [
        ("ngspice", "repeat operating point"),
        ("kicad-cli", "repeat board checks"),
    ] {
        assert!(
            blocked
                .iter()
                .any(|one| one.item == tool && one.operation == operation),
            "{tool} blocks {operation}: {blocked:?}"
        );
    }
    review
        .adoptable(Phase::Commodity)
        .expect("Commodity blocks nothing");
    let shared = review.shareable();
    assert_eq!(shared.excluded, ["kicad-cli", "ngspice"]);
    assert!(session.bytes_of("requirements/decisions.json").is_none());

    // A decision with no builder is no decision.
    let unsigned = session.preview(&Edit::Dependency(Change::Record(Box::new(Decision {
        item: "ngspice".to_owned(),
        obligations: Vec::new(),
        accepted: true,
        recorded_by: " ".to_owned(),
        evidence: Vec::new(),
    }))));
    assert!(
        matches!(unsigned, Err(Error::Refused(_))),
        "an unsigned decision is refused: {unsigned:?}"
    );
    assert_eq!(
        session.bytes_of("requirements/dependencies.json"),
        Some(inventory.as_slice()),
        "the example entries are kept as they arrived"
    );
}

/// Openness line 88: from Custom onward every required operation keeps a way to be performed.
/// Two CAM tools can fabricate the board; the vendor's can no longer be obtained and its bytes
/// never travelled. While the open one remains, the design adopts. Once the open one is removed,
/// the last way to fabricate the board is gone: the save keeps the draft but withholds adoption,
/// naming the operation and the vendor tool responsible, and the revision adopted before opens
/// with its decisions intact. A replacement procedure that passed restores a way.
#[test]
fn acceptance_is_withheld_when_the_last_way_to_fabricate_disappears() {
    use lince_ailuros_package::Limits;
    use lince_ailuros_package::read::Archive;
    use lince_ailuros_package::write::Expectation;
    use lince_ailuros_project::dependencies::Change;
    use lince_ailuros_project::session::{Edit, SaveOutcome, Seed, Session};

    fn change(session: &mut Session, change: Change) {
        let preview = session
            .preview(&Edit::Dependency(change))
            .expect("the change previews");
        session.apply(preview).expect("the change applies");
    }
    let operation = "fabricate the board";
    let mut vendor = item("shop-cam", "proprietary", "prohibited", &[operation]);
    vendor.source = "unavailable".to_owned();
    vendor.included = false;
    vendor.alternative = Some("open CAM rerun of the same revision".to_owned());
    let open = item("open-cam", "GPL-3.0-or-later", "permitted", &[operation]);

    let scratch = tempfile::tempdir().expect("a scratch directory");
    let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a blank project");
    for declared in [vendor.clone(), open] {
        let id = declared.id.clone();
        change(&mut session, Change::Add(Box::new(declared)));
        change(
            &mut session,
            Change::Record(Box::new(Decision::accept(&id, "builder"))),
        );
    }

    // The open tool is still a way: the design adopts.
    let first = scratch.path().join("Head.ailuros");
    let adopted = match session
        .save_revision(&first, Expectation::absent())
        .expect("the save runs")
    {
        SaveOutcome::Saved { revision, .. } => revision,
        other => panic!("a design with a way to fabricate adopts, got {other:?}"),
    };

    // The open tool is removed: the vendor tool was the last way, and it is gone.
    change(
        &mut session,
        Change::Remove {
            item: "open-cam".to_owned(),
        },
    );
    let second = scratch.path().join("Head-2.ailuros");
    let blocked = match session
        .save_revision(&second, Expectation::absent())
        .expect("the save runs")
    {
        SaveOutcome::Blocked { receipt, blocked } => {
            assert!(receipt.is_some(), "the draft is kept");
            blocked
        }
        other => panic!("losing the last way must withhold adoption, got {other:?}"),
    };
    let one = blocked
        .iter()
        .find(|one| one.operation == operation)
        .expect("the blocked operation is named");
    assert_eq!(one.item, "shop-cam", "with the dependency responsible");
    assert!(
        one.reason.contains("the last way to fabricate the board is gone"),
        "{}",
        one.reason
    );
    assert_eq!(
        one.replacement.as_deref(),
        Some("open CAM rerun of the same revision")
    );
    assert_eq!(session.base(), Some(&adopted), "the earlier adoption stands");

    // The revision adopted before is intact, with both decisions.
    let mut archive = Archive::open_path(&first).expect("the earlier revision opens");
    let (earlier, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    assert!(earlier.review().decision("open-cam").is_some());
    assert!(earlier.review().decision("shop-cam").is_some());
    earlier
        .review()
        .adoptable(Phase::Custom)
        .expect("the earlier revision still has its way");

    // A replacement procedure that passed is a way again.
    let project = ProjectId("Head".to_owned());
    let mut review = Review::from_inventory(&Inventory::new(vec![vendor]));
    review
        .record(Decision {
            evidence: vec![evidence(&project, "open-cam-rerun")],
            ..Decision::accept("shop-cam", "builder")
        })
        .expect("the replacement is recorded");
    review
        .adoptable(Phase::Custom)
        .expect("a passing replacement restores the way");
}
