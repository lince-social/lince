//! The reader of the first scene format (stages 002 to 005, M1.R10): a `HEAD` file naming a
//! manifest page, JSON pages named by their digests, an optional definition index and an
//! optional index of accepted receipts. Everything here only reads: the format is never written
//! again (02.T13).

use super::*;
use nucleus::canvas::scene::{
    CanvasBinding, DefinitionKind, DocumentId, MAX_PARTS, Part, Pin, RootId, Slot,
    definitions::DEFINITION_DOMAIN, operation::Receipt,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

const ROOT: &str = "lince.workspace.manifest.v1";
const PARTS: &str = "lince.workspace.parts.v1";
const SLOTS: &str = "lince.workspace.slots.v1";
const PROFILE: &str = "definition-library/1";
const DEFINITION_INDEX: &str = "lince.workspace.definition-index.v1";
const REQUEST_INDEX: &str = "lince.workspace.request-index.v1";
const RECEIPT: &str = "lince.workspace.edit-receipt.v1";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    schema: u32,
    required_profiles: Vec<String>,
    document_id: DocumentId,
    parent: Option<CanonicalHash>,
    root_occurrence: RootId,
    unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    canvas: Option<CanvasBinding>,
    definitions: CanonicalHash,
    placements: CanonicalHash,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum Head {
    Legacy(CanonicalHash),
    Journal(IndexedHead),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct IndexedHead {
    revision: CanonicalHash,
    receipts: CanonicalHash,
    last_request: String,
}

impl Head {
    fn revision(&self) -> &CanonicalHash {
        match self {
            Self::Legacy(hash) => hash,
            Self::Journal(head) => &head.revision,
        }
    }
}

/// One row of a definition index: a pin, and its name when it may leave the document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    pin: Pin,
    name: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Index {
    Leaf(BTreeMap<String, CanonicalHash>),
    Branch(BTreeMap<u8, CanonicalHash>),
}

fn digest<T: Serialize>(purpose: &str, value: &T) -> io::Result<CanonicalHash> {
    canonical_hash(purpose, value).map_err(invalid)
}

fn page_path(dir: &Path, hash: &CanonicalHash) -> PathBuf {
    dir.join("pages").join(format!(
        "{}.json",
        hash.as_str().trim_start_matches("sha256:")
    ))
}

fn page<T: DeserializeOwned + Serialize>(
    dir: &Path,
    purpose: &str,
    hash: &CanonicalHash,
) -> io::Result<T> {
    let value = read(&page_path(dir, hash))?;
    if digest(purpose, &value)? != *hash {
        return Err(invalid("Scene page digest mismatch."));
    }
    Ok(value)
}

fn profiles(bound: bool, indexed: bool) -> Vec<String> {
    let mut profiles = vec!["composition/1".into()];
    if bound {
        profiles.push("canvas-room/1".into());
    }
    if indexed {
        profiles.push(PROFILE.into());
    }
    profiles
}

impl Manifest {
    fn indexed(&self) -> io::Result<bool> {
        let indexed = self.required_profiles.iter().any(|p| p == PROFILE);
        if self.format != "lince.workspace.model"
            || self.schema != 1
            || self.required_profiles != profiles(self.canvas.is_some(), indexed)
            || self.unit != "m"
            || !self.document_id.valid()
            || !self.root_occurrence.valid()
        {
            return Err(invalid(
                "Unsupported scene format, required profile or unit.",
            ));
        }
        Ok(indexed)
    }
}

fn needs_index(scene: &Scene) -> bool {
    scene.parts.iter().any(|p| {
        p.source.is_some()
            || p.local_only
            || !p.requires.is_empty()
            || p.intrinsic != DefinitionKind::Part
    }) || scene
        .parts
        .iter()
        .map(|p| &p.id)
        .collect::<BTreeSet<_>>()
        .len()
        != scene.parts.len()
}

fn unpack(mut body: Part, row: &Entry, owner: &DocumentId) -> io::Result<Part> {
    body.validate().map_err(invalid)?;
    if body.source.is_some()
        || body.local_only
        || body.id != row.pin.part
        || row.name.as_ref().is_some_and(|name| name != &body.name)
    {
        return Err(invalid(
            "Definition body disagrees with its catalogue entry.",
        ));
    }
    body.source = (&row.pin.document != owner).then(|| row.pin.document.clone());
    body.local_only = row.name.is_none();
    Ok(body)
}

fn read_definitions(dir: &Path, manifest: &Manifest) -> io::Result<Vec<Part>> {
    let rows: Vec<Entry> = page(dir, DEFINITION_INDEX, &manifest.definitions)?;
    let mut pins = BTreeSet::new();
    if rows.len() > MAX_PARTS || rows.iter().any(|r| !r.pin.valid() || !pins.insert(&r.pin)) {
        return Err(invalid("Invalid or duplicate definition catalogue entry."));
    }
    rows.iter()
        .map(|r| {
            unpack(
                page(dir, DEFINITION_DOMAIN, &r.pin.revision)?,
                r,
                &manifest.document_id,
            )
        })
        .collect()
}

fn load_revision(dir: &Path, revision: &CanonicalHash) -> io::Result<Scene> {
    let manifest: Manifest = page(dir, ROOT, revision)?;
    let indexed = manifest.indexed()?;
    let parts = if indexed {
        read_definitions(dir, &manifest)?
    } else {
        page::<Vec<Part>>(dir, PARTS, &manifest.definitions)?
    };
    let slots: Vec<Slot> = page(dir, SLOTS, &manifest.placements)?;
    let scene = Scene {
        document: manifest.document_id,
        root: manifest.root_occurrence,
        canvas: manifest.canvas,
        parts: Arc::new(parts),
        slots: Arc::new(slots),
    };
    if !indexed && needs_index(&scene) {
        return Err(invalid(
            "Extended definitions require the definition library profile.",
        ));
    }
    scene.validate().map_err(invalid)?;
    Ok(scene)
}

fn digit(id: &str, depth: usize) -> io::Result<u8> {
    id.as_bytes()
        .iter()
        .rev()
        .take(26)
        .nth(depth)
        .copied()
        .ok_or_else(|| invalid("Invalid request index depth."))
}

fn lookup(dir: &Path, mut index: CanonicalHash, id: &str) -> io::Result<Option<Receipt>> {
    for depth in 0..=26 {
        match page(dir, REQUEST_INDEX, &index)? {
            Index::Leaf(entries) => {
                return entries
                    .get(id)
                    .map(|hash| {
                        let receipt: Receipt = page(dir, RECEIPT, hash)?;
                        if receipt.edit.request_id != id {
                            return Err(invalid("Receipt identity mismatch."));
                        }
                        Ok(receipt)
                    })
                    .transpose();
            }
            Index::Branch(children) => match children.get(&digit(id, depth)?) {
                Some(hash) => index = hash.clone(),
                None => return Ok(None),
            },
        }
    }
    Err(invalid("Invalid receipt index."))
}

fn by_id(
    dir: &Path,
    head: &IndexedHead,
    document: &DocumentId,
    id: &str,
) -> io::Result<Option<Receipt>> {
    nucleus::canvas::request_identifier(id).map_err(invalid)?;
    let receipt = lookup(dir, head.receipts.clone(), id)?;
    if receipt
        .as_ref()
        .is_some_and(|r| &r.edit.document != document)
    {
        return Err(invalid("Receipt belongs to another document."));
    }
    Ok(receipt)
}

fn head(dir: &Path) -> io::Result<Head> {
    if !fs::symlink_metadata(dir.join("pages"))?.is_dir() {
        return Err(invalid("Expected a scene pages directory."));
    }
    read(&dir.join("HEAD"))
}

/// The scene published in a folder of the first format, with the receipt of its newest
/// accepted edit.
pub fn open(dir: &Path) -> io::Result<Opened> {
    let head = head(dir)?;
    let scene = load_revision(dir, head.revision())?;
    let last_receipt = match &head {
        Head::Journal(indexed) => Some(
            by_id(dir, indexed, &scene.document, &indexed.last_request)?
                .ok_or_else(|| invalid("Missing last accepted receipt."))?,
        ),
        Head::Legacy(_) => None,
    };
    Ok(Opened {
        last_receipt,
        scene,
        revision: head.revision().clone(),
        imported: true,
    })
}

/// The receipt of request `request_id` (the newest accepted one for `None`) in a folder of
/// the first format.
pub fn receipt(dir: &Path, document: &DocumentId, request_id: Option<&str>) -> io::Result<Receipt> {
    let head = head(dir)?;
    if load_revision(dir, head.revision())?.document != *document {
        return Err(invalid("Scene document changed."));
    }
    if let Head::Journal(head) = head
        && let Some(receipt) = by_id(
            dir,
            &head,
            document,
            request_id.unwrap_or(&head.last_request),
        )?
    {
        return Ok(receipt);
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "No accepted receipt for this request.",
    ))
}
