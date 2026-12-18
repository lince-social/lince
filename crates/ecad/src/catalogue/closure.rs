//! A fetched part's locally permitted closure: its row, inspection and manifest with every
//! present file whose local use is allowed, each with its content hash and redistribution right.
//! Files kept for local use are not therefore shareable. The package reopens offline, without
//! the catalogue or the library roots, and imports its part again from the files it holds.
use super::inspect::{ArtifactKind, Inspection, Permission, Presence};
use super::{Entry, Fetched, hex};
use crate::kicad::component::{LIBRARY, LibraryFiles};
use crate::kicad::edit::{Change, Edit, Target};
use crate::kicad::library_table::TableKind;
use crate::kicad::sexpr::write;
use crate::kicad::symbol::{copied_definition, definition_text};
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

/// What a project library keeps of a part ([`Package::library_edits`]).
struct LibraryCopy<'a> {
    key: &'a str,
    /// Its symbol's `(symbol ...)` text, from the kept symbol library.
    definition: String,
    /// Its footprint's name.
    footprint: String,
    /// `Ailuros:<footprint>`, as the copied symbol names it.
    footprint_id: String,
    /// The kept footprint file.
    footprint_bytes: &'a [u8],
}

impl LibraryCopy<'_> {
    /// The footprint added beside the symbol, unless the library already holds these very bytes
    /// under its name (`held`); other bytes under that name are refused, never overwritten.
    fn footprint_edit(&self, files: &LibraryFiles, held: Option<&[u8]>) -> Result<Option<Edit>> {
        let path = files.footprint_file(&self.footprint);
        match held {
            None => Ok(Some(Edit {
                file: path,
                target: Target::Root,
                change: Change::AddLibraryFootprint {
                    text: String::from_utf8(self.footprint_bytes.to_vec())
                        .map_err(|_| format!("{}: its footprint is not UTF-8 text", self.key))?,
                },
            })),
            Some(held) if held == self.footprint_bytes => Ok(None),
            Some(_) => Err(format!(
                "{path} already holds another footprint named {}; a kept part never overwrites one",
                self.footprint
            )),
        }
    }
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

    /// The KiCad edits that land this part in a project's own library (`files`), so a sheet
    /// places it like any part of the project: its symbol copied as `Ailuros:<key>`, one symbol
    /// per kept row, naming its footprint `Ailuros:<footprint>`; the footprint as its own
    /// `.kicad_mod`, unless the library already holds these very bytes (`held_footprint`, a
    /// footprint several rows share); and the `Ailuros` nickname registered where a table lacks
    /// it. A footprint of that name with other bytes is refused, never overwritten.
    pub fn library_edits(
        &self,
        files: &LibraryFiles,
        held_footprint: Option<&[u8]>,
    ) -> Result<Vec<Edit>> {
        let copy = self.library_copy()?;
        let footprint = copy.footprint_edit(files, held_footprint)?;
        let mut edits = vec![Edit {
            file: files.symbols.clone(),
            target: Target::Root,
            change: Change::CopyLibrarySymbol {
                definition: copy.definition,
                name: self.entry.key.clone(),
                footprint: copy.footprint_id,
            },
        }];
        edits.extend(footprint);
        for (needed, kind) in [
            (files.register_symbols, TableKind::Symbol),
            (files.register_footprints, TableKind::Footprint),
        ] {
            if needed {
                edits.push(Edit {
                    file: kind.file().to_owned(),
                    target: Target::Root,
                    change: Change::RegisterLibrary { kind },
                });
            }
        }
        Ok(edits)
    }

    /// The KiCad edits that carry an accepted update of this kept part (`self`, as it was kept)
    /// to `newer` in the project's own library (`files`), so the offline copy agrees with the
    /// accepted fork: its symbol replaced in place, guarded by the copy as it was kept; its
    /// footprint replaced when its bytes changed, guarded by the bytes as they were kept, or
    /// added beside it when the newer release names another one (`held_footprint`: what the
    /// library holds under that newer name, as in [`Package::library_edits`]). Nothing that did
    /// not change is written. A footprint other kept parts share is the caller's to guard.
    pub fn library_update(
        &self,
        newer: &Package,
        files: &LibraryFiles,
        held_footprint: Option<&[u8]>,
    ) -> Result<Vec<Edit>> {
        let key = &self.entry.key;
        if newer.entry.key != *key {
            return Err(format!(
                "{key} is not updated by {}: they are different parts",
                newer.entry.key
            ));
        }
        let (old, new) = (self.library_copy()?, newer.library_copy()?);
        let kept = write(&copied_definition(&old.definition, key, &old.footprint_id)?);
        let updated = write(&copied_definition(&new.definition, key, &new.footprint_id)?);
        let mut edits = Vec::new();
        if kept != updated {
            edits.push(Edit {
                file: files.symbols.clone(),
                target: Target::Root,
                change: Change::ReplaceLibrarySymbol {
                    expected: kept,
                    definition: new.definition.clone(),
                    name: key.clone(),
                    footprint: new.footprint_id.clone(),
                },
            });
        }
        if new.footprint != old.footprint {
            edits.extend(new.footprint_edit(files, held_footprint)?);
        } else if new.footprint_bytes != old.footprint_bytes {
            let text = |bytes: &[u8]| {
                String::from_utf8(bytes.to_vec())
                    .map_err(|_| format!("{key}: its footprint is not UTF-8 text"))
            };
            edits.push(Edit {
                file: files.footprint_file(&new.footprint),
                target: Target::Root,
                change: Change::ReplaceLibraryFootprint {
                    expected: text(old.footprint_bytes)?,
                    text: text(new.footprint_bytes)?,
                },
            });
        }
        Ok(edits)
    }

    /// What a project library keeps of this part: its symbol's definition, its footprint's
    /// name and bytes.
    fn library_copy(&self) -> Result<LibraryCopy<'_>> {
        let key = &self.entry.key;
        let name_of = |reference: &str| {
            reference
                .split_once(':')
                .map(|(_, name)| name.to_owned())
                .filter(|name| !name.is_empty())
                .ok_or_else(|| format!("{key}: {reference:?} is not Library:Name"))
        };
        let symbol = name_of(&self.entry.symbol)?;
        let footprint = name_of(&self.entry.footprint)?;
        let kept = |kind: ArtifactKind| {
            self.file(kind).ok_or_else(|| {
                format!(
                    "{key}: its {} is not kept locally, so no project library can hold it",
                    kind.name()
                )
            })
        };
        let symbol_file = kept(ArtifactKind::Symbol)?;
        let footprint_file = kept(ArtifactKind::Footprint)?;
        Ok(LibraryCopy {
            key,
            definition: definition_text(&symbol_file.path, &symbol_file.bytes, &symbol)?,
            footprint_id: format!("{LIBRARY}:{footprint}"),
            footprint,
            footprint_bytes: &footprint_file.bytes,
        })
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
