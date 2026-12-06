//! The supplied starter character and its appearance variants (Workspace stage 036, task
//! 07.T09, selected design D07.4).
//!
//! **The supplied character** is a small asset defined here, with fixed identities so that a
//! document that holds it, or a store reopened by another process, finds the same revisions:
//! "Starter character" is an assembly whose slots place a body, four anchors parented to the
//! body (head, torso, back, hip: the rig's attachment points) and three worn items parented to
//! anchors: a jacket that requires a cotton material, short hair, and a shoulder bag that
//! requires a leather material. Materials are definitions of the material kind.
//!
//! **Declared editable parameters** ([`declared`]): each worn item declares the materials it
//! may take, the range of its size (the uniform scale of its slot's pose) and the anchors it may
//! attach to. Nothing else of the character is edited here, and a value outside the declaration
//! is refused, not fitted.
//!
//! **Variants** (D07.4): changing a worn item of one copy never edits the shared definition. The
//! copy is given a variant: a new revision of the same object, addressed by its source revision
//! and its operation list ([`variant_key`]). The operation list is the copy's difference from
//! the shared definition, one change per item and parameter, in a fixed order, a change back to
//! the supplied value removing it; so two copies changed alike reach the same key and share one
//! variant, and a copy changed back uses the shared definition again. A variant requires its
//! source (so the source cannot be removed under it, and [`source_of`] finds it); a changed
//! material gives the garment its own variant the same way. The edit that leaves a variant
//! unused also removes it (orphans are collected, [`orphans`]). Everything is ordinary
//! [`DocOp`]s, so the one store logs, recovers and undoes it like any other edit.
//!
//! Not here: geometry, skinning and drawing; the stage 11 rebind path; budgets per visitor.

use std::collections::BTreeMap;

use super::{
    Coordinate, Decimal, Definition, DefinitionKind, DocError, DocOp, Document, MAX_REQUIRES,
    Placement, Pose, Slot, apply_all,
};
use crate::ids::{ObjectId, RevisionId, SlotId};
use crate::model::Text;
use crate::pid::Pid;

/// The time part of the supplied character's fixed identities (2026-12-05, UTC).
const SUPPLIED_MS: u64 = 1_796_428_800_000;
/// The random part of the supplied character's fixed identities.
const SUPPLIED_RANDOM: u64 = 0x0036_5747_4152_5445;
/// The words that begin every variant address hashed into a key.
const ADDRESS: &[u8] = b"lince appearance variant 1";

/// A fixed identity of the supplied character.
fn fixed(n: u16) -> Pid {
    Pid::from_parts(SUPPLIED_MS, n, SUPPLIED_RANDOM)
}

/// The identities of the supplied character: its definitions and the slots of its assembly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Starter {
    pub character: RevisionId,
    pub body: RevisionId,
    pub anchor: RevisionId,
    pub jacket: RevisionId,
    pub hair: RevisionId,
    pub bag: RevisionId,
    pub cotton: RevisionId,
    pub wool: RevisionId,
    pub denim: RevisionId,
    pub leather: RevisionId,
    pub canvas: RevisionId,
    /// The character's slot of the body.
    pub body_slot: SlotId,
    /// The anchors, parented to the body's slot.
    pub head: SlotId,
    pub torso: SlotId,
    pub back: SlotId,
    pub hip: SlotId,
    /// The worn items, each parented to an anchor.
    pub jacket_slot: SlotId,
    pub hair_slot: SlotId,
    pub bag_slot: SlotId,
}

impl Starter {
    /// The supplied character's identities (the same in every process).
    pub fn ids() -> Starter {
        let r = |n| RevisionId(fixed(n));
        let s = |n| SlotId(fixed(n));
        Starter {
            character: r(1),
            body: r(2),
            anchor: r(3),
            jacket: r(4),
            hair: r(5),
            bag: r(6),
            cotton: r(7),
            wool: r(8),
            denim: r(9),
            leather: r(10),
            canvas: r(11),
            body_slot: s(201),
            head: s(202),
            torso: s(203),
            back: s(204),
            hip: s(205),
            jacket_slot: s(206),
            hair_slot: s(207),
            bag_slot: s(208),
        }
    }
}

/// What a worn item is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wear {
    Garment,
    Hair,
    Accessory,
}

