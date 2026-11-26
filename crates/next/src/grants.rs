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

use std::io;
use std::path::Path;
use std::sync::mpsc;

use engine::file_grants::{FileGrants, Mode, Origin, Scope};
use lince_stage::shell::files::{FileGesture, FileOrigin};
use lince_wire::files::{FileGrant, FileMode, FileScope};

use crate::adding::Adder;

enum Msg {
    /// The engine's grants, once the Cell is open.
    Engine(FileGrants),
    Gestures(Vec<FileGesture>),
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
        }
    }
}

/// The display name of a granted path: its own name, none of the folders above it.
fn display_name(path: &Path) -> Box<str> {
    path.file_name().map_or_else(|| path.to_string_lossy().into(), |n| n.to_string_lossy().into())
}

/// Mints one gesture's grants: every path, or the reason the first one failed.
pub fn mint(grants: &FileGrants, g: &FileGesture) -> Result<Vec<FileGrant>, Box<str>> {
    // A drop is not consent to overwrite (the coordinator's ruling): reading only.
    let (mode, origin) = match g.origin {
        FileOrigin::Picked => (g.mode, Origin::Picked),
        FileOrigin::Dropped => (FileMode::Read, Origin::Dropped),
    };
    let engine_mode = match mode {
        FileMode::Read => Mode::Read,
        FileMode::ReadWrite => Mode::ReadWrite,
    };
    let engine_scope = match g.scope {
        FileScope::File => Scope::File,
        FileScope::Folder => Scope::Folder,
    };
    if g.paths.is_empty() {
        return Err("Nothing was chosen".into());
    }
    g.paths
        .iter()
        .map(|p| {
            let token = grants.mint(p, engine_mode, engine_scope, origin, g.kept).map_err(|e| Box::<str>::from(e.to_string()))?;
            Ok(FileGrant { source: token.source("").into(), name: display_name(p), mode, scope: g.scope })
        })
        .collect()
}

impl Grants {
    /// Starts the thread; it answers through `adder`. `start` runs first on it (its priority).
    pub fn spawn(adder: Adder, start: Box<dyn FnOnce() + Send>) -> io::Result<Grants> {
        let (tx, rx) = mpsc::channel::<Msg>();
        std::thread::Builder::new().name("file-grants".into()).spawn(move || {
            start();
            let mut engine: Option<FileGrants> = None;
            let mut waiting: Vec<FileGesture> = Vec::new();
            while let Ok(msg) = rx.recv() {
                match msg {
                    Msg::Engine(g) => engine = Some(g),
                    Msg::Gestures(gs) => waiting.extend(gs),
                }
                let Some(grants) = engine.as_ref() else { continue };
                for g in waiting.drain(..) {
                    match mint(grants, &g) {
                        Ok(list) => adder.granted(g.requester, list),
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

    /// Gestures the Stage recorded.
    pub fn gestures(&self, gestures: Vec<FileGesture>) {
        if !gestures.is_empty() {
            let _ = self.tx.send(Msg::Gestures(gestures));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn gesture(paths: Vec<PathBuf>, mode: FileMode, scope: FileScope, origin: FileOrigin) -> FileGesture {
        FileGesture { requester: 7, name: "Code editor".into(), paths, mode, scope, origin, kept: false }
    }

    #[test]
    fn picked_files_are_minted_with_their_mode_and_drops_read_only() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("notes.md");
        std::fs::write(&file, b"# notes").unwrap();
        let grants = FileGrants::default();
        let picked = mint(&grants, &gesture(vec![file.clone()], FileMode::ReadWrite, FileScope::File, FileOrigin::Picked)).expect("minted");
        assert_eq!(picked.len(), 1);
        assert_eq!((&*picked[0].name, picked[0].mode, picked[0].scope), ("notes.md", FileMode::ReadWrite, FileScope::File));
        assert!(picked[0].source.starts_with("file:"), "{}", picked[0].source);
        assert!(!picked[0].source.contains("notes"), "a source says nothing of where the file is");
        let dropped = mint(&grants, &gesture(vec![file.clone()], FileMode::ReadWrite, FileScope::File, FileOrigin::Dropped)).expect("minted");
        assert_eq!(dropped[0].mode, FileMode::Read, "a drop is not consent to overwrite");
        // A folder where a file was asked, a missing path, nothing chosen: refused with a reason.
        assert!(mint(&grants, &gesture(vec![dir.path().to_path_buf()], FileMode::Read, FileScope::File, FileOrigin::Picked)).is_err());
        assert!(mint(&grants, &gesture(vec![dir.path().join("gone")], FileMode::Read, FileScope::File, FileOrigin::Picked)).is_err());
        assert!(mint(&grants, &gesture(Vec::new(), FileMode::Read, FileScope::File, FileOrigin::Picked)).is_err());
        // A folder grant names the folder.
        let folder = mint(&grants, &gesture(vec![dir.path().to_path_buf()], FileMode::Read, FileScope::Folder, FileOrigin::Picked)).expect("minted");
        assert_eq!(&*folder[0].name, &*display_name(dir.path()));
    }
}
