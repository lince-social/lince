//! Capturing an existing KiCad project into the package, whole.
//!
//! A KiCad project is a set of files that only work together: the `.kicad_pro`, the root sheet
//! and every sheet it reaches, the board, its custom rules, both library tables, the project
//! libraries they name and the model files the sheets and footprints use.
//! [`Session::capture_kicad`] follows those references outwards from the project file, so what
//! is captured is what the project uses. Each file keeps its project-relative path and content
//! digest under `electronics/`, with the same relative layout, so every `${KIPRJMOD}` reference
//! still resolves.
//!
//! **Never captured.** Per-user and per-machine state stays on the machine: `.kicad_prl`,
//! recovery and backup files, locks and caches, and anything that looks like a local secret by
//! its name or by carrying a private key. A link is never followed, and nothing outside the
//! chosen directory is read. Each file found and left out is listed with the reason, so a builder
//! can see it was considered rather than forgotten.
//!
//! **Models need a decision.** A 3D or simulation model the project names is captured only when
//! the Openness review authorizes those exact bytes ([`Review::authorizes_payload`]): declared at
//! their SHA-256, with an accepted decision to incorporate them. Any other model is left out and
//! named, with what would let it in. A model outside the project directory stays an external
//! dependency.
//!
//! **Older and newer files are kept, not converted.** Every referenced file is captured byte for
//! byte whatever its version. One this build only reads is reported with the reason its family
//! gives, and opens read-only. References are found with the generic s-expression reader, so an
//! unsupported version still brings the sheets and libraries it names.
//!
//! **Whole or not at all.** A missing or unreadable project file, root sheet or referenced sheet
//! refuses the capture, and so does a capture past the package limits. Nothing is staged until
//! every member is read; then all of them are journaled as one change.
//!
//! [`Review::authorizes_payload`]: crate::dependencies::Review::authorizes_payload

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::Read as _;
use std::path::{Path, PathBuf};

use lince_ailuros_package::{Limits, PackagePath};
use lince_ecad::kicad::sexpr::{Node, Source};

use super::{Session, Staged};
use crate::Error;
use crate::sources::Support;

/// Where a captured KiCad project lives inside the package.
pub const KICAD_DIRECTORY: &str = "electronics/";

/// How many directory entries the listing of left-out files reads before it stops.
pub const MAX_LISTED: usize = 4096;

/// How deep the listing of left-out files descends.
const MAX_DEPTH: usize = 16;

/// What one captured file is to the project.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CapturedKind {
    /// The `.kicad_pro`.
    Project,
    /// A `.kicad_sch`: the root sheet or one the hierarchy reaches.
    Sheet,
    /// The `.kicad_pcb`.
    Board,
    /// The `.kicad_dru` custom rules.
    CustomRules,
    /// `sym-lib-table` or `fp-lib-table`.
    LibraryTable,
    /// A `.kicad_sym` library a symbol table names inside the project.
    SymbolLibrary,
    /// A `.kicad_mod` inside a footprint library a footprint table names.
    Footprint,
    /// A 3D or simulation model a sheet, symbol, footprint or board names, authorized by digest.
    Model,
}

/// One file taken into the package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Captured {
    /// Its path relative to the KiCad project directory.
    pub from: String,
    /// Its package path: `electronics/` followed by `from`.
    pub path: String,
    /// Lowercase hexadecimal SHA-256 of the captured bytes.
    pub sha256: String,
    /// What it is to the project.
    pub kind: CapturedKind,
    /// For a model, the dependency item whose decision authorized its bytes.
    pub authorized_by: Option<String>,
}

/// One file or reference considered and not captured, with the reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftOut {
    /// The project-relative path, or the reference as the project wrote it.
    pub from: String,
    /// Why it stays out, in a builder's words.
    pub reason: String,
}

/// What [`Session::capture_kicad`] took, left out and can only read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capture {
    /// The captured project file's package path.
    pub project: String,
    /// Every captured member, by project-relative path.
    pub captured: Vec<Captured>,
    /// Every file or reference considered and left out.
    pub left_out: Vec<LeftOut>,
    /// Captured members this build only reads, with the reason their family gives.
    pub read_only: Vec<(String, String)>,
}

