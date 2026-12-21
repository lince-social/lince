//! Writing one accepted revision, and recovering from a write that was cut short.
//!
//! [`write_snapshot`] performs exactly the sequence the Record demands, in this order:
//!
//! 1. Build the manifest, computing every digest over the exact bytes that will be written.
//! 2. Write the container to a **temporary sibling** of the destination, in the same directory, so
//!    the later replacement is a same-filesystem rename. The staging name is claimed with
//!    `create_new`, which also fences a second writer out of the same name.
//! 3. Flush and `sync_all` the staged file, then reopen it and run [`Package::validate`] over it,
//!    so nothing is published that this crate's own reader would refuse.
//! 4. Recheck the expected destination identity against [`Expectation`] and refuse with
//!    [`Error::DestinationConflict`] when the destination does not hold what the caller said it
//!    expected to replace.
//! 5. Rename the staged file over the destination, then `sync_all` the containing directory.
//! 6. Return the [`Receipt`]: project, revision and the SHA-256 of the complete archive bytes.
//!
//! On any refusal the destination is untouched and the staged sibling this call created is removed,
//! so a rejection publishes nothing.
//!
//! **Authority.** The caller must state what it expects to replace. A grant to read a dropped
//! project never implies authority to overwrite it, so an [`Expectation`] naming nothing refuses to
//! replace an existing destination, and an expectation naming a different project or revision than
//! the destination holds is a conflict rather than an overwrite.
//!
//! **The interruption seam.** [`write_snapshot_interrupted`] stops the same sequence at one of the
//! four points the Record names and reports an [`Outcome`]. It is a public, unconditional test seam
//! because the interface driver that exercises `package_recovery` lives in another crate; it
//! performs no partial publication of its own — before the rename the destination still holds the
//! previous revision, and after the rename the new snapshot is already durable.
//!
//! **Recovery.** [`recover`] inspects the destination and any leftover staging sibling, validates
//! each and names the complete surviving snapshot by digest. It deletes nothing; removing leftovers
//! is a separate, explicit [`discard_temporaries`].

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

/// The suffix every staging sibling carries, so [`recover`] can find leftovers.
pub const STAGING_SUFFIX: &str = ".staging";
/// The bytes one streaming step moves.
const CHUNK: usize = 64 * 1024;
/// The permissions every member is written with, matching the reference archives.
const MEMBER_MODE: u32 = 0o644;

/// One member of a snapshot, with the bytes that will be written for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// How these bytes arose.
    pub role: Role,
    /// The exact bytes to write. The digest is computed over these.
    pub bytes: Vec<u8>,
    /// The actual input paths, required for `derived` and refused otherwise.
    pub inputs: Option<Vec<PackagePath>>,
    /// The producing tool and version, required for `derived` and refused otherwise.
    pub producer: Option<String>,
}

impl Member {
    /// A non-derived member.
    pub fn plain(role: Role, bytes: Vec<u8>) -> Self {
        Self {
            role,
            bytes,
            inputs: None,
            producer: None,
        }
    }

    /// A `derived` member with its actual inputs and producing tool.
    pub fn derived(bytes: Vec<u8>, inputs: Vec<PackagePath>, producer: String) -> Self {
        Self {
            role: Role::Derived,
            bytes,
            inputs: Some(inputs),
            producer: Some(producer),
        }
    }
}

/// One accepted revision, ready to be written. Members are keyed by path, so their order and
/// uniqueness are settled before anything is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    /// The stable project identifier, preserved across revisions.
    pub project: String,
    /// The immutable revision identifier for these contents.
    pub revision: String,
    /// The primary design, which must be a `source` member of this snapshot.
    pub entry: PackagePath,
    /// Every payload member, excluding the manifest.
    pub members: BTreeMap<PackagePath, Member>,
}

impl Snapshot {
    /// Read a complete snapshot back out of a validated package, so an unchanged revision can be
    /// written again byte for byte. Member bytes are read through the given source, bounded by the
    /// same limits the package was loaded with.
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

    /// The manifest this snapshot publishes, with every digest over the exact bytes to be written.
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

/// What the caller expects the destination to hold before it is replaced.
///
/// Both fields empty means the caller expects no destination at all. A caller that intends to
/// replace an existing revision must name the project it is replacing, and may also name the exact
/// revision it read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Expectation {
    /// The project identifier the destination must already hold.
    pub project: Option<String>,
    /// The revision identifier the destination must already hold.
    pub revision: Option<String>,
}

