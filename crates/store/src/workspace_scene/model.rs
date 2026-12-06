//! The inspector's draft as a model document of the one store, and back (02.T13).
//!
//! A [`Scene`] names everything by text ids (`doc_`, `root_`, `part_`, `slot_`, `r_`,
//! `placement_` and 26 Crockford digits) and pins a definition by its source, part and content
//! revision; a [`Document`] names everything by typed `Pid`s (M2.R1). The text ids are the ids'
//! digits, so the mapping keeps every identity. A definition revision is keyed by its place in
//! the draft's list of definitions (the key's high bits) and a digest of its pin (the low bits):
//! keys sort as the list, and the same draft always gives the same document. Coordinates keep
//! their exact decimals as provenance beside the binary values (D02.5).
//!
//! The inspector's drafts have no assemblies, frame parents, turns or overrides; a document that
//! has them is not given back as a draft.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use lince_scene::doc::{
    Calibration, CanvasLink, Coordinate, Decimal, Definition, DefinitionKind, DocOp, Document,
    NO_ROTATION, Placement, Pose,
};
use lince_scene::ids::{DocumentId, ObjectId, OccurrenceId, RecordId, RevisionId, SlotId};
use lince_scene::model::Text;
use lince_scene::pid::Pid;
use nucleus::canvas::scene::{
    CanvasBinding, DefinitionKind as FirstKind, Handle, Part, Pin, Scene, Slot,
};
use nucleus::karma::DecimalValue;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};

use super::invalid;

const KEY_DOMAIN: &[u8] = b"lince.workspace.one-store.definition-key.v1";

/// The `Pid` a `prefix_ULID` id spells.
pub fn pid(text: &str, prefix: &str) -> std::io::Result<Pid> {
    text.strip_prefix(prefix)
        .and_then(|rest| rest.strip_prefix('_'))
        .and_then(Pid::from_ulid)
        .ok_or_else(|| invalid(format!("{text} is not a {prefix} identity")))
}

/// The text id `prefix_ULID` of a `Pid`.
pub fn text(prefix: &str, pid: Pid) -> String {
    format!("{prefix}_{}", pid.ulid())
}

/// A text identity of the draft (its types keep their constructor), from its text.
fn id<T: DeserializeOwned>(text: String) -> std::io::Result<T> {
    serde_json::from_value(serde_json::Value::String(text)).map_err(invalid)
}

/// The key of the definition revision at `index` in the draft's list, named by `pin`.
pub fn key(index: usize, pin: &Pin) -> RevisionId {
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
    let low = u128::from_be_bytes(bytes) & ((1u128 << 96) - 1);
    RevisionId(Pid((index as u128) << 96 | low))
}

fn coordinate(d: DecimalValue) -> Coordinate {
    Coordinate::typed(Decimal {
        mantissa: d.mantissa(),
        scale: d.scale(),
    })
}

/// The draft's exact decimal for a coordinate: the one typed, without trailing zeros, or the
/// shortest decimal that reads back as the binary value.
fn decimal(c: &Coordinate) -> std::io::Result<DecimalValue> {
    let (mut scale, mut mantissa) = match c.typed {
        Some(d) => (d.scale, d.mantissa),
        None => {
            let d = DecimalValue::parse_inferred(&c.metres.to_string()).map_err(invalid)?;
            (d.scale(), d.mantissa())
        }
    };
    while scale > 0 && mantissa % 10 == 0 {
        scale -= 1;
        mantissa /= 10;
    }
    DecimalValue::from_mantissa(scale, mantissa).map_err(invalid)
}

/// The model document of a draft.
pub fn to_document(scene: &Scene) -> std::io::Result<Document> {
    let owner = &scene.document;
    let pins = scene
        .parts
        .iter()
        .map(|p| p.pin(owner))
        .collect::<Result<Vec<Pin>, String>>()
        .map_err(invalid)?;
    let keys: BTreeMap<&Pin, RevisionId> = pins
        .iter()
        .enumerate()
        .map(|(i, p)| (p, key(i, p)))
        .collect();
    let key_of = |pin: &Pin| {
        keys.get(pin)
            .copied()
            .ok_or_else(|| invalid("Missing required pinned definition."))
    };
    let mut definitions = BTreeMap::new();
    for (part, pin) in scene.parts.iter().zip(&pins) {
        let mut requires = part
            .requires
            .iter()
            .map(key_of)
            .collect::<std::io::Result<Vec<RevisionId>>>()?;
        requires.sort_unstable();
        let definition = Definition {
            part: ObjectId(pid(part.id.as_str(), "part")?),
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
                .map(|d| pid(d.as_str(), "doc").map(DocumentId))
                .transpose()?,
            requires,
            local_only: part.local_only,
            slots: BTreeMap::new(),
        };
        definitions.insert(key_of(pin)?, definition);
    }
    let mut placements = BTreeMap::new();
    for slot in scene.slots.iter() {
        let placement = Placement {
            record: slot
                .record
                .as_deref()
                .map(|r| pid(r, "r").map(RecordId))
                .transpose()?,
            ..Placement::new(
                key_of(&slot.pin(owner))?,
                Pose::at(slot.metres.map(coordinate)),
            )
        };
        placements.insert(SlotId(pid(slot.id.as_str(), "slot")?), placement);
    }
    let canvas = match &scene.canvas {
        Some(binding) => Some(CanvasLink {
            slot: SlotId(pid(binding.handle.slot.as_str(), "slot")?),
            room: pid(&binding.room, "placement")?,
            placement: pid(&binding.placement, "placement")?,
        }),
        None => None,
    };
    let doc = Document {
        id: DocumentId(pid(owner.as_str(), "doc")?),
        root: OccurrenceId(pid(scene.root.as_str(), "root")?),
        canvas,
        calibration: Calibration::DEFAULT,
        definitions,
        placements,
    };
    doc.validate().map_err(invalid)?;
    Ok(doc)
}

