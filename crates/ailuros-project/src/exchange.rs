//! Solid exchange files under `mechanical/` (04): an imported STEP solid, the AP242 export of an
//! accepted solid and the 3MF build of an additive job.
//!
//! **Three families, one directory.** Package.lingua puts imported base solids and the STEP and
//! 3MF exports under `mechanical/`:
//!
//! | Family | Path | Role | Written by |
//! | --- | --- | --- | --- |
//! | [`IMPORT`] `mechanical-step-import` | `mechanical/imports/<name>.step` | source | `Edit::Source`, whole |
//! | [`EXPORT`] `mechanical-step-export` | `mechanical/<part>.step` | derived | `Session::stage_derived` |
//! | [`BUILD`] `mechanical-3mf-build` | `mechanical/<part>.3mf` | derived | `Session::stage_derived` |
//! | [`RECORD`] `mechanical-solid-record` | `mechanical/<part>.solid.json` | derived | `Session::stage_derived` |
//!
//! **A solid record is derived, not a part.** `mechanical/<part>.solid.json` is the measured
//! record of a part's accepted solid that 05 and 07 read ([`RECORD_SCHEMA`]). It ends in `.json`
//! like a feature history, so its family claims the longer `.solid.json`, which wins: the registry
//! gives it the derived role, an edit cannot type it and a recovered draft never brings it back
//! as a source. Its `part` must be the part its path names.
//!
//! **An import is kept byte for byte and versioned by its SHA-256.** A foreign solid is never
//! rewritten: the bytes that arrived are the bytes saved, and the revision a selection of it
//! resolves at is the digest of those bytes, so replacing the file is a new revision and an
//! unchanged copy keeps its own. A file that is not ISO 10303-21 text (the STEP exchange
//! structure) is refused, naming the path.
//!
//! **An export is never typed.** Both derived families are regenerated from their inputs with
//! `stage_derived`, which refuses one that names no mechanical source it was made from
//! ([`check_inputs`]); an `Edit::Source` of either is refused by the session because the family
//! is derived. A STEP export must declare an AP242 schema; a 3MF build must be an OPC package
//! with its content types, its root relationships and at least one `.model` part.

use lince_ailuros_package::manifest::Role;

use crate::objects::{Discipline, ObjectKey, ObjectRef, Resolved};
use crate::sources::{Family, SourceHandler, Support};
use crate::{Error, ProjectId, RevisionId};

/// A foreign solid, kept byte for byte.
pub static IMPORT: Family = Family {
    id: "mechanical-step-import",
    directory: "mechanical/",
    extensions: &["imports/"],
    role: Role::Source,
    operations: &["read", "replace"],
};

/// The AP242 export of one accepted solid.
pub static EXPORT: Family = Family {
    id: "mechanical-step-export",
    directory: "mechanical/",
    extensions: &[".step"],
    role: Role::Derived,
    operations: &["read", "regenerate"],
};

/// The 3MF build of one additive job.
pub static BUILD: Family = Family {
    id: "mechanical-3mf-build",
    directory: "mechanical/",
    extensions: &[".3mf"],
    role: Role::Derived,
    operations: &["read", "regenerate"],
};

/// The measured record of one part's accepted solid.
pub static RECORD: Family = Family {
    id: "mechanical-solid-record",
    directory: "mechanical/",
    extensions: &[RECORD_SUFFIX],
    role: Role::Derived,
    operations: &["read", "regenerate"],
};

/// What every solid record's path ends with.
pub const RECORD_SUFFIX: &str = ".solid.json";
/// The schema a solid record declares (`lince_world::cad::exchange::RECORD_SCHEMA`).
pub const RECORD_SCHEMA: &str = "ailuros.solid-record/1";

/// The folder imported solids live in.
pub const IMPORTS: &str = "mechanical/imports/";

/// What the first record of every ISO 10303-21 exchange structure is.
const MAGIC: &str = "ISO-10303-21;";
/// What closes it.
const END: &str = "END-ISO-10303-21;";

/// The one file name below `under` that `path` names with `extension`: no deeper folder, no
/// empty name.
fn name_in<'a>(path: &'a str, under: &str, extension: &str) -> Result<&'a str, Error> {
    let refuse = |why: String| Error::Refused(format!("{path}: {why}"));
    let rest = path
        .strip_prefix(under)
        .ok_or_else(|| refuse(format!("not under {under}")))?;
    let name = rest
        .strip_suffix(extension)
        .ok_or_else(|| refuse(format!("only {extension} files belong here")))?;
    if name.is_empty() || name.contains('/') {
        return Err(refuse(format!(
            "a file directly in {under}, named before its {extension}, is expected"
        )));
    }
    Ok(name)
}

