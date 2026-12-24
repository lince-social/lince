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
    Applied, Conflict, Edit, Expectation, Recipient, Reconciled, SaveOutcome, Seed, Session, Staged,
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

/// A valid, empty local symbol library.
const SYMBOLS: &[u8] = b"(kicad_symbol_lib (version 20251024) (generator \"lince\"))\n";
/// The header `bench/contacts.csv` must carry.
const CONTACTS: &[u8] = b"part,pin,socket\nR1,1,A1\n";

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
    assert_blank_kicad_project(&session);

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
    assert_eq!(
        session.views(),
        0,
        "closing a view releases its subscription"
    );
    drop(session);

    let mut archive = Archive::open_path(&first).expect("the archive opens");
    let (mut session, reopened) =
        Session::open(&mut archive, Limits::DEFAULT).expect("the snapshot opens");
    assert_eq!(reopened.project, ProjectId("Head".to_owned()));
    assert_eq!(reopened.base, Some(revision.clone()));
    assert_eq!(sheets(&session), 1, "still exactly one root sheet");
    assert_eq!(boards(&session), 0, "and still no board");
    assert_blank_kicad_project(&session);

    // Add a component: one more valid local library.
    session
        .stage_source(
            "electronics/Local.kicad_sym",
            SYMBOLS.to_vec(),
            Role::Source,
        )
        .expect("the component library stages");

    // A destination that holds something this save did not read is never overwritten.
    let revoked = session
        .save_revision(
            &first,
            Expectation::at("Head", "a-revision-this-file-never-held"),
        )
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

    // Revoke write access to the destination itself, and try to save over what it holds.
    let before = std::fs::read(&first).expect("the last readable file reads");
    let revoked_access = Revoked::new(destinations.path());
    let refused = session.save_revision(&first, Expectation::at("Head", &revision.0));
    assert!(
        matches!(&refused, Err(Error::Package(why)) if why.contains("denied")),
        "a save without write access is reported, never half done: {refused:?}"
    );
    drop(revoked_access);
    assert_eq!(
        std::fs::read(&first).expect("the last readable file still reads"),
        before,
        "the last readable file is untouched"
    );
    assert_eq!(
        std::fs::read_dir(destinations.path())
            .expect("the destination directory lists")
            .count(),
        1,
        "and nothing staged was left beside it"
    );
    assert_eq!(
        session.unsaved(),
        vec!["electronics/Local.kicad_sym".to_owned()],
        "the draft keeps exactly the unsaved edit"
    );
    assert_eq!(session.base(), Some(&revision), "nothing was adopted");

    // Grant a new destination and recover the edit.
    let granted = tempdir().expect("a newly granted directory");
    let second = granted.path().join("Head-granted.ailuros");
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
    assert_eq!(session.base(), Some(&recovered_revision));
    assert!(session.unsaved().is_empty(), "the recovered edit is saved");
}

/// Write access to one directory is withdrawn while this lives, and given back when it drops.
struct Revoked {
    directory: std::path::PathBuf,
}

impl Revoked {
    fn new(directory: &std::path::Path) -> Revoked {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o555))
            .expect("withdraw write access");
        let probe = directory.join("probe");
        assert!(
            std::fs::write(&probe, b"x").is_err(),
            "write access is really withdrawn; this test cannot run as root"
        );
        Revoked {
            directory: directory.to_path_buf(),
        }
    }
}

impl Drop for Revoked {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.directory, std::fs::Permissions::from_mode(0o755));
    }
}

/// The session's entry is a KiCad project whose only sheet is an empty root sheet, read back by
/// the shared KiCad codec rather than by counting file names.
fn assert_blank_kicad_project(session: &Session) {
    use lince_ecad::kicad::project::ProjectFile;
    use lince_ecad::kicad::sheet::SheetFile;
    let entry = session.entry().to_owned();
    assert!(
        entry.ends_with(".kicad_pro"),
        "the entry is the KiCad project: {entry}"
    );
    let name = entry.trim_start_matches("electronics/");
    let project = ProjectFile::parse(name, session.bytes_of(&entry).expect("the entry is staged"))
        .expect("the project file parses");
    let listed = project.sheets().expect("the project lists its sheets");
    assert_eq!(listed.len(), 1, "the project lists one sheet: {listed:?}");
    let sheet_path = session
        .sources()
        .keys()
        .find(|path| path.ends_with(".kicad_sch"))
        .expect("the sheet is staged")
        .clone();
    let sheet = SheetFile::parse(
        sheet_path.trim_start_matches("electronics/"),
        session.bytes_of(&sheet_path).expect("the sheet bytes"),
    )
    .expect("the root sheet parses");
    assert!(
        sheet.sheets().is_empty(),
        "the root sheet has no child sheet"
    );
    assert!(sheet.symbols().is_empty(), "and no component yet");
    assert_eq!(
        listed[0].uuid,
        sheet.uuid(),
        "the project names this very sheet as its root"
    );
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
        .stage_source(
            "experiments/probe.json",
            json("ailuros.experiment/1", "probes"),
            Role::Source,
        )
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
    assert_eq!(
        restored.len(),
        2,
        "a selection that still resolves comes back"
    );
    assert_eq!(
        lost.len(),
        1,
        "and one that does not is reported, not replaced"
    );
}

