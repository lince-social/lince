//! Authoring.lingua: dependencies run from object fields and sources to results, and from
//! results to deliveries. A changed value makes its consumers stale transitively and leaves the
//! rest alone; work is reused only when its inputs match exactly, after the grant is checked;
//! prior evidence keeps the revision it ran at; and a late result is shown against its own
//! inputs and never replaces a newer one.
//!
//! The expected stale sets follow from which file or object each target read, written down
//! here; the expected input bytes are the ones the session staged before the edit.

use std::collections::{BTreeMap, BTreeSet};

use lince_ailuros_package::Limits;
use lince_ailuros_package::manifest::Role;
use lince_ailuros_package::read::Archive;
use lince_ailuros_project::Error;
use lince_ailuros_project::jobs::{
    self, Capability, JobKind, JobSpec, Jobs, Landed, Outcome, Reply, Running,
};
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::{
    Edit, Local, Reads, Seed, Session, Started, WorkState,
};
use lince_ecad::kicad::edit::{Change, Edit as KicadEdit, Target};
use lince_ecad::kicad::sheet::SheetFile;
use lince_scene::doc::{
    Coordinate, Decimal, Definition, DefinitionKind, DocOp, Placement, Pose,
};
use lince_scene::ids::{ObjectId, RevisionId as SceneRevisionId, SlotId};
use lince_scene::model::Text;

const STUDY_ARCHIVE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/final/ailuros/examples/Divider-study.ailuros"
);
const BOARD_PATH: &str = "electronics/divider.kicad_pcb";
const SHEET_PATH: &str = "electronics/divider.kicad_sch";

/// A runner that serves exactly the kinds it is given.
struct Only {
    kinds: Vec<JobKind>,
    next: std::cell::Cell<u64>,
}

impl Only {
    fn new(kinds: &[JobKind]) -> Only {
        Only {
            kinds: kinds.to_vec(),
            next: std::cell::Cell::new(0),
        }
    }
}

impl Jobs for Only {
    fn capabilities(&self) -> Vec<Capability> {
        jobs::KINDS
            .into_iter()
            .map(|kind| {
                if self.kinds.contains(&kind) {
                    Capability::available(kind.id())
                } else {
                    Capability::unavailable(kind.id(), "no provider is configured")
                }
            })
            .collect()
    }

    fn dispatch(&self, spec: &JobSpec) -> Result<Running, Error> {
        let id = self.next.get() + 1;
        self.next.set(id);
        Ok(Running {
            id,
            kind: spec.kind,
            read_digest: spec.read_digest(),
        })
    }

    fn cancel(&self, _running: &Running) -> Result<(), Error> {
        Ok(())
    }
}

fn completed(running: &Running) -> Reply {
    Reply {
        running: running.clone(),
        outcome: Outcome::Completed {
            outputs: running
                .kind
                .outputs()
                .iter()
                .map(|name| ((*name).to_owned(), b"ok\n".to_vec()))
                .collect(),
            diagnostics: Vec::new(),
            tool: None,
        },
    }
}

fn study() -> Session {
    let mut archive =
        Archive::open_path(std::path::Path::new(STUDY_ARCHIVE)).expect("the study opens");
    Session::open(&mut archive, Limits::DEFAULT)
        .expect("it opens")
        .0
}

fn read_of(session: &Session, path: &str) -> BTreeMap<String, String> {
    let digest = session.read_set()[path].clone();
    BTreeMap::from([(path.to_owned(), digest)])
}

fn experiment(session: &Session, id: &str) -> ObjectRef {
    ObjectRef::new(
        session.project().clone(),
        Vec::new(),
        Discipline::Experiments,
        ObjectKey::Experiment { id: id.to_owned() },
    )
    .expect("complete")
}

/// R2's value on the sheet, as one KiCad edit.
fn set_r2(session: &Session, value: &str) -> Edit {
    let sheet = SheetFile::parse(
        "divider.kicad_sch",
        session.bytes_of(SHEET_PATH).expect("the sheet is staged"),
    )
    .expect("the sheet parses");
    let r2 = sheet.symbol_by_reference("R2").expect("R2").uuid.clone();
    Edit::Sheet(KicadEdit {
        file: "divider.kicad_sch".to_owned(),
        target: Target::SymbolProperty {
            uuid: r2,
            key: "Value".to_owned(),
        },
        change: Change::SetProperty {
            value: value.to_owned(),
        },
    })
}