impl Capture {
    /// The member captured from `from`, if it was captured.
    pub fn member(&self, from: &str) -> Option<&Captured> {
        self.captured.iter().find(|one| one.from == from)
    }

    /// Why `from` was left out, if it was.
    pub fn left(&self, from: &str) -> Option<&str> {
        self.left_out
            .iter()
            .find(|one| one.from == from)
            .map(|one| one.reason.as_str())
    }
}

/// A captured file before it is staged: what it is, its bytes, and the item authorizing a model.
type Taken = (CapturedKind, Vec<u8>, Option<String>);

impl Session {
    /// Capture the KiCad project `project_file` in `dir` into `electronics/`, whole.
    ///
    /// Follows the project's own references and nothing else; the module documentation says what
    /// is captured, what is left out and why. Refuses:
    /// - a project file name that is not a bare `.kicad_pro`;
    /// - a directory that is a link;
    /// - a project this one already holds under another name;
    /// - a missing project file, root sheet or referenced sheet, or a secret among them;
    /// - a capture past the package limits.
    ///
    /// On a refusal nothing is staged.
    pub fn capture_kicad(&mut self, dir: &Path, project_file: &str) -> Result<Capture, Error> {
        let stem = project_file
            .strip_suffix(".kicad_pro")
            .filter(|stem| !stem.is_empty() && !project_file.contains(['/', '\\']))
            .ok_or_else(|| {
                Error::Refused(format!(
                    "{project_file} is not a KiCad project file name; choose the .kicad_pro \
                     inside the project directory"
                ))
            })?;
        let project = format!("{KICAD_DIRECTORY}{project_file}");
        if let Some(other) = self.staged.keys().find(|path| {
            path.starts_with(KICAD_DIRECTORY) && path.ends_with(".kicad_pro") && **path != project
        }) {
            return Err(Error::Refused(format!(
                "this project already holds the KiCad project {other}; capture {project_file} \
                 into a project of its own so each KiCad project's files stay together"
            )));
        }
        let reader = Reader::new(dir, Limits::DEFAULT)?;

        let mut queue: VecDeque<Wanted> = VecDeque::new();
        queue.push_back(Wanted::required(project_file, CapturedKind::Project));
        queue.push_back(Wanted::required(
            &format!("{stem}.kicad_sch"),
            CapturedKind::Sheet,
        ));
        for (name, kind) in [
            (format!("{stem}.kicad_pcb"), CapturedKind::Board),
            (
                format!("{stem}.{}", lince_ecad::kicad::rules::RULES_EXTENSION),
                CapturedKind::CustomRules,
            ),
            ("sym-lib-table".to_owned(), CapturedKind::LibraryTable),
            ("fp-lib-table".to_owned(), CapturedKind::LibraryTable),
        ] {
            queue.push_back(Wanted::if_present(&name, kind));
        }

        let mut taken: BTreeMap<String, Taken> = BTreeMap::new();
        let mut left: BTreeMap<String, String> = BTreeMap::new();
        while let Some(wanted) = queue.pop_front() {
            if taken.contains_key(&wanted.from) || left.contains_key(&wanted.from) {
                continue;
            }
            let bytes = match reader.read(&wanted.from) {
                Ok(bytes) => bytes,
                Err(Unread::Absent) if wanted.absent_is_fine => continue,
                Err(why) => {
                    let reason = why.say(&wanted.from);
                    if wanted.required {
                        return Err(Error::Refused(format!(
                            "{project_file}: {reason}; a KiCad project is captured whole or not \
                             at all"
                        )));
                    }
                    left.insert(wanted.from.clone(), reason);
                    continue;
                }
            };
            if secret_name(&wanted.from) || holds_private_key(&bytes) {
                let reason = format!(
                    "{} may hold a local secret, so it never leaves this machine",
                    wanted.from
                );
                if wanted.required {
                    return Err(Error::Refused(format!("{project_file}: {reason}")));
                }
                left.insert(wanted.from.clone(), reason);
                continue;
            }
            let authorized_by = if wanted.kind == CapturedKind::Model {
                let digest = super::sha256_hex(&bytes);
                match self.review.authorizes_payload(&digest) {
                    Some(item) => Some(item.to_owned()),
                    None => {
                        left.insert(
                            wanted.from.clone(),
                            format!(
                                "{} is a model dependency (sha256 {digest}) that no recorded \
                                 decision permits in the package; declare it in \
                                 requirements/dependencies.json at this digest and record the \
                                 decision to include it",
                                wanted.from
                            ),
                        );
                        continue;
                    }
                }
            } else {
                None
            };
            queue.extend(references(&wanted, &bytes, &reader, &mut left));
            taken.insert(wanted.from, (wanted.kind, bytes, authorized_by));
        }

        // Package limits, checked before anything is staged.
        let limits = Limits::DEFAULT;
        if self.staged.len() + taken.len() > limits.max_members {
            return Err(Error::Refused(format!(
                "{project_file}: capturing {} files would pass the package limit of {} members",
                taken.len(),
                limits.max_members
            )));
        }
        let total: u64 = taken.values().map(|(_, bytes, _)| bytes.len() as u64).sum();
        if total > limits.max_total_expanded_bytes {
            return Err(Error::Refused(format!(
                "{project_file}: the project's files hold {total} bytes, past the package limit \
                 of {}",
                limits.max_total_expanded_bytes
            )));
        }

        let mut members: Vec<(String, Staged)> = Vec::with_capacity(taken.len());
        let mut captured = Vec::with_capacity(taken.len());
        for (from, (kind, bytes, authorized_by)) in taken {
            let path = PackagePath::new(&format!("{KICAD_DIRECTORY}{from}"))?
                .as_str()
                .to_owned();
            let staged = Staged::new(bytes, self.registry.role_of(&path));
            captured.push(Captured {
                from,
                path: path.clone(),
                sha256: staged.digest.clone(),
                kind,
                authorized_by,
            });
            members.push((path, staged));
        }

        let considered: BTreeSet<String> = captured
            .iter()
            .map(|one| one.from.clone())
            .chain(left.keys().cloned())
            .collect();
        for (from, reason) in reader.listing(&considered) {
            left.entry(from).or_insert(reason);
        }

        // One journaled change: every member or none.
        let changes = self.source_changes(
            members
                .iter()
                .map(|(path, staged)| (path.as_str(), Some(staged))),
        )?;
        self.journal_changes("capture", &changes)?;
        let mut read_only = Vec::new();
        for (path, staged) in members {
            if self.registry.handler(&path).is_some()
                && let Support::ReadOnly { reason } = self.registry.support(&path, &staged.bytes)
            {
                read_only.push((path.clone(), reason));
            }
            self.put_staged(&path, staged);
        }

        Ok(Capture {
            project,
            captured,
            left_out: left
                .into_iter()
                .map(|(from, reason)| LeftOut { from, reason })
                .collect(),
            read_only,
        })
    }
}