#[test]
fn a_preview_tracks_every_member_even_when_only_a_reference_role_changes() {
    let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a blank project");
    install_restage(&mut session);
    let path = "materials/copper.json";
    let note = "evidence/notes.md";
    let original = json("ailuros.materials/1", "properties");
    session
        .stage_source(path, original.clone(), Role::Source)
        .unwrap();
    let edit = Edit::Material {
        region: ObjectRef::source(session.project(), path).unwrap(),
        revision: "-r2".into(),
    };
    let intact = session.preview(&edit).unwrap();
    for change in [
        Some(("one", Role::Reference)),
        Some(("two", Role::Reference)),
        Some(("two", Role::Source)),
        None,
    ] {
        let preview = session.preview(&edit).unwrap();
        if let Some((bytes, role)) = change {
            session
                .stage_source(note, bytes.as_bytes().to_vec(), role)
                .unwrap();
        } else {
            session.unstage_source(note).expect("remove the note");
        }
        assert!(matches!(
            session.apply(preview),
            Err(Error::Refused(reason)) if reason.contains("staged sources changed")
        ));
        assert_eq!(session.bytes_of(path), Some(original.as_slice()));
        assert_eq!(session.journal_sources().unwrap()[path], original);
    }

    // Restoring the exact graph restores the earlier preview's input.
    session.apply(intact).expect("the original revision is back");
    let mut edited = original;
    edited.extend_from_slice(b"-r2");
    assert_eq!(session.bytes_of(path), Some(edited.as_slice()));
    assert_eq!(session.journal_sources().unwrap()[path], edited);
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
        .stage_source(
            "materials/copper.json",
            json("ailuros.materials/1", "properties"),
            Role::Source,
        )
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
        .stage_source(
            "materials/copper.json",
            json("ailuros.materials/1", "properties"),
            Role::Source,
        )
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
    touch(&mut session, "bench/contacts.csv", "R2,1,A2\n");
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
        .save_revision(
            &other_path,
            Expectation::at("Head", "a-revision-this-file-never-held"),
        )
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
    let older = session
        .run(spec.clone(), &runner)
        .expect("the first run starts");

    touch(&mut session, "bench/contacts.csv", "R3,1,A3\n");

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
    // The published card's board, so moving J1 is a real placement edit through the KiCad codec.
    let card_board = members_of(std::path::Path::new(CARD_ARCHIVE))
        .remove("electronics/divider.kicad_pcb")
        .expect("the card carries its board");
    for (path, bytes) in [
        ("electronics/Head.kicad_pcb", card_board),
        ("bench/contacts.csv", CONTACTS.to_vec()),
        (
            "assembly/model-selections.json",
            br#"{"schema":"ailuros.model-selections/1","selections":[]}"#.to_vec(),
        ),
        (
            "mechanical/lamp.json",
            json("ailuros.features/1", "features"),
        ),
        (
            "materials/copper.json",
            json("ailuros.materials/1", "properties"),
        ),
        (
            "evidence/calibration.json",
            br#"{"instrument":"probe-1","offset_v":0.001}"#.to_vec(),
        ),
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
        // KiCad boards and model selections are written by their native codecs; every other
        // family by the discipline writer this test installs.
        let applied = match *path {
            "electronics/Head.kicad_pcb" => {
                let preview = session
                    .preview(&Edit::Sheet(lince_ecad::kicad::edit::Edit {
                        file: "Head.kicad_pcb".to_owned(),
                        target: lince_ecad::kicad::edit::Target::Placement {
                            uuid: "9a510d2b-744a-40a6-aaeb-000000000100".to_owned(),
                        },
                        change: lince_ecad::kicad::edit::Change::MoveFootprint {
                            to: [11_000_000, 5_000_000],
                            rotation_mdeg: 0,
                            side: lince_ecad::kicad::Side::Front,
                        },
                    }))
                    .expect("moving J1 previews");
                assert_eq!(preview.sources, vec![path.to_string()]);
                session.apply(preview).expect("moving J1 applies")
            }
            "assembly/model-selections.json" => {
                let selection = lince_ailuros_project::sources::ModelSelection {
                    occurrence: "head-1".to_owned(),
                    variant: "timed".to_owned(),
                    interface_revision: "1".to_owned(),
                    model: "timing-strip".to_owned(),
                    model_revision: "2".to_owned(),
                    file: "experiments/timing.json".to_owned(),
                    digest: "5f0e0b3a9c4d2e1f00112233445566778899aabbccddeeff0011223344556677".to_owned(),
                    ports: BTreeMap::new(),
                    overrides: BTreeMap::new(),
                };
                let preview = session
                    .preview(&Edit::Model {
                        occurrence: "head-1".to_owned(),
                        selection,
                    })
                    .expect("forking the strip previews");
                assert_eq!(preview.sources, vec![path.to_string()]);
                session.apply(preview).expect("forking the strip applies")
            }
            _ => touch(&mut session, path, "-next"),
        };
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
fn revoked_or_replaced_providers_stop_only_their_own_runs_before_a_regrant() {
    use std::cell::{Cell, RefCell};

    struct Selection {
        jobs: Only,
        kicad: Cell<Option<&'static str>>,
        stops: RefCell<Vec<Running>>,
    }
    impl Jobs for Selection {
        fn capabilities(&self) -> Vec<Capability> {
            let mut offers = self.jobs.capabilities();
            if self.kicad.get().is_none() {
                for c in &mut offers {
                    if c.id == JobKind::KicadNetlist.id() {
                        *c = Capability::unavailable(c.id, "grant withdrawn");
                    }
                }
            }
            offers
        }

        fn provider_key(&self, kind: JobKind) -> Option<String> {
            if kind == JobKind::KicadNetlist {
                self.kicad.get().map(str::to_owned)
            } else {
                None
            }
        }

        fn dispatch(&self, spec: &JobSpec) -> Result<Running, Error> {
            self.jobs.dispatch(spec)
        }

        fn cancel(&self, running: &Running) -> Result<(), Error> {
            self.stops.borrow_mut().push(running.clone());
            Ok(())
        }
    }

    for changed in [None, Some("replacement")] {
        let mut session = Session::new_project("Head", Seed::Sheet).unwrap().0;
        let runner = Selection {
            jobs: Only::new(&[JobKind::NativeDc, JobKind::KicadNetlist]),
            kicad: Cell::new(Some("original")),
            stops: RefCell::default(),
        };
        session.offer(&runner);
        let spec = |kind: JobKind| JobSpec::new(
            kind, BTreeMap::new(), serde_json::json!({"experiment":kind.id()}),
        );
        let active = session.run(spec(JobKind::NativeDc), &runner).unwrap();
        let old = session.run(spec(JobKind::KicadNetlist), &runner).unwrap();
        assert!(session.refresh_access(&runner).is_empty());
        runner.kicad.set(changed);
        let mut withdrawn = session.refresh_access(&runner);
        assert_eq!(withdrawn.len(), 1);
        let (stopped, outcome) = withdrawn.pop().unwrap();
        outcome.unwrap();
        assert_eq!(stopped, old);
        assert_eq!(&*runner.stops.borrow(), std::slice::from_ref(&old));
        assert_eq!(session.ledger().in_flight(), [active.id]);
        if changed.is_none() {
            assert!(session.run(spec(JobKind::KicadNetlist), &runner).is_err());
            assert_eq!(runner.jobs.next.get(), 2);
        }

        runner.kicad.set(Some("original"));
        assert!(session.refresh_access(&runner).is_empty());
        let current = session.run(spec(JobKind::KicadNetlist), &runner).unwrap();
        assert!(matches!(session.deliver(completed(&old)), Ok(Landed::Stale { .. })));
        for run in [active, current] {
            assert!(matches!(session.deliver(completed(&run)), Ok(Landed::Current { .. })));
        }
        assert!(session.ledger().in_flight().is_empty());
    }
}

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

    // A temperature-dependent property with explicit bounds: two rows, each valid over its own
    // interval. An endpoint is answered by its row; a point outside every interval, or in the gap
    // between them, is out of domain — never extrapolated or interpolated.
    use lince_specimen::properties::pack::{Kind, Pack, Resolution};
    let row = |id: &str, kelvin: [f64; 2], ohm_m: f64| {
        serde_json::json!({
            "id": id, "material": "track", "source": "synthetic", "source_revision": "1",
            "license": "CC0-1.0", "retrieved": "2026-12-18", "method": "four-wire",
            "uncertainty": 1e-9, "basis": "measured",
            "kelvin": kelvin, "pressure_pa": [90000.0, 110000.0],
            "value": { "Resistivity": { "value": ohm_m, "unit": "Ω·m" } }
        })
    };
    let pack = serde_json::json!({
        "schema": 1,
        "revision": "track@1",
        "entries": [
            row("cold", [273.15, 323.15], 1.0e-6),
            row("warm", [323.25, 373.15], 1.2e-6),
        ]
    });
    let pack = Pack::import(&serde_json::to_vec(&pack).unwrap()).expect("the bounded pack reads");
    let at = |kelvin: f64| pack.resolve("track", Kind::Resistivity, kelvin, 101_325.);
    match at(373.15) {
        Resolution::Supported(c) => assert_eq!(c.id, "warm", "the endpoint belongs to its row"),
        other => panic!("the endpoint is inside the interval: {other:?}"),
    }
    for outside in [400.0, 323.2, 250.0] {
        match at(outside) {
            Resolution::OutOfDomain(rejected) => assert!(
                rejected.iter().all(|(_, why)| why == "outside evidence conditions"),
                "{outside} K: {rejected:?}"
            ),
            other => panic!("{outside} K must not be extrapolated: {other:?}"),
        }
    }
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

// --- package_recovery through the session ---------------------------------------------------

/// An export interrupted at any of the four points discards no local edit. Before the replacement
/// the original survives and the session says the destination is older than what it staged; after
/// the replacement the destination holds exactly the staged receipt. Either way the builder retries
/// with the expectation that matches what survived, and the edit lands.
#[test]
fn package_recovery_an_interrupted_export_keeps_local_edits() {
    use lince_ailuros_package::write::{
        Interrupt, Outcome as Written, discard_temporaries, recover,
    };

    let destinations = tempdir().expect("a scratch directory");
    let path = destinations.path().join("Head.ailuros");
    let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a blank project");
    let first = match session
        .save_revision(&path, Expectation::absent())
        .expect("the first save runs")
    {
        SaveOutcome::Saved { revision, .. } => revision,
        other => panic!("expected a saved revision, got {other:?}"),
    };
    let original = std::fs::read(&path).expect("the saved file reads");
    session
        .stage_source(
            "electronics/Local.kicad_sym",
            SYMBOLS.to_vec(),
            Role::Source,
        )
        .expect("a local edit stages");

    for at in [
        Interrupt::AfterStaging,
        Interrupt::AfterVerification,
        Interrupt::BeforeReplacement,
    ] {
        let outcome = session
            .save_revision_interrupted(&path, Expectation::at("Head", &first.0), at)
            .expect("the interrupted export reports where it stopped");
        let Written::Interrupted {
            receipt, temporary, ..
        } = outcome
        else {
            panic!("the export was supposed to stop at {at:?}");
        };
        assert_ne!(
            receipt.revision, first.0,
            "{at:?}: the staged snapshot is a new revision"
        );
        assert_eq!(
            std::fs::read(&path).expect("the destination reads"),
            original,
            "{at:?}: before the replacement the original survives"
        );
        assert_eq!(
            session.unsaved(),
            vec!["electronics/Local.kicad_sym".to_owned()],
            "{at:?}: the local edit is still there"
        );
        assert_eq!(session.base(), Some(&first), "{at:?}: nothing was adopted");
        assert_eq!(session.exported(), Some(&first), "{at:?}: nor exported");
        match session.reconcile(&path).expect("the reconciliation runs") {
            Reconciled::DestinationIsOlder {
                destination,
                pending,
            } => {
                assert_eq!(destination.revision, first.0, "{at:?}");
                assert_eq!(pending, receipt, "{at:?}: the staged receipt is named");
            }
            other => panic!("{at:?}: expected an older destination, got {other:?}"),
        }
        let leftover = temporary.expect("the staged sibling is still on disk");
        let recovery = recover(&path, Limits::DEFAULT).expect("one complete snapshot survives");
        assert_eq!(recovery.stale_temporaries, vec![leftover]);
        discard_temporaries(&path, &recovery.stale_temporaries).expect("discard the leftover");
    }

    // Interrupted after the durable replacement, before the receipt was recorded.
    let outcome = session
        .save_revision_interrupted(
            &path,
            Expectation::at("Head", &first.0),
            Interrupt::AfterReplacement,
        )
        .expect("the interrupted export reports where it stopped");
    let Written::Interrupted {
        receipt, temporary, ..
    } = outcome
    else {
        panic!("the export was supposed to stop after the replacement");
    };
    assert_eq!(temporary, None, "the staged file became the destination");
    match session.reconcile(&path).expect("the reconciliation runs") {
        Reconciled::DestinationIsOurs(found) => assert_eq!(found, receipt),
        other => panic!("expected the destination to hold the staged receipt, got {other:?}"),
    }
    assert_eq!(
        session.unsaved(),
        vec!["electronics/Local.kicad_sym".to_owned()],
        "an unrecorded receipt adopts nothing on its own"
    );

    // The retry names what survived, and lands the same revision.
    let retried = match session
        .save_revision(&path, Expectation::at("Head", &receipt.revision))
        .expect("the retry runs")
    {
        SaveOutcome::Saved { revision, .. } => revision,
        other => panic!("expected a saved revision, got {other:?}"),
    };
    assert_eq!(
        retried.0, receipt.revision,
        "the same contents keep the same revision"
    );
    assert_eq!(session.base(), Some(&retried));
    assert!(session.unsaved().is_empty());
    let mut archive = Archive::open_path(&path).expect("the destination opens");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("and reopens");
    assert_eq!(
        reopened.bytes_of("electronics/Local.kicad_sym"),
        Some(SYMBOLS),
        "the edit travelled"
    );
}

/// The published study, read as Project contents previews it before opening: every path with its
/// role, digest, origin and family, the unfamiliar members named with the capability they lack,
/// and the dependency inventory. An unfamiliar member stays read-only after opening, and an archive
/// with one corrupt member is refused whole.
#[test]
fn package_recovery_project_contents_preview_and_no_partial_import() {
    use sha2::{Digest as _, Sha256};
    use std::io::Read as _;

    const STUDY: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/trails/final/ailuros/examples/Divider-study.ailuros"
    );
    let hex = |bytes: &[u8]| -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    };
    let member = |name: &str| -> Vec<u8> {
        use lince_ailuros_package::read::Source as _;
        let mut zip = Archive::open_path(std::path::Path::new(STUDY)).expect("the study opens");
        let mut bytes = Vec::new();
        zip.open(name)
            .expect("the member exists")
            .read_to_end(&mut bytes)
            .expect("the member reads");
        bytes
    };

    let mut archive = Archive::open_path(std::path::Path::new(STUDY)).expect("the study opens");
    let listed = Session::inspect(&mut archive, Limits::DEFAULT).expect("it inspects");
    assert_eq!(listed.format_version, 1);
    assert_eq!(listed.project, ProjectId("ailuros-divider".to_owned()));
    assert_eq!(listed.revision.0, "study-3");
    assert!(
        listed.verified,
        "every digest was checked against the streamed bytes"
    );
    assert_eq!(listed.files.len(), 17);
    for file in &listed.files {
        assert_eq!(
            file.digest,
            hex(&member(&file.path)),
            "{} digest",
            file.path
        );
    }
    let by_path = |path: &str| {
        listed
            .files
            .iter()
            .find(|file| file.path == path)
            .unwrap_or_else(|| panic!("{path} is listed"))
    };
    let result = by_path("evidence/divider-op.csv");
    assert_eq!(result.role, Role::Derived);
    assert_eq!(
        result.inputs,
        vec!["experiments/divider-op.json", "experiments/divider.cir"]
    );
    assert_eq!(
        result.producer.as_deref(),
        Some("ngspice-45 via ailuros-divider/1 Linux-x86_64")
    );
    assert_eq!(
        by_path("electronics/divider.kicad_sch").family,
        Some("kicad-sheet")
    );
    assert_eq!(
        by_path("electronics/divider.kicad_pcb").family,
        Some("kicad-board")
    );
    assert_eq!(by_path("bench/contacts.csv").family, Some("bench-contacts"));
    assert_eq!(by_path("experiments/divider.cir").role, Role::Reference);
    assert_eq!(
        by_path("experiments/divider.cir").family,
        None,
        "no family claims a deck"
    );
    assert!(
        listed
            .unavailable
            .iter()
            .any(|why| why.starts_with("experiments/divider.cir") && why.contains("read-only")),
        "the missing capability is named per member: {:?}",
        listed.unavailable
    );
    assert_eq!(
        listed.dependencies.len(),
        2,
        "the inventory is listed before opening"
    );

    // Opened, the unfamiliar deck is kept byte for byte and no edit may rewrite it.
    let mut archive = Archive::open_path(std::path::Path::new(STUDY)).expect("the study opens");
    let (mut session, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
    // A materials editor is installed; nothing that owns experiments is. Its writer still tries to
    // rewrite the deck its region names.
    session.install_writer(Discipline::Materials, restage);
    let deck = member("experiments/divider.cir");
    let project = session.project().clone();
    let refused = session.preview(&Edit::Material {
        region: ObjectRef::source(&project, "experiments/divider.cir").expect("complete"),
        revision: "-edited".to_owned(),
    });
    assert!(
        matches!(&refused, Err(Error::Unsupported { what, reason })
            if what.contains("experiments/divider.cir") && reason.contains("no known source family")),
        "an unfamiliar source is read-only: {refused:?}"
    );
    assert_eq!(
        session.bytes_of("experiments/divider.cir"),
        Some(deck.as_slice())
    );

    // One corrupt member refuses the whole archive, names the member and imports nothing.
    let mut bytes = std::fs::read(STUDY).expect("the study reads");
    let contacts = member("bench/contacts.csv");
    let at = bytes
        .windows(contacts.len())
        .position(|window| window == contacts.as_slice())
        .expect("the stored contact map is in the archive bytes");
    bytes[at + contacts.len() - 2] ^= 0x01;
    let home = tempdir().expect("an empty journal home");
    let mut corrupt = Archive::from_bytes(bytes).expect("the central directory still reads");
    let refused = Session::open_in(home.path(), &mut corrupt, Limits::DEFAULT);
    assert!(
        matches!(&refused, Err(Error::Package(why))
            if why.contains("member bench/contacts.csv could not be read intact")),
        "the corrupt member is named: {:?}",
        refused.as_ref().err()
    );
    assert_eq!(
        std::fs::read_dir(home.path())
            .expect("the home lists")
            .count(),
        0,
        "nothing of the refused archive was imported"
    );
}

// --- 01-project: one project, one revision, one set of bytes --------------------------------

/// The published examples, which an earlier writer (the script in `Divider.lingua`) produced.
const CARD_ARCHIVE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
);
const STUDY_ARCHIVE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/final/ailuros/examples/Divider-study.ailuros"
);

