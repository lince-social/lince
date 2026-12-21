//! Bounded readers for a packed `.ailuros` archive and for the same project unpacked.
//!
//! The Record asks for one rule set applied to packed and unpacked projects, so both sources
//! implement [`Source`] and every check lives in [`Package`]. A source answers three questions:
//! what regular members exist, what size each claims, and how to stream one. Nothing else.
//! The reader never trusts the claimed size — [`Package::load`] and [`Package::verify`] count
//! the bytes they actually stream and compare those counts with [`Limits`], so an archive that
//! claims one kilobyte and expands to a gigabyte is refused while it expands, not afterwards.
//!
//! **Why `open` takes `&mut self`.** Reading a member advances a cursor in the underlying file, so
//! an archive genuinely needs unique access while one member is streaming. Taking `&mut self` keeps
//! the returned reader a plain borrow of the source and lets a member stream once, start to end,
//! with no buffering of the whole member and no interior mutability.
//!
//! **What is refused at the container level.** An archive entry that is a directory, a link or any
//! other irregular member is refused by name, as is a compression method other than Stored and
//! Deflate, and a repeated member name — the ZIP central directory can carry `manifest.json` twice,
//! and the last one must never silently win. ZIP64 is read transparently by the `zip` crate. An
//! unpacked project is refused on the same terms: a link anywhere on a member's path, or a member
//! that is not a regular file.
//!
//! **Unrecognized versions.** [`inspect_version`] reads `format` and `version` only and returns the
//! version even when this crate cannot read it, so a caller can list members read-only instead of
//! converting anything.

use crate::error::{Error, Result};
use crate::limits::Limits;
use crate::manifest::{FileEntry, MANIFEST_NAME, Manifest, Role, probe_version};
use crate::path::{PackagePath, case_fold};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use zip::{CompressionMethod, ZipArchive};

/// The bytes one streaming step moves.
const CHUNK: usize = 64 * 1024;
/// The most members an unpacked project may hold before the walk itself is refused. The injected
/// [`Limits::max_members`] is checked afterwards, against the declared inventory.
const WALK_LIMIT: usize = 1 << 16;
/// The deepest directory nesting an unpacked project may use.
const WALK_DEPTH: usize = 32;
/// The bits of a unix mode that state the file type.
const FILE_TYPE_MASK: u32 = 0o170000;
/// The file type a payload member must have, when a mode states one at all.
const REGULAR_FILE: u32 = 0o100000;

/// One place a package's members can be read from.
pub trait Source {
    /// Every regular member, by its container-relative path. Includes `manifest.json`.
    fn members(&self) -> Result<Vec<String>>;
    /// Stream one member once, start to end.
    fn open(&mut self, path: &str) -> Result<Box<dyn Read + '_>>;
    /// The size the container claims for one member, when it claims one. Never trusted.
    fn declared_size(&self, path: &str) -> Result<Option<u64>>;
}

/// A packed `.ailuros` container.
pub struct Archive<R: Read + Seek> {
    archive: ZipArchive<R>,
}

impl Archive<File> {
    /// Open a container on disk.
    pub fn open_path(path: &Path) -> Result<Self> {
        Self::new(File::open(path)?)
    }
}

impl Archive<Cursor<Vec<u8>>> {
    /// Open a container already in memory.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        Self::new(Cursor::new(bytes))
    }
}

impl<R: Read + Seek> Archive<R> {
    /// Read the central directory and refuse every irregular member before exposing any entry.
    pub fn new(reader: R) -> Result<Self> {
        let archive = ZipArchive::new(reader)?;
        if archive.has_duplicate_names() {
            let dir_start = archive.central_directory_start();
            let mut reader = archive.into_inner();
            let name = repeated_name(&mut reader, dir_start)
                .unwrap_or_else(|| "a repeated central directory name".to_owned());
            return Err(Error::DuplicatePath(name));
        }
        for index in 0..archive.len() {
            let entry = archive.by_index_data(index)?;
            let name = entry.name()?.into_owned();
            if entry.is_symlink() {
                return Err(Error::Link(name));
            }
            if entry.is_dir() {
                return Err(Error::NotRegularFile(name));
            }
            match entry.compression() {
                CompressionMethod::Stored | CompressionMethod::Deflated => (),
                _ => return Err(Error::UnsupportedCompression(name)),
            }
            // A mode that states a file type must state the regular one.
            if entry.unix_mode().is_some_and(|mode| {
                let kind = mode & FILE_TYPE_MASK;
                kind != 0 && kind != REGULAR_FILE
            }) {
                return Err(Error::NotRegularFile(name));
            }
        }
        Ok(Self { archive })
    }

