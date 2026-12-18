//! 01-project: a person attaches requirements with units, operating conditions, tolerances, a
//! verification method and evidence; one requirement is followed both ways through its part,
//! analysis, drawing and trial; and its unknowns and conflicts are shown before a build is
//! accepted, in the handoff itself. Everything is one guarded edit, undone, saved and reopened.
//!
//! The expected findings are written out by hand from the values the test types, not read back
//! from the review under test.

use lince_ailuros_package::Limits;
use lince_ailuros_package::manifest::Role;
use lince_ailuros_package::read::Archive;
use lince_ailuros_project::acceptance::Method;
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::requirements::{
    Bound, Change, Condition, Evidence, Finding, Requirement, Requirements, Trace, TraceKind,
};
use lince_ailuros_project::session::{Edit, Expectation, Recipient, SaveOutcome, Seed, Session};
use lince_scene::doc::{Definition, DefinitionKind, DocOp, Placement, Pose};
use lince_scene::ids::{ObjectId, RevisionId as SceneRevisionId, SlotId};
use lince_scene::model::Text;
use tempfile::tempdir;

fn apply(session: &mut Session, change: Change) {
    let preview = session
        .preview(&Edit::Requirement(change))
        .unwrap_or_else(|why| panic!("the requirement edit previews: {why}"));
    assert_eq!(
        preview.sources,
        vec!["requirements/requirements.json".to_owned()]
    );
    session.apply(preview).expect("it applies");
}

fn refused(session: &Session, change: Change) -> String {
    match session.preview(&Edit::Requirement(change)) {
        Err(why) => why.to_string(),
        Ok(_) => panic!("expected a refusal"),
    }
}

fn requirement(id: &str, bound: &str, conditions: &str, method: Method) -> Requirement {
    Requirement {
        id: id.to_owned(),
        statement: "The divider output stays near half the supply".to_owned(),
        quantity: "output voltage".to_owned(),
        unit: "V".to_owned(),
        bound: Bound::parse(bound).expect("a bound"),
        conditions: Condition::parse_list(conditions).expect("conditions"),
        method,
        evidence: Vec::new(),
        traces: Vec::new(),
    }
}

fn finding(requirement: &str, what: &str) -> Finding {
    Finding {
        requirement: requirement.to_owned(),
        what: what.to_owned(),
    }
}

fn trace(session: &mut Session, id: &str, kind: TraceKind, object: &ObjectRef) {
    apply(
        session,
        Change::Trace {
            requirement: id.to_owned(),
            trace: Trace {
                kind,
                object: object.clone(),
            },
        },
    );
}

