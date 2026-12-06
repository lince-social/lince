//! An imported model as an editable layer of a model document (Workspace stage 076, 09.T01):
//! the pinned source stays as it was imported; copies of it are placements; every edit is a
//! sparse, typed override of one copy, aimed at an explicit target.
//!
//! - **The base** ([`define`], [`ensure`]): one definition per node and per primitive of a
//!   [`Source`], and one for the whole model, each with an identity derived from the source's
//!   digest and the element's own key ([`revision`], [`object`], [`slot`]), so the same source
//!   gives the same definitions in any document and a second import of it reuses them. A node's
//!   definition holds its children and its primitives as slots, posed as the source poses them.
//!   Every definition names the source as its publisher ([`source_id`]): the pin a reopened
//!   document finds its bytes by ([`SourceStore::find`]).
//! - **Copies** ([`place_copy`]): placements of the model's definition, one per copy. They share
//!   every definition.
//! - **Edits** ([`edit`]): a [`Target`] is the source or one element of one copy. The source is
//!   pinned and takes no edit ([`LayerError::Pinned`]). An element of a copy is hidden or shown
//!   again ([`DocOp::Hide`]), placed by an override of its pose ([`DocOp::Override`]), or given an
//!   overlay: a definition of the document's own placed in the copy's frame where the element
//!   stands. Each edit touches that copy's placement only: the definitions, the other copies and
//!   the element's siblings stay shared.
//! - **Inspection** ([`source_elements`], [`inspect`]): the source's elements with their
//!   identities and textures; each copy's elements as that copy shows them — hidden or not,
//!   edited or shared, where they stand.
//! - **The source's bytes** ([`SourceStore`]): a folder of files named by their digest, checked
//!   when read.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use lince_scene::Pid;
use lince_scene::doc::{
    Definition, DefinitionKind, DocError, DocOp, Document, MAX_NAME, MAX_SLOTS, Occurrence,
    Placement, Pose, Slot, SlotPath,
};
use lince_scene::ids::{DocumentId, ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;

use crate::model::elements::{Digest, ElementKey, Node, Primitive, Source, digest, hex, inverse};

/// An identity derived from a source's digest: the first 128 bits of a BLAKE3 hash of the
/// digest, what is named, and two numbers.
fn derive(digest: &Digest, what: &[u8], a: u32, b: u32) -> Pid {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"lince.imported-element.1");
    hasher.update(digest);
    hasher.update(what);
    hasher.update(&a.to_le_bytes());
    hasher.update(&b.to_le_bytes());
    let mut first = [0u8; 16];
    first.copy_from_slice(&hasher.finalize().as_bytes()[..16]);
    Pid(u128::from_le_bytes(first).max(1))
}

fn element(digest: &Digest, what: &[u8], key: ElementKey) -> Pid {
    match key {
        ElementKey::Node(n) => derive(digest, &[&b"node."[..], what].concat(), n, 0),
        ElementKey::Primitive { node, primitive } => derive(
            digest,
            &[&b"primitive."[..], what].concat(),
            node,
            primitive,
        ),
    }
}

/// The publisher every definition of the source names: its pin in the document.
pub fn source_id(digest: &Digest) -> DocumentId {
    DocumentId(derive(digest, b"source", 0, 0))
}

/// The definition of the whole model.
pub fn base(digest: &Digest) -> RevisionId {
    RevisionId(derive(digest, b"base.revision", 0, 0))
}

/// The definition of an element.
pub fn revision(digest: &Digest, key: ElementKey) -> RevisionId {
    RevisionId(element(digest, b"revision", key))
}

/// The object an element is, across documents.
pub fn object(digest: &Digest, key: ElementKey) -> ObjectId {
    ObjectId(element(digest, b"object", key))
}

/// The slot an element stands in, inside its parent's definition.
pub fn slot(digest: &Digest, key: ElementKey) -> SlotId {
    SlotId(element(digest, b"slot", key))
}