/// The draft's definition of the revision `key`, with its pin, made once per key.
fn part_of(
    doc: &Document,
    owner: &nucleus::canvas::scene::DocumentId,
    key: RevisionId,
    made: &mut BTreeMap<RevisionId, (Part, Pin)>,
    depth: usize,
) -> std::io::Result<Pin> {
    if let Some((_, pin)) = made.get(&key) {
        return Ok(pin.clone());
    }
    if depth > doc.definitions.len() {
        return Err(invalid("Cycle in required definitions."));
    }
    let d = doc
        .definitions
        .get(&key)
        .ok_or_else(|| invalid("Missing required pinned definition."))?;
    if !d.slots.is_empty() {
        return Err(invalid(
            "This model document has assemblies, which the Scene document inspector does not edit.",
        ));
    }
    let mut requires = Vec::with_capacity(d.requires.len());
    for r in &d.requires {
        requires.push(part_of(doc, owner, *r, made, depth + 1)?);
    }
    requires.sort();
    let intrinsic = match &d.kind {
        DefinitionKind::Part => FirstKind::Part,
        DefinitionKind::Material { grade } => FirstKind::Material {
            grade: grade.to_string(),
        },
        DefinitionKind::Unit { symbol } => FirstKind::Unit {
            symbol: symbol.to_string(),
        },
        DefinitionKind::Device { .. } | DefinitionKind::Behavior(_) => {
            return Err(invalid(
                "This model document has devices or behavior models, which the Scene document inspector does not edit.",
            ));
        }
    };
    let part = Part {
        id: id(text("part", d.part.0))?,
        name: d.name.to_string(),
        intrinsic,
        requires,
        source: d.source.map(|s| id(text("doc", s.0))).transpose()?,
        local_only: d.local_only,
    };
    let pin = part.pin(owner).map_err(invalid)?;
    made.insert(key, (part, pin.clone()));
    Ok(pin)
}

/// The draft of a model document: definitions in key order, placements in slot order.
pub fn to_scene(doc: &Document) -> std::io::Result<Scene> {
    let document: nucleus::canvas::scene::DocumentId = id(text("doc", doc.id.0))?;
    let root: nucleus::canvas::scene::RootId = id(text("root", doc.root.0))?;
    let mut made = BTreeMap::new();
    for key in doc.definitions.keys() {
        part_of(doc, &document, *key, &mut made, 0)?;
    }
    let mut slots = Vec::with_capacity(doc.placements.len());
    for (slot, p) in &doc.placements {
        if p.parent.is_some()
            || p.pose.rotation != NO_ROTATION
            || p.pose.scale != 1.0
            || !p.overrides.is_empty()
            || !p.behaviors.is_empty()
            || p.unit.is_some()
            || p.support.is_some()
        {
            return Err(invalid(
                "This model document has turned or nested placements, which the Scene document inspector does not edit.",
            ));
        }
        let (part, pin) = made
            .get(&p.definition)
            .ok_or_else(|| invalid("Missing pinned definition."))?;
        let [x, y, z] = p.pose.coordinates();
        slots.push(Slot {
            id: id(text("slot", slot.0))?,
            part: part.id.clone(),
            revision: pin.revision.clone(),
            source: part.source.clone(),
            metres: [decimal(&x)?, decimal(&y)?, decimal(&z)?],
            record: p.record.map(|r| text("r", r.0)),
        });
    }
    let canvas = match doc.canvas {
        Some(link) => Some(CanvasBinding {
            handle: Handle {
                root: root.clone(),
                slot: id(text("slot", link.slot.0))?,
            },
            room: text("placement", link.room),
            placement: text("placement", link.placement),
        }),
        None => None,
    };
    let parts: Vec<Part> = doc
        .definitions
        .keys()
        .filter_map(|k| made.remove(k).map(|(part, _)| part))
        .collect();
    let scene = Scene {
        document,
        root,
        canvas,
        parts: Arc::new(parts),
        slots: Arc::new(slots),
    };
    scene.validate().map_err(invalid)?;
    Ok(scene)
}

