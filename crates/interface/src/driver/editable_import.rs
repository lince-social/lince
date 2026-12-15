//! The Laboratory's editable import (Workspace stage 076, 09.T01, D09.1, D09.6): a supplied
//! model placed twice as an editable layer, one copy edited, reopened and inspected apart.
//!
//! The bundled kiosk (`lince_world::model::elements::fixture`, generated in code) is kept in a
//! scratch folder of pinned sources by its digest and imported in a bounded worker started from
//! this program (`<this program> bounded-worker`, the registered method `world.import-gltf`): the
//! worker reads the bytes in place, confined, and answers with every node and primitive, each with
//! its identity and texture. Its definitions go to a model document on the one store, with two
//! copies of the base. The source refuses an edit; copy B hides Sign, raises Roof by 0.25 m and
//! takes an authored overlay (an Awning above Counter). The store is snapshotted and reopened, the
//! source found again by the pin its definitions name and imported again, and the source, the
//! untouched copy A and the edited copy B are inspected separately. Nothing is kept: the scratch
//! folder goes with the run.

use std::collections::BTreeMap;
use std::time::Duration;

use lince_journal::model::{Edit as StoreEdit, ModelStore};
use lince_scene::doc::{Coordinate, Definition, DefinitionKind, DocOp, Document, Occurrence, Pose};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;
use lince_worker::{
    Budget, Cancel, Discard, Input, Job, JobResult, Launcher, Limits, MIB, Outcome, Request,
    Requirement, SealedBlob,
};
use lince_world::imported::{
    self, Bounds, CopyView, Edit, ElementView, SourceElement, SourceStore, Target,
};
use lince_world::model::elements::{self, ElementKey, Source};

/// The panel's button.
pub const TITLE: &str = "Editable import";
/// The status while the run is under way.
pub const WORKING: &str = "Editable import: importing the kiosk in a bounded worker…";
/// The status when the run's thread could not start.
pub const NO_THREAD: &str = "Editable import: the run could not start.";
/// The status when every check held.
pub const DONE: &str =
    "Editable import: two copies of one pinned base, one edited, reopened and inspected apart";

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
const COUNTER_PANEL: ElementKey = ElementKey::Primitive {
    node: 2,
    primitive: 0,
};
const SIGN_FACE: ElementKey = ElementKey::Primitive {
    node: 3,
    primitive: 0,
};
const LAMP_PANEL: ElementKey = ElementKey::Primitive {
    node: 4,
    primitive: 0,
};

/// How a run imports bytes: the source and the words for where it was imported.
type Importer<'a> = &'a mut dyn FnMut(&[u8]) -> Result<(Source, String), String>;

/// The run: the status line and the lines under it. Blocks its thread (call it off the Content
/// thread).
pub fn showcase() -> (String, Vec<String>) {
    let scratch =
        std::env::temp_dir().join(format!("lince-editable-import-{}", std::process::id()));
    let mut lines = Vec::new();
    let status = match Launcher::this_program(&scratch) {
        Err(e) => Err(format!("this program's file was not found: {e}")),
        Ok(launcher) => run(&mut lines, &mut |bytes: &[u8]| bounded(&launcher, bytes)),
    };
    let _ = std::fs::remove_dir(&scratch);
    match status {
        Ok(status) => (status, lines),
        Err(e) => (format!("{TITLE}: {e}"), lines),
    }
}

/// Imports `bytes` in a bounded worker from `launcher`, on the calling thread.
fn bounded(launcher: &Launcher, bytes: &[u8]) -> Result<(Source, String), String> {
    let cancel = Cancel::new().map_err(|e| format!("its cancellation: {e}"))?;
    bounded_with(launcher, bytes, &cancel)
}