/// The derived members of the study made from `path`: they read it too.
fn derived_from(session: &Session, path: &str) -> BTreeSet<ObjectRef> {
    session
        .sources()
        .iter()
        .filter(|(_, staged)| {
            staged.role == Role::Derived && staged.inputs.iter().any(|input| input == path)
        })
        .map(|(derived, _)| experiment(session, derived))
        .collect()
}

#[test]
fn a_changed_value_reaches_results_and_deliveries_transitively_and_no_further() {
    let mut session = study();
    let ideal = session
        .track_result("ideal-sheet", read_of(&session, SHEET_PATH))
        .expect("tracked");
    let copper = session
        .track_result("copper-check", read_of(&session, BOARD_PATH))
        .expect("tracked");
    let interpretation = experiment(&session, "interpretation");
    session
        .track_consumer(
            &interpretation,
            "interpretation",
            &Reads {
                results: vec![ideal.clone()],
                ..Reads::default()
            },
        )
        .expect("the interpretation consumes the sheet result");
    let handoff = ObjectRef::source(session.project(), "release/handoff.json").expect("complete");
    session
        .track_delivery(
            &handoff,
            &Reads {
                results: vec![interpretation.clone(), copper.clone()],
                ..Reads::default()
            },
        )
        .expect("the handoff delivers both");
    assert_eq!(session.deliveries(), vec![handoff.clone()]);
    assert_eq!(session.consumers(&ideal), vec![interpretation.clone()]);

    // Edges that cannot hold are refused, and change nothing.
    let cycle = session.track_consumer(
        &ideal,
        "ideal-sheet",
        &Reads {
            sources: vec![SHEET_PATH.to_owned()],
            results: vec![handoff.clone()],
            ..Reads::default()
        },
    );
    assert!(matches!(cycle, Err(Error::Refused(why)) if why.contains("cycle")));
    let unknown = experiment(&session, "never-tracked");
    assert!(
        session
            .track_consumer(
                &interpretation,
                "interpretation",
                &Reads {
                    results: vec![unknown],
                    ..Reads::default()
                },
            )
            .is_err()
    );
    assert_eq!(session.consumers(&ideal), vec![interpretation.clone()]);
    assert!(session.stale_results().is_empty(), "nothing moved yet");

    // R2's value: the sheet result, what consumes it and the delivery go stale; the board
    // result does not, though the same delivery consumes it.
    let preview = session.preview(&set_r2(&session, "2k2")).expect("previews");
    let stale: BTreeSet<ObjectRef> = preview.stale.iter().cloned().collect();
    for expected in [&ideal, &interpretation, &handoff] {
        assert!(stale.contains(expected), "{expected} is stale: {stale:?}");
    }
    assert!(!stale.contains(&copper), "the board result is untouched");
    let allowed: BTreeSet<ObjectRef> = [ideal.clone(), interpretation.clone(), handoff.clone()]
        .into_iter()
        .chain(derived_from(&session, SHEET_PATH))
        .collect();
    assert!(stale.is_subset(&allowed), "nothing else is stale: {stale:?}");
    let applied = session.apply(preview).expect("applies");
    assert_eq!(applied.stale, stale.iter().cloned().collect::<Vec<_>>());
    let now: BTreeSet<ObjectRef> = session.stale_results().into_iter().collect();
    assert_eq!(now, stale, "the same set, recomputed from the staged sources");
    let refreshed: BTreeSet<ObjectRef> = session.refresh().into_iter().collect();
    assert_eq!(refreshed, stale, "and from the memoised facts");
}