/// The editable parameters a worn item of the supplied character declares.
#[derive(Clone, Debug, PartialEq)]
pub struct Declared {
    /// The item's slot in the character.
    pub slot: SlotId,
    pub name: &'static str,
    pub wear: Wear,
    /// The materials it may take; empty: its material is not editable.
    pub materials: Vec<RevisionId>,
    /// The smallest and the largest size (uniform scale of its slot's pose).
    pub size: [f64; 2],
    /// The anchors it may attach to.
    pub anchors: Vec<SlotId>,
}

/// The worn items of the supplied character and their declared parameters.
pub fn declared() -> Vec<Declared> {
    let ids = Starter::ids();
    vec![
        Declared {
            slot: ids.jacket_slot,
            name: "Jacket",
            wear: Wear::Garment,
            materials: vec![ids.cotton, ids.wool, ids.denim],
            size: [0.9, 1.2],
            anchors: vec![ids.torso],
        },
        Declared {
            slot: ids.hair_slot,
            name: "Hair",
            wear: Wear::Hair,
            materials: Vec::new(),
            size: [0.8, 1.3],
            anchors: vec![ids.head],
        },
        Declared {
            slot: ids.bag_slot,
            name: "Bag",
            wear: Wear::Accessory,
            materials: vec![ids.leather, ids.canvas],
            size: [0.8, 1.25],
            anchors: vec![ids.back, ids.hip],
        },
    ]
}

/// The anchors of the supplied character and their names.
pub fn anchors() -> [(SlotId, &'static str); 4] {
    let ids = Starter::ids();
    [
        (ids.head, "Head"),
        (ids.torso, "Torso"),
        (ids.back, "Back"),
        (ids.hip, "Hip"),
    ]
}

/// The name of an anchor of the supplied character.
pub fn anchor_name(slot: SlotId) -> &'static str {
    anchors()
        .iter()
        .find(|(s, _)| *s == slot)
        .map_or("an undeclared anchor", |(_, name)| name)
}

fn definition(object: u16, name: &str, kind: DefinitionKind) -> Definition {
    Definition {
        part: ObjectId(fixed(object)),
        name: Text::from(name),
        kind,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots: BTreeMap::new(),
    }
}

fn material(object: u16, name: &str, grade: &str) -> Definition {
    definition(
        object,
        name,
        DefinitionKind::Material {
            grade: Text::from(grade),
        },
    )
}

fn typed(mantissa: i128, scale: u8) -> Coordinate {
    Coordinate::typed(Decimal { mantissa, scale })
}

/// The supplied character's definitions, as supplied: what a document holds before any edit,
/// and what an inspection compares the shared definitions with.
pub fn supplied() -> BTreeMap<RevisionId, Definition> {
    let ids = Starter::ids();
    let zero = Coordinate::binary(0.0);
    let at = |x: Coordinate, y: Coordinate, z: Coordinate| Pose::at([x, y, z]);
    let slot = |definition, pose, parent| Slot {
        definition,
        pose,
        parent,
    };
    let mut jacket = definition(104, "Jacket", DefinitionKind::Part);
    jacket.requires = vec![ids.cotton];
    let mut bag = definition(106, "Shoulder bag", DefinitionKind::Part);
    bag.requires = vec![ids.leather];
    let mut character = definition(101, "Starter character", DefinitionKind::Part);
    character.slots = BTreeMap::from([
        (ids.body_slot, slot(ids.body, Pose::IDENTITY, None)),
        (
            ids.head,
            slot(
                ids.anchor,
                at(zero, zero, typed(16, 1)),
                Some(ids.body_slot),
            ),
        ),
        (
            ids.torso,
            slot(
                ids.anchor,
                at(zero, zero, typed(125, 2)),
                Some(ids.body_slot),
            ),
        ),
        (
            ids.back,
            slot(
                ids.anchor,
                at(zero, typed(-15, 2), typed(13, 1)),
                Some(ids.body_slot),
            ),
        ),
        (
            ids.hip,
            slot(
                ids.anchor,
                at(typed(2, 1), zero, typed(95, 2)),
                Some(ids.body_slot),
            ),
        ),
        (
            ids.jacket_slot,
            slot(ids.jacket, Pose::IDENTITY, Some(ids.torso)),
        ),
        (
            ids.hair_slot,
            slot(ids.hair, Pose::IDENTITY, Some(ids.head)),
        ),
        (
            ids.bag_slot,
            slot(ids.bag, at(zero, typed(-5, 2), zero), Some(ids.back)),
        ),
    ]);
    BTreeMap::from([
        (ids.character, character),
        (
            ids.body,
            definition(102, "Starter body", DefinitionKind::Part),
        ),
        (ids.anchor, definition(103, "Anchor", DefinitionKind::Part)),
        (ids.jacket, jacket),
        (
            ids.hair,
            definition(105, "Short hair", DefinitionKind::Part),
        ),
        (ids.bag, bag),
        (ids.cotton, material(107, "Cotton", "woven cotton")),
        (ids.wool, material(108, "Wool", "felted wool")),
        (ids.denim, material(109, "Denim", "cotton twill")),
        (ids.leather, material(110, "Leather", "tanned leather")),
        (ids.canvas, material(111, "Canvas", "waxed canvas")),
    ])
}

