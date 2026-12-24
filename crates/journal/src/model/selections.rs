use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use lince_incremental::bitmap::Bitmap;
use lince_incremental::correspond::{Change, ElementMap};
use lince_incremental::digest::{Content, ContentHasher};
use lince_incremental::mesh::{Mapped, Mesh, reorder_faces, split_face};
use lince_incremental::query::{Cx, Engine, Entry, Outcome, Rules, Stats};
use lince_scene::doc::{
    Cardinality, Coordinate, Decimal, Definition, DefinitionKind, DocOp, Document, Field,
    NamedSelection, Placement, Pose, SourceEdit, Support,
};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;

use super::accept::ChangeSet;
use crate::codec::encode;

const COLUMNS: u32 = 3;
const ROWS: u32 = 2;
const CELL: f64 = 0.4;

pub const NO_SUPPORT: &str = "This placement has no source to select on.";
pub const NO_TRIANGLE: &str = "No triangle has that index in the source as it stands.";
pub const NO_SELECTION: &str = "No named selection has that name here.";
pub const NO_FACE: &str = "The source has no face with that id now.";
pub const ONE_FACE: &str = "A one-face selection is repaired onto exactly one face.";
pub const STOPPED: &str = "The source's stored edits do not replay; it takes no further edit.";

pub fn panel() -> Mesh {
    let corner = |i: u32, j: u32| {
        [
            CELL * (f64::from(i) - f64::from(COLUMNS) / 2.0),
            CELL * (f64::from(j) - f64::from(ROWS) / 2.0),
            0.0,
        ]
    };
    let mut positions = Vec::new();
    for j in 0..=ROWS {
        for i in 0..=COLUMNS {
            positions.push(corner(i, j));
        }
    }
    let at = |i: u32, j: u32| j * (COLUMNS + 1) + i;
    let mut triangles = Vec::new();
    for j in 0..ROWS {
        for i in 0..COLUMNS {
            let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
            triangles.push([a, b, c]);
            triangles.push([a, c, d]);
        }
    }
    Mesh::new(positions, triangles)
}

pub fn apply(mesh: &Mesh, edit: SourceEdit) -> Option<Mapped<Mesh>> {
    match edit {
        SourceEdit::Reorder { by } => {
            let n = mesh.triangles.len();
            let shift = usize::try_from(by).ok()?.checked_rem(n).unwrap_or(0);
            let order: Vec<usize> = (0..n).rev().map(|i| (i + shift) % n).collect();
            reorder_faces(mesh, &order)
        }
        SourceEdit::Split { face } => split_face(mesh, face),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub mesh: Mesh,
    pub maps: Vec<ElementMap>,
    pub edits: Vec<SourceEdit>,
    pub stopped: Option<SourceEdit>,
}

impl Source {
    pub fn revision(&self) -> u32 {
        u32::try_from(self.maps.len()).unwrap_or(u32::MAX)
    }

    pub fn triangle(&self, face: u32) -> Option<usize> {
        self.mesh.face(face)
    }

    pub fn faces(&self) -> usize {
        self.mesh.triangles.len()
    }
}

pub fn replay(edits: &[SourceEdit]) -> Source {
    let mut mesh = panel();
    let mut maps = Vec::with_capacity(edits.len());
    let mut applied = Vec::with_capacity(edits.len());
    let mut stopped = None;
    for edit in edits {
        let Some(Mapped { result, map }) = apply(&mesh, *edit) else {
            stopped = Some(*edit);
            break;
        };
        mesh = result;
        maps.push(map);
        applied.push(*edit);
    }
    Source {
        mesh,
        maps,
        edits: applied,
        stopped,
    }
}

pub fn centroid(mesh: &Mesh, faces: impl IntoIterator<Item = u32>) -> Option<[f64; 3]> {
    let mut sum = [0.0f64; 3];
    let mut corners = 0u32;
    for face in faces {
        let triangle = mesh.triangles.get(mesh.face(face)?)?;
        for vertex in triangle {
            let p = mesh.positions.get(usize::try_from(*vertex).ok()?)?;
            for (s, c) in sum.iter_mut().zip(p) {
                *s += *c;
            }
            corners = corners.checked_add(1)?;
        }
    }
    (corners > 0).then(|| sum.map(|s| s / f64::from(corners)))
}

fn squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum()
}

