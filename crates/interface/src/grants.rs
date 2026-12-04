//! File grants by gesture (stage DS-42, `05u` #40): what the user chose in the interface's own
//! picker becomes a grant the Program mints and answers; no component names a path.
//!
//! The Stage records each honoured choice (`Stage::take_file_gestures`); the Program's Stage
//! extension takes them after the turn that recorded them and hands them here, because minting
//! reads the file system (`engine::file_grants::FileGrants::mint` canonicalises and checks the
//! path) and the Stage thread never waits on a file. This thread mints each path — the gesture's
//! mode and scope for a picked file, reading only for a dropped one — and answers through the
//! extension (`Adder::granted`, `Adder::refused`), which calls `Stage::file_granted` or
//! `file_refused` on the Stage thread; Content hears them in order. A gesture made before the
//! Cell opens waits here for its grants. The thread sleeps until asked.
//!
//! A pinned requester that asked to keep its grant keeps it across restarts (P-39): the grant is
//! stored in [`KEPT_FILE`] in the data directory, never in the saved scene, and put back under its
//! own token when the Cell opens again, while its requester is still a pinned placement.

use std::collections::HashSet;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use engine::file_grants::{FileGrants, GrantToken, Mode, Origin, Scope};
use lince_scene::Pid;
use lince_stage::shell::files::{FileGesture, FileOrigin};
use lince_wire::files::{FileGrant, FileMode, FileScope};

use crate::adding::Adder;

enum Msg {
    /// The engine's grants, once the Cell is open.
    Engine(FileGrants),
    Gestures(Vec<Asked>),
    /// A create-only grant's file was made (the engine's first save through it).
    Created(GrantToken),
}

/// A gesture to mint, with its requester's persistent id when the grant is to be kept (P-39).
#[derive(Clone, Debug)]
pub struct Asked {
    pub gesture: FileGesture,
    /// Where the kept grant is stored against; `None` (an unsaved requester): kept for this run
    /// only.
    pub requester: Option<Pid>,
}

/// The way to the grants thread.
#[derive(Clone, Debug)]
pub struct Grants {
    tx: mpsc::Sender<Msg>,
}

impl std::fmt::Debug for Msg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Msg::Engine(_) => f.write_str("Engine"),
            Msg::Gestures(g) => write!(f, "Gestures({})", g.len()),
            Msg::Created(_) => f.write_str("Created"),
        }
    }
}

/// The display name of a granted path: its own name, none of the folders above it.
fn display_name(path: &Path) -> Box<str> {
    path.file_name().map_or_else(
        || path.to_string_lossy().into(),
        |n| n.to_string_lossy().into(),
    )
}

/// Mints one gesture's grants, each with its token: every path, or the reason the first one
/// failed. A picked path takes the gesture's mode and scope; a dropped one is granted for reading
/// only, as the file or the folder it is.
pub fn mint(
    grants: &FileGrants,
    g: &FileGesture,
) -> Result<Vec<(GrantToken, FileGrant)>, Box<str>> {
    let (mode, origin) = match g.origin {
        FileOrigin::Picked => (g.mode, Origin::Picked),
        FileOrigin::Dropped => (FileMode::Read, Origin::Dropped),
    };
    let engine_mode = match mode {
        FileMode::Read => Mode::Read,
        FileMode::ReadWrite => Mode::ReadWrite,
        FileMode::Create => Mode::Create,
    };
    if g.paths.is_empty() {
        return Err("Nothing was chosen".into());
    }
    g.paths
        .iter()
        .map(|p| {
            let scope = match g.origin {
                FileOrigin::Picked => g.scope,
                FileOrigin::Dropped if p.is_dir() => FileScope::Folder,
                FileOrigin::Dropped => FileScope::File,
            };
            let engine_scope = match scope {
                FileScope::File => Scope::File,
                FileScope::Folder => Scope::Folder,
            };
            let token = grants
                .mint(p, engine_mode, engine_scope, origin, g.kept)
                .map_err(|e| Box::<str>::from(e.to_string()))?;
            Ok((
                token,
                FileGrant {
                    source: token.source("").into(),
                    name: display_name(p),
                    mode,
                    scope,
                },
            ))
        })
        .collect()
}

