use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{File, OpenOptions};
use std::hash::Hasher as _;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use twox_hash::XxHash3_64;

use crate::EngineError;

pub const FILE_LIMIT: u64 = 64 << 20;

pub const CHANGED: &str = "The file changed on disk since it was opened";
const EXISTS: &str = "The file already exists";
const REMOVED: &str = "The file was removed from disk since it was opened";
const OUTSIDE: &str = "The file is outside what was granted";
pub const NOT_FOUND: &str = "The file was not found";
const NOT_A_NAME: &str = "A new file needs a name of its own in its folder";
const UNKNOWN: &str = "This file grant is unknown or was withdrawn";

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct GrantToken([u8; 16]);

impl GrantToken {
    fn random() -> Result<GrantToken, EngineError> {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes)
            .map_err(|_| EngineError::Consequence("Secure randomness unavailable".into()))?;
        Ok(GrantToken(bytes))
    }

    pub fn parse(text: &str) -> Option<GrantToken> {
        fn digit(c: u8) -> Option<u8> {
            match c {
                b'0'..=b'9' => Some(c - b'0'),
                b'a'..=b'f' => Some(c - b'a' + 10),
                _ => None,
            }
        }
        let text = text.as_bytes();
        if text.len() != 32 {
            return None;
        }
        let mut bytes = [0u8; 16];
        for (byte, pair) in bytes.iter_mut().zip(text.chunks_exact(2)) {
            *byte = digit(pair[0])? << 4 | digit(pair[1])?;
        }
        Some(GrantToken(bytes))
    }

    pub fn source(&self, path: &str) -> String {
        if path.is_empty() {
            format!("file:{self}")
        } else {
            format!("file:{self}/{path}")
        }
    }
}

impl fmt::Display for GrantToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl fmt::Debug for GrantToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "GrantToken(…{:02x}{:02x})", self.0[14], self.0[15])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Read,
    ReadWrite,
    Create,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    File,
    Folder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Picked,
    Dropped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub path: PathBuf,
    pub mode: Mode,
    pub scope: Scope,
    pub origin: Origin,
    pub kept: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveOutcome {
    Accepted { hash: u64 },
    Changed(String),
    Refused(String),
    Failed(String),
}

#[derive(Clone, Debug, Default)]
pub struct FileGrants {
    inner: Arc<Inner>,
}

type CreatedFn = Arc<dyn Fn(GrantToken) + Send + Sync>;

#[derive(Default)]
struct OnCreated(Mutex<Option<CreatedFn>>);

impl fmt::Debug for OnCreated {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OnCreated")
    }
}

#[derive(Debug, Default)]
struct Inner {
    grants: Mutex<HashMap<GrantToken, Grant>>,
    on_created: OnCreated,
    data_folder: Option<PathBuf>,
    saving: Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>,
}

#[derive(Clone, Copy, Debug)]
enum Place {
    DataFolder,
    Granted(GrantToken),
}

struct Root {
    path: PathBuf,
    mode: Mode,
    scope: Scope,
}

struct Target {
    folder: PathBuf,
    name: OsString,
    path: PathBuf,
}

fn make_parents(root: &Path, relative: &Path) -> Result<(), EngineError> {
    let Some(parent) = relative.parent() else {
        return Ok(());
    };
    let mut at = root.to_path_buf();
    for component in parent.components() {
        let Component::Normal(name) = component else {
            return Err(refused(OUTSIDE));
        };
        let next = at.join(name);
        let plain_folder = |next: &Path| -> Result<(), EngineError> {
            let metadata = std::fs::symlink_metadata(next).map_err(unreadable)?;
            if metadata.file_type().is_symlink() {
                return Err(refused(OUTSIDE));
            }
            if !metadata.is_dir() {
                return Err(refused("A file stands where a folder of this path would be"));
            }
            Ok(())
        };
        match std::fs::symlink_metadata(&next) {
            Ok(_) => plain_folder(&next)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                match std::fs::create_dir(&next) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(error) => {
                        return Err(refused(format!(
                            "The folder to save in could not be made: {error}"
                        )));
                    }
                }
                plain_folder(&next)?;
            }
            Err(error) => return Err(unreadable(error)),
        }
        let canonical = next.canonicalize().map_err(unreadable)?;
        if !canonical.starts_with(root) || canonical == root {
            return Err(refused(OUTSIDE));
        }
        at = canonical;
    }
    Ok(())
}

