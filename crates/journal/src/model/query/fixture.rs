//! Fixtures B34 and B36 as stage 016 replays them (`institute/fixtures/workspace/stage01/
//! hosting.json`): one room of a hosted document whose objects come from three overlapping
//! sources, and the three participants who query it.
//!
//! | Source | Objects | Who sees it |
//! | --- | --- | --- |
//! | the published public closure (`fixture-public`) | 48 public parts on the floor, 4 display cases | host, editor, visitor |
//! | the identified editor's restricted interior (`restricted-interior`) | 32 interior parts a metre up, and the module inside each display case | host, editor |
//! | the host's private annotations (`host-private`, this document's own) | 16 annotations with Records bound | host |
//!
//! Every source overlaps the others in one region ([`REGION`]). The host holds every source and
//! field; the editor (an identified participant) the public closure and the interior, without
//! the host's Records; the visitor (a public guest) the public closure, with poses and names
//! only. Narrowed during paging ([`narrowed`]), the editor loses the interior source and the
//! visitor loses names (B36: a narrow viewer loses a field grant).

use std::collections::BTreeMap;

use lince_scene::doc::{
    Coordinate, Definition, DefinitionKind, DocOp, Document, Placement, Pose, Slot,
};
use lince_scene::ids::{DocumentId, ObjectId, RecordId, RevisionId, SlotId};
use lince_scene::model::Text;

use super::{Bounds, Fields, Grant, Server, Source};

pub const HOST: &str = "host";
pub const EDITOR: &str = "editor";
pub const VISITOR: &str = "visitor";
/// The three participants, as B34 names them.
pub const PRINCIPALS: [&str; 3] = [HOST, EDITOR, VISITOR];

pub const PUBLIC_PARTS: usize = 48;
pub const CASES: usize = 4;
pub const INTERIOR_PARTS: usize = 32;
pub const ANNOTATIONS: usize = 16;
/// The objects the completion check adds where the editor and the visitor query.
pub const HIDDEN: usize = 10_000;

/// The name of the host's annotation definition: what [`hidden`] places.
pub const ANNOTATION: &str = "Host annotation";

/// The edge of a cell of the spatial index, in metres.
pub const EDGE: f64 = 1.0;

/// The room every source overlaps in.
pub const REGION: Bounds = Bounds {
    min: [0.0, -1.0, 0.0],
    max: [8.0, 3.0, 8.0],
};

/// The fixture's document and the identities its grants name.
#[derive(Clone, Debug)]
pub struct Fixture {
    pub doc: Document,
    /// The document publishing the public closure.
    pub public: DocumentId,
    /// The document publishing the editor's restricted interior.
    pub interior: DocumentId,
    pub public_part: RevisionId,
    pub case: RevisionId,
    pub module: RevisionId,
    pub interior_part: RevisionId,
    pub annotation: RevisionId,
}

fn definition(name: &str, source: Option<DocumentId>, slots: BTreeMap<SlotId, Slot>) -> Definition {
    Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind: DefinitionKind::Part,
        source,
        requires: Vec::new(),
        local_only: false,
        slots,
    }
}

fn at(x: f64, y: f64, z: f64) -> Pose {
    Pose::at([
        Coordinate::binary(x),
        Coordinate::binary(y),
        Coordinate::binary(z),
    ])
}