/// The text of one ISO 10303-21 exchange structure, refused by `path` when it is not one.
///
/// It is read as text and never parsed further here: the header record, a `HEADER;` and a
/// `DATA;` section and the closing record must be present, in that order, and nothing may
/// follow the closing record but white space.
fn step_text<'a>(path: &str, bytes: &'a [u8]) -> Result<&'a str, Error> {
    let refuse = |why: &str| Error::Refused(format!("{path}: not ISO 10303-21 text: {why}"));
    let text = std::str::from_utf8(bytes).map_err(|_| refuse("the bytes are not text"))?;
    if text.contains('\0') {
        return Err(refuse("the bytes hold a NUL"));
    }
    let body = text.trim_start_matches('\u{feff}').trim_start();
    if !body.starts_with(MAGIC) {
        return Err(refuse("it does not begin with ISO-10303-21;"));
    }
    let header = body.find("HEADER;").ok_or_else(|| refuse("it has no HEADER; section"))?;
    let data = body.find("DATA;").ok_or_else(|| refuse("it has no DATA; section"))?;
    let end = body
        .rfind(END)
        .ok_or_else(|| refuse("it does not end with END-ISO-10303-21;"))?;
    if !(header < data && data < end) {
        return Err(refuse("its HEADER, DATA and closing records are out of order"));
    }
    if !body[end + END.len()..].trim().is_empty() {
        return Err(refuse("text follows END-ISO-10303-21;"));
    }
    Ok(body)
}

/// The `FILE_SCHEMA` record of a STEP header, as written.
fn file_schema(text: &str) -> Option<&str> {
    let start = text.find("FILE_SCHEMA")?;
    let end = text[start..].find(';')?;
    Some(&text[start..start + end])
}

/// The names of every entry of a ZIP central directory, refused by `path` when the bytes are not
/// one. ZIP64 is refused by name: a 3MF build is far smaller than four gigabytes.
fn zip_names(path: &str, bytes: &[u8]) -> Result<Vec<String>, Error> {
    let refuse = |why: &str| Error::Refused(format!("{path}: not a 3MF package: {why}"));
    let u16_at = |at: usize| -> Option<usize> {
        bytes
            .get(at..at + 2)
            .map(|b| usize::from(u16::from_le_bytes([b[0], b[1]])))
    };
    let u32_at = |at: usize| -> Option<usize> {
        bytes
            .get(at..at + 4)
            .and_then(|b| usize::try_from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok())
    };
    if !bytes.starts_with(b"PK\x03\x04") {
        return Err(refuse("it is not a ZIP container"));
    }
    // The end of central directory record: 22 bytes, then a comment of at most 65 535.
    let earliest = bytes.len().saturating_sub(22 + 65_535);
    let eocd = (earliest..=bytes.len().saturating_sub(22))
        .rev()
        .find(|&at| bytes[at..].starts_with(b"PK\x05\x06"))
        .ok_or_else(|| refuse("it has no ZIP central directory"))?;
    let count = u16_at(eocd + 10).ok_or_else(|| refuse("its directory is cut short"))?;
    let offset = u32_at(eocd + 16).ok_or_else(|| refuse("its directory is cut short"))?;
    if count == 0xFFFF || offset == 0xFFFF_FFFF {
        return Err(refuse("ZIP64 containers are not read here"));
    }
    let mut names = Vec::with_capacity(count);
    let mut at = offset;
    for _ in 0..count {
        if !bytes.get(at..).is_some_and(|b| b.starts_with(b"PK\x01\x02")) {
            return Err(refuse("its central directory is damaged"));
        }
        let (Some(name_len), Some(extra), Some(comment)) =
            (u16_at(at + 28), u16_at(at + 30), u16_at(at + 32))
        else {
            return Err(refuse("its central directory is cut short"));
        };
        let name = bytes
            .get(at + 46..at + 46 + name_len)
            .ok_or_else(|| refuse("an entry name is cut short"))?;
        names.push(String::from_utf8_lossy(name).into_owned());
        at += 46 + name_len + extra + comment;
    }
    Ok(names)
}