/// The kept grants' file in the data directory (P-39). Never part of the saved scene: a custom
/// Castle copies its items' settings, and no path may leave this machine with one.
pub const KEPT_FILE: &str = "file-grants.kept";
/// The most grants kept; past it the oldest are let go (not restored after the next restart).
const MAX_KEPT: usize = 256;

/// A grant kept across restarts: its token, the placement that asked for it, and the grant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    pub token: GrantToken,
    pub requester: Pid,
    /// Canonical when it was granted.
    pub path: PathBuf,
    pub mode: Mode,
    pub scope: Scope,
    pub origin: Origin,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

/// The kept grants as the file holds them: a JSON list, the path as its bytes in hexadecimal (a
/// path need not be UTF-8), the requester's id as 32 hexadecimal digits.
pub fn encode(kept: &[Kept]) -> Vec<u8> {
    let rows: Vec<serde_json::Value> = kept
        .iter()
        .map(|k| {
            serde_json::json!({
                "token": k.token.to_string(),
                "requester": format!("{:032x}", k.requester.0),
                "path": hex(k.path.as_os_str().as_bytes()),
                "mode": match k.mode { Mode::Read => "read", Mode::ReadWrite => "read-write", Mode::Create => "create" },
                "scope": match k.scope { Scope::File => "file", Scope::Folder => "folder" },
                "origin": match k.origin { Origin::Picked => "picked", Origin::Dropped => "dropped" },
            })
        })
        .collect();
    serde_json::to_vec_pretty(&rows).unwrap_or_default()
}

/// The kept grants of a file's bytes; a record that does not read whole is left out.
pub fn decode(bytes: &[u8]) -> Vec<Kept> {
    let Ok(serde_json::Value::Array(rows)) = serde_json::from_slice::<serde_json::Value>(bytes)
    else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|r| {
            let field = |k: &str| r.get(k).and_then(serde_json::Value::as_str);
            Some(Kept {
                token: GrantToken::parse(field("token")?)?,
                requester: Pid(u128::from_str_radix(
                    field("requester").filter(|t| t.len() == 32)?,
                    16,
                )
                .ok()?),
                path: PathBuf::from(std::ffi::OsStr::from_bytes(&unhex(field("path")?)?)),
                mode: match field("mode")? {
                    "read" => Mode::Read,
                    "read-write" => Mode::ReadWrite,
                    "create" => Mode::Create,
                    _ => return None,
                },
                scope: match field("scope")? {
                    "file" => Scope::File,
                    "folder" => Scope::Folder,
                    _ => return None,
                },
                origin: match field("origin")? {
                    "picked" => Origin::Picked,
                    "dropped" => Origin::Dropped,
                    _ => return None,
                },
            })
        })
        .filter(|k| !k.requester.is_nil() && k.path.is_absolute())
        .collect()
}

/// Where the kept grants are stored.
#[derive(Clone, Debug)]
pub struct KeptStore {
    file: PathBuf,
}

impl KeptStore {
    /// The store of the data directory `data`.
    pub fn new(data: &Path) -> KeptStore {
        KeptStore {
            file: data.join(KEPT_FILE),
        }
    }

    /// What is stored; nothing when there is no file or it does not read.
    pub fn load(&self) -> Vec<Kept> {
        std::fs::read(&self.file)
            .map(|b| decode(&b))
            .unwrap_or_default()
    }

