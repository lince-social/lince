use super::*;
use nucleus::social::{Command, PostDraft};
use utils::owner_backup::{Passphrase, open_archive_into_staging};

struct Fixture {
    directory: tempfile::TempDir,
    data: PathBuf,
    context: String,
    message: String,
    wallet: String,
    posting_wallet: String,
}

impl Fixture {
    fn new(fail_delete: bool) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let data = directory.path().join("owner");
        fs::create_dir(&data).unwrap();
        fs::create_dir(data.join("keys")).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (context, message, wallet, posting_wallet) = runtime.block_on(async {
            let engine = engine::Engine::open(&format!("sqlite://{}?mode=rwc", data.join("lince.db").display()))
                .await.unwrap();
            let organ = store::organs::local(&engine.store.pool).await.unwrap().unwrap().uid;
            let cell = store::cells::local(&engine.store.pool).await.unwrap().unwrap().uid;
            let root_path = data.join("keys").join(filename(FileKind::OwnerRoot));
            private_write(&root_path, &[181; 32]).unwrap();
            engine.set_root_key_path(root_path);
            engine.set_sealing_keyring_path(data.join("keys").join(filename(FileKind::RecordKeyring)));
            let root = Signer::from_bytes(&organ, engine::roster::ROOT_KEY_ID, [181; 32]);
            engine.publish_root_key(&root).await.unwrap();
            let device = Signer::from_bytes(&organ, &engine::roster::cell_key_id(&cell), [182; 32]);
            engine.set_signer(device.clone()).await.unwrap();
            engine.set_organ_signer(device).await.unwrap();
            engine.sealing_keyring().await.unwrap();
            let draft = engine.social_command(Command::SaveDraft {
                record: None, source: None, draft: PostDraft {
                    title: "Stopped owner capture".into(), ..Default::default()
                },
            }, None, nucleus::execution::now()).await.unwrap().data.unwrap();
            let context = draft["record"].as_str().unwrap().to_owned();
            let host = engine::wire::node_secret(&directory.path().join("host.key")).unwrap().public().to_string();
            engine.social_command(Command::PrepareReplyKeys { record: context.clone(), services: vec![host] },
                None, nucleus::execution::now()).await.unwrap();
            let preview = engine.social_command(Command::Preview { record: context.clone(), state: nucleus::social::PostState::Active },
                None, nucleus::execution::now()).await.unwrap().data.unwrap();
            engine.social_command(Command::Publish { record: context.clone(),
                preview_hash: preview["preview_hash"].as_str().unwrap().into(),
                document: serde_json::from_value(preview["document"].clone()).unwrap() },
                None, nucleus::execution::now()).await.unwrap();
            let message = store::records::create(&engine.store.pool, store::records::NewRecord {
                slug: None, kind: nucleus::RecordKind::Message, head: "Retained message",
                body: "Private retained message from the owner backup fixture",
                quantity: nucleus::DecimalValue::from_mantissa(0, 1).unwrap(),
            }).await.unwrap().uid;
            store::sqlx::query("INSERT INTO social_private_outbox(id,context,body,hash,expires_at) VALUES('backup-envelope',?,'{}','fixture-hash',?)")
                .bind(&context).bind(nucleus::execution::now().timestamp()+86400).execute(&engine.store.pool).await.unwrap();
            store::sqlx::query("INSERT INTO social_private_destination(envelope,service) VALUES('backup-envelope','fixture-host')")
                .execute(&engine.store.pool).await.unwrap();
            if fail_delete {
                store::sqlx::query("CREATE TRIGGER fail_backup_sanitize BEFORE DELETE ON social_device_state WHEN OLD.kind='account' BEGIN SELECT RAISE(ABORT,'injected snapshot failure'); END")
                    .execute(&engine.store.pool).await.unwrap();
            }
            let wallet = store::social::device_state(&engine.store.pool, &format!("authority:{context}"))
                .await.unwrap().unwrap().0;
            let posting_wallet = store::social::device_state(&engine.store.pool, &format!("posting:{context}"))
                .await.unwrap().unwrap().0;
            engine.store.pool.close().await;
            (context, message, wallet, posting_wallet)
        });
        drop(runtime);
        Self {
            directory,
            data,
            context,
            message,
            wallet,
            posting_wallet,
        }
    }

    fn request(&self, name: &str) -> BackupRequest {
        BackupRequest {
            destination: self.directory.path().join(name),
            passphrase: Passphrase::new("several words kept outside serialized actions".into())
                .unwrap(),
        }
    }

    fn no_staging(&self) {
        let names: Vec<_> = fs::read_dir(self.directory.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".lince-owner-"))
            .collect();
        assert!(
            names.is_empty(),
            "Disposable staging must be removed: {names:?}"
        );
    }
}

