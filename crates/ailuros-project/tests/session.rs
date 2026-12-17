//! The session's own checks: `blank_project`, `ailuros_recovery`, `edit_impact`,
//! `worker_failure`, `study_limits`, `independent_handoff`, and the promise that a valid
//! unfamiliar source survives an unrelated edit byte for byte.
//!
//! Every test here runs headless: job dispatch arrives as a trait object, so a missing provider is
//! a reported capability rather than a skipped test, and no process, device or network is touched.

use std::collections::BTreeMap;

use lince_ailuros_package::Limits;
use lince_ailuros_package::manifest::Role;
use lince_ailuros_package::read::Archive;
use lince_ailuros_project::check::{Status, close_milestone};
use lince_ailuros_project::jobs::{
    self, Budget, Capability, JobKind, JobSpec, Jobs, Landed, NoJobs, Outcome, Reply, Running,
};
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::{
    Applied, Conflict, Edit, Expectation, Reconciled, Recipient, SaveOutcome, Seed, Session, Staged,
};
use lince_ailuros_project::{Error, Generation, ProjectId};
use tempfile::tempdir;

// --- injected runners -------------------------------------------------------------------------

/// A runner that serves exactly the kinds it is given and reports every other unavailable.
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
                    Capability::unavailable(
                        kind.id(),
                        "no reviewed provider for this kind is configured on this installation",
                    )
                }
            })
            .collect()
    }

    fn dispatch(&self, spec: &JobSpec) -> Result<Running, Error> {
        if !self.kinds.contains(&spec.kind) {
            return Err(Error::Unavailable {
                capability: spec.kind.id(),
                reason: "no reviewed provider for this kind is configured".to_owned(),
            });
        }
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

/// A runner whose provider is missing: it reports every kind unavailable and refuses to dispatch.
struct NoProvider;

impl Jobs for NoProvider {
    fn capabilities(&self) -> Vec<Capability> {
        NoJobs.capabilities()
    }

    fn dispatch(&self, spec: &JobSpec) -> Result<Running, Error> {
        NoJobs.dispatch(spec)
    }

    fn cancel(&self, running: &Running) -> Result<(), Error> {
        NoJobs.cancel(running)
    }
}

// --- discipline writer used by the edit-impact rows -------------------------------------------

/// Restage exactly the source an [`Edit::Material`] names, which is what a discipline's own editor
/// does: it produces new bytes for its own file and nothing else.
fn restage(
    edit: &Edit,
    staged: &BTreeMap<String, Staged>,
) -> Result<BTreeMap<String, Vec<u8>>, Error> {
    let Edit::Material { region, revision } = edit else {
        return Ok(BTreeMap::new());
    };
    let Some(path) = region.path() else {
        return Err(Error::Refused("the region names no source".to_owned()));
    };
    let mut bytes = staged
        .get(path)
        .map(|one| one.bytes.clone())
        .unwrap_or_default();
    bytes.extend_from_slice(revision.as_bytes());
    Ok(BTreeMap::from([(path.to_owned(), bytes)]))
}

/// Install `restage` for every discipline, so a test can touch any one source.
fn install_restage(session: &mut Session) {
    for discipline in lince_ailuros_project::objects::DISCIPLINES {
        session.install_writer(discipline, restage);
    }
}

// --- fixtures ---------------------------------------------------------------------------------

/// A valid, empty board.
const BOARD: &[u8] = b"(kicad_pcb (version 20260206) (generator \"lince\"))\n";
/// A valid, empty local symbol library.
const SYMBOLS: &[u8] = b"(kicad_symbol_lib (version 20251024) (generator \"lince\"))\n";
/// The header `bench/contacts.csv` must carry.
const CONTACTS: &[u8] = b"hole,occupant,terminal,jumper\nA1,R1,R1-1,\n";

/// A versioned, valid JSON source.
fn json(schema: &str, list: &str) -> Vec<u8> {
    format!("{{\n  \"schema\": \"{schema}\",\n  \"{list}\": []\n}}\n").into_bytes()
}

/// Apply one edit that restages exactly `path`, through preview and apply.
fn touch(session: &mut Session, path: &str, tag: &str) -> Applied {
    let project = session.project().clone();
    let region = ObjectRef::source(&project, path).expect("the source reference is complete");
    let edit = Edit::Material {
        region,
        revision: tag.to_owned(),
    };
    let preview = session.preview(&edit).expect("the preview is built");
    assert_eq!(
        preview.sources,
        vec![path.to_owned()],
        "an edit restages exactly the source it changes, never its directory"
    );
    session.apply(preview).expect("the preview applies")
}

/// The current digests of the named sources, as a frozen read set.
fn read_of(session: &Session, paths: &[&str]) -> BTreeMap<String, String> {
    let all = session.read_set();
    paths
        .iter()
        .map(|path| {
            let digest = all
                .get(*path)
                .unwrap_or_else(|| panic!("{path} is staged"))
                .clone();
            ((*path).to_owned(), digest)
        })
        .collect()
}

// --- blank_project ------------------------------------------------------------------------------

#[test]
fn blank_project() {
    let destinations = tempdir().expect("a scratch directory");
    let first = destinations.path().join("Head.ailuros");

    // Create a sheet. A blank project is a valid KiCad project before any component exists.
    let (mut session, opened) =
        Session::new_project("Head", Seed::Sheet).expect("a blank sheet project");
    assert_eq!(opened.project, ProjectId("Head".to_owned()));
    assert_eq!(opened.base, None, "a new project has no saved revision");
    assert_eq!(opened.generation, Generation::START);
    assert_eq!(sheets(&session), 1, "exactly one root sheet");
    assert_eq!(boards(&session), 0, "and no board");
    assert!(
        session.sources().contains_key("electronics/sym-lib-table"),
        "with its project-local library tables"
    );

    // Save twice. The second save states what it expects to replace.
    let first_save = session
        .save_revision(&first, Expectation::absent())
        .expect("the first save runs");
    let revision = match first_save {
        SaveOutcome::Saved { revision, .. } => revision,
        other => panic!("expected a saved revision, got {other:?}"),
    };
    assert_eq!(session.exported(), Some(&revision));
    assert_eq!(session.base(), Some(&revision));
    let second_save = session
        .save_revision(&first, Expectation::at("Head", &revision.0))
        .expect("the second save runs");
    assert!(matches!(second_save, SaveOutcome::Saved { .. }));

    // Drop every view, then the session, then reopen through a granted reader.
    let one = session.attach();
    let two = session.attach();
    assert_eq!(session.views(), 2, "two views, one session");
    one.release();
    drop(two);
    assert_eq!(session.views(), 0, "closing a view releases its subscription");
    drop(session);

    let mut archive = Archive::open_path(&first).expect("the archive opens");
    let (mut session, reopened) =
        Session::open(&mut archive, Limits::DEFAULT).expect("the snapshot opens");
    assert_eq!(reopened.project, ProjectId("Head".to_owned()));
    assert_eq!(reopened.base, Some(revision.clone()));
    assert_eq!(sheets(&session), 1, "still exactly one root sheet");
    assert_eq!(boards(&session), 0, "and still no board");

    // Add a component: one more valid local library.
    session
        .stage_source(
            "electronics/Local.kicad_sym",
            SYMBOLS.to_vec(),
            Role::Source,
        )
        .expect("the component library stages");

    // Revoke the destination: a save that cannot match what it expects to replace writes nothing.
    let revoked = session
        .save_revision(&first, Expectation::at("Head", "a-revision-this-file-never-held"))
        .expect("the save reports rather than panics");
    match revoked {
        SaveOutcome::Conflicted(Conflict::Destination { project, .. }) => {
            assert_eq!(project, ProjectId("Head".to_owned()));
        }
        other => panic!("expected a destination conflict, got {other:?}"),
    }

    // The draft is preserved and the last readable file is intact.
    assert!(
        session
            .sources()
            .contains_key("electronics/Local.kicad_sym"),
        "the edit survives the refused save"
    );
    let mut reread = Archive::open_path(&first).expect("the last readable file still opens");
    let intact = Session::inspect(&mut reread, Limits::DEFAULT).expect("and still inspects");
    assert_eq!(intact.revision, revision, "untouched by the refused save");
    assert!(
        !intact
            .files
            .iter()
            .any(|file| file.path == "electronics/Local.kicad_sym"),
        "nothing partial was published"
    );

    // Grant a new destination and recover the edit.
    let second = destinations.path().join("Head-granted.ailuros");
    let recovered = session
        .save_revision(&second, Expectation::absent())
        .expect("the new destination accepts the save");
    let recovered_revision = match recovered {
        SaveOutcome::Saved { revision, .. } => revision,
        other => panic!("expected a saved revision, got {other:?}"),
    };
    assert_ne!(
        recovered_revision, revision,
        "changed contents get a fresh revision"
    );
    let mut granted = Archive::open_path(&second).expect("the recovered archive opens");
    let listed = Session::inspect(&mut granted, Limits::DEFAULT).expect("and inspects");
    assert!(
        listed
            .files
            .iter()
            .any(|file| file.path == "electronics/Local.kicad_sym"),
        "the recovered edit travels"
    );
    assert!(listed.verified, "every member matches its declared digest");
}

/// How many root sheets this session carries.
fn sheets(session: &Session) -> usize {
    session
        .sources()
        .keys()
        .filter(|path| path.ends_with(".kicad_sch"))
        .count()
}

/// How many boards this session carries.
fn boards(session: &Session) -> usize {
    session
        .sources()
        .keys()
        .filter(|path| path.ends_with(".kicad_pcb"))
        .count()
}

// --- reopening needs neither the originating journal nor its caches ----------------------------

#[test]
fn a_reopened_snapshot_rebuilds_its_caches_from_its_own_sources() {
    let destinations = tempdir().expect("a scratch directory");
    let path = destinations.path().join("Head.ailuros");
    let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a blank project");
    session
        .stage_source("bench/contacts.csv", CONTACTS.to_vec(), Role::Source)
        .expect("the contact table stages");
    // A derived member names the actual inputs it was made from.
    let inputs = vec!["bench/contacts.csv".to_owned()];
    session
        .stage_source("experiments/probe.json", json("ailuros.experiment/1", "probes"), Role::Source)
        .expect("the recipe stages");
    session
        .stage_derived(
            "evidence/probe-result.csv",
            b"terminal,volts\nR1-1,2.5\n".to_vec(),
            inputs,
            "lince native probe 1".to_owned(),
        )
        .expect("the derived result stages");
    session
        .save_revision(&path, Expectation::absent())
        .expect("the revision saves");
    drop(session);

    // A fresh process with no original scratch files: only the archive.
    let mut archive = Archive::open_path(&path).expect("the archive opens");
    let (session, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
    let tracked = session.tracked_results();
    assert_eq!(
        tracked.len(),
        1,
        "the derived member's dependency graph came back from the snapshot alone"
    );
    let target = tracked[0].clone();
    assert!(
        session.reconstruct(&target).is_some(),
        "and its read-set digest rebuilds with no cache at all"
    );
    let (restored, lost) = session.restore_selection(&[
        ObjectRef::source(session.project(), "bench/contacts.csv").expect("complete"),
        ObjectRef::new(
            session.project().clone(),
            Vec::new(),
            Discipline::Bench,
            ObjectKey::Contact {
                hole: "A1".to_owned(),
            },
        )
        .expect("complete"),
        ObjectRef::new(
            session.project().clone(),
            Vec::new(),
            Discipline::Bench,
            ObjectKey::Contact {
                hole: "Z9".to_owned(),
            },
        )
        .expect("complete"),
    ]);
    assert_eq!(restored.len(), 2, "a selection that still resolves comes back");
    assert_eq!(lost.len(), 1, "and one that does not is reported, not replaced");
}

// --- a valid unfamiliar source survives an unrelated edit byte for byte -------------------------

#[test]
fn a_valid_unfamiliar_source_survives_an_unrelated_edit_byte_for_byte() {
    let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a blank project");
    install_restage(&mut session);
    let unfamiliar: Vec<u8> = b"# a note this build knows nothing about\n\xe2\x9c\x93\n".to_vec();
    session
        .stage_source("evidence/notes.md", unfamiliar.clone(), Role::Reference)
        .expect("an unfamiliar source stages");
    assert!(
        session.registry().handler("evidence/notes.md").is_none(),
        "no family claims it, which is a complete answer"
    );
    session
        .stage_source("materials/copper.json", json("ailuros.materials/1", "properties"), Role::Source)
        .expect("a familiar source stages");

    touch(&mut session, "materials/copper.json", "-r2");

    assert_eq!(
        session.bytes_of("evidence/notes.md"),
        Some(unfamiliar.as_slice()),
        "an unrelated edit leaves an unfamiliar source byte for byte"
    );
    let report = session.check(None).expect("the checks run");
    assert!(
        report.findings.iter().any(|finding| {
            finding.status() == Status::Inconclusive && finding.text.contains("evidence/notes.md")
        }),
        "and the report says so rather than failing it"
    );
}

// --- ailuros_recovery -----------------------------------------------------------------------

#[test]
fn ailuros_recovery() {
    let destinations = tempdir().expect("a scratch directory");
    let path = destinations.path().join("Head.ailuros");
    let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a blank project");
    install_restage(&mut session);
    session
        .stage_source("bench/contacts.csv", CONTACTS.to_vec(), Role::Source)
        .expect("the contact table stages");
    session
        .stage_source("materials/copper.json", json("ailuros.materials/1", "properties"), Role::Source)
        .expect("the material set stages");

    // Two views observe one session.
    let first_view = session.attach();
    let second_view = session.attach();
    assert_eq!(session.views(), 2);

    // A stale preview is refused with an explanation of what to re-read.
    let project = session.project().clone();
    let stale = session
        .preview(&Edit::Material {
            region: ObjectRef::source(&project, "materials/copper.json").expect("complete"),
            revision: "-a".to_owned(),
        })
        .expect("the first preview is built");
    touch(&mut session, "bench/contacts.csv", "A2,R2,R2-1,\n");
    let refused = session
        .apply(stale)
        .expect_err("a preview from an earlier generation is refused");
    let rebase = match refused {
        Error::Conflict(Conflict::Stale { rebase, .. }) => rebase,
        Error::StalePreview { rebase, .. } => rebase,
        other => panic!("expected a stale preview, got {other:?}"),
    };
    assert!(
        rebase.contains("generation") || rebase.contains("re-read"),
        "the refusal says what to re-read: {rebase}"
    );

    // A save, then a reconciliation: the destination holds exactly what this session wrote.
    let saved = session
        .save_revision(&path, Expectation::absent())
        .expect("the save runs");
    let revision = match saved {
        SaveOutcome::Saved { revision, .. } => revision,
        other => panic!("expected a saved revision, got {other:?}"),
    };
    match session.reconcile(&path).expect("the reconciliation runs") {
        Reconciled::DestinationIsOurs(receipt) => {
            assert_eq!(receipt.revision, revision.0);
        }
        other => panic!("expected the destination to be ours, got {other:?}"),
    }

    // A staging sibling left behind by an interrupted write does not disturb a complete
    // destination: the complete snapshot still wins and nothing is deleted. The four interruption
    // points themselves belong to `package_recovery`, which owns the interruption seam.
    let leftover = destinations.path().join("Head.ailuros.staging");
    std::fs::write(&leftover, b"not a package").expect("the leftover is written");
    match session.reconcile(&path).expect("the reconciliation runs") {
        Reconciled::DestinationIsOurs(_) => {}
        other => panic!("a complete destination wins, got {other:?}"),
    }
    assert!(leftover.exists(), "and nothing is deleted");

    // With no complete snapshot at the destination, the surviving one is identified rather than
    // guessed.
    std::fs::remove_file(&path).expect("the destination is removed");
    match session.reconcile(&path).expect("the reconciliation runs") {
        Reconciled::Indeterminate { surviving } => assert!(!surviving.is_empty()),
        other => panic!("expected an identified survivor, got {other:?}"),
    }
    std::fs::remove_file(&leftover).expect("the leftover is removed");

    // Competing content with the same project identity surfaces a destination conflict.
    let other_path = destinations.path().join("Head-other.ailuros");
    session
        .save_revision(&other_path, Expectation::absent())
        .expect("the save runs");
    let competing = session
        .save_revision(&other_path, Expectation::at("Head", "a-revision-this-file-never-held"))
        .expect("the save reports rather than panics");
    assert!(matches!(
        competing,
        SaveOutcome::Conflicted(Conflict::Destination { .. })
    ));

    // A draft recovers separately from any saved snapshot.
    let draft = destinations.path().join("Head.draft");
    session.save_draft(&draft).expect("the draft is written");
    session
        .recover_draft(&draft)
        .expect("and recovers over the current head");
    assert!(session.draft_is_empty());

    // An older run delivered after the circuit changed lands as superseded and changes no newer
    // verdict.
    let runner = Only::new(&[JobKind::NativeDc]);
    session.offer(&runner);
    let read = read_of(&session, &["bench/contacts.csv"]);
    let spec = JobSpec::new(
        JobKind::NativeDc,
        read,
        serde_json::json!({ "experiment": "divider-probe" }),
    );
    let older = session.run(spec.clone(), &runner).expect("the first run starts");

    touch(&mut session, "bench/contacts.csv", "A3,R3,R3-1,\n");

    let newer_read = read_of(&session, &["bench/contacts.csv"]);
    let newer_spec = JobSpec::new(
        JobKind::NativeDc,
        newer_read,
        serde_json::json!({ "experiment": "divider-probe" }),
    );
    let newer = session
        .run(newer_spec, &runner)
        .expect("the second run starts");
    let newer_landed = session
        .deliver(completed(&newer))
        .expect("the newer reply lands");
    let newer_result = match newer_landed {
        Landed::Current { result } => result,
        other => panic!("expected the newer reply to be current, got {other:?}"),
    };

    let late = session
        .deliver(completed(&older))
        .expect("the older reply lands too");
    match late {
        Landed::Superseded { result, newer } => {
            assert_ne!(result, newer_result, "it is its own result");
            assert_eq!(newer, newer_result, "and it names the newer one");
        }
        other => panic!("expected a superseded reply, got {other:?}"),
    }
    let target = ObjectRef::new(
        project.clone(),
        Vec::new(),
        Discipline::Experiments,
        ObjectKey::Experiment {
            id: "divider-probe".to_owned(),
        },
    )
    .expect("complete");
    assert_eq!(
        session.ledger().current(&target),
        Some(&newer_result),
        "no newer verdict changed"
    );

    drop(first_view);
    drop(second_view);
    assert_eq!(session.views(), 0);
}

/// A completed reply carrying exactly the outputs its kind declares.
fn completed(running: &Running) -> Reply {
    let outputs = running
        .kind
        .outputs()
        .iter()
        .map(|name| ((*name).to_owned(), b"ok\n".to_vec()))
        .collect();
    Reply {
        running: running.clone(),
        outcome: Outcome::Completed {
            outputs,
            diagnostics: Vec::new(),
            tool: None,
        },
    }
}

// --- edit_impact ------------------------------------------------------------------------------

#[test]
fn edit_impact() {
    let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a blank project");
    install_restage(&mut session);
    for (path, bytes) in [
        ("electronics/Head.kicad_pcb", BOARD.to_vec()),
        ("bench/contacts.csv", CONTACTS.to_vec()),
        (
            "assembly/model-selections.json",
            br#"{"schema":"ailuros.model-selections/1","selections":[]}"#.to_vec(),
        ),
        ("mechanical/lamp.json", json("ailuros.features/1", "features")),
        ("materials/copper.json", json("ailuros.materials/1", "properties")),
        ("evidence/calibration.json", br#"{"instrument":"probe-1","offset_v":0.001}"#.to_vec()),
        ("evidence/raw.csv", b"t,v\n0,2.5\n".to_vec()),
    ] {
        session
            .stage_source(path, bytes, Role::Source)
            .unwrap_or_else(|why| panic!("{path} stages: {why}"));
    }

    // Eight results, each reading exactly what it read.
    let graph: &[(&str, &[&str])] = &[
        ("as-wired", &["bench/contacts.csv"]),
        ("as-drawn", &["electronics/Head.kicad_sch"]),
        ("ideal-sheet", &["electronics/Head.kicad_sch"]),
        ("copper-check", &["electronics/Head.kicad_pcb"]),
        ("timing-strip", &["assembly/model-selections.json"]),
        ("lamp-view", &["mechanical/lamp.json"]),
        (
            "interpretation",
            &["evidence/calibration.json", "bench/contacts.csv"],
        ),
        ("raw-observation", &["evidence/raw.csv"]),
    ];
    let targets = refreeze(&mut session, graph);
    session.refresh();
    session.take_stats();

    // | Change under test | What must change | What should survive |
    let rows: &[(&str, &str, &[&str], &[&str])] = &[
        (
            "wire W1 to the wrong strip",
            "bench/contacts.csv",
            &["as-wired", "interpretation"],
            &["as-drawn", "ideal-sheet", "copper-check", "lamp-view"],
        ),
        (
            "move J1 on the board",
            "electronics/Head.kicad_pcb",
            &["copper-check"],
            &["as-drawn", "ideal-sheet", "as-wired", "raw-observation"],
        ),
        (
            "fork the timing strip on one occurrence",
            "assembly/model-selections.json",
            &["timing-strip"],
            &["as-wired", "as-drawn", "copper-check", "lamp-view"],
        ),
        (
            "change only the lamp's displayed shape",
            "mechanical/lamp.json",
            &["lamp-view"],
            &[
                "as-wired",
                "as-drawn",
                "timing-strip",
                "copper-check",
                "interpretation",
            ],
        ),
        (
            "change an instrument calibration",
            "evidence/calibration.json",
            &["interpretation"],
            &["raw-observation", "as-drawn", "copper-check", "lamp-view"],
        ),
    ];

    for (row, path, must_change, must_survive) in rows {
        let applied = touch(&mut session, path, "-next");
        let expected: Vec<ObjectRef> = must_change
            .iter()
            .map(|name| targets[*name].clone())
            .collect();
        for one in &expected {
            assert!(
                applied.stale.contains(one),
                "{row}: {one} must go stale when {path} changes"
            );
        }
        for name in *must_survive {
            assert!(
                !applied.stale.contains(&targets[*name]),
                "{row}: {name} must survive a change to {path}"
            );
        }

        // The incremental result and the cache-free reconstruction agree at the same revision:
        // `refresh` debug-asserts that for every query it recomputes.
        let stale = session.refresh();
        let stats = session.take_stats();
        assert_eq!(
            stats.ran as usize,
            must_change.len(),
            "{row}: exactly the dependent results are evaluated, and no unrelated expensive \
             evaluation happens"
        );
        for one in &expected {
            assert!(stale.contains(one), "{row}: {one} is reported stale");
            assert!(
                session.reconstruct(one).is_some(),
                "{row}: and rebuilds with no cache"
            );
        }

        // Undo and redo replay the complete edit.
        let undone = session.undo().expect("the edit undoes");
        assert_eq!(undone.changed, applied.changed);
        let redone = session.redo().expect("and redoes");
        assert_eq!(redone.changed, applied.changed);

        // Re-freeze so the next row starts from a current baseline.
        refreeze(&mut session, graph);
        session.refresh();
        session.take_stats();
    }
}

/// Track every result in `graph` against the sources it reads, as they stand now.
fn refreeze(session: &mut Session, graph: &[(&str, &[&str])]) -> BTreeMap<String, ObjectRef> {
    let mut out = BTreeMap::new();
    for (experiment, inputs) in graph {
        let read = read_of(session, inputs);
        let target = session
            .track_result(experiment, read)
            .unwrap_or_else(|why| panic!("{experiment} tracks: {why}"));
        out.insert((*experiment).to_owned(), target);
    }
    out
}

// --- worker_failure ---------------------------------------------------------------------------

#[test]
fn worker_failure() {
    let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a blank project");
    install_restage(&mut session);
    session
        .stage_source("bench/contacts.csv", CONTACTS.to_vec(), Role::Source)
        .expect("the contact table stages");

    // A missing provider is reported, not attempted.
    let missing = NoProvider;
    session.offer(&missing);
    let read = read_of(&session, &["bench/contacts.csv"]);
    let spec = JobSpec::new(
        JobKind::NativeDc,
        read.clone(),
        serde_json::json!({ "experiment": "divider-probe" }),
    );
    let plan = session.plan(&spec).expect("a plan is still described");
    assert!(
        !plan.available(),
        "a job with no provider is unavailable, not failed"
    );
    assert!(
        plan.unavailable
            .iter()
            .any(|reason| reason.contains("job.native-dc")),
        "and the missing capability is named: {:?}",
        plan.unavailable
    );
    match session.run(spec.clone(), &missing) {
        Err(Error::Unavailable { capability, .. }) => assert_eq!(capability, "job.native-dc"),
        other => panic!("expected an unavailable capability, got {other:?}"),
    }
    assert!(
        session.ledger().in_flight().is_empty(),
        "no lease is taken for a job that never started"
    );

    // An over-expanded input set is refused before dispatch, naming the excess.
    let mut oversized = spec.clone();
    for index in 0..40 {
        oversized
            .read
            .insert(format!("bench/extra-{index}.csv"), "0".repeat(64));
    }
    match jobs::check_inputs(&oversized) {
        Err(Error::Refused(reason)) => {
            assert!(reason.contains("bench/extra-"), "the excess is named");
            assert!(reason.contains(&Budget::MAX_INPUTS.to_string()));
        }
        other => panic!("expected a refusal naming the excess, got {other:?}"),
    }

    // With a provider, one good result lands and stays readable through every later failure.
    let runner = Only::new(&[JobKind::NativeDc]);
    session.offer(&runner);
    let good = session.run(spec.clone(), &runner).expect("the run starts");
    let good_result = match session.deliver(completed(&good)).expect("it lands") {
        Landed::Current { result } => result,
        other => panic!("expected a current result, got {other:?}"),
    };
    let target = ObjectRef::new(
        session.project().clone(),
        Vec::new(),
        Discipline::Experiments,
        ObjectKey::Experiment {
            id: "divider-probe".to_owned(),
        },
    )
    .expect("complete");

    // A hung child, an oversized output, a cancellation and a malformed reply all publish nothing.
    let failures: Vec<Outcome> = vec![
        Outcome::Failed("the child exceeded its wall-clock budget and was terminated".to_owned()),
        Outcome::Failed("the output exceeded the staged-artifact bound".to_owned()),
        Outcome::Cancelled,
        Outcome::Completed {
            outputs: BTreeMap::from([("surprise.bin".to_owned(), b"?".to_vec())]),
            diagnostics: vec!["the runner produced an output nobody asked for".to_owned()],
            tool: None,
        },
    ];
    for outcome in failures {
        let running = session.run(spec.clone(), &runner).expect("the run starts");
        let landed = session
            .deliver(Reply {
                running: running.clone(),
                outcome,
            })
            .expect("the reply is accepted for inspection");
        match landed {
            Landed::Stale { reason } => assert!(!reason.is_empty(), "the reason is given"),
            other => panic!("nothing may be published from a bad reply, got {other:?}"),
        }
        assert!(
            session.ledger().in_flight().is_empty(),
            "the lease is returned"
        );
        assert_eq!(
            session.ledger().current(&target),
            Some(&good_result),
            "and the last good result remains readable"
        );
    }

    // Cancellation returns the lease even when the runner has already finished.
    let cancelled = session.run(spec.clone(), &runner).expect("the run starts");
    session
        .stop_with(&cancelled, &runner)
        .expect("the run is cancelled");
    assert!(session.ledger().in_flight().is_empty());
    match session.deliver(completed(&cancelled)) {
        Ok(Landed::Stale { reason }) => assert!(reason.contains("not started by this ledger")),
        other => panic!("a cancelled run adopts nothing, got {other:?}"),
    }

    // Revocation between completion and adoption publishes nothing and returns the lease.
    let revoked = session.run(spec, &runner).expect("the run starts");
    session.offer(&NoProvider);
    match session.deliver(completed(&revoked)) {
        Err(Error::Unavailable { capability, .. }) => assert_eq!(capability, "job.native-dc"),
        other => panic!("expected a revoked capability, got {other:?}"),
    }
    assert!(
        session.ledger().in_flight().is_empty(),
        "the lease is returned"
    );
    assert_eq!(
        session.ledger().current(&target),
        Some(&good_result),
        "and the last good result remains readable"
    );
}

// --- study_limits -----------------------------------------------------------------------------

#[test]
fn study_limits() {
    let (mut session, _) = Session::new_project("Knob", Seed::Sheet).expect("a blank project");
    session
        .stage_source(
            "experiments/knob.json",
            json("ailuros.experiment/1", "probes"),
            Role::Source,
        )
        .expect("the recipe stages");

    // The part has only a nominal DC model, so only the DC evidence can be produced here.
    let runner = Only::new(&[JobKind::NativeDc]);
    session.offer(&runner);
    let read = read_of(&session, &["experiments/knob.json"]);

    let dc = JobSpec::new(
        JobKind::NativeDc,
        read.clone(),
        serde_json::json!({ "experiment": "knob-dc" }),
    );
    let asked: &[(JobKind, &str)] = &[
        (JobKind::NativeTransient, "knob-switching"),
        (JobKind::SteadyHeat, "knob-heat"),
        (JobKind::Fmi, "knob-lifetime"),
    ];

    // The supported result is admitted.
    let plan = session.plan(&dc).expect("the plan is described");
    assert!(plan.available(), "the DC model is supported here");
    assert_eq!(plan.model, "native circuit graph");
    let running = session.run(dc, &runner).expect("the DC run starts");
    let dc_result = match session.deliver(completed(&running)).expect("it lands") {
        Landed::Current { result } => result,
        other => panic!("expected a current result, got {other:?}"),
    };

    // Each missing capability is named, and nothing is promoted to answer for it.
    for (kind, experiment) in asked {
        let spec = JobSpec::new(
            *kind,
            read.clone(),
            serde_json::json!({ "experiment": experiment }),
        );
        let plan = session.plan(&spec).expect("a plan is still described");
        assert!(!plan.available(), "{} is not supported here", kind.id());
        assert!(
            plan.unavailable
                .iter()
                .any(|reason| reason.contains(kind.id())),
            "{} is named as the missing capability: {:?}",
            kind.id(),
            plan.unavailable
        );
        match session.run(spec, &runner) {
            Err(Error::Unavailable { capability, .. }) => assert_eq!(capability, kind.id()),
            other => panic!("expected an unavailable capability, got {other:?}"),
        }
        let target = ObjectRef::new(
            session.project().clone(),
            Vec::new(),
            Discipline::Experiments,
            ObjectKey::Experiment {
                id: (*experiment).to_owned(),
            },
        )
        .expect("complete");
        assert_eq!(
            session.ledger().current(&target),
            None,
            "the DC result is never promoted to answer {}",
            kind.id()
        );
        assert_ne!(
            session.ledger().current(&target),
            Some(&dc_result),
            "and no result stands in for one that never ran"
        );
    }

    // The physical decision stays open: the milestone cannot close while capabilities are unrun.
    let report = session.check(None).expect("the checks run");
    let reasons = close_milestone(&[report], &["capability", "results"])
        .expect_err("the milestone cannot close");
    assert!(
        reasons
            .iter()
            .any(|reason| reason.starts_with("capability")),
        "the open capabilities are listed: {reasons:?}"
    );
}

// --- independent_handoff ------------------------------------------------------------------------

#[test]
fn independent_handoff() {
    use lince_ailuros_package::dependencies::{Inventory, Item};
    use lince_ailuros_project::dependencies::{Decision, Obligation, ObligationKind};

    let destinations = tempdir().expect("a scratch directory");
    let release = destinations.path().join("Head-release.ailuros");
    let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a blank project");
    install_restage(&mut session);

    let item = Item {
        affects: vec!["repeat the divider comparison".to_owned()],
        alternative: Some("the bundled native probe".to_owned()),
        digest_scope: None,
        id: "ngspice".to_owned(),
        included: false,
        kind: "external-tool".to_owned(),
        license: "BSD-3-Clause".to_owned(),
        origin: "synthetic review case".to_owned(),
        reason: None,
        redistribution: "permitted".to_owned(),
        revision: "44".to_owned(),
        sha256: None,
        source: "https://example.invalid/ngspice".to_owned(),
    };
    let inventory = Inventory::new(vec![item]);
    session
        .stage_source(
            "requirements/dependencies.json",
            inventory
                .to_json()
                .expect("the inventory serializes")
                .into_bytes(),
            Role::Source,
        )
        .expect("the inventory stages");
    session
        .stage_source(
            "experiments/divider.json",
            json("ailuros.experiment/1", "probes"),
            Role::Source,
        )
        .expect("the recipe stages");
    session.reload_review().expect("the review rebuilds");
    let project = session.project().clone();
    let decision = Decision {
        item: "ngspice".to_owned(),
        obligations: vec![Obligation::new(
            ObligationKind::Attribution,
            &["evidence/divider-comparison.csv"],
            "credit the upstream simulator in the comparison record",
        )],
        accepted: true,
        recorded_by: "builder".to_owned(),
        evidence: vec![
            ObjectRef::source(&project, "experiments/divider.json")
                .expect("the path is under experiments/"),
        ],
    };
    session
        .review_mut()
        .record(decision.clone())
        .expect("the decision records");
    session
        .save_revision(&release, Expectation::absent())
        .expect("the release saves");

    // A recipient with no optional services, no local libraries and no access token.
    let recipient = Recipient {
        id: "second builder".to_owned(),
        operations: vec!["repeat the divider comparison".to_owned()],
        services: false,
        local_libraries: false,
        tokens: false,
    };
    let handoff = session
        .prepare_handoff(&recipient)
        .expect("the handoff is prepared");
    assert!(
        !handoff.live_authority,
        "the recipient acquires no live authority"
    );
    assert!(
        handoff.blocked.is_empty(),
        "a reviewed dependency with a tested replacement blocks nothing: {:?}",
        handoff.blocked
    );
    assert_eq!(handoff.operations.len(), 1);
    assert!(
        handoff
            .notices
            .iter()
            .any(|notice| notice.kind == ObligationKind::Attribution),
        "the notice travels with what ships"
    );
    assert!(
        handoff
            .include
            .contains(&"electronics/Head.kicad_sch".to_owned()),
        "the editable sources travel"
    );

    // A delivery that would carry an access token is refused outright.
    let with_token = Recipient {
        tokens: true,
        ..recipient.clone()
    };
    assert!(matches!(
        session.prepare_handoff(&with_token),
        Err(Error::Refused(_))
    ));

    // A second copy withholds the required dependency: the affected operation is named, adoption
    // is blocked, and editing stays available.
    let mut second = session.fork("Head-copy").expect("the fork is made");
    assert!(
        second.origin().is_some(),
        "a fork records which revision it came from"
    );
    second.reload_review().expect("the review rebuilds");
    second
        .review_mut()
        .record(decision)
        .expect("the copy carries the same recorded decision");
    // Then the required dependency is withheld from this copy: its decision is invalidated.
    let invalidated = second.review_mut().invalidate("ngspice");
    assert_eq!(invalidated, vec!["ngspice".to_owned()]);
    let withheld = second
        .prepare_handoff(&Recipient {
            id: "third builder".to_owned(),
            ..recipient
        })
        .expect("the handoff is still prepared");
    assert!(
        withheld
            .blocked
            .iter()
            .any(|one| one.operation == "repeat the divider comparison"),
        "the affected operation is named: {:?}",
        withheld.blocked
    );
    let check = &withheld.operations[0];
    assert_eq!(check.status, Status::Blocked);
    assert!(check.reason.is_some());

    // Editing stays available even while adoption is blocked.
    install_restage(&mut second);
    second
        .stage_source(
            "materials/copper.json",
            json("ailuros.materials/1", "properties"),
            Role::Source,
        )
        .expect("a source stages");
    touch(&mut second, "materials/copper.json", "-r2");

    // Saving stays possible, and reports the block separately from the bytes it wrote.
    let blocked_save = second
        .save_revision(
            &destinations.path().join("Head-copy.ailuros"),
            Expectation::absent(),
        )
        .expect("the save runs");
    match &blocked_save {
        SaveOutcome::Blocked { receipt, blocked } => {
            assert!(receipt.is_some(), "the bytes are durable");
            assert!(!blocked.is_empty(), "and the block is reported separately");
        }
        other => panic!("expected a blocked adoption, got {other:?}"),
    }
    assert!(
        second.exported().is_some(),
        "the exported revision advances even when adoption does not"
    );

    // The previous release stays usable.
    let mut previous = Archive::open_path(&release).expect("the previous release still opens");
    let listed = Session::inspect(&mut previous, Limits::DEFAULT).expect("and still inspects");
    assert!(listed.verified);
    assert_eq!(listed.project, ProjectId("Head".to_owned()));
}