    /// The index of one member, or a named refusal.
    fn index(&self, path: &str) -> Result<usize> {
        self.archive
            .index_for_name(path)
            .ok_or_else(|| Error::MissingMember(path.to_owned()))
    }
}

impl<R: Read + Seek> Source for Archive<R> {
    fn members(&self) -> Result<Vec<String>> {
        let mut names = Vec::with_capacity(self.archive.len());
        for name in self.archive.file_names() {
            names.push(name?.into_owned());
        }
        names.sort();
        Ok(names)
    }

    fn open(&mut self, path: &str) -> Result<Box<dyn Read + '_>> {
        let index = self.index(path)?;
        Ok(Box::new(self.archive.by_index(index)?))
    }

    fn declared_size(&self, path: &str) -> Result<Option<u64>> {
        let index = self.index(path)?;
        Ok(Some(self.archive.by_index_data(index)?.size()))
    }
}

/// Whether `path`, relative to an unpacked project's root, is something a tool keeps beside the
/// project for itself and never a member: KiCad's per-user settings (`.kicad_prl`), lock files,
/// autosaves, backups and footprint cache, Cargo's `target/` under `firmware/`, and the sibling an
/// interrupted unpack leaves (`.lince-tmp`). A package never carries one, so a working directory
/// that holds one still opens as the revision its manifest names.
pub fn tool_local(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.ends_with(".kicad_prl")
        || name.ends_with(".lck")
        || name.ends_with(".lince-tmp")
        || name.starts_with("_autosave-")
        || name.ends_with("-backups")
        || name == "fp-info-cache"
        || (path.starts_with("firmware/")
            && path.split('/').any(|component| component == "target"))
}

/// The same project unpacked under a granted root directory.
pub struct Directory {
    root: PathBuf,
}

impl Directory {
    /// Take a root directory. The root itself must be a directory and must not be a link.
    pub fn new(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        let metadata = std::fs::symlink_metadata(&root)?;
        if metadata.is_symlink() {
            return Err(Error::Link(root.display().to_string()));
        }
        if !metadata.is_dir() {
            return Err(Error::NotRegularFile(root.display().to_string()));
        }
        Ok(Self { root })
    }

    /// Resolve a member path inside the root, refusing a link on any component so that no member
    /// can be read from outside the granted root.
    fn resolve(&self, path: &str) -> Result<PathBuf> {
        let package = PackagePath::read(path)?;
        let mut resolved = self.root.clone();
        let mut components = package.components().peekable();
        while let Some(component) = components.next() {
            resolved.push(component);
            let metadata = std::fs::symlink_metadata(&resolved)
                .map_err(|_| Error::MissingMember(path.to_owned()))?;
            if metadata.is_symlink() {
                return Err(Error::Link(path.to_owned()));
            }
            let last = components.peek().is_none();
            if last && !metadata.is_file() {
                return Err(Error::NotRegularFile(path.to_owned()));
            }
            if !last && !metadata.is_dir() {
                return Err(Error::NotRegularFile(path.to_owned()));
            }
        }
        Ok(resolved)
    }
}

impl Source for Directory {
    fn members(&self) -> Result<Vec<String>> {
        let mut names = Vec::new();
        let mut pending = vec![(self.root.clone(), String::new(), 0usize)];
        while let Some((directory, prefix, depth)) = pending.pop() {
            if depth > WALK_DEPTH {
                return Err(Error::LimitExceeded {
                    limit: "directory depth",
                    at: prefix,
                });
            }
            for child in std::fs::read_dir(&directory)? {
                let child = child?;
                // A name that is not UTF-8 is refused, never rewritten into one that is.
                let name = child
                    .file_name()
                    .to_str()
                    .ok_or_else(|| Error::PathEscape(child.path().display().to_string()))?
                    .to_owned();
                let relative = if prefix.is_empty() {
                    name
                } else {
                    format!("{prefix}/{name}")
                };
                // What a tool keeps beside the project for itself is never a member, and the walk
                // does not count it: the directory stays a place KiCad and Cargo work in.
                if tool_local(&relative) {
                    continue;
                }
                let metadata = std::fs::symlink_metadata(child.path())?;
                if metadata.is_symlink() {
                    return Err(Error::Link(relative));
                }
                if metadata.is_dir() {
                    pending.push((child.path(), relative, depth + 1));
                    continue;
                }
                if !metadata.is_file() {
                    return Err(Error::NotRegularFile(relative));
                }
                if names.len() >= WALK_LIMIT {
                    return Err(Error::LimitExceeded {
                        limit: "directory members",
                        at: relative,
                    });
                }
                names.push(relative);
            }
        }
        names.sort();
        Ok(names)
    }