/// A new document holding the supplied character placed twice, a metre apart, and the two
/// copies' slots in key order.
pub fn starter_character() -> (Document, [SlotId; 2]) {
    let ids = Starter::ids();
    let zero = Coordinate::binary(0.0);
    let mut doc = Document::new();
    doc.definitions = supplied();
    let copies = [SlotId::generate(), SlotId::generate()];
    doc.placements.insert(
        copies[0],
        Placement::new(ids.character, Pose::at([zero; 3])),
    );
    doc.placements.insert(
        copies[1],
        Placement::new(ids.character, Pose::at([typed(1, 0), zero, zero])),
    );
    (doc, copies)
}

/// The revision a variant derives from: the definition it requires that is a revision of the
/// same object. `None`: `key` is not a variant.
pub fn source_of(doc: &Document, key: RevisionId) -> Option<RevisionId> {
    let d = doc.definitions.get(&key)?;
    d.requires
        .iter()
        .copied()
        .find(|r| doc.definitions.get(r).is_some_and(|s| s.part == d.part))
}

/// The shared revision behind `key`: its source when it is a variant, else itself.
pub fn shared_of(doc: &Document, key: RevisionId) -> RevisionId {
    source_of(doc, key).unwrap_or(key)
}

/// The copies of the supplied character in the document: its placements of the character or of
/// a variant of it, in key order.
pub fn copies(doc: &Document) -> Vec<SlotId> {
    let character = Starter::ids().character;
    doc.placements
        .iter()
        .filter(|(_, p)| shared_of(doc, p.definition) == character)
        .map(|(slot, _)| *slot)
        .collect()
}

/// The variants the document holds: definitions that derive from a source.
pub fn variants(doc: &Document) -> usize {
    doc.definitions
        .keys()
        .filter(|key| source_of(doc, **key).is_some())
        .count()
}

/// Whether every supplied definition is in the document exactly as supplied.
pub fn shared_unchanged(doc: &Document) -> bool {
    supplied()
        .iter()
        .all(|(key, d)| doc.definitions.get(key) == Some(d))
}

/// The material a garment definition requires, if any.
pub fn material_of(doc: &Document, garment: RevisionId) -> Option<RevisionId> {
    doc.definitions
        .get(&garment)?
        .requires
        .iter()
        .copied()
        .find(|r| {
            doc.definitions
                .get(r)
                .is_some_and(|d| matches!(d.kind, DefinitionKind::Material { .. }))
        })
}

/// How a worn item looks in one revision of the character.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Worn {
    pub item: SlotId,
    /// The definition its slot places: the supplied garment or a variant of it.
    pub garment: RevisionId,
    pub material: Option<RevisionId>,
    pub size: f64,
    pub anchor: Option<SlotId>,
}

/// How each declared item looks in the character revision `key`, in declaration order; `None`
/// for an item the revision does not hold (shown with the cheap fallback: the plain body).
pub fn look(doc: &Document, key: RevisionId) -> Vec<(SlotId, Option<Worn>)> {
    let slots = doc.definitions.get(&key).map(|d| &d.slots);
    declared()
        .iter()
        .map(|item| {
            let worn = slots
                .and_then(|slots| slots.get(&item.slot))
                .filter(|s| doc.definitions.contains_key(&s.definition))
                .map(|s| Worn {
                    item: item.slot,
                    garment: s.definition,
                    material: material_of(doc, s.definition),
                    size: s.pose.scale,
                    anchor: s.parent,
                });
            (item.slot, worn)
        })
        .collect()
}