#[test]
fn a_scene_field_reaches_only_what_read_that_object() {
    let (mut session, opened) = Session::new_project("Head", Seed::Sheet).expect("a project");
    let key = SceneRevisionId::generate();
    let (first, second) = (SlotId::generate(), SlotId::generate());
    let ops = vec![
        DocOp::Define {
            key,
            definition: Definition {
                part: ObjectId::generate(),
                name: Text::from("Drive pod"),
                kind: DefinitionKind::Part,
                source: None,
                requires: Vec::new(),
                local_only: false,
                slots: Default::default(),
            },
        },
        DocOp::Place {
            slot: first,
            placement: Placement::new(key, Pose::IDENTITY),
        },
        DocOp::Place {
            slot: second,
            placement: Placement::new(key, Pose::IDENTITY),
        },
    ];
    let preview = session.preview(&Edit::Scene(ops)).expect("previews");
    session.apply(preview).expect("applies");
    let placement = |slot: SlotId| {
        ObjectRef::new(
            opened.project.clone(),
            Vec::new(),
            Discipline::Assembly,
            ObjectKey::Placement(slot),
        )
        .expect("complete")
    };
    let on_first = experiment(&session, "first-pose");
    let on_second = experiment(&session, "second-pose");
    let on_file = experiment(&session, "whole-scene");
    for (target, slot) in [(&on_first, first), (&on_second, second)] {
        session
            .track_consumer(
                target,
                "pose",
                &Reads {
                    fields: vec![placement(slot)],
                    ..Reads::default()
                },
            )
            .expect("a placement is a field");
    }
    session
        .track_consumer(
            &on_file,
            "whole-scene",
            &Reads {
                sources: vec!["assembly/scene.json".to_owned()],
                ..Reads::default()
            },
        )
        .expect("the scene file is a source");
    // A result is never read as a field.
    assert!(
        session
            .track_consumer(
                &on_file,
                "whole-scene",
                &Reads {
                    fields: vec![on_first.clone()],
                    ..Reads::default()
                },
            )
            .is_err()
    );

    // Moving the second placement: its reader and the whole-file reader go stale, the first
    // placement's reader does not, though the same scene file is restaged.
    let to = Pose::at([
        Coordinate::typed(Decimal {
            mantissa: 5,
            scale: 2,
        }),
        Coordinate::typed(Decimal {
            mantissa: 0,
            scale: 0,
        }),
        Coordinate::typed(Decimal {
            mantissa: 0,
            scale: 0,
        }),
    ]);
    let preview = session
        .preview(&Edit::Scene(vec![DocOp::Move {
            slot: second,
            from: Pose::IDENTITY,
            to,
        }]))
        .expect("previews");
    assert_eq!(preview.sources, vec!["assembly/scene.json".to_owned()]);
    assert_eq!(preview.stale, {
        let mut expected = vec![on_second.clone(), on_file.clone()];
        expected.sort();
        expected
    });
    session.apply(preview).expect("applies");
    let now: BTreeSet<ObjectRef> = session.stale_results().into_iter().collect();
    assert!(now.contains(&on_second) && !now.contains(&on_first), "{now:?}");
}