fn refused(message: impl Into<String>) -> EngineError {
    EngineError::Consequence(message.into())
}

fn unreadable(error: io::Error) -> EngineError {
    refused(format!("The file could not be read: {error}"))
}

pub fn is_file_source(source: &str) -> bool {
    source.starts_with("files/") || source.starts_with("file:")
}

fn place(source: &str) -> Result<(Place, &str), EngineError> {
    if let Some(path) = source.strip_prefix("files/") {
        return Ok((Place::DataFolder, path));
    }
    let rest = source
        .strip_prefix("file:")
        .ok_or_else(|| refused("This is not a file"))?;
    let (token, path) = rest.split_once('/').unwrap_or((rest, ""));
    let token = GrantToken::parse(token).ok_or_else(|| refused(UNKNOWN))?;
    Ok((Place::Granted(token), path))
}

fn new_file(path: &Path, scope: Scope) -> Result<PathBuf, EngineError> {
    if scope != Scope::File {
        return Err(refused("A new file is one file"));
    }
    let bytes = path.as_os_str().as_encoded_bytes();
    let last = bytes
        .rsplit(|b| std::path::is_separator(*b as char))
        .next()
        .unwrap_or(bytes);
    let named = !matches!(last, b"" | b"." | b"..") && !last.contains(&0);
    let (Some(folder), Some(name), true) = (path.parent(), path.file_name(), named) else {
        return Err(refused(NOT_A_NAME));
    };
    if name.as_encoded_bytes() != last {
        return Err(refused(NOT_A_NAME));
    }
    let folder = folder.canonicalize().map_err(unreadable)?;
    if !std::fs::metadata(&folder).map_err(unreadable)?.is_dir() {
        return Err(refused("This is not a folder"));
    }
    let target = folder.join(name);
    match std::fs::symlink_metadata(&target) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(target),
        Ok(_) => Err(refused(EXISTS)),
        Err(error) => Err(unreadable(error)),
    }
}

fn inside(path: &str) -> Result<&Path, EngineError> {
    let relative = Path::new(path);
    let named = !path.is_empty()
        && !path.contains('\0')
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
        && relative
            .components()
            .all(|component| matches!(component, Component::Normal(_)));
    if named {
        Ok(relative)
    } else {
        Err(refused("The file name is not a path inside its folder"))
    }
}

impl FileGrants {
    pub fn with_data_folder(files: PathBuf) -> FileGrants {
        FileGrants {
            inner: Arc::new(Inner {
                data_folder: Some(files),
                ..Inner::default()
            }),
        }
    }

    pub fn mint(
        &self,
        path: &Path,
        mode: Mode,
        scope: Scope,
        origin: Origin,
        kept: bool,
    ) -> Result<GrantToken, EngineError> {
        let canonical = match mode {
            Mode::Create => new_file(path, scope)?,
            Mode::Read | Mode::ReadWrite => {
                let canonical = path.canonicalize().map_err(unreadable)?;
                let metadata = std::fs::metadata(&canonical).map_err(unreadable)?;
                match scope {
                    Scope::File if !metadata.is_file() => {
                        return Err(refused("This is not a file"));
                    }
                    Scope::Folder if !metadata.is_dir() => {
                        return Err(refused("This is not a folder"));
                    }
                    Scope::File | Scope::Folder => {}
                }
                canonical
            }
        };
        let token = GrantToken::random()?;
        let grant = Grant {
            path: canonical,
            mode,
            scope,
            origin,
            kept,
        };
        self.inner
            .grants
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(token, grant);
        Ok(token)
    }