/// One operation of a variant: a declared parameter of one worn item.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Material { item: SlotId, material: RevisionId },
    Size { item: SlotId, size: f64 },
    Attach { item: SlotId, anchor: SlotId },
}

impl Change {
    /// The worn item it changes.
    pub fn item(&self) -> SlotId {
        match self {
            Change::Material { item, .. }
            | Change::Size { item, .. }
            | Change::Attach { item, .. } => *item,
        }
    }

    /// Which parameter it changes: 0 material, 1 size, 2 attachment.
    fn parameter(&self) -> u8 {
        match self {
            Change::Material { .. } => 0,
            Change::Size { .. } => 1,
            Change::Attach { .. } => 2,
        }
    }

    /// Its place in an operation list.
    fn order(&self) -> (SlotId, u8) {
        (self.item(), self.parameter())
    }

    /// Whether `worn` already has the value it writes.
    fn holds(&self, worn: &Worn) -> bool {
        match self {
            Change::Material { material, .. } => worn.material == Some(*material),
            Change::Size { size, .. } => worn.size == *size,
            Change::Attach { anchor, .. } => worn.anchor == Some(*anchor),
        }
    }

    fn put(&self, out: &mut Vec<u8>) {
        out.push(self.parameter());
        out.extend_from_slice(&self.item().pid().0.to_le_bytes());
        match self {
            Change::Material { material, .. } => {
                out.extend_from_slice(&material.pid().0.to_le_bytes());
            }
            Change::Size { size, .. } => out.extend_from_slice(&size.to_bits().to_le_bytes()),
            Change::Attach { anchor, .. } => {
                out.extend_from_slice(&anchor.pid().0.to_le_bytes());
            }
        }
    }
}

/// FNV-1a over `bytes` from `basis`.
fn fnv(bytes: &[u8], basis: u64) -> u64 {
    bytes.iter().fold(basis, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01B3)
    })
}

/// The key of the variant of `source` made by `ops` (in their list order): the same source and
/// the same operations give the same key in every process, so identical variants merge. The key
/// keeps the source's time, so variants sort beside their source.
pub fn variant_key(source: RevisionId, ops: &[Change]) -> RevisionId {
    let mut bytes = ADDRESS.to_vec();
    bytes.extend_from_slice(&source.pid().0.to_le_bytes());
    for op in ops {
        op.put(&mut bytes);
    }
    let high = fnv(&bytes, 0xCBF2_9CE4_8422_2325);
    bytes.reverse();
    let low = fnv(&bytes, 0x6C62_272E_07BB_0142);
    let counter = u16::try_from(high >> 52).unwrap_or(0);
    RevisionId(Pid::from_parts(source.pid().unix_ms(), counter, low ^ high))
}

/// The operation list of the character revision `key`: its difference from its shared source,
/// in list order. Empty for the shared definition itself.
pub fn operations(doc: &Document, key: RevisionId) -> Vec<Change> {
    let Some(source) = source_of(doc, key) else {
        return Vec::new();
    };
    let base = look(doc, source);
    let mut ops = Vec::new();
    for ((item, now), (_, was)) in look(doc, key).into_iter().zip(base) {
        let (Some(now), Some(was)) = (now, was) else {
            continue;
        };
        if let Some(material) = now.material.filter(|m| was.material != Some(*m)) {
            ops.push(Change::Material { item, material });
        }
        if now.size != was.size {
            ops.push(Change::Size {
                item,
                size: now.size,
            });
        }
        if let Some(anchor) = now.anchor.filter(|a| was.anchor != Some(*a)) {
            ops.push(Change::Attach { item, anchor });
        }
    }
    ops.sort_by_key(Change::order);
    ops
}

/// Why an appearance change was refused. The document is unchanged.
#[derive(Clone, Debug, PartialEq)]
pub enum AppearanceError {
    /// No copy of the supplied character is in this slot.
    NoCopy,
    /// The item is not one the character declares editable.
    NotDeclared,
    /// The material is not one the item declares.
    Material,
    /// The size is outside the item's declared range, or not a number.
    Size { range: [f64; 2] },
    /// The anchor is not one the item declares.
    Anchor,
    /// The copy already looks like that.
    Unchanged,
    /// A variant would require more definitions than one may.
    Requires,
    /// The document refused the ops.
    Doc(DocError),
}