    /// Replaces what is stored, whole: written beside, flushed, renamed over, the folder flushed.
    pub fn save(&self, kept: &[Kept]) -> io::Result<()> {
        let dir = self
            .file
            .parent()
            .ok_or_else(|| io::Error::other("the kept grants' file has no folder"))?;
        std::fs::create_dir_all(dir)?;
        let tmp = self.file.with_extension("kept.tmp");
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&encode(kept))?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, &self.file)?;
        std::fs::File::open(dir)?.sync_all()
    }
}

/// What the grants thread keeps across restarts: where, and which requesters may keep a grant
/// (the placements pinned in the saved scene the program started from).
#[derive(Clone, Debug)]
pub struct Keeping {
    pub store: KeptStore,
    pub pinned: HashSet<Pid>,
}

/// Puts back the kept grants whose requester is still pinned, under their own tokens; returns
/// those that came back (a file removed since, or no longer what its scope says, is let go).
pub fn restore(grants: &FileGrants, kept: Vec<Kept>, pinned: &HashSet<Pid>) -> Vec<Kept> {
    kept.into_iter()
        .filter(|k| {
            pinned.contains(&k.requester)
                && grants
                    .restore(k.token, &k.path, k.mode, k.scope, k.origin)
                    .is_ok()
        })
        .collect()
}

/// The thread's grants: what is restored at the Cell's opening and added by kept gestures.
struct KeptGrants {
    keeping: Keeping,
    kept: Vec<Kept>,
}

impl KeptGrants {
    /// The engine's table is new (the Cell opened): put back what may come back; store again if
    /// anything was let go.
    fn opened(&mut self, grants: &FileGrants) {
        let stored = self.keeping.store.load();
        let n = stored.len();
        self.kept = restore(grants, stored, &self.keeping.pinned);
        if self.kept.len() != n
            && let Err(e) = self.keeping.store.save(&self.kept)
        {
            eprintln!("lince-interface: the kept file grants could not be stored: {e}");
        }
    }

    /// A kept create-only grant's file was made: the engine's grant is read-write for that file
    /// from now on, and so is the kept record, so the next start restores it (a "create" grant is
    /// refused once its file exists).
    fn created(&mut self, token: GrantToken) {
        let Some(k) = self
            .kept
            .iter_mut()
            .find(|k| k.token == token && k.mode == Mode::Create)
        else {
            return;
        };
        k.mode = Mode::ReadWrite;
        if let Err(e) = self.keeping.store.save(&self.kept) {
            eprintln!("lince-interface: the kept file grants could not be stored: {e}");
        }
    }

    /// Grants minted for a pinned requester that asked to keep them.
    fn add(&mut self, grants: &FileGrants, requester: Pid, minted: &[(GrantToken, FileGrant)]) {
        for (token, _) in minted {
            if let Some(g) = grants.grant(*token) {
                self.kept.push(Kept {
                    token: *token,
                    requester,
                    path: g.path,
                    mode: g.mode,
                    scope: g.scope,
                    origin: g.origin,
                });
            }
        }
        if self.kept.len() > MAX_KEPT {
            let over = self.kept.len() - MAX_KEPT;
            self.kept.drain(..over);
        }
        if let Err(e) = self.keeping.store.save(&self.kept) {
            eprintln!("lince-interface: the kept file grants could not be stored: {e}");
        }
    }
}