/// The document of B34/B36 for stage 016.
pub fn b34() -> Fixture {
    let public = DocumentId::generate();
    let interior = DocumentId::generate();
    let mut doc = Document::new();
    let public_part = RevisionId::generate();
    let case = RevisionId::generate();
    let module = RevisionId::generate();
    let interior_part = RevisionId::generate();
    let annotation = RevisionId::generate();
    doc.definitions.insert(
        public_part,
        definition("Public shelf", Some(public), BTreeMap::new()),
    );
    doc.definitions.insert(
        module,
        definition("Interior module", Some(interior), BTreeMap::new()),
    );
    doc.definitions.insert(
        case,
        definition(
            "Display case",
            Some(public),
            BTreeMap::from([(
                SlotId::generate(),
                Slot {
                    definition: module,
                    pose: at(0.0, 0.5, 0.0),
                    parent: None,
                },
            )]),
        ),
    );
    doc.definitions.insert(
        interior_part,
        definition("Interior bracket", Some(interior), BTreeMap::new()),
    );
    doc.definitions
        .insert(annotation, definition(ANNOTATION, None, BTreeMap::new()));
    let mut place = |definition: RevisionId, pose: Pose, record: Option<RecordId>| {
        let mut p = Placement::new(definition, pose);
        p.record = record;
        doc.placements.insert(SlotId::generate(), p);
    };
    for i in 0..PUBLIC_PARTS {
        let (x, z) = ((i % 8) as f64 + 0.5, (i / 8) as f64 + 0.5);
        place(public_part, at(x, 0.0, z), None);
    }
    for i in 0..CASES {
        place(case, at(2.0 * i as f64 + 1.0, 0.0, 7.5), None);
    }
    for i in 0..INTERIOR_PARTS {
        let (x, z) = ((i % 8) as f64 + 0.25, (i / 8) as f64 + 1.25);
        place(interior_part, at(x, 1.0, z), None);
    }
    for i in 0..ANNOTATIONS {
        let (x, z) = (2.0 * (i % 4) as f64 + 1.0, 2.0 * (i / 4) as f64 + 1.0);
        place(annotation, at(x, 1.5, z), Some(RecordId::generate()));
    }
    Fixture {
        doc,
        public,
        interior,
        public_part,
        case,
        module,
        interior_part,
        annotation,
    }
}

/// Each participant's grant.
pub fn grant(f: &Fixture, principal: &str) -> Option<Grant> {
    let public = Source::Published(f.public);
    let interior = Source::Published(f.interior);
    match principal {
        HOST => Some(Grant::new([Source::Local, public, interior], Fields::ALL)),
        EDITOR => Some(Grant::new(
            [public, interior],
            Fields::ALL.without(Fields::RECORD),
        )),
        VISITOR => Some(Grant::new([public], Fields::POSE.with(Fields::NAME))),
        _ => None,
    }
}

/// Each participant's grant narrowed during paging: the editor loses the interior, the visitor
/// loses names. The host's is not narrowed.
pub fn narrowed(f: &Fixture, principal: &str) -> Option<Grant> {
    let public = Source::Published(f.public);
    match principal {
        EDITOR => Some(Grant::new([public], Fields::ALL.without(Fields::RECORD))),
        VISITOR => Some(Grant::new([public], Fields::POSE)),
        _ => None,
    }
}

/// A server over `doc` with every participant's grant, at epoch 1.
pub fn server(f: &Fixture, doc: &Document) -> Server {
    let mut server = Server::new(EDGE);
    for principal in PRINCIPALS {
        if let Some(g) = grant(f, principal) {
            server.grant(doc, principal, g);
        }
    }
    server
}

/// `count` placements of the host's annotation, spread through [`REGION`] where every other
/// source stands: objects the editor and the visitor may not see. `None` when `doc` holds no
/// annotation definition.
pub fn hidden(doc: &Document, count: usize) -> Option<Vec<DocOp>> {
    let annotation = doc
        .definitions
        .iter()
        .find(|(_, d)| d.source.is_none() && &*d.name == ANNOTATION)
        .map(|(key, _)| *key)?;
    Some(
        (0..count)
            .map(|i| {
                let (x, z) = ((i % 100) as f64 * 0.08, ((i / 100) % 100) as f64 * 0.08);
                DocOp::Place {
                    slot: SlotId::generate(),
                    placement: Placement::new(annotation, at(x, 1.75, z)),
                }
            })
            .collect(),
    )
}