/// A name a definition takes: control characters dropped, trimmed, at most [`MAX_NAME`] bytes;
/// `fallback` when nothing is left.
fn label(text: &str, fallback: &str) -> Text {
    let cleaned: String = text.chars().filter(|c| !c.is_control()).collect();
    let trimmed = cleaned.trim();
    let chosen: &str = if trimmed.is_empty() {
        fallback
    } else {
        trimmed
    };
    let mut end = chosen.len().min(MAX_NAME);
    while !chosen.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    Text::from(chosen[..end].trim_end())
}

/// A node's name: the file's, or "Node 3".
pub fn node_name(node: &Node) -> Text {
    label(
        node.name.as_deref().unwrap_or(""),
        &format!("Node {}", node.index),
    )
}

/// A primitive's name: its node's and its material's, "Roof · Tiles".
pub fn primitive_name(source: &Source, node: &Node, primitive: &Primitive) -> Text {
    let what = source
        .material_of(primitive)
        .and_then(|m| m.name.clone())
        .unwrap_or_else(|| format!("primitive {}", primitive.index));
    label(&format!("{} · {what}", node_name(node)), "Primitive")
}

/// Why an edit of an imported base was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayerError {
    /// The target is the source, which is pinned.
    Pinned,
    /// The placement is not a copy of this source.
    NotACopy,
    /// A hide aimed at a whole copy.
    WholeCopy,
    /// The source does not hold together, or lacks the element.
    Source(&'static str),
    Doc(DocError),
}

impl From<DocError> for LayerError {
    fn from(e: DocError) -> LayerError {
        LayerError::Doc(e)
    }
}

