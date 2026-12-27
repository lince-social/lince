#![cfg(test)]

use engine::{
    Engine,
    actions::Action,
    file_sync::{FileFormat, FileSyncState},
};
use std::path::{Path, PathBuf};

fn user_file() -> PathBuf {
    let directory = std::env::temp_dir().join(nucleus::new_uid("lingua-sync-test"));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("test.lingua");
    std::fs::write(
        &path,
        "Hello (@hello-my-world: 0, #backlog, #task) {\nOieeee\n}\n",
    )
    .unwrap();
    path
}

async fn configured(directory: &Path) -> (Engine, String) {
    let engine = Engine::open_memory().await.unwrap();
    let organ = configure(&engine, directory).await;
    (engine, organ)
}

async fn configure(engine: &Engine, directory: &Path) -> String {
    let organ = store::organs::local(&engine.store.pool)
        .await
        .unwrap()
        .unwrap()
        .uid;
    engine
        .act(
            Action::ConfigureFileSync {
                interval_secs: None,
                protein: String::new(),
                path: directory.to_string_lossy().into(),
                format: FileFormat::Lingua,
                enabled: true,
            },
            None,
        )
        .await
        .unwrap();
    organ
}

fn copy_user_file() -> PathBuf {
    user_file().parent().unwrap().to_path_buf()
}

#[tokio::test]
async fn lingua_examples_sync_as_commands_without_importing_their_contents() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../institute/trails/techne/hephaestus/computer-science/programming-languages-and-implementation/lingua");
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut expected = Vec::new();
    for file in lingua::lingua_paths(&examples).unwrap() {
        let text = std::fs::read_to_string(&file).unwrap();
        let path = dir.join(file.file_name().unwrap());
        std::fs::write(&path, &text).unwrap();
        let document = lingua::parse(&text).unwrap();
        let command = lingua::command_in_file(&document).unwrap().unwrap();
        let projected = lingua::project(&document).unwrap();
        assert_eq!(projected.records.len(), 1);
        assert!(projected.frequencies.is_empty() && projected.rules.is_empty());
        assert!(projected.extensions.is_empty());
        expected.push((
            path,
            projected.records[0].uid.clone(),
            command.to_owned(),
            text,
        ));
    }
    assert_eq!(expected.len(), 6);
    let (engine, organ) = configured(dir).await;
    let mut state = FileSyncState::new();
    let report = tick(&engine, dir, &organ, &mut state).await;
    assert_eq!(report.created.len(), expected.len());
    for (path, uid, source, original) in &expected {
        let row = store::records::get(&engine.store.pool, uid)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.kind, "command");
        assert_eq!(row.body, *source);
        assert_eq!(
            engine::commands::Language::for_record(&engine.store, uid)
                .await
                .unwrap(),
            engine::commands::Language::Lingua
        );
        assert_eq!(std::fs::read_to_string(path).unwrap(), *original);
    }
    for slug in ["syntax-apples", "syntax-counter", "syntax-daily"] {
        assert!(
            store::records::resolve(&engine.store.pool, slug)
                .await
                .unwrap()
                .is_none()
        );
    }

    for (path, _, source, original) in &expected {
        let edited = original.replacen(source, &format!("print(1 / 0);\n{source}"), 1);
        assert_ne!(&edited, original);
        std::fs::write(path, edited).unwrap();
    }
    let report = tick(&engine, dir, &organ, &mut state).await;
    assert_eq!(report.updated_from_disk.len(), expected.len());
    assert!(report.created.is_empty() && report.written_to_disk.is_empty());
    for (_, uid, source, _) in &expected {
        let row = store::records::get(&engine.store.pool, uid)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.body, format!("print(1 / 0);\n{source}"));
        engine
            .act(
                Action::EditRecordText {
                    target: uid.clone(),
                    head: None,
                    body: Some(source.clone()),
                },
                None,
            )
            .await
            .unwrap();
    }
    let report = tick(&engine, dir, &organ, &mut state).await;
    assert_eq!(report.written_to_disk.len(), expected.len());
    assert!(report.created.is_empty() && report.updated_from_disk.is_empty());
    for (path, uid, _, original) in &expected {
        assert!(report.written_to_disk.contains(uid));
        assert_eq!(std::fs::read_to_string(path).unwrap(), *original);
    }
    let report = tick(&engine, dir, &organ, &mut FileSyncState::new()).await;
    assert_idle(&report);
}

fn assert_idle(report: &engine::file_sync::FileSyncReport) {
    assert!(
        report.created.is_empty()
            && report.updated_from_disk.is_empty()
            && report.written_to_disk.is_empty()
            && report.deleted.is_empty()
            && report.conflicts.is_empty(),
        "{report:?}"
    );
}

#[tokio::test]
async fn manual_lingua_commands_keep_their_type_and_identity_through_file_sync() {
    use engine::commands::Language;
    let tmp = tempfile::tempdir().unwrap();
    let (engine, organ) = configured(tmp.path()).await;
    let mut state = FileSyncState::new();
    tick(&engine, tmp.path(), &organ, &mut state).await;
    let mut ids = Vec::new();
    for (slug, identity, source) in [
        ("simple-script", None, "print(42);"),
        ("report-script", Some("report"), "print(42);\n"),
        ("named-script", Some("command"), "print(42);\n\n"),
    ] {
        let uid = engine
            .act(
                Action::CreateRecord {
                    slug: Some(slug.to_owned()),
                    kind: nucleus::RecordKind::Command,
                    head: slug.into(),
                    body: source.into(),
                    quantity: 0.0,
                },
                None,
            )
            .await
            .unwrap()
            .created
            .unwrap();
        if let Some(name) = identity {
            store::concepts::create(&engine.store.pool, name, &[])
                .await
                .unwrap();
            engine
                .act(
                    Action::SetIdentity {
                        subject: uid.clone(),
                        predicate: Some(name.into()),
                    },
                    None,
                )
                .await
                .unwrap();
        }
        engine
            .command_settings(&uid, Some(Language::Lingua))
            .await
            .unwrap();
        ids.push((uid, identity, source));
    }
    let report = tick(&engine, tmp.path(), &organ, &mut state).await;
    assert!(
        ids.iter()
            .all(|(uid, _, _)| report.written_to_disk.contains(uid)),
        "{report:?}"
    );
    let files = lingua::lingua_paths(tmp.path()).unwrap();
    assert_eq!(files.len(), ids.len());
    let originals: Vec<_> = files
        .iter()
        .map(|p| std::fs::read_to_string(p).unwrap())
        .collect();
    for (uid, identity, source) in &ids {
        let file = originals.iter().find(|s| s.contains(uid)).unwrap();
        let doc = lingua::parse(file).unwrap();
        assert_eq!(lingua::command_in_file(&doc).unwrap(), Some(*source));
        assert_eq!(
            file.contains("lingua-command"),
            *identity != Some("command")
        );
        let projected = lingua::project(&doc).unwrap();
        assert_eq!(
            projected.records[0]
                .assertions
                .iter()
                .find(|a| a.identity)
                .map(|a| a.predicate.as_str()),
            *identity
        );
        assert_eq!(
            engine.command_settings(uid, None).await.unwrap(),
            (Language::Lingua, false)
        );
    }
    let report = tick(&engine, tmp.path(), &organ, &mut FileSyncState::new()).await;
    assert_idle(&report);
    let storage = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}", storage.path().join("lince.db").display());
    let other = Engine::open(&url).await.unwrap();
    let report = other.import_lingua_directory(tmp.path()).await.unwrap();
    assert!(report.conflicts.is_empty(), "{report:?}");
    assert_eq!(report.created.len(), ids.len());
    let organ = configure(&other, tmp.path()).await;
    let report = tick(&other, tmp.path(), &organ, &mut FileSyncState::new()).await;
    assert_idle(&report);
    other.store.pool.close().await;
    drop(other);
    let other = Engine::open(&url).await.unwrap();
    let report = tick(&other, tmp.path(), &organ, &mut FileSyncState::new()).await;
    assert_idle(&report);
    assert_eq!(lingua::lingua_paths(tmp.path()).unwrap(), files);
    for (file, original) in files.iter().zip(originals) {
        assert_eq!(std::fs::read_to_string(file).unwrap(), original);
    }
    for (uid, identity, source) in ids {
        assert_eq!(
            other.command_settings(&uid, None).await.unwrap(),
            (Language::Lingua, true)
        );
        let row = store::records::get(&other.store.pool, &uid)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.kind, "command");
        assert_eq!(row.body, source);
        let assertions = store::assertions::for_subjects(&other.store.pool, &[uid])
            .await
            .unwrap();
        let actual = assertions
            .iter()
            .find(|a| Some(&a.predicate_uid) == row.identity_predicate_uid.as_ref());
        assert_eq!(actual.map(|a| a.predicate.as_str()), identity);
    }
    other.store.pool.close().await;
}

