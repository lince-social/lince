//! A fetched part's locally permitted closure: its row, inspection and manifest with every
//! present file whose local use is allowed, each with its content hash and redistribution right.
//! Files kept for local use are not therefore shareable. The package reopens offline, without
//! the catalogue or the library roots, and imports its part again from the files it holds.
use super::inspect::{ArtifactKind, Inspection, Permission, Presence};
use super::{Entry, Fetched, hex};
use crate::library::{self, Manifest};
use crate::{Part, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const SCHEMA: u16 = 1;
/// A saved package's size limit.
const PACKAGE_LIMIT: usize = 32 << 20;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackedFile {
    pub kind: ArtifactKind,
    pub path: String,
    pub sha256: String,
    pub redistribute: Permission,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Package {
    pub schema: u16,
    pub catalogue: String,
    pub catalogue_revision: String,
    pub entry: Entry,
    pub inspection: Inspection,
    /// The importer's manifest; absent when the part was not importable.
    pub manifest: Option<Manifest>,
    pub files: Vec<PackedFile>,
    /// Artifacts left out of the closure, and why.
    pub withheld: Vec<String>,
}

pub(super) fn package(f: &Fetched) -> Package {
    let mut files = Vec::new();
    let mut withheld = Vec::new();
    for a in &f.inspection.artifacts {
        let label = a.label();
        let loaded = f
            .loaded
            .iter()
            .find(|l| l.kind == a.kind && l.path == a.path);
        match (&a.presence, loaded) {
            (Presence::Present { sha256, .. }, Some(l))
                if a.rights.local_use == Permission::Allowed =>
            {
                if !files
                    .iter()
                    .any(|p: &PackedFile| p.kind == a.kind && p.path == a.path)
                {
                    files.push(PackedFile {
                        kind: a.kind,
                        path: a.path.clone(),
                        sha256: sha256.clone(),
                        redistribute: a.rights.redistribute,
                        bytes: l.bytes.clone(),
                    });
                }
            }
            (Presence::Present { .. }, Some(_)) => {
                withheld.push(format!("{label}: local use {}", a.rights.local_use.says()));
            }
            (Presence::Present { .. }, None) => {
                withheld.push(format!("{label}: not readable as its format"));
            }
            (Presence::Missing, _) => withheld.push(format!("{label}: file missing")),
            (Presence::Refused(e), _) => withheld.push(format!("{label}: {e}")),
        }
    }
    Package {
        schema: SCHEMA,
        catalogue: f.catalogue.clone(),
        catalogue_revision: f.catalogue_revision.clone(),
        entry: f.entry.clone(),
        inspection: f.inspection.clone(),
        manifest: f.manifest.clone(),
        files,
        withheld,
    }
}

impl Package {
    /// The payload the persistence owner stores.
    pub fn save(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if bytes.len() > PACKAGE_LIMIT {
            return Err("part package exceeds its save budget".into());
        }
        Ok(bytes)
    }

    /// Reopens a saved package offline; every file must match its hash.
    pub fn reopen(data: &[u8]) -> Result<Self> {
        if data.len() > PACKAGE_LIMIT {
            return Err("part package exceeds its decode limit".into());
        }
        let package: Self = serde_json::from_slice(data).map_err(|e| e.to_string())?;
        if package.schema != SCHEMA {
            return Err("unsupported part package schema".into());
        }
        package.verify()?;
        Ok(package)
    }

    /// Checks every packed file against its hash.
    pub(super) fn verify(&self) -> Result<()> {
        for f in &self.files {
            if hex(&Sha256::digest(&f.bytes)) != f.sha256 {
                return Err(format!(
                    "{} {}: content does not match its hash",
                    f.kind.name(),
                    f.path
                ));
            }
        }
        Ok(())
    }

    pub fn file(&self, kind: ArtifactKind) -> Option<&PackedFile> {
        self.files.iter().find(|f| f.kind == kind)
    }

    fn text(&self, kind: ArtifactKind) -> Result<&str> {
        let file = self
            .file(kind)
            .ok_or_else(|| format!("the {} is not in the local closure", kind.name()))?;
        std::str::from_utf8(&file.bytes).map_err(|e| e.to_string())
    }

    /// The part, imported again from the packed symbol and footprint.
    pub fn part(&self) -> Result<Part> {
        let manifest = self
            .manifest
            .as_ref()
            .ok_or_else(|| match &self.inspection.import {
                Err(e) => format!("not importable: {e}"),
                Ok(()) => "the package has no manifest".to_string(),
            })?;
        library::import(
            manifest,
            self.text(ArtifactKind::Symbol)?,
            self.text(ArtifactKind::Footprint)?,
        )
    }

    /// The files whose redistribution is allowed.
    pub fn shareable(&self) -> impl Iterator<Item = &PackedFile> {
        self.files
            .iter()
            .filter(|f| f.redistribute == Permission::Allowed)
    }

    /// The kept files that may not be passed on, and why.
    pub fn not_shareable(&self) -> Vec<String> {
        self.files
            .iter()
            .filter(|f| f.redistribute != Permission::Allowed)
            .map(|f| {
                format!(
                    "{} {}: redistribution {}",
                    f.kind.name(),
                    f.path,
                    f.redistribute.says()
                )
            })
            .collect()
    }
}