impl fmt::Display for LayerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LayerError::Pinned => f.write_str("the source is pinned; choose a copy to edit"),
            LayerError::NotACopy => f.write_str("the placement is not a copy of this source"),
            LayerError::WholeCopy => f.write_str("hide an element of the copy, or remove the copy"),
            LayerError::Source(why) => f.write_str(why),
            LayerError::Doc(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for LayerError {}

fn part(
    object: ObjectId,
    name: Text,
    pin: DocumentId,
    slots: BTreeMap<SlotId, Slot>,
) -> Definition {
    Definition {
        part: object,
        name,
        kind: DefinitionKind::Part,
        source: Some(pin),
        requires: Vec::new(),
        local_only: false,
        slots,
    }
}

/// The ops that define the source's elements and the whole model, named `name`: the primitives,
/// then the nodes with their children before them, then the model.
pub fn define(source: &Source, name: &str) -> Result<Vec<DocOp>, LayerError> {
    let d = &source.digest;
    let pin = source_id(d);
    let mut ops = Vec::new();
    for node in &source.nodes {
        for p in &node.primitives {
            let key = ElementKey::Primitive {
                node: node.index,
                primitive: p.index,
            };
            ops.push(DocOp::Define {
                key: revision(d, key),
                definition: part(
                    object(d, key),
                    primitive_name(source, node, p),
                    pin,
                    BTreeMap::new(),
                ),
            });
        }
    }
    for node in source.nodes.iter().rev() {
        let mut slots = BTreeMap::new();
        let back = inverse(&node.pose);
        for child in &node.children {
            let c = source
                .node(*child)
                .ok_or(LayerError::Source("a child node is missing"))?;
            let key = ElementKey::Node(*child);
            slots.insert(
                slot(d, key),
                Slot {
                    definition: revision(d, key),
                    pose: back.compose(&c.pose),
                    parent: None,
                },
            );
        }
        for p in &node.primitives {
            let key = ElementKey::Primitive {
                node: node.index,
                primitive: p.index,
            };
            slots.insert(
                slot(d, key),
                Slot {
                    definition: revision(d, key),
                    pose: Pose::IDENTITY,
                    parent: None,
                },
            );
        }
        if slots.len() > MAX_SLOTS {
            return Err(LayerError::Source(
                "a node holds more than 256 children and primitives",
            ));
        }
        let key = ElementKey::Node(node.index);
        ops.push(DocOp::Define {
            key: revision(d, key),
            definition: part(object(d, key), node_name(node), pin, slots),
        });
    }
    let mut slots = BTreeMap::new();
    for root in &source.roots {
        let r = source
            .node(*root)
            .ok_or(LayerError::Source("a root node is missing"))?;
        let key = ElementKey::Node(*root);
        slots.insert(
            slot(d, key),
            Slot {
                definition: revision(d, key),
                pose: r.pose,
                parent: None,
            },
        );
    }
    if slots.len() > MAX_SLOTS {
        return Err(LayerError::Source("the model has more than 256 root nodes"));
    }
    ops.push(DocOp::Define {
        key: base(d),
        definition: part(
            ObjectId(derive(d, b"base.object", 0, 0)),
            label(name, "Imported model"),
            pin,
            slots,
        ),
    });
    Ok(ops)
}

/// [`define`], or nothing when the document defines the source already: its copies share one
/// base.
pub fn ensure(doc: &Document, source: &Source, name: &str) -> Result<Vec<DocOp>, LayerError> {
    if doc.definitions.contains_key(&base(&source.digest)) {
        Ok(Vec::new())
    } else {
        define(source, name)
    }
}

/// The op that places a copy of the source in `slot` at `pose`, in the document's root frame.
pub fn place_copy(source: &Source, slot: SlotId, pose: Pose) -> DocOp {
    DocOp::Place {
        slot,
        placement: Placement::new(base(&source.digest), pose),
    }
}

/// The slots from a copy down to an element.
pub fn path_of(source: &Source, key: ElementKey) -> Option<SlotPath> {
    let d = &source.digest;
    let (mut at, mut path) = match key {
        ElementKey::Node(n) => (n, vec![slot(d, key)]),
        ElementKey::Primitive { node, primitive } => {
            source.primitive(node, primitive)?;
            (node, vec![slot(d, key), slot(d, ElementKey::Node(node))])
        }
    };
    for _ in 0..=source.nodes.len() {
        match source.node(at)?.parent {
            None => {
                path.reverse();
                return Some(path);
            }
            Some(parent) => {
                path.push(slot(d, ElementKey::Node(parent)));
                at = parent;
            }
        }
    }
    None
}

/// The element each definition of the source is.
pub fn keys(source: &Source) -> HashMap<RevisionId, ElementKey> {
    source
        .elements()
        .into_iter()
        .map(|key| (revision(&source.digest, key), key))
        .collect()
}

/// The sources a document's definitions are pinned to.
pub fn pins(doc: &Document) -> BTreeSet<DocumentId> {
    doc.definitions.values().filter_map(|d| d.source).collect()
}

/// What an edit is aimed at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The pinned source itself: refused.
    Source,
    /// A copy (`element` `None`) or one of its elements.
    Copy {
        placement: SlotId,
        element: Option<ElementKey>,
    },
}

/// An edit of a target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edit {
    Hide,
    Show,
    /// An element's pose in its parent element's frame (an override); a copy's pose in the
    /// document.
    Place(Pose),
    /// A definition of the document's own placed in `slot`, posed by `pose` in the frame where
    /// the target stands, its frame parent the copy.
    Overlay {
        slot: SlotId,
        definition: RevisionId,
        pose: Pose,
    },
}

