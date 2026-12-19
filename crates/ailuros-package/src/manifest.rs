//! The version 1 `manifest.json`: a typed reader, a byte-stable writer and the Record's schema.
//!
//! The manifest is the inventory. It names the container contract (`format`, `version`), the
//! durable identity of the snapshot (`project`, `revision`), the primary design (`entry`) and one
//! entry per payload, excluding itself. [`Manifest::from_json`] is the enforcement the Record asks
//! for: the published JSON Schema checks structure only, so this reader additionally refuses
//! repeated keys, unknown fields, a non-`ailuros` format, a version other than 1, a digest that is
//! not 64 lowercase hex characters, a path that breaks the rules in [`crate::path`], and role
//! fields that disagree with the role. Resolving paths against the payload, verifying bytes and
//! checking that derived inputs exist and are acyclic belong to [`crate::read::Package`].
//!
//! **Duplicate keys.** `serde_json` accepts a repeated object key and keeps one value, so a
//! manifest could declare `"revision"` twice and a reader could silently pick either. Before any
//! typing, [`Manifest::from_json`] walks the raw document with a seed that records the keys of
//! every object it meets and refuses the first repeat, naming it.
//!
//! **Byte stability.** [`Manifest::to_json`] emits the keys of every object in sorted order and
//! ends with a newline, which is exactly how the reference archives are written, so reading a
//! manifest and writing it back reproduces its bytes. That is why the fields below are declared in
//! sorted order: `serde` emits a struct's fields in declaration order, and `serde_json` is built
//! with `preserve_order` in this workspace, so declaration order is the only order under this
//! crate's control.

use crate::error::{Error, Result};
use crate::path::PackagePath;
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::BTreeSet;
use std::fmt;

/// The literal `format` every version 1 container carries.
pub const FORMAT: &str = "ailuros";
/// The only container version this crate reads and writes.
pub const VERSION: u64 = 1;
/// The inventory's own name at the root of the container.
pub const MANIFEST_NAME: &str = "manifest.json";

/// The JSON Schema 2020-12 the Record publishes for the manifest, verbatim.
///
/// It checks structure. A reader still has to resolve paths, enforce unique names, verify bytes,
/// ensure that the entry names a source and check that derived inputs exist and are acyclic, which
/// is what this crate does. The constant exists so a tool can emit the schema alongside a package
/// without restating it.
pub const MANIFEST_SCHEMA: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "required": ["format", "version", "project", "revision", "entry", "files"],
  "additionalProperties": false,
  "properties": {
    "format": {"const": "ailuros"},
    "version": {"type": "integer", "const": 1},
    "project": {"$ref": "#/$defs/text"},
    "revision": {"$ref": "#/$defs/text"},
    "entry": {"$ref": "#/$defs/text"},
    "files": {"type": "array", "minItems": 1, "items": {"$ref": "#/$defs/file"}}
  },
  "$defs": {
    "text": {"type": "string", "minLength": 1},
    "file": {
      "type": "object",
      "required": ["path", "role", "sha256"],
      "additionalProperties": false,
      "properties": {
        "path": {"$ref": "#/$defs/text"},
        "role": {"enum": ["source", "reference", "evidence", "derived"]},
        "sha256": {"type": "string", "minLength": 64, "maxLength": 64, "pattern": "^[a-f0-9]{64}$"},
        "inputs": {"type": "array", "minItems": 1, "uniqueItems": true, "items": {"$ref": "#/$defs/text"}},
        "producer": {"$ref": "#/$defs/text"}
      },
      "if": {"properties": {"role": {"const": "derived"}}},
      "then": {"required": ["inputs", "producer"]}
    }
  }
}"##;

/// How the bytes of one member arose. A directory alone cannot decide this.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// An editable input.
    Source,
    /// An independent fixture, written by hand and not generated from the sources.
    Reference,
    /// A physical observation, immutable once recorded.
    Evidence,
    /// A generated file, which must name its actual inputs and the producing tool.
    Derived,
}

impl Role {
    /// The spelling this role carries in the manifest.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Reference => "reference",
            Self::Evidence => "evidence",
            Self::Derived => "derived",
        }
    }
}

/// One payload entry. Fields are declared in the sorted order the manifest emits them in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FileEntry {
    /// The actual input paths of a `derived` member, in the order declared. Absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Vec<PackagePath>>,
    /// The member this entry declares.
    pub path: PackagePath,
    /// The producing tool and version of a `derived` member. Absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub producer: Option<String>,
    /// How the bytes arose.
    pub role: Role,
    /// Lowercase hexadecimal SHA-256 over the original bytes, 64 characters.
    pub sha256: String,
}