pub(crate) fn bounded_with(
    launcher: &Launcher, bytes: &[u8], cancel: &Cancel,
) -> Result<(Source, String), String> {
    let limits = Limits {
        memory: 256 * MIB,
        cores: 1,
        processes: 4,
        wall: Duration::from_secs(30),
    };
    let lease = Budget::new(limits.memory, limits.cores)
        .reserve(&limits)
        .map_err(|e| e.to_string())?;
    let input = SealedBlob::from_bytes("gltf-source", bytes)
        .map_err(|e| format!("the source could not be sealed: {e}"))?;
    let request = Request {
        name: "gltf-import".into(),
        job: Job::Method {
            name: elements::METHOD.into(),
            input: 0,
            parameters: Vec::new(),
        },
        inputs: vec![Input::Sealed(input)],
        limits,
        readable: Vec::new(),
        requirement: Requirement::LabelTrusted,
    };
    let report = launcher.run(request, lease, cancel, &mut Discard);
    let trust = report
        .enforcement
        .as_ref()
        .map_or_else(|| "not started".to_string(), |e| e.trust().words());
    match &report.outcome {
        Outcome::Completed(JobResult::Method { answer, .. }) => {
            let source = elements::decode(answer)?;
            if source.digest != elements::digest(bytes) {
                return Err("the worker answered for another source".into());
            }
            Ok((source, format!("a bounded worker ({trust})")))
        }
        Outcome::Completed(JobResult::Failed(why)) => Err(format!("the importer failed: {why}")),
        other => Err(format!("the importer {}", other.words())),
    }
}

fn short(digest: &elements::Digest) -> String {
    elements::hex(digest).chars().take(12).collect()
}

fn at(x: f64, z: f64) -> Pose {
    Pose::at([
        Coordinate::binary(x),
        Coordinate::binary(0.0),
        Coordinate::binary(z),
    ])
}

fn accept(store: &mut ModelStore, request: &str, ops: Vec<DocOp>) -> Result<(), String> {
    store
        .accept(&StoreEdit {
            request: Text::from(request),
            actor: None,
            ops,
        })
        .map(|_| ())
        .map_err(|e| format!("{request}: {e}"))
}

/// "Source element Roof · Tiles: primitive 0 of node 1, texture Tiles · image 1a2b3c4d5e6f".
fn element_line(e: &SourceElement) -> String {
    let what = match e.key {
        ElementKey::Node(n) => format!("node {n}"),
        ElementKey::Primitive { node, primitive } => {
            format!("primitive {primitive} of node {node}")
        }
    };
    match &e.texture {
        None => format!("Source element {}: {what}", e.name),
        Some((name, digest)) => format!(
            "Source element {}: {what}, texture {name} · image {}",
            e.name,
            digest
                .as_ref()
                .map_or_else(|| "outside the file".to_string(), short)
        ),
    }
}

fn names(copy: &CopyView, pick: impl Fn(&ElementView) -> bool) -> Vec<String> {
    copy.elements
        .iter()
        .filter(|e| pick(e))
        .map(|e| e.name.to_string())
        .collect()
}

/// "Copy B: 4 of 5 primitives shown · hidden: Sign · moved: Roof · overlay: Awning".
fn copy_line(name: &str, copy: &CopyView) -> String {
    let (hid, moved) = (names(copy, |e| e.hid), names(copy, |e| e.moved));
    let mut parts = vec![format!(
        "{name}: {} of {} primitives shown",
        copy.shown_primitives(),
        copy.primitives()
    )];
    if hid.is_empty() && moved.is_empty() && copy.overlays.is_empty() {
        parts.push("no local edits".into());
    }
    if !hid.is_empty() {
        parts.push(format!("hidden: {}", hid.join(", ")));
    }
    if !moved.is_empty() {
        parts.push(format!("moved: {}", moved.join(", ")));
    }
    if !copy.overlays.is_empty() {
        let overlays: Vec<&str> = copy.overlays.iter().map(|(_, n)| &**n).collect();
        parts.push(format!("overlay: {}", overlays.join(", ")));
    }
    parts.join(" · ")
}

/// Whether `b` is `a` moved by `by`.
fn shifted(a: Option<Bounds>, b: Option<Bounds>, by: [f64; 3]) -> bool {
    match (a, b) {
        (Some((alo, ahi)), Some((blo, bhi))) => (0..3).all(|i| {
            (alo[i] + by[i] - blo[i]).abs() < 1e-6 && (ahi[i] + by[i] - bhi[i]).abs() < 1e-6
        }),
        _ => false,
    }
}

/// Says `line` when `ok`, else refuses the run with it.
fn expect(lines: &mut Vec<String>, ok: bool, line: &str) -> Result<(), String> {
    if ok {
        lines.push(line.to_string());
        Ok(())
    } else {
        Err(format!("not as expected: {line}"))
    }
}

fn copy_edit(
    doc: &Document,
    source: &Source,
    placement: SlotId,
    element: ElementKey,
    edit: &Edit,
) -> Result<Vec<DocOp>, String> {
    imported::edit(
        doc,
        source,
        &Target::Copy {
            placement,
            element: Some(element),
        },
        edit,
    )
    .map_err(|e| e.to_string())
}