    pub fn restore(
        &self,
        token: GrantToken,
        path: &Path,
        mode: Mode,
        scope: Scope,
        origin: Origin,
    ) -> Result<(), EngineError> {
        let canonical = match mode {
            Mode::Create => new_file(path, scope)?,
            Mode::Read | Mode::ReadWrite => {
                let canonical = path.canonicalize().map_err(unreadable)?;
                let metadata = std::fs::metadata(&canonical).map_err(unreadable)?;
                match scope {
                    Scope::File if !metadata.is_file() => {
                        return Err(refused("This is not a file"));
                    }
                    Scope::Folder if !metadata.is_dir() => {
                        return Err(refused("This is not a folder"));
                    }
                    Scope::File | Scope::Folder => {}
                }
                canonical
            }
        };
        let mut grants = self
            .inner
            .grants
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if grants.contains_key(&token) {
            return Err(refused("This file grant is already in use"));
        }
        grants.insert(
            token,
            Grant {
                path: canonical,
                mode,
                scope,
                origin,
                kept: true,
            },
        );
        Ok(())
    }

    pub fn set_on_created(&self, f: impl Fn(GrantToken) + Send + Sync + 'static) {
        *self
            .inner
            .on_created
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(f));
    }

    pub fn revoke(&self, token: GrantToken) -> bool {
        self.inner
            .grants
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&token)
            .is_some()
    }

    pub fn grant(&self, token: GrantToken) -> Option<Grant> {
        self.inner
            .grants
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&token)
            .cloned()
    }

    fn root(&self, place: Place, create: bool) -> Result<Root, EngineError> {
        match place {
            Place::DataFolder => {
                let files = match &self.inner.data_folder {
                    Some(files) => files.clone(),
                    None => utils::config::lince_data_dir()
                        .ok_or_else(|| refused("Lince's data directory is unavailable"))?
                        .join("files"),
                };
                if create {
                    std::fs::create_dir_all(&files).map_err(unreadable)?;
                }
                let path = files.canonicalize().map_err(unreadable)?;
                Ok(Root {
                    path,
                    mode: Mode::ReadWrite,
                    scope: Scope::Folder,
                })
            }
            Place::Granted(token) => {
                let grant = self.grant(token).ok_or_else(|| refused(UNKNOWN))?;
                if grant.scope == Scope::Folder
                    && grant.path.canonicalize().map_err(unreadable)? != grant.path
                {
                    return Err(refused(OUTSIDE));
                }
                Ok(Root {
                    path: grant.path,
                    mode: grant.mode,
                    scope: grant.scope,
                })
            }
        }
    }

    fn resolve_read(root: &Root, path: &str) -> Result<PathBuf, EngineError> {
        if root.mode == Mode::Create {
            return Err(refused(NOT_FOUND));
        }
        let (resolved, within) = match root.scope {
            Scope::File if path.is_empty() => {
                let resolved = root.path.canonicalize().map_err(unreadable)?;
                let within = resolved == root.path;
                (resolved, within)
            }
            Scope::File => return Err(refused("A granted file has no path inside it")),
            Scope::Folder => {
                let resolved = root
                    .path
                    .join(inside(path)?)
                    .canonicalize()
                    .map_err(unreadable)?;
                let within = resolved.starts_with(&root.path) && resolved != root.path;
                (resolved, within)
            }
        };
        if within {
            Ok(resolved)
        } else {
            Err(refused(OUTSIDE))
        }
    }

    fn resolve_write(root: &Root, path: &str, parents: bool) -> Result<Target, EngineError> {
        if root.mode == Mode::Create {
            let (Some(folder), Some(name), true) =
                (root.path.parent(), root.path.file_name(), path.is_empty())
            else {
                return Err(refused(OUTSIDE));
            };
            if folder.canonicalize().map_err(unreadable)? != folder {
                return Err(refused(OUTSIDE));
            }
            return Ok(Target {
                folder: folder.to_path_buf(),
                name: name.to_os_string(),
                path: root.path.clone(),
            });
        }
        if root.mode != Mode::ReadWrite {
            return Err(refused("This file was granted for reading only"));
        }
        let candidate = match root.scope {
            Scope::File if path.is_empty() => root.path.clone(),
            Scope::File => return Err(refused("A granted file has no path inside it")),
            Scope::Folder => root.path.join(inside(path)?),
        };
        let resolved = match std::fs::symlink_metadata(&candidate) {
            Ok(_) => candidate.canonicalize().map_err(unreadable)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let (Some(folder), Some(name)) = (candidate.parent(), candidate.file_name()) else {
                    return Err(refused(OUTSIDE));
                };
                let missing = matches!(
                    std::fs::symlink_metadata(folder),
                    Err(ref error) if error.kind() == io::ErrorKind::NotFound
                );
                if missing
                    && parents
                    && root.mode == Mode::ReadWrite
                    && root.scope == Scope::Folder
                {
                    make_parents(&root.path, inside(path)?)?;
                }
                let folder = folder.canonicalize().map_err(|error| {
                    refused(format!("The folder to save in cannot be used: {error}"))
                })?;
                folder.join(name)
            }
            Err(error) => return Err(unreadable(error)),
        };
        let within = match root.scope {
            Scope::File => resolved == root.path,
            Scope::Folder => resolved.starts_with(&root.path) && resolved != root.path,
        };
        let (Some(folder), Some(name), true) = (resolved.parent(), resolved.file_name(), within)
        else {
            return Err(refused(OUTSIDE));
        };
        Ok(Target {
            folder: folder.to_path_buf(),
            name: name.to_os_string(),
            path: resolved,
        })
    }

    pub(crate) fn read_blocking(&self, source: &str, limit: u64) -> Result<Arc<[u8]>, EngineError> {
        let (place, path) = place(source)?;
        let root = self.root(place, false)?;
        let resolved = Self::resolve_read(&root, path)?;
        let file = open_existing(&resolved).map_err(unreadable)?;
        let metadata = file.metadata().map_err(unreadable)?;
        if !metadata.is_file() {
            return Err(refused("This is not a file"));
        }
        if metadata.len() > limit {
            return Err(too_large(limit));
        }
        let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).unwrap_or(0));
        file.take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(unreadable)?;
        if bytes.len() as u64 > limit {
            return Err(too_large(limit));
        }
        Ok(Arc::from(bytes))
    }

    pub(crate) fn save_blocking(
        &self,
        source: &str,
        bytes: &[u8],
        expect: Option<u64>,
    ) -> SaveOutcome {
        if bytes.len() as u64 > FILE_LIMIT {
            return SaveOutcome::Refused(format!(
                "The file is larger than {} MiB",
                FILE_LIMIT >> 20
            ));
        }
        let target = place(source).and_then(|(place, path)| {
            let root = self.root(place, true)?;
            let parents = matches!(place, Place::Granted(_));
            Ok((place, root.mode, Self::resolve_write(&root, path, parents)?))
        });
        let (place, mode, target) = match target {
            Ok(target) => target,
            Err(error) => return SaveOutcome::Refused(error.to_string()),
        };
        let turn = self.save_turn(&target.path);
        let _turn = turn.lock().unwrap_or_else(PoisonError::into_inner);
        if mode != Mode::Create {
            return replace(&target, bytes, expect);
        }
        if expect.is_some() {
            return SaveOutcome::Refused("The file has not been created yet".into());
        }
        let outcome = create_exclusive(&target, bytes);
        if let (SaveOutcome::Accepted { .. }, Place::Granted(token)) = (&outcome, place) {
            let made = {
                let mut grants = self
                    .inner
                    .grants
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                match grants.get_mut(&token) {
                    Some(grant) if grant.mode == Mode::Create => {
                        grant.mode = Mode::ReadWrite;
                        true
                    }
                    _ => false,
                }
            };
            let hook = self
                .inner
                .on_created
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            if made && let Some(hook) = hook {
                hook(token);
            }
        }
        outcome
    }

    fn save_turn(&self, path: &Path) -> Arc<Mutex<()>> {
        let mut saving = self
            .inner
            .saving
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(turn) = saving.get(path).and_then(Weak::upgrade) {
            return turn;
        }
        saving.retain(|_, turn| turn.strong_count() > 0);
        let turn = Arc::new(Mutex::new(()));
        saving.insert(path.to_path_buf(), Arc::downgrade(&turn));
        turn
    }
}