/// The keys of `doc`'s definitions, each after the definitions it requires or places.
fn dependency_order(doc: &Document) -> Vec<RevisionId> {
    let mut out: Vec<RevisionId> = Vec::with_capacity(doc.definitions.len());
    let mut done: BTreeSet<RevisionId> = BTreeSet::new();
    while out.len() < doc.definitions.len() {
        let before = out.len();
        for (key, d) in &doc.definitions {
            if done.contains(key) {
                continue;
            }
            let ready = d
                .requires
                .iter()
                .chain(d.slots.values().map(|s| &s.definition))
                .all(|r| done.contains(r) || !doc.definitions.contains_key(r));
            if ready {
                done.insert(*key);
                out.push(*key);
            }
        }
        if out.len() == before {
            // A cycle: the rest in key order, which the document's own checks refuse.
            out.extend(doc.definitions.keys().filter(|k| !done.contains(k)));
            break;
        }
    }
    out
}

/// The ops that take everything of `held` down and put everything of `next` up, as one unit:
/// for a change no op expresses in place (a definition used by others changed or went away).
fn rebuild(held: &Document, next: &Document) -> Vec<DocOp> {
    let mut ops = Vec::new();
    if held.canvas.is_some() {
        ops.push(DocOp::Link {
            from: held.canvas,
            to: None,
        });
    }
    for (slot, was) in &held.placements {
        ops.push(DocOp::Remove {
            slot: *slot,
            was: was.clone(),
        });
    }
    for key in dependency_order(held).into_iter().rev() {
        ops.push(DocOp::Undefine {
            key,
            was: held.definitions[&key].clone(),
        });
    }
    for key in dependency_order(next) {
        ops.push(DocOp::Define {
            key,
            definition: next.definitions[&key].clone(),
        });
    }
    for (slot, placement) in &next.placements {
        ops.push(DocOp::Place {
            slot: *slot,
            placement: placement.clone(),
        });
    }
    if next.canvas.is_some() {
        ops.push(DocOp::Link {
            from: None,
            to: next.canvas,
        });
    }
    if held.calibration != next.calibration {
        ops.push(DocOp::Calibrate {
            from: held.calibration,
            to: next.calibration,
        });
    }
    ops
}

/// The ops, applied as one unit, that take the store's document `held` to `next`: the
/// definitions added, the placements added, removed, moved and bound, and the canvas link.
pub fn diff(held: &Document, next: &Document) -> std::io::Result<Vec<DocOp>> {
    if held.id != next.id || held.root != next.root {
        return Err(invalid("Scene identity differs from the published root."));
    }
    let redefined = held
        .definitions
        .iter()
        .any(|(k, d)| next.definitions.get(k) != Some(d));
    if redefined {
        return Ok(rebuild(held, next));
    }
    // A placement whose definition changed is removed and placed again.
    let replaced = |slot: &SlotId| match (held.placements.get(slot), next.placements.get(slot)) {
        (Some(h), Some(n)) => {
            h.definition != n.definition
                || h.parent != n.parent
                || h.overrides != n.overrides
                || h.behaviors != n.behaviors
                || h.unit != n.unit
                || h.support != n.support
        }
        (Some(_), None) => true,
        _ => false,
    };
    let unlink = held
        .canvas
        .is_some_and(|link| held.canvas != next.canvas || replaced(&link.slot));
    let mut ops = Vec::new();
    if unlink {
        ops.push(DocOp::Link {
            from: held.canvas,
            to: None,
        });
    }
    for key in dependency_order(next) {
        if !held.definitions.contains_key(&key) {
            ops.push(DocOp::Define {
                key,
                definition: next.definitions[&key].clone(),
            });
        }
    }
    for (slot, was) in &held.placements {
        if replaced(slot) {
            ops.push(DocOp::Remove {
                slot: *slot,
                was: was.clone(),
            });
        }
    }
    for (slot, placement) in &next.placements {
        match held.placements.get(slot) {
            Some(h) if !replaced(slot) => {
                if h.pose != placement.pose {
                    ops.push(DocOp::Move {
                        slot: *slot,
                        from: h.pose,
                        to: placement.pose,
                    });
                }
                if h.record != placement.record {
                    ops.push(DocOp::Bind {
                        slot: *slot,
                        from: h.record,
                        to: placement.record,
                    });
                }
            }
            _ => ops.push(DocOp::Place {
                slot: *slot,
                placement: placement.clone(),
            }),
        }
    }
    let linked = if unlink { None } else { held.canvas };
    if linked != next.canvas {
        ops.push(DocOp::Link {
            from: linked,
            to: next.canvas,
        });
    }
    if held.calibration != next.calibration {
        ops.push(DocOp::Calibrate {
            from: held.calibration,
            to: next.calibration,
        });
    }
    Ok(ops)
}