    fn open(&mut self, path: &str) -> Result<Box<dyn Read + '_>> {
        let resolved = self.resolve(path)?;
        Ok(Box::new(File::open(resolved)?))
    }

    fn declared_size(&self, path: &str) -> Result<Option<u64>> {
        let resolved = self.resolve(path)?;
        Ok(Some(std::fs::symlink_metadata(resolved)?.len()))
    }
}

/// A version 1 package whose inventory has been resolved against its payload.
///
/// Holding one means: the manifest is version 1 and well formed; every path is usable and unique,
/// before and after case folding; the inventory and the regular payload members agree one for one;
/// `entry` names a source; every derived input exists; the derived graph is acyclic; and the actual
/// streamed size of every member is within the limits it was loaded with. It does **not** mean the
/// bytes match their digests — that is [`Package::verify`], and [`Package::validate`] is both.
pub struct Package {
    manifest: Manifest,
    limits: Limits,
}

/// All consumers count the same expanded bytes. A preview may describe a damaged
/// member, while an editor receives bytes only after every member has passed.
enum Payload<'a> {
    Count,
    Verify,
    Collect(&'a mut Vec<Vec<u8>>),
    Preview(&'a mut dyn FnMut(&FileEntry, &[u8], bool)),
}

impl Package {
    /// Read the inventory and resolve it against the payload.
    pub fn load(source: &mut dyn Source, limits: Limits) -> Result<Package> {
        let package = Self::inventory(source, limits, true)?;
        package.stream(source, Payload::Count)?;
        Ok(package)
    }

    /// The manifest is the base for a three-way comparison. Only the
    /// workspace survey may inspect a directory with additions or deletions.
    pub(crate) fn workspace_base(source: &mut Directory, limits: Limits) -> Result<Package> {
        let package = Self::inventory(source, limits, false)?;
        package.stream(source, Payload::Count)?;
        Ok(package)
    }

    fn inventory(source: &mut dyn Source, limits: Limits, exact: bool) -> Result<Package> {
        let members = source.members()?;
        if !members.iter().any(|name| name == MANIFEST_NAME) {
            return Err(Error::MissingMember(MANIFEST_NAME.to_owned()));
        }
        // The declared version picks the reader before any entry is typed or exposed.
        let manifest = Manifest::dispatch(&read_manifest(source, limits)?)?;

        if manifest.files.len() > limits.max_members {
            return Err(Error::LimitExceeded {
                limit: "max_members",
                at: manifest.revision.clone(),
            });
        }

        let mut declared: BTreeSet<PackagePath> = BTreeSet::new();
        let mut folded: BTreeMap<String, PackagePath> = BTreeMap::new();
        for file in &manifest.files {
            let path = file.path.clone();
            if path.as_str().len() > limits.max_path_len {
                return Err(Error::LimitExceeded {
                    limit: "max_path_len",
                    at: path.to_string(),
                });
            }
            if !declared.insert(path.clone()) {
                return Err(Error::DuplicatePath(path.to_string()));
            }
            if let Some(other) = folded.insert(case_fold(path.as_str()), path.clone()) {
                return Err(Error::CaseCollision(other.to_string(), path.to_string()));
            }
        }

        let mut payload: BTreeSet<PackagePath> = BTreeSet::new();
        for name in &members {
            if name == MANIFEST_NAME {
                continue;
            }
            let path = PackagePath::read(name)?;
            if path.as_str().len() > limits.max_path_len {
                return Err(Error::LimitExceeded {
                    limit: "max_path_len",
                    at: path.to_string(),
                });
            }
            if !payload.insert(path.clone()) {
                return Err(Error::DuplicatePath(path.to_string()));
            }
        }
        if exact {
            if let Some(missing) = declared.difference(&payload).next() {
                return Err(Error::MissingMember(missing.to_string()));
            }
            if let Some(extra) = payload.difference(&declared).next() {
                return Err(Error::UndeclaredMember(extra.to_string()));
            }
        }

        match manifest.file(&manifest.entry) {
            None => return Err(Error::MissingMember(manifest.entry.to_string())),
            Some(file) if file.role != Role::Source => {
                return Err(Error::EntryNotSource(manifest.entry.to_string()));
            }
            Some(_) => (),
        }

        for file in &manifest.files {
            for input in file.inputs.iter().flatten() {
                if !declared.contains(input) {
                    return Err(Error::MissingInput {
                        path: file.path.to_string(),
                        input: input.to_string(),
                    });
                }
            }
        }
        reject_cycles(&manifest)?;

        Ok(Package { manifest, limits })
    }

    /// Stream every member, hash it and compare with the declared digest.
    ///
    /// Enforces [`Limits::max_member_bytes`] and [`Limits::max_total_expanded_bytes`] while the
    /// bytes move, so an archive that expands beyond its bound is refused during expansion.
    pub fn verify(&self, source: &mut dyn Source) -> Result<()> {
        self.stream(source, Payload::Verify)
    }

    /// Load the inventory, then verify every member's bytes against it.
    pub fn validate(source: &mut dyn Source, limits: Limits) -> Result<Package> {
        let package = Self::inventory(source, limits, true)?;
        package.verify(source)?;
        Ok(package)
    }

    /// Read one immutable snapshot for editing. The returned bytes follow the manifest's
    /// file order. These are the very bytes counted and hashed, even for a directory whose
    /// contents can change between opens. A failure drops the entire pending snapshot.
    pub fn read_verified(
        source: &mut dyn Source,
        limits: Limits,
    ) -> Result<(Manifest, Vec<Vec<u8>>)> {
        let package = Self::inventory(source, limits, true)?;
        let mut members = Vec::with_capacity(package.files().len());
        package.stream(source, Payload::Collect(&mut members))?;
        Ok((package.manifest, members))
    }

    /// Inspect one bounded member at a time, reporting whether its digest matches. The
    /// visitor can see damaged members. Use it only to build a read-only preview, discarding
    /// the entire preview on error. Opening a design requires [Self::read_verified].
    pub fn preview(
        source: &mut dyn Source,
        limits: Limits,
        mut visit: impl FnMut(&FileEntry, &[u8], bool),
    ) -> Result<Package> {
        let package = Self::inventory(source, limits, true)?;
        package.stream(source, Payload::Preview(&mut visit))?;
        Ok(package)
    }

    /// The typed inventory.
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The bounds this package was loaded with.
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// The primary design.
    pub fn entry(&self) -> &PackagePath {
        &self.manifest.entry
    }

    /// Every declared member, ordered by path.
    pub fn files(&self) -> &[FileEntry] {
        &self.manifest.files
    }

    /// How one member's bytes arose.
    pub fn role(&self, path: &PackagePath) -> Option<Role> {
        self.manifest.file(path).map(|file| file.role)
    }

    /// The actual input paths of one derived member.
    pub fn inputs(&self, path: &PackagePath) -> Option<&[PackagePath]> {
        self.manifest
            .file(path)
            .and_then(|file| file.inputs.as_deref())
    }

    /// The producing tool and version of one derived member.
    pub fn producer(&self, path: &PackagePath) -> Option<&str> {
        self.manifest
            .file(path)
            .and_then(|file| file.producer.as_deref())
    }

    /// Stream every declared member, counting actual bytes against the limits, and optionally
    /// comparing the computed digest with the declared one.
    fn stream(&self, source: &mut dyn Source, mut payload: Payload<'_>) -> Result<()> {
        let compare = !matches!(payload, Payload::Count);
        let keep = matches!(payload, Payload::Collect(_) | Payload::Preview(_));
        let mut buffer = vec![0u8; CHUNK];
        let mut bytes = Vec::new();
        let mut total: u64 = 0;
        for file in &self.manifest.files {
            let path = file.path.to_string();
            let mut digest = Sha256::new();
            let mut size: u64 = 0;
            bytes.clear();
            let mut reader = source.open(&path)?;
            loop {
                let read = reader
                    .read(&mut buffer)
                    .map_err(|error| corrupt(&path, error))?;
                if read == 0 {
                    break;
                }
                let count = read as u64;
                if count > self.limits.max_member_bytes - size {
                    return Err(Error::LimitExceeded {
                        limit: "max_member_bytes",
                        at: path,
                    });
                }
                if count > self.limits.max_total_expanded_bytes - total {
                    return Err(Error::LimitExceeded {
                        limit: "max_total_expanded_bytes",
                        at: path,
                    });
                }
                size += count;
                total += count;
                if compare {
                    digest.update(&buffer[..read]);
                }
                if keep {
                    bytes.extend_from_slice(&buffer[..read]);
                }
            }
            drop(reader);
            if compare {
                let actual = hex(&digest.finalize());
                if let Payload::Preview(visit) = &mut payload {
                    visit(file, &bytes, actual == file.sha256);
                } else if actual != file.sha256 {
                    return Err(Error::DigestMismatch {
                        path,
                        declared: file.sha256.clone(),
                        actual,
                    });
                } else if let Payload::Collect(members) = &mut payload {
                    members.push(std::mem::take(&mut bytes));
                }
            }
        }
        Ok(())
    }
}

/// Read `format` and `version` without typing anything else, so an unrecognized version stays
/// available for inspection.
pub fn inspect_version(source: &mut dyn Source) -> Result<u64> {
    let bytes = read_manifest(source, Limits::DEFAULT)?;
    probe_version(&bytes)
}

/// Read `manifest.json` bounded by [`Limits::max_manifest_bytes`].
fn read_manifest(source: &mut dyn Source, limits: Limits) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut reader = source
        .open(MANIFEST_NAME)?
        .take(limits.max_manifest_bytes.saturating_add(1));
    reader.read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limits.max_manifest_bytes {
        return Err(Error::LimitExceeded {
            limit: "max_manifest_bytes",
            at: MANIFEST_NAME.to_owned(),
        });
    }
    Ok(bytes)
}