#[test]
fn stopped_capture_preserves_source_history_wallet_and_excludes_snapshot_ratchets() {
    let fixture = Fixture::new(false);
    let database_before = fs::read(fixture.data.join("lince.db")).unwrap();
    let root_before = fs::read(
        fixture
            .data
            .join("keys")
            .join(filename(FileKind::OwnerRoot)),
    )
    .unwrap();
    let request = fixture.request("owner.lince-backup");
    let path = request.destination.clone();
    let manifest = capture_stopped(&fixture.data, request).unwrap();
    assert_eq!(manifest.files.len(), 4);
    assert_eq!(
        fs::read(fixture.data.join("lince.db")).unwrap(),
        database_before
    );
    assert_eq!(
        fs::read(
            fixture
                .data
                .join("keys")
                .join(filename(FileKind::OwnerRoot))
        )
        .unwrap(),
        root_before
    );
    fixture.no_staging();
    let encrypted = fs::read(&path).unwrap();
    assert!(
        !encrypted
            .windows(manifest.organ.len())
            .any(|part| part == manifest.organ.as_bytes())
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let inspection = tempfile::tempdir().unwrap();
    let opened = open_archive_into_staging(
        &mut File::open(path).unwrap(),
        fixture.request("unused").passphrase.expose(),
        |entry| {
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(inspection.path().join(filename(entry.kind)))
        },
    )
    .unwrap();
    assert_eq!(manifest, opened);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        for (path, sanitized) in [(fixture.data.join("lince.db"), false), (inspection.path().join("lince.db"), true)] {
            let store = open_database(&path, true).await.unwrap();
            let accounts: i64 = store::sqlx::query_scalar("SELECT COUNT(*) FROM social_device_state WHERE kind IN ('account','session')")
                .fetch_one(&store.pool).await.unwrap();
            assert_eq!(accounts, if sanitized { 0 } else { 1 });
            let held = store::social::device_state(&store.pool, &format!("authority:{}", fixture.context))
                .await.unwrap().unwrap().0;
            assert_eq!(held, fixture.wallet);
            let posting_wallet = store::social::device_state(&store.pool, &format!("posting:{}", fixture.context))
                .await.unwrap().unwrap().0;
            assert_eq!(posting_wallet, fixture.posting_wallet);
            let message = store::records::get(&store.pool, &fixture.message).await.unwrap().unwrap();
            assert_eq!(message.body, "Private retained message from the owner backup fixture");
            assert_eq!(message.quantity, nucleus::DecimalValue::from_mantissa(0, 1).unwrap());
            let (state, destination): (String, String) = store::sqlx::query_as("SELECT o.state,d.state FROM social_private_outbox o JOIN social_private_destination d ON d.envelope=o.id WHERE o.id='backup-envelope'")
                .fetch_one(&store.pool).await.unwrap();
            assert_eq!(state, if sanitized { "held" } else { "pending" });
            assert_eq!(destination, if sanitized { "cancelled" } else { "pending" });
            store.pool.close().await;
        }
    });
}