impl std::fmt::Display for AppearanceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AppearanceError::NoCopy => f.write_str("Select a copy of the supplied character."),
            AppearanceError::NotDeclared => {
                f.write_str("That item has no declared parameters to change.")
            }
            AppearanceError::Material => {
                f.write_str("That material is not compatible with this item.")
            }
            AppearanceError::Size { range } => write!(
                f,
                "Choose a size from {} to {}.",
                size_text(range[0]),
                size_text(range[1])
            ),
            AppearanceError::Anchor => {
                f.write_str("That anchor is not a declared attachment of this item.")
            }
            AppearanceError::Unchanged => f.write_str("The copy already looks like that."),
            AppearanceError::Requires => {
                f.write_str("The variant would require too many definitions.")
            }
            AppearanceError::Doc(e) => write!(f, "The document refused the change: {e}"),
        }
    }
}

impl std::error::Error for AppearanceError {}

/// Checks `change` against the item's declaration.
fn check(change: &Change) -> Result<(), AppearanceError> {
    let declared = declared();
    let item = declared
        .iter()
        .find(|d| d.slot == change.item())
        .ok_or(AppearanceError::NotDeclared)?;
    match change {
        Change::Material { material, .. } if !item.materials.contains(material) => {
            Err(AppearanceError::Material)
        }
        Change::Size { size, .. }
            if !size.is_finite() || !(item.size[0]..=item.size[1]).contains(size) =>
        {
            Err(AppearanceError::Size { range: item.size })
        }
        Change::Attach { anchor, .. } if !item.anchors.contains(anchor) => {
            Err(AppearanceError::Anchor)
        }
        _ => Ok(()),
    }
}

/// `requires` with `added`, in key order, once each.
fn with_required(
    mut requires: Vec<RevisionId>,
    added: &[RevisionId],
) -> Result<Vec<RevisionId>, AppearanceError> {
    requires.extend_from_slice(added);
    requires.sort_unstable();
    requires.dedup();
    if requires.len() > MAX_REQUIRES {
        return Err(AppearanceError::Requires);
    }
    Ok(requires)
}

/// The ops that define the variant `target` of `shared` made by `ops` (and the garment variants
/// a changed material needs that the document does not hold), appended to `out`.
fn define_variant(
    doc: &Document,
    shared: RevisionId,
    target: RevisionId,
    ops: &[Change],
    out: &mut Vec<DocOp>,
) -> Result<(), AppearanceError> {
    let source = doc
        .definitions
        .get(&shared)
        .ok_or(AppearanceError::NoCopy)?;
    let mut variant = source.clone();
    variant.name = Text::from(format!("{} variant", source.name));
    variant.requires = with_required(source.requires.clone(), &[shared])?;
    for change in ops {
        let slot = variant
            .slots
            .get_mut(&change.item())
            .ok_or(AppearanceError::NotDeclared)?;
        match change {
            Change::Material { material, .. } => {
                let garment = shared_of(doc, slot.definition);
                let key = variant_key(garment, std::slice::from_ref(change));
                let defined = doc.definitions.contains_key(&key)
                    || out.iter().any(|op| op.definition() == Some(key));
                if !defined {
                    let held = doc
                        .definitions
                        .get(&garment)
                        .ok_or(AppearanceError::NotDeclared)?;
                    let mut dressed = held.clone();
                    let others: Vec<RevisionId> = held
                        .requires
                        .iter()
                        .copied()
                        .filter(|r| material_of_kind(doc, *r).is_none())
                        .collect();
                    dressed.requires = with_required(others, &[garment, *material])?;
                    let named = doc
                        .definitions
                        .get(material)
                        .map_or_else(String::new, |d| d.name.to_string());
                    dressed.name = Text::from(format!("{} in {named}", held.name));
                    out.push(DocOp::Define {
                        key,
                        definition: dressed,
                    });
                }
                slot.definition = key;
            }
            Change::Size { size, .. } => slot.pose.scale = *size,
            Change::Attach { anchor, .. } => slot.parent = Some(*anchor),
        }
    }
    out.push(DocOp::Define {
        key: target,
        definition: variant,
    });
    Ok(())
}

/// `key` when it is a material definition.
fn material_of_kind(doc: &Document, key: RevisionId) -> Option<RevisionId> {
    doc.definitions
        .get(&key)
        .filter(|d| matches!(d.kind, DefinitionKind::Material { .. }))
        .map(|_| key)
}

