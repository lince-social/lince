//! Sealed recovery media. Every byte installed comes from the inventory.
//! A private rehearsal gets new locks and SQLite sidecars. It never opens a
//! live Cell, starts a command host, contacts a device or changes the backup.
use super::*;
use engine::edit_journal;
use lince_journal::{DirStorage, model::ModelStore};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{Read, Write},
    path::Component,
};
use store::module_transfer::{self as database, Cut};

const DATABASE: &str = "records.sqlite";
const INDEX: &str = "inventory.json";
const MAX_INDEX: u64 = 128 * 1024 * 1024;
pub(super) const TREES: &[&str] = &["scene", "assets", "models", "edits"];
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Entry {
    pub bytes: u64,
    pub sha384: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct JournalCut {
    snapshot: Option<u64>,
    next_seq: u64,
    replayed: u64,
    revision: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Recovery {
    records: Cut,
    edit_receipts: Vec<String>,
    journals: BTreeMap<String, JournalCut>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Inventory {
    id: String,
    generation: u64,
    from: String,
    to: String,
    pub proposal: Proposal,
    before_replay: Cut,
    recovered: Recovery,
    pub files: BTreeMap<String, Entry>,
}
impl Inventory {
    fn proof(&self, bytes: &[u8]) -> Verified {
        Verified {
            revision: format!(
                "commit {} · record {} · scene {}",
                self.recovered.records.commit,
                self.recovered.records.change_seq,
                self.recovered
                    .journals
                    .get("scene")
                    .map(|s| s.next_seq.saturating_sub(1))
                    .unwrap_or(0)
            ),
            digest: digest(bytes),
        }
    }
}
pub(super) struct Restored {
    pub inventory: Inventory,
    pub proof: Verified,
    pub private: tempfile::TempDir,
}

fn ordinary(path: &Path) -> io::Result<File> {
    let meta = path.symlink_metadata()?;
    if !meta.is_file() {
        return Err(invalid(format!(
            "Refusing a link or special file at {}",
            path.display()
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err(invalid("Select private files without hard links"));
        }
    }
    File::open(path)
}
fn directory(dir: &Path) -> io::Result<()> {
    if !dir.symlink_metadata()?.is_dir() {
        return Err(invalid(format!("Unsafe data directory {}", dir.display())));
    }
    Ok(())
}
fn checked(root: &Path, name: &str) -> io::Result<PathBuf> {
    let path = Path::new(name);
    if name.is_empty()
        || name.contains('\\')
        || name.len() > 4096
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        || (name != DATABASE && !TREES.iter().any(|folder| path.starts_with(folder)))
    {
        return Err(invalid("Unexpected recovery path"));
    }
    let p = root.join(path);
    for d in p.ancestors().skip(1).take_while(|d| d.starts_with(root)) {
        directory(d)?;
    }
    Ok(p)
}
/// Stream large model assets. Refuse changes while reading and never
/// overwrite an existing scratch or owner file.
pub(super) fn copy_file(from: &Path, to: Option<&Path>) -> io::Result<Entry> {
    let mut src = ordinary(from)?;
    let length = src.metadata()?.len();
    let mut out = if let Some(to) = to {
        let parent = to.parent().ok_or_else(|| invalid("Missing destination"))?;
        fs::create_dir_all(parent)?;
        Some(File::create_new(to)?)
    } else {
        None
    };
    let mut hash = Sha384::new();
    let mut size = 0u64;
    let mut buf = vec![0u8; 65536];
    loop {
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        size = size
            .checked_add(n as u64)
            .ok_or_else(|| invalid("File too large"))?;
        if let Some(f) = out.as_mut() {
            f.write_all(&buf[..n])?;
        }
    }
    if let Some(f) = out {
        f.sync_all()?;
    }
    if length != size {
        return Err(invalid("An asset changed during capture"));
    }
    Ok(Entry {
        bytes: size,
        sha384: hash.finalize().iter().map(|b| format!("{b:02x}")).collect(),
    })
}
// A missing chunks/ directory cannot make a model journal invisible.
// Use the same filenames as DirStorage. Reject alternate spellings that
// would be listed under one sequence and subsequently opened under another.
fn journal_file(name: &str) -> io::Result<bool> {
    for (prefix, suffix) in [("journal-", ".log"), ("snapshot-", ".scene")] {
        if let Some(seq) = name
            .strip_prefix(prefix)
            .and_then(|n| n.strip_suffix(suffix))
        {
            if seq.len() != 20
                || !seq.bytes().all(|b| b.is_ascii_digit())
                || !seq.parse::<u64>().is_ok_and(|n| n < u64::MAX)
            {
                return Err(invalid(format!("Unrecognized journal filename {name}")));
            }
            return Ok(true);
        }
    }
    Ok(false)
}

fn collect(root: &Path, rel: &Path, names: &mut BTreeSet<String>) -> io::Result<()> {
    let path = root.join(rel);
    let meta = match path.symlink_metadata() {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound && rel.components().count() == 1 => {
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    if rel.components().count() > 48 || names.len() > 1_000_000 {
        return Err(invalid("Too many nested model assets"));
    }
    if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| invalid("Non-UTF8 asset name"))?;
            if name.contains(['\\', '/']) || name.chars().any(char::is_control) {
                return Err(invalid("Ambiguous model asset path"));
            }
            if name == "lock" || name == ".scene-lock" || name.ends_with(".tmp") {
                continue;
            }
            if name.starts_with('.')
                || matches!(
                    name.as_str(),
                    "keys" | "grants" | "credentials" | "commands" | "tokens"
                )
            {
                return Err(invalid(format!(
                    "Separate local access data from the asset folder before moving {name}"
                )));
            }
            collect(root, &rel.join(name), names)?;
        }
    } else if meta.is_file() {
        let name = rel
            .to_str()
            .ok_or_else(|| invalid("Unsafe file name"))?
            .replace('\\', "/");
        if rel.starts_with("edits") && rel != Path::new("edits").join(edit_journal::FILE_NAME) {
            return Err(invalid("Unrecognized Record journal"));
        }
        if rel.starts_with("scene")
            && (rel.parent() != Some(Path::new("scene"))
                || !journal_file(rel.file_name().and_then(|n| n.to_str()).unwrap_or_default())?)
        {
            return Err(invalid(
                "Unknown scene file. Relocate non-journal files before exchange.",
            ));
        }
        if !names.insert(name) {
            return Err(invalid("Duplicate recovery path"));
        }
    } else {
        return Err(invalid(
            "The transfer cannot follow a link or a special file",
        ));
    }
    Ok(())
}
fn data_files(root: &Path) -> io::Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    for tree in TREES {
        collect(root, Path::new(tree), &mut names)?;
    }
    Ok(names)
}
fn sync_directories(root: &Path, files: &BTreeMap<String, Entry>) -> io::Result<()> {
    let mut dirs = BTreeSet::new();
    for name in files.keys() {
        for parent in root
            .join(name)
            .ancestors()
            .skip(1)
            .take_while(|p| p.starts_with(root))
        {
            dirs.insert(parent.to_owned());
        }
    }
    for path in dirs.iter().rev() {
        writer::sync_dir(path)?;
    }
    Ok(())
}

async fn rehearse(
    dir: &Path,
    files: &BTreeMap<String, Entry>,
    before: &Cut,
) -> io::Result<Recovery> {
    let mut journals = BTreeMap::new();
    let scene = dir.join("scene");
    if scene.is_dir() {
        let storage = DirStorage::open(&scene)?;
        let loaded = lince_journal::recover(&storage)?;
        if loaded.torn_tail
            || loaded.dropped_entries != 0
            || !loaded.notices.is_empty()
            || !loaded.unreadable_snapshots.is_empty()
        {
            return Err(invalid(
                "Scene recovery lost journal entries or a snapshot. Recover the original before transferring.",
            ));
        }
        use lince_journal::scene::{
            Content,
            spatial::{Texture, is_asset_id},
        };
        let asset = |id: &str, extensions: &[&str]| -> io::Result<()> {
            if !is_asset_id(id)
                || !extensions.iter().any(|ext| {
                    files
                        .get(&format!("assets/{id}/source.{ext}"))
                        .is_some_and(|f| f.bytes > 0)
                })
            {
                return Err(invalid(format!(
                    "The recovered scene is missing asset {id}"
                )));
            }
            Ok(())
        };
        for placement in loaded.scene.placements.values() {
            match &placement.content {
                Content::Model { source } => asset(source, &["glb", "gltf"])?,
                Content::Splat { source } => asset(source, &["gcloud", "ply"])?,
                _ => (),
            }
        }
        for material in loaded.scene.materials.values() {
            if let Texture::Asset(id) = &material.texture {
                asset(id, &["png", "jpg", "jpeg", "webp"])?;
            }
        }
        let bytes =
            lince_journal::snapshot::encode(&loaded.scene, loaded.next_seq.saturating_sub(1), 0);
        journals.insert(
            "scene".into(),
            JournalCut {
                snapshot: loaded.snapshot_seq,
                next_seq: loaded.next_seq,
                replayed: loaded.replayed,
                revision: digest(&bytes),
            },
        );
    }
    let mut model_dirs = BTreeSet::new();
    for relative in files.keys() {
        let p = Path::new(relative);
        if let (Some(parent), Some(name)) = (p.parent(), p.file_name().and_then(|n| n.to_str()))
            && parent != Path::new("scene")
            && journal_file(name)?
        {
            model_dirs.insert(parent.to_owned());
        }
        if let Some(parent) = p.parent()
            && parent.ends_with("chunks")
            && let Some(model) = parent.parent()
        {
            let bytes = fs::read(dir.join(p))?;
            let actual = lince_journal::model::Revision(lince_journal::model::tree::digest(&bytes))
                .to_string();
            if p.file_name().and_then(|s| s.to_str()) != Some(&actual) {
                return Err(invalid(format!("Changed model chunk {relative}")));
            }
            model_dirs.insert(model.to_owned());
        }
    }
    for model in model_dirs {
        let (store, opened) = ModelStore::open_dir(&dir.join(&model))?;
        if opened.torn_tail || opened.dropped_bytes != 0 || !opened.notices.is_empty() {
            return Err(invalid(format!(
                "Damaged model journal at {}",
                model.display()
            )));
        }
        for hash in store.source_files()?.values() {
            store.blob(hash)?;
        }
        journals.insert(
            model.to_string_lossy().into_owned(),
            JournalCut {
                snapshot: Some(opened.snapshot),
                next_seq: store.next_seq(),
                replayed: opened.replayed,
                revision: store.revision().to_string(),
            },
        );
    }
    let db = dir.join(DATABASE);
    if &database::inspect(&db, true).await.map_err(invalid)? != before {
        return Err(invalid("The restored Record revision changed"));
    }
    let edits = dir.join("edits").join(edit_journal::FILE_NAME);
    let mut edit_receipts = Vec::new();
    if edits.is_file() {
        let path = db
            .to_str()
            .ok_or_else(|| invalid("Non-UTF8 scratch directory"))?;
        if path.contains(['?', '%', '#']) {
            return Err(invalid("Unsafe scratch path"));
        }
        let store = store::Store::open_existing_durable(&format!("sqlite://{path}"))
            .await
            .map_err(invalid)?;
        let engine = engine::Engine::new(store.clone()).await.map_err(invalid)?;
        let replay = edit_journal::recover_copy(&engine, &edits).await;
        store.shutdown().await;
        edit_receipts = replay.map_err(invalid)?;
    }
    let records = database::inspect(&db, true).await.map_err(invalid)?;
    Ok(Recovery {
        records,
        edit_receipts,
        journals,
    })
}
fn private_copy(dir: &Path, files: &BTreeMap<String, Entry>) -> io::Result<tempfile::TempDir> {
    let scratch = tempfile::Builder::new()
        .prefix("lince-cell-rehearsal-")
        .tempdir()?;
    for (name, expected) in files {
        let path = checked(dir, name)?;
        if copy_file(&path, Some(&scratch.path().join(name)))? != *expected {
            return Err(invalid(format!("Length or SHA-384 mismatch for {name}")));
        }
    }
    Ok(scratch)
}
pub(super) async fn capture(pair: &Exchange, proposal: Proposal) -> io::Result<Verified> {
    let movement = pair.movement()?;
    if movement.transfer.state != TransferState::Proposed {
        return Err(invalid("Copy already sealed"));
    }
    let dir = save_dir(pair)?;
    fs::create_dir(&dir)?;
    writer::sync_dir(&pair.target().join(CONTROL))?;
    let source = pair.source();
    let names = data_files(source)?;
    let mut files = BTreeMap::new();
    let db = dir.join(DATABASE);
    let before_replay = database::capture(pair, &db).await.map_err(invalid)?;
    files.insert(DATABASE.into(), copy_file(&db, None)?);
    for name in &names {
        let path = checked(source, name)?;
        let entry = copy_file(&path, Some(&dir.join(name)))?;
        files.insert(name.clone(), entry);
    }
    sync_directories(&dir, &files)?;
    let scratch = private_copy(&dir, &files)?;
    let recovered = rehearse(scratch.path(), &files, &before_replay).await?;
    // Require a stable cut even for assets written by an external editor.
    if names != data_files(source)? {
        return Err(invalid("The asset list changed while the Cell was stopped"));
    }
    for name in names {
        if files[&name] != copy_file(&checked(source, &name)?, None)? {
            return Err(invalid(format!("Changed source {name}")));
        }
    }
    let transfer = &movement.transfer;
    let manifest = Inventory {
        id: transfer.id.clone(),
        from: transfer.from.clone(),
        to: transfer.to.clone(),
        generation: transfer.writer.0,
        proposal,
        before_replay,
        recovered,
        files,
    };
    let bytes = json(&manifest)?;
    if bytes.len() as u64 > MAX_INDEX {
        return Err(invalid("Recovery inventory exceeds 128 MiB"));
    }
    writer::durable_file(&dir, INDEX, &bytes)?;
    let proof = manifest.proof(&bytes);
    proof.validate().map_err(invalid)?;
    Ok(proof)
}
pub(super) async fn recover(pair: &Exchange) -> io::Result<Restored> {
    let dir = save_dir(pair)?;
    directory(&dir)?;
    let movement = pair.movement()?;
    let transfer = &movement.transfer;
    let expected = transfer
        .snapshot
        .as_ref()
        .ok_or_else(|| invalid("No verified snapshot"))?;
    let mut bytes = Vec::new();
    ordinary(&dir.join(INDEX))?
        .take(MAX_INDEX + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_INDEX || digest(&bytes) != expected.digest {
        return Err(invalid("Recovery inventory digest changed"));
    }
    let inventory: Inventory = serde_json::from_slice(&bytes).map_err(invalid)?;
    let proof = inventory.proof(&bytes);
    if &proof != expected
        || transfer.id != inventory.id
        || transfer.writer.0 != inventory.generation
        || transfer.from != inventory.from
        || transfer.to != inventory.to
        || movement.proposal != digest(&json(&inventory.proposal)?)
    {
        return Err(invalid("Inventory belongs to a different exchange"));
    }
    let private = private_copy(&dir, &inventory.files)?;
    if rehearse(private.path(), &inventory.files, &inventory.before_replay).await?
        != inventory.recovered
    {
        return Err(invalid(
            "Recovery changed a committed revision or a Record receipt",
        ));
    }
    Ok(Restored {
        inventory,
        private,
        proof,
    })
}

/// Install only on a fenced target. A crash halfway through cannot expose
/// an old WAL, grant or key. The next attempt uses a new staging area and
/// preserves the interrupted files in their own private directory too.
pub(super) async fn install(pair: &Exchange, restored: &Restored) -> io::Result<()> {
    pair.confirm_retirement(&restored.proof)?;
    let transfer = save_dir(pair)?;
    let target = pair.receiving_root()?;
    let staging_root = target.join(CONTROL);
    let stage = tempfile::Builder::new()
        .prefix("staging-")
        .tempdir_in(&staging_root)?;
    let mut admitted = BTreeMap::new();
    let db = restored.private.path().join(DATABASE);
    database::seal_replay(&db).await.map_err(invalid)?;
    let cut = database::inspect(&db, true).await.map_err(invalid)?;
    if cut != restored.inventory.recovered.records {
        return Err(invalid("The verified Record save was not replayed"));
    }
    let new_db = stage.path().join("lince.db");
    admitted.insert("lince.db".to_owned(), copy_file(&db, Some(&new_db))?);
    // Replayed Record requests have receipts in that database. Do not queue
    // them again. Scene/model journals are restored byte for byte, including
    // the verified tails, so their native openers see the original save point.
    for (name, expected) in &restored.inventory.files {
        if name == DATABASE || name.starts_with("edits/") {
            continue;
        }
        let source = checked(&transfer, name)?;
        let entry = copy_file(&source, Some(&stage.path().join(name)))?;
        if entry != *expected {
            return Err(invalid(format!("{name} changed after verification")));
        }
        admitted.insert(name.clone(), entry);
    }
    sync_directories(stage.path(), &admitted)?;
    pair.confirm_retirement(&restored.proof)?;
    // This directory remains intact on all exits, including failures before
    // the first new file can be installed. No active state is overwritten.
    let old = tempfile::Builder::new()
        .prefix("retired-data-")
        .tempdir_in(&staging_root)?
        .keep();
    writer::sync_dir(&staging_root)?;
    let previous = fs::read_dir(target)?.collect::<io::Result<Vec<_>>>()?;
    for item in previous {
        let name = item.file_name();
        if name == CONTROL || name == writer::ANCHOR {
            continue;
        }
        let metadata = item.file_type()?;
        if !metadata.is_file() && !metadata.is_dir() {
            return Err(invalid(
                "Remove links or mounted sockets from the retired Cell first",
            ));
        }
        fs::rename(item.path(), old.join(name))?;
        writer::sync_dir(&old)?;
        writer::sync_dir(target)?;
    }
    for entry in fs::read_dir(stage.path())? {
        let entry = entry?;
        let destination = target.join(entry.file_name());
        if destination.try_exists()? {
            return Err(invalid(
                "Destination changed while installing the verified copy",
            ));
        }
        fs::rename(entry.path(), destination)?;
    }
    writer::sync_dir(stage.path())?;
    writer::sync_dir(target)?;
    for (name, expected) in admitted {
        if copy_file(&target.join(&name), None)? != expected {
            return Err(invalid(format!("Installed file differs · {name}")));
        }
    }
    if database::inspect(&target.join("lince.db"), true)
        .await
        .map_err(invalid)?
        != cut
    {
        return Err(invalid("Restored Store revision differs"));
    }
    Ok(())
}
