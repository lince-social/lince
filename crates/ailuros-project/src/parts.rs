//! Kept supplier parts: what a project holds of a part it took from a catalogue, so the part
//! opens offline, survives save and reopen and is edited like any other source.
//!
//! One part is one folder, named by the catalogue row it came from:
//!
//! | Member | What it holds |
//! | --- | --- |
//! | `electronics/parts/<library>/<key>/closure.json` | The pinned closure: `lince_ecad::catalogue::Package::save` |
//! | `electronics/parts/<library>/<key>/fork.json` | The fork state: `lince_ecad::catalogue::Fork::save` (base, local, pinned revision, rights) |
//! | `electronics/parts/<library>/<key>/<name>.wrl`, `.step`, `.stp` | The part's 3D model |
//! | `electronics/parts/<library>/<key>/<name>.lib` | The part's SPICE model |
//!
//! **Validated against itself.** A closure or a fork is read back by its own codec, which checks
//! every packed file against its hash, and its catalogue row must be the `<library>` and `<key>`
//! its folder is named by. A 3D or SPICE file must read as its format, and it is kept only beside
//! the closure or fork of its part, as one of the files that part packs: its SHA-256 must be one
//! the pinned closure records for a 3D model or a simulation model. A file no kept part vouches
//! for is refused, never stored on trust.

use lince_ecad::catalogue::{ArtifactKind, Fork, Package};

/// The folder every kept part lives under.
pub const DIRECTORY: &str = "electronics/parts/";
/// The pinned closure's file name inside a part's folder.
pub const CLOSURE: &str = "closure.json";
/// The fork state's file name inside a part's folder.
pub const FORK: &str = "fork.json";

/// Which member of a kept part a path names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Member {
    /// `closure.json`.
    Closure,
    /// `fork.json`.
    Fork,
    /// A `.wrl`, `.step` or `.stp` 3D model.
    Model,
    /// A `.lib` SPICE model.
    Spice,
}

impl Member {
    /// The catalogue artifact an attached file must be, `None` for the part's own state.
    pub fn artifact(self) -> Option<ArtifactKind> {
        match self {
            Member::Closure | Member::Fork => None,
            Member::Model => Some(ArtifactKind::Model3d),
            Member::Spice => Some(ArtifactKind::Simulation),
        }
    }
}

/// One path inside the kept-parts folder, read by the layout above.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place<'a> {
    /// The catalogue library the part came from.
    pub library: &'a str,
    /// The part's key in that library.
    pub key: &'a str,
    /// The member's file name.
    pub file: &'a str,
    /// What the member is.
    pub member: Member,
}

impl Place<'_> {
    /// The folder of this part, ending in `/`.
    pub fn folder(&self) -> String {
        format!("{DIRECTORY}{}/{}/", self.library, self.key)
    }
}

/// `path` read as a kept part's member, or why it is not one.
pub fn place(path: &str) -> Result<Place<'_>, String> {
    let rest = path
        .strip_prefix(DIRECTORY)
        .ok_or_else(|| format!("{path} is not under {DIRECTORY}"))?;
    let parts: Vec<&str> = rest.split('/').collect();
    let [library, key, file] = parts.as_slice() else {
        return Err(format!(
            "{path} is not {DIRECTORY}<library>/<key>/<file>: a kept part is one folder per \
             catalogue row"
        ));
    };
    let (library, key, file) = (*library, *key, *file);
    if library.is_empty() || key.is_empty() || file.is_empty() {
        return Err(format!("{path} names an empty library, key or file"));
    }
    let lower = file.to_ascii_lowercase();
    let member = if file == CLOSURE {
        Member::Closure
    } else if file == FORK {
        Member::Fork
    } else if lower.ends_with(".wrl") || lower.ends_with(".step") || lower.ends_with(".stp") {
        Member::Model
    } else if lower.ends_with(".lib") {
        Member::Spice
    } else {
        return Err(format!(
            "{path}: a kept part holds {CLOSURE}, {FORK}, a .wrl, .step or .stp 3D model and a \
             .lib SPICE model, nothing else"
        ));
    };
    Ok(Place {
        library,
        key,
        file,
        member,
    })
}

/// The pinned closure a part's state holds: `closure.json` itself, or the closure `fork.json`
/// pins. Read back by its own codec, and refused unless its catalogue row is the folder's.
pub fn pinned(path: &str, bytes: &[u8]) -> Result<Package, String> {
    let at = place(path)?;
    let package = match at.member {
        Member::Closure => Package::reopen(bytes).map_err(|why| format!("{path}: {why}"))?,
        Member::Fork => Fork::reopen(bytes)
            .map_err(|why| format!("{path}: {why}"))?
            .pinned()
            .clone(),
        Member::Model | Member::Spice => {
            return Err(format!("{path} is an attached file, not a part's state"));
        }
    };
    if package.entry.library != at.library || package.entry.key != at.key {
        return Err(format!(
            "{path} holds {} {} from the catalogue, not the {} {} its folder names",
            package.entry.library, package.entry.key, at.library, at.key
        ));
    }
    Ok(package)
}

/// Whether `bytes` read as what the member at `path` is: a state through its own codec, a 3D
/// model as VRML or STEP, a SPICE model by its `.model` or `.subckt` line.
pub fn readable(path: &str, bytes: &[u8]) -> Result<(), String> {
    let at = place(path)?;
    let text = std::str::from_utf8(bytes);
    let vrml = at.file.to_ascii_lowercase().ends_with(".wrl");
    let ok = match at.member {
        Member::Closure | Member::Fork => return pinned(path, bytes).map(|_| ()),
        Member::Model if vrml => text.is_ok_and(|text| text.trim_start().starts_with("#VRML")),
        Member::Model => text.is_ok_and(|text| text.trim_start().starts_with("ISO-10303-21;")),
        Member::Spice => text.is_ok_and(|text| {
            text.lines().any(|line| {
                let line = line.trim_start().to_ascii_lowercase();
                line.starts_with(".model") || line.starts_with(".subckt")
            })
        }),
    };
    if ok {
        return Ok(());
    }
    Err(match at.member {
        Member::Model if vrml => format!("{path} is not VRML: it does not start with #VRML"),
        Member::Model => format!("{path} is not STEP: it does not start with ISO-10303-21;"),
        _ => format!("{path} is not a SPICE model: it holds no .model or .subckt line"),
    })
}

/// Whether the attached file at `path`, with SHA-256 `digest`, is one its part's `pinned`
/// closure packs as that kind of artifact.
pub fn vouched(path: &str, digest: &str, pinned: &Package) -> Result<(), String> {
    let Some(kind) = place(path)?.member.artifact() else {
        return Ok(());
    };
    if pinned
        .files
        .iter()
        .any(|file| file.kind == kind && file.sha256 == digest)
    {
        return Ok(());
    }
    Err(format!(
        "{path} is not a {} its kept part packs: no such file in {} {} has SHA-256 {digest}",
        kind.name(),
        pinned.entry.library,
        pinned.entry.key
    ))
}

/// Whether `bytes` read as any attached format — VRML, STEP or a SPICE model — when only the
/// bytes are known, as a family's support question has them.
pub fn recognised(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let start = text.trim_start();
    start.starts_with("#VRML")
        || start.starts_with("ISO-10303-21;")
        || text.lines().any(|line| {
            let line = line.trim_start().to_ascii_lowercase();
            line.starts_with(".model") || line.starts_with(".subckt")
        })
}