/// Removes the variants no placement or definition uses from `doc`, newest dependants first;
/// the ops that did, in order. Supplied definitions are never removed.
fn collect(doc: &mut Document) -> Vec<DocOp> {
    let mut out = Vec::new();
    loop {
        let held: &Document = doc;
        let found = held
            .definitions
            .iter()
            .find(|(key, _)| source_of(held, **key).is_some() && !held.in_use(**key))
            .map(|(key, d)| (*key, d.clone()));
        let Some((key, was)) = found else {
            return out;
        };
        let op = DocOp::Undefine { key, was };
        if op.apply(doc).is_err() {
            return out;
        }
        out.push(op);
    }
}

/// The ops that remove the variants no placement or definition uses (D07.4's collection of
/// orphans), as one edit.
pub fn orphans(doc: &Document) -> Vec<DocOp> {
    collect(&mut doc.clone())
}

/// The ops that change one declared parameter of the copy in `copy`, as one edit: the copy's
/// operation list with `change` in it addresses its variant (defined unless the document holds
/// it already: identical variants merge); the copy is placed again with that variant, or with
/// the shared definition when the list is empty, keeping its pose, parent, Record and
/// overrides; and the variants this leaves unused are removed. The shared definition is never
/// edited.
pub fn customize(
    doc: &Document,
    copy: SlotId,
    change: Change,
) -> Result<Vec<DocOp>, AppearanceError> {
    let placement = doc.placements.get(&copy).ok_or(AppearanceError::NoCopy)?;
    let current = placement.definition;
    let shared = shared_of(doc, current);
    if shared != Starter::ids().character {
        return Err(AppearanceError::NoCopy);
    }
    check(&change)?;
    let base = look(doc, shared)
        .into_iter()
        .find(|(item, _)| *item == change.item())
        .and_then(|(_, worn)| worn)
        .ok_or(AppearanceError::NotDeclared)?;
    let mut ops = operations(doc, current);
    ops.retain(|op| op.order() != change.order());
    if !change.holds(&base) {
        ops.push(change);
    }
    ops.sort_by_key(Change::order);
    let target = if ops.is_empty() {
        shared
    } else {
        variant_key(shared, &ops)
    };
    if target == current {
        return Err(AppearanceError::Unchanged);
    }
    let mut out = Vec::new();
    if !doc.definitions.contains_key(&target) {
        define_variant(doc, shared, target, &ops, &mut out)?;
    }
    out.push(DocOp::Remove {
        slot: copy,
        was: placement.clone(),
    });
    out.push(DocOp::Place {
        slot: copy,
        placement: Placement {
            definition: target,
            ..placement.clone()
        },
    });
    let mut after = doc.clone();
    apply_all(&mut after, &out).map_err(|(_, e)| AppearanceError::Doc(e))?;
    out.extend(collect(&mut after));
    Ok(out)
}

/// The definition `ops` place in `copy`, if they place one.
pub fn placed(ops: &[DocOp], copy: SlotId) -> Option<RevisionId> {
    ops.iter().rev().find_map(|op| match op {
        DocOp::Place { slot, placement } if *slot == copy => Some(placement.definition),
        _ => None,
    })
}

