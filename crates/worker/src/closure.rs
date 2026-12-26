use std::collections::BTreeMap;
#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::io;
#[cfg(target_os = "linux")]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::launcher::{Input, MAX_INPUTS};
use crate::limits::MIB;
use crate::sealed::SealedBlob;
use crate::staging::plain_name;
use crate::tool::profile::{Profile, native};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Closure {
    members: BTreeMap<String, Vec<u8>>,
    order: Vec<String>,
    tree: BTreeMap<String, Vec<u8>>,
    tree_order: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limitsx {
    pub max_files: usize,
    pub max_total_bytes: u64,
    pub max_file_bytes: u64,
    pub max_path_len: usize,
}

impl Limitsx {
    pub const DEFAULT: Limitsx = Limitsx {
        max_files: MAX_INPUTS,
        max_total_bytes: 64 * MIB,
        max_file_bytes: 16 * MIB,
        max_path_len: 255,
    };
}

impl Default for Limitsx {
    fn default() -> Limitsx {
        Limitsx::DEFAULT
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Excess {
    Files { limit: usize, found: usize },
    Total { limit: u64, found: u64 },
    File {
        name: String,
        limit: u64,
        found: u64,
    },
    Missing { name: String },
    Unavailable { profile: String },
    Path { path: String, why: String },
}

impl Excess {
    pub fn words(&self) -> String {
        match self {
            Excess::Files { limit, found } => {
                format!("{found} files, past the limit of {limit} input handles")
            }
            Excess::Total { limit, found } => {
                format!("{found} bytes in all, past the limit of {limit}")
            }
            Excess::File { name, limit, found } => {
                format!("{name} is {found} bytes, past the limit of {limit}")
            }
            Excess::Missing { name } => format!("{name} is not a member of the closure"),
            Excess::Unavailable { profile } => profile.clone(),
            Excess::Path { path, why } => format!("{path:?} cannot travel in a tree: {why}"),
        }
    }
}

impl Closure {
    pub fn new() -> Closure {
        Closure::default()
    }

    pub fn add(&mut self, name: &str, bytes: Vec<u8>) -> Result<(), Excess> {
        let usable = plain_name(name)
            && name.len() <= 255
            && name
                .bytes()
                .all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\');
        if !usable || self.members.contains_key(name) {
            return Err(Excess::Missing { name: name.into() });
        }
        let found = bytes.len() as u64;
        if found > Limitsx::DEFAULT.max_file_bytes {
            return Err(Excess::File {
                name: name.into(),
                limit: Limitsx::DEFAULT.max_file_bytes,
                found,
            });
        }
        self.members.insert(name.to_string(), bytes);
        self.order.push(name.to_string());
        Ok(())
    }

    pub fn names(&self) -> Vec<&str> {
        self.order.iter().map(String::as_str).collect()
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.members.get(name).map(Vec::as_slice)
    }

    pub fn total_bytes(&self) -> u64 {
        self.members.values().map(|bytes| bytes.len() as u64).sum()
    }

    pub fn check(&self, limits: &Limitsx) -> Result<(), Excess> {
        let handles = limits.max_files.min(MAX_INPUTS);
        if self.order.len() > handles {
            return Err(Excess::Files {
                limit: handles,
                found: self.order.len(),
            });
        }
        let total = self.total_bytes();
        if total > limits.max_total_bytes {
            return Err(Excess::Total {
                limit: limits.max_total_bytes,
                found: total,
            });
        }
        for name in &self.order {
            let found = self.members[name].len() as u64;
            if found > limits.max_file_bytes {
                return Err(Excess::File {
                    name: name.clone(),
                    limit: limits.max_file_bytes,
                    found,
                });
            }
        }
        Ok(())
    }

    pub fn seal(&self, limits: &Limitsx) -> Result<Vec<Input>, Excess> {
        self.check(limits)?;
        let mut inputs = Vec::with_capacity(self.order.len());
        for name in &self.order {
            let blob = SealedBlob::from_bytes(name, &self.members[name]).map_err(|e| {
                Excess::Unavailable {
                    profile: format!("sealed memory is unavailable for {name}: {e}"),
                }
            })?;
            inputs.push(Input::Sealed(blob));
        }
        Ok(inputs)
    }

    pub fn bundle(&self, name: &str) -> Result<Input, Excess> {
        if !plain_name(name) {
            return Err(Excess::Missing { name: name.into() });
        }
        let bytes = self.bundled()?;
        let blob = SealedBlob::from_bytes(name, &bytes).map_err(|e| Excess::Unavailable {
            profile: format!("sealed memory is unavailable for {name}: {e}"),
        })?;
        Ok(Input::Sealed(blob))
    }

    pub fn bundled(&self) -> Result<Vec<u8>, Excess> {
        let total = self.total_bytes();
        if total > Limitsx::DEFAULT.max_total_bytes {
            return Err(Excess::Total {
                limit: Limitsx::DEFAULT.max_total_bytes,
                found: total,
            });
        }
        let mut bytes = Vec::with_capacity(total as usize + 64 * self.order.len() + 32);
        bytes.extend_from_slice(MAGIC.as_bytes());
        bytes.push(b'\n');
        bytes.extend_from_slice(self.order.len().to_string().as_bytes());
        bytes.push(b'\n');
        for member in &self.order {
            bytes.extend_from_slice(self.members[member].len().to_string().as_bytes());
            bytes.push(b' ');
            bytes.extend_from_slice(member.as_bytes());
            bytes.push(b'\n');
        }
        bytes.push(b'\n');
        for member in &self.order {
            bytes.extend_from_slice(&self.members[member]);
        }
        Ok(bytes)
    }


    pub fn add_at(&mut self, path: &str, bytes: Vec<u8>) -> Result<(), Excess> {
        let refuse = |why: &str| {
            Err(Excess::Path {
                path: path.to_string(),
                why: why.to_string(),
            })
        };
        if path.is_empty() {
            return refuse("it is empty");
        }
        if path.len() > Limitsx::DEFAULT.max_path_len {
            return Err(Excess::Path {
                path: path.to_string(),
                why: format!(
                    "it is {} bytes, past the limit of {}",
                    path.len(),
                    Limitsx::DEFAULT.max_path_len
                ),
            });
        }
        if path.starts_with('/') {
            return refuse("it is absolute, and only a relative path can travel");
        }
        if path.ends_with('/') {
            return refuse("it ends with a separator, so it names a directory and not a file");
        }
        if path.len() >= 2 && path.as_bytes()[1] == b':' {
            return refuse("it names a drive");
        }
        if path.contains('\\') {
            return refuse("it holds a backslash, which is not a separator here");
        }
        for part in path.split('/') {
            if part.is_empty() {
                return refuse("it holds an empty component");
            }
            if part == "." {
                return refuse("it holds a `.` component");
            }
            if part == ".." {
                return refuse("it holds a `..` component, which would escape the root");
            }
            if part.len() > 255 {
                return refuse("one of its components is past 255 bytes");
            }
        }
        if !path
            .bytes()
            .all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\')
        {
            return refuse("it is not printable ASCII without whitespace");
        }
        if self.tree.contains_key(path) {
            return refuse("it was already added, and a member is added once");
        }
        let found = bytes.len() as u64;
        if found > Limitsx::DEFAULT.max_file_bytes {
            return Err(Excess::File {
                name: path.to_string(),
                limit: Limitsx::DEFAULT.max_file_bytes,
                found,
            });
        }
        self.tree.insert(path.to_string(), bytes);
        self.tree_order.push(path.to_string());
        Ok(())
    }

    pub fn tree_names(&self) -> Vec<&str> {
        self.tree_order.iter().map(String::as_str).collect()
    }

    pub fn tree_len(&self) -> usize {
        self.tree_order.len()
    }

    pub fn tree_get(&self, path: &str) -> Option<&[u8]> {
        self.tree.get(path).map(Vec::as_slice)
    }

    #[cfg(not(target_os = "linux"))]
    pub fn stage_into(&self, root: &Path, _: &Limitsx) -> Result<Vec<PathBuf>, Excess> {
        Err(Excess::Path {
            path: root.display().to_string(),
            why: crate::unsupported::REASON.into(),
        })
    }

    pub fn tree_bytes(&self) -> u64 {
        self.tree.values().map(|bytes| bytes.len() as u64).sum()
    }

    pub fn check_tree(&self, limits: &Limitsx) -> Result<(), Excess> {
        if self.tree_order.len() > limits.max_files {
            return Err(Excess::Files {
                limit: limits.max_files,
                found: self.tree_order.len(),
            });
        }
        let total = self.total_bytes() + self.tree_bytes();
        if total > limits.max_total_bytes {
            return Err(Excess::Total {
                limit: limits.max_total_bytes,
                found: total,
            });
        }
        for path in &self.tree_order {
            if path.len() > limits.max_path_len {
                return Err(Excess::Path {
                    path: path.clone(),
                    why: format!(
                        "it is {} bytes, past the limit of {}",
                        path.len(),
                        limits.max_path_len
                    ),
                });
            }
            let found = self.tree[path].len() as u64;
            if found > limits.max_file_bytes {
                return Err(Excess::File {
                    name: path.clone(),
                    limit: limits.max_file_bytes,
                    found,
                });
            }
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    pub fn stage_into(&self, root: &Path, limits: &Limitsx) -> Result<Vec<PathBuf>, Excess> {
        self.check_tree(limits)?;
        let mut written = Vec::with_capacity(self.tree_order.len());
        for path in &self.tree_order {
            let failed = |e: &io::Error| Excess::Path {
                path: path.clone(),
                why: e.to_string(),
            };
            let parts: Vec<&str> = path.split('/').collect();
            let mut at = root.to_path_buf();
            for part in &parts[..parts.len() - 1] {
                if part.is_empty() || *part == "." || *part == ".." || part.contains('\\') {
                    return Err(Excess::Path {
                        path: path.clone(),
                        why: format!("the component {part:?} may not be staged"),
                    });
                }
                at.push(part);
                match fs::DirBuilder::new().mode(0o700).create(&at) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                        let kind = fs::symlink_metadata(&at).map_err(|e| failed(&e))?;
                        if !kind.is_dir() {
                            return Err(Excess::Path {
                                path: path.clone(),
                                why: format!(
                                    "{} is already there and is not a directory",
                                    at.display()
                                ),
                            });
                        }
                    }
                    Err(e) => return Err(failed(&e)),
                }
            }
            let last = parts[parts.len() - 1];
            if last.is_empty() || last == "." || last == ".." {
                return Err(Excess::Path {
                    path: path.clone(),
                    why: format!("the component {last:?} may not be staged"),
                });
            }
            at.push(last);
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .custom_flags(libc::O_NOFOLLOW)
                .mode(0o400)
                .open(&at)
                .map_err(|e| failed(&e))?;
            use std::io::Write;
            file.write_all(&self.tree[path]).map_err(|e| failed(&e))?;
            file.sync_all().map_err(|e| failed(&e))?;
            drop(file);
            fs::set_permissions(&at, fs::Permissions::from_mode(0o400))
                .map_err(|e| failed(&e))?;
            written.push(at);
        }
        Ok(written)
    }
}

pub const MAGIC: &str = "LINCE-CLOSURE-1";

pub fn unbundle(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let header_end = bytes
        .windows(2)
        .position(|pair| pair == b"\n\n")
        .ok_or_else(|| "the bundle has no header".to_string())?;
    let header = std::str::from_utf8(&bytes[..header_end])
        .map_err(|e| format!("the bundle's header is not UTF-8: {e}"))?;
    let mut lines = header.lines();
    if lines.next() != Some(MAGIC) {
        return Err(format!("the bundle does not begin with {MAGIC}"));
    }
    let count: usize = lines
        .next()
        .ok_or_else(|| "the bundle names no member count".to_string())?
        .parse()
        .map_err(|e| format!("the bundle's member count: {e}"))?;
    if count > MAX_INPUTS * 1024 {
        return Err(format!("the bundle claims {count} members"));
    }
    let mut declared: Vec<(String, usize)> = Vec::with_capacity(count);
    for line in lines {
        let (len, name) = line
            .split_once(' ')
            .ok_or_else(|| format!("the bundle's member line {line:?} has no name"))?;
        let len: usize = len
            .parse()
            .map_err(|e| format!("the bundle's member {name}: {e}"))?;
        if !plain_name(name) {
            return Err(format!("the bundle's member {name:?} is not a plain name"));
        }
        declared.push((name.to_string(), len));
    }
    if declared.len() != count {
        return Err(format!(
            "the bundle names {count} members and lists {}",
            declared.len()
        ));
    }
    let payload = &bytes[header_end + 2..];
    let claimed: usize = declared.iter().map(|(_, len)| *len).sum();
    if claimed != payload.len() {
        return Err(format!(
            "the bundle's members claim {claimed} bytes and it carries {}",
            payload.len()
        ));
    }
    let mut at = 0usize;
    let mut members = Vec::with_capacity(declared.len());
    for (name, len) in declared {
        members.push((name, payload[at..at + len].to_vec()));
        at += len;
    }
    Ok(members)
}

pub fn admit(
    closure: &Closure,
    limits: &Limitsx,
    required: &[&str],
    profile: &Profile,
    capability: &str,
) -> Result<(), Excess> {
    closure.check(limits)?;
    closure.check_tree(limits)?;
    for name in required {
        if closure.get(*name).is_none() && closure.tree_get(*name).is_none() {
            return Err(Excess::Missing {
                name: (*name).to_string(),
            });
        }
    }
    if native(capability) {
        return Ok(());
    }
    let Some(adapter) = crate::tool::adapter(capability) else {
        return Err(Excess::Unavailable {
            profile: format!("{capability} is not a registered capability"),
        });
    };
    let row = profile
        .report()
        .into_iter()
        .find(|row| row.id == adapter.id)
        .ok_or_else(|| Excess::Unavailable {
            profile: format!("{capability} has no row in the tool profile"),
        })?;
    match row.unavailable {
        None => Ok(()),
        Some(why) => Err(Excess::Unavailable {
            profile: format!("{capability}: {why}"),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closure_is_only_what_was_named() {
        let mut closure = Closure::new();
        closure.add("divider.kicad_sch", b"(kicad_sch)".to_vec()).expect("sheet");
        closure.add("divider.kicad_pro", b"{}".to_vec()).expect("project");
        assert_eq!(closure.names(), ["divider.kicad_sch", "divider.kicad_pro"]);
        assert_eq!(closure.len(), 2);
        assert!(closure.get("salary.txt").is_none());
        assert!(closure.add("../escape", Vec::new()).is_err());
        assert!(closure.add("two words", Vec::new()).is_err());
        assert!(closure.add("divider.kicad_sch", Vec::new()).is_err());
    }

    #[test]
    fn a_bundle_round_trips_exactly_the_declared_set() {
        let mut closure = Closure::new();
        for i in 0..33 {
            closure
                .add(&format!("unit-{i:02}.sv"), vec![i as u8; 7])
                .expect("member");
        }
        assert_eq!(
            closure.check(&Limitsx::DEFAULT),
            Err(Excess::Files {
                limit: MAX_INPUTS,
                found: 33
            })
        );
        let bundled = closure.bundle("closure.bundle").expect("one handle");
        assert!(bundled.len() as usize > 33 * 7);
        let read = unbundle(&closure.bundled().expect("archive")).expect("read back");
        assert_eq!(read.len(), 33);
        assert_eq!(read[0].0, "unit-00.sv");
    }
}