/// Refuse a derived member of these families whose inputs do not say what it was made from.
///
/// Called by `Session::stage_derived` with each input's role. The rule, for both derived
/// families: at least one input is a mechanical **source** (a feature history or an imported
/// solid), and no input is the file itself. A 3MF build may also name the STEP export it was
/// tessellated from, and an export any other member it read.
pub fn check_inputs(path: &str, inputs: &[(&str, Role)]) -> Result<(), Error> {
    let family = if EXPORT.claims(path).is_some() && IMPORT.claims(path).is_none() {
        &EXPORT
    } else if BUILD.claims(path).is_some() {
        &BUILD
    } else if RECORD.claims(path).is_some() {
        &RECORD
    } else {
        return Ok(());
    };
    if inputs.iter().any(|(input, _)| *input == path) {
        return Err(Error::Refused(format!(
            "{path} names itself as an input; a {} is made from other members",
            family.id
        )));
    }
    let mechanical = crate::objects::directory(Discipline::Mechanical);
    if !inputs
        .iter()
        .any(|(input, role)| input.starts_with(mechanical) && *role == Role::Source)
    {
        return Err(Error::Refused(format!(
            "{path} is a {}, so it must name the mechanical source it was made from (a feature \
             history or an imported solid under {mechanical})",
            family.id
        )));
    }
    Ok(())
}

/// The path a selection names, for a refusal; `fallback` when it names none.
fn key_path<'a>(key: &'a ObjectKey, fallback: &'a str) -> &'a str {
    match key {
        ObjectKey::Source { path } => path.as_str(),
        _ => fallback,
    }
}

/// The file itself as a selection, at the revision its bytes name.
fn resolve_file(
    family: &Family,
    project: &ProjectId,
    key: &ObjectKey,
    revision: Option<RevisionId>,
) -> Result<Resolved, Error> {
    let ObjectKey::Source { .. } = key else {
        return Err(Error::Unsupported {
            what: key.kind().to_owned(),
            reason: format!("a {} resolves as the file itself only", family.id),
        });
    };
    Ok(Resolved {
        object: ObjectRef::new(
            project.clone(),
            Vec::new(),
            Discipline::Mechanical,
            key.clone(),
        )?,
        revision,
        kind: key.kind(),
        value: None,
        links: Vec::new(),
    })
}

/// `mechanical/imports/<name>.step`.
pub struct ImportSource;

impl SourceHandler for ImportSource {
    fn family(&self) -> &'static Family {
        &IMPORT
    }

    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        name_in(path, IMPORTS, ".step")?;
        step_text(path, bytes).map(|_| ())
    }

    /// The imported solid at the revision its own bytes name: their SHA-256.
    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        step_text(key_path(key, IMPORTS), bytes)?;
        let revision = RevisionId(crate::session::sha256_hex(bytes));
        resolve_file(&IMPORT, project, key, Some(revision))
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match step_text(IMPORTS, bytes) {
            Ok(_) => Support::Writable,
            Err(error) => Support::read_only(error.to_string()),
        }
    }
}

/// `mechanical/<part>.solid.json`, the measured record of a part's accepted solid.
pub struct RecordSource;

impl RecordSource {
    /// A JSON object of [`RECORD_SCHEMA`] whose `part` is `named`, the part its path names,
    /// when there is a path to name one.
    fn read(path: &str, named: Option<&str>, bytes: &[u8]) -> Result<(), Error> {
        let refuse = |why: String| Error::Refused(format!("{path}: {why}"));
        let value: serde_json::Value = serde_json::from_slice(bytes)
            .map_err(|why| refuse(format!("not a solid record: not JSON: {why}")))?;
        match value.get("schema").and_then(serde_json::Value::as_str) {
            Some(RECORD_SCHEMA) => {}
            Some(other) => {
                return Err(refuse(format!(
                    "a solid record declares {RECORD_SCHEMA}, and this one declares {other:?}"
                )));
            }
            None => return Err(refuse(format!("a solid record declares {RECORD_SCHEMA}"))),
        }
        let part = value
            .get("part")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| refuse("a solid record names its part".to_owned()))?;
        if let Some(named) = named
            && named != part
        {
            return Err(refuse(format!(
                "it is the record of part {part:?}, and its path names part {named:?}"
            )));
        }
        Ok(())
    }
}

impl SourceHandler for RecordSource {
    fn family(&self) -> &'static Family {
        &RECORD
    }

    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        let mechanical = crate::objects::directory(Discipline::Mechanical);
        let named = name_in(path, mechanical, RECORD_SUFFIX)?;
        RecordSource::read(path, Some(named), bytes)
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        RecordSource::read(key_path(key, "mechanical/*.solid.json"), None, bytes)?;
        resolve_file(&RECORD, project, key, None)
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match RecordSource::read("mechanical/*.solid.json", None, bytes) {
            Ok(()) => Support::Writable,
            Err(error) => Support::read_only(error.to_string()),
        }
    }
}