/// A size as shown: at most three decimals, no trailing zeros.
pub fn size_text(v: f64) -> String {
    let text = format!("{v:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

/// The name of a definition of the document.
fn name(doc: &Document, key: RevisionId) -> String {
    doc.definitions
        .get(&key)
        .map_or_else(String::new, |d| d.name.to_string())
}

/// One worn item as shown: "Jacket in Wool · size 1.1 · on Torso".
pub fn worn_text(doc: &Document, item: &Declared, worn: Option<&Worn>) -> String {
    let Some(worn) = worn else {
        return format!("{} unavailable: the plain body is shown", item.name);
    };
    let mut out = item.name.to_string();
    if let Some(material) = worn.material {
        out.push_str(" in ");
        out.push_str(&name(doc, material));
    }
    out.push_str(" · size ");
    out.push_str(&size_text(worn.size));
    out.push_str(" · on ");
    out.push_str(worn.anchor.map_or("the body", anchor_name));
    out
}

/// How the character revision `key` looks, item by item.
pub fn describe(doc: &Document, key: RevisionId) -> String {
    let declared = declared();
    look(doc, key)
        .iter()
        .zip(&declared)
        .map(|((_, worn), item)| worn_text(doc, item, worn.as_ref()))
        .collect::<Vec<_>>()
        .join("; ")
}

/// The parameters in which two character revisions differ: "Jacket material", "Bag attachment".
pub fn differences(doc: &Document, a: RevisionId, b: RevisionId) -> Vec<String> {
    let declared = declared();
    let mut out = Vec::new();
    for (((_, x), (_, y)), item) in look(doc, a).iter().zip(look(doc, b).iter()).zip(&declared) {
        match (x, y) {
            (Some(x), Some(y)) => {
                if x.material != y.material {
                    out.push(format!("{} material", item.name));
                }
                if x.size != y.size {
                    out.push(format!("{} size", item.name));
                }
                if x.anchor != y.anchor {
                    out.push(format!("{} attachment", item.name));
                }
            }
            (None, None) => {}
            _ => out.push(format!("{} presence", item.name)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(doc: &mut Document, ops: &[DocOp]) -> Vec<DocOp> {
        apply_all(doc, ops).expect("the ops apply")
    }

    fn defines(ops: &[DocOp]) -> usize {
        ops.iter()
            .filter(|op| matches!(op, DocOp::Define { .. }))
            .count()
    }

    #[test]
    fn the_supplied_character_is_valid_with_fixed_identities() {
        let (doc, two) = starter_character();
        assert!(doc.validate().is_ok(), "{:?}", doc.validate());
        assert_eq!(copies(&doc), two.to_vec());
        assert!(shared_unchanged(&doc));
        assert_eq!(variants(&doc), 0);
        let ids = Starter::ids();
        let again = Starter::ids();
        assert_eq!(again, ids, "the same in every call");
        assert_eq!(material_of(&doc, ids.jacket), Some(ids.cotton));
        assert_eq!(material_of(&doc, ids.hair), None);
        assert_eq!(
            describe(&doc, ids.character),
            "Jacket in Cotton · size 1 · on Torso; Hair · size 1 · on Head; Bag in Leather · size 1 · on Back"
        );
        assert_eq!(
            doc.occurrences(two[0]).expect("expanded").len(),
            9,
            "the copy and its eight slots"
        );
    }

    /// The completion check of stage 036 on the document: a garment of one of two copies is
    /// changed; the copies compare different, the shared definition is unchanged, and the
    /// variant is addressed by its source and operation list.
    #[test]
    fn a_garment_changed_on_one_copy_makes_a_variant_and_leaves_the_shared_definition() {
        let ids = Starter::ids();
        let (mut doc, [a, b]) = starter_character();
        let before = doc.clone();
        let wool = Change::Material {
            item: ids.jacket_slot,
            material: ids.wool,
        };
        let ops = customize(&doc, a, wool).expect("changed");
        assert_eq!(
            defines(&ops),
            2,
            "the jacket in wool and the character variant"
        );
        let inverses = apply(&mut doc, &ops);
        assert!(doc.validate().is_ok());

        let variant = doc.placements[&a].definition;
        assert_ne!(variant, ids.character);
        assert_eq!(placed(&ops, a), Some(variant));
        assert_eq!(
            doc.placements[&b].definition, ids.character,
            "the other copy"
        );
        assert_eq!(doc.placements[&a].pose, before.placements[&a].pose);
        assert_eq!(source_of(&doc, variant), Some(ids.character));
        assert_eq!(operations(&doc, variant), vec![wool]);
        assert_eq!(variant_key(ids.character, &[wool]), variant, "its address");
        assert!(
            shared_unchanged(&doc),
            "the shared definition is not edited"
        );
        assert_eq!(
            doc.definitions[&ids.character],
            before.definitions[&ids.character]
        );
        assert_eq!(
            describe(&doc, variant),
            "Jacket in Wool · size 1 · on Torso; Hair · size 1 · on Head; Bag in Leather · size 1 · on Back"
        );
        assert_eq!(
            differences(&doc, variant, ids.character),
            vec!["Jacket material".to_string()]
        );
        assert!(differences(&doc, ids.character, ids.character).is_empty());
        assert_eq!(copies(&doc), vec![a, b], "both are still copies");

        // The edit's inverses restore the document as supplied.
        let mut undone = doc.clone();
        apply(&mut undone, &inverses);
        assert_eq!(undone, before);
    }

    #[test]
    fn identical_variants_merge_and_orphans_are_collected() {
        let ids = Starter::ids();
        let (mut doc, [a, b]) = starter_character();
        let wool = Change::Material {
            item: ids.jacket_slot,
            material: ids.wool,
        };
        let ops = customize(&doc, a, wool).expect("changed");
        apply(&mut doc, &ops);
        let definitions = doc.definitions.len();
        let merged = customize(&doc, b, wool).expect("changed");
        assert_eq!(defines(&merged), 0, "the same variant is reused");
        apply(&mut doc, &merged);
        assert_eq!(doc.placements[&a].definition, doc.placements[&b].definition);
        assert_eq!(doc.definitions.len(), definitions);
        assert_eq!(customize(&doc, b, wool), Err(AppearanceError::Unchanged));

        // Copy a back to cotton: it uses the shared definition; the variant stays for b.
        let cotton = Change::Material {
            item: ids.jacket_slot,
            material: ids.cotton,
        };
        let back = customize(&doc, a, cotton).expect("changed");
        assert_eq!(defines(&back), 0);
        apply(&mut doc, &back);
        assert_eq!(doc.placements[&a].definition, ids.character);
        assert_eq!(variants(&doc), 2);

        // Copy b back too: the variant and the jacket in wool are orphans, collected.
        let last = customize(&doc, b, cotton).expect("changed");
        assert_eq!(
            last.iter()
                .filter(|op| matches!(op, DocOp::Undefine { .. }))
                .count(),
            2
        );
        apply(&mut doc, &last);
        assert_eq!(variants(&doc), 0);
        assert!(orphans(&doc).is_empty());
        assert_eq!(doc.definitions, supplied());
    }

    #[test]
    fn size_and_attachment_follow_the_declaration() {
        let ids = Starter::ids();
        let (mut doc, [a, _]) = starter_character();
        let leather = Change::Material {
            item: ids.jacket_slot,
            material: ids.leather,
        };
        assert_eq!(customize(&doc, a, leather), Err(AppearanceError::Material));
        let on_head = Change::Attach {
            item: ids.bag_slot,
            anchor: ids.head,
        };
        assert_eq!(customize(&doc, a, on_head), Err(AppearanceError::Anchor));
        let huge = Change::Size {
            item: ids.bag_slot,
            size: 2.0,
        };
        assert_eq!(
            customize(&doc, a, huge),
            Err(AppearanceError::Size { range: [0.8, 1.25] })
        );
        let not_a_size = Change::Size {
            item: ids.bag_slot,
            size: f64::NAN,
        };
        assert!(customize(&doc, a, not_a_size).is_err());
        let worn_body = Change::Size {
            item: ids.body_slot,
            size: 1.0,
        };
        assert_eq!(
            customize(&doc, a, worn_body),
            Err(AppearanceError::NotDeclared)
        );

        let on_hip = Change::Attach {
            item: ids.bag_slot,
            anchor: ids.hip,
        };
        let attached = customize(&doc, a, on_hip).expect("attached");
        apply(&mut doc, &attached);
        let larger = Change::Size {
            item: ids.bag_slot,
            size: 1.1,
        };
        let ops = customize(&doc, a, larger).expect("resized");
        apply(&mut doc, &ops);
        assert_eq!(variants(&doc), 1, "the first variant was collected");
        let variant = doc.placements[&a].definition;
        let mut list = vec![on_hip, larger];
        list.sort_by_key(Change::order);
        assert_eq!(operations(&doc, variant), list);
        assert_eq!(variant_key(ids.character, &list), variant);
        assert!(describe(&doc, variant).ends_with("Bag in Leather · size 1.1 · on Hip"));
        assert_eq!(
            differences(&doc, ids.character, variant),
            vec!["Bag size".to_string(), "Bag attachment".to_string()]
        );
        assert!(shared_unchanged(&doc));
        assert!(doc.validate().is_ok());
    }

    #[test]
    fn a_missing_item_falls_back_to_the_plain_body() {
        let ids = Starter::ids();
        let (mut doc, _) = starter_character();
        if let Some(d) = doc.definitions.get_mut(&ids.character) {
            d.slots.remove(&ids.hair_slot);
        }
        assert!(
            describe(&doc, ids.character).contains("Hair unavailable: the plain body is shown")
        );
        assert_eq!(size_text(1.25), "1.25");
        assert_eq!(size_text(1.0), "1");
    }
}
