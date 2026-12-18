use super::*;

#[cfg(unix)]
use std::os::unix::fs::{PermissionsExt as _, symlink};

/// A temporary directory with Lince's data folder (`data/files`) and a table over it.
fn setup() -> (tempfile::TempDir, FileGrants) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("data/files")).unwrap();
    let grants = FileGrants::with_data_folder(dir.path().join("data/files"));
    (dir, grants)
}

/// The entries of a folder whose names start with a dot (temporary files left behind).
fn hidden(folder: &Path) -> Vec<String> {
    std::fs::read_dir(folder)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with('.'))
        .collect()
}

#[test]
fn tokens_are_opaque_text_and_parse_back() {
    let token = GrantToken::random().unwrap();
    let text = token.to_string();
    assert_eq!(text.len(), 32);
    assert_eq!(GrantToken::parse(&text), Some(token));
    assert_ne!(GrantToken::random().unwrap(), token);
    for bad in [
        "",
        "abc",
        &text.to_uppercase(),
        &format!("{text}0"),
        &text.replace(&text[..1], "g"),
    ] {
        if bad != text {
            assert_eq!(GrantToken::parse(bad), None, "{bad}");
        }
    }
    assert!(
        !format!("{token:?}").contains(&text[..28]),
        "a log never shows the whole token"
    );
    assert_eq!(token.source(""), format!("file:{text}"));
    assert_eq!(
        token.source("src/main.rs"),
        format!("file:{text}/src/main.rs")
    );
}

#[test]
fn a_folder_grant_reads_inside_it_and_nothing_outside() {
    let (dir, grants) = setup();
    let project = dir.path().join("project");
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::write(project.join("src/main.rs"), b"fn main() {}").unwrap();
    std::fs::write(dir.path().join("secret"), b"no").unwrap();
    let token = grants
        .mint(&project, Mode::Read, Scope::Folder, Origin::Picked, false)
        .unwrap();
    let read = |path: &str| grants.read_blocking(&token.source(path), FILE_LIMIT);
    assert_eq!(&*read("src/main.rs").unwrap(), b"fn main() {}");
    for outside in [
        "../secret",
        "src/../../secret",
        "/etc/hostname",
        "",
        "src",
        "src//main.rs",
        "./src/main.rs",
        "src/./main.rs",
        "src/main.rs/",
    ] {
        assert!(read(outside).is_err(), "{outside}");
    }
    assert!(
        grants
            .read_blocking(&token.source("src/main.rs"), 4)
            .is_err(),
        "over the limit"
    );
    assert!(read("src/missing.rs").is_err());
    #[cfg(unix)]
    {
        symlink(project.join("src/main.rs"), project.join("inner")).unwrap();
        symlink(dir.path().join("secret"), project.join("outer")).unwrap();
        symlink(dir.path(), project.join("up")).unwrap();
        assert_eq!(&*read("inner").unwrap(), b"fn main() {}");
        assert!(read("outer").is_err());
        assert!(read("up/secret").is_err());
    }
    assert!(
        grants.read_blocking(&token.source(""), FILE_LIMIT).is_err(),
        "a folder is not a file"
    );
    let stranger = GrantToken::random().unwrap();
    assert!(
        grants
            .read_blocking(&stranger.source("src/main.rs"), FILE_LIMIT)
            .is_err(),
        "a token never minted"
    );
    assert!(
        grants
            .read_blocking("file:not-a-token/src/main.rs", FILE_LIMIT)
            .is_err()
    );
    assert!(grants.revoke(token));
    assert!(!grants.revoke(token));
    assert!(read("src/main.rs").is_err(), "withdrawn");
}