/// One file the capture means to read.
struct Wanted {
    from: String,
    kind: CapturedKind,
    /// The capture is refused without it.
    required: bool,
    /// Its absence is ordinary and not worth listing: an optional companion.
    absent_is_fine: bool,
}

impl Wanted {
    fn required(from: &str, kind: CapturedKind) -> Wanted {
        Wanted {
            from: from.to_owned(),
            kind,
            required: true,
            absent_is_fine: false,
        }
    }

    fn if_present(from: &str, kind: CapturedKind) -> Wanted {
        Wanted {
            from: from.to_owned(),
            kind,
            required: false,
            absent_is_fine: true,
        }
    }

    /// A file another file names: a named sheet is required, anything else is listed if absent.
    fn named(from: String, kind: CapturedKind) -> Wanted {
        Wanted {
            from,
            kind,
            required: kind == CapturedKind::Sheet,
            absent_is_fine: false,
        }
    }
}

/// The files `wanted` names, found with the generic reader so any version is followed. A
/// reference outside the project, or one this capture cannot follow, is left out with the reason.
fn references(
    wanted: &Wanted,
    bytes: &[u8],
    reader: &Reader,
    left: &mut BTreeMap<String, String>,
) -> Vec<Wanted> {
    let follows = matches!(
        wanted.kind,
        CapturedKind::Sheet
            | CapturedKind::Board
            | CapturedKind::LibraryTable
            | CapturedKind::SymbolLibrary
            | CapturedKind::Footprint
    );
    if !follows {
        return Vec::new();
    }
    let source = match Source::parse(&wanted.from, bytes) {
        Ok(source) => source,
        Err(detail) => {
            left.insert(
                format!("{} (its references)", wanted.from),
                format!(
                    "{} was captured as it is, but the files it names could not be read from \
                     it: {detail}",
                    wanted.from
                ),
            );
            return Vec::new();
        }
    };
    let root = source.root();
    let mut named: Vec<(String, CapturedKind)> = Vec::new();
    match wanted.kind {
        CapturedKind::Sheet => {
            for sheet in root.children("sheet") {
                for property in sheet.children("property") {
                    if matches!(property.text(1), Some("Sheetfile" | "Sheet file"))
                        && let Some(file) = property.text(2)
                    {
                        named.push((file.to_owned(), CapturedKind::Sheet));
                    }
                }
            }
            named.extend(
                simulation_models(root)
                    .into_iter()
                    .map(|file| (file, CapturedKind::Model)),
            );
        }
        CapturedKind::SymbolLibrary => named.extend(
            simulation_models(root)
                .into_iter()
                .map(|file| (file, CapturedKind::Model)),
        ),
        CapturedKind::Board | CapturedKind::Footprint => named.extend(
            shape_models(root)
                .into_iter()
                .map(|file| (file, CapturedKind::Model)),
        ),
        CapturedKind::LibraryTable => {
            let kind = if root.head() == Some("fp_lib_table") {
                CapturedKind::Footprint
            } else {
                CapturedKind::SymbolLibrary
            };
            for lib in root.children("lib") {
                if let Some(uri) = lib.child("uri").and_then(|uri| uri.text(1)) {
                    named.push((uri.to_owned(), kind));
                }
            }
        }
        CapturedKind::Project | CapturedKind::CustomRules | CapturedKind::Model => {}
    }

    let mut out = Vec::new();
    for (reference, kind) in named {
        let relative = match project_relative(&reference) {
            Ok(relative) => relative,
            Err(why) => {
                left.insert(
                    reference.clone(),
                    format!(
                        "{} names {reference:?}, {why}; it stays an external dependency and is \
                         not captured",
                        wanted.from
                    ),
                );
                continue;
            }
        };
        // A footprint table names a directory of footprints, not one file.
        if wanted.kind == CapturedKind::LibraryTable && kind == CapturedKind::Footprint {
            match reader.footprints(&relative) {
                Ok(files) => out.extend(
                    files
                        .into_iter()
                        .map(|file| Wanted::named(file, CapturedKind::Footprint)),
                ),
                Err(why) => {
                    left.insert(relative.clone(), why.say(&relative));
                }
            }
        } else {
            out.push(Wanted::named(relative, kind));
        }
    }
    out
}