async fn hello(engine: &Engine) -> store::records::RecordRow {
    store::records::resolve(&engine.store.pool, "hello-my-world")
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn large_trail_record_syncs_every_assertion_and_reopens_cleanly() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let tags = (0..130)
        .map(|i| format!("#reference-{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let path = dir.join("Sources.lingua");
    std::fs::write(
        &path,
        format!("References (@references: 0, {tags}) {{\nSources\n}}\n"),
    )
    .unwrap();
    let (engine, organ) = configured(dir).await;
    tick(&engine, dir, &organ, &mut FileSyncState::new()).await;
    let uid = store::records::resolve(&engine.store.pool, "references")
        .await
        .unwrap()
        .unwrap()
        .uid;
    let report = tick(&engine, dir, &organ, &mut FileSyncState::new()).await;
    assert!(report.created.is_empty());
    let assertions = store::assertions::for_subjects(&engine.store.pool, &[uid])
        .await
        .unwrap();
    assert_eq!(assertions.len(), 130);
}

#[tokio::test]
async fn institute_farming_references_import_in_a_disposable_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let source = include_str!("../../../institute/trails/techne/gaia/farming/Sources.lingua");
    std::fs::write(dir.join("Sources.lingua"), source).unwrap();
    std::fs::write(
        dir.join("Farming.lingua"),
        "Farming (@farming: 0) {\nTrail\n}\n",
    )
    .unwrap();
    let (engine, organ) = configured(dir).await;
    tick(&engine, dir, &organ, &mut FileSyncState::new()).await;
    let row = store::records::resolve(&engine.store.pool, "farming-sources")
        .await
        .unwrap()
        .unwrap();
    let links = store::assertions::for_subjects(&engine.store.pool, &[row.uid])
        .await
        .unwrap();
    let expected = lingua::project(&lingua::parse(source).unwrap()).unwrap();
    let references = expected
        .records
        .iter()
        .find(|r| r.slug.as_deref() == Some("farming-sources"))
        .unwrap();
    assert_eq!(links.len(), references.assertions.len());
    assert!(links.len() > 40);
}

#[tokio::test]
async fn restarting_sync_preserves_a_newer_database_quantity() {
    let directory = copy_user_file();
    let (engine, organ) = configured(&directory).await;
    tick(&engine, &directory, &organ, &mut FileSyncState::new()).await;
    let uid = hello(&engine).await.uid;
    engine
        .act(
            Action::SetQuantityExact {
                target: uid.clone(),
                amount: "-1".into(),
            },
            None,
        )
        .await
        .unwrap();
    let report = tick(&engine, &directory, &organ, &mut FileSyncState::new()).await;
    assert_eq!(hello(&engine).await.quantity.to_string(), "-1");
    assert!(report.updated_from_disk.is_empty());
    assert!(report.written_to_disk.contains(&uid));
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn an_accepted_source_hash_preserves_changes_before_the_first_saved_baseline() {
    let directory = copy_user_file();
    let (engine, organ) = configured(&directory).await;
    tick(&engine, &directory, &organ, &mut FileSyncState::new()).await;
    store::sqlx::query("DELETE FROM file_sync_baseline")
        .execute(&engine.store.pool)
        .await
        .unwrap();
    engine
        .act(
            Action::SetQuantityExact {
                target: hello(&engine).await.uid,
                amount: "-1".into(),
            },
            None,
        )
        .await
        .unwrap();
    let report = tick(&engine, &directory, &organ, &mut FileSyncState::new()).await;
    assert_eq!(hello(&engine).await.quantity.to_string(), "-1");
    assert!(report.updated_from_disk.is_empty());
    assert!(!report.written_to_disk.is_empty());
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn adopting_an_accepted_unchanged_source_saves_its_baseline_for_later_file_edits() {
    let directory = copy_user_file();
    let (engine, organ) = configured(&directory).await;
    tick(&engine, &directory, &organ, &mut FileSyncState::new()).await;
    store::sqlx::query("DELETE FROM file_sync_baseline")
        .execute(&engine.store.pool)
        .await
        .unwrap();
    tick(&engine, &directory, &organ, &mut FileSyncState::new()).await;
    let count: i64 = store::sqlx::query_scalar("SELECT count(*) FROM file_sync_baseline")
        .fetch_one(&engine.store.pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
    let path = directory.join("test.lingua");
    let source = std::fs::read_to_string(&path)
        .unwrap()
        .replace(": 0,", ": 2,");
    std::fs::write(&path, source).unwrap();
    tick(&engine, &directory, &organ, &mut FileSyncState::new()).await;
    assert_eq!(hello(&engine).await.quantity.to_string(), "2");
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn file_input_is_rechecked_after_waiting_for_karma() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    static WAITING: AtomicBool = AtomicBool::new(false);
    fn observe(reading: nucleus::performance::Reading) {
        if matches!(
            reading,
            nucleus::performance::Reading::Count("file-sync-input-accept-attempts", _)
        ) && std::thread::current().name()
            == Some("file_input_is_rechecked_after_waiting_for_karma")
        {
            WAITING.store(true, Ordering::Release);
        }
    }
    let directory = copy_user_file();
    let (engine, organ) = configured(&directory).await;
    tick(&engine, &directory, &organ, &mut FileSyncState::new()).await;
    let uid = hello(&engine).await.uid;
    let path = directory.join("test.lingua");
    let source = std::fs::read_to_string(&path)
        .unwrap()
        .replace(": 0,", ": 2,");
    std::fs::write(&path, &source).unwrap();
    assert!(nucleus::performance::install(observe));
    let engine = Arc::new(engine);
    let work = engine
        .access_scope(true, async {
            let work = tokio::spawn({
                let engine = engine.clone();
                let directory = directory.clone();
                let organ = organ.clone();
                async move {
                    engine
                        .file_sync_tick(&directory, &organ, &mut FileSyncState::new())
                        .await
                }
            });
            tokio::time::timeout(std::time::Duration::from_secs(3), async {
                while !WAITING.load(Ordering::Acquire) {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("sync must reach acceptance while Karma owns the mutation lock");
            engine
                .act(
                    Action::SetQuantityExact {
                        target: uid.clone(),
                        amount: "-1".into(),
                    },
                    None,
                )
                .await?;
            Ok(work)
        })
        .await
        .unwrap();
    let report = work.await.unwrap().unwrap();
    assert!(!report.conflicts.is_empty(), "{report:?}");
    assert_eq!(hello(&engine).await.quantity.to_string(), "-1");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn unchanged_lingua_pass_does_not_commit_or_invalidate_data() {
    use store::sqlx::Connection;
    let storage = tempfile::tempdir().unwrap();
    let directory = copy_user_file();
    let url = format!("sqlite://{}", storage.path().join("idle.sqlite").display());
    let engine = Engine::open(&url).await.unwrap();
    let organ = store::organs::local(&engine.store.pool)
        .await
        .unwrap()
        .unwrap()
        .uid;
    engine
        .act(
            Action::ConfigureFileSync {
                interval_secs: None,
                protein: String::new(),
                path: directory.to_string_lossy().into(),
                format: FileFormat::Lingua,
                enabled: true,
            },
            None,
        )
        .await
        .unwrap();
    let mut state = FileSyncState::new();
    tick(&engine, &directory, &organ, &mut state).await;
    let mut observer = store::sqlx::SqliteConnection::connect(&url).await.unwrap();
    let version: i64 = store::sqlx::query_scalar("PRAGMA data_version")
        .fetch_one(&mut observer)
        .await
        .unwrap();
    let before: i64 = store::sqlx::query_scalar("SELECT value FROM commit_sequence WHERE id = 1")
        .fetch_one(&engine.store.pool)
        .await
        .unwrap();
    tick(&engine, &directory, &organ, &mut state).await;
    let after: i64 = store::sqlx::query_scalar("SELECT value FROM commit_sequence WHERE id = 1")
        .fetch_one(&engine.store.pool)
        .await
        .unwrap();
    assert_eq!(after, before);
    tick(&engine, &directory, &organ, &mut FileSyncState::new()).await;
    let next_version: i64 = store::sqlx::query_scalar("PRAGMA data_version")
        .fetch_one(&mut observer)
        .await
        .unwrap();
    assert_eq!(
        version, next_version,
        "idle and restored passes must not commit even direct SQL writes"
    );
    engine.store.pool.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn file_backed_restart_preserves_karma_changes_and_activation() {
    let storage = tempfile::tempdir().unwrap();
    let directory = copy_user_file();
    let url = format!("sqlite://{}", storage.path().join("karma.sqlite").display());
    let engine = Engine::open(&url).await.unwrap();
    let organ = store::organs::local(&engine.store.pool)
        .await
        .unwrap()
        .unwrap()
        .uid;
    engine
        .act(
            Action::ConfigureFileSync {
                interval_secs: None,
                protein: String::new(),
                path: directory.to_string_lossy().into(),
                format: FileFormat::Lingua,
                enabled: true,
            },
            None,
        )
        .await
        .unwrap();
    tick(&engine, &directory, &organ, &mut FileSyncState::new()).await;
    let (frequency, rule) = add_automation(&engine).await;
    engine
        .install_karma_runtime_config(
            engine::karma_runtime::KarmaDeadlineDirectorConfig::for_host("restart-test".into())
                .unwrap(),
        )
        .unwrap();
    let handle = store::karma::frequencies::get_handle(&engine.store.pool, &frequency)
        .await
        .unwrap()
        .unwrap();
    engine
        .act(
            Action::ActivateKarmaFrequency {
                request_id: "activate-before-restart".into(),
                frequency_uid: frequency.clone(),
                expected_handle_revision: handle.handle_revision,
                revision_hash: handle.head_revision_hash,
                parameter_overrides: Default::default(),
            },
            None,
        )
        .await
        .unwrap();
    let mut state = FileSyncState::new();
    tick(&engine, &directory, &organ, &mut state).await;
    let at: chrono::DateTime<chrono::Utc> = "2030-01-01T09:00:00Z".parse().unwrap();
    engine.advance_karma_time(at).await.unwrap();
    assert_eq!(hello(&engine).await.quantity.to_string(), "-1");
    engine
        .act(
            Action::SetRecurrencePaused {
                recurrence: rule.clone(),
                expected_revision: 1,
                request_id: "pause-before-restart".into(),
                paused: true,
            },
            None,
        )
        .await
        .unwrap();
    engine.store.pool.close().await;
    drop(engine);
    let engine = Engine::open(&url).await.unwrap();
    let before = store::karma::frequencies::get_handle(&engine.store.pool, &frequency)
        .await
        .unwrap()
        .unwrap();
    let report = tick(&engine, &directory, &organ, &mut FileSyncState::new()).await;
    assert!(report.updated_from_disk.is_empty());
    assert_eq!(hello(&engine).await.quantity.to_string(), "-1");
    assert!(
        store::recurrence::get(&engine.store.pool, &rule)
            .await
            .unwrap()
            .unwrap()
            .is_paused()
    );
    assert_eq!(
        store::karma::frequencies::get_handle(&engine.store.pool, &frequency)
            .await
            .unwrap()
            .unwrap(),
        before
    );
    engine.store.pool.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn restart_detects_conflicting_edits_instead_of_overwriting_either_side() {
    let directory = copy_user_file();
    let (engine, organ) = configured(&directory).await;
    tick(&engine, &directory, &organ, &mut FileSyncState::new()).await;
    engine
        .act(
            Action::SetQuantityExact {
                target: hello(&engine).await.uid,
                amount: "-1".into(),
            },
            None,
        )
        .await
        .unwrap();
    let path = directory.join("test.lingua");
    let source = std::fs::read_to_string(&path)
        .unwrap()
        .replace(": 0,", ": 2,");
    std::fs::write(&path, &source).unwrap();
    let report = engine
        .file_sync_tick(&directory, &organ, &mut FileSyncState::new())
        .await
        .unwrap();
    assert!(!report.conflicts.is_empty());
    assert_eq!(hello(&engine).await.quantity.to_string(), "-1");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn an_existing_record_without_a_baseline_requires_explicit_import() {
    let directory = copy_user_file();
    let (engine, organ) = configured(&directory).await;
    engine
        .act(
            Action::CreateRecord {
                slug: Some("hello-my-world".into()),
                kind: nucleus::RecordKind::Plain,
                head: "Newer database record".into(),
                body: String::new(),
                quantity: -1.0,
            },
            None,
        )
        .await
        .unwrap();
    let report = engine
        .file_sync_tick(&directory, &organ, &mut FileSyncState::new())
        .await
        .unwrap();
    assert!(!report.conflicts.is_empty());
    assert_eq!(hello(&engine).await.quantity.to_string(), "-1");
    let blocked = hello(&engine).await;
    let retry = engine
        .file_sync_tick(&directory, &organ, &mut FileSyncState::new())
        .await
        .unwrap();
    assert!(!retry.conflicts.is_empty());
    let unchanged = hello(&engine).await;
    assert_eq!(unchanged.uid, blocked.uid);
    assert_eq!(unchanged.quantity, blocked.quantity);
    let imported = engine.import_lingua_directory(&directory).await.unwrap();
    assert!(imported.conflicts.is_empty(), "{imported:?}");
    assert_eq!(hello(&engine).await.quantity.to_string(), "0");
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn file_meanings_survive_retired_terms_and_new_homonyms() {
    let path = user_file();
    let directory = path.parent().unwrap();
    let (engine, organ) = configured(directory).await;
    let mut state = FileSyncState::new();
    engine
        .file_sync_tick(directory, &organ, &mut state)
        .await
        .unwrap();
    let uid = hello(&engine).await.uid;
    let original = store::vocabulary::resolve(&engine.store.pool, "task", None)
        .await
        .unwrap()
        .unwrap();
    let term = store::vocabulary::terms(&engine.store.pool, None)
        .await
        .unwrap()
        .into_iter()
        .find(|term| term.concept_uid == original)
        .unwrap();
    engine
        .act(
            Action::Vocabulary {
                request: nucleus::vocabulary::Command::EditTerm {
                    term: term.uid,
                    expected_revision: term.revision,
                    name: "chore".into(),
                    language: "en".into(),
                    preferred: true,
                },
            },
            None,
        )
        .await
        .unwrap();
    let different = engine
        .act(
            Action::CreateConcept {
                lingua: "g_local".into(),
                name: "task".into(),
                parents: vec![],
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let source = std::fs::read_to_string(&path)
        .unwrap()
        .replace("Oieeee", "Changed");
    std::fs::write(&path, source).unwrap();
    let report = engine
        .file_sync_tick(directory, &organ, &mut state)
        .await
        .unwrap();
    assert!(report.conflicts.is_empty(), "{:?}", report.conflicts);
    let assertions = store::assertions::for_subjects(&engine.store.pool, &[uid])
        .await
        .unwrap();
    assert!(
        assertions
            .iter()
            .any(|assertion| assertion.predicate_uid == original)
    );
    assert!(
        !assertions
            .iter()
            .any(|assertion| assertion.predicate_uid == different)
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn existing_user_file_imports_into_two_independent_instances_without_rewriting() {
    let path = user_file();
    let source = std::fs::read(&path).unwrap();
    let directory = path.parent().unwrap();
    let before: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    let mut uids = Vec::new();
    for _ in 0..2 {
        let (engine, organ) = configured(directory).await;
        let mut state = FileSyncState::new();
        let report = engine
            .file_sync_tick(directory, &organ, &mut state)
            .await
            .unwrap();
        assert!(report.conflicts.is_empty(), "{:?}", report.conflicts);
        assert_eq!(report.created.len(), 1);
        assert!(report.written_to_disk.is_empty());
        let record = hello(&engine).await;
        assert_eq!(record.head, "Hello");
        assert_eq!(record.body, "Oieeee\n");
        assert_eq!(record.quantity.to_string(), "0");
        assert_eq!(record.organ_uid.as_deref(), Some(organ.as_str()));
        let query = serde_json::from_value(serde_json::json!({"source":"record","where":[{"all":[{"slug_eq":"hello-my-world"},{"concept_in":"backlog"},{"concept_in":"task"}]}]})).unwrap();
        let rows = protein::execute(&engine.store, &query).await.unwrap();
        assert_eq!(rows.len(), 1);
        for mut state in [state, FileSyncState::new()] {
            let report = engine
                .file_sync_tick(directory, &organ, &mut state)
                .await
                .unwrap();
            assert!(report.created.is_empty());
            assert!(report.updated_from_disk.is_empty());
            assert!(report.written_to_disk.is_empty());
            assert!(report.conflicts.is_empty(), "{:?}", report.conflicts);
        }
        uids.push(record.uid);
        assert_eq!(std::fs::read(&path).unwrap(), source);
    }
    assert_eq!(uids[0], uids[1]);
    let after: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(before, after);
}

#[tokio::test]
async fn edits_round_trip_through_the_current_grammar_and_reach_queries() {
    let directory = copy_user_file();
    let path = directory.join("test.lingua");
    let (engine, organ) = configured(&directory).await;
    let mut state = FileSyncState::new();
    engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    let uid = hello(&engine).await.uid;
    let source = std::fs::read_to_string(&path)
        .unwrap()
        .replace("Oieeee", "Edited on disk")
        .replace(": 0,", ": -3.25,")
        .replace("#backlog", "#wip");
    std::fs::write(&path, source).unwrap();
    let report = engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    assert!(report.conflicts.is_empty(), "{:?}", report.conflicts);
    assert_eq!(report.updated_from_disk, [uid.clone()]);
    assert_eq!(hello(&engine).await.quantity.to_string(), "-3.25");
    assert_eq!(hello(&engine).await.body, "Edited on disk\n");
    engine
        .act(
            Action::EditRecordText {
                target: uid.clone(),
                head: Some("Hello edited".into()),
                body: Some("Edited in Lince\n".into()),
            },
            None,
        )
        .await
        .unwrap();
    let report = engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    assert!(report.conflicts.is_empty(), "{:?}", report.conflicts);
    assert_eq!(report.written_to_disk, [uid.clone()]);
    let source = std::fs::read_to_string(&path).unwrap();
    let projection = lingua::project(&lingua::parse(&source).unwrap()).unwrap();
    assert_eq!(projection.records[0].uid, uid);
    assert_eq!(
        projection.records[0].slug.as_deref(),
        Some("hello-my-world")
    );
    assert_eq!(projection.records[0].head, "Hello edited");
    assert_eq!(projection.records[0].body, "Edited in Lince\n");
    assert!(
        projection.records[0]
            .assertions
            .iter()
            .any(|a| a.predicate == "wip")
    );
    assert!(
        !projection.records[0]
            .assertions
            .iter()
            .any(|a| a.predicate == "backlog")
    );
    let report = engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    assert!(report.updated_from_disk.is_empty());
    assert!(report.written_to_disk.is_empty());
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn malformed_file_and_concurrent_edits_are_reported_without_overwriting() {
    let directory = copy_user_file();
    let path = directory.join("test.lingua");
    let (engine, organ) = configured(&directory).await;
    let mut state = FileSyncState::new();
    engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    let uid = hello(&engine).await.uid;
    let original = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, original.replace(": 0,", ": nope,")).unwrap();
    let report = engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    assert_eq!(report.conflicts.len(), 1);
    assert_eq!(hello(&engine).await.body, "Oieeee\n");
    let changed = original.replace("Oieeee", "Disk change");
    std::fs::write(&path, &changed).unwrap();
    engine
        .act(
            Action::EditRecordText {
                target: uid,
                head: None,
                body: Some("App change".into()),
            },
            None,
        )
        .await
        .unwrap();
    let report = engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    assert_eq!(report.conflicts.len(), 1);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), changed);
    assert_eq!(hello(&engine).await.body, "App change");
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn a_missing_file_is_debounced_then_deletes_the_imported_record() {
    let directory = copy_user_file();
    let (engine, organ) = configured(&directory).await;
    let mut state = FileSyncState::new();
    engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    let uid = hello(&engine).await.uid;
    std::fs::remove_file(directory.join("test.lingua")).unwrap();
    engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    assert!(
        store::records::get(&engine.store.pool, &uid)
            .await
            .unwrap()
            .is_some()
    );
    assert!(!directory.join("test.lingua").exists());
    let report = engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    assert_eq!(report.deleted, [uid]);
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn a_slug_conflict_cannot_export_another_copy_under_the_record_title() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (engine, organ) = configured(dir).await;
    let mut state = FileSyncState::new();
    tick(&engine, dir, &organ, &mut state).await;
    let local = engine
        .act(
            Action::CreateRecord {
                slug: Some("same-project".into()),
                kind: nucleus::RecordKind::Plain,
                head: "Local copy".into(),
                body: "Keep the local text".into(),
                quantity: 0.,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let uid = nucleus::new_uid("r");
    let source = format!("Project (@same-project: 0) {{ {uid}\nKeep the file text\n}} {uid}\n");
    let path = dir.join("source.lingua");
    std::fs::write(&path, &source).unwrap();
    for _ in 0..2 {
        let report = engine
            .file_sync_tick(dir, &organ, &mut state)
            .await
            .unwrap();
        assert_eq!(report.conflicts.len(), 1, "{:?}", report.conflicts);
        assert!(report.conflicts[0].reason.contains("Duplicate"));
        assert!(!report.written_to_disk.contains(&local));
        assert!(!dir.join("Local copy.lingua").exists());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    }
    let record = store::records::get(&engine.store.pool, &local)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.body, "Keep the local text");
}

#[tokio::test]
async fn a_record_created_in_lince_exports_with_current_syntax() {
    let directory = copy_user_file();
    let (engine, organ) = configured(&directory).await;
    let mut state = FileSyncState::new();
    engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    let record = hello(&engine).await;
    let uid = engine
        .act(
            Action::CreateRecord {
                slug: Some("another-hello".into()),
                kind: nucleus::RecordKind::Plain,
                head: record.head.clone(),
                body: record.body.clone(),
                quantity: 2.5,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let report = engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    assert!(report.conflicts.is_empty(), "{:?}", report.conflicts);
    assert_eq!(report.written_to_disk, [uid.clone()]);
    let path = std::fs::read_dir(&directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.file_name().unwrap() != "test.lingua")
        .unwrap();
    let source = std::fs::read_to_string(&path).unwrap();
    let records = lingua::project(&lingua::parse(&source).unwrap())
        .unwrap()
        .records;
    assert_eq!(records[0].uid, uid);
    assert_eq!(records[0].quantity.as_ref().unwrap().0, "2.5");
    assert_eq!(records[0].slug.as_deref(), Some("another-hello"));
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn multiple_records_and_forward_links_use_declared_slugs() {
    let directory = copy_user_file();
    let path = directory.join("test.lingua");
    let original = std::fs::read_to_string(&path).unwrap();
    let source = format!(
        "{}\n{}",
        original.replace("#task", "#task, #related @second-hello"),
        original.replace("@hello-my-world", "@second-hello")
    );
    std::fs::write(&path, &source).unwrap();
    let (engine, organ) = configured(&directory).await;
    let report = engine
        .file_sync_tick(&directory, &organ, &mut FileSyncState::new())
        .await
        .unwrap();
    assert!(report.conflicts.is_empty(), "{:?}", report.conflicts);
    assert_eq!(report.created.len(), 2);
    let first = hello(&engine).await;
    let second = store::records::resolve(&engine.store.pool, "second-hello")
        .await
        .unwrap()
        .unwrap();
    let assertions = store::assertions::for_subjects(&engine.store.pool, &[first.uid])
        .await
        .unwrap();
    assert!(
        assertions
            .iter()
            .any(|a| a.object_uid.as_deref() == Some(&second.uid))
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn slug_identity_and_unit_changes_preserve_the_record_identity() {
    let directory = copy_user_file();
    let path = directory.join("test.lingua");
    let (engine, organ) = configured(&directory).await;
    let mut state = FileSyncState::new();
    engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    let uid = hello(&engine).await.uid;
    let source = std::fs::read_to_string(&path)
        .unwrap()
        .replace("@hello-my-world: 0", "@renamed-hello: 1.25 @hour")
        .replace("#task", "is #task");
    std::fs::write(&path, source).unwrap();
    let report = engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    assert!(report.conflicts.is_empty(), "{:?}", report.conflicts);
    assert!(report.created.is_empty());
    let record = store::records::resolve(&engine.store.pool, "renamed-hello")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.uid, uid);
    assert_eq!(record.quantity.to_string(), "1.25");
    assert!(record.identity_predicate_uid.is_some());
    assert!(record.unit_uid.is_some());
    let source = std::fs::read_to_string(&path)
        .unwrap()
        .replace("1.25 @hour", "0")
        .replace("is #task", "#task");
    std::fs::write(&path, source).unwrap();
    let report = engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    assert!(report.conflicts.is_empty(), "{:?}", report.conflicts);
    let record = store::records::get(&engine.store.pool, &uid)
        .await
        .unwrap()
        .unwrap();
    assert!(record.unit_uid.is_none());
    assert!(record.identity_predicate_uid.is_none());
    assert!(record.quantity.is_zero());
    let report = engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    assert!(report.updated_from_disk.is_empty());
    assert!(report.written_to_disk.is_empty());
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn deleting_a_record_in_lince_removes_its_declaration_without_resurrecting_it() {
    let directory = copy_user_file();
    let path = directory.join("test.lingua");
    let (engine, organ) = configured(&directory).await;
    let mut state = FileSyncState::new();
    engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    let uid = hello(&engine).await.uid;
    engine
        .act(
            Action::DeleteRecord {
                target: uid.clone(),
            },
            None,
        )
        .await
        .unwrap();
    let report = engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    assert!(report.conflicts.is_empty(), "{:?}", report.conflicts);
    assert!(std::fs::read_to_string(&path).unwrap().is_empty());
    engine
        .file_sync_tick(&directory, &organ, &mut FileSyncState::new())
        .await
        .unwrap();
    assert!(
        store::records::get(&engine.store.pool, &uid)
            .await
            .unwrap()
            .is_none()
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn renaming_the_file_preserves_the_declared_title_and_record() {
    let directory = copy_user_file();
    let (engine, organ) = configured(&directory).await;
    let mut state = FileSyncState::new();
    engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    let uid = hello(&engine).await.uid;
    std::fs::rename(
        directory.join("test.lingua"),
        directory.join("renamed.lingua"),
    )
    .unwrap();
    for _ in 0..3 {
        let report = engine
            .file_sync_tick(&directory, &organ, &mut state)
            .await
            .unwrap();
        assert!(report.conflicts.is_empty(), "{:?}", report.conflicts);
        assert!(report.created.is_empty());
        assert!(report.deleted.is_empty());
    }
    assert_eq!(hello(&engine).await.uid, uid);
    assert_eq!(hello(&engine).await.head, "Hello");
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn duplicate_files_and_unresolved_references_do_not_create_partial_records() {
    let directory = copy_user_file();
    let path = directory.join("test.lingua");
    let (engine, organ) = configured(&directory).await;
    std::fs::copy(&path, directory.join("duplicate.lingua")).unwrap();
    let mut state = FileSyncState::new();
    let report = engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    assert_eq!(report.conflicts.len(), 2);
    assert!(report.created.is_empty());
    assert!(
        store::records::resolve(&engine.store.pool, "hello-my-world")
            .await
            .unwrap()
            .is_none()
    );
    std::fs::remove_file(directory.join("duplicate.lingua")).unwrap();
    let source = std::fs::read_to_string(&path)
        .unwrap()
        .replace("#task", "#task, #related @missing");
    std::fs::write(&path, &source).unwrap();
    let report = engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    assert_eq!(report.conflicts.len(), 1);
    assert!(report.created.is_empty());
    assert!(
        store::records::resolve(&engine.store.pool, "hello-my-world")
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn separate_files_can_link_to_each_other_in_the_first_pass() {
    let directory = copy_user_file();
    let path = directory.join("test.lingua");
    let original = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        original.replace("#task", "#task, #related @second-hello"),
    )
    .unwrap();
    std::fs::write(
        directory.join("second.lingua"),
        original
            .replace("@hello-my-world", "@second-hello")
            .replace("#task", "#task, #related @hello-my-world"),
    )
    .unwrap();
    let (engine, organ) = configured(&directory).await;
    let mut state = FileSyncState::new();
    let report = engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    assert!(report.conflicts.is_empty(), "{:?}", report.conflicts);
    assert_eq!(report.created.len(), 2);
    let report = engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    assert!(report.conflicts.is_empty(), "{:?}", report.conflicts);
    assert!(report.updated_from_disk.is_empty());
    assert!(report.written_to_disk.is_empty());
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn enabling_then_saving_the_user_directory_starts_the_live_watcher() {
    let path = user_file();
    let source = std::fs::read(&path).unwrap();
    let engine = Engine::open_memory().await.unwrap();
    engine
        .act(Action::SetFileSyncEnabled { enabled: true }, None)
        .await
        .unwrap();
    let engine = std::sync::Arc::new(engine);
    let supervisor = engine::file_sync::spawn_supervisor(engine.clone());
    engine
        .act(
            Action::ConfigureFileSync {
                interval_secs: None,
                protein: String::new(),
                path: path.parent().unwrap().to_string_lossy().into(),
                format: FileFormat::Lingua,
                enabled: true,
            },
            None,
        )
        .await
        .unwrap();
    let query = serde_json::from_value(serde_json::json!({"source":"record","where":[{"all":[{"slug_eq":"hello-my-world"},{"concept_in":"backlog"},{"concept_in":"task"}]}]})).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if protein::execute(&engine.store, &query).await.unwrap().len() == 1 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(hello(&engine).await.head, "Hello");
    assert_eq!(hello(&engine).await.body, "Oieeee\n");
    engine
        .act(
            Action::ConfigureFileSync {
                interval_secs: None,
                protein: String::new(),
                path: String::new(),
                format: FileFormat::Lingua,
                enabled: false,
            },
            None,
        )
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    supervisor.abort();
    assert_eq!(std::fs::read(path).unwrap(), source);
}

async fn add_automation(engine: &Engine) -> (String, String) {
    let frequency = engine
        .act(
            Action::CreateFrequency {
                slug: "daily".into(),
                head: Some("Daily".into()),
                every: nucleus::karma::CadenceStep {
                    days: 1,
                    ..Default::default()
                },
                anchor_at: Some("2030-01-01T09:00:00Z".into()),
                request_id: Some("daily".into()),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let rule = engine
        .act(
            Action::SaveKarmaRule {
                identity: None,
                rule: None,
                expected_revision: None,
                fields: [
                    "-1 * freq(@daily) + @hello-my-world",
                    "!=0",
                    "@hello-my-world",
                ]
                .map(|source| nucleus::karma::rule_field::RuleFieldInput::Text {
                    source: source.into(),
                }),
                request_id: "daily-rule".into(),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    (frequency, rule)
}

async fn tick(
    engine: &Engine,
    directory: &Path,
    organ: &str,
    state: &mut FileSyncState,
) -> engine::file_sync::FileSyncReport {
    let report = engine
        .file_sync_tick(directory, organ, state)
        .await
        .unwrap();
    assert!(report.conflicts.is_empty(), "{:?}", report.conflicts);
    report
}

#[tokio::test]
async fn frequencies_and_rules_export_in_their_own_syntax_and_restart_without_changes() {
    let directory = copy_user_file();
    let (engine, organ) = configured(&directory).await;
    let mut state = FileSyncState::new();
    tick(&engine, &directory, &organ, &mut state).await;
    let (frequency, rule) = add_automation(&engine).await;
    tick(&engine, &directory, &organ, &mut state).await;
    let source = std::fs::read_to_string(directory.join("Daily.lingua")).unwrap();
    assert!(source.starts_with("Frequency daily {"), "{source}");
    assert!(source.contains("every 1 day"));
    let projected = lingua::project(&lingua::parse(&source).unwrap()).unwrap();
    assert!(projected.records.is_empty());
    assert_eq!(projected.frequencies[0].uid, frequency);
    let source = std::fs::read_to_string(directory.join("test.lingua")).unwrap();
    assert!(source.contains("Karma local {"), "{source}");
    assert!(source.contains("gate !=0"));
    let projected = lingua::project(&lingua::parse(&source).unwrap()).unwrap();
    assert_eq!(projected.rules[0].uid, rule);
    assert_eq!(projected.rules[0].record_slug, "hello-my-world");
    for mut state in [state, FileSyncState::new()] {
        let report = tick(&engine, &directory, &organ, &mut state).await;
        assert!(report.written_to_disk.is_empty(), "{report:?}");
        assert!(report.updated_from_disk.is_empty(), "{report:?}");
    }
    lingua::check_project(&directory).unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn automation_imports_into_another_database_with_the_same_uids() {
    let directory = copy_user_file();
    let (engine, organ) = configured(&directory).await;
    let mut state = FileSyncState::new();
    tick(&engine, &directory, &organ, &mut state).await;
    let (frequency, rule) = add_automation(&engine).await;
    tick(&engine, &directory, &organ, &mut state).await;
    let original = store::recurrence::get(&engine.store.pool, &rule)
        .await
        .unwrap()
        .unwrap();
    let (other, organ) = configured(&directory).await;
    let mut state = FileSyncState::new();
    tick(&other, &directory, &organ, &mut state).await;
    assert!(
        store::frequency::get(&other.store.pool, &frequency)
            .await
            .unwrap()
            .is_some()
    );
    let imported = store::recurrence::get(&other.store.pool, &rule)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(imported.record_uid, original.record_uid);
    assert_eq!(imported.condition, original.condition);
    assert_eq!(imported.consequences, original.consequences);
    assert_eq!(imported.cadence, original.cadence);
    assert_eq!(
        chrono::DateTime::parse_from_rfc3339(&imported.anchor_at)
            .unwrap()
            .timestamp_millis(),
        chrono::DateTime::parse_from_rfc3339(&original.anchor_at)
            .unwrap()
            .timestamp_millis()
    );
    let report = tick(&other, &directory, &organ, &mut state).await;
    assert!(report.written_to_disk.is_empty(), "{report:?}");
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn previously_flat_frequency_files_are_upgraded_without_changing_the_schedule() {
    let directory = copy_user_file();
    let (engine, organ) = configured(&directory).await;
    let mut state = FileSyncState::new();
    tick(&engine, &directory, &organ, &mut state).await;
    let (frequency, _) = add_automation(&engine).await;
    let before = store::karma::frequencies::get_handle(&engine.store.pool, &frequency)
        .await
        .unwrap()
        .unwrap();
    let path = directory.join("Daily.lingua");
    std::fs::write(
        &path,
        format!("Daily (@daily: 0) {{ {frequency}\n}} {frequency}\n"),
    )
    .unwrap();
    tick(&engine, &directory, &organ, &mut state).await;
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .starts_with("Frequency daily {")
    );
    let after = store::karma::frequencies::get_handle(&engine.store.pool, &frequency)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(before, after);
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn file_edits_update_rules_and_frequencies_and_detect_concurrent_changes() {
    let directory = copy_user_file();
    let (engine, organ) = configured(&directory).await;
    let mut state = FileSyncState::new();
    tick(&engine, &directory, &organ, &mut state).await;
    let (frequency, rule) = add_automation(&engine).await;
    tick(&engine, &directory, &organ, &mut state).await;
    let path = directory.join("Daily.lingua");
    let source = std::fs::read_to_string(&path)
        .unwrap()
        .replace("every 1 day", "every 2 day");
    std::fs::write(&path, source).unwrap();
    let rule_path = directory.join("test.lingua");
    let source = std::fs::read_to_string(&rule_path)
        .unwrap()
        .replace("-1 * freq", "-2 * freq");
    std::fs::write(&rule_path, source).unwrap();
    tick(&engine, &directory, &organ, &mut state).await;
    assert_eq!(
        store::frequency::get(&engine.store.pool, &frequency)
            .await
            .unwrap()
            .unwrap()
            .every
            .days,
        2
    );
    let current = store::recurrence::get(&engine.store.pool, &rule)
        .await
        .unwrap()
        .unwrap();
    assert!(current.condition.unwrap().source.starts_with("-2 * freq"));
    let source = std::fs::read_to_string(&rule_path)
        .unwrap()
        .replace("-2 * freq", "-3 * freq");
    std::fs::write(&rule_path, &source).unwrap();
    engine
        .act(
            Action::SetRecurrencePaused {
                recurrence: rule.clone(),
                expected_revision: current.revision,
                request_id: "pause-during-edit".into(),
                paused: true,
            },
            None,
        )
        .await
        .unwrap();
    let report = engine
        .file_sync_tick(&directory, &organ, &mut state)
        .await
        .unwrap();
    assert_eq!(report.conflicts.len(), 1, "{report:?}");
    assert_eq!(std::fs::read_to_string(&rule_path).unwrap(), source);
    assert!(
        store::recurrence::get(&engine.store.pool, &rule)
            .await
            .unwrap()
            .unwrap()
            .is_paused()
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn deleting_a_rule_declaration_deletes_the_rule_without_recreating_it() {
    let directory = copy_user_file();
    let (engine, organ) = configured(&directory).await;
    let mut state = FileSyncState::new();
    tick(&engine, &directory, &organ, &mut state).await;
    let (_, rule) = add_automation(&engine).await;
    tick(&engine, &directory, &organ, &mut state).await;
    let path = directory.join("test.lingua");
    let source = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, source.split("Karma local").next().unwrap()).unwrap();
    tick(&engine, &directory, &organ, &mut state).await;
    assert!(
        store::recurrence::get(&engine.store.pool, &rule)
            .await
            .unwrap()
            .is_none()
    );
    tick(&engine, &directory, &organ, &mut state).await;
    assert!(!std::fs::read_to_string(&path).unwrap().contains("Karma"));
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn imported_active_frequencies_drive_the_imported_rules_once_per_beat() {
    let directory = copy_user_file();
    let (engine, organ) = configured(&directory).await;
    let runtime =
        engine::karma_runtime::KarmaDeadlineDirectorConfig::for_host("lingua-source".into())
            .unwrap();
    engine.install_karma_runtime_config(runtime).unwrap();
    let mut state = FileSyncState::new();
    tick(&engine, &directory, &organ, &mut state).await;
    let (frequency, _) = add_automation(&engine).await;
    let handle = store::karma::frequencies::get_handle(&engine.store.pool, &frequency)
        .await
        .unwrap()
        .unwrap();
    engine
        .act(
            Action::ActivateKarmaFrequency {
                request_id: "activate-daily".into(),
                frequency_uid: frequency.clone(),
                expected_handle_revision: handle.handle_revision,
                revision_hash: handle.head_revision_hash,
                parameter_overrides: Default::default(),
            },
            None,
        )
        .await
        .unwrap();
    tick(&engine, &directory, &organ, &mut state).await;
    let (other, organ) = configured(&directory).await;
    other
        .install_karma_runtime_config(
            engine::karma_runtime::KarmaDeadlineDirectorConfig::for_host(
                "lingua-destination".into(),
            )
            .unwrap(),
        )
        .unwrap();
    let mut state = FileSyncState::new();
    tick(&other, &directory, &organ, &mut state).await;
    let handle = store::karma::frequencies::get_handle(&other.store.pool, &frequency)
        .await
        .unwrap()
        .unwrap();
    assert!(handle.active_activation_hash.is_some());
    let due = chrono::DateTime::parse_from_rfc3339("2030-01-01T09:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    let target = hello(&other).await.uid;
    for _ in 0..2 {
        other.advance_karma_time(due).await.unwrap();
        assert_eq!(
            store::facts::level(&other.store.pool, &target)
                .await
                .unwrap()
                .to_string(),
            "-1"
        );
    }
    let before = store::karma::frequencies::get_handle(&other.store.pool, &frequency)
        .await
        .unwrap()
        .unwrap();
    tick(&other, &directory, &organ, &mut state).await;
    let after = store::karma::frequencies::get_handle(&other.store.pool, &frequency)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(before, after);
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn an_unknown_condition_reference_does_not_import_partial_records() {
    let directory = copy_user_file();
    let path = directory.join("test.lingua");
    let mut source = std::fs::read_to_string(&path).unwrap();
    source.push_str("\nKarma local { Rules { Rule missing { quantity 1 record @hello-my-world condition \"\"\"freq(@missing)\"\"\" gate !=0 carry value consequences \"\"\"[{\"kind\":\"set-quantity\",\"value\":null}]\"\"\" } } }\n");
    std::fs::write(&path, &source).unwrap();
    let (engine, organ) = configured(&directory).await;
    let report = engine
        .file_sync_tick(&directory, &organ, &mut FileSyncState::new())
        .await
        .unwrap();
    assert_eq!(report.conflicts.len(), 1, "{report:?}");
    assert!(
        report.conflicts[0]
            .reason
            .contains("Unknown condition reference")
    );
    assert!(report.created.is_empty());
    assert!(
        store::records::resolve(&engine.store.pool, "hello-my-world")
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn deleting_a_target_in_lince_removes_its_rule_from_the_file() {
    let directory = copy_user_file();
    let (engine, organ) = configured(&directory).await;
    let mut state = FileSyncState::new();
    tick(&engine, &directory, &organ, &mut state).await;
    add_automation(&engine).await;
    tick(&engine, &directory, &organ, &mut state).await;
    engine
        .act(
            Action::DeleteRecord {
                target: hello(&engine).await.uid,
            },
            None,
        )
        .await
        .unwrap();
    tick(&engine, &directory, &organ, &mut state).await;
    assert!(
        std::fs::read_to_string(directory.join("test.lingua"))
            .unwrap()
            .is_empty()
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn calendar_frequency_definitions_survive_export_and_import() {
    let directory = copy_user_file();
    let (engine, organ) = configured(&directory).await;
    let mut state = FileSyncState::new();
    tick(&engine, &directory, &organ, &mut state).await;
    let uid = engine
        .act(
            Action::CreateFrequency {
                slug: "monthly".into(),
                head: Some("Monthly".into()),
                every: nucleus::karma::CadenceStep {
                    months: 1,
                    ..Default::default()
                },
                anchor_at: Some("2030-01-31T09:00:00Z".into()),
                request_id: Some("monthly".into()),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    tick(&engine, &directory, &organ, &mut state).await;
    let source = std::fs::read_to_string(directory.join("Monthly.lingua")).unwrap();
    assert!(source.starts_with("Frequency monthly {"));
    assert!(source.contains("definition "));
    let before = store::karma::frequencies::get_handle(&engine.store.pool, &uid)
        .await
        .unwrap()
        .unwrap();
    let (other, organ) = configured(&directory).await;
    tick(&other, &directory, &organ, &mut FileSyncState::new()).await;
    let after = store::karma::frequencies::get_handle(&other.store.pool, &uid)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(before.head_revision_hash, after.head_revision_hash);
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn shared_resource_metadata_round_trips_relative_files_and_conflicts() {
    let temporary = tempfile::tempdir().unwrap();
    let directory = temporary.path();
    let path = directory.join("Source.lingua");
    let source = "Book (@book: 0) { r_00000000000000000000009901\n} r_00000000000000000000009901\nExtension @book \"lince.resource\" { uri \"book.epub\" media_type \"application/epub+zip\" title \"First edition\" representations [{ label \"Alternative\" uri \"alternative.epub\" media_type \"application/epub+zip\" }] }\n";
    std::fs::write(&path, source).unwrap();
    let (engine, organ) = configured(directory).await;
    let mut state = FileSyncState::new();
    tick(&engine, directory, &organ, &mut state).await;
    let uid = "r_00000000000000000000009901";
    let mut resource = store::records::get_extension(&engine.store.pool, uid, "lince.resource")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        resource["uri"],
        lince_resources::address(directory.join("book.epub").to_str().unwrap())
            .unwrap()
            .as_str()
    );
    resource["title"] = serde_json::json!("Local edition");
    engine
        .act(
            Action::SetExtension {
                target: uid.into(),
                namespace: "lince.resource".into(),
                fds: resource.clone(),
            },
            None,
        )
        .await
        .unwrap();
    let report = tick(&engine, directory, &organ, &mut state).await;
    assert_eq!(report.written_to_disk, [uid]);
    let text = std::fs::read_to_string(&path).unwrap();
    let project = lingua::project(&lingua::parse(&text).unwrap()).unwrap();
    assert_eq!(project.extensions[0].fields["uri"], "book.epub");
    assert_eq!(
        project.extensions[0].fields["representations"][0]["uri"],
        "alternative.epub"
    );
    assert_eq!(project.extensions[0].fields["title"], "Local edition");
    assert!(
        tick(&engine, directory, &organ, &mut state)
            .await
            .written_to_disk
            .is_empty()
    );
    std::fs::write(&path, text.replace("Local edition", "Disk edition")).unwrap();
    resource["title"] = serde_json::json!("Concurrent edition");
    engine
        .act(
            Action::SetExtension {
                target: uid.into(),
                namespace: "lince.resource".into(),
                fds: resource,
            },
            None,
        )
        .await
        .unwrap();
    let report = engine
        .file_sync_tick(directory, &organ, &mut state)
        .await
        .unwrap();
    assert_eq!(report.conflicts.len(), 1, "{report:?}");
    assert!(report.conflicts[0].reason.contains("metadata both changed"));
    std::fs::write(
        &path,
        "Book (@book: 0) { r_00000000000000000000009901\n} r_00000000000000000000009901\n",
    )
    .unwrap();
    engine
        .act(
            Action::SetExtension {
                target: uid.into(),
                namespace: "lince.resource".into(),
                fds: serde_json::json!({}),
            },
            None,
        )
        .await
        .unwrap();
    tick(&engine, directory, &organ, &mut state).await;
    assert!(
        store::records::get_extension(&engine.store.pool, uid, "lince.resource")
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn uri_assertion_targets_round_trip_relative_to_the_declaring_file() {
    let engine = Engine::open_memory().await.unwrap();
    let directory = tempfile::tempdir().unwrap();
    let uid = "r_00000000000000000000009971";
    let target = "r_00000000000000000000009972";
    let path = directory.path().join("Parent.lingua");
    std::fs::write(
        &path,
        format!("Parent (@parent: 0, #contains \"./Child.lingua#{target}\") {{ {uid}\n}} {uid}\n"),
    )
    .unwrap();
    let report = engine
        .import_lingua_directory(directory.path())
        .await
        .unwrap();
    assert!(report.conflicts.is_empty(), "{:?}", report.conflicts);
    let assertions = store::assertions::for_subjects(&engine.store.pool, &[uid.into()])
        .await
        .unwrap();
    assert_eq!(assertions.len(), 1);
    assert!(
        assertions[0]
            .object_uri
            .as_deref()
            .unwrap()
            .starts_with("file:")
    );
    let text = std::fs::read_to_string(path).unwrap();
    assert!(text.contains("./Child.lingua#") || text.contains("\"Child.lingua#"));
}

#[tokio::test]
async fn workspace_files_are_not_record_imports_and_the_desktop_has_one_writer() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("workspaces");
    let child = root.join("nested");
    std::fs::create_dir_all(&child).unwrap();
    let external = scratch.path().join("library");
    std::fs::create_dir(&external).unwrap();
    let engine = Engine::open_memory().await.unwrap();
    engine.reserve_workspace_root(&root).unwrap();
    for target in [&root, &child, &scratch.path().to_path_buf()] {
        let action = Action::ConfigureFileSync {
            interval_secs: None,
            protein: String::new(),
            path: target.to_string_lossy().into(),
            format: FileFormat::Lingua,
            enabled: true,
        };
        let error = engine.act(action, None).await.unwrap_err();
        assert!(error.to_string().contains("workspace directory"), "{error}");
    }
    let organ = configure(&engine, &external).await;
    for (name, namespace) in [
        ("desk", "lince.workspace"),
        ("tools", "lince.workspace.part"),
    ] {
        let file = external.join(format!("{name}.lingua"));
        let uid = nucleus::new_uid("r");
        let text = format!(
            "Private (@{name}: 0) {{ {uid}\n}} {uid}\n\nExtension @{name} \"{namespace}\" {{ version 1 items [] }}\n"
        );
        std::fs::write(&file, &text).unwrap();
        let mut state = FileSyncState::new();
        if let Ok(report) = engine.file_sync_tick(&external, &organ, &mut state).await {
            assert!(report.created.is_empty());
        }
        assert!(
            store::records::get(&engine.store.pool, &uid)
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        std::fs::remove_file(file).unwrap();
    }
}