#[test]
fn a_file_grant_is_that_file_alone() {
    let (dir, grants) = setup();
    std::fs::write(dir.path().join("notes.txt"), b"notes").unwrap();
    std::fs::write(dir.path().join("secret"), b"no").unwrap();
    assert!(
        grants
            .mint(dir.path(), Mode::Read, Scope::File, Origin::Dropped, false)
            .is_err(),
        "a folder is not a file"
    );
    assert!(
        grants
            .mint(
                &dir.path().join("notes.txt"),
                Mode::Read,
                Scope::Folder,
                Origin::Dropped,
                false
            )
            .is_err()
    );
    let token = grants
        .mint(
            &dir.path().join("notes.txt"),
            Mode::Read,
            Scope::File,
            Origin::Dropped,
            true,
        )
        .unwrap();
    let grant = grants.grant(token).unwrap();
    assert_eq!(
        (grant.mode, grant.scope, grant.origin, grant.kept),
        (Mode::Read, Scope::File, Origin::Dropped, true)
    );
    assert_eq!(
        &*grants.read_blocking(&token.source(""), FILE_LIMIT).unwrap(),
        b"notes"
    );
    assert!(
        grants
            .read_blocking(&token.source("secret"), FILE_LIMIT)
            .is_err()
    );
    assert!(
        grants
            .read_blocking(&token.source("../secret"), FILE_LIMIT)
            .is_err()
    );
    #[cfg(unix)]
    {
        std::fs::remove_file(dir.path().join("notes.txt")).unwrap();
        symlink(dir.path().join("secret"), dir.path().join("notes.txt")).unwrap();
        assert!(grants.read_blocking(&token.source(""), FILE_LIMIT).is_err());
    }
}

/// A kept grant comes back under its own token after a restart (a new table): checked again as a
/// mint is, kept, and never over a token in use.
#[test]
fn a_kept_grant_is_restored_under_its_own_token() {
    let (dir, grants) = setup();
    std::fs::write(dir.path().join("notes.txt"), b"notes").unwrap();
    let token = grants
        .mint(
            &dir.path().join("notes.txt"),
            Mode::ReadWrite,
            Scope::File,
            Origin::Picked,
            true,
        )
        .unwrap();
    let after = FileGrants::with_data_folder(dir.path().join("data/files"));
    assert!(
        after.read_blocking(&token.source(""), FILE_LIMIT).is_err(),
        "a new table knows no token"
    );
    after
        .restore(
            token,
            &dir.path().join("notes.txt"),
            Mode::ReadWrite,
            Scope::File,
            Origin::Picked,
        )
        .unwrap();
    assert_eq!(
        &*after.read_blocking(&token.source(""), FILE_LIMIT).unwrap(),
        b"notes"
    );
    let grant = after.grant(token).unwrap();
    assert_eq!(
        (grant.mode, grant.scope, grant.origin, grant.kept),
        (Mode::ReadWrite, Scope::File, Origin::Picked, true)
    );
    assert!(
        after
            .restore(
                token,
                &dir.path().join("notes.txt"),
                Mode::Read,
                Scope::File,
                Origin::Picked
            )
            .is_err(),
        "a token in use"
    );
    assert_eq!(
        after.grant(token).unwrap().mode,
        Mode::ReadWrite,
        "the grant in use is unchanged"
    );
    let other = GrantToken::random().unwrap();
    assert!(
        after
            .restore(
                other,
                &dir.path().join("gone.txt"),
                Mode::Read,
                Scope::File,
                Origin::Picked
            )
            .is_err(),
        "removed since"
    );
    assert!(
        after
            .restore(other, dir.path(), Mode::Read, Scope::File, Origin::Picked)
            .is_err(),
        "no longer a file"
    );
    assert!(
        after
            .restore(
                other,
                &dir.path().join("notes.txt"),
                Mode::Read,
                Scope::Folder,
                Origin::Picked
            )
            .is_err(),
        "not a folder"
    );
    assert!(after.grant(other).is_none());
}

#[test]
#[cfg(unix)]
fn a_granted_folder_replaced_by_a_link_is_no_longer_granted() {
    let (dir, grants) = setup();
    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("a.txt"), b"a").unwrap();
    std::fs::create_dir_all(dir.path().join("elsewhere")).unwrap();
    std::fs::write(dir.path().join("elsewhere/a.txt"), b"elsewhere").unwrap();
    let token = grants
        .mint(
            &project,
            Mode::ReadWrite,
            Scope::Folder,
            Origin::Picked,
            false,
        )
        .unwrap();
    std::fs::rename(&project, dir.path().join("moved")).unwrap();
    symlink(dir.path().join("elsewhere"), &project).unwrap();
    assert!(
        grants
            .read_blocking(&token.source("a.txt"), FILE_LIMIT)
            .is_err()
    );
    assert!(matches!(
        grants.save_blocking(&token.source("a.txt"), b"x", None),
        SaveOutcome::Refused(_)
    ));
    assert_eq!(
        std::fs::read(dir.path().join("elsewhere/a.txt")).unwrap(),
        b"elsewhere"
    );
}