fn too_large(limit: u64) -> EngineError {
    refused(format!("The resource is larger than {} KiB", limit / 1024))
}

fn open_existing(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed());
    }
    options.open(path)
}

fn hash_file(mut file: &File, limit: u64) -> io::Result<Option<u64>> {
    let mut hasher = XxHash3_64::new();
    let mut buffer = vec![0u8; 64 << 10];
    let mut total = 0u64;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(Some(hasher.finish()));
        }
        total += read as u64;
        if total > limit {
            return Ok(None);
        }
        hasher.write(&buffer[..read]);
    }
}

pub fn content_hash(bytes: &[u8]) -> u64 {
    XxHash3_64::oneshot(bytes)
}

fn temporary(folder: &Path, name: &OsStr) -> io::Result<(PathBuf, File)> {
    let mut attempts = 0;
    loop {
        let mut random = [0u8; 6];
        getrandom::fill(&mut random)
            .map_err(|_| io::Error::other("Secure randomness unavailable"))?;
        let mut file_name = OsString::from(".");
        file_name.push(name);
        file_name.push(format!(
            ".lince-save-{}.tmp",
            random
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        ));
        let path = folder.join(file_name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && attempts < 8 => {
                attempts += 1
            }
            Err(error) => return Err(error),
        }
    }
}