fn run(lines: &mut Vec<String>, import: Importer<'_>) -> Result<String, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let bytes = elements::fixture();
    let sources = SourceStore::open(&dir.path().join("sources")).map_err(|e| e.to_string())?;
    let digest = sources.put(&bytes).map_err(|e| e.to_string())?;
    let (source, route) = import(&bytes)?;
    if source.digest != digest {
        return Err("the import is not of the pinned source".into());
    }
    lines.push(format!("Imported {} in {route}", elements::FIXTURE_NAME));
    lines.push(format!(
        "Source pinned: {} nodes, {} primitives, {} materials, {} textures · BLAKE3 {}",
        source.nodes.len(),
        source.primitives(),
        source.materials.len(),
        source.textures.len(),
        short(&digest)
    ));
    for e in imported::source_elements(&source) {
        lines.push(element_line(&e));
    }

    // Two copies of one base on the one store.
    let model = dir.path().join("model");
    let mut store = ModelStore::create_dir(&model, Document::new()).map_err(|e| e.to_string())?;
    let (a, b) = (SlotId::generate(), SlotId::generate());
    let mut ops = imported::ensure(store.document(), &source, elements::FIXTURE_NAME)
        .map_err(|e| e.to_string())?;
    let defined = ops.len();
    ops.push(imported::place_copy(&source, a, at(0.0, 0.0)));
    ops.push(imported::place_copy(&source, b, at(4.0, 0.0)));
    accept(&mut store, "import-kiosk", ops)?;
    lines.push(format!(
        "Placed copy A and copy B of one base: {defined} definitions, both pinned to one source"
    ));

    // The source takes no edit; copy B takes three.
    match imported::edit(store.document(), &source, &Target::Source, &Edit::Hide) {
        Err(e) => lines.push(format!("Edit refused: {e}")),
        Ok(_) => return Err("the pinned source took an edit".into()),
    }
    let ops = copy_edit(store.document(), &source, b, SIGN, &Edit::Hide)?;
    accept(&mut store, "hide-sign", ops)?;
    lines.push("Copy B: hid Sign (edit target: copy B, element Sign)".into());
    let roof = imported::path_of(&source, ROOF).ok_or("the roof is not in the source")?;
    let own = store
        .document()
        .resolve(&Occurrence {
            placement: b,
            path: roof,
        })
        .map_err(|e| e.to_string())?
        .own;
    let mut raised = own.coordinates();
    raised[2] = Coordinate::binary(raised[2].metres + 0.25);
    let ops = copy_edit(
        store.document(),
        &source,
        b,
        ROOF,
        &Edit::Place(own.moved_to(raised)),
    )?;
    accept(&mut store, "raise-roof", ops)?;
    lines.push("Copy B: moved Roof up 0.25 m (edit target: copy B, element Roof)".into());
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
    ops.extend(copy_edit(
        store.document(),
        &source,
        b,
        COUNTER,
        &Edit::Overlay {
            slot: SlotId::generate(),
            definition: awning,
            pose: at(0.0, 1.2),
        },
    )?);
    accept(&mut store, "add-awning", ops)?;
    lines.push(
        "Copy B: added the overlay Awning 1.2 m above Counter (edit target: copy B, element Counter)"
            .into(),
    );
    store.snapshot().map_err(|e| e.to_string())?;
    let revision = store.revision();
    drop(store);

    // Reopened; the source found again by its pin.
    let (store, opened) = ModelStore::open_dir(&model).map_err(|e| e.to_string())?;
    let doc = store.document();
    let copies = doc
        .placements
        .values()
        .filter(|p| p.definition == imported::base(&digest))
        .count();
    expect(
        lines,
        copies == 2 && store.revision() == revision && opened.notices.is_empty(),
        "Reopened: 2 copies at the revision saved",
    )?;
    let pins = imported::pins(doc);
    let pin = pins
        .iter()
        .next()
        .copied()
        .ok_or("no source is pinned in the document")?;
    let found = sources
        .find(pin)
        .map_err(|e| e.to_string())?
        .ok_or("the pinned source is not kept")?;
    let again = sources.get(&found).map_err(|e| e.to_string())?;
    let (source_again, _) = import(&again)?;
    expect(
        lines,
        pins.len() == 1 && source_again.elements() == source.elements(),
        "Source found by its pin and imported again: every element keeps its identity",
    )?;
    let source = source_again;

    // Inspected apart: the source, copy A, copy B.
    let untouched = imported::define(&source, elements::FIXTURE_NAME)
        .map_err(|e| e.to_string())?
        .iter()
        .all(|op| match op {
            DocOp::Define { key, definition } => doc.definitions.get(key) == Some(definition),
            _ => true,
        });
    expect(
        lines,
        untouched,
        &format!("Source untouched: {defined} definitions as imported, no edit on them"),
    )?;
    let copy_a = imported::inspect(doc, &source, a).map_err(|e| e.to_string())?;
    let copy_b = imported::inspect(doc, &source, b).map_err(|e| e.to_string())?;
    lines.push(copy_line("Copy A", &copy_a));
    lines.push(copy_line("Copy B", &copy_b));
    let pair = |key| (copy_a.element(key), copy_b.element(key));
    let follows = |key| match pair(key) {
        (Some(ea), Some(eb)) => eb.shared() && shifted(ea.bounds, eb.bounds, [4.0, 0.0, 0.25]),
        _ => false,
    };
    expect(
        lines,
        follows(TILES) && follows(TRIM) && follows(LAMP_PANEL),
        "Copy B: Roof · Tiles, Roof · Painted wood and Lamp follow Roof 0.25 m up; their own poses stay shared",
    )?;
    let counter_shared = match pair(COUNTER_PANEL) {
        (Some(ea), Some(eb)) => eb.shared() && shifted(ea.bounds, eb.bounds, [4.0, 0.0, 0.0]),
        _ => false,
    } && copy_b.element(COUNTER).is_some_and(ElementView::shared)
        && copy_b.element(LAMP).is_some_and(ElementView::shared);
    expect(
        lines,
        counter_shared,
        "Copy B: Counter shared with copy A, 4 m along as its copy is",
    )?;
    let face_hidden = match pair(SIGN_FACE) {
        (Some(ea), Some(eb)) => !ea.hidden && eb.hidden && !eb.hid,
        _ => false,
    };
    expect(
        lines,
        face_hidden,
        "Copy B: Sign · Sign face hidden with Sign; copy A still shows it",
    )?;
    let textured = |copy: &CopyView, key, name: &str| {
        copy.element(key)
            .and_then(|e| e.texture.as_ref())
            .is_some_and(|(n, d)| &**n == name && d.is_some())
    };
    expect(
        lines,
        textured(&copy_a, TILES, "Tiles")
            && textured(&copy_b, TILES, "Tiles")
            && textured(&copy_a, SIGN_FACE, "Sign face")
            && textured(&copy_b, SIGN_FACE, "Sign face"),
        "Both copies: Roof · Tiles keeps texture Tiles, Sign · Sign face texture Sign face",
    )?;
    expect(
        lines,
        copy_a.elements.iter().all(|e| e.shared() && !e.hidden) && copy_a.overlays.is_empty(),
        "Copy A: every element shown and shared, as the source has it",
    )?;
    drop(dir);
    Ok(DONE.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The run with the importer in this process (a test binary does not answer as a bounded
    /// worker): the same method the worker runs, its answer encoded and read back.
    #[test]
    fn the_showcase_edits_one_copy_and_inspects_both_apart() {
        let mut lines = Vec::new();
        let status = run(&mut lines, &mut |bytes: &[u8]| {
            elements::decode(&elements::method(bytes, &[])?)
                .map(|source| (source, "this process".to_string()))
        });
        assert_eq!(status, Ok(DONE.to_string()), "{lines:#?}");
        for line in [
            "Imported kiosk.gltf in this process",
            "Placed copy A and copy B of one base: 11 definitions, both pinned to one source",
            "Edit refused: the source is pinned; choose a copy to edit",
            "Copy B: hid Sign (edit target: copy B, element Sign)",
            "Copy A: 5 of 5 primitives shown · no local edits",
            "Copy B: 4 of 5 primitives shown · hidden: Sign · moved: Roof · overlay: Awning",
            "Source element Roof: node 1",
            "Source element Roof · Painted wood: primitive 1 of node 1",
        ] {
            assert!(lines.iter().any(|l| l == line), "{line}\n{lines:#?}");
        }
        assert!(
            lines.iter().any(|l| l.starts_with(
                "Source pinned: 5 nodes, 5 primitives, 3 materials, 2 textures · BLAKE3 "
            )),
            "{lines:#?}"
        );
        assert!(
            lines.iter().any(|l| l.starts_with(
                "Source element Roof · Tiles: primitive 0 of node 1, texture Tiles · image "
            )),
            "{lines:#?}"
        );
    }
}