impl FileEntry {
    /// A non-derived entry: no inputs, no producer.
    pub fn plain(path: PackagePath, role: Role, sha256: String) -> Self {
        Self {
            inputs: None,
            path,
            producer: None,
            role,
            sha256,
        }
    }

    /// A `derived` entry with its actual inputs and producing tool.
    pub fn derived(
        path: PackagePath,
        sha256: String,
        inputs: Vec<PackagePath>,
        producer: String,
    ) -> Self {
        Self {
            inputs: Some(inputs),
            path,
            producer: Some(producer),
            role: Role::Derived,
            sha256,
        }
    }

    /// Whether the role and the role-dependent fields agree, and the digest is well formed.
    fn check(&self) -> Result<()> {
        let path = self.path.to_string();
        if !is_digest(&self.sha256) {
            return Err(Error::MalformedManifest(format!(
                "sha256 of {path} is not 64 lowercase hexadecimal characters"
            )));
        }
        match self.role {
            Role::Derived => {
                let inputs = self
                    .inputs
                    .as_ref()
                    .ok_or_else(|| Error::RoleFields(path.clone()))?;
                let producer = self
                    .producer
                    .as_ref()
                    .ok_or_else(|| Error::RoleFields(path.clone()))?;
                if inputs.is_empty() || producer.trim().is_empty() {
                    return Err(Error::RoleFields(path));
                }
                let mut seen = BTreeSet::new();
                for input in inputs {
                    if !seen.insert(input) {
                        return Err(Error::DuplicatePath(input.to_string()));
                    }
                }
                Ok(())
            }
            _ if self.inputs.is_some() || self.producer.is_some() => Err(Error::RoleFields(path)),
            _ => Ok(()),
        }
    }
}

/// The typed version 1 inventory. Fields are declared in the sorted order the manifest emits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Manifest {
    /// The primary design, which must name a member whose role is `source`.
    pub entry: PackagePath,
    /// One entry per payload, excluding the manifest itself, ordered by path.
    pub files: Vec<FileEntry>,
    /// Always [`FORMAT`].
    pub format: String,
    /// The stable project identifier, which survives every revision.
    pub project: String,
    /// The immutable revision identifier within that project.
    pub revision: String,
    /// Always [`VERSION`].
    pub version: u64,
}

impl Manifest {
    /// Build a version 1 manifest from its parts, sorting `files` by path.
    pub fn new(
        project: String,
        revision: String,
        entry: PackagePath,
        mut files: Vec<FileEntry>,
    ) -> Self {
        files.sort_by(|a, b| a.path.as_str().cmp(b.path.as_str()));
        Self {
            entry,
            files,
            format: FORMAT.to_owned(),
            project,
            revision,
            version: VERSION,
        }
    }

    /// Read and type the manifest bytes of a version 1 container.
    ///
    /// Refuses, in this order: a repeated key in any object, JSON that is not the documented shape,
    /// an unknown field, a format other than `ailuros`, a version other than 1, an empty identity,
    /// an unusable path, a malformed digest and role fields that disagree with the role.
    pub fn from_json(bytes: &[u8]) -> Result<Self> {
        reject_duplicate_keys(bytes)?;
        Self::version_1(bytes)
    }

    /// Read the manifest bytes of any container, dispatching on the declared version before a
    /// single entry is typed.
    ///
    /// Refuses a repeated key first, then reads `format` and `version` alone and hands the bytes
    /// to the reader of that version. Version 1 is the only reader: any other version is refused
    /// as [`Error::UnsupportedVersion`] whatever fields it carries, so a later contract's new or
    /// missing fields are never reported as a malformed version 1 manifest and nothing of it is
    /// typed, exposed or converted.
    pub fn dispatch(bytes: &[u8]) -> Result<Self> {
        reject_duplicate_keys(bytes)?;
        match probe_version(bytes)? {
            VERSION => Self::version_1(bytes),
            other => Err(Error::UnsupportedVersion(other)),
        }
    }

