use crate::error::{Error, Result};
use crate::path::PackagePath;
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::BTreeSet;
use std::fmt;

pub const FORMAT: &str = "ailuros";
pub const VERSION: u64 = 1;
pub const MANIFEST_NAME: &str = "manifest.json";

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Source,
    Reference,
    Evidence,
    Derived,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Reference => "reference",
            Self::Evidence => "evidence",
            Self::Derived => "derived",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FileEntry {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Vec<PackagePath>>,
    pub path: PackagePath,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub producer: Option<String>,
    pub role: Role,
    pub sha256: String,
}

impl FileEntry {
    pub fn plain(path: PackagePath, role: Role, sha256: String) -> Self {
        Self {
            inputs: None,
            path,
            producer: None,
            role,
            sha256,
        }
    }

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Manifest {
    pub entry: PackagePath,
    pub files: Vec<FileEntry>,
    pub format: String,
    pub project: String,
    pub revision: String,
    pub version: u64,
}

impl Manifest {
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

    pub fn from_json(bytes: &[u8]) -> Result<Self> {
        reject_duplicate_keys(bytes)?;
        Self::version_1(bytes)
    }

    pub fn dispatch(bytes: &[u8]) -> Result<Self> {
        reject_duplicate_keys(bytes)?;
        match probe_version(bytes)? {
            VERSION => Self::version_1(bytes),
            other => Err(Error::UnsupportedVersion(other)),
        }
    }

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

    pub fn to_json(&self) -> Result<String> {
        let mut text = serde_json::to_string_pretty(self)
            .map_err(|error| Error::MalformedManifest(error.to_string()))?;
        text.push('\n');
        Ok(text)
    }

    pub fn file(&self, path: &PackagePath) -> Option<&FileEntry> {
        self.files.iter().find(|file| &file.path == path)
    }
}

pub fn probe_version(bytes: &[u8]) -> Result<u64> {
    let probe: VersionProbe = serde_json::from_slice(bytes)
        .map_err(|error| Error::MalformedManifest(error.to_string()))?;
    if probe.format != FORMAT {
        return Err(Error::UnsupportedFormat);
    }
    Ok(probe.version)
}

pub fn is_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFileEntry {
    inputs: Option<Vec<String>>,
    path: String,
    producer: Option<String>,
    role: Role,
    sha256: String,
}

#[derive(Deserialize)]
struct VersionProbe {
    format: String,
    version: u64,
}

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