/// The ops that apply `edit` to `target`, guarded by what the document holds now.
pub fn edit(
    doc: &Document,
    source: &Source,
    target: &Target,
    edit: &Edit,
) -> Result<Vec<DocOp>, LayerError> {
    let Target::Copy { placement, element } = *target else {
        return Err(LayerError::Pinned);
    };
    let held = doc
        .placements
        .get(&placement)
        .ok_or(DocError::Missing(placement.pid()))?;
    if held.definition != base(&source.digest) {
        return Err(LayerError::NotACopy);
    }
    let path = match element {
        None => Vec::new(),
        Some(key) => {
            path_of(source, key).ok_or(LayerError::Source("the element is not in the source"))?
        }
    };
    match *edit {
        Edit::Hide | Edit::Show => {
            if path.is_empty() {
                return Err(LayerError::WholeCopy);
            }
            let to = matches!(edit, Edit::Hide);
            let from = held.hidden.binary_search(&path).is_ok();
            if from == to {
                return Ok(Vec::new());
            }
            Ok(vec![DocOp::Hide {
                slot: placement,
                path,
                from,
                to,
            }])
        }
        Edit::Place(pose) => Ok(vec![if path.is_empty() {
            DocOp::Move {
                slot: placement,
                from: held.pose,
                to: pose,
            }
        } else {
            DocOp::Override {
                slot: placement,
                from: held.override_of(&path).copied(),
                path,
                to: Some(pose),
            }
        }]),
        Edit::Overlay {
            slot,
            definition,
            pose,
        } => {
            let copy = doc.frame(placement)?;
            let stands = doc.resolve(&Occurrence { placement, path })?.pose;
            let at = inverse(&copy).compose(&stands).compose(&pose);
            Ok(vec![DocOp::Place {
                slot,
                placement: Placement {
                    parent: Some(placement),
                    ..Placement::new(definition, at)
                },
            }])
        }
    }
}

/// An element of the source, as imported.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceElement {
    pub key: ElementKey,
    pub name: Text,
    pub object: ObjectId,
    /// For a primitive with a texture: the texture's name and its image's digest.
    pub texture: Option<(Text, Option<Digest>)>,
}

fn texture(source: &Source, primitive: &Primitive) -> Option<(Text, Option<Digest>)> {
    source.texture_of(primitive).map(|(t, image)| {
        (
            label(
                t.name.as_deref().unwrap_or(""),
                &format!("Texture {}", t.index),
            ),
            image.digest,
        )
    })
}

/// The source's elements, each node before its primitives.
pub fn source_elements(source: &Source) -> Vec<SourceElement> {
    let d = &source.digest;
    let mut out = Vec::new();
    for node in &source.nodes {
        let key = ElementKey::Node(node.index);
        out.push(SourceElement {
            key,
            name: node_name(node),
            object: object(d, key),
            texture: None,
        });
        for p in &node.primitives {
            let key = ElementKey::Primitive {
                node: node.index,
                primitive: p.index,
            };
            out.push(SourceElement {
                key,
                name: primitive_name(source, node, p),
                object: object(d, key),
                texture: texture(source, p),
            });
        }
    }
    out
}

/// A box: its least and greatest corners, in metres.
pub type Bounds = ([f64; 3], [f64; 3]);

/// An element as one copy shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct ElementView {
    pub key: ElementKey,
    pub name: Text,
    pub path: SlotPath,
    /// This copy hides this element itself.
    pub hid: bool,
    /// This copy overrides this element's own pose.
    pub moved: bool,
    /// Hidden, by its own hide or one above it.
    pub hidden: bool,
    /// Its frame in the document.
    pub pose: Pose,
    pub texture: Option<(Text, Option<Digest>)>,
    /// A primitive's points' box in the document's frame.
    pub bounds: Option<Bounds>,
}

impl ElementView {
    /// Neither hidden nor posed by its copy: it shows the shared definition as it stands.
    pub fn shared(&self) -> bool {
        !self.hid && !self.moved
    }
}

/// One copy as inspected.
#[derive(Clone, Debug, PartialEq)]
pub struct CopyView {
    pub placement: SlotId,
    pub elements: Vec<ElementView>,
    /// Overlays in the copy's frame: their placements and names.
    pub overlays: Vec<(SlotId, Text)>,
}

impl CopyView {
    pub fn element(&self, key: ElementKey) -> Option<&ElementView> {
        self.elements.iter().find(|e| e.key == key)
    }

    pub fn primitives(&self) -> usize {
        self.elements
            .iter()
            .filter(|e| matches!(e.key, ElementKey::Primitive { .. }))
            .count()
    }