/// Depth-first search over the derived input edges, reporting the first cycle in visit order.
fn reject_cycles(manifest: &Manifest) -> Result<()> {
    let mut edges: BTreeMap<&PackagePath, &[PackagePath]> = BTreeMap::new();
    for file in &manifest.files {
        if let Some(inputs) = file.inputs.as_deref() {
            edges.insert(&file.path, inputs);
        }
    }
    let mut done: BTreeSet<&PackagePath> = BTreeSet::new();
    for start in edges.keys().copied().collect::<Vec<_>>() {
        if done.contains(start) {
            continue;
        }
        let mut stack: Vec<(&PackagePath, usize)> = vec![(start, 0)];
        let mut open: Vec<&PackagePath> = vec![start];
        while let Some((node, position)) = stack.pop() {
            let inputs = edges.get(node).copied().unwrap_or_default();
            match inputs.get(position) {
                None => {
                    open.pop();
                    done.insert(node);
                }
                Some(input) => {
                    stack.push((node, position + 1));
                    if let Some(at) = open.iter().position(|seen| *seen == input) {
                        let mut cycle: Vec<String> =
                            open[at..].iter().map(|path| path.to_string()).collect();
                        cycle.push(input.to_string());
                        return Err(Error::DerivedCycle(cycle));
                    }
                    if !done.contains(input) && edges.contains_key(input) {
                        stack.push((input, 0));
                        open.push(input);
                    }
                }
            }
        }
    }
    Ok(())
}

