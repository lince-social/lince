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

pub fn source_id(digest: &Digest) -> DocumentId {
    DocumentId(derive(digest, b"source", 0, 0))
}

pub fn base(digest: &Digest) -> RevisionId {
    RevisionId(derive(digest, b"base.revision", 0, 0))
}

pub fn revision(digest: &Digest, key: ElementKey) -> RevisionId {
    RevisionId(element(digest, b"revision", key))
}

pub fn object(digest: &Digest, key: ElementKey) -> ObjectId {
    ObjectId(element(digest, b"object", key))
}

pub fn slot(digest: &Digest, key: ElementKey) -> SlotId {
    SlotId(element(digest, b"slot", key))
}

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

pub fn node_name(node: &Node) -> Text {
    label(
        node.name.as_deref().unwrap_or(""),
        &format!("Node {}", node.index),
    )
}

pub fn primitive_name(source: &Source, node: &Node, primitive: &Primitive) -> Text {
    let what = source
        .material_of(primitive)
        .and_then(|m| m.name.clone())
        .unwrap_or_else(|| format!("primitive {}", primitive.index));
    label(&format!("{} · {what}", node_name(node)), "Primitive")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayerError {
    Pinned,
    NotACopy,
    WholeCopy,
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

pub fn ensure(doc: &Document, source: &Source, name: &str) -> Result<Vec<DocOp>, LayerError> {
    if doc.definitions.contains_key(&base(&source.digest)) {
        Ok(Vec::new())
    } else {
        define(source, name)
    }
}

pub fn place_copy(source: &Source, slot: SlotId, pose: Pose) -> DocOp {
    DocOp::Place {
        slot,
        placement: Placement::new(base(&source.digest), pose),
    }
}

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

pub fn keys(source: &Source) -> HashMap<RevisionId, ElementKey> {
    source
        .elements()
        .into_iter()
        .map(|key| (revision(&source.digest, key), key))
        .collect()
}

pub fn pins(doc: &Document) -> BTreeSet<DocumentId> {
    doc.definitions.values().filter_map(|d| d.source).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Source,
    Copy {
        placement: SlotId,
        element: Option<ElementKey>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edit {
    Hide,
    Show,
    Place(Pose),
    Overlay {
        slot: SlotId,
        definition: RevisionId,
        pose: Pose,
    },
}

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

#[derive(Clone, Debug, PartialEq)]
pub struct SourceElement {
    pub key: ElementKey,
    pub name: Text,
    pub object: ObjectId,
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

pub type Bounds = ([f64; 3], [f64; 3]);

#[derive(Clone, Debug, PartialEq)]
pub struct ElementView {
    pub key: ElementKey,
    pub name: Text,
    pub path: SlotPath,
    pub hid: bool,
    pub moved: bool,
    pub hidden: bool,
    pub pose: Pose,
    pub texture: Option<(Text, Option<Digest>)>,
    pub bounds: Option<Bounds>,
}

impl ElementView {
    pub fn shared(&self) -> bool {
        !self.hid && !self.moved
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CopyView {
    pub placement: SlotId,
    pub elements: Vec<ElementView>,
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

#[derive(Clone, Debug)]
pub struct SourceStore {
    dir: PathBuf,
}

impl SourceStore {
    pub fn open(dir: &Path) -> io::Result<SourceStore> {
        fs::create_dir_all(dir)?;
        Ok(SourceStore {
            dir: dir.to_path_buf(),
        })
    }

    fn path(&self, d: &Digest) -> PathBuf {
        self.dir.join(hex(d))
    }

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

        for op in define(&source, FIXTURE_NAME).expect("defined") {
            if let DocOp::Define { key, definition } = op {
                assert_eq!(doc.definitions.get(&key), Some(&definition));
            }
        }
        let elements = source_elements(&source);
        assert_eq!(elements.len(), 10);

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