impl Grants {
    /// Starts the thread; it answers through `adder`. `start` runs first on it (its priority).
    /// With `keeping`, kept grants are stored and put back when the Cell opens (P-39).
    pub fn spawn(
        adder: Adder,
        start: Box<dyn FnOnce() + Send>,
        keeping: Option<Keeping>,
    ) -> io::Result<Grants> {
        let (tx, rx) = mpsc::channel::<Msg>();
        let own = tx.clone();
        std::thread::Builder::new()
            .name("file-grants".into())
            .spawn(move || {
                start();
                let mut engine: Option<FileGrants> = None;
                let mut kept = keeping.map(|keeping| KeptGrants {
                    keeping,
                    kept: Vec::new(),
                });
                let mut waiting: Vec<Asked> = Vec::new();
                while let Ok(msg) = rx.recv() {
                    match msg {
                        Msg::Engine(g) => {
                            if let Some(k) = kept.as_mut() {
                                k.opened(&g);
                                let own = own.clone();
                                g.set_on_created(move |token| {
                                    let _ = own.send(Msg::Created(token));
                                });
                            }
                            engine = Some(g);
                        }
                        Msg::Gestures(gs) => waiting.extend(gs),
                        Msg::Created(token) => {
                            if let Some(k) = kept.as_mut() {
                                k.created(token);
                            }
                        }
                    }
                    let Some(grants) = engine.as_ref() else {
                        continue;
                    };
                    for a in waiting.drain(..) {
                        let g = &a.gesture;
                        match mint(grants, g) {
                            Ok(list) => {
                                if g.kept
                                    && let (Some(k), Some(requester)) = (kept.as_mut(), a.requester)
                                {
                                    k.add(grants, requester, &list);
                                }
                                adder.granted(
                                    g.requester,
                                    list.into_iter().map(|(_, grant)| grant).collect(),
                                )
                            }
                            Err(reason) => adder.refused(g.requester, reason),
                        };
                    }
                }
            })?;
        Ok(Grants { tx })
    }

    /// The engine's grants: the Cell is open.
    pub fn engine_ready(&self, grants: FileGrants) {
        let _ = self.tx.send(Msg::Engine(grants));
    }

