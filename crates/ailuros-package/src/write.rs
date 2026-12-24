use crate::error::{Error, Result};
use crate::limits::Limits;
use crate::manifest::{FileEntry, MANIFEST_NAME, Manifest, Role};
use crate::path::{PackagePath, case_fold};
use crate::read::{Archive, Package, Source, hex};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{Cursor, Read, Seek, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

pub const STAGING_SUFFIX: &str = ".staging";
const CHUNK: usize = 64 * 1024;
const MEMBER_MODE: u32 = 0o644;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub role: Role,
    pub bytes: Vec<u8>,
    pub inputs: Option<Vec<PackagePath>>,
    pub producer: Option<String>,
}

impl Member {
    pub fn plain(role: Role, bytes: Vec<u8>) -> Self {
        Self {
            role,
            bytes,
            inputs: None,
            producer: None,
        }
    }

    pub fn derived(bytes: Vec<u8>, inputs: Vec<PackagePath>, producer: String) -> Self {
        Self {
            role: Role::Derived,
            bytes,
            inputs: Some(inputs),
            producer: Some(producer),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub project: String,
    pub revision: String,
    pub entry: PackagePath,
    pub members: BTreeMap<PackagePath, Member>,
}

impl Snapshot {
    pub fn from_package(package: &Package, source: &mut dyn Source) -> Result<Self> {
        let limits = *package.limits();
        let manifest = package.manifest();
        let mut members = BTreeMap::new();
        let mut total: u64 = 0;
        for file in package.files() {
            let bytes = read_member(source, file, limits, &mut total)?;
            members.insert(
                file.path.clone(),
                Member {
                    role: file.role,
                    bytes,
                    inputs: file.inputs.clone(),
                    producer: file.producer.clone(),
                },
            );
        }
        Ok(Self {
            project: manifest.project.clone(),
            revision: manifest.revision.clone(),
            entry: manifest.entry.clone(),
            members,
        })
    }

    pub fn manifest(&self) -> Manifest {
        let files = self
            .members
            .iter()
            .map(|(path, member)| FileEntry {
                inputs: member.inputs.clone(),
                path: path.clone(),
                producer: member.producer.clone(),
                role: member.role,
                sha256: hex(&Sha256::digest(&member.bytes)),
            })
            .collect();
        Manifest::new(
            self.project.clone(),
            self.revision.clone(),
            self.entry.clone(),
            files,
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Expectation {
    pub project: Option<String>,
    pub revision: Option<String>,
}

impl Expectation {
    pub fn absent() -> Self {
        Self::default()
    }

    pub fn at(project: &str, revision: &str) -> Self {
        Self {
            project: Some(project.to_owned()),
            revision: Some(revision.to_owned()),
        }
    }

    fn describe(&self) -> String {
        match (&self.project, &self.revision) {
            (None, None) => "absent".to_owned(),
            (Some(project), None) => format!("{project}@any"),
            (None, Some(revision)) => format!("any@{revision}"),
            (Some(project), Some(revision)) => format!("{project}@{revision}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub project: String,
    pub revision: String,
    pub sha256: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interrupt {
    AfterStaging,
    AfterVerification,
    BeforeReplacement,
    AfterReplacement,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Completed(Receipt),
    Interrupted {
        at: Interrupt,
        receipt: Receipt,
        temporary: Option<PathBuf>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recovery {
    pub surviving: Receipt,
    pub surviving_at: PathBuf,
    pub stale_temporaries: Vec<PathBuf>,
}

pub fn write_snapshot(
    snapshot: &Snapshot,
    destination: &Path,
    expect: &Expectation,
    limits: Limits,
) -> Result<Receipt> {
    match run(snapshot, destination, expect, limits, None)? {
        Outcome::Completed(receipt) => Ok(receipt),
        Outcome::Interrupted { at, .. } => Err(Error::Indeterminate(format!(
            "{} interrupted at {at:?}",
            destination.display()
        ))),
    }
}

pub fn write_snapshot_interrupted(
    snapshot: &Snapshot,
    destination: &Path,
    expect: &Expectation,
    limits: Limits,
    at: Interrupt,
) -> Result<Outcome> {
    run(snapshot, destination, expect, limits, Some(at))
}

pub fn recover(destination: &Path, limits: Limits) -> Result<Recovery> {
    let temporaries = staging_siblings(destination)?;
    if let Some(receipt) = receipt_of(destination, limits) {
        return Ok(Recovery {
            surviving: receipt,
            surviving_at: destination.to_path_buf(),
            stale_temporaries: temporaries,
        });
    }
    let mut valid = Vec::new();
    let mut stale = Vec::new();
    for candidate in temporaries {
        match receipt_of(&candidate, limits) {
            Some(receipt) => valid.push((candidate, receipt)),
            None => stale.push(candidate),
        }
    }
    if valid.len() != 1 {
        return Err(Error::Indeterminate(destination.display().to_string()));
    }
    let (surviving_at, surviving) = valid.remove(0);
    stale.sort();
    Ok(Recovery {
        surviving,
        surviving_at,
        stale_temporaries: stale,
    })
}

pub fn discard_temporaries(destination: &Path, temporaries: &[PathBuf]) -> Result<()> {
    let expected = staging_prefix(destination)?;
    let parent = destination.parent().unwrap_or_else(|| Path::new("."));
    for temporary in temporaries {
        let same_directory = temporary.parent().unwrap_or_else(|| Path::new(".")) == parent;
        let named = temporary
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(&expected));
        if !same_directory || !named {
            return Err(Error::PathEscape(temporary.display().to_string()));
        }
        match std::fs::remove_file(temporary) {
            Ok(()) => (),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn run(
    snapshot: &Snapshot,
    destination: &Path,
    expect: &Expectation,
    limits: Limits,
    stop: Option<Interrupt>,
) -> Result<Outcome> {
    check_snapshot(snapshot, limits)?;
    let manifest = snapshot.manifest();
    let text = manifest.to_json()?;

    let (staged, file) = claim_staging(destination)?;
    let result = stage(snapshot, text.as_bytes(), file)
        .and_then(|()| finish(snapshot, destination, expect, limits, &staged, stop));
    match result {
        Ok(outcome) => Ok(outcome),
        Err(error) => {
            let _ = std::fs::remove_file(&staged);
            Err(error)
        }
    }
}

fn buffer_size(snapshot: &Snapshot, manifest: &[u8]) -> Option<usize> {
    const BUDGET: usize = 256 * 1024;
    let entries = std::iter::once((MANIFEST_NAME, manifest.len())).chain(
        snapshot.members.iter().map(|(p, m)| (p.as_str(), m.bytes.len())),
    );
    let mut size = 128usize;
    for (name, payload) in entries {
        size = size
            .checked_add(128)?
            .checked_add(name.len().checked_mul(2)?)?
            .checked_add(payload)?;
        if size > BUDGET {
            return None;
        }
    }
    Some(size)
}

fn stage(snapshot: &Snapshot, manifest: &[u8], mut file: File) -> Result<()> {
    if let Some(size) = buffer_size(snapshot, manifest) {
        let buffer = Cursor::new(Vec::with_capacity(size));
        let archive = encode(snapshot, manifest, buffer)?;
        file.write_all(archive.get_ref())?;
    } else {
        encode(snapshot, manifest, &mut file)?;
    }
    file.flush()?;
    file.sync_all()?;
    Ok(())
}

fn encode<W: Write + Seek>(snapshot: &Snapshot, manifest: &[u8], file: W) -> Result<W> {
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .unix_permissions(MEMBER_MODE);
    let mut writer = ZipWriter::new(file);
    writer.start_file(MANIFEST_NAME, options)?;
    writer.write_all(manifest)?;
    for (path, member) in &snapshot.members {
        writer.start_file(path.as_str(), options)?;
        writer.write_all(&member.bytes)?;
    }
    Ok(writer.finish()?)
}

fn finish(
    snapshot: &Snapshot,
    destination: &Path,
    expect: &Expectation,
    limits: Limits,
    staged: &Path,
    stop: Option<Interrupt>,
) -> Result<Outcome> {
    let receipt = Receipt {
        project: snapshot.project.clone(),
        revision: snapshot.revision.clone(),
        sha256: file_digest(staged, limits)?,
    };
    if stop == Some(Interrupt::AfterStaging) {
        return Ok(interrupted(Interrupt::AfterStaging, receipt, Some(staged)));
    }

    let mut archive = Archive::open_path(staged)?;
    Package::validate(&mut archive, limits)?;
    drop(archive);
    if stop == Some(Interrupt::AfterVerification) {
        return Ok(interrupted(
            Interrupt::AfterVerification,
            receipt,
            Some(staged),
        ));
    }

    check_destination(destination, expect, limits)?;
    if stop == Some(Interrupt::BeforeReplacement) {
        return Ok(interrupted(
            Interrupt::BeforeReplacement,
            receipt,
            Some(staged),
        ));
    }

    std::fs::rename(staged, destination)?;
    sync_directory(destination)?;
    if stop == Some(Interrupt::AfterReplacement) {
        return Ok(interrupted(Interrupt::AfterReplacement, receipt, None));
    }
    Ok(Outcome::Completed(receipt))
}

fn interrupted(at: Interrupt, receipt: Receipt, temporary: Option<&Path>) -> Outcome {
    Outcome::Interrupted {
        at,
        receipt,
        temporary: temporary.map(Path::to_path_buf),
    }
}

fn check_snapshot(snapshot: &Snapshot, limits: Limits) -> Result<()> {
    if snapshot.project.trim().is_empty() || snapshot.revision.trim().is_empty() {
        return Err(Error::MalformedManifest(
            "project and revision are required".to_owned(),
        ));
    }
    if snapshot.members.len() > limits.max_members {
        return Err(Error::LimitExceeded {
            limit: "max_members",
            at: snapshot.revision.clone(),
        });
    }
    let mut total: u64 = 0;
    let mut folded: BTreeMap<String, PackagePath> = BTreeMap::new();
    for (path, member) in &snapshot.members {
        if path.as_str().len() > limits.max_path_len {
            return Err(Error::LimitExceeded {
                limit: "max_path_len",
                at: path.to_string(),
            });
        }
        if let Some(other) = folded.insert(case_fold(path.as_str()), path.clone()) {
            return Err(Error::CaseCollision(other.to_string(), path.to_string()));
        }
        let size = member.bytes.len() as u64;
        if size > limits.max_member_bytes {
            return Err(Error::LimitExceeded {
                limit: "max_member_bytes",
                at: path.to_string(),
            });
        }
        total = total.saturating_add(size);
        if total > limits.max_total_expanded_bytes {
            return Err(Error::LimitExceeded {
                limit: "max_total_expanded_bytes",
                at: path.to_string(),
            });
        }
    }
    match snapshot.members.get(&snapshot.entry) {
        None => Err(Error::MissingMember(snapshot.entry.to_string())),
        Some(member) if member.role != Role::Source => {
            Err(Error::EntryNotSource(snapshot.entry.to_string()))
        }
        Some(_) => Ok(()),
    }
}

fn check_destination(destination: &Path, expect: &Expectation, limits: Limits) -> Result<()> {
    let found = match destination.try_exists() {
        Ok(false) => None,
        Ok(true) => Some(identity(destination, limits)),
        Err(error) => return Err(error.into()),
    };
    let expected = expect.describe();
    match found {
        None => {
            if expect.project.is_some() || expect.revision.is_some() {
                return Err(Error::DestinationConflict {
                    expected,
                    found: "absent".to_owned(),
                });
            }
            Ok(())
        }
        Some(found) => {
            let agrees = match &found {
                Some((project, revision)) => {
                    expect.project.as_deref() == Some(project.as_str())
                        && expect
                            .revision
                            .as_ref()
                            .is_none_or(|wanted| wanted == revision)
                }
                None => false,
            };
            if agrees {
                Ok(())
            } else {
                Err(Error::DestinationConflict {
                    expected,
                    found: match found {
                        Some((project, revision)) => format!("{project}@{revision}"),
                        None => "unreadable".to_owned(),
                    },
                })
            }
        }
    }
}

fn identity(destination: &Path, limits: Limits) -> Option<(String, String)> {
    let mut archive = Archive::open_path(destination).ok()?;
    let package = Package::load(&mut archive, limits).ok()?;
    let manifest = package.manifest();
    Some((manifest.project.clone(), manifest.revision.clone()))
}

fn receipt_of(path: &Path, limits: Limits) -> Option<Receipt> {
    let mut archive = Archive::open_path(path).ok()?;
    let package = Package::validate(&mut archive, limits).ok()?;
    drop(archive);
    let manifest = package.manifest();
    Some(Receipt {
        project: manifest.project.clone(),
        revision: manifest.revision.clone(),
        sha256: file_digest(path, limits).ok()?,
    })
}

fn staging_prefix(destination: &Path) -> Result<String> {
    let name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| Error::PathEscape(destination.display().to_string()))?;
    Ok(format!("{name}{STAGING_SUFFIX}"))
}

fn claim_staging(destination: &Path) -> Result<(PathBuf, File)> {
    let prefix = staging_prefix(destination)?;
    let parent = destination.parent().unwrap_or_else(|| Path::new("."));
    for attempt in 0..1024u32 {
        let candidate = parent.join(format!("{prefix}-{attempt}"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(error) => return Err(error.into()),
        }
    }
    Err(Error::LimitExceeded {
        limit: "staging attempts",
        at: destination.display().to_string(),
    })
}

fn staging_siblings(destination: &Path) -> Result<Vec<PathBuf>> {
    let prefix = staging_prefix(destination)?;
    let parent = destination.parent().unwrap_or_else(|| Path::new("."));
    let mut found = Vec::new();
    for child in std::fs::read_dir(parent)? {
        let child = child?;
        if child
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(&prefix))
        {
            found.push(child.path());
        }
    }
    found.sort();
    Ok(found)
}

fn file_digest(path: &Path, limits: Limits) -> Result<String> {
    let cap = limits
        .max_total_expanded_bytes
        .saturating_add(limits.max_manifest_bytes);
    let mut file = File::open(path)?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0u8; CHUNK];
    let mut total: u64 = 0;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > cap {
            return Err(Error::LimitExceeded {
                limit: "max_total_expanded_bytes",
                at: path.display().to_string(),
            });
        }
        digest.update(&buffer[..read]);
    }
    Ok(hex(&digest.finalize()))
}

fn read_member(
    source: &mut dyn Source,
    file: &FileEntry,
    limits: Limits,
    total: &mut u64,
) -> Result<Vec<u8>> {
    let path = file.path.to_string();
    let mut bytes = Vec::new();
    let mut reader = source
        .open(&path)?
        .take(limits.max_member_bytes.saturating_add(1));
    reader
        .read_to_end(&mut bytes)
        .map_err(|error| crate::read::corrupt(&path, error))?;
    if bytes.len() as u64 > limits.max_member_bytes {
        return Err(Error::LimitExceeded {
            limit: "max_member_bytes",
            at: path,
        });
    }
    *total = total.saturating_add(bytes.len() as u64);
    if *total > limits.max_total_expanded_bytes {
        return Err(Error::LimitExceeded {
            limit: "max_total_expanded_bytes",
            at: path,
        });
    }
    Ok(bytes)
}

fn sync_directory(destination: &Path) -> Result<()> {
    let parent = destination.parent().unwrap_or_else(|| Path::new("."));
    File::open(parent)?.sync_all()?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diverged {
    pub path: PackagePath,
    pub opened: Option<String>,
    pub ours: Option<String>,
    pub theirs: Option<String>,
}

impl Diverged {
    fn refusal(&self) -> Error {
        let path = self.path.as_str();
        match self.opened {
            Some(_) => Error::DestinationConflict {
                expected: format!("{path} as the opened revision declares it"),
                found: format!("{path} changed outside Lince"),
            },
            None => Error::DestinationConflict {
                expected: format!("no file at {path}"),
                found: format!("{path} written outside Lince"),
            },
        }
    }
}

pub fn unpacked_divergence(
    snapshot: &Snapshot,
    root: &Path,
    expect: &Expectation,
    limits: Limits,
) -> Result<Vec<Diverged>> {
    survey_unpacked(snapshot, root, expect, limits).map(|(_, diverged)| diverged)
}

fn survey_unpacked(
    snapshot: &Snapshot,
    root: &Path,
    expect: &Expectation,
    limits: Limits,
) -> Result<(BTreeMap<PackagePath, String>, Vec<Diverged>)> {
    check_snapshot(snapshot, limits)?;
    let manifest = snapshot.manifest();
    let occupied = root.join(MANIFEST_NAME).try_exists()?;
    let expected = expect.describe();
    let base = if occupied {
        let mut directory = crate::read::Directory::new(root)?;
        let package = Package::workspace_base(&mut directory, limits)?;
        let held = package.manifest();
        let agrees = expect.project.as_deref() == Some(held.project.as_str())
            && expect
                .revision
                .as_ref()
                .is_none_or(|wanted| *wanted == held.revision);
        if !agrees {
            return Err(Error::DestinationConflict {
                expected,
                found: format!("{}@{}", held.project, held.revision),
            });
        }
        package
            .files()
            .iter()
            .map(|file| (file.path.clone(), file.sha256.clone()))
            .collect::<BTreeMap<PackagePath, String>>()
    } else {
        if expect.project.is_some() || expect.revision.is_some() {
            return Err(Error::DestinationConflict {
                expected,
                found: "absent".to_owned(),
            });
        }
        BTreeMap::new()
    };
    let new: BTreeMap<&PackagePath, String> = manifest
        .files
        .iter()
        .map(|file| (&file.path, file.sha256.clone()))
        .collect();
    let on_disk = |path: &PackagePath| -> Result<Option<String>> {
        match File::open(root.join(path.as_str())) {
            Ok(file) => {
                let mut bytes = Vec::new();
                file.take(limits.max_member_bytes.saturating_add(1)).read_to_end(&mut bytes)?;
                if bytes.len() as u64 > limits.max_member_bytes {
                    return Err(Error::LimitExceeded {
                        limit: "max_member_bytes",
                        at: path.to_string(),
                    });
                }
                Ok(Some(hex(&Sha256::digest(&bytes))))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    };
    let mut diverged = Vec::new();
    for (path, declared) in &base {
        let found = on_disk(path)?;
        let unchanged = found.as_deref() == Some(declared.as_str());
        let already = found.is_some() && found.as_ref() == new.get(path);
        if !unchanged && !already {
            diverged.push(Diverged {
                path: path.clone(),
                opened: Some(declared.clone()),
                ours: new.get(path).cloned(),
                theirs: found,
            });
        }
    }
    for path in snapshot.members.keys() {
        if !base.contains_key(path)
            && let Some(found) = on_disk(path)?
            && Some(&found) != new.get(path)
        {
            diverged.push(Diverged {
                path: path.clone(),
                opened: None,
                ours: new.get(path).cloned(),
                theirs: Some(found),
            });
        }
    }
    Ok((base, diverged))
}

pub fn write_unpacked(
    snapshot: &Snapshot,
    root: &Path,
    expect: &Expectation,
    limits: Limits,
) -> Result<()> {
    write_unpacked_keeping(snapshot, root, expect, limits, &[])
}

pub fn write_unpacked_keeping(
    snapshot: &Snapshot,
    root: &Path,
    expect: &Expectation,
    limits: Limits,
    keep: &[Diverged],
) -> Result<()> {
    let (base, diverged) = survey_unpacked(snapshot, root, expect, limits)?;
    if let Some(unchosen) = diverged.iter().find(|one| !keep.contains(one)) {
        return Err(unchosen.refusal());
    }
    let text = snapshot.manifest().to_json()?;
    std::fs::create_dir_all(root)?;
    for (path, member) in &snapshot.members {
        replace_file(&root.join(path.as_str()), &member.bytes)?;
    }
    for path in base.keys() {
        if !snapshot.members.contains_key(path) {
            match std::fs::remove_file(root.join(path.as_str())) {
                Ok(()) => (),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                Err(error) => return Err(error.into()),
            }
        }
    }
    replace_file(&root.join(MANIFEST_NAME), text.as_bytes())
}

fn replace_file(target: &Path, bytes: &[u8]) -> Result<()> {
    let parent = target
        .parent()
        .ok_or_else(|| Error::Indeterminate(format!("{} has no directory", target.display())))?;
    std::fs::create_dir_all(parent)?;
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temporary = parent.join(format!(".{name}.lince-tmp"));
    let mut file = File::create(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&temporary, target)?;
    Ok(())
}