#[test]
fn a_save_replaces_the_file_only_if_it_is_the_one_opened() {
    let (dir, grants) = setup();
    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    let token = grants
        .mint(
            &project,
            Mode::ReadWrite,
            Scope::Folder,
            Origin::Picked,
            false,
        )
        .unwrap();
    let source = token.source("a.txt");
    let save = |bytes: &[u8], expect: Option<u64>| grants.save_blocking(&source, bytes, expect);
    assert_eq!(
        save(b"one", None),
        SaveOutcome::Accepted {
            hash: content_hash(b"one")
        }
    );
    assert_eq!(std::fs::read(project.join("a.txt")).unwrap(), b"one");
    assert_eq!(save(b"again", None), SaveOutcome::Changed(EXISTS.into()));
    assert_eq!(
        save(b"two", Some(content_hash(b"one"))),
        SaveOutcome::Accepted {
            hash: content_hash(b"two")
        }
    );
    assert_eq!(
        save(b"stale", Some(content_hash(b"one"))),
        SaveOutcome::Changed(CHANGED.into())
    );
    std::fs::write(project.join("a.txt"), b"changed elsewhere").unwrap();
    assert_eq!(
        save(b"three", Some(content_hash(b"two"))),
        SaveOutcome::Changed(CHANGED.into())
    );
    assert_eq!(
        std::fs::read(project.join("a.txt")).unwrap(),
        b"changed elsewhere"
    );
    std::fs::remove_file(project.join("a.txt")).unwrap();
    assert_eq!(
        save(b"four", Some(content_hash(b"changed elsewhere"))),
        SaveOutcome::Changed(REMOVED.into())
    );
    assert!(!project.join("a.txt").exists());
    assert_eq!(
        save(b"", None),
        SaveOutcome::Accepted {
            hash: content_hash(b"")
        }
    );
    assert_eq!(
        save(b"five", Some(content_hash(b""))),
        SaveOutcome::Accepted {
            hash: content_hash(b"five")
        }
    );
    assert!(
        hidden(&project).is_empty(),
        "no temporary file left: {:?}",
        hidden(&project)
    );
    let read = grants.read_blocking(&source, FILE_LIMIT).unwrap();
    assert_eq!(content_hash(&read), content_hash(b"five"));
}