    pub fn shown_primitives(&self) -> usize {
        self.elements
            .iter()
            .filter(|e| matches!(e.key, ElementKey::Primitive { .. }) && !e.hidden)
            .count()
    }
}

fn bounds(pose: &Pose, primitive: &Primitive) -> Option<Bounds> {
    let mut points = primitive.positions.iter().map(|p| pose.apply(*p));
    let first = points.next()?;
    Some(points.fold((first, first), |(lo, hi), p| {
        (
            [lo[0].min(p[0]), lo[1].min(p[1]), lo[2].min(p[2])],
            [hi[0].max(p[0]), hi[1].max(p[1]), hi[2].max(p[2])],
        )
    }))
}

/// The copy in `placement`, element by element.
pub fn inspect(doc: &Document, source: &Source, placement: SlotId) -> Result<CopyView, LayerError> {
    let held = doc
        .placements
        .get(&placement)
        .ok_or(DocError::Missing(placement.pid()))?;
    if held.definition != base(&source.digest) {
        return Err(LayerError::NotACopy);
    }
    let keys = keys(source);
    let mut elements = Vec::new();
    for occurrence in doc.occurrences(placement)? {
        if occurrence.path.is_empty() {
            continue;
        }
        let resolved = doc.resolve(&occurrence)?;
        let Some(&key) = keys.get(&resolved.definition) else {
            continue;
        };
        let name = doc
            .definitions
            .get(&resolved.definition)
            .map_or_else(|| Text::from(""), |d| d.name.clone());
        let (texture, bounds) = match key {
            ElementKey::Primitive { node, primitive } => match source.primitive(node, primitive) {
                Some(p) => (texture(source, p), bounds(&resolved.pose, p)),
                None => (None, None),
            },
            ElementKey::Node(_) => (None, None),
        };
        elements.push(ElementView {
            key,
            name,
            hid: held.hidden.binary_search(&occurrence.path).is_ok(),
            moved: held.override_of(&occurrence.path).is_some(),
            hidden: doc.hidden(&occurrence),
            pose: resolved.pose,
            texture,
            bounds,
            path: occurrence.path,
        });
    }
    let overlays = doc
        .placements
        .iter()
        .filter(|(_, p)| p.parent == Some(placement))
        .map(|(s, p)| {
            (
                *s,
                doc.definitions
                    .get(&p.definition)
                    .map_or_else(|| Text::from(""), |d| d.name.clone()),
            )
        })
        .collect();
    Ok(CopyView {
        placement,
        elements,
        overlays,
    })
}

/// The bytes of pinned sources: one file per source in a folder, named by its digest in
/// hexadecimal, written whole or not at all, and checked against its name when read.
#[derive(Clone, Debug)]
pub struct SourceStore {
    dir: PathBuf,
}

impl SourceStore {
    /// Opens (creating it if needed) the folder `dir`.
    pub fn open(dir: &Path) -> io::Result<SourceStore> {
        fs::create_dir_all(dir)?;
        Ok(SourceStore {
            dir: dir.to_path_buf(),
        })
    }

    fn path(&self, d: &Digest) -> PathBuf {
        self.dir.join(hex(d))
    }

    /// Keeps `bytes`; their digest.
    pub fn put(&self, bytes: &[u8]) -> io::Result<Digest> {
        let d = digest(bytes);
        let path = self.path(&d);
        if !path.is_file() {
            let temp = self.dir.join(format!("{}.tmp", hex(&d)));
            fs::write(&temp, bytes)?;
            fs::rename(&temp, &path)?;
        }
        Ok(d)
    }

