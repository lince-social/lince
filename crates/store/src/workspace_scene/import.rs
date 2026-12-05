//! The first model format, read for the one store (M1.R10, D02.1): a scene folder of stages
//! 002 to 005 becomes a model document (`lince_scene::doc`), from which a new store starts. The
//! one store never writes this format.
//!
//! Identities are kept: a `prefix_ULID` text id becomes the `Pid` its 26 digits spell. A
//! definition revision is keyed by a digest of the pin that names it (document, part,
//! revision), so the same folder always gives the same document. Every coordinate keeps the
//! exact decimal of the first format as its provenance beside its binary value (D02.5).

use super::*;
use lince_scene::doc::{
    CanvasLink, Coordinate, Decimal, Definition, DefinitionKind, Document, Placement,
};
use lince_scene::model::Text;
use lince_scene::pid::Pid;
use nucleus::canvas::scene::{DefinitionKind as FirstKind, Pin};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const KEY_DOMAIN: &[u8] = b"lince.workspace.one-store.definition-key.v1";

/// The model document published in the folder `dir`.
pub fn read(dir: &Path) -> io::Result<Document> {
    convert(&open(dir)?.scene)
}

/// The model document of a scene of the first format.
pub fn convert(scene: &Scene) -> io::Result<Document> {
    let owner = &scene.document;
    let mut definitions = BTreeMap::new();
    for part in scene.parts.iter() {
        let pin = part.pin(owner).map_err(invalid)?;
        let mut requires: Vec<Pid> = part.requires.iter().map(key).collect();
        requires.sort_unstable();
        let definition = Definition {
            part: pid(part.id.as_str(), "part")?,
            name: Text::from(part.name.as_str()),
            kind: match &part.intrinsic {
                FirstKind::Part => DefinitionKind::Part,
                FirstKind::Material { grade } => DefinitionKind::Material {
                    grade: Text::from(grade.as_str()),
                },
                FirstKind::Unit { symbol } => DefinitionKind::Unit {
                    symbol: Text::from(symbol.as_str()),
                },
            },
            source: part
                .source
                .as_ref()
                .map(|d| pid(d.as_str(), "doc"))
                .transpose()?,
            requires,
            local_only: part.local_only,
        };
        definitions.insert(key(&pin), definition);
    }
    let mut placements = BTreeMap::new();
    for slot in scene.slots.iter() {
        let metres = slot.metres.map(|d| {
            Coordinate::typed(Decimal {
                mantissa: d.mantissa(),
                scale: d.scale(),
            })
        });
        let placement = Placement {
            definition: key(&slot.pin(owner)),
            metres,
            record: slot.record.as_deref().map(|r| pid(r, "r")).transpose()?,
        };
        placements.insert(pid(slot.id.as_str(), "slot")?, placement);
    }
    let canvas = match &scene.canvas {
        Some(binding) => Some(CanvasLink {
            slot: pid(binding.handle.slot.as_str(), "slot")?,
            room: pid(&binding.room, "placement")?,
            placement: pid(&binding.placement, "placement")?,
        }),
        None => None,
    };
    let doc = Document {
        id: pid(owner.as_str(), "doc")?,
        root: pid(scene.root.as_str(), "root")?,
        canvas,
        definitions,
        placements,
    };
    doc.validate().map_err(invalid)?;
    Ok(doc)
}

/// The `Pid` a `prefix_ULID` id spells.
fn pid(text: &str, prefix: &str) -> io::Result<Pid> {
    text.strip_prefix(prefix)
        .and_then(|rest| rest.strip_prefix('_'))
        .and_then(Pid::from_ulid)
        .ok_or_else(|| invalid(format!("{text} is not a {prefix} identity")))
}

/// The key of the definition revision a pin names.
fn key(pin: &Pin) -> Pid {
    let mut hash = Sha256::new();
    for field in [
        KEY_DOMAIN,
        pin.document.as_str().as_bytes(),
        pin.part.as_str().as_bytes(),
        pin.revision.as_str().as_bytes(),
    ] {
        hash.update((field.len() as u64).to_le_bytes());
        hash.update(field);
    }
    let digest = hash.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    Pid(u128::from_be_bytes(bytes))
}