#[test]
fn unsafe_or_existing_destinations_are_refused_without_replacing_data() {
    let fixture = Fixture::new(false);
    let before = fs::read(fixture.data.join("lince.db")).unwrap();
    let existing = fixture.request("existing.lince-backup");
    private_write(&existing.destination, b"Keep the earlier archive").unwrap();
    assert_eq!(
        capture_stopped(&fixture.data, existing).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(
        fs::read(fixture.directory.path().join("existing.lince-backup")).unwrap(),
        b"Keep the earlier archive"
    );
    let mut inside = fixture.request("unused");
    inside.destination = fixture.data.join("backup");
    assert!(capture_stopped(&fixture.data, inside).is_err());
    let mut traversal = fixture.request("unused");
    traversal.destination = fixture.directory.path().join("owner/../traversal");
    assert!(capture_stopped(&fixture.data, traversal).is_err());
    #[cfg(unix)]
    {
        let link = fixture.directory.path().join("linked-directory");
        std::os::unix::fs::symlink(fixture.directory.path(), &link).unwrap();
        let mut linked = fixture.request("unused");
        linked.destination = link.join("backup");
        assert!(capture_stopped(&fixture.data, linked).is_err());
        let dangling = fixture.request("dangling-backup");
        std::os::unix::fs::symlink(
            fixture.directory.path().join("absent"),
            &dangling.destination,
        )
        .unwrap();
        assert!(capture_stopped(&fixture.data, dangling).is_err());
    }
    assert_eq!(fs::read(fixture.data.join("lince.db")).unwrap(), before);
    fixture.no_staging();
}

#[test]
fn missing_or_mismatched_owner_material_never_publishes_an_archive() {
    let fixture = Fixture::new(false);
    let before = fs::read(fixture.data.join("lince.db")).unwrap();
    for kind in [
        FileKind::OwnerRoot,
        FileKind::AuthorityWallet,
        FileKind::RecordKeyring,
    ] {
        let path = fixture.data.join("keys").join(filename(kind));
        let original = fs::read(&path).unwrap();
        fs::write(
            &path,
            if kind == FileKind::RecordKeyring {
                vec![b'{', b'}']
            } else {
                vec![199; 32]
            },
        )
        .unwrap();
        let request = fixture.request("rejected.lince-backup");
        let destination = request.destination.clone();
        assert!(capture_stopped(&fixture.data, request).is_err());
        assert!(!destination.exists());
        fs::write(path, original).unwrap();
        fixture.no_staging();
    }
    let wallet = fixture
        .data
        .join("keys")
        .join(filename(FileKind::AuthorityWallet));
    fs::remove_file(wallet).unwrap();
    assert!(capture_stopped(&fixture.data, fixture.request("missing-wallet")).is_err());
    let root = fixture
        .data
        .join("keys")
        .join(filename(FileKind::OwnerRoot));
    fs::remove_file(root).unwrap();
    assert!(capture_stopped(&fixture.data, fixture.request("missing-root")).is_err());
    assert_eq!(fs::read(fixture.data.join("lince.db")).unwrap(), before);
    fixture.no_staging();
}

#[test]
fn snapshot_failure_preserves_source_and_cleans_plaintext_staging() {
    let fixture = Fixture::new(true);
    let before = fs::read(fixture.data.join("lince.db")).unwrap();
    let request = fixture.request("failed.lince-backup");
    let destination = request.destination.clone();
    assert!(capture_stopped(&fixture.data, request).is_err());
    assert!(!destination.exists());
    assert_eq!(fs::read(fixture.data.join("lince.db")).unwrap(), before);
    fixture.no_staging();
}

#[test]
fn forged_reply_or_anonymous_owner_bindings_are_refused_with_matching_wallet_keys() {
    for (namespace, field) in [
        (
            nucleus::social::requests::SESSION_AUTHORITY_NAMESPACE,
            "$.binding.signature",
        ),
        (
            nucleus::social::PUBLICATION_NAMESPACE,
            "$.anonymous_binding.signature",
        ),
    ] {
        let fixture = Fixture::new(false);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let store = open_database(&fixture.data.join("lince.db"), false).await.unwrap();
            store::sqlx::query("UPDATE record_extension SET fds=json_set(fds,?,'forged-owner-binding') WHERE record_uid=? AND namespace=?")
                .bind(field).bind(&fixture.context).bind(namespace).execute(&store.pool).await.unwrap();
            store.pool.close().await;
        });
        drop(runtime);
        let before = fs::read(fixture.data.join("lince.db")).unwrap();
        let request = fixture.request("forged.lince-backup");
        let destination = request.destination.clone();
        assert!(capture_stopped(&fixture.data, request).is_err());
        assert!(!destination.exists());
        assert_eq!(fs::read(fixture.data.join("lince.db")).unwrap(), before);
        fixture.no_staging();
    }
}

