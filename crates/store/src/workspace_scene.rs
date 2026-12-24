use lince_journal::model::{ModelStore, Refusal, Revision};
use lince_scene::model::Text;
use nucleus::{
    canvas::scene::Scene,
    karma::{CanonicalHash, canonical_hash},
};
pub mod acceptance;
pub mod import;
pub mod legacy;
pub mod library;
pub mod measurement;
pub mod model;

use serde::de::DeserializeOwned;
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
};

const LIMIT: usize = 65_536;
const REVISION: &str = "lince.workspace.store.revision.v1";

pub const FIRST_FORMAT: &str = "This folder holds a scene of the first format, which is only read. Use Save to a new directory for another location.";
pub const CONFLICT: &str =
    "Scene revision conflict. Open the published version or save your draft to a new directory.";

#[derive(Debug)]
pub struct Opened {
    pub last_receipt: Option<nucleus::canvas::scene::operation::Receipt>,
    pub scene: Scene,
    pub revision: CanonicalHash,
    pub imported: bool,
}

fn invalid(message: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}

fn refused(e: Refusal) -> io::Error {
    match e {
        Refusal::Disk(e) => e,
        Refusal::Stale { .. } | Refusal::Conflict { .. } => {
            io::Error::new(io::ErrorKind::AlreadyExists, CONFLICT)
        }
        other => invalid(other),
    }
}

fn read<T: DeserializeOwned>(path: &Path) -> io::Result<T> {
    serde_json::from_slice(&file_bytes(path, LIMIT)?).map_err(invalid)
}

fn file_bytes(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err(invalid("Expected a bounded scene file."));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(invalid("Scene page exceeds its read budget."));
    }
    Ok(bytes)
}

fn staged(dir: &Path, bytes: &[u8]) -> io::Result<tempfile::NamedTempFile> {
    let mut file = tempfile::Builder::new()
        .prefix(".stage-")
        .tempfile_in(dir)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    Ok(file)
}

fn ensure_directory(dir: &Path) -> io::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    let parent = dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    ensure_directory(parent)?;
    match fs::create_dir(dir) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && dir.is_dir() => (),
        Err(e) => return Err(e),
    }
    File::open(parent)?.sync_all()
}

fn lock(dir: &Path) -> io::Result<File> {
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(".scene-lock"))?;
    let mut waited = std::time::Duration::ZERO;
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(lock),
            Err(std::fs::TryLockError::WouldBlock) if waited < LOCK_WAIT => {
                std::thread::sleep(LOCK_STEP);
                waited += LOCK_STEP;
            }
            Err(e) => {
                return Err(io::Error::other(format!(
                    "Cannot lock this scene for saving: {e}"
                )));
            }
        }
    }
}

const LOCK_WAIT: std::time::Duration = std::time::Duration::from_millis(250);
const LOCK_STEP: std::time::Duration = std::time::Duration::from_millis(5);
pub fn is_store(dir: &Path) -> bool {
    dir.join("chunks").is_dir()
}

pub fn is_first_format(dir: &Path) -> bool {
    !is_store(dir) && dir.join("HEAD").is_file() && dir.join("pages").is_dir()
}

pub fn revision_of(revision: &Revision) -> io::Result<CanonicalHash> {
    canonical_hash(REVISION, &revision.to_string()).map_err(invalid)
}

fn opened(store: &ModelStore) -> io::Result<Opened> {
    Ok(Opened {
        last_receipt: acceptance::last(store)?,
        scene: model::to_scene(store.document())?,
        revision: revision_of(&store.revision())?,
        imported: false,
    })
}

pub fn open(dir: &Path) -> io::Result<Opened> {
    if is_store(dir) {
        let (store, _) = ModelStore::open_dir(dir)?;
        return opened(&store);
    }
    if is_first_format(dir) {
        return legacy::open(dir);
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "No scene is published in this directory.",
    ))
}

fn current(dir: &Path) -> io::Result<CanonicalHash> {
    open(dir).map(|o| o.revision)
}

pub fn save(
    dir: &Path,
    scene: &Scene,
    expected: Option<&CanonicalHash>,
) -> io::Result<CanonicalHash> {
    scene.validate().map_err(invalid)?;
    if is_first_format(dir) {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, FIRST_FORMAT));
    }
    let doc = model::to_document(scene)?;
    if !is_store(dir) {
        if expected.is_some() {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, CONFLICT));
        }
        ensure_directory(dir)?;
        let store = ModelStore::create_dir(dir, doc)?;
        return revision_of(&store.revision());
    }
    let (mut store, _) = ModelStore::open_dir(dir)?;
    let revision = revision_of(&store.revision())?;
    if expected != Some(&revision) {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, CONFLICT));
    }
    let held = store.document();
    if held.id != doc.id || held.root != doc.root {
        return Err(invalid("Scene identity differs from the published root."));
    }
    let ops = model::diff(held, &doc)?;
    if ops.is_empty() {
        return Ok(revision);
    }
    store
        .accept(&lince_journal::model::Edit {
            request: Text::from(nucleus::new_uid("save")),
            actor: None,
            ops,
        })
        .map_err(refused)?;
    if store.snapshot_due() {
        store.snapshot()?;
    }
    revision_of(&store.revision())
}

#[cfg(test)]
mod tests;