/// A read that failed part way through one member, named by that member.
pub(crate) fn corrupt(path: &str, error: std::io::Error) -> Error {
    Error::CorruptMember {
        path: path.to_owned(),
        detail: error.to_string(),
    }
}

/// SHA-256 of an entire original member, in the manifest's spelling.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// Lowercase hexadecimal, the only spelling a manifest digest may use.
/// Encode directly into one allocation even on a many-member readback.
pub(crate) fn hex(digest: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(digest.len() * 2);
    for &byte in digest {
        out.push(char::from(DIGITS[(byte >> 4) as usize]));
        out.push(char::from(DIGITS[(byte & 15) as usize]));
    }
    out
}

/// Walk the raw central directory to name the member that occurs more than once.
///
/// `zip` keeps one entry per name, so the repeated name is not reachable through its API; this
/// reads the 46-byte central directory headers directly, on the refusal path only.
fn repeated_name<R: Read + Seek>(reader: &mut R, dir_start: u64) -> Option<String> {
    reader.seek(SeekFrom::Start(dir_start)).ok()?;
    let mut seen = BTreeSet::new();
    let mut header = [0u8; 46];
    for _ in 0..WALK_LIMIT {
        if reader.read_exact(&mut header).is_err() || header[..4] != [0x50, 0x4b, 0x01, 0x02] {
            return None;
        }
        let name_len = u16::from_le_bytes([header[28], header[29]]) as usize;
        let extra_len = u16::from_le_bytes([header[30], header[31]]) as usize;
        let comment_len = u16::from_le_bytes([header[32], header[33]]) as usize;
        let mut name = vec![0u8; name_len];
        reader.read_exact(&mut name).ok()?;
        let skip = (extra_len + comment_len) as i64;
        reader.seek(SeekFrom::Current(skip)).ok()?;
        let name = String::from_utf8_lossy(&name).into_owned();
        if !seen.insert(name.clone()) {
            return Some(name);
        }
    }
    None
}

#[cfg(test)]
mod member_digest_tests {
    use super::*;

    #[test]
    fn manifest_spelling_keeps_leading_zeroes_and_every_nibble() {
        let bytes: Vec<_> = (0u8..=255).collect();
        let expected: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex(&bytes), expected);
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
