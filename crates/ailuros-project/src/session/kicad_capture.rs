use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::Read as _;
use std::path::{Path, PathBuf};

use lince_ailuros_package::{Limits, PackagePath};
use lince_ecad::kicad::sexpr::{Node, Source};

use super::{Session, Staged};
use crate::Error;
use crate::sources::Support;

pub const KICAD_DIRECTORY: &str = "electronics/";

pub const MAX_LISTED: usize = 4096;

const MAX_DEPTH: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CapturedKind {
    Project,
    Sheet,
    Board,
    CustomRules,
    LibraryTable,
    SymbolLibrary,
    Footprint,
    Model,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Captured {
    pub from: String,
    pub path: String,
    pub sha256: String,
    pub kind: CapturedKind,
    pub authorized_by: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftOut {
    pub from: String,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capture {
    pub project: String,
    pub captured: Vec<Captured>,
    pub left_out: Vec<LeftOut>,
    pub read_only: Vec<(String, String)>,
}

impl Capture {
    pub fn member(&self, from: &str) -> Option<&Captured> {
        self.captured.iter().find(|one| one.from == from)
    }

    pub fn left(&self, from: &str) -> Option<&str> {
        self.left_out
            .iter()
            .find(|one| one.from == from)
            .map(|one| one.reason.as_str())
    }
}

type Taken = (CapturedKind, Vec<u8>, Option<String>);

impl Session {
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

struct Wanted {
    from: String,
    kind: CapturedKind,
    required: bool,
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

    fn named(from: String, kind: CapturedKind) -> Wanted {
        Wanted {
            from,
            kind,
            required: kind == CapturedKind::Sheet,
            absent_is_fine: false,
        }
    }
}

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

fn local_state(relative: &str) -> bool {
    lince_ecad::kicad::project::excluded(relative)
        || lince_ailuros_package::read::tool_local(relative)
}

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

fn holds_private_key(bytes: &[u8]) -> bool {
    const MARK: &[u8] = b"PRIVATE KEY";
    bytes.windows(MARK.len()).any(|window| window == MARK)
}

enum Unread {
    Absent,
    Link,
    Outside,
    WrongKind,
    TooLarge(u64),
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