impl Expectation {
    /// The destination must not exist.
    pub fn absent() -> Self {
        Self::default()
    }

    /// The destination must hold exactly this project and revision.
    pub fn at(project: &str, revision: &str) -> Self {
        Self {
            project: Some(project.to_owned()),
            revision: Some(revision.to_owned()),
        }
    }

    /// How this expectation reads in a conflict.
    fn describe(&self) -> String {
        match (&self.project, &self.revision) {
            (None, None) => "absent".to_owned(),
            (Some(project), None) => format!("{project}@any"),
            (None, Some(revision)) => format!("any@{revision}"),
            (Some(project), Some(revision)) => format!("{project}@{revision}"),
        }
    }
}

/// What one durable write published.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    /// The stable project identifier.
    pub project: String,
    /// The immutable revision identifier.
    pub revision: String,
    /// SHA-256 over the complete archive bytes, lowercase hexadecimal.
    pub sha256: String,
}

/// Where a deliberately interrupted write stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interrupt {
    /// After the staged file is flushed and synced, before it is validated.
    AfterStaging,
    /// After the staged file is reopened and validated, before the identity recheck.
    AfterVerification,
    /// After the identity recheck, immediately before the replacement.
    BeforeReplacement,
    /// After a confirmed durable replacement, before the receipt is recorded.
    AfterReplacement,
}

/// The result of an interrupted write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The whole sequence ran.
    Completed(Receipt),
    /// The sequence stopped at `at`. `temporary` is the staged sibling left behind, if the
    /// replacement had not happened yet.
    Interrupted {
        /// Where it stopped.
        at: Interrupt,
        /// The receipt of the staged snapshot, so it can be identified by digest.
        receipt: Receipt,
        /// The staged sibling still on disk, when the replacement had not yet happened.
        temporary: Option<PathBuf>,
    },
}

/// What survived an interrupted write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recovery {
    /// The one complete snapshot, identified by digest.
    pub surviving: Receipt,
    /// Where that snapshot is: the destination itself, or the staging sibling that must be
    /// promoted. Never listed among the stale temporaries.
    pub surviving_at: PathBuf,
    /// Staging siblings left behind, none of which is the surviving snapshot. Nothing is deleted;
    /// see [`discard_temporaries`].
    pub stale_temporaries: Vec<PathBuf>,
}

/// Write one accepted revision durably, or publish nothing.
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

/// The same sequence, stopped at one of the four points the Record names. A test seam: it publishes
/// nothing partially, and the outcome says exactly what is on disk.
pub fn write_snapshot_interrupted(
    snapshot: &Snapshot,
    destination: &Path,
    expect: &Expectation,
    limits: Limits,
    at: Interrupt,
) -> Result<Outcome> {
    run(snapshot, destination, expect, limits, Some(at))
}

/// Identify the complete surviving snapshot after an interrupted write.
///
/// Inspects the destination and every staging sibling, validates each, and names the one complete
/// snapshot by digest. A valid destination always wins; otherwise exactly one valid staging file
/// must remain, or the situation is [`Error::Indeterminate`] and nothing is guessed.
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

/// Remove staging siblings the caller has decided to discard.
///
/// Refuses any path that is not a staging sibling of this destination, so a recovery can never be
/// talked into deleting a project.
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

/// The whole durability sequence, optionally stopped at one point.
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

/// A small stored ZIP can patch its member headers in memory. Count the two
/// copies of each name, leave room for both headers and the directory footer,
/// and stream larger snapshots directly to disk as before.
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

/// Write the container to the staged file, then flush and sync it.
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

/// Both paths use the same seekable encoder. In particular they write the
/// same local headers and central directory, with no data descriptors.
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

/// Validate the staged file, recheck the destination identity, replace and sync.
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

/// Package one interruption point as an outcome.
fn interrupted(at: Interrupt, receipt: Receipt, temporary: Option<&Path>) -> Outcome {
    Outcome::Interrupted {
        at,
        receipt,
        temporary: temporary.map(Path::to_path_buf),
    }
}

/// Refuse a snapshot that breaks a bound or a role rule before anything is written.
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
    // The reader refuses an archive whose members fold together, because a case-insensitive file
    // system would merge them into one file on extraction. The writer refuses the same snapshot
    // here, before a byte is written: a package Lince saves has to be one Lince can reopen, and a
    // `BTreeMap` key only rules out paths that are equal, not paths that collide.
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