#[test]
fn a_late_result_is_inspectable_against_its_inputs_and_replaces_no_newer_one() {
    let mut session = study();
    let runner = Only::new(&[JobKind::NativeDc]);
    session.offer(&runner);
    let base = session.base().cloned();
    let generation = session.generation();
    let sheet_before = session.bytes_of(SHEET_PATH).expect("staged").to_vec();
    let settings = serde_json::json!({ "experiment": "divider-op", "supply": "5 V" });
    let spec = |session: &Session| {
        JobSpec::new(
            JobKind::NativeDc,
            read_of(session, SHEET_PATH),
            settings.clone(),
        )
    };

    // A run, then an edit of what it read, then a newer run that lands first.
    let older = session.run(spec(&session), &runner).expect("starts");
    let preview = session.preview(&set_r2(&session, "2k2")).expect("previews");
    session.apply(preview).expect("applies");
    let newer = session.run(spec(&session), &runner).expect("starts");
    let newer_result = match session.deliver(completed(&newer)).expect("lands") {
        Landed::Current { result } => result,
        other => panic!("the newer reply is current, got {other:?}"),
    };
    let older_result = match session.deliver(completed(&older)).expect("lands") {
        Landed::Superseded { result, newer } => {
            assert_eq!(newer, newer_result, "it names the newer result");
            result
        }
        other => panic!("the late reply is superseded, got {other:?}"),
    };
    let target = experiment(&session, "divider-op");
    assert_eq!(session.ledger().current(&target), Some(&newer_result));

    // Inspected against its own inputs: the exact sheet it read, and what moved since.
    let inspection = session.inspect_result(&older_result).expect("inspects");
    assert!(!inspection.current);
    assert_eq!(inspection.newer, Some(newer_result.clone()));
    assert_eq!(inspection.moved, vec![SHEET_PATH.to_owned()]);
    assert_eq!(inspection.inputs.get(SHEET_PATH), Some(&sheet_before));
    assert!(inspection.missing.is_empty(), "{:?}", inspection.missing);
    // Its evidence keeps the revision and draft generation it ran at.
    assert_eq!(inspection.evidence.revision, base);
    assert_eq!(inspection.evidence.generation, generation);
    assert!(session.generation() > generation, "the edit moved the draft on");
    let kept: Vec<ObjectRef> = session
        .results_of(&target)
        .into_iter()
        .map(|(result, _)| result)
        .collect();
    assert_eq!(kept, vec![older_result.clone(), newer_result.clone()]);

    // Two runs of unchanged inputs: the one started first, arriving last, still replaces nothing.
    let other = serde_json::json!({ "experiment": "divider-op", "supply": "3.3 V" });
    let first = session
        .run(
            JobSpec::new(JobKind::NativeDc, read_of(&session, SHEET_PATH), other),
            &runner,
        )
        .expect("starts");
    let second = session.run(spec(&session), &runner).expect("starts");
    let mut unrelated = completed(&second);
    unrelated.running.read_digest.push('0');
    assert!(matches!(
        session.deliver(unrelated).expect("answers"),
        Landed::Stale { .. }
    ));
    assert!(session.pending_spec(&second).is_some());
    let second_result = match session.deliver(completed(&second)).expect("lands") {
        Landed::Current { result } => result,
        other => panic!("the newest run is current, got {other:?}"),
    };
    let first_result = match session.deliver(completed(&first)).expect("lands") {
        Landed::Superseded { result, newer } => {
            assert_eq!(newer, second_result);
            result
        }
        other => panic!("only the newer settings can be current, got {other:?}"),
    };
    assert_ne!(first_result, second_result, "identical outputs have distinct evidence");
    let earlier = session.inspect_result(&first_result).expect("earlier settings");
    assert_eq!(earlier.evidence.settings["supply"], "3.3 V");
    assert!(!earlier.current);
    let latest = session.inspect_result(&second_result).expect("current settings");
    assert_eq!(latest.evidence.settings["supply"], "5 V");
    assert!(latest.current);
    assert_eq!(session.ledger().current(&target), Some(&second_result));

    // Reuse: the same kind, files, digests and settings reuse the current result; other
    // settings run again.
    assert_eq!(
        session
            .run_or_reuse(spec(&session), &runner)
            .expect("answers"),
        Started::Reused(second_result.clone())
    );
    let changed = serde_json::json!({ "experiment": "divider-op", "supply": "12 V" });
    assert!(matches!(
        session
            .run_or_reuse(
                JobSpec::new(JobKind::NativeDc, read_of(&session, SHEET_PATH), changed),
                &runner
            )
            .expect("answers"),
        Started::Running(_)
    ));
    // A revoked grant reuses nothing.
    session.offer(&Only::new(&[]));
    assert!(matches!(
        session.run_or_reuse(spec(&session), &runner),
        Err(Error::Unavailable { .. })
    ));
    session.offer(&runner);
    // After an edit of what it read, nothing is reused.
    let preview = session.preview(&set_r2(&session, "4k7")).expect("previews");
    session.apply(preview).expect("applies");
    assert_eq!(session.reusable(&spec(&session)), None);
}