/// `mechanical/<part>.step`, an AP242 export.
pub struct ExportSource;

impl ExportSource {
    fn read<'a>(path: &str, bytes: &'a [u8]) -> Result<&'a str, Error> {
        let text = step_text(path, bytes)?;
        match file_schema(text) {
            Some(schema) if schema.to_ascii_uppercase().contains("AP242") => Ok(text),
            Some(schema) => Err(Error::Refused(format!(
                "{path}: an export is STEP AP242, and this one declares {schema}"
            ))),
            None => Err(Error::Refused(format!(
                "{path}: an export declares its AP242 schema in FILE_SCHEMA, and this one has none"
            ))),
        }
    }
}

impl SourceHandler for ExportSource {
    fn family(&self) -> &'static Family {
        &EXPORT
    }

    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        name_in(path, crate::objects::directory(Discipline::Mechanical), ".step")?;
        ExportSource::read(path, bytes).map(|_| ())
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        ExportSource::read(key_path(key, "mechanical/*.step"), bytes)?;
        resolve_file(&EXPORT, project, key, None)
    }

    /// A valid export admits regeneration; one this build cannot read is kept as it is.
    fn support(&self, bytes: &[u8]) -> Support {
        match ExportSource::read("mechanical/*.step", bytes) {
            Ok(_) => Support::Writable,
            Err(error) => Support::read_only(error.to_string()),
        }
    }
}

/// `mechanical/<part>.3mf`, a binary OPC package.
pub struct BuildSource;

impl BuildSource {
    fn read(path: &str, bytes: &[u8]) -> Result<(), Error> {
        let names = zip_names(path, bytes)?;
        let has = |name: &str| names.iter().any(|n| n.eq_ignore_ascii_case(name));
        for (part, what) in [
            ("[Content_Types].xml", "its content types"),
            ("_rels/.rels", "its root relationships"),
        ] {
            if !has(part) {
                return Err(Error::Refused(format!(
                    "{path}: not a 3MF package: {what} ({part}) are missing"
                )));
            }
        }
        if !names
            .iter()
            .any(|n| n.to_ascii_lowercase().ends_with(".model"))
        {
            return Err(Error::Refused(format!(
                "{path}: not a 3MF package: it holds no .model part"
            )));
        }
        Ok(())
    }
}

impl SourceHandler for BuildSource {
    fn family(&self) -> &'static Family {
        &BUILD
    }

    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        name_in(path, crate::objects::directory(Discipline::Mechanical), ".3mf")?;
        BuildSource::read(path, bytes)
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        BuildSource::read(key_path(key, "mechanical/*.3mf"), bytes)?;
        resolve_file(&BUILD, project, key, None)
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match BuildSource::read("mechanical/*.3mf", bytes) {
            Ok(()) => Support::Writable,
            Err(error) => Support::read_only(error.to_string()),
        }
    }
}

/// The byte-for-byte copy of a verified mechanical export in a release.
pub(crate) struct Released;
static SHIPPED: Family = Family {
    id: "release-solid",
    directory: "release/",
    extensions: &[".step", ".3mf"],
    role: Role::Derived,
    operations: &["read", "regenerate"],
};
impl SourceHandler for Released {
    fn family(&self) -> &'static Family { &SHIPPED }

    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        if path.ends_with(".step") {
            ExportSource::read(path, bytes).map(|_| ())
        } else {
            BuildSource::read(path, bytes)
        }
    }

    fn resolve(&self, project: &ProjectId, bytes: &[u8], key: &ObjectKey) -> Result<Resolved, Error> {
        let ObjectKey::Source { path } = key else {
            return Err(Error::Unsupported {
                what: key.kind().to_owned(),
                reason: "Choose the exported solid file.".to_owned(),
            });
        };
        self.validate(path, bytes)?;
        Ok(Resolved {
            object: ObjectRef::new(project.clone(), Vec::new(), Discipline::Release, key.clone())?,
            revision: None,
            kind: key.kind(),
            value: None,
            links: Vec::new(),
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        let path = if bytes.starts_with(b"PK") { "release/*.3mf" } else { "release/*.step" };
        match self.validate(path, bytes) {
            Ok(()) => Support::Writable,
            Err(e) => Support::read_only(e.to_string()),
        }
    }
}