/// Every simulation model file a sheet or symbol library names.
fn simulation_models(root: &Node) -> Vec<String> {
    let mut out = Vec::new();
    every_list(root, |node| {
        if node.head() == Some("property")
            && matches!(node.text(1), Some("Sim.Library" | "Spice_Lib_File"))
            && let Some(file) = node.text(2).filter(|file| !file.trim().is_empty())
        {
            out.push(file.to_owned());
        }
    });
    out
}

/// Every 3D model file a footprint or board names.
fn shape_models(root: &Node) -> Vec<String> {
    let mut out = Vec::new();
    every_list(root, |node| {
        if node.head() == Some("model")
            && let Some(file) = node.text(1).filter(|file| !file.trim().is_empty())
        {
            out.push(file.to_owned());
        }
    });
    out
}

/// Visit every list in the tree, without recursion.
fn every_list(root: &Node, mut visit: impl FnMut(&Node)) {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        visit(node);
        stack.extend(
            node.items()
                .iter()
                .filter(|item| matches!(item, Node::List(_))),
        );
    }
}

/// A reference as a normalized project-relative path, or why it is not one.
fn project_relative(reference: &str) -> Result<String, &'static str> {
    let text = reference.trim();
    let relative = match text
        .strip_prefix("${KIPRJMOD}")
        .or_else(|| text.strip_prefix("$(KIPRJMOD)"))
    {
        Some(rest) => rest.trim_start_matches('/'),
        None if text.starts_with('/')
            || text.starts_with('$')
            || text.starts_with('~')
            || text.contains(':') =>
        {
            return Err("which is outside the project directory");
        }
        None => text,
    };
    if relative.contains('\\') {
        return Err("which uses a backslash, not a portable separator");
    }
    let mut parts = Vec::new();
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => return Err("which leaves the project directory"),
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return Err("which names no file");
    }
    Ok(parts.join("/"))
}