/// Circuits solve natively in this process. Such a result lands through the same ledger as a
/// worker's: it needs the grant, carries evidence, is reused on identical inputs, made stale by
/// an edit of what it read, and a solve that started before that edit lands superseded and is
/// inspected against the bytes it read.
#[test]
fn a_local_solve_lands_like_a_worker_result() {
    let mut session = study();
    let runner = Only::new(&[JobKind::NativeDc]);
    let settings = serde_json::json!({ "experiment": "divider-op", "supply": "5 V" });
    let spec = |session: &Session| {
        JobSpec::new(
            JobKind::NativeDc,
            read_of(session, SHEET_PATH),
            settings.clone(),
        )
    };
    let outputs = || -> BTreeMap<String, Vec<u8>> {
        JobKind::NativeDc
            .outputs()
            .iter()
            .map(|name| ((*name).to_owned(), b"solved here\n".to_vec()))
            .collect()
    };
    let target = experiment(&session, "divider-op");
    let sheet_before = session.bytes_of(SHEET_PATH).expect("staged").to_vec();

    // Without the grant nothing is solved.
    session.offer(&Only::new(&[]));
    let mut solved = false;
    let refused = session.run_local(spec(&session), |_| {
        solved = true;
        Ok(outputs())
    });
    assert!(matches!(refused, Err(Error::Unavailable { .. })), "{refused:?}");
    assert!(!solved, "a refused run is never solved");

    // With it, the solve reads exactly the staged sheet and lands current, with evidence.
    session.offer(&runner);
    let landed = session
        .run_local(spec(&session), |inputs| {
            assert_eq!(inputs.get(SHEET_PATH), Some(&sheet_before));
            assert_eq!(inputs.len(), 1, "only what the spec reads");
            Ok(outputs())
        })
        .expect("solves");
    let result = match landed {
        Local::Landed(Landed::Current { result }) => result,
        other => panic!("a local solve lands current, got {other:?}"),
    };
    assert_eq!(session.ledger().current(&target), Some(&result));
    let evidence = session.evidence(&result).expect("it carries evidence").clone();
    assert_eq!(evidence.target, target);
    assert_eq!(evidence.read, read_of(&session, SHEET_PATH));

    // The same inputs reuse it, locally and through a worker runner alike.
    assert_eq!(
        session
            .run_local(spec(&session), |_| panic!("identical inputs are not solved again"))
            .expect("answers"),
        Local::Reused(result.clone())
    );
    assert_eq!(
        session
            .run_or_reuse(spec(&session), &runner)
            .expect("answers"),
        Started::Reused(result.clone())
    );

    // A failed solve lands nothing and the last good result stays current.
    let other = serde_json::json!({ "experiment": "divider-op", "supply": "9 V" });
    let failed = session
        .run_local(
            JobSpec::new(JobKind::NativeDc, read_of(&session, SHEET_PATH), other),
            |_| Err(Error::Refused("the matrix is singular".to_owned())),
        )
        .expect("answers");
    assert!(
        matches!(&failed, Local::Landed(Landed::Stale { reason }) if reason.contains("singular")),
        "{failed:?}"
    );
    assert_eq!(session.ledger().current(&target), Some(&result));

    // An edit of the sheet it read makes it stale.
    let preview = session.preview(&set_r2(&session, "2k2")).expect("previews");
    assert!(
        preview.stale.contains(&target),
        "the edit names the solved target stale: {:?}",
        preview.stale
    );

    // Started before that edit, landed after it: superseded, inspected against its own sheet.
    let later = serde_json::json!({ "experiment": "divider-op", "supply": "12 V" });
    let running = match session
        .start_local(JobSpec::new(
            JobKind::NativeDc,
            read_of(&session, SHEET_PATH),
            later,
        ))
        .expect("starts")
    {
        Started::Running(running) => running,
        other => panic!("other settings are solved, got {other:?}"),
    };
    session.apply(preview).expect("applies");
    let late = match session.deliver(completed(&running)).expect("lands") {
        Landed::Superseded { result, .. } => result,
        other => panic!("a solve that read the old sheet is superseded, got {other:?}"),
    };
    let inspection = session.inspect_result(&late).expect("inspects");
    assert!(!inspection.current);
    assert_eq!(inspection.moved, vec![SHEET_PATH.to_owned()]);
    assert_eq!(inspection.inputs.get(SHEET_PATH), Some(&sheet_before));

    // A read set taken before the edit is refused before anything is solved.
    let stale_spec = JobSpec::new(
        JobKind::NativeDc,
        BTreeMap::from([(SHEET_PATH.to_owned(), evidence.read[SHEET_PATH].clone())]),
        serde_json::json!({ "experiment": "divider-op", "supply": "1 V" }),
    );
    assert!(matches!(
        session.run_local(stale_spec, |_| panic!("an old read set is not solved")),
        Err(Error::Refused(why)) if why.contains(SHEET_PATH)
    ));
}

