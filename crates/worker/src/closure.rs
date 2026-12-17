//! The reviewed dependency closure of a job, bounded by [`MAX_INPUTS`].
//!
//! A project of a hundred files does not become a hundred handles: only the files the job's
//! declared closure names travel, and **no directory grant does**. That is the whole design.
//!
//! **There is no `from_dir`, and there never will be.** A [`Closure`] is built one explicit
//! [`Closure::add`] at a time, from bytes the caller already holds. Nothing here walks a folder,
//! expands a glob, follows an include or reads a sibling. An unrelated private file next to a
//! sheet is therefore absent for a structural reason, not because a filter happened to exclude
//! it: it was never named, so it does not exist as far as this module is concerned.
//!
//! **Excess is rejected before dispatch.** [`admit`] answers for a whole dispatch — excessive
//! expansion, a missing dependency and an unavailable tool profile — and names which. A job that
//! would be refused by the launcher for having too many handles is refused here instead, where
//! the answer can say *which* bound was passed and by how much.
//!
//! **A tree keeps its shape.** Some tools do not read named handles at all: Cargo wants a
//! `Cargo.toml` with its `Cargo.lock` and `src/` beside it. [`Closure::add_at`] adds a member at
//! its project-relative path and [`Closure::stage_into`] writes the tree out, so the tool sees the
//! project it expects. The members are still added one explicit call at a time — there is no
//! directory walk in the tree form either, and an unrelated private sibling can no more travel in
//! a tree than in a flat set.
//!
//! **Over the handle limit, bundle instead of dropping.** When a set has more members than
//! handles but not more bytes than the total, [`Closure::bundle`] makes one archive member with
//! the same reviewed contents, which the tool unpacks inside its own staging. One handle, the
//! same bytes, nothing silently left behind. [`unbundle`] reads it back, so a test can prove the
//! contents are the declared set and that the private sibling is still absent.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::launcher::{Input, MAX_INPUTS};
use crate::limits::MIB;
use crate::sealed::SealedBlob;
use crate::staging::plain_name;
use crate::tool::profile::{Profile, native};

/// The reviewed dependency closure of a job, bounded by [`MAX_INPUTS`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Closure {
    members: BTreeMap<String, Vec<u8>>,
    /// Declaration order: the order the handles travel in, which is not name order.
    order: Vec<String>,
    /// The tree form, keyed by project-relative path. Kept apart from `members` on purpose: a
    /// handle name is one plain file name and a tree path is not, so nothing a bundle writes or
    /// [`unbundle`] reads back can ever hold a separator.
    tree: BTreeMap<String, Vec<u8>>,
    /// Declaration order of the tree members, which is the order they are staged in.
    tree_order: Vec<String>,
}

/// What a closure may hold. A caller may only tighten these: a member past
/// [`Limitsx::DEFAULT`]`.max_file_bytes` is refused by [`Closure::add`] itself, because no
/// tightening could ever admit it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limitsx {
    /// The most members a set may hold. For the flat form it is also bounded by [`MAX_INPUTS`],
    /// because every flat member travels as one descriptor; for the tree form it is the **whole**
    /// bound, because a tree member travels as a file inside the invocation's own folder and
    /// takes no handle at all. A caller that stages a project larger than the default raises this
    /// and nothing else.
    pub max_files: usize,
    /// The most bytes a whole dispatch may carry: the flat members and the tree together, so
    /// neither form can be used to pass the other's ceiling.
    pub max_total_bytes: u64,
    pub max_file_bytes: u64,
    /// The longest project-relative path a tree member may have, in bytes, separators included.
    /// It bounds what [`Closure::stage_into`] can be asked to create and keeps every staged path
    /// inside what a file system will accept; [`Closure::add_at`] refuses a longer one by name.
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