fn saved_project(root: &Path) -> nucleus::canvas::declaration::Project {
    use nucleus::canvas::declaration::{Definition, Project};
    let definition =
        Definition::parse(include_str!("../../../nucleus/examples/Workspace.lingua")).unwrap();
    let project = Project::render(&definition, true).unwrap();
    let folder = root.join("workspaces");
    fs::create_dir(&folder).unwrap();
    fs::write(
        folder.join(format!("Workspace-{}.lingua", &definition.uid[2..])),
        &project.root,
    )
    .unwrap();
    for (name, part) in &project.parts {
        fs::write(folder.join(name), part).unwrap();
    }
    project
}

#[test]
fn encrypted_split_workspace_restores_only_its_referenced_files_as_an_inert_project() {
    let original = Fixture::new(false);
    let expected = saved_project(&original.data);
    let root = original.data.join("workspaces");
    fs::create_dir(root.join(".accepted")).unwrap();
    fs::write(root.join(".accepted/recovery.base"), b"untrusted").unwrap();
    fs::write(root.join("file-grants.kept"), b"local grant").unwrap();
    fs::write(root.join("Part-orphan.lingua"), b"unreferenced").unwrap();
    let request = original.request("split.lince-backup");
    let archive = request.destination.clone();
    let manifest = capture_stopped(&original.data, request).unwrap();
    assert!(
        manifest
            .files
            .iter()
            .any(|f| f.kind == FileKind::WorkspaceProjects)
    );
    let encrypted = fs::read(&archive).unwrap();
    let definition = expected.definition().unwrap();
    for secret in [
        "What should I read next?",
        &definition.uid,
        "lince.workspace",
        expected.parts.first_key_value().unwrap().0,
        "workspaces.json",
        "several words kept outside serialized actions",
    ] {
        assert!(
            !encrypted
                .windows(secret.len())
                .any(|w| w == secret.as_bytes())
        );
    }
    original.no_staging();
    let fresh = tempfile::tempdir().unwrap();
    let transferred = fresh.path().join("backup");
    fs::copy(&archive, &transferred).unwrap();
    let key = original.request("unused").passphrase;
    drop(original);
    let restored = open_workspaces(&transferred, &key).unwrap();
    assert_eq!(restored, [expected]);
    let definition = restored[0].definition().unwrap();
    let first = definition.copy(&nucleus::new_uid("request")).unwrap();
    let second = definition.copy(&nucleus::new_uid("request")).unwrap();
    assert_ne!(first, second);
    assert_eq!(fs::read_dir(fresh.path()).unwrap().count(), 1);
    assert!(open_workspaces(&transferred, &Passphrase::new("wrong".into()).unwrap()).is_err());
    let mut damaged = encrypted;
    *damaged.last_mut().unwrap() ^= 1;
    fs::write(&transferred, damaged).unwrap();
    assert!(open_workspaces(&transferred, &key).is_err());
}