    /// Gestures the Stage recorded, each with its requester's persistent id when its grant is to
    /// be kept.
    pub fn gestures(&self, gestures: Vec<Asked>) {
        if !gestures.is_empty() {
            let _ = self.tx.send(Msg::Gestures(gestures));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn gesture(
        paths: Vec<PathBuf>,
        mode: FileMode,
        scope: FileScope,
        origin: FileOrigin,
    ) -> FileGesture {
        FileGesture {
            requester: 7,
            name: "Code editor".into(),
            paths,
            mode,
            scope,
            origin,
            kept: false,
        }
    }

    #[test]
    fn picked_files_are_minted_with_their_mode_and_drops_read_only() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("notes.md");
        std::fs::write(&file, b"# notes").unwrap();
        let grants = FileGrants::default();
        let picked: Vec<FileGrant> = mint(
            &grants,
            &gesture(
                vec![file.clone()],
                FileMode::ReadWrite,
                FileScope::File,
                FileOrigin::Picked,
            ),
        )
        .expect("minted")
        .into_iter()
        .map(|(_, g)| g)
        .collect();
        assert_eq!(picked.len(), 1);
        assert_eq!(
            (&*picked[0].name, picked[0].mode, picked[0].scope),
            ("notes.md", FileMode::ReadWrite, FileScope::File)
        );
        assert!(
            picked[0].source.starts_with("file:"),
            "{}",
            picked[0].source
        );
        assert!(
            !picked[0].source.contains("notes"),
            "a source says nothing of where the file is"
        );
        let dropped: Vec<FileGrant> = mint(
            &grants,
            &gesture(
                vec![file.clone(), dir.path().to_path_buf()],
                FileMode::ReadWrite,
                FileScope::File,
                FileOrigin::Dropped,
            ),
        )
        .expect("minted")
        .into_iter()
        .map(|(_, g)| g)
        .collect();
        assert_eq!(
            dropped
                .iter()
                .map(|g| (g.mode, g.scope))
                .collect::<Vec<_>>(),
            [
                (FileMode::Read, FileScope::File),
                (FileMode::Read, FileScope::Folder)
            ],
            "a drop is not consent to overwrite"
        );
        assert!(
            mint(
                &grants,
                &gesture(
                    vec![dir.path().to_path_buf()],
                    FileMode::Read,
                    FileScope::File,
                    FileOrigin::Picked
                )
            )
            .is_err()
        );
        assert!(
            mint(
                &grants,
                &gesture(
                    vec![dir.path().join("gone")],
                    FileMode::Read,
                    FileScope::File,
                    FileOrigin::Picked
                )
            )
            .is_err()
        );
        assert!(
            mint(
                &grants,
                &gesture(
                    Vec::new(),
                    FileMode::Read,
                    FileScope::File,
                    FileOrigin::Picked
                )
            )
            .is_err()
        );
        let folder = mint(
            &grants,
            &gesture(
                vec![dir.path().to_path_buf()],
                FileMode::Read,
                FileScope::Folder,
                FileOrigin::Picked,
            ),
        )
        .expect("minted");
        assert_eq!(&*folder[0].1.name, &*display_name(dir.path()));
    }

    /// The kept grants' file reads back what was written, a path that is not UTF-8 included, and
    /// leaves out a record that does not read whole.
    #[test]
    fn kept_grants_are_stored_and_read_back() {
        let dir = tempfile::tempdir().expect("temp dir");
        let store = KeptStore::new(dir.path());
        assert!(store.load().is_empty(), "no file: nothing kept");
        let token = GrantToken::parse("00112233445566778899aabbccddeeff").expect("a token");
        let odd = PathBuf::from(std::ffi::OsStr::from_bytes(b"/tmp/caf\xe9 notes.md"));
        let kept = vec![
            Kept {
                token,
                requester: Pid::generate(),
                path: PathBuf::from("/home/someone/notes.md"),
                mode: Mode::ReadWrite,
                scope: Scope::File,
                origin: Origin::Picked,
            },
            Kept {
                token,
                requester: Pid::generate(),
                path: odd,
                mode: Mode::Read,
                scope: Scope::Folder,
                origin: Origin::Dropped,
            },
        ];
        store.save(&kept).expect("stored");
        assert_eq!(store.load(), kept);
        let mut rows: serde_json::Value = serde_json::from_slice(&encode(&kept)).expect("JSON");
        rows[0]["mode"] = "write".into();
        rows[1]["token"] = "not a token".into();
        assert!(
            decode(&serde_json::to_vec(&rows).expect("JSON")).is_empty(),
            "damaged records are left out"
        );
        assert!(decode(b"{ not json").is_empty());
        assert!(
            !String::from_utf8_lossy(&encode(&kept)).contains("notes"),
            "the file holds no path as text"
        );
    }

    /// When the Cell opens, the kept grants of requesters still pinned come back under their own
    /// tokens; one whose requester is no longer pinned, or whose file went, does not.
    /// A kept create-only grant is kept read-write once its file is made (what the engine's
    /// `set_on_created` reports after its first save, which the engine's own test covers), so a
    /// restart restores it with the file; another kept record stays as it was.
    #[test]
    fn a_kept_create_grant_is_kept_read_write_once_its_file_is_made() {
        let dir = tempfile::tempdir().expect("temp dir");
        let grants = FileGrants::with_data_folder(dir.path().join("data/files"));
        let requester = Pid::generate();
        let file = dir.path().join("made.md");
        let token = grants
            .mint(&file, Mode::Create, Scope::File, Origin::Picked, true)
            .expect("a create grant");
        let path = grants.grant(token).expect("minted").path;
        let other = Kept {
            token: GrantToken::parse("00112233445566778899aabbccddeeff").expect("a token"),
            requester,
            path: dir.path().join("other.md"),
            mode: Mode::Read,
            scope: Scope::File,
            origin: Origin::Picked,
        };
        let made = Kept {
            token,
            requester,
            path,
            mode: Mode::Create,
            scope: Scope::File,
            origin: Origin::Picked,
        };
        let mut k = KeptGrants {
            keeping: Keeping {
                store: KeptStore::new(dir.path()),
                pinned: [requester].into_iter().collect(),
            },
            kept: vec![other.clone(), made.clone()],
        };
        std::fs::write(&file, b"made").expect("the file");
        k.created(token);
        let stored = k.keeping.store.load();
        assert_eq!(
            stored,
            vec![
                other,
                Kept {
                    mode: Mode::ReadWrite,
                    ..made
                }
            ],
            "stored read-write; the other record as it was"
        );
        let again = FileGrants::with_data_folder(dir.path().join("data/files"));
        assert_eq!(
            restore(&again, stored, &k.keeping.pinned)
                .iter()
                .map(|k| k.token)
                .collect::<Vec<_>>(),
            [token]
        );
        k.created(token);
        assert_eq!(k.keeping.store.load().len(), 2);
    }

    #[test]
    fn kept_grants_come_back_only_for_pinned_requesters() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("notes.md");
        std::fs::write(&file, b"# notes").unwrap();
        let before = FileGrants::default();
        let (pinned, unpinned) = (Pid::generate(), Pid::generate());
        let kept: Vec<Kept> = [
            (pinned, file.clone()),
            (unpinned, file.clone()),
            (pinned, dir.path().join("gone.md")),
        ]
        .into_iter()
        .map(|(requester, path)| {
            let token = GrantToken::parse(&format!("{:032x}", Pid::generate().0)).expect("a token");
            Kept {
                token,
                requester,
                path,
                mode: Mode::ReadWrite,
                scope: Scope::File,
                origin: Origin::Picked,
            }
        })
        .collect();
        let token = before
            .mint(&file, Mode::Read, Scope::File, Origin::Picked, true)
            .expect("minted");
        assert!(before.grant(token).is_some_and(|g| g.kept));
        let after = FileGrants::default();
        let back = restore(&after, kept.clone(), &HashSet::from([pinned]));
        assert_eq!(
            back,
            kept[..1],
            "only the pinned requester's grant of a file still there"
        );
        let g = after.grant(kept[0].token).expect("under its own token");
        assert_eq!(
            (g.mode, g.scope, g.kept),
            (Mode::ReadWrite, Scope::File, true)
        );
        assert!(after.grant(kept[1].token).is_none() && after.grant(kept[2].token).is_none());
    }