fn pose(point: [f64; 3]) -> Pose {
    Pose::at(point.map(Coordinate::binary))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Why {
    Absent,
    Removed,
    SplitForOne,
    Ambiguous,
    Newer,
    NoSource,
}

impl Why {
    fn tag(self) -> u8 {
        match self {
            Why::Absent => 0,
            Why::Removed => 1,
            Why::SplitForOne => 2,
            Why::Ambiguous => 3,
            Why::Newer => 4,
            Why::NoSource => 5,
        }
    }

    pub fn says(self) -> &'static str {
        match self {
            Why::Absent => "the source has no such face",
            Why::Removed => "the face was removed",
            Why::SplitForOne => {
                "ambiguous split: a one-face selection cannot choose among the pieces"
            }
            Why::Ambiguous => "the source cannot say which face succeeds it",
            Why::Newer => "the selection is newer than its source",
            Why::NoSource => "its placement has no source",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Resolved(Bitmap),
    Unresolved {
        face: u32,
        why: Why,
        candidates: Vec<u32>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Resolution {
    pub state: State,
    pub faces: Vec<(u32, Option<Change>)>,
}

impl Resolution {
    fn unresolved(selection: &NamedSelection, why: Why) -> Resolution {
        Resolution {
            state: State::Unresolved {
                face: selection.faces.first().copied().unwrap_or(0),
                why,
                candidates: Vec::new(),
            },
            faces: selection.faces.iter().map(|f| (*f, None)).collect(),
        }
    }

    pub fn resolved(&self) -> Option<&Bitmap> {
        match &self.state {
            State::Resolved(faces) => Some(faces),
            State::Unresolved { .. } => None,
        }
    }

    pub fn candidates(&self) -> &[u32] {
        match &self.state {
            State::Resolved(_) => &[],
            State::Unresolved { candidates, .. } => candidates,
        }
    }
}

pub fn change_name(change: Option<Change>) -> &'static str {
    match change {
        Some(Change::Unchanged) => "unchanged",
        Some(Change::Generated) => "generated",
        Some(Change::Modified) => "modified",
        Some(Change::Split) => "split",
        Some(Change::Merged) => "merged",
        Some(Change::Removed) => "removed",
        Some(Change::Ambiguous) => "ambiguous",
        None => "absent",
    }
}

fn change_tag(change: Option<Change>) -> u8 {
    match change {
        None => 0,
        Some(Change::Unchanged) => 1,
        Some(Change::Generated) => 2,
        Some(Change::Modified) => 3,
        Some(Change::Split) => 4,
        Some(Change::Merged) => 5,
        Some(Change::Removed) => 6,
        Some(Change::Ambiguous) => 7,
    }
}

pub fn resolve(source: &Source, selection: &NamedSelection) -> Resolution {
    let from = usize::try_from(selection.revision).unwrap_or(usize::MAX);
    let Some(steps) = source.maps.get(from..) else {
        return Resolution::unresolved(selection, Why::Newer);
    };
    let map = steps
        .split_first()
        .map(|(first, rest)| rest.iter().fold(first.clone(), |map, next| map.then(next)));
    let mut faces = Vec::with_capacity(selection.faces.len());
    let mut now = Bitmap::new();
    let mut problem: Option<(u32, Why, Vec<u32>)> = None;
    for &face in &selection.faces {
        let (change, targets) = match &map {
            None => (
                source.mesh.face(face).map(|_| Change::Unchanged),
                vec![face],
            ),
            Some(map) => (
                map.change(face),
                map.image(face)
                    .map(|image| image.targets.clone())
                    .unwrap_or_default(),
            ),
        };
        faces.push((face, change));
        if problem.is_some() {
            continue;
        }
        match change {
            Some(Change::Unchanged | Change::Modified | Change::Merged) => now.extend(targets),
            Some(Change::Split) if selection.cardinality == Cardinality::Many => {
                now.extend(targets);
            }
            Some(Change::Split) => problem = Some((face, Why::SplitForOne, targets)),
            Some(Change::Ambiguous) => problem = Some((face, Why::Ambiguous, targets)),
            Some(Change::Removed) => problem = Some((face, Why::Removed, Vec::new())),
            Some(Change::Generated) | None => problem = Some((face, Why::Absent, Vec::new())),
        }
    }
    let state = match problem {
        None => State::Resolved(now),
        Some((face, why, mut candidates)) => {
            let last = selection.last.metres();
            let distance =
                |id: u32| centroid(&source.mesh, [id]).map_or(f64::INFINITY, |c| squared(c, last));
            candidates.sort_by(|a, b| distance(*a).total_cmp(&distance(*b)).then(a.cmp(b)));
            State::Unresolved {
                face,
                why,
                candidates,
            }
        }
    };
    Resolution { state, faces }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Input {
    Source(SlotId),
    Named(u32),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Query {
    Source(SlotId),
    Resolve(u32),
}

#[derive(Clone, Debug)]
pub enum Value {
    Absent,
    Edits(Vec<SourceEdit>),
    Named(SlotId, Arc<NamedSelection>),
    Source(Arc<Source>),
    Resolution(Resolution),
}

fn blob(hasher: &mut ContentHasher, bytes: &[u8]) {
    hasher.u64(bytes.len() as u64).bytes(bytes);
}

impl Content for Resolution {
    fn feed(&self, hasher: &mut ContentHasher) {
        match &self.state {
            State::Resolved(faces) => {
                hasher.u8(0);
                faces.feed(hasher);
            }
            State::Unresolved {
                face,
                why,
                candidates,
            } => {
                hasher.u8(1).u32(*face).u8(why.tag());
                candidates.feed(hasher);
            }
        }
        hasher.u64(self.faces.len() as u64);
        for (face, change) in &self.faces {
            hasher.u32(*face).u8(change_tag(*change));
        }
    }
}

impl Content for Value {
    fn feed(&self, hasher: &mut ContentHasher) {
        match self {
            Value::Absent => {
                hasher.u8(0);
            }
            Value::Edits(edits) => {
                hasher.u8(1);
                blob(hasher, &encode(edits));
            }
            Value::Named(slot, selection) => {
                hasher.u8(2).u128(slot.0.0);
                blob(hasher, &encode(selection.as_ref()));
            }
            Value::Source(source) => {
                hasher.u8(3);
                blob(hasher, &encode(&source.edits));
                blob(hasher, &source.mesh.encode());
                blob(hasher, &encode(&source.stopped));
            }
            Value::Resolution(resolution) => {
                hasher.u8(4);
                resolution.feed(hasher);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SupportRules;

impl Rules for SupportRules {
    type Input = Input;
    type Query = Query;
    type Value = Value;

    fn compute(&self, query: Query, cx: &mut Cx<'_, SupportRules>) -> Value {
        match query {
            Query::Source(slot) => match cx.input(Input::Source(slot)) {
                Some(Value::Edits(edits)) => Value::Source(Arc::new(replay(&edits))),
                _ => Value::Absent,
            },
            Query::Resolve(id) => {
                let Some(Value::Named(slot, selection)) = cx.input(Input::Named(id)) else {
                    return Value::Absent;
                };
                match cx.query(Query::Source(slot)) {
                    Value::Source(source) => Value::Resolution(resolve(&source, &selection)),
                    _ => Value::Resolution(Resolution::unresolved(&selection, Why::NoSource)),
                }
            }
        }
    }
}

#[derive(Default)]
pub struct Selections {
    engine: Engine<SupportRules>,
    rules: SupportRules,
    ids: HashMap<(SlotId, Text), u32>,
    names: Vec<(SlotId, Text)>,
    held: BTreeMap<SlotId, Vec<u32>>,
}

impl Selections {
    pub fn new() -> Selections {
        Selections::default()
    }

    fn intern(&mut self, slot: SlotId, name: &Text) -> u32 {
        let key = (slot, name.clone());
        if let Some(id) = self.ids.get(&key) {
            return *id;
        }
        let id = u32::try_from(self.names.len()).unwrap_or(u32::MAX);
        self.names.push(key.clone());
        self.ids.insert(key, id);
        id
    }

    pub fn feed(&mut self, doc: &Document, slots: impl IntoIterator<Item = SlotId>) {
        for slot in slots {
            let support = doc.placements.get(&slot).and_then(|p| p.support.as_ref());
            match support {
                Some(support) => {
                    self.engine
                        .set(Input::Source(slot), Value::Edits(support.edits.clone()));
                }
                None => {
                    self.engine.remove(Input::Source(slot));
                }
            }
            let mut now = Vec::new();
            for selection in support.map(|s| s.named.as_slice()).unwrap_or_default() {
                let id = self.intern(slot, &selection.name);
                self.engine.set(
                    Input::Named(id),
                    Value::Named(slot, Arc::new(selection.clone())),
                );
                now.push(id);
            }
            let before = if support.is_none() && now.is_empty() {
                self.held.remove(&slot)
            } else {
                self.held.insert(slot, now.clone())
            };
            for gone in before.unwrap_or_default() {
                if !now.contains(&gone) {
                    self.engine.remove(Input::Named(gone));
                    self.engine.release(Query::Resolve(gone));
                }
            }
        }
    }

    pub fn feed_all(&mut self, doc: &Document) {
        let mut slots: Vec<SlotId> = doc
            .placements
            .iter()
            .filter(|(_, p)| p.support.is_some())
            .map(|(slot, _)| *slot)
            .collect();
        slots.extend(self.held.keys().copied());
        slots.sort();
        slots.dedup();
        self.feed(doc, slots);
    }

    pub fn follow(&mut self, doc: &Document, change: &ChangeSet) {
        let slots: Vec<SlotId> = change
            .writes
            .iter()
            .filter_map(|field| match field {
                Field::Support(slot) => Some(*slot),
                _ => None,
            })
            .collect();
        self.feed(doc, slots);
    }

    pub fn resolve(&mut self, slot: SlotId, name: &str) -> Option<Resolution> {
        let id = *self.ids.get(&(slot, Text::from(name)))?;
        if !self.held.get(&slot).is_some_and(|held| held.contains(&id)) {
            return None;
        }
        match self.engine.get(&self.rules, Query::Resolve(id)) {
            Value::Resolution(resolution) => Some(resolution),
            _ => None,
        }
    }

    pub fn resolve_all(&mut self) -> Vec<(SlotId, Text, Resolution)> {
        let ids: Vec<u32> = self.held.values().flatten().copied().collect();
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            let Some((slot, name)) = self.named(id).cloned() else {
                continue;
            };
            if let Value::Resolution(resolution) = self.engine.get(&self.rules, Query::Resolve(id))
            {
                out.push((slot, name, resolution));
            }
        }
        out
    }

    pub fn source(&mut self, slot: SlotId) -> Option<Arc<Source>> {
        if !self.held.contains_key(&slot) {
            return None;
        }
        match self.engine.get(&self.rules, Query::Source(slot)) {
            Value::Source(source) => Some(source),
            _ => None,
        }
    }

    pub fn named(&self, id: u32) -> Option<&(SlotId, Text)> {
        self.names.get(usize::try_from(id).ok()?)
    }

    pub fn take_log(&mut self) -> Vec<Entry<Query>> {
        self.engine.take_log()
    }

    pub fn take_stats(&mut self) -> Stats {
        self.engine.take_stats()
    }
}

pub fn outcome_name(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Ran => "ran",
        Outcome::Unchanged => "ran, unchanged",
        Outcome::Reused => "reused",
        Outcome::Recalled => "recalled",
    }
}

fn support_of(doc: &Document, slot: SlotId) -> Result<&Support, &'static str> {
    doc.placements
        .get(&slot)
        .and_then(|p| p.support.as_ref())
        .ok_or(NO_SUPPORT)
}

fn support_op(slot: SlotId, from: &Support, to: Support) -> DocOp {
    DocOp::Support {
        slot,
        from: Some(from.clone()),
        to: Some(to),
    }
}

pub fn name_faces(
    doc: &Document,
    slot: SlotId,
    name: &str,
    triangles: &[usize],
    cardinality: Cardinality,
) -> Result<DocOp, &'static str> {
    let support = support_of(doc, slot)?;
    let source = replay(&support.edits);
    let mut faces = triangles
        .iter()
        .map(|t| source.mesh.face_ids.get(*t).copied().ok_or(NO_TRIANGLE))
        .collect::<Result<Vec<u32>, _>>()?;
    faces.sort_unstable();
    faces.dedup();
    let last = centroid(&source.mesh, faces.iter().copied()).ok_or(NO_TRIANGLE)?;
    if cardinality == Cardinality::One && faces.len() != 1 {
        return Err(ONE_FACE);
    }
    let selection = NamedSelection {
        name: Text::from(name.trim()),
        faces,
        cardinality,
        revision: source.revision(),
        last: pose(last),
    };
    Ok(support_op(slot, support, support.with(selection)))
}

pub fn revise(doc: &Document, slot: SlotId, edit: SourceEdit) -> Result<DocOp, &'static str> {
    let support = support_of(doc, slot)?;
    let source = replay(&support.edits);
    if source.stopped.is_some() {
        return Err(STOPPED);
    }
    apply(&source.mesh, edit).ok_or(NO_FACE)?;
    Ok(support_op(slot, support, support.edited(edit)))
}

pub fn repair(
    doc: &Document,
    slot: SlotId,
    name: &str,
    faces: &[u32],
) -> Result<DocOp, &'static str> {
    let support = support_of(doc, slot)?;
    let held = support.named(name).ok_or(NO_SELECTION)?;
    let source = replay(&support.edits);
    let mut faces = faces.to_vec();
    faces.sort_unstable();
    faces.dedup();
    if faces.iter().any(|f| source.mesh.face(*f).is_none()) {
        return Err(NO_FACE);
    }
    if held.cardinality == Cardinality::One && faces.len() != 1 {
        return Err(ONE_FACE);
    }
    let last = centroid(&source.mesh, faces.iter().copied()).ok_or(NO_FACE)?;
    let selection = NamedSelection {
        faces,
        revision: source.revision(),
        last: pose(last),
        ..held.clone()
    };
    Ok(support_op(slot, support, support.with(selection)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Panels {
    pub definition: RevisionId,
    pub a: SlotId,
    pub b: SlotId,
}

pub const UPPER_BAND: &str = "Upper band";
pub const BACK_FACE: &str = "Back face";

fn typed(mantissa: i128, scale: u8) -> Coordinate {
    Coordinate::typed(Decimal { mantissa, scale })
}

pub fn panels() -> (Document, Panels) {
    let mut doc = Document::new();
    let definition = RevisionId::generate();
    doc.definitions.insert(
        definition,
        Definition {
            part: ObjectId::generate(),
            name: Text::from("Panel"),
            kind: DefinitionKind::Part,
            source: None,
            requires: Vec::new(),
            local_only: false,
            slots: BTreeMap::new(),
        },
    );
    let base = panel();
    let named = |name: &str, faces: Vec<u32>, cardinality: Cardinality| NamedSelection {
        name: Text::from(name),
        last: pose(centroid(&base, faces.iter().copied()).unwrap_or([0.0; 3])),
        faces,
        cardinality,
        revision: 0,
    };
    let place = |x: Coordinate, selection: NamedSelection| Placement {
        support: Some(Support {
            edits: Vec::new(),
            named: vec![selection],
        }),
        ..Placement::new(definition, Pose::at([x, typed(1, 0), typed(-2, 0)]))
    };
    let (a, b) = (SlotId::generate(), SlotId::generate());
    doc.placements.insert(
        a,
        place(
            typed(0, 0),
            named(UPPER_BAND, (6..12).collect(), Cardinality::Many),
        ),
    );
    doc.placements.insert(
        b,
        place(typed(15, 1), named(BACK_FACE, vec![4], Cardinality::One)),
    );
    (doc, Panels { definition, a, b })
}

#[cfg(test)]
mod tests;