/// Every member of an archive, by path.
fn members_of(path: &std::path::Path) -> BTreeMap<String, Vec<u8>> {
    use lince_ailuros_package::read::{Package, Source as _};
    use std::io::Read as _;
    let mut archive = Archive::open_path(path).expect("the archive opens");
    let package = Package::validate(&mut archive, Limits::DEFAULT).expect("it validates");
    let names: Vec<String> = package
        .files()
        .iter()
        .map(|file| file.path.as_str().to_owned())
        .collect();
    names
        .into_iter()
        .map(|name| {
            let mut bytes = Vec::new();
            archive
                .open(&name)
                .expect("the member opens")
                .read_to_end(&mut bytes)
                .expect("the member reads");
            (name, bytes)
        })
        .collect()
}

/// Two archives with the same project and revision and different content are a conflict: when
/// inspected beside the open session, and when a save would replace one with the other.
#[test]
fn a_same_identity_archive_with_other_content_is_a_conflict() {
    use lince_ailuros_package::read::Package;
    use lince_ailuros_package::write::{Snapshot, write_snapshot};

    let scratch = tempdir().expect("a scratch directory");
    let ours = scratch.path().join("Head.ailuros");
    let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a blank project");
    let revision = match session
        .save_revision(&ours, Expectation::absent())
        .expect("the save runs")
    {
        SaveOutcome::Saved { revision, .. } => revision,
        other => panic!("expected a saved revision, got {other:?}"),
    };

    // Another program writes the same project and revision labels over different bytes.
    let mut archive = Archive::open_path(&ours).expect("our archive opens");
    let package = Package::validate(&mut archive, Limits::DEFAULT).expect("it validates");
    let mut theirs = Snapshot::from_package(&package, &mut archive).expect("it reads whole");
    drop(archive);
    theirs
        .members
        .get_mut(
            &lince_ailuros_package::PackagePath::new("electronics/sym-lib-table").expect("a path"),
        )
        .expect("the table is a member")
        .bytes
        .extend_from_slice(b"# added elsewhere\n");
    let other = scratch.path().join("Head-elsewhere.ailuros");
    write_snapshot(&theirs, &other, &Expectation::absent(), Limits::DEFAULT)
        .expect("the other archive is written");

    let mut same = Archive::open_path(&ours).expect("our archive opens");
    let listed = Session::inspect(&mut same, Limits::DEFAULT).expect("it inspects");
    assert_eq!(
        session.conflict_with(&listed),
        None,
        "our own bytes are no conflict"
    );
    let mut elsewhere = Archive::open_path(&other).expect("the other archive opens");
    let listed = Session::inspect(&mut elsewhere, Limits::DEFAULT).expect("it inspects");
    assert_eq!(listed.project, *session.project());
    assert_eq!(listed.revision, revision, "the same labels");
    match session.conflict_with(&listed) {
        Some(Conflict::Destination {
            project,
            revision: claimed,
            digest,
        }) => {
            assert_eq!(project, ProjectId("Head".to_owned()));
            assert_eq!(claimed, revision);
            assert!(digest.contains("electronics/sym-lib-table"), "{digest}");
        }
        other => panic!("expected a conflict, got {other:?}"),
    }

    // The other archive replaces ours on disk; a save that expects our revision refuses to
    // overwrite it, and the local edit stays.
    std::fs::copy(&other, &ours).expect("the external change lands");
    let external = std::fs::read(&ours).expect("it reads");
    session
        .stage_source(
            "electronics/Local.kicad_sym",
            SYMBOLS.to_vec(),
            Role::Source,
        )
        .expect("a local edit stages");
    match session
        .save_revision(&ours, Expectation::at("Head", &revision.0))
        .expect("the save reports")
    {
        SaveOutcome::Conflicted(Conflict::Destination { revision: at, .. }) => {
            assert_eq!(at, revision);
        }
        other => panic!("expected a conflict, got {other:?}"),
    }
    assert_eq!(
        std::fs::read(&ours).expect("it reads"),
        external,
        "nothing overwritten"
    );
    assert_eq!(
        session.unsaved(),
        vec!["electronics/Local.kicad_sym".to_owned()]
    );
}