/// Per-user and per-machine KiCad state: never part of a revision.
fn local_state(relative: &str) -> bool {
    lince_ecad::kicad::project::excluded(relative)
        || lince_ailuros_package::read::tool_local(relative)
}

/// A name that usually holds a credential or a key.
fn secret_name(relative: &str) -> bool {
    let leaf = relative
        .rsplit('/')
        .next()
        .unwrap_or(relative)
        .to_ascii_lowercase();
    leaf == ".env"
        || leaf.starts_with(".env.")
        || leaf == ".netrc"
        || leaf.starts_with("id_rsa")
        || leaf.starts_with("id_ecdsa")
        || leaf.starts_with("id_ed25519")
        || leaf.starts_with("credentials")
        || leaf.starts_with("secrets.")
        || [".pem", ".key", ".p12", ".pfx", ".kdbx", ".secret", ".token"]
            .iter()
            .any(|extension| leaf.ends_with(extension))
}

/// Whether bytes carry a PEM private key.
fn holds_private_key(bytes: &[u8]) -> bool {
    const MARK: &[u8] = b"PRIVATE KEY";
    bytes.windows(MARK.len()).any(|window| window == MARK)
}

/// Why a file could not be read into the capture.
enum Unread {
    /// Nothing is there.
    Absent,
    /// It is a link, which is never followed.
    Link,
    /// It resolves outside the chosen directory.
    Outside,
    /// It is not the kind of entry the project names: a directory for a file, or the reverse.
    WrongKind,
    /// It is larger than one package member may be, in bytes.
    TooLarge(u64),
    /// Reading it failed.
    Failed(String),
}

impl Unread {
    fn say(&self, relative: &str) -> String {
        match self {
            Unread::Absent => format!("{relative} is named by the project but absent"),
            Unread::Link => format!("{relative} is a link, which a capture never follows"),
            Unread::Outside => format!("{relative} resolves outside the project directory"),
            Unread::WrongKind => {
                format!("{relative} is not the kind of entry the project names there")
            }
            Unread::TooLarge(limit) => {
                format!("{relative} is larger than one package member may be ({limit} bytes)")
            }
            Unread::Failed(detail) => format!("{relative} could not be read: {detail}"),
        }
    }
}

/// Reads inside one granted directory: no link is followed and nothing outside it is reached.
struct Reader {
    root: PathBuf,
    canonical: PathBuf,
    limits: Limits,
}

impl Reader {
    fn new(dir: &Path, limits: Limits) -> Result<Reader, Error> {
        let metadata = std::fs::symlink_metadata(dir)?;
        if metadata.is_symlink() || !metadata.is_dir() {
            return Err(Error::Refused(format!(
                "{} is not a directory, or is a link; choose the KiCad project directory itself",
                dir.display()
            )));
        }
        Ok(Reader {
            root: dir.to_path_buf(),
            canonical: dir.canonicalize()?,
            limits,
        })
    }