/// 01-project.lingua line 18: "Display pending, stale, failed and current results at the
/// selection. Cancel or resume costly jobs and reuse unaffected results." The work a selection
/// affects is what read it; each state below follows from the one step before it.
#[test]
fn the_work_at_a_selection_moves_through_pending_stopped_failed_current_and_stale() {
    let mut session = study();
    let runner = Only::new(&[JobKind::NativeDc]);
    session.offer(&runner);
    let settings = serde_json::json!({ "experiment": "divider-op", "supply": "5 V" });
    let spec = |session: &Session| {
        JobSpec::new(
            JobKind::NativeDc,
            read_of(session, SHEET_PATH),
            settings.clone(),
        )
    };
    let target = experiment(&session, "divider-op");
    let sheet = ObjectRef::source(session.project(), SHEET_PATH).expect("complete");
    let board = ObjectRef::source(session.project(), BOARD_PATH).expect("complete");
    let state = |session: &Session, selected: &ObjectRef| {
        session
            .work_at(selected)
            .into_iter()
            .find(|work| work.target == target)
            .map(|work| work.state)
    };
    assert_eq!(state(&session, &sheet), None, "nothing has read the sheet for it yet");

    // Pending while it runs.
    let first = session.run(spec(&session), &runner).expect("starts");
    assert_eq!(state(&session, &sheet), Some(WorkState::Pending));
    assert_eq!(session.work_of(&target).pending, vec![first.id]);
    assert_eq!(state(&session, &board), None, "it never read the board");

    // Stopped, then resumed with the same spec; there is nothing left to resume after.
    session.stop_with(&first, &runner).expect("stops");
    assert_eq!(state(&session, &sheet), Some(WorkState::Stopped));
    assert!(session.work_of(&target).resumable);
    let resumed = match session.resume(&target, &runner).expect("resumes") {
        Started::Running(running) => running,
        other => panic!("nothing had landed, so it runs again, got {other:?}"),
    };
    assert_eq!(resumed.read_digest, first.read_digest, "the same read set");
    assert_eq!(state(&session, &sheet), Some(WorkState::Pending));
    assert!(session.resume(&target, &runner).is_err());

    // Failed, with its reason, and no result.
    let failed = session
        .deliver(Reply {
            running: resumed,
            outcome: Outcome::Failed("the solver diverged".to_owned()),
        })
        .expect("answers");
    assert!(matches!(failed, Landed::Stale { .. }), "{failed:?}");
    let work = session.work_of(&target);
    assert_eq!(work.state, WorkState::Failed);
    assert!(work.failed.as_deref().is_some_and(|why| why.contains("diverged")));
    assert_eq!(work.current, None);

    // Current once a run lands, and reused while it holds.
    let again = session.run(spec(&session), &runner).expect("starts");
    let result = match session.deliver(completed(&again)).expect("lands") {
        Landed::Current { result } => result,
        other => panic!("it lands current, got {other:?}"),
    };
    let work = session.work_of(&target);
    assert_eq!(work.state, WorkState::Current);
    assert_eq!(work.current, Some(result.clone()));
    assert_eq!(work.failed, None, "the failure is no longer the newest word");
    assert_eq!(
        session
            .run_or_reuse(spec(&session), &runner)
            .expect("answers"),
        Started::Reused(result.clone())
    );
    // Selecting the result answers for its target.
    assert!(
        session
            .work_at(&result)
            .iter()
            .any(|work| work.target == target && work.state == WorkState::Current)
    );

    // Stale after an edit of what it read; the result stays named beside it.
    let preview = session.preview(&set_r2(&session, "2k2")).expect("previews");
    session.apply(preview).expect("applies");
    let work = session.work_of(&target);
    assert_eq!(work.state, WorkState::Stale);
    assert_eq!(work.current, Some(result));
    assert_eq!(state(&session, &board), None, "a selection it never read is unaffected");
}

/// Behavior line 21: before a shared family's update is adopted, every verdict that read what
/// it would rewrite is named, with its consumers, and a verdict that read nothing of it is not.
#[test]
fn an_update_names_the_verdicts_it_would_reach_before_adoption() {
    let mut session = study();
    let ideal = session
        .track_result("ideal-sheet", read_of(&session, SHEET_PATH))
        .expect("tracked");
    let copper = session
        .track_result("copper-check", read_of(&session, BOARD_PATH))
        .expect("tracked");
    let interpretation = experiment(&session, "interpretation");
    session
        .track_consumer(
            &interpretation,
            "interpretation",
            &Reads {
                results: vec![ideal.clone()],
                ..Reads::default()
            },
        )
        .expect("tracked");
    let before = session.sources().clone();
    let reached = session.affected_by(&[SHEET_PATH.to_owned()]);
    assert!(reached.contains(&ideal) && reached.contains(&interpretation), "{reached:?}");
    assert!(!reached.contains(&copper), "the board check read nothing of it");
    assert!(session.affected_by(&["electronics/absent.kicad_sym".to_owned()]).is_empty());
    assert_eq!(session.sources(), &before, "naming them stages nothing");
}