/// 01-project.lingua: "Opening a different archive with the same project and revision IDs but
/// different content must surface a conflict." Also for a revision saved earlier in this home,
/// not only the one last exported.
#[test]
fn an_earlier_saved_revision_with_other_content_is_a_conflict() {
    use lince_ailuros_package::read::Package;
    use lince_ailuros_package::write::{Snapshot, write_snapshot};

    let scratch = tempdir().expect("a scratch directory");
    let first_path = scratch.path().join("Head.ailuros");
    let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a blank project");
    let first = match session
        .save_revision(&first_path, Expectation::absent())
        .expect("the save runs")
    {
        SaveOutcome::Saved { revision, .. } => revision,
        other => panic!("expected a saved revision, got {other:?}"),
    };

    // Another program rewrites the first revision's bytes under the same labels.
    let mut archive = Archive::open_path(&first_path).expect("our archive opens");
    let package = Package::validate(&mut archive, Limits::DEFAULT).expect("it validates");
    let mut theirs = Snapshot::from_package(&package, &mut archive).expect("it reads whole");
    drop(archive);
    theirs
        .members
        .get_mut(
            &lince_ailuros_package::PackagePath::new("electronics/sym-lib-table").expect("a path"),
        )
        .expect("the table is a member")
        .bytes
        .extend_from_slice(b"# added elsewhere\n");
    let forged = scratch.path().join("Head-elsewhere.ailuros");
    write_snapshot(&theirs, &forged, &Expectation::absent(), Limits::DEFAULT)
        .expect("the other archive is written");

    // This home moves on to a second revision, so the first is no longer the exported one.
    session
        .stage_source(
            "electronics/Local.kicad_sym",
            SYMBOLS.to_vec(),
            Role::Source,
        )
        .expect("a local edit stages");
    let second_path = scratch.path().join("Head-2.ailuros");
    let second = match session
        .save_revision(&second_path, Expectation::absent())
        .expect("the second save runs")
    {
        SaveOutcome::Saved { revision, .. } => revision,
        other => panic!("expected a saved revision, got {other:?}"),
    };
    assert_ne!(first, second);
    assert_eq!(session.exported(), Some(&second));

    // Our own first revision is no conflict; the rewritten one is, naming the differing file.
    let mut ours = Archive::open_path(&first_path).expect("our first archive opens");
    let listed = Session::inspect(&mut ours, Limits::DEFAULT).expect("it inspects");
    assert_eq!(listed.revision, first);
    assert_eq!(session.conflict_with(&listed), None, "our own bytes are no conflict");
    let mut elsewhere = Archive::open_path(&forged).expect("the other archive opens");
    let listed = Session::inspect(&mut elsewhere, Limits::DEFAULT).expect("it inspects");
    assert_eq!(listed.revision, first, "the same labels");
    match session.conflict_with(&listed) {
        Some(Conflict::Destination {
            revision, digest, ..
        }) => {
            assert_eq!(revision, first);
            assert!(digest.contains("electronics/sym-lib-table"), "{digest}");
        }
        other => panic!("expected a conflict, got {other:?}"),
    }
}