/// Recheck what the destination holds against what the caller said it expected to replace.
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

/// The project and revision an existing destination holds, when it can be read at all.
fn identity(destination: &Path, limits: Limits) -> Option<(String, String)> {
    let mut archive = Archive::open_path(destination).ok()?;
    let package = Package::load(&mut archive, limits).ok()?;
    let manifest = package.manifest();
    Some((manifest.project.clone(), manifest.revision.clone()))
}

/// The receipt of a complete, fully verified container at `path`.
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

/// The name every staging sibling of this destination starts with.
fn staging_prefix(destination: &Path) -> Result<String> {
    let name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| Error::PathEscape(destination.display().to_string()))?;
    Ok(format!("{name}{STAGING_SUFFIX}"))
}

/// Claim an unused staging sibling in the destination's own directory.
///
/// `create_new` makes the claim the fence: a second writer aiming at the same destination cannot
/// take a name this writer already holds.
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

/// Every staging sibling currently beside this destination, sorted.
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

/// SHA-256 over the complete bytes of one container, bounded so a recovery cannot be made to read
/// an unbounded file.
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

/// Read one member's bytes through a source, bounded by the same limits.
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

/// Sync the directory that holds the destination, so the rename itself is durable.
fn sync_directory(destination: &Path) -> Result<()> {
    let parent = destination.parent().unwrap_or_else(|| Path::new("."));
    File::open(parent)?.sync_all()?;
    Ok(())
}

/// One member an unpacked working directory and the revision about to be written disagree on,
/// because something outside Lince changed it since the directory's revision was written.
///
/// The three digests are what a builder chooses between: what the directory's revision declared,
/// what Lince would write, and what is on disk now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diverged {
    /// The member's logical path.
    pub path: PackagePath,
    /// The digest the directory's `manifest.json` declares; `None` where it names no such member.
    pub opened: Option<String>,
    /// The digest this write would leave; `None` where the new revision drops the member.
    pub ours: Option<String>,
    /// The digest on disk now; `None` where the file is gone.
    pub theirs: Option<String>,
}

impl Diverged {
    /// The refusal for writing over this member unasked.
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

/// What writing `snapshot` into `root` would overwrite that Lince did not write, read without
/// writing anything.
///
/// Checks the directory's project and revision against `expect` first, exactly as
/// [`write_unpacked`] does, and answers every member edited, removed or added outside Lince since
/// that revision whose disk bytes differ from what the write would leave. An empty answer means
/// [`write_unpacked`] would write.
pub fn unpacked_divergence(
    snapshot: &Snapshot,
    root: &Path,
    expect: &Expectation,
    limits: Limits,
) -> Result<Vec<Diverged>> {
    survey_unpacked(snapshot, root, expect, limits).map(|(_, diverged)| diverged)
}

/// The directory's own member digests, and what it holds that Lince did not write.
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

/// Write one accepted revision into an unpacked working directory under `root`, at the same
/// logical paths, so KiCad, Cargo and other tools keep working on it.
///
/// The directory stays a working directory: a file no manifest names (a KiCad `.kicad_prl`, a
/// Cargo `target/`) is never touched. What the directory holds is checked first, and nothing is
/// written unless every check passes:
/// - an existing directory must hold the project and revision `expect` names, read from its
///   `manifest.json`; an absent or empty one only when `expect` names none;
/// - a member of that revision must still hold the bytes its manifest declares, or already hold
///   the new bytes: one edited outside Lince since is an external change, refused by name rather
///   than overwritten ([`unpacked_divergence`] lists them all, with both alternatives).
///
/// Each member is then replaced on its own through a synced sibling and a rename, a member the
/// new revision drops is removed, and `manifest.json` is replaced last, so the directory names
/// the new revision only once every byte it lists is in place.
pub fn write_unpacked(
    snapshot: &Snapshot,
    root: &Path,
    expect: &Expectation,
    limits: Limits,
) -> Result<()> {
    write_unpacked_keeping(snapshot, root, expect, limits, &[])
}

/// [`write_unpacked`], overwriting the outside changes a builder chose to replace with Lince's.
///
/// `keep` names those choices exactly as [`unpacked_divergence`] showed them. A change is
/// overwritten only while the disk still holds the bytes it was shown with: one that changed
/// again since, or one never shown, is refused as [`write_unpacked`] refuses it.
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

/// Replace one file through a synced sibling and a rename, creating its directory.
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
