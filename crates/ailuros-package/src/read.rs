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

const CHUNK: usize = 64 * 1024;
const WALK_LIMIT: usize = 1 << 16;
const WALK_DEPTH: usize = 32;
const FILE_TYPE_MASK: u32 = 0o170000;
const REGULAR_FILE: u32 = 0o100000;

pub trait Source {
    fn members(&self) -> Result<Vec<String>>;
    fn open(&mut self, path: &str) -> Result<Box<dyn Read + '_>>;
    fn declared_size(&self, path: &str) -> Result<Option<u64>>;
}

pub struct Archive<R: Read + Seek> {
    archive: ZipArchive<R>,
}

impl Archive<File> {
    pub fn open_path(path: &Path) -> Result<Self> {
        Self::new(File::open(path)?)
    }
}

impl Archive<Cursor<Vec<u8>>> {
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        Self::new(Cursor::new(bytes))
    }
}

impl<R: Read + Seek> Archive<R> {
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
            if entry.unix_mode().is_some_and(|mode| {
                let kind = mode & FILE_TYPE_MASK;
                kind != 0 && kind != REGULAR_FILE
            }) {
                return Err(Error::NotRegularFile(name));
            }
        }
        Ok(Self { archive })
    }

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

pub struct Directory {
    root: PathBuf,
}

impl Directory {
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

pub struct Package {
    manifest: Manifest,
    limits: Limits,
}

enum Payload<'a> {
    Count,
    Verify,
    Collect(&'a mut Vec<Vec<u8>>),
    Preview(&'a mut dyn FnMut(&FileEntry, &[u8], bool)),
}

impl Package {
    pub fn load(source: &mut dyn Source, limits: Limits) -> Result<Package> {
        let package = Self::inventory(source, limits, true)?;
        package.stream(source, Payload::Count)?;
        Ok(package)
    }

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

    pub fn verify(&self, source: &mut dyn Source) -> Result<()> {
        self.stream(source, Payload::Verify)
    }

    pub fn validate(source: &mut dyn Source, limits: Limits) -> Result<Package> {
        let package = Self::inventory(source, limits, true)?;
        package.verify(source)?;
        Ok(package)
    }

    pub fn read_verified(
        source: &mut dyn Source,
        limits: Limits,
    ) -> Result<(Manifest, Vec<Vec<u8>>)> {
        let package = Self::inventory(source, limits, true)?;
        let mut members = Vec::with_capacity(package.files().len());
        package.stream(source, Payload::Collect(&mut members))?;
        Ok((package.manifest, members))
    }

    pub fn preview(
        source: &mut dyn Source,
        limits: Limits,
        mut visit: impl FnMut(&FileEntry, &[u8], bool),
    ) -> Result<Package> {
        let package = Self::inventory(source, limits, true)?;
        package.stream(source, Payload::Preview(&mut visit))?;
        Ok(package)
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    pub fn entry(&self) -> &PackagePath {
        &self.manifest.entry
    }

    pub fn files(&self) -> &[FileEntry] {
        &self.manifest.files
    }

    pub fn role(&self, path: &PackagePath) -> Option<Role> {
        self.manifest.file(path).map(|file| file.role)
    }

    pub fn inputs(&self, path: &PackagePath) -> Option<&[PackagePath]> {
        self.manifest
            .file(path)
            .and_then(|file| file.inputs.as_deref())
    }

    pub fn producer(&self, path: &PackagePath) -> Option<&str> {
        self.manifest
            .file(path)
            .and_then(|file| file.producer.as_deref())
    }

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

pub fn inspect_version(source: &mut dyn Source) -> Result<u64> {
    let bytes = read_manifest(source, Limits::DEFAULT)?;
    probe_version(&bytes)
}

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

pub(crate) fn corrupt(path: &str, error: std::io::Error) -> Error {
    Error::CorruptMember {
        path: path.to_owned(),
        detail: error.to_string(),
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

pub(crate) fn hex(digest: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(digest.len() * 2);
    for &byte in digest {
        out.push(char::from(DIGITS[(byte >> 4) as usize]));
        out.push(char::from(DIGITS[(byte & 15) as usize]));
    }
    out
}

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