#[test]
fn a_requirement_is_attached_traced_both_ways_and_reviewed_before_a_build_is_accepted() {
    let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a project");
    let project = session.project().clone();
    // An analysis recipe and a trial's record, members of the revision.
    session
        .stage_source(
            "experiments/divider.json",
            b"{\n  \"schema\": \"ailuros.experiment/1\",\n  \"probes\": []\n}\n".to_vec(),
            Role::Source,
        )
        .expect("the recipe stages");
    session
        .stage_source(
            "evidence/trial-1.csv",
            b"run,volts\n1,2.50\n".to_vec(),
            Role::Reference,
        )
        .expect("the trial record stages");
    // The divider part, placed once.
    let (design, slot) = (SceneRevisionId::generate(), SlotId::generate());
    let preview = session
        .preview(&Edit::Scene(vec![
            DocOp::Define {
                key: design,
                definition: Definition {
                    part: ObjectId::generate(),
                    name: Text::from("Divider"),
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
        ]))
        .expect("the part previews");
    session.apply(preview).expect("the part is placed");
    let part = ObjectRef::new(
        project.clone(),
        Vec::new(),
        Discipline::Assembly,
        ObjectKey::Placement(slot),
    )
    .expect("a part reference");
    let source = |path: &str| ObjectRef::source(&project, path).expect("a source reference");
    let (analysis, drawing, trial) = (
        source("experiments/divider.json"),
        source("electronics/Head.kicad_sch"),
        source("evidence/trial-1.csv"),
    );

    // Attached with its unit, its two operating conditions, its tolerance and its method; until
    // it is traced and measured, three things are unknown and nothing conflicts.
    let r1 = requirement("R1", "2.5 ± 0.1", "supply 4.5..5.5 V; ambient 0..40 °C", Method::Test);
    apply(&mut session, Change::Add(r1.clone()));
    let review = session.requirement_review().expect("a review");
    assert_eq!(
        review.unknowns,
        vec![
            finding("R1", "not verified: no evidence is attached"),
            finding("R1", "traced to no part"),
            finding("R1", "verified by test but traced to no trial"),
        ]
    );
    assert!(review.conflicts.is_empty() && review.accepts());
    assert_eq!(
        session.requirements().expect("read").get("R1").expect("R1").line(),
        "R1 output voltage 2.5 ± 0.1 V · supply 4.5..5.5 V · ambient 0..40 °C · by test"
    );

    // Traced to its part, analysis, drawing and trial, and measured inside its tolerance.
    for (kind, object) in [
        (TraceKind::Trial, &trial),
        (TraceKind::Drawing, &drawing),
        (TraceKind::Part, &part),
        (TraceKind::Analysis, &analysis),
    ] {
        trace(&mut session, "R1", kind, object);
    }
    apply(
        &mut session,
        Change::Attach {
            requirement: "R1".to_owned(),
            evidence: Evidence::measured("evidence/trial-1.csv", "2.45..2.55", "V")
                .expect("a measurement"),
        },
    );
    let review = session.requirement_review().expect("a review");
    assert_eq!(review.unknowns, Vec::<Finding>::new());
    assert_eq!(review.conflicts, Vec::<Finding>::new());

    // Both directions: the requirement reaches its four objects in kind order, and the part and
    // the trial each lead back to it.
    let set = session.requirements().expect("read");
    assert_eq!(
        set.forward("R1").expect("R1"),
        vec![
            (TraceKind::Part, &part),
            (TraceKind::Analysis, &analysis),
            (TraceKind::Drawing, &drawing),
            (TraceKind::Trial, &trial),
        ]
    );
    let back: Vec<(&str, TraceKind)> = set
        .backward(&part)
        .into_iter()
        .map(|(r, kind)| (r.id.as_str(), kind))
        .collect();
    assert_eq!(back, [("R1", TraceKind::Part)]);
    assert_eq!(set.backward(&trial)[0].1, TraceKind::Trial);
    assert!(set.backward(&source("electronics/Head.kicad_pro")).is_empty());

    // A second requirement on the same quantity, under overlapping supply, that cannot hold with
    // the first; a third under a supply the first never sees, which conflicts with neither.
    apply(
        &mut session,
        Change::Add(requirement("R2", "≥ 2.7", "supply 5..6 V", Method::Analysis)),
    );
    apply(
        &mut session,
        Change::Add(requirement("R3", ">= 2.7", "supply 6..7 V", Method::Analysis)),
    );
    // R2 measured below its bound; R3 measured in another unit.
    for (id, measured, unit) in [("R2", "2.5..2.6", "V"), ("R3", "2800", "mV")] {
        apply(
            &mut session,
            Change::Attach {
                requirement: id.to_owned(),
                evidence: Evidence::measured("evidence/trial-1.csv", measured, unit)
                    .expect("a measurement"),
            },
        );
    }
    let review = session.requirement_review().expect("a review");
    assert_eq!(
        review.conflicts,
        vec![
            finding(
                "R1 and R2",
                "output voltage 2.5 ± 0.1 V and ≥ 2.7 V cannot both hold under overlapping \
                 conditions"
            ),
            finding(
                "R2",
                "evidence evidence/trial-1.csv measured 2.5..2.6 V, outside ≥ 2.7 V"
            ),
            finding("R3", "evidence evidence/trial-1.csv is in mV, the requirement in V"),
        ]
    );
    assert!(!review.accepts());
    assert!(review.unknowns.iter().all(|f| f.requirement != "R1"));
    assert!(
        review
            .unknowns
            .contains(&finding("R2", "verified by analysis but traced to no analysis"))
    );

    // The handoff of this build shows the same unknowns and conflicts, and is not accepted.
    let handoff = session
        .prepare_handoff(&Recipient {
            id: "workshop".to_owned(),
            operations: Vec::new(),
            services: false,
            local_libraries: false,
            tokens: false,
        })
        .expect("a handoff");
    assert_eq!(handoff.requirements, review);
    assert!(!handoff.requirements.accepts());

    // A straddling measurement is unknown, not a conflict; undo takes it back.
    apply(
        &mut session,
        Change::Attach {
            requirement: "R1".to_owned(),
            evidence: Evidence::measured("evidence/trial-1.csv", "2.55 ± 0.1", "V")
                .expect("a measurement"),
        },
    );
    let review_after = session.requirement_review().expect("a review");
    assert_eq!(
        review_after
            .unknowns
            .iter()
            .filter(|f| f.requirement == "R1")
            .collect::<Vec<_>>(),
        [&finding(
            "R1",
            "evidence evidence/trial-1.csv measured 2.45..2.65 V, which straddles 2.5 ± 0.1 V"
        )]
    );
    assert_eq!(review_after.conflicts, review.conflicts);
    session.undo().expect("undo");
    assert_eq!(session.requirement_review().expect("a review"), review);

    // A trace to a part this revision does not hold is unknown.
    let gone = ObjectRef::new(
        project.clone(),
        Vec::new(),
        Discipline::Assembly,
        ObjectKey::Placement(SlotId::generate()),
    )
    .expect("a reference");
    trace(&mut session, "R3", TraceKind::Part, &gone);
    let review_gone = session.requirement_review().expect("a review");
    assert!(
        review_gone
            .unknowns
            .iter()
            .any(|f| f.requirement == "R3"
                && f.what.ends_with("which this revision does not hold")),
        "{review_gone}"
    );
    session.undo().expect("undo");

    // Refused by name, nothing changed.
    let generation = session.generation();
    assert!(refused(&session, Change::Add(r1)).contains("exists already"));
    let twice = Change::Trace {
        requirement: "R1".to_owned(),
        trace: Trace {
            kind: TraceKind::Part,
            object: part.clone(),
        },
    };
    assert!(refused(&session, twice).contains("traced to that part already"));
    let nowhere = Change::Untrace {
        requirement: "R9".to_owned(),
        trace: Trace {
            kind: TraceKind::Part,
            object: part.clone(),
        },
    };
    assert!(refused(&session, nowhere).contains("there is no requirement R9"));
    let backwards = requirement("R4", "≤ 3", "supply 6..5 V", Method::Inspection);
    assert!(refused(&session, Change::Add(backwards)).contains("runs backwards"));
    assert!(Bound::parse("about 2").is_err());
    assert!(Condition::parse_list("supply five volts").is_err());
    assert_eq!(session.generation(), generation);

    // Saved and reopened: the same requirements, traces and evidence.
    let saved = session.requirements().expect("read");
    let dir = tempdir().expect("a scratch directory");
    let path = dir.path().join("Head.ailuros");
    assert!(matches!(
        session.save_revision(&path, Expectation::absent()),
        Ok(SaveOutcome::Saved { .. })
    ));
    let bytes = std::fs::read(&path).expect("the archive");
    let mut archive = Archive::from_bytes(bytes).expect("a readable archive");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    let back_again = reopened.requirements().expect("read");
    assert_eq!(back_again, saved);
    assert_eq!(
        Requirements::read(&back_again.write().expect("writes")).expect("reads"),
        saved
    );
    assert_eq!(reopened.requirement_review().expect("a review"), review);
}