    /// The version 1 reader, after duplicate keys have been refused.
    fn version_1(bytes: &[u8]) -> Result<Self> {
        let raw: RawManifest = serde_json::from_slice(bytes)
            .map_err(|error| Error::MalformedManifest(error.to_string()))?;
        if raw.format != FORMAT {
            return Err(Error::UnsupportedFormat);
        }
        if raw.version != VERSION {
            return Err(Error::UnsupportedVersion(raw.version));
        }
        for (field, value) in [("project", &raw.project), ("revision", &raw.revision)] {
            if value.trim().is_empty() {
                return Err(Error::MalformedManifest(format!("{field} is empty")));
            }
        }
        if raw.files.is_empty() {
            return Err(Error::MalformedManifest("files is empty".to_owned()));
        }
        let mut files = Vec::with_capacity(raw.files.len());
        for file in raw.files {
            let inputs = match file.inputs {
                Some(inputs) => Some(
                    inputs
                        .iter()
                        .map(|input| PackagePath::read(input.as_str()))
                        .collect::<Result<Vec<_>>>()?,
                ),
                None => None,
            };
            let entry = FileEntry {
                inputs,
                path: PackagePath::read(&file.path)?,
                producer: file.producer,
                role: file.role,
                sha256: file.sha256,
            };
            entry.check()?;
            files.push(entry);
        }
        Ok(Self {
            entry: PackagePath::read(&raw.entry)?,
            files,
            format: raw.format,
            project: raw.project,
            revision: raw.revision,
            version: raw.version,
        })
    }

    /// The exact bytes this manifest publishes: sorted keys, two-space indentation, final newline.
    pub fn to_json(&self) -> Result<String> {
        let mut text = serde_json::to_string_pretty(self)
            .map_err(|error| Error::MalformedManifest(error.to_string()))?;
        text.push('\n');
        Ok(text)
    }

    /// The entry for one member, if it is declared.
    pub fn file(&self, path: &PackagePath) -> Option<&FileEntry> {
        self.files.iter().find(|file| &file.path == path)
    }
}

/// Read only `format` and `version`, so an unrecognized version stays available for inspection
/// without destructive conversion.
pub fn probe_version(bytes: &[u8]) -> Result<u64> {
    let probe: VersionProbe = serde_json::from_slice(bytes)
        .map_err(|error| Error::MalformedManifest(error.to_string()))?;
    if probe.format != FORMAT {
        return Err(Error::UnsupportedFormat);
    }
    Ok(probe.version)
}

/// Whether a string is 64 lowercase hexadecimal characters.
pub fn is_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The manifest as published, before paths and roles are typed.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawManifest {
    entry: String,
    files: Vec<RawFileEntry>,
    format: String,
    project: String,
    revision: String,
    version: u64,
}

/// One file entry as published, before its path is typed.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFileEntry {
    inputs: Option<Vec<String>>,
    path: String,
    producer: Option<String>,
    role: Role,
    sha256: String,
}

/// Only the two fields that decide whether a container can be read at all.
#[derive(Deserialize)]
struct VersionProbe {
    format: String,
    version: u64,
}

/// Walk the raw document and refuse the first object key that repeats.
fn reject_duplicate_keys(bytes: &[u8]) -> Result<()> {
    let found = Cell::new(None);
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let seed = DuplicateScan { found: &found };
    match seed.deserialize(&mut deserializer) {
        Ok(()) => deserializer
            .end()
            .map_err(|error| Error::MalformedManifest(error.to_string())),
        Err(error) => match found.take() {
            Some(key) => Err(Error::DuplicateKey(key)),
            None => Err(Error::MalformedManifest(error.to_string())),
        },
    }
}

/// A seed that reads any JSON value for its object keys alone, recording the first repeat.
#[derive(Clone, Copy)]
struct DuplicateScan<'a> {
    found: &'a Cell<Option<String>>,
}

impl<'de> DeserializeSeed<'de> for DuplicateScan<'_> {
    type Value = ();
    fn deserialize<D>(self, deserializer: D) -> std::result::Result<(), D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for DuplicateScan<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }

    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }

    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }

    fn visit_i128<E: de::Error>(self, _: i128) -> std::result::Result<(), E> {
        Ok(())
    }

    fn visit_u128<E: de::Error>(self, _: u128) -> std::result::Result<(), E> {
        Ok(())
    }

    fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<(), E> {
        Ok(())
    }

    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }

    fn visit_bytes<E: de::Error>(self, _: &[u8]) -> std::result::Result<(), E> {
        Ok(())
    }

    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }

    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }

    fn visit_some<D>(self, deserializer: D) -> std::result::Result<(), D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        self.deserialize(deserializer)
    }

    fn visit_newtype_struct<D>(self, deserializer: D) -> std::result::Result<(), D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        self.deserialize(deserializer)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut access: A) -> std::result::Result<(), A::Error> {
        while access.next_element_seed(self)?.is_some() {}
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> std::result::Result<(), A::Error> {
        let mut seen = BTreeSet::new();
        while let Some(key) = access.next_key::<String>()? {
            if !seen.insert(key.clone()) {
                self.found.set(Some(key.clone()));
                return Err(de::Error::custom(format!("duplicate key {key}")));
            }
            access.next_value_seed(self)?;
        }
        Ok(())
    }
}