    /// The bytes of the source with digest `d`, refused if they changed.
    pub fn get(&self, d: &Digest) -> io::Result<Vec<u8>> {
        let bytes = fs::read(self.path(d))?;
        if digest(&bytes) != *d {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "a pinned source changed on disk",
            ));
        }
        Ok(bytes)
    }

    /// The digest of the kept source a document's definitions name as `pin`.
    pub fn find(&self, pin: DocumentId) -> io::Result<Option<Digest>> {
        for entry in fs::read_dir(&self.dir)? {
            let name = entry?.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let Ok(hash) = blake3::Hash::from_hex(name) else {
                continue;
            };
            if source_id(hash.as_bytes()) == pin {
                return Ok(Some(*hash.as_bytes()));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::elements::{FIXTURE_NAME, fixture, import_source};
    use lince_journal::model::{Edit as StoreEdit, ModelStore};
    use lince_scene::doc::Coordinate;

    const ROOF: ElementKey = ElementKey::Node(1);
    const COUNTER: ElementKey = ElementKey::Node(2);
    const SIGN: ElementKey = ElementKey::Node(3);
    const LAMP: ElementKey = ElementKey::Node(4);
    const TILES: ElementKey = ElementKey::Primitive {
        node: 1,
        primitive: 0,
    };
    const TRIM: ElementKey = ElementKey::Primitive {
        node: 1,
        primitive: 1,
    };
    const SIGN_FACE: ElementKey = ElementKey::Primitive {
        node: 3,
        primitive: 0,
    };

    fn at(x: f64, z: f64) -> Pose {
        Pose::at([
            Coordinate::binary(x),
            Coordinate::binary(0.0),
            Coordinate::binary(z),
        ])
    }

    fn shifted(a: Option<Bounds>, b: Option<Bounds>, by: [f64; 3]) -> bool {
        match (a, b) {
            (Some((alo, ahi)), Some((blo, bhi))) => (0..3).all(|i| {
                (alo[i] + by[i] - blo[i]).abs() < 1e-6 && (ahi[i] + by[i] - bhi[i]).abs() < 1e-6
            }),
            _ => false,
        }
    }

    fn accept(store: &mut ModelStore, request: &str, ops: Vec<DocOp>) {
        store
            .accept(&StoreEdit {
                request: Text::from(request),
                actor: None,
                ops,
            })
            .expect(request);
    }

    /// Completion check 1 of stage 076: two copies of one base in a local scene; part of one
    /// hidden and another part raised; reopened from the one store, the source found by its pin;
    /// the source, the untouched copy and the edited one inspected apart.
    #[test]
    fn two_copies_of_one_base_one_edited_reopened_and_inspected_apart() {
        let dir = tempfile::tempdir().expect("a scratch directory");
        let bytes = fixture();
        let sources = SourceStore::open(&dir.path().join("sources")).expect("sources");
        let pinned = sources.put(&bytes).expect("pinned");
        let source = import_source(&bytes).expect("imported");
        assert_eq!(source.digest, pinned);

        let model = dir.path().join("model");
        let mut store = ModelStore::create_dir(&model, Document::new()).expect("a store");
        let (a, b) = (SlotId::generate(), SlotId::generate());
        let mut ops = ensure(store.document(), &source, FIXTURE_NAME).expect("defined");
        assert_eq!(ops.len(), 11, "five nodes, five primitives, the model");
        ops.push(place_copy(&source, a, at(0.0, 0.0)));
        ops.push(place_copy(&source, b, at(4.0, 0.0)));
        accept(&mut store, "import", ops);
        assert!(
            ensure(store.document(), &source, FIXTURE_NAME)
                .expect("defined")
                .is_empty(),
            "a second copy reuses the base"
        );

        assert_eq!(
            edit(store.document(), &source, &Target::Source, &Edit::Hide),
            Err(LayerError::Pinned)
        );
        let hide = edit(
            store.document(),
            &source,
            &Target::Copy {
                placement: b,
                element: Some(SIGN),
            },
            &Edit::Hide,
        )
        .expect("hide");
        accept(&mut store, "hide-sign", hide);
        let roof = path_of(&source, ROOF).expect("roof");
        let own = store
            .document()
            .resolve(&Occurrence {
                placement: b,
                path: roof,
            })
            .expect("roof")
            .own;
        let mut raised = own.coordinates();
        raised[2] = Coordinate::binary(raised[2].metres + 0.25);
        let raise = edit(
            store.document(),
            &source,
            &Target::Copy {
                placement: b,
                element: Some(ROOF),
            },
            &Edit::Place(own.moved_to(raised)),
        )
        .expect("raise");
        accept(&mut store, "raise-roof", raise);
        store.snapshot().expect("snapshot");
        let revision = store.revision();
        drop(store);

        let (store, opened) = ModelStore::open_dir(&model).expect("reopened");
        assert!(opened.notices.is_empty(), "{:?}", opened.notices);
        assert_eq!(store.revision(), revision);
        let doc = store.document();
        let pins = pins(doc);
        assert_eq!(pins.len(), 1, "one source");
        let pin = *pins.iter().next().expect("a pin");
        let found = sources.find(pin).expect("listed").expect("found");
        assert_eq!(found, pinned);
        let source = import_source(&sources.get(&found).expect("read")).expect("again");

        // The source, as imported: every definition still as `define` makes it.
        for op in define(&source, FIXTURE_NAME).expect("defined") {
            if let DocOp::Define { key, definition } = op {
                assert_eq!(doc.definitions.get(&key), Some(&definition));
            }
        }
        let elements = source_elements(&source);
        assert_eq!(elements.len(), 10);

        // The untouched copy: everything shown and shared, where the source puts it.
        let copy_a = inspect(doc, &source, a).expect("copy A");
        assert_eq!((copy_a.primitives(), copy_a.shown_primitives()), (5, 5));
        assert!(copy_a.elements.iter().all(|e| e.shared() && !e.hidden));
        assert!(copy_a.overlays.is_empty());
        let roof_node = source.node(1).expect("roof");
        let tiles_in_source = bounds(&roof_node.pose, &roof_node.primitives[0]);
        assert!(shifted(
            tiles_in_source,
            copy_a.element(TILES).expect("tiles").bounds,
            [0.0; 3]
        ));

        // The edited copy: Sign hidden (with its primitive), Roof raised with what is below it;
        // Counter shared.
        let copy_b = inspect(doc, &source, b).expect("copy B");
        assert_eq!(copy_b.shown_primitives(), 4);
        let sign = copy_b.element(SIGN).expect("sign");
        assert!(sign.hid && sign.hidden);
        let face = copy_b.element(SIGN_FACE).expect("sign face");
        assert!(face.hidden && !face.hid && face.shared());
        assert!(copy_b.element(ROOF).expect("roof").moved);
        for (key, by) in [
            (TILES, [4.0, 0.0, 0.25]),
            (TRIM, [4.0, 0.0, 0.25]),
            (
                ElementKey::Primitive {
                    node: 4,
                    primitive: 0,
                },
                [4.0, 0.0, 0.25],
            ),
            (
                ElementKey::Primitive {
                    node: 2,
                    primitive: 0,
                },
                [4.0, 0.0, 0.0],
            ),
        ] {
            let (ea, eb) = (
                copy_a.element(key).expect("in A"),
                copy_b.element(key).expect("in B"),
            );
            assert!(shifted(ea.bounds, eb.bounds, by), "{key:?}");
            assert!(eb.shared(), "{key:?}");
        }
        assert!(copy_b.element(COUNTER).expect("counter").shared());
        assert!(copy_b.element(LAMP).expect("lamp").shared());
        assert!(!doc.hidden(&Occurrence {
            placement: a,
            path: path_of(&source, SIGN).expect("sign"),
        }));
    }

    /// Completion check 2 of stage 076, on the document: every node and primitive has an
    /// identity of its own, with its texture; an override aimed at one element leaves its
    /// siblings shared and the definitions untouched; an overlay goes in the copy's frame.
    #[test]
    fn an_override_aims_at_one_element_and_leaves_its_siblings_shared() {
        let source = import_source(&fixture()).expect("imported");
        let d = &source.digest;
        let all = source.elements();
        let objects: BTreeSet<ObjectId> = all.iter().map(|k| object(d, *k)).collect();
        let revisions: BTreeSet<RevisionId> = all.iter().map(|k| revision(d, *k)).collect();
        let slots: BTreeSet<SlotId> = all.iter().map(|k| slot(d, *k)).collect();
        assert_eq!((objects.len(), revisions.len(), slots.len()), (10, 10, 10));
        assert!(!revisions.contains(&base(d)));
        let elements = source_elements(&source);
        let tiles = elements.iter().find(|e| e.key == TILES).expect("tiles");
        assert_eq!(&*tiles.name, "Roof · Tiles");
        assert_eq!(tiles.texture.as_ref().map(|t| &*t.0), Some("Tiles"));
        let face = elements.iter().find(|e| e.key == SIGN_FACE).expect("face");
        assert_eq!(face.texture.as_ref().map(|t| &*t.0), Some("Sign face"));
        assert_ne!(
            tiles.texture.as_ref().and_then(|t| t.1),
            face.texture.as_ref().and_then(|t| t.1)
        );
        assert!(
            elements
                .iter()
                .find(|e| e.key == TRIM)
                .expect("trim")
                .texture
                .is_none()
        );

        let mut doc = Document::new();
        let copy = SlotId::generate();
        let mut ops = define(&source, FIXTURE_NAME).expect("defined");
        ops.push(place_copy(&source, copy, Pose::IDENTITY));
        lince_scene::doc::apply_all(&mut doc, &ops).expect("placed");
        let definitions = doc.definitions.clone();
        let before = inspect(&doc, &source, copy).expect("before");

        let target = Target::Copy {
            placement: copy,
            element: Some(TILES),
        };
        let nudged = edit(&doc, &source, &target, &Edit::Place(at(0.1, 0.0))).expect("nudge");
        assert!(matches!(nudged.as_slice(), [DocOp::Override { .. }]));
        lince_scene::doc::apply_all(&mut doc, &nudged).expect("nudged");
        assert_eq!(doc.definitions, definitions, "the base is untouched");
        assert_eq!(doc.placements[&copy].overrides.len(), 1);
        let after = inspect(&doc, &source, copy).expect("after");
        for view in &after.elements {
            let was = before.element(view.key).expect("there before");
            if view.key == TILES {
                assert!(view.moved);
                assert!(shifted(was.bounds, view.bounds, [0.1, 0.0, 0.0]));
            } else {
                assert!(view.shared(), "{:?}", view.key);
                assert_eq!(view.bounds, was.bounds, "{:?}", view.key);
            }
        }

        // An overlay: the document's own part, 1.2 m above the counter, in the copy's frame.
        let awning = RevisionId::generate();
        let mut ops = vec![DocOp::Define {
            key: awning,
            definition: Definition {
                part: ObjectId::generate(),
                name: Text::from("Awning"),
                kind: DefinitionKind::Part,
                source: None,
                requires: Vec::new(),
                local_only: true,
                slots: BTreeMap::new(),
            },
        }];
        let overlay = SlotId::generate();
        ops.extend(
            edit(
                &doc,
                &source,
                &Target::Copy {
                    placement: copy,
                    element: Some(COUNTER),
                },
                &Edit::Overlay {
                    slot: overlay,
                    definition: awning,
                    pose: at(0.0, 1.2),
                },
            )
            .expect("overlay"),
        );
        lince_scene::doc::apply_all(&mut doc, &ops).expect("overlaid");
        let view = inspect(&doc, &source, copy).expect("with the overlay");
        assert_eq!(view.overlays, vec![(overlay, Text::from("Awning"))]);
        let counter = view.element(COUNTER).expect("counter").pose.metres();
        let stands = doc.frame(overlay).expect("framed").metres();
        assert!((stands[2] - counter[2] - 1.2).abs() < 1e-9);
        assert_eq!(
            edit(
                &doc,
                &source,
                &Target::Copy {
                    placement: copy,
                    element: None,
                },
                &Edit::Hide
            ),
            Err(LayerError::WholeCopy)
        );
    }
}