/// Why a closure may not travel. Every one of these is answered before dispatch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Excess {
    /// More members than handles. Bundle them, or reduce the closure.
    Files { limit: usize, found: usize },
    Total { limit: u64, found: u64 },
    File {
        name: String,
        limit: u64,
        found: u64,
    },
    /// A declared dependency is not a member — and, because a member must be one plain file name
    /// added once, a name that could never be a member.
    Missing { name: String },
    /// The capability has no usable local provider, with the reason the Tools view shows.
    Unavailable { profile: String },
    /// A tree member's path cannot travel, or could not be written where it says. `why` names the
    /// offence in words, so a refusal never leaves a reader guessing which rule was broken.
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

    /// Add one reviewed member. The name must be one plain file name, added once, of printable
    /// ASCII with no whitespace — the bundle header carries names on a line, and a name that
    /// cannot be written there cannot be read back.
    ///
    /// Only the per-file ceiling is enforced here, because it is absolute. The file count and the
    /// total are a property of the whole set and are decided by [`Closure::seal`],
    /// [`Closure::bundle`] and [`admit`], so a set of 33 can be built and then bundled rather
    /// than refused one member short of being bundleable.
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

    /// The members, in declaration order.
    pub fn names(&self) -> Vec<&str> {
        self.order.iter().map(String::as_str).collect()
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// One member's bytes.
    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.members.get(name).map(Vec::as_slice)
    }

    pub fn total_bytes(&self) -> u64 {
        self.members.values().map(|bytes| bytes.len() as u64).sum()
    }

    /// Whether the whole set fits `limits`, naming the first bound it passes. The file count is
    /// checked against the stricter of `limits.max_files` and [`MAX_INPUTS`]: a caller cannot
    /// raise the launcher's own bound.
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

    /// Seal every member as memory the tool can map read-only. Refuses before dispatch when the
    /// set exceeds [`MAX_INPUTS`], naming the excess.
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

    /// Bundle the set as one archive member when the file count would exceed the handle limit but
    /// the bytes would not: one handle, the same reviewed contents, and the tool unpacks it
    /// inside its own staging.
    ///
    /// The format is this crate's own, written here and read by [`unbundle`]: a magic line, a
    /// member count, one `<length> <name>` line per member in declaration order, a blank line,
    /// then the bytes end to end. It has no compression, no paths, no attributes and no
    /// extraction logic to get wrong.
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

    /// The archive bytes [`Closure::bundle`] seals: the same reviewed contents, readable back
    /// with [`unbundle`] and hashable by a caller that records what travelled.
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

    // ---------------------------------------------------------------- the tree form

    /// Add one reviewed member **at its project-relative path**, so a tool that expects a tree —
    /// a Cargo project with its manifest, lockfile and `src/` beside each other — sees one. The
    /// members are still added explicitly, one at a time: there is no directory walk here, and an
    /// unrelated private sibling can no more travel in a tree than in a flat set.
    ///
    /// The path must be relative, `/`-separated and plain: every rule below is checked here and
    /// the offending one is named on refusal, because a path that is refused at staging time has
    /// already been written somewhere.
    ///
    /// Only the per-file and per-path ceilings are enforced here, for the same reason
    /// [`Closure::add`] enforces only its own: the count and the total are properties of the whole
    /// set, which [`Closure::stage_into`] and [`admit`] decide.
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

    /// The tree members' paths, in declaration order.
    pub fn tree_names(&self) -> Vec<&str> {
        self.tree_order.iter().map(String::as_str).collect()
    }

    pub fn tree_len(&self) -> usize {
        self.tree_order.len()
    }

    /// One tree member's bytes, by its project-relative path.
    pub fn tree_get(&self, path: &str) -> Option<&[u8]> {
        self.tree.get(path).map(Vec::as_slice)
    }

    pub fn tree_bytes(&self) -> u64 {
        self.tree.values().map(|bytes| bytes.len() as u64).sum()
    }

    /// Whether the tree fits `limits`, naming the first bound it passes.
    ///
    /// **[`MAX_INPUTS`] does not apply here, and that is the point.** A flat member travels as one
    /// descriptor the launcher passes to the worker, so the handle limit bounds it; a tree member
    /// travels as a file inside the invocation's own folder and takes no descriptor at all. The
    /// tree is therefore bounded by `limits.max_files` on its own — raised by a caller that stages
    /// a whole project — and by the bytes, which are counted **together with the flat members** so
    /// that neither form is a way past the other's ceiling.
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

    /// Write the tree into `root`, creating only directories the members name, and answer with
    /// the files written in declaration order.
    ///
    /// **Nothing is written outside `root`, and no link is ever followed.** The path is not
    /// trusted as a string: it was checked component by component by [`Closure::add_at`], it is
    /// checked again here, and the target is built by joining those checked components onto
    /// `root` one at a time — never by `root.join(path)` on the whole string. Each directory is
    /// made with [`fs::DirBuilder`] and, when it already exists, re-read with
    /// [`fs::symlink_metadata`] so a symlink that someone put there is refused instead of
    /// followed. Each file is opened `O_NOFOLLOW` **and** `O_EXCL`, so an existing name of any
    /// kind — a link above all — is a refusal and never a write through it.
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
                // Checked again here, so this loop is safe to read on its own.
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

/// The first line of a bundle.
pub const MAGIC: &str = "LINCE-CLOSURE-1";

/// Reads a bundle back: the declared members in declaration order. Refuses anything that is not
/// exactly what [`Closure::bundle`] writes.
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

/// Reject excessive expansion, missing dependencies and an unavailable tool profile **before**
/// dispatch, in that order: the size answer does not depend on the profile, and a missing
/// dependency is more useful to hear than a missing tool.
///
/// `required` is the adapter's declared input roles ([`crate::tool::Adapter::inputs`]): every one
/// of them must be a member, so a check that silently covered less than it claimed — a schematic
/// parity run with no sheet, a timing run with no corner — cannot be dispatched. For an adapter
/// that stages a tree ([`crate::tool::STAGES_A_TREE`]) those roles are project-relative paths and
/// the members are looked for in the tree, which is the same question asked of the other form.
///
/// **Both forms are bounded, by different bounds, and neither is left unbounded.** The flat set is
/// bounded by the handle limit ([`Closure::check`]); the tree is bounded by the file count and the
/// bytes ([`Closure::check_tree`]) because its members are files and not descriptors, so
/// [`MAX_INPUTS`] has nothing to say about them. The byte total is counted over both together.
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
        // Served by a registered Rust method packaged with Lince: there is nothing to select.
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
        // Declaration order, not name order.
        assert_eq!(closure.len(), 2);
        // No folder is ever read: a sibling that was never added is simply not there.
        assert!(closure.get("salary.txt").is_none());
        // A name that cannot travel is refused.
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