    /// The picker lists the test's folder only.
    struct OneFolder(PathBuf);

    impl lince_workspace::picker::Folders for OneFolder {
        fn places(&self) -> Vec<lince_workspace::picker::Place> {
            vec![lince_workspace::picker::Place {
                name: "Notes".into(),
                path: self.0.clone(),
            }]
        }

        fn list(&self, dir: &Path) -> Result<Vec<lince_workspace::picker::Entry>, String> {
            crate::folders::LocalFolders.list(dir)
        }
    }

    /// The whole flow on the real Stage (null host, 800 × 480) with Content and the workspace
    /// components' picker (`05u` #40, stage DS-42, P-38, P-39): a component pinned to the screen asks
    /// for a file to keep; the picker lists the folder; Down and Return choose its file (the
    /// Stage's gesture); the Program's extension takes the gesture with the requester's persistent
    /// id; the grants thread mints it and stores it as kept; the component hears
    /// `FileGranted` with a `file:` source that names no path. After a restart (a new engine
    /// table) the grant is back under the same token while the requester is pinned, and let go
    /// once it is not.
    #[test]
    fn a_picked_file_reaches_the_component_as_a_grant_kept_across_restarts() {
        use lince_content::reactive::RtExt as _;
        use lince_content::world::{ShellEvent, World};
        use lince_stage::stage::proto::StageCtl;
        use std::rc::Rc;
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};
        let wait = |what: &str, mut ok: Box<dyn FnMut() -> bool + '_>| {
            let deadline = Instant::now() + Duration::from_secs(180);
            while !ok() {
                assert!(Instant::now() < deadline, "timed out: {what}");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let folder = tempfile::tempdir().expect("a folder");
        let file = folder.path().join("notes.md");
        std::fs::write(&file, b"# notes").unwrap();
        let canonical = file.canonicalize().unwrap();
        let data = tempfile::tempdir().expect("the data directory");
        let store = KeptStore::new(data.path());
        let requester_pid = Pid::generate();
        let table = FileGrants::with_data_folder(data.path().join("files"));

        let fonts = lince_stage::text::font::ui_font_db().expect("fonts");
        let (stage_ends, content_ends, _dynamics) = lince_wire::channels().expect("rings");
        let cfg = lince_stage::harness::NullStageConfig {
            fonts: Some(fonts.clone()),
            ..Default::default()
        };
        let keeping = Keeping {
            store: store.clone(),
            pinned: HashSet::from([requester_pid]),
        };
        let minted = table.clone();
        let (mut stage, grants, editor) =
            lince_stage::harness::spawn_null_with(cfg, stage_ends, move |s| {
                let canvas = s.add_workspace();
                let v = s.add_view(0, canvas);
                s.set_camera(v, [0.0, 0.0], 1.0);
                let editor = s
                    .add_item(
                        canvas,
                        lince_stage::shell::placements::Pose::flat(0.0, 0.0),
                        [100.0, 50.0, 0.0],
                        0xFF20_2020,
                        lince_stage::shell::placements::Authority::Authored,
                    )
                    .expect("the requester");
                s.set_item_pin(
                    editor,
                    Some(lince_wire::screen::ScreenPin {
                        anchor: [0.5, 0.5],
                        offset: [0.0, 0.0],
                        scale: 1.0,
                    }),
                );
                s.set_item_pid(editor, requester_pid);
                let (mut ext, adder) =
                    crate::adding::Ext::new(None, canvas, Pid::NIL, None).expect("the extension");
                let minter = Grants::spawn(adder, Box::new(|| {}), Some(keeping))
                    .expect("the grants' thread");
                minter.engine_ready(minted);
                ext.set_grants(minter);
                (editor, ext)
            })
            .expect("the null host starts");
        let seen: Arc<Mutex<(Option<lince_wire::ItemId>, u32)>> = Arc::default();
        let heard: Arc<Mutex<Vec<(lince_wire::ItemId, Vec<FileGrant>)>>> = Arc::default();
        let (s1, h1) = (seen.clone(), heard.clone());
        let (ask_tx, ask_rx) = mpsc::channel::<()>();
        let listed = folder.path().to_path_buf();
        let content = std::thread::spawn(move || {
            let mut c = lince_content::content::Content::new(grants, fonts).expect("content");
            let ws = lince_workspace::Workspace::install(
                &mut c.w,
                lince_workspace::Env {
                    folders: Some(Arc::new(OneFolder(listed))),
                    ..Default::default()
                },
            );
            c.w.add_item(
                editor,
                "Code editor",
                Rc::new(|_w: &mut World, _item, _root| {}),
            );
            let h = h1.clone();
            let root = c.w.rt.root();
            c.w.within(root, |w| {
                w.on_shell(Rc::new(move |_w: &mut World, ev: &ShellEvent| {
                    if let ShellEvent::FileGranted { item, grants } = ev {
                        h.lock().unwrap().push((*item, grants.clone()));
                    }
                }))
            });
            let s2 = s1.clone();
            c.w.on_turn_end(Rc::new(move |w: &mut World| {
                let p = s2.lock().unwrap().0;
                if let Some(st) = p.and_then(|p| ws.picker_state(w, p)) {
                    s2.lock().unwrap().1 = w.peek(st.count).unwrap_or(0);
                }
            }));
            let poster = c.w.poster();
            let s3 = s1.clone();
            std::thread::spawn(move || {
                if ask_rx.recv().is_ok() {
                    poster.post(move |w: &mut World| {
                        let p = w.pick_file(editor, FileMode::ReadWrite, FileScope::File, true);
                        s3.lock().unwrap().0 = p;
                    });
                }
            });
            c.run(content_ends, None);
        });
        assert!(
            stage.settle(Duration::from_millis(100), Duration::from_secs(30)),
            "the screen rests"
        );
        ask_tx.send(()).unwrap();
        let s = seen.clone();
        wait(
            "the picker lists the folder",
            Box::new(move || {
                let g = s.lock().unwrap();
                g.0.is_some() && g.1 == 1
            }),
        );
        let picker = seen.lock().unwrap().0.expect("the picker");
        let st = &mut stage;
        wait(
            "the Stage shows the picker and gives it the keys",
            Box::new(move || {
                let (tx, rx) = mpsc::channel();
                st.send(StageCtl::HitProbe {
                    item: picker,
                    reply: tx,
                });
                let p = rx
                    .recv_timeout(Duration::from_secs(30))
                    .expect("the Stage answers");
                p.focus_item == Some(picker)
                    && p.maps
                        .first()
                        .is_some_and(|&(turn, _)| p.flipped_turn.iter().all(|&f| f >= turn))
            }),
        );
        for (keysym, code) in [(0xff54, 108), (0xff0d, 28)] {
            for pressed in [true, false] {
                stage.send(StageCtl::KeyEvent {
                    keysym,
                    code,
                    pressed,
                    repeat: false,
                    mods: lince_wire::Mods::default(),
                    text: None,
                    t_dev: 0,
                });
            }
        }
        let h = heard.clone();
        wait(
            "the component hears its grant",
            Box::new(move || !h.lock().unwrap().is_empty()),
        );
        let (item, got) = heard.lock().unwrap()[0].clone();
        assert_eq!(item, editor);
        assert_eq!(got.len(), 1);
        assert_eq!(
            (&*got[0].name, got[0].mode, got[0].scope),
            ("notes.md", FileMode::ReadWrite, FileScope::File)
        );
        assert!(
            !got[0].source.contains("notes"),
            "a source says nothing of where the file is"
        );
        let token = GrantToken::parse(got[0].source.strip_prefix("file:").expect("a file source"))
            .expect("a token");
        let g = table.grant(token).expect("in the engine's table");
        assert_eq!(
            (&g.path, g.mode, g.origin, g.kept),
            (&canonical, Mode::ReadWrite, Origin::Picked, true)
        );
        let stored = store.load();
        assert_eq!(stored.len(), 1, "kept: stored once");
        assert_eq!(
            (stored[0].token, stored[0].requester, &stored[0].path),
            (token, requester_pid, &canonical)
        );
        stage.stop().expect("a clean stop");
        content.join().expect("content stops");

        let restart = |pinned: HashSet<Pid>| {
            let table = FileGrants::with_data_folder(data.path().join("files"));
            let (_ext, adder) =
                crate::adding::Ext::new(None, 0, Pid::NIL, None).expect("the extension");
            let minter = Grants::spawn(
                adder,
                Box::new(|| {}),
                Some(Keeping {
                    store: store.clone(),
                    pinned,
                }),
            )
            .expect("the grants' thread");
            minter.engine_ready(table.clone());
            (table, minter, _ext)
        };
        let (after, _minter, _ext) = restart(HashSet::from([requester_pid]));
        let t = after.clone();
        wait(
            "the kept grant is back",
            Box::new(move || t.grant(token).is_some()),
        );
        let g = after.grant(token).expect("restored");
        assert_eq!(
            (&g.path, g.mode, g.scope, g.kept),
            (&canonical, Mode::ReadWrite, Scope::File, true)
        );
        assert_eq!(store.load().len(), 1, "still kept");
        let (later, _minter2, _ext2) = restart(HashSet::new());
        let st = store.clone();
        wait(
            "the store lets it go",
            Box::new(move || st.load().is_empty()),
        );
        assert!(later.grant(token).is_none());
    }
}