    /// The on-disk path of a project-relative path, checked to stay inside the directory, with
    /// whether it is a directory.
    fn locate(&self, relative: &str) -> Result<(PathBuf, bool), Unread> {
        let path = relative
            .split('/')
            .fold(self.root.clone(), |path, part| path.join(part));
        let metadata = match std::fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(Unread::Absent);
            }
            Err(error) => return Err(Unread::Failed(error.to_string())),
        };
        if metadata.is_symlink() {
            return Err(Unread::Link);
        }
        // A link in a parent directory would also lead elsewhere: the resolved path must stay in.
        let canonical = path
            .canonicalize()
            .map_err(|error| Unread::Failed(error.to_string()))?;
        if !canonical.starts_with(&self.canonical) {
            return Err(Unread::Outside);
        }
        Ok((path, metadata.is_dir()))
    }

    fn read(&self, relative: &str) -> Result<Vec<u8>, Unread> {
        let (path, is_dir) = self.locate(relative)?;
        if is_dir {
            return Err(Unread::WrongKind);
        }
        let limit = self.limits.max_member_bytes;
        let mut bytes = Vec::new();
        std::fs::File::open(&path)
            .map_err(|error| Unread::Failed(error.to_string()))?
            .take(limit.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|error| Unread::Failed(error.to_string()))?;
        if bytes.len() as u64 > limit {
            return Err(Unread::TooLarge(limit));
        }
        Ok(bytes)
    }

    /// The `.kicad_mod` files of one footprint library directory, by project-relative path.
    fn footprints(&self, relative: &str) -> Result<Vec<String>, Unread> {
        let (path, is_dir) = self.locate(relative)?;
        if !is_dir {
            return Err(Unread::WrongKind);
        }
        let entries =
            std::fs::read_dir(&path).map_err(|error| Unread::Failed(error.to_string()))?;
        let mut out = Vec::new();
        for entry in entries.take(self.limits.max_members) {
            let entry = entry.map_err(|error| Unread::Failed(error.to_string()))?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if name.ends_with(".kicad_mod") {
                out.push(format!("{relative}/{name}"));
            }
        }
        out.sort();
        Ok(out)
    }

    /// Every file in the directory not in `considered`, with why it stays out. Hidden
    /// directories, links and local-state directories are listed once and not entered. The
    /// listing stops after [`MAX_LISTED`] entries and says so.
    fn listing(&self, considered: &BTreeSet<String>) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut seen = 0usize;
        let mut stack = vec![(self.root.clone(), String::new(), 0usize)];
        while let Some((dir, prefix, depth)) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                seen += 1;
                if seen > MAX_LISTED {
                    out.push((
                        format!("{prefix}*"),
                        format!(
                            "the listing of files left out stopped after {MAX_LISTED} entries; \
                             nothing past it was captured"
                        ),
                    ));
                    return out;
                }
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                let relative = format!("{prefix}{name}");
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_symlink() {
                    if !considered.contains(&relative) {
                        out.push((
                            relative.clone(),
                            format!("{relative} is a link, which a capture never follows"),
                        ));
                    }
                } else if kind.is_dir() {
                    if name.starts_with('.') || local_state(&relative) {
                        out.push((relative.clone(), why_left(&relative)));
                    } else if depth < MAX_DEPTH {
                        stack.push((entry.path(), format!("{relative}/"), depth + 1));
                    }
                } else if !considered.contains(&relative) {
                    out.push((relative.clone(), why_left(&relative)));
                }
            }
        }
        out
    }
}

/// Why a file the project does not name stays out.
fn why_left(relative: &str) -> String {
    if local_state(relative) {
        format!(
            "{relative} is local KiCad state (per-user settings, recovery, backup, lock or cache) \
             and never part of a revision"
        )
    } else if secret_name(relative) {
        format!("{relative} may hold a local secret, so it never leaves this machine")
    } else {
        format!("{relative} is not referenced by the project")
    }
}