#[test]
fn bad_workspace_sources_block_capture_instead_of_losing_or_trusting_partial_state() {
    let data = tempfile::tempdir().unwrap();
    let project = saved_project(data.path());
    let folder = data.path().join("workspaces");
    let (part, contents) = project.parts.first_key_value().unwrap();
    let path = folder.join(part);
    fs::remove_file(&path).unwrap();
    assert!(projects::transfer_files(data.path()).is_err());
    #[cfg(unix)]
    {
        let outside = data.path().join("other");
        fs::write(&outside, contents).unwrap();
        std::os::unix::fs::symlink(&outside, &path).unwrap();
        assert!(projects::transfer_files(data.path()).is_err());
        fs::remove_file(&path).unwrap();
        fs::hard_link(&outside, &path).unwrap();
        assert!(projects::transfer_files(data.path()).is_err());
        fs::remove_file(&path).unwrap();
    }
    fs::write(&path, contents).unwrap();
    let uid = project.definition().unwrap().uid;
    let root = folder.join(format!("Workspace-{}.lingua", &uid[2..]));
    fs::write(
        &root,
        project.root.replace("lince.workspace", "lince.other"),
    )
    .unwrap();
    assert!(projects::transfer_files(data.path()).is_err());
    fs::write(&root, &project.root).unwrap();
    fs::rename(
        &root,
        folder.join(format!("Workspace-{}.lingua", nucleus::ulid_from(12, 13))),
    )
    .unwrap();
    assert!(projects::transfer_files(data.path()).is_err());
}

#[test]
fn renamed_workspaces_require_a_unique_accepted_baseline_and_transfer_under_canonical_paths() {
    use nucleus::canvas::declaration::Project;
    use std::collections::BTreeMap;

    let data = tempfile::tempdir().unwrap();
    let project = saved_project(data.path());
    let definition = project.definition().unwrap();
    let id = &definition.uid[2..];
    let folder = data.path().join("workspaces");
    let canonical = format!("Workspace-{id}.lingua");
    let renamed = folder.join("Reading desk.lingua");
    fs::rename(folder.join(&canonical), &renamed).unwrap();
    assert!(projects::transfer_files(data.path()).unwrap().is_empty());
    assert!(projects::capture(data.path()).unwrap().is_none());
    fs::create_dir(folder.join(".accepted")).unwrap();
    let baseline = folder.join(format!(".accepted/{id}.base"));
    fs::write(&baseline, serde_json::to_vec(&project).unwrap()).unwrap();
    let files = projects::transfer_files(data.path()).unwrap();
    fs::write(
        &baseline,
        project.archive("Previously named.lingua").unwrap(),
    )
    .unwrap();
    assert_eq!(projects::transfer_files(data.path()).unwrap(), files);
    assert_eq!(files.len(), project.parts.len() + 1);
    assert_eq!(
        files[&format!("workspaces/{canonical}")],
        "workspaces/Reading desk.lingua"
    );
    let inventory = projects::capture(data.path()).unwrap().unwrap();
    let saved: BTreeMap<String, Project> = serde_json::from_slice(&inventory).unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[&definition.uid], project);
    for duplicate in [&canonical[..], "Another copy.lingua"] {
        fs::copy(&renamed, folder.join(duplicate)).unwrap();
        assert!(projects::transfer_files(data.path()).is_err());
        fs::remove_file(folder.join(duplicate)).unwrap();
    }
    fs::write(&renamed, format!("{}\n", project.root)).unwrap();
    assert!(projects::transfer_files(data.path()).is_err());
    fs::write(&renamed, &project.root).unwrap();
    let (name, part) = project.parts.first_key_value().unwrap();
    fs::write(folder.join(name), format!("{part}\n")).unwrap();
    assert!(projects::transfer_files(data.path()).is_err());
    fs::write(folder.join(name), part).unwrap();
    fs::write(&baseline, "invalid").unwrap();
    assert!(projects::transfer_files(data.path()).is_err());
    let single = Project::render(&definition, false).unwrap();
    fs::write(&renamed, &single.root).unwrap();
    fs::write(&baseline, &single.root).unwrap();
    assert_eq!(projects::transfer_files(data.path()).unwrap().len(), 1);
    fs::write(&baseline, single.archive("Reading desk.lingua").unwrap()).unwrap();
    assert_eq!(projects::transfer_files(data.path()).unwrap().len(), 1);
    let inventory = projects::capture(data.path()).unwrap().unwrap();
    let saved: BTreeMap<String, Project> = serde_json::from_slice(&inventory).unwrap();
    assert_eq!(saved[&definition.uid], single);
    #[cfg(unix)]
    {
        fs::remove_file(&baseline).unwrap();
        std::os::unix::fs::symlink(&renamed, &baseline).unwrap();
        assert!(projects::capture(data.path()).is_err());
    }
}