#[test]
#[cfg(unix)]
fn a_save_keeps_the_files_permissions_and_its_links() {
    let (dir, grants) = setup();
    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("real.txt"), b"real").unwrap();
    std::fs::set_permissions(
        project.join("real.txt"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    symlink(project.join("real.txt"), project.join("alias")).unwrap();
    let token = grants
        .mint(
            &project,
            Mode::ReadWrite,
            Scope::Folder,
            Origin::Picked,
            false,
        )
        .unwrap();
    let saved = grants.save_blocking(
        &token.source("alias"),
        b"through the link",
        Some(content_hash(b"real")),
    );
    assert_eq!(
        saved,
        SaveOutcome::Accepted {
            hash: content_hash(b"through the link")
        }
    );
    assert_eq!(
        std::fs::read(project.join("real.txt")).unwrap(),
        b"through the link"
    );
    assert!(
        std::fs::symlink_metadata(project.join("alias"))
            .unwrap()
            .file_type()
            .is_symlink(),
        "the link stays a link"
    );
    let mode = std::fs::metadata(project.join("real.txt"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
    assert!(hidden(&project).is_empty());
}

#[test]
fn saves_outside_the_grant_or_its_mode_are_refused() {
    let (dir, grants) = setup();
    let project = dir.path().join("project");
    std::fs::create_dir_all(project.join("folder")).unwrap();
    std::fs::write(project.join("a.txt"), b"a").unwrap();
    std::fs::write(dir.path().join("secret"), b"no").unwrap();
    let reading = grants
        .mint(&project, Mode::Read, Scope::Folder, Origin::Picked, false)
        .unwrap();
    assert!(matches!(
        grants.save_blocking(&reading.source("a.txt"), b"x", Some(content_hash(b"a"))),
        SaveOutcome::Refused(_)
    ));
    let writing = grants
        .mint(
            &project,
            Mode::ReadWrite,
            Scope::Folder,
            Origin::Picked,
            false,
        )
        .unwrap();
    let save = |path: &str, bytes: &[u8], expect: Option<u64>| {
        grants.save_blocking(&writing.source(path), bytes, expect)
    };
    for outside in [
        "../secret",
        "../new",
        "/tmp/new",
        "",
        "a.txt/",
    ] {
        assert!(
            matches!(save(outside, b"x", None), SaveOutcome::Refused(_)),
            "{outside}"
        );
    }
    assert!(
        matches!(save("folder", b"x", Some(0)), SaveOutcome::Refused(_)),
        "a folder is not a file"
    );
    #[cfg(unix)]
    {
        symlink(dir.path().join("secret"), project.join("outer")).unwrap();
        symlink(dir.path(), project.join("up")).unwrap();
        assert!(matches!(
            save("outer", b"x", Some(content_hash(b"no"))),
            SaveOutcome::Refused(_)
        ));
        assert!(matches!(
            save("up/new", b"x", None),
            SaveOutcome::Refused(_)
        ));
        assert_eq!(std::fs::read(dir.path().join("secret")).unwrap(), b"no");
        assert!(!dir.path().join("new").exists());
    }
    let large = vec![0u8; usize::try_from(FILE_LIMIT).unwrap() + 1];
    assert!(matches!(
        save("large.bin", &large, None),
        SaveOutcome::Refused(_)
    ));
    assert!(!project.join("large.bin").exists());
    assert!(matches!(
        grants.save_blocking("file:0123/a.txt", b"x", None),
        SaveOutcome::Refused(_)
    ));
    assert!(matches!(
        grants.save_blocking("/etc/hostname", b"x", None),
        SaveOutcome::Refused(_)
    ));
    let file = grants
        .mint(
            &project.join("a.txt"),
            Mode::ReadWrite,
            Scope::File,
            Origin::Dropped,
            false,
        )
        .unwrap();
    assert_eq!(
        grants.save_blocking(&file.source(""), b"b", Some(content_hash(b"a"))),
        SaveOutcome::Accepted {
            hash: content_hash(b"b")
        }
    );
    assert!(matches!(
        grants.save_blocking(&file.source("x"), b"x", None),
        SaveOutcome::Refused(_)
    ));
    assert!(hidden(&project).is_empty());
}

/// A picked read-write folder grant makes the folders a new file needs, one plain component at a
/// time and only inside itself: `..` is refused, a link planted as a parent is refused and
/// nothing is made where it points, a read-only grant makes nothing, a file grant has no path
/// inside it, and Lince's data folder still needs the folder to exist.
#[test]
fn a_read_write_folder_grant_makes_the_folders_a_new_file_needs_and_only_inside_itself() {
    let (dir, grants) = setup();
    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    let writing = grants
        .mint(&project, Mode::ReadWrite, Scope::Folder, Origin::Picked, false)
        .unwrap();
    let save = |path: &str| grants.save_blocking(&writing.source(path), b"x", None);

    assert_eq!(
        save("src/filters/mod.rs"),
        SaveOutcome::Accepted {
            hash: content_hash(b"x")
        }
    );
    assert_eq!(std::fs::read(project.join("src/filters/mod.rs")).unwrap(), b"x");
    assert!(matches!(save(".lince/origin.json"), SaveOutcome::Accepted { .. }));
    assert!(matches!(save("src/../../escape/new.txt"), SaveOutcome::Refused(_)));
    assert!(matches!(save("../escape/new.txt"), SaveOutcome::Refused(_)));
    assert!(!dir.path().join("escape").exists(), "nothing was made outside");
    // A file where a folder of the path would be is not replaced.
    assert!(matches!(save("src/filters/mod.rs/deeper.rs"), SaveOutcome::Refused(_)));

    #[cfg(unix)]
    {
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        symlink(&outside, project.join("planted")).unwrap();
        assert!(matches!(save("planted/new/file.rs"), SaveOutcome::Refused(_)));
        assert!(matches!(save("planted/file.rs"), SaveOutcome::Refused(_)));
        assert_eq!(
            std::fs::read_dir(&outside).unwrap().count(),
            0,
            "nothing was made where the link points"
        );
    }

    let reading = grants
        .mint(&project, Mode::Read, Scope::Folder, Origin::Picked, false)
        .unwrap();
    assert!(matches!(
        grants.save_blocking(&reading.source("read/only/new.txt"), b"x", None),
        SaveOutcome::Refused(_)
    ));
    assert!(!project.join("read").exists(), "a read-only grant makes nothing");

    std::fs::write(project.join("one.txt"), b"a").unwrap();
    let file = grants
        .mint(
            &project.join("one.txt"),
            Mode::ReadWrite,
            Scope::File,
            Origin::Picked,
            false,
        )
        .unwrap();
    assert!(matches!(
        grants.save_blocking(&file.source("nested/new.txt"), b"x", None),
        SaveOutcome::Refused(_)
    ));
    assert!(!project.join("nested").exists(), "a file grant is unchanged");
    assert!(matches!(
        grants.save_blocking("files/notes/today.md", b"x", None),
        SaveOutcome::Refused(_)
    ));
}

#[test]
fn two_saves_based_on_the_same_bytes_cannot_both_win() {
    let (dir, grants) = setup();
    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("a.txt"), b"base").unwrap();
    let token = grants
        .mint(
            &project,
            Mode::ReadWrite,
            Scope::Folder,
            Origin::Picked,
            false,
        )
        .unwrap();
    for round in 0..20 {
        let base = std::fs::read(project.join("a.txt")).unwrap();
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let outcomes: Vec<(Vec<u8>, SaveOutcome)> = (0..2)
            .map(|writer| {
                let (grants, source, barrier, base) = (
                    grants.clone(),
                    token.source("a.txt"),
                    barrier.clone(),
                    base.clone(),
                );
                std::thread::spawn(move || {
                    let bytes = format!("round {round} writer {writer}").into_bytes();
                    barrier.wait();
                    let outcome = grants.save_blocking(&source, &bytes, Some(content_hash(&base)));
                    (bytes, outcome)
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|writer| writer.join().unwrap())
            .collect();
        let won: Vec<&Vec<u8>> = outcomes
            .iter()
            .filter(|(_, o)| matches!(o, SaveOutcome::Accepted { .. }))
            .map(|(b, _)| b)
            .collect();
        assert_eq!(won.len(), 1, "round {round}: {outcomes:?}");
        assert!(
            outcomes
                .iter()
                .any(|(_, o)| *o == SaveOutcome::Changed(CHANGED.into())),
            "round {round}: {outcomes:?}"
        );
        assert_eq!(&std::fs::read(project.join("a.txt")).unwrap(), won[0]);
    }
    assert!(hidden(&project).is_empty());
}

#[test]
fn lince_s_data_folder_is_a_standing_grant() {
    let dir = tempfile::tempdir().unwrap();
    let grants = FileGrants::with_data_folder(dir.path().join("data/files"));
    assert!(grants.read_blocking("files/today.md", FILE_LIMIT).is_err());
    assert!(matches!(
        grants.save_blocking("files/notes/today.md", b"x", None),
        SaveOutcome::Refused(_)
    ));
    assert_eq!(
        grants.save_blocking("files/today.md", b"today", None),
        SaveOutcome::Accepted {
            hash: content_hash(b"today")
        }
    );
    assert_eq!(
        &*grants.read_blocking("files/today.md", FILE_LIMIT).unwrap(),
        b"today"
    );
    std::fs::write(dir.path().join("data/secret"), b"no").unwrap();
    assert!(grants.read_blocking("files/../secret", FILE_LIMIT).is_err());
    assert!(matches!(
        grants.save_blocking("files/../secret", b"x", None),
        SaveOutcome::Refused(_)
    ));
    assert!(
        is_file_source("files/today.md")
            && is_file_source("file:00")
            && !is_file_source("asset:r/d")
            && !is_file_source("https://x")
    );
}

/// Through the Engine: `fetch_bytes` opens `file:` sources under the same check, and both open
/// and save are the local interface's alone.
#[tokio::test]
async fn the_engine_opens_and_saves_through_grants_for_the_local_interface_only() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = crate::Engine::open_memory().await.unwrap();
    engine.file_grants = FileGrants::with_data_folder(dir.path().join("files"));
    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("a.txt"), b"a").unwrap();
    let token = engine
        .file_grants
        .mint(
            &project,
            Mode::ReadWrite,
            Scope::Folder,
            Origin::Picked,
            false,
        )
        .unwrap();
    let source = token.source("a.txt");
    assert_eq!(
        &*engine.fetch_bytes(None, &source, 1024).await.unwrap(),
        b"a"
    );
    assert!(
        engine.fetch_bytes(None, &source, 0).await.is_err(),
        "never more than asked"
    );
    assert!(
        engine
            .fetch_bytes(Some("remote-person"), &source, 1024)
            .await
            .is_err()
    );
    let bytes: Arc<[u8]> = Arc::from(&b"b"[..]);
    assert!(matches!(
        engine
            .save_file(
                Some("remote-person"),
                &source,
                bytes.clone(),
                Some(content_hash(b"a"))
            )
            .await,
        SaveOutcome::Refused(_)
    ));
    assert_eq!(
        engine
            .save_file(None, &source, bytes, Some(content_hash(b"a")))
            .await,
        SaveOutcome::Accepted {
            hash: content_hash(b"b")
        }
    );
    assert_eq!(
        &*engine.fetch_bytes(None, &source, 1024).await.unwrap(),
        b"b"
    );
    assert!(matches!(
        engine
            .save_file(None, "https://example.com/a", Arc::from(&b"x"[..]), None)
            .await,
        SaveOutcome::Refused(_)
    ));
}

/// A create-only grant (`Mode::Create`, the picker's name field): its one new file is made by its
/// first save, exclusively; reading it before answers not found; then it is read-write for that
/// file, and the Program hears it.
#[test]
fn a_create_grant_makes_its_one_file_by_its_first_save() {
    let (dir, grants) = setup();
    let heard = Arc::new(Mutex::new(Vec::new()));
    let h2 = heard.clone();
    grants.set_on_created(move |token| h2.lock().unwrap().push(token));
    let path = dir.path().join("notes.md");
    let token = grants
        .mint(&path, Mode::Create, Scope::File, Origin::Picked, false)
        .unwrap();
    let source = token.source("");
    let err = grants
        .read_blocking(&source, FILE_LIMIT)
        .unwrap_err()
        .to_string();
    assert!(err.contains(NOT_FOUND), "{err}");
    assert!(!path.exists(), "nothing made before its save");
    assert!(
        matches!(
            grants.save_blocking(&source, b"a draft", Some(1)),
            SaveOutcome::Refused(_)
        ),
        "it opened nothing"
    );
    let SaveOutcome::Accepted { hash } = grants.save_blocking(&source, b"a draft", None) else {
        panic!("made")
    };
    assert_eq!(std::fs::read(&path).unwrap(), b"a draft");
    assert_eq!(
        grants.grant(token).map(|g| g.mode),
        Some(Mode::ReadWrite),
        "read-write for its file now"
    );
    assert_eq!(*heard.lock().unwrap(), [token], "the Program hears it once");
    assert_eq!(
        &*grants.read_blocking(&source, FILE_LIMIT).unwrap(),
        b"a draft"
    );
    assert!(matches!(
        grants.save_blocking(&source, b"the next draft", Some(hash)),
        SaveOutcome::Accepted { .. }
    ));
    assert_eq!(heard.lock().unwrap().len(), 1);
    assert!(hidden(dir.path()).is_empty(), "no temporary file left");
}

/// The exclusive create fails if a file appeared at the name since the grant was made, and leaves
/// that file as it is; a link that appeared there is not followed.
#[test]
fn the_exclusive_create_fails_if_the_file_appeared_meanwhile() {
    let (dir, grants) = setup();
    let path = dir.path().join("report.txt");
    let token = grants
        .mint(&path, Mode::Create, Scope::File, Origin::Picked, false)
        .unwrap();
    std::fs::write(&path, b"someone else's").unwrap();
    assert!(matches!(
        grants.save_blocking(&token.source(""), b"mine", None),
        SaveOutcome::Changed(_)
    ));
    assert_eq!(std::fs::read(&path).unwrap(), b"someone else's");
    assert_eq!(
        grants.grant(token).map(|g| g.mode),
        Some(Mode::Create),
        "still to create"
    );
    #[cfg(unix)]
    {
        let outside = dir.path().join("outside.txt");
        let linked = dir.path().join("linked.txt");
        let token = grants
            .mint(&linked, Mode::Create, Scope::File, Origin::Picked, false)
            .unwrap();
        symlink(&outside, &linked).unwrap();
        assert!(matches!(
            grants.save_blocking(&token.source(""), b"mine", None),
            SaveOutcome::Changed(_)
        ));
        assert!(!outside.exists(), "the link was not followed");
    }
}

/// A create-only grant makes nothing but its one name: no `.` or `..`, no name that tidying the
/// path would change, nothing where something (a link included) already is, and no path inside it.
#[test]
fn a_create_grant_makes_nothing_but_its_one_name() {
    let (dir, grants) = setup();
    let d = dir.path().display().to_string();
    for bad in [
        format!("{d}/.."),
        format!("{d}/."),
        format!("{d}/"),
        format!("{d}/new.txt/."),
    ] {
        assert!(
            grants
                .mint(
                    Path::new(&bad),
                    Mode::Create,
                    Scope::File,
                    Origin::Picked,
                    false
                )
                .is_err(),
            "{bad}"
        );
    }
    assert!(
        grants
            .mint(
                &dir.path().join("missing/new.txt"),
                Mode::Create,
                Scope::File,
                Origin::Picked,
                false
            )
            .is_err(),
        "its folder must exist"
    );
    assert!(
        grants
            .mint(
                &dir.path().join("new.txt"),
                Mode::Create,
                Scope::Folder,
                Origin::Picked,
                false
            )
            .is_err(),
        "one file"
    );
    std::fs::write(dir.path().join("taken.txt"), b"x").unwrap();
    assert!(
        grants
            .mint(
                &dir.path().join("taken.txt"),
                Mode::Create,
                Scope::File,
                Origin::Picked,
                false
            )
            .is_err()
    );
    #[cfg(unix)]
    {
        symlink(dir.path().join("nowhere"), dir.path().join("dangling")).unwrap();
        assert!(
            grants
                .mint(
                    &dir.path().join("dangling"),
                    Mode::Create,
                    Scope::File,
                    Origin::Picked,
                    false
                )
                .is_err(),
            "not even a dangling link"
        );
    }
    let token = grants
        .mint(
            &dir.path().join("one.txt"),
            Mode::Create,
            Scope::File,
            Origin::Picked,
            false,
        )
        .unwrap();
    assert!(matches!(
        grants.save_blocking(&token.source("other.txt"), b"x", None),
        SaveOutcome::Refused(_)
    ));
    assert!(matches!(
        grants.save_blocking(&token.source("../escape.txt"), b"x", None),
        SaveOutcome::Refused(_)
    ));
    assert!(!dir.path().join("other.txt").exists() && !dir.path().join("one.txt").exists());
}

/// Kept create-only grants across a restart: still to create, one restores as it was; once its
/// save made the file, it restores as read-write (the record the Program keeps when it hears the
/// creation), while a record still saying "create" is refused, its name no longer free.
#[test]
fn kept_create_grants_restore_across_a_restart() {
    let (dir, grants) = setup();
    let path = dir.path().join("kept.md");
    let token = grants
        .mint(&path, Mode::Create, Scope::File, Origin::Picked, true)
        .unwrap();
    let canonical = grants.grant(token).unwrap().path;
    let after = FileGrants::with_data_folder(dir.path().join("data/files"));
    after
        .restore(token, &canonical, Mode::Create, Scope::File, Origin::Picked)
        .unwrap();
    assert!(
        after
            .read_blocking(&token.source(""), FILE_LIMIT)
            .unwrap_err()
            .to_string()
            .contains(NOT_FOUND)
    );
    let heard = Arc::new(Mutex::new(None));
    let h2 = heard.clone();
    after.set_on_created(move |t| *h2.lock().unwrap() = Some(t));
    assert!(matches!(
        after.save_blocking(&token.source(""), b"made", None),
        SaveOutcome::Accepted { .. }
    ));
    assert_eq!(*heard.lock().unwrap(), Some(token));
    let again = FileGrants::with_data_folder(dir.path().join("data/files"));
    assert!(
        again
            .restore(token, &canonical, Mode::Create, Scope::File, Origin::Picked)
            .is_err()
    );
    again
        .restore(
            token,
            &canonical,
            Mode::ReadWrite,
            Scope::File,
            Origin::Picked,
        )
        .unwrap();
    assert_eq!(
        &*again.read_blocking(&token.source(""), FILE_LIMIT).unwrap(),
        b"made"
    );
}
