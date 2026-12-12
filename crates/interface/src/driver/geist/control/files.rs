//! File exchanges are explicit, bounded, and never overwrite another file.
use super::{FileAction, Import, Model, Stop, Task, Workshop, World, error, json};
use lince_laboratory::geist::control::{project::Package, store::Snapshot};
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

pub(super) fn explicit(name: &str) -> Result<PathBuf, String> {
    let path = Path::new(name);
    if !path.is_absolute() {
        return Err("Choose an absolute file path".into());
    }
    let parent = path
        .parent()
        .ok_or("Choose a file name")?
        .canonicalize()
        .map_err(error)?;
    let path = parent.join(path.file_name().ok_or("Choose a file name")?);
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        for name in [".config/lince", ".local/state/lince", ".local/share/lince"] {
            let original = home.join(name);
            let guarded = original.canonicalize().unwrap_or(original);
            if path.starts_with(guarded) {
                return Err("Use a file outside the private Lince folders".into());
            }
        }
    }
    if let Ok(meta) = path.symlink_metadata()
        && meta.is_symlink()
    {
        return Err("Select a regular file directly".into());
    }
    Ok(path)
}
pub(super) fn read(name: &str, limit: usize) -> Result<Vec<u8>, String> {
    let path = explicit(name)?;
    if !path.is_file() {
        return Err("Choose a regular file".into());
    }
    let file = File::open(&path).map_err(error)?;
    let meta = file.metadata().map_err(error)?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err("File too large or not a regular file".into());
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    if bytes.len() > limit {
        return Err("File grew while reading".into());
    }
    Ok(bytes)
}
pub(super) fn write(name: &str, bytes: &[u8]) -> Result<String, String> {
    let path = explicit(name)?;
    if bytes.len() > 64 << 20 {
        return Err("Export exceeds 64 MiB".into());
    }
    let mut file = File::options()
        .mode(0o600)
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(error)?;
    if let Err(e) = file.write_all(bytes).and_then(|_| file.sync_all()) {
        let _ = fs::remove_file(path);
        return Err(error(e));
    }
    Ok(format!("Exported {} bytes to {name}", bytes.len()))
}

fn parse<T: serde::de::DeserializeOwned>(path: &str) -> Result<T, String> {
    serde_json::from_slice(&read(path, 64 << 20)?).map_err(error)
}
fn export(path: &str, t: &impl serde::Serialize) -> Result<String, String> {
    write(path, &serde_json::to_vec(t).map_err(error)?)
}

impl Workshop {
    pub(super) fn file(
        &mut self,
        op: FileAction,
        path: &str,
        extra: &str,
        stop: &Stop,
    ) -> Result<String, String> {
        use FileAction::*;
        match op {
            ReadPolicy => {
                let text = String::from_utf8(read(path, 32 << 20)?).map_err(error)?;
                self.imported(Task::Import(Import::Portable(text)), stop)
            }
            ReadPackage => {
                let p = Package::open(&read(path, 64 << 20)?)?;
                let matched = p.deployment.schema == self.project.snapshot()?.schema;
                let text = self.imported(Task::Verify(p.deployment.model), stop)?;
                self.project.notes = p.notes;
                if matched {
                    self.project.rebind(p.deployment.binding)?;
                    self.compatibility()
                } else {
                    Ok(format!(
                        "Package targets {}. Review the current feature's mapping before using the model.\n{text}",
                        p.deployment.schema.identity
                    ))
                }
            }
            Onnx => {
                let bytes = read(path, 5 << 20)?;
                let examples = if extra.is_empty() {
                    Vec::new()
                } else {
                    json(extra)?
                };
                self.imported(Task::Import(Import::Onnx { bytes, examples }), stop)
            }
            Legacy => self.legacy(read(path, 16 << 20)?, stop),
            ReadRows => {
                self.project.set_rows(parse(path)?)?;
                Ok(format!(
                    "Imported {} examples across {} episodes",
                    self.project.rows.len(),
                    self.project.episodes()
                ))
            }
            ReadSnapshot => {
                let snap: Snapshot = parse(path)?;
                self.choose(World::Selection(snap))?;
                self.overview()
            }
            ReadWorld => {
                let world: World = parse(path)?;
                if let World::Prediction { transition, .. } = &world {
                    super::call(Task::Verify(transition.clone()), stop)?;
                }
                self.choose(world)?;
                self.overview()
            }
            ReadBinding => self.map(parse(path)?),
            ExportPolicy => write(path, &self.project.model()?.bytes()?),
            ExportPackage => write(
                path,
                &Package::export(
                    &self.project,
                    &self.reviewed.as_ref().ok_or("Preview before exporting")?.0,
                )?,
            ),
            ExportRows => export(path, &self.project.rows),
            ExportSnapshot => export(path, &self.project.snapshot()?),
            ExportBinding => export(path, self.project.binding()),
            ExportTrace => export(
                path,
                self.comparison.as_ref().ok_or("Run a comparison first")?,
            ),
            ExportWorld => export(path, &self.project.problem.world),
            ExportHistory => export(
                path,
                &self
                    .project
                    .session
                    .as_ref()
                    .ok_or("No learning curve")?
                    .checkpoint
                    .history(),
            ),
            Chain | Parallel | Switch => {
                let right = Model::open(&read(path, 32 << 20)?)?;
                let left = self.project.model()?.clone();
                let m = match op {
                    Chain => Model::chain(vec![left, right])?,
                    Parallel => Model::parallel(vec![left, right])?,
                    _ => Model::select(
                        self.other.clone().ok_or("Pin a single-output selector")?,
                        left,
                        right,
                    )?,
                };
                self.imported(Task::Verify(m), stop)
            }
        }
    }
}