/// 01-project.lingua: "Preserve older projects and report unavailable capabilities when opening
/// them." A sheet from a KiCad generation before the supported one is inspected with its editing
/// reported unavailable and the reason, opens, and travels byte for byte through another save.
#[test]
fn an_older_sheet_opens_preserved_and_its_editing_is_reported_unavailable() {
    use lince_ailuros_package::read::Package;
    use lince_ailuros_package::write::{Snapshot, write_snapshot};

    let scratch = tempdir().expect("a scratch directory");
    let path = scratch.path().join("Head.ailuros");
    let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a blank project");
    session
        .save_revision(&path, Expectation::absent())
        .expect("the save runs");

    // The same project with its sheet declaring a KiCad 5 file version.
    let mut archive = Archive::open_path(&path).expect("our archive opens");
    let package = Package::validate(&mut archive, Limits::DEFAULT).expect("it validates");
    let mut older = Snapshot::from_package(&package, &mut archive).expect("it reads whole");
    drop(archive);
    let sheet_path = older
        .members
        .keys()
        .find(|member| member.as_str().ends_with(".kicad_sch"))
        .cloned()
        .expect("the sheet is a member");
    let member = older.members.get_mut(&sheet_path).expect("the sheet");
    let text = String::from_utf8(member.bytes.clone()).expect("UTF-8");
    let at = text.find("(version ").expect("a declared version") + "(version ".len();
    let end = at + text[at..].find(')').expect("a closed version");
    member.bytes = format!("{}20171130{}", &text[..at], &text[end..]).into_bytes();
    let original = member.bytes.clone();
    let sheet = sheet_path.as_str().to_owned();
    // A legitimate older project still identifies the exact bytes it contains.
    let mut members = session.sources().clone();
    members.insert(sheet.clone(), Staged::new(original.clone(), member.role));
    older.revision = lince_ailuros_project::session::revision_of(
        session.project(), session.entry(), &members,
    ).0;
    let older_path = scratch.path().join("Head-older.ailuros");
    write_snapshot(&older, &older_path, &Expectation::absent(), Limits::DEFAULT)
        .expect("the older archive is written");

    // Inspected: editing that sheet is reported unavailable, with the reason.
    let mut archive = Archive::open_path(&older_path).expect("it opens");
    let listed = Session::inspect(&mut archive, Limits::DEFAULT).expect("it inspects");
    assert!(
        listed
            .unavailable
            .iter()
            .any(|why| why.contains(&sheet) && why.contains("predates")),
        "{:?}",
        listed.unavailable
    );

    // Opened: kept byte for byte, and the only member this build reads without editing.
    let mut archive = Archive::open_path(&older_path).expect("it opens");
    let (mut opened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
    assert_eq!(opened.bytes_of(&sheet), Some(original.as_slice()));
    let read_only = opened.read_only_members();
    assert!(
        matches!(read_only.as_slice(), [(path, why)] if *path == sheet && why.contains("predates")),
        "{read_only:?}"
    );

    // Saved by this build: the older sheet travels unchanged.
    let again = scratch.path().join("Head-again.ailuros");
    opened
        .save_revision(&again, Expectation::absent())
        .expect("it saves");
    let mut archive = Archive::open_path(&again).expect("it opens");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    assert_eq!(reopened.bytes_of(&sheet), Some(original.as_slice()));
}

/// One container version admits a protoboard alone, a board alone and both, and a design an
/// earlier writer saved survives being opened and saved by this one: the same member bytes, the
/// same project and the same revision. What a project holds never moves its format version or
/// its identity: one project saved with both, then without its bench map, then without its
/// board, stays the same project at the same version, each save its own revision.
#[test]
fn one_package_version_admits_protoboard_board_and_both() {
    let scratch = tempdir().expect("a scratch directory");

    // A protoboard only.
    let (mut bench, _) = Session::new_project("Bench", Seed::Protoboard).expect("a protoboard");
    let bench_path = scratch.path().join("Bench.ailuros");
    bench
        .save_revision(&bench_path, Expectation::absent())
        .expect("the protoboard saves");

    // A board only: the card without its bench map.
    let mut archive = Archive::open_path(std::path::Path::new(CARD_ARCHIVE)).expect("the card");
    let (mut board, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
    board
        .unstage_source("bench/contacts.csv")
        .expect("the bench map was staged");
    let board_path = scratch.path().join("Board.ailuros");
    board
        .save_revision(&board_path, Expectation::absent())
        .expect("the board saves");

    // The same project with its bench map and without its board.
    let mut archive = Archive::open_path(std::path::Path::new(CARD_ARCHIVE)).expect("the card");
    let (mut unboarded, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
    unboarded
        .unstage_source("electronics/divider.kicad_pcb")
        .expect("the board was staged");
    let unboarded_path = scratch.path().join("Unboarded.ailuros");
    unboarded
        .save_revision(&unboarded_path, Expectation::absent())
        .expect("the protoboard without a board saves");

    // Both: the card exactly as the earlier writer published it, saved by this one untouched.
    let mut archive = Archive::open_path(std::path::Path::new(CARD_ARCHIVE)).expect("the card");
    let (mut both, opened) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
    let both_path = scratch.path().join("Both.ailuros");
    let saved = both
        .save_revision(&both_path, Expectation::absent())
        .expect("the card saves");
    let revision = saved.receipt().expect("a receipt").revision.clone();
    assert_eq!(
        Some(&lince_ailuros_project::RevisionId(revision)),
        opened.base.as_ref(),
        "untouched contents keep the revision they were opened at"
    );
    assert_eq!(
        members_of(&both_path),
        members_of(std::path::Path::new(CARD_ARCHIVE)),
        "every member of the earlier design survives byte for byte"
    );

    let mut card_revisions = std::collections::BTreeSet::new();
    for (path, bench_files, boards) in [
        (&bench_path, true, false),
        (&board_path, false, true),
        (&both_path, true, true),
        (&unboarded_path, true, false),
    ] {
        let mut archive = Archive::open_path(path).expect("the archive opens");
        let listed = Session::inspect(&mut archive, Limits::DEFAULT).expect("it inspects");
        if path != &bench_path {
            assert_eq!(
                listed.project, opened.project,
                "{}: changing what it holds keeps the project",
                path.display()
            );
            assert!(
                card_revisions.insert(listed.revision.clone()),
                "{}: each content set is its own revision",
                path.display()
            );
        }
        assert_eq!(listed.format_version, 1, "{}", path.display());
        assert!(listed.verified);
        let has = |suffix: &str| listed.files.iter().any(|file| file.path.ends_with(suffix));
        assert_eq!(has("contacts.csv"), bench_files, "{}", path.display());
        assert_eq!(has(".kicad_pcb"), boards, "{}", path.display());
        let mut archive = Archive::open_path(path).expect("the archive opens");
        Session::open(&mut archive, Limits::DEFAULT).expect("and reopens");
    }
}

/// Open a chosen revision from its unpacked working directory, edit it there, save a new revision
/// atomically, reopen the result with nothing else and name every dependency that must still be
/// supplied. Nothing in the snapshot grants access to a device.
#[test]
fn an_unpacked_revision_is_edited_saved_and_reopened_offline() {
    use lince_ailuros_package::read::Directory;

    let scratch = tempdir().expect("a scratch directory");
    let unpacked = scratch.path().join("study");
    let manifest = members_of(std::path::Path::new(STUDY_ARCHIVE));
    for (path, bytes) in &manifest {
        let target = unpacked.join(path);
        std::fs::create_dir_all(target.parent().expect("a parent")).expect("a directory");
        std::fs::write(target, bytes).expect("unpack");
    }
    {
        use lince_ailuros_package::read::Source as _;
        use std::io::Read as _;
        let mut archive =
            Archive::open_path(std::path::Path::new(STUDY_ARCHIVE)).expect("the study");
        let mut bytes = Vec::new();
        archive
            .open("manifest.json")
            .expect("the manifest")
            .read_to_end(&mut bytes)
            .expect("reads");
        std::fs::write(unpacked.join("manifest.json"), bytes).expect("unpack the manifest");
    }

    let mut directory = Directory::new(&unpacked).expect("the working directory");
    let (mut session, opened) = Session::open(&mut directory, Limits::DEFAULT).expect("it opens");
    assert_eq!(opened.base.as_ref().map(|r| r.0.as_str()), Some("study-3"));
    let jobs: Vec<_> = opened
        .capabilities
        .iter()
        .filter(|capability| capability.id.starts_with("job."))
        .collect();
    assert!(jobs.len() >= 17, "every job kind is listed: {jobs:?}");
    assert!(
        jobs.iter().all(|capability| !capability.available),
        "opening ran nothing and offers no worker or device: {jobs:?}"
    );

    session
        .stage_source(
            "materials/copper.json",
            json("ailuros.materials/1", "properties"),
            Role::Source,
        )
        .expect("an edit in the working directory stages");
    let packed = scratch.path().join("Study.ailuros");
    let revision = session
        .save_revision(&packed, Expectation::absent())
        .expect("the save runs")
        .receipt()
        .expect("a receipt")
        .revision
        .clone();
    assert_ne!(revision, "study-3", "changed contents get a fresh revision");
    assert_eq!(
        std::fs::read_dir(scratch.path()).expect("lists").count(),
        2,
        "the working directory and the saved file, nothing staged beside it"
    );
    drop(session);
    drop(directory);
    std::fs::remove_dir_all(&unpacked).expect("the working directory is gone");

    let mut archive = Archive::open_path(&packed).expect("the saved revision opens");
    let listed = Session::inspect(&mut archive, Limits::DEFAULT).expect("it inspects offline");
    assert_eq!(listed.revision.0, revision);
    for (id, operation) in [
        ("ngspice", "repeat operating point"),
        ("kicad-cli", "repeat board checks"),
    ] {
        assert!(
            listed.unavailable.iter().any(|why| why.starts_with(id)
                && why.contains("must be supplied")
                && why.contains(operation)),
            "{id} is named as a dependency to supply: {:?}",
            listed.unavailable
        );
    }
    let mut archive = Archive::open_path(&packed).expect("the saved revision opens");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    assert_eq!(
        reopened.bytes_of("materials/copper.json"),
        Some(json("ailuros.materials/1", "properties").as_slice()),
        "the edit travelled"
    );
}

/// 01-project.lingua line 36: the chosen revision is unpacked into a working directory at the
/// same paths, opened and edited there, packed atomically as a new revision, and written back into
/// the same directory, which stays editable: it reopens at the new revision, and a file no
/// manifest names is untouched. A member changed outside Lince is refused by name, not overwritten.
#[test]
fn a_chosen_revision_unpacks_into_a_workspace_that_stays_editable() {
    use lince_ailuros_package::read::Directory;

    let scratch = tempdir().expect("a scratch directory");
    let workspace = scratch.path().join("study");
    let mut archive = Archive::open_path(std::path::Path::new(STUDY_ARCHIVE)).expect("the study");
    let (study, opened) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
    let chosen = opened.base.clone().expect("a saved revision");
    study
        .unpack_revision(&chosen, &workspace, Expectation::absent())
        .expect("the chosen revision unpacks");
    for (path, bytes) in members_of(std::path::Path::new(STUDY_ARCHIVE)) {
        assert_eq!(
            std::fs::read(workspace.join(&path)).expect("unpacked"),
            bytes,
            "{path} is at its logical path"
        );
    }
    // A file a tool keeps beside the project, which no manifest names.
    let local = workspace.join("electronics/divider.kicad_prl");
    std::fs::write(&local, b"{ \"board\": {} }\n").expect("a local file");

    // Opened and edited in the workspace, packed as a new revision.
    let mut directory = Directory::new(&workspace).expect("the working directory");
    let (mut session, reopened) = Session::open(&mut directory, Limits::DEFAULT).expect("opens");
    assert_eq!(reopened.base.as_ref(), Some(&chosen));
    let copper = json("ailuros.materials/1", "properties");
    session
        .stage_source("materials/copper.json", copper.clone(), Role::Source)
        .expect("an edit stages");
    let packed = scratch.path().join("Study.ailuros");
    let revision = match session
        .save_revision(&packed, Expectation::absent())
        .expect("the save runs")
    {
        SaveOutcome::Blocked { receipt: Some(receipt), blocked } => {
            assert!(!blocked.is_empty(), "this headless session lacks the study's providers");
            use lince_ailuros_project::session::{Published, SaveState};
            assert!(matches!(session.save_state(Published::default()),
                SaveState::Blocked { accepted_digest: None, .. }));
            let state = session.save_state(Published {
                accepted: Some(&receipt),
                ..Published::default()
            });
            assert!(matches!(&state, SaveState::Blocked {
                accepted_digest: Some(hash), changed, ..
            } if hash == &receipt.sha256 && changed.is_empty()));
            assert!(state.to_string().contains("written and flushed through its grant"));
            let mut other = receipt.clone();
            other.project.push_str("-other");
            assert!(matches!(session.save_state(Published {
                accepted: Some(&other), ..Published::default()
            }), SaveState::Blocked { accepted_digest: None, .. }));
            lince_ailuros_project::RevisionId(receipt.revision)
        }
        other => panic!("expected a saved revision with unavailable tools, got {other:?}"),
    };

    // Written back: the workspace names the new revision, holds the edit, keeps the local file.
    let project = session.project().0.clone();
    session
        .unpack_revision(&revision, &workspace, Expectation::at(&project, &chosen.0))
        .expect("the new revision is written into the workspace");
    assert_eq!(
        std::fs::read(workspace.join("materials/copper.json")).expect("written"),
        copper
    );
    assert_eq!(
        std::fs::read(&local).expect("kept"),
        b"{ \"board\": {} }\n".to_vec()
    );
    let mut directory = Directory::new(&workspace).expect("the working directory");
    let (mut again, reopened) = Session::open(&mut directory, Limits::DEFAULT).expect("reopens");
    assert_eq!(reopened.base.as_ref(), Some(&revision), "it stays editable at the new revision");

    // A member edited outside Lince is refused by name, and nothing is written.
    let sheet = workspace.join("electronics/divider.kicad_sch");
    let mut outside = std::fs::read(&sheet).expect("the sheet");
    outside.extend_from_slice(b"\n");
    std::fs::write(&sheet, &outside).expect("an external edit");
    again
        .stage_source(
            "materials/copper.json",
            json("ailuros.materials/1", "conductivity"),
            Role::Source,
        )
        .expect("another edit stages");
    let third = match again
        .save_revision(&scratch.path().join("Study-3.ailuros"), Expectation::absent())
        .expect("the save runs")
    {
        SaveOutcome::Blocked { receipt: Some(receipt), blocked } => {
            assert!(!blocked.is_empty());
            lince_ailuros_project::RevisionId(receipt.revision)
        }
        other => panic!("expected a saved revision with unavailable tools, got {other:?}"),
    };
    match again.unpack_revision(&third, &workspace, Expectation::at(&project, &revision.0)) {
        Err(Error::Package(why)) => {
            assert!(why.contains("electronics/divider.kicad_sch"), "{why}")
        }
        other => panic!("an external change is refused, got {other:?}"),
    }
    assert_eq!(std::fs::read(&sheet).expect("kept"), outside);
    assert_eq!(
        std::fs::read(workspace.join("materials/copper.json")).expect("unchanged"),
        copper
    );
}

/// Package.lingua: in separate copies of the study, a changed pad and a changed resistor value
/// each invalidate exactly the results that read what changed, and a copy still holding the old
/// revision cannot replace newer work.
#[test]
fn package_recovery_a_changed_pad_and_a_changed_resistor_invalidate_their_results() {
    use lince_ecad::kicad::board::BoardFile;
    use lince_ecad::kicad::edit::{Change, Edit as KicadEdit, Target};
    use lince_ecad::kicad::sheet::SheetFile;

    const BOARD_PATH: &str = "electronics/divider.kicad_pcb";
    const SHEET_PATH: &str = "electronics/divider.kicad_sch";
    let open = || {
        let mut archive =
            Archive::open_path(std::path::Path::new(STUDY_ARCHIVE)).expect("the study opens");
        let (mut session, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
        let copper = session
            .track_result("copper-check", read_of(&session, &[BOARD_PATH]))
            .expect("tracked");
        let ideal = session
            .track_result("ideal-sheet", read_of(&session, &[SHEET_PATH]))
            .expect("tracked");
        let deck = ObjectRef::new(
            session.project().clone(),
            Vec::new(),
            Discipline::Experiments,
            ObjectKey::Experiment {
                id: "evidence/divider-op.csv".to_owned(),
            },
        )
        .expect("complete");
        assert!(
            session.tracked_results().contains(&&deck),
            "the saved result's read set came back from its declared inputs"
        );
        (session, copper, ideal, deck)
    };

    // Copy one: a pad of J1 is assigned another net.
    let (mut pads, copper, ideal, deck) = open();
    let board = BoardFile::parse(
        "divider.kicad_pcb",
        pads.bytes_of(BOARD_PATH).expect("the board is staged"),
    )
    .expect("the board parses");
    let j1 = board
        .placements()
        .iter()
        .find(|placement| placement.reference() == Some("J1"))
        .expect("J1 is placed")
        .uuid
        .clone();
    let preview = pads
        .preview(&Edit::Sheet(KicadEdit {
            file: "divider.kicad_pcb".to_owned(),
            target: Target::Pad {
                footprint: j1,
                pad: "3".to_owned(),
            },
            change: Change::SetPadNet {
                net: "GND".to_owned(),
            },
        }))
        .expect("the pad edit previews");
    assert_eq!(preview.sources, vec![BOARD_PATH.to_owned()]);
    let applied = pads.apply(preview).expect("the pad edit applies");
    assert!(
        applied.stale.contains(&copper),
        "the board result goes stale"
    );
    assert!(
        !applied.stale.contains(&ideal),
        "the sheet result stays current"
    );
    assert!(
        !applied.stale.contains(&deck),
        "the reference-deck result stays current"
    );

    // Copy two: R2's value changes on the sheet.
    let (mut values, copper, ideal, deck) = open();
    let sheet = SheetFile::parse(
        "divider.kicad_sch",
        values.bytes_of(SHEET_PATH).expect("the sheet is staged"),
    )
    .expect("the sheet parses");
    let r2 = sheet.symbol_by_reference("R2").expect("R2").uuid.clone();
    let preview = values
        .preview(&Edit::Sheet(KicadEdit {
            file: "divider.kicad_sch".to_owned(),
            target: Target::SymbolProperty {
                uuid: r2,
                key: "Value".to_owned(),
            },
            change: Change::SetProperty {
                value: "2k2".to_owned(),
            },
        }))
        .expect("the value edit previews");
    assert_eq!(preview.sources, vec![SHEET_PATH.to_owned()]);
    let applied = values.apply(preview).expect("the value edit applies");
    assert!(
        applied.stale.contains(&ideal),
        "the sheet result goes stale"
    );
    assert!(
        !applied.stale.contains(&copper),
        "the board result stays current"
    );
    assert!(
        !applied.stale.contains(&deck),
        "the reference-deck result stays current"
    );

    // The pad copy is saved over study-3; the value copy, still holding study-3, cannot replace it.
    let scratch = tempdir().expect("a scratch directory");
    let destination = scratch.path().join("Divider.ailuros");
    std::fs::copy(STUDY_ARCHIVE, &destination).expect("the study is the destination");
    let newer = pads
        .save_revision(&destination, Expectation::at("ailuros-divider", "study-3"))
        .expect("the pad copy saves")
        .receipt()
        .expect("a receipt")
        .clone();
    let before = std::fs::read(&destination).expect("reads");
    match values
        .save_revision(&destination, Expectation::at("ailuros-divider", "study-3"))
        .expect("the stale save reports")
    {
        SaveOutcome::Conflicted(Conflict::Destination { digest, .. }) => {
            assert!(
                digest.contains(&newer.revision),
                "it names what it found: {digest}"
            );
        }
        other => panic!("a stale copy cannot replace newer work, got {other:?}"),
    }
    assert_eq!(std::fs::read(&destination).expect("reads"), before);
}

/// Workbench#11: two model links in one batch both survive, because the second builds on the
/// first instead of on the staged file, and one undo takes both back.
#[test]
fn two_model_links_in_one_batch_both_survive_and_one_undo_removes_both() {
    use lince_ailuros_project::sources::{ModelSelection, read_model_selections};

    const PATH: &str = "assembly/model-selections.json";
    let (mut session, _) = Session::new_project("Head", Seed::Assembly).expect("a blank project");
    let link = |occurrence: &str, model: &str| Edit::Model {
        occurrence: occurrence.to_owned(),
        selection: ModelSelection {
            occurrence: occurrence.to_owned(),
            variant: "3-pin".to_owned(),
            interface_revision: "1".to_owned(),
            model: model.to_owned(),
            model_revision: "1".to_owned(),
            file: format!("experiments/{model}.json"),
            digest: "5f0e0b3a9c4d2e1f00112233445566778899aabbccddeeff0011223344556677".to_owned(),
            ports: BTreeMap::new(),
            overrides: BTreeMap::new(),
        },
    };
    let before = session.bytes_of(PATH).map(<[u8]>::to_vec);

    let preview = session
        .preview(&Edit::Batch(vec![
            link("head-1", "divider-connector"),
            link("head-2", "sense-connector"),
        ]))
        .expect("the batch previews");
    session.apply(preview).expect("the batch applies");
    let selections =
        read_model_selections(session.bytes_of(PATH).expect("the selections are written"))
            .expect("they read back");
    let linked: std::collections::BTreeSet<(&str, &str)> = selections
        .iter()
        .map(|one| (one.occurrence.as_str(), one.model.as_str()))
        .collect();
    assert_eq!(
        linked,
        std::collections::BTreeSet::from([
            ("head-1", "divider-connector"),
            ("head-2", "sense-connector"),
        ]),
        "neither link of the batch is lost"
    );

    session.undo().expect("one undo");
    assert_eq!(
        session.bytes_of(PATH).map(<[u8]>::to_vec),
        before,
        "one undo takes both links back"
    );
}

/// Behavior, "Use the manifest digest to pin the file": a model selection pins its file by the
/// SHA-256 of the bytes, and after a save and a reopen from the archive alone the selection keeps
/// that digest, which equals the digest the package manifest records for the member. A selection
/// that pins nothing is refused before anything is written.
#[test]
fn a_reopened_model_selection_keeps_the_digest_the_manifest_records() {
    use lince_ailuros_project::session::sha256_hex;
    use lince_ailuros_project::sources::{ModelSelection, read_model_selections};

    const MODEL: &str = "experiments/resistor-1000-ohm.json";
    const PATH: &str = "assembly/model-selections.json";
    let destinations = tempdir().expect("a scratch directory");
    let path = destinations.path().join("Head.ailuros");
    let (mut session, _) = Session::new_project("Head", Seed::Assembly).expect("a blank project");
    let bytes = json("ailuros.behavior/1", "resistor");
    session
        .stage_source(MODEL, bytes.clone(), Role::Source)
        .expect("the model stages");
    let selection = |digest: String| ModelSelection {
        occurrence: "r1-place".to_owned(),
        variant: "R_TH".to_owned(),
        interface_revision: "1".to_owned(),
        model: "resistor-1000-ohm".to_owned(),
        model_revision: "1".to_owned(),
        file: MODEL.to_owned(),
        digest,
        ports: BTreeMap::new(),
        overrides: BTreeMap::new(),
    };
    let unpinned = session.preview(&Edit::Model {
        occurrence: "r1-place".to_owned(),
        selection: selection(String::new()),
    });
    assert!(unpinned.is_err(), "a selection with no digest is refused");
    assert_eq!(session.bytes_of(PATH).and_then(|b| read_model_selections(b).ok()).map(|s| s.len()).unwrap_or(0), 0);

    let pinned = sha256_hex(&bytes);
    let preview = session
        .preview(&Edit::Model {
            occurrence: "r1-place".to_owned(),
            selection: selection(pinned.clone()),
        })
        .expect("the pinned selection previews");
    session.apply(preview).expect("it applies");
    session
        .save_revision(&path, Expectation::absent())
        .expect("the revision saves");
    drop(session);

    let mut archive = Archive::open_path(&path).expect("the archive opens");
    let listed = Session::inspect(&mut archive, Limits::DEFAULT).expect("it inspects");
    let recorded = listed
        .files
        .iter()
        .find(|file| file.path == MODEL)
        .map(|file| file.digest.clone())
        .expect("the manifest lists the model");
    let mut archive = Archive::open_path(&path).expect("the archive opens again");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    let read = read_model_selections(reopened.bytes_of(PATH).expect("the selections"))
        .expect("they read");
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].digest, pinned, "the reopened selection keeps its digest");
    assert_eq!(read[0].digest, recorded, "the same digest the manifest records");
}

/// 01-project: changes on disk are detected against the opened base before export, and an
/// external edit that conflicts shows both alternatives. Nothing is written until each conflict
/// is chosen: Lince's version is kept only while the disk still holds what was shown, and the
/// outside version is taken into the draft as one undoable edit.
#[test]
fn an_external_edit_in_the_workspace_shows_both_alternatives_until_one_is_chosen() {
    use lince_ailuros_package::read::Directory;
    use lince_ailuros_project::session::sha256_hex;

    let scratch = tempdir().expect("a scratch directory");
    let workspace = scratch.path().join("study");
    let mut archive = Archive::open_path(std::path::Path::new(STUDY_ARCHIVE)).expect("the study");
    let (study, opened) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
    let chosen = opened.base.clone().expect("a saved revision");
    study
        .unpack_revision(&chosen, &workspace, Expectation::absent())
        .expect("the chosen revision unpacks");

    // Edited in Lince and saved as a new revision.
    let mut directory = Directory::new(&workspace).expect("the working directory");
    let (mut session, _) = Session::open(&mut directory, Limits::DEFAULT).expect("opens");
    let project = session.project().0.clone();
    let ours_copper = json("ailuros.materials/1", "conductivity");
    session
        .stage_source("materials/copper.json", ours_copper.clone(), Role::Source)
        .expect("an edit stages");
    let second = session
        .save_revision(&scratch.path().join("Study-2.ailuros"), Expectation::absent())
        .expect("the save runs")
        .receipt()
        .expect("a receipt")
        .revision
        .clone();
    let second = lince_ailuros_project::RevisionId(second);

    // Meanwhile another program edits the sheet and writes its own copper file.
    let sheet = workspace.join("electronics/divider.kicad_sch");
    let ours_sheet = std::fs::read(&sheet).expect("the sheet");
    let mut theirs_sheet = ours_sheet.clone();
    theirs_sheet.extend_from_slice(b"\n");
    std::fs::write(&sheet, &theirs_sheet).expect("an external edit");
    let theirs_copper = json("ailuros.materials/1", "density");
    std::fs::create_dir_all(workspace.join("materials")).expect("external directory");
    std::fs::write(workspace.join("materials/copper.json"), &theirs_copper)
        .expect("an external file");

    // Both conflicts, each with both alternatives and the digests they were judged by.
    let expect = || Expectation::at(&project, &chosen.0);
    let conflicts = session
        .unpack_conflicts(&second, &workspace, expect())
        .expect("the workspace is read");
    let by_path: BTreeMap<&str, &lince_ailuros_project::session::Alternatives> =
        conflicts.iter().map(|one| (one.path.as_str(), one)).collect();
    assert_eq!(
        by_path.keys().copied().collect::<Vec<_>>(),
        vec!["electronics/divider.kicad_sch", "materials/copper.json"],
        "every external change, and nothing else"
    );
    let sheet_choice = by_path["electronics/divider.kicad_sch"];
    assert_eq!(sheet_choice.ours.as_deref(), Some(ours_sheet.as_slice()));
    assert_eq!(sheet_choice.theirs.as_deref(), Some(theirs_sheet.as_slice()));
    assert_eq!(sheet_choice.diverged.opened, Some(sha256_hex(&ours_sheet)));
    assert_eq!(sheet_choice.diverged.theirs, Some(sha256_hex(&theirs_sheet)));
    let copper_choice = by_path["materials/copper.json"];
    assert_eq!(copper_choice.diverged.opened, None, "the opened revision had no copper file");
    assert_eq!(copper_choice.ours.as_deref(), Some(ours_copper.as_slice()));
    assert_eq!(copper_choice.theirs.as_deref(), Some(theirs_copper.as_slice()));

    // Unchosen, nothing is written; keeping only one still writes nothing.
    assert!(matches!(
        session.unpack_revision(&second, &workspace, expect()),
        Err(Error::Package(_))
    ));
    assert!(matches!(
        session.unpack_revision_keeping(&second, &workspace, expect(), &[sheet_choice.clone()]),
        Err(Error::Package(_))
    ));
    assert_eq!(std::fs::read(&sheet).expect("kept"), theirs_sheet);

    // The outside copper is taken into the draft as one undoable edit and saved.
    let copper_choice = copper_choice.clone();
    let sheet_choice = sheet_choice.clone();
    session
        .take_theirs(&[copper_choice])
        .expect("the outside version is taken");
    assert_eq!(
        session.bytes_of("materials/copper.json"),
        Some(theirs_copper.as_slice())
    );
    let third = session
        .save_revision(&scratch.path().join("Study-3.ailuros"), Expectation::absent())
        .expect("the save runs")
        .receipt()
        .expect("a receipt")
        .revision
        .clone();
    let third = lince_ailuros_project::RevisionId(third);

    // The sheet moves again after it was shown: keeping Lince's version over it is refused.
    let mut again = theirs_sheet.clone();
    again.extend_from_slice(b"\n");
    std::fs::write(&sheet, &again).expect("another external edit");
    assert!(matches!(
        session.unpack_revision_keeping(&third, &workspace, expect(), &[sheet_choice]),
        Err(Error::Package(_))
    ));
    assert_eq!(std::fs::read(&sheet).expect("kept"), again);

    // Shown again and kept: Lince's sheet is written, the taken copper stays, and the workspace
    // names the new revision.
    let conflicts = session
        .unpack_conflicts(&third, &workspace, expect())
        .expect("the workspace is read");
    assert_eq!(conflicts.len(), 1, "only the sheet still differs: {conflicts:?}");
    assert_eq!(conflicts[0].theirs.as_deref(), Some(again.as_slice()));
    session
        .unpack_revision_keeping(&third, &workspace, expect(), &conflicts)
        .expect("the chosen version is written");
    assert_eq!(std::fs::read(&sheet).expect("written"), ours_sheet);
    assert_eq!(
        std::fs::read(workspace.join("materials/copper.json")).expect("kept"),
        theirs_copper
    );
    let mut directory = Directory::new(&workspace).expect("the working directory");
    let (_, reopened) = Session::open(&mut directory, Limits::DEFAULT).expect("reopens");
    assert_eq!(reopened.base.as_ref(), Some(&third));
}

#[test]
fn a_snapshot_uses_each_bounded_verified_stream_exactly_once() {
    use lince_ailuros_package::{self as package, read::Source};
    use std::{collections::BTreeSet, io::{Cursor, Read}, path::Path};

    const STUDY: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/trails/final/ailuros/examples/Divider-study.ailuros"
    );
    const DECK: &str = "experiments/divider.cir";
    struct Once {
        archive: Archive<std::fs::File>,
        opened: BTreeSet<String>,
        replace: Option<Vec<u8>>,
    }
    impl Source for Once {
        fn members(&self) -> package::Result<Vec<String>> {
            self.archive.members()
        }
        fn declared_size(&self, _: &str) -> package::Result<Option<u64>> {
            Ok(Some(1)) // Deliberately unrelated to the number of bytes actually read.
        }
        fn open(&mut self, path: &str) -> package::Result<Box<dyn Read + '_>> {
            assert!(self.opened.insert(path.to_owned()), "reopened {path} after checking it");
            if path == DECK && let Some(bytes) = self.replace.take() {
                return Ok(Box::new(Cursor::new(bytes)));
            }
            self.archive.open(path)
        }
    }
    let fresh = |replace| Once {
        archive: Archive::open_path(Path::new(STUDY)).unwrap(),
        opened: BTreeSet::new(),
        replace,
    };
    let mut preview = fresh(None);
    let listed = Session::inspect(&mut preview, Limits::DEFAULT).unwrap();
    assert!(listed.verified);
    assert_eq!(listed.files.len(), 17);
    assert_eq!(listed.dependencies.len(), 2);
    let names = preview.members().unwrap().into_iter().collect::<BTreeSet<_>>();
    assert_eq!(names.len(), 18);
    assert_eq!(preview.opened, names);
    let mut snapshot = fresh(None);
    let (s, _) = Session::open(&mut snapshot, Limits::DEFAULT).unwrap();
    assert_eq!(snapshot.opened, names);
    let mut bytes = Vec::new();
    fresh(None).open(DECK).unwrap().read_to_end(&mut bytes).unwrap();
    assert_eq!(s.bytes_of(DECK).unwrap(), bytes);
    bytes[0] ^= 1;
    let damaged = Session::inspect(&mut fresh(Some(bytes.clone())), Limits::DEFAULT).unwrap();
    assert!(!damaged.verified);
    assert!(damaged.unavailable.iter().any(|why| why.contains(DECK) && why.contains("digest")));
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("refused");
    assert!(Session::open_in(&home, &mut fresh(Some(bytes)), Limits::DEFAULT).is_err());
    assert!(!home.exists(), "an invalid snapshot must never create a journal");

    let mut total = 0;
    let mut largest = 0;
    for file in &listed.files {
        let mut member = Vec::new();
        fresh(None).open(&file.path).unwrap().read_to_end(&mut member).unwrap();
        total += member.len() as u64;
        largest = largest.max(member.len() as u64);
    }
    let exact = Limits {
        max_member_bytes: largest, max_total_expanded_bytes: total, ..Limits::DEFAULT
    };
    assert!(Session::inspect(&mut fresh(None), exact).unwrap().verified);
    assert!(Session::open(&mut fresh(None), exact).is_ok());
    for bounds in [
        Limits { max_member_bytes: largest - 1, ..exact },
        Limits { max_total_expanded_bytes: total - 1, ..exact },
    ] {
        assert!(Session::inspect(&mut fresh(None), bounds).is_err());
        assert!(Session::open_in(&home, &mut fresh(None), bounds).is_err());
        assert!(!home.exists());
    }
}