fn replace(target: &Target, bytes: &[u8], expect: Option<u64>) -> SaveOutcome {
    let permissions = match open_existing(&target.path) {
        Ok(file) => {
            let metadata = match file.metadata() {
                Ok(metadata) => metadata,
                Err(error) => return SaveOutcome::Failed(error.to_string()),
            };
            if !metadata.is_file() {
                return SaveOutcome::Refused("This is not a file".into());
            }
            let Some(expect) = expect else {
                return SaveOutcome::Changed(EXISTS.into());
            };
            match hash_file(&file, FILE_LIMIT) {
                Ok(Some(hash)) if hash == expect => {}
                Ok(_) => return SaveOutcome::Changed(CHANGED.into()),
                Err(error) => return SaveOutcome::Failed(error.to_string()),
            }
            Some(metadata.permissions())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if expect.is_some() {
                return SaveOutcome::Changed(REMOVED.into());
            }
            None
        }
        Err(error) if is_link_loop(&error) => return SaveOutcome::Refused(OUTSIDE.into()),
        Err(error) => return SaveOutcome::Failed(error.to_string()),
    };
    let (temporary, mut file) = match temporary(&target.folder, &target.name) {
        Ok(created) => created,
        Err(error) => return SaveOutcome::Failed(error.to_string()),
    };
    let written = file
        .write_all(bytes)
        .and_then(|()| permissions.map_or(Ok(()), |permissions| file.set_permissions(permissions)))
        .and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = written.and_then(|()| std::fs::rename(&temporary, &target.path)) {
        let _ = std::fs::remove_file(&temporary);
        return SaveOutcome::Failed(error.to_string());
    }
    if let Err(error) = sync_folder(&target.folder) {
        tracing::warn!(%error, "A saved file's folder could not be flushed");
    }
    SaveOutcome::Accepted {
        hash: content_hash(bytes),
    }
}

fn create_exclusive(target: &Target, bytes: &[u8]) -> SaveOutcome {
    let mut file = match OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target.path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            return SaveOutcome::Changed(EXISTS.into());
        }
        Err(error) => return SaveOutcome::Failed(error.to_string()),
    };
    if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(&target.path);
        return SaveOutcome::Failed(error.to_string());
    }
    drop(file);
    if let Err(error) = sync_folder(&target.folder) {
        tracing::warn!(%error, "A new file's folder could not be flushed");
    }
    SaveOutcome::Accepted {
        hash: content_hash(bytes),
    }
}

fn is_link_loop(error: &io::Error) -> bool {
    #[cfg(target_os = "linux")]
    {
        error.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = error;
        false
    }
}

fn sync_folder(folder: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        File::open(folder)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = folder;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
