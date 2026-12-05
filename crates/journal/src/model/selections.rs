//! Named selections resolved through the incremental engine (stage 013; D04.3, M4.R1, M4.R3,
//! 04.T01, 04.T04, R0147 to R0149).
//!
//! A placement's support (`lince_scene::doc::Support`) keeps its source as edits over a base
//! panel ([`panel`]). Replaying them ([`replay`]) gives the mesh as it stands, with stable face
//! ids, and the map each edit's operator returned (`lince_incremental::mesh`): a reorder keeps
//! every id, a split gives the face's pieces new ids. A named selection holds stable ids at the
//! revision it last resolved at; resolving it ([`resolve`]) follows the maps composed from that
//! revision, and the correspondence of each face is the change the map's shape says, with no
//! nearest-face guess:
//!
//! - unchanged, modified or merged faces follow their image;
//! - a split face is followed into every piece by a selector of any number of faces, and leaves
//!   a one-face selector **unresolved**: which piece is the face cannot be said;
//! - a removed, ambiguous or absent face leaves the selection unresolved.
//!
//! An unresolved selection is never remapped silently: the stored record keeps its faces and
//! its last pose, and the resolution offers the candidates nearest that pose first. Repair is an
//! explicit edit ([`repair`]).
//!
//! **Only affected selections recompute** (M4.R1): [`Selections`] keeps an engine whose inputs
//! are each support's source edits and each named selection's record, fed from the store's
//! change sets ([`Selections::follow`]). Resolving a selection reads its record and its
//! support's replayed source, so a source edit marks that source and the selections on it, and
//! nothing else; a resolution whose value did not change stops there.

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

/// The base panel's cells across and up.
const COLUMNS: u32 = 3;
const ROWS: u32 = 2;
/// A cell's side, in metres.
const CELL: f64 = 0.4;

/// Said when a placement has no support.
pub const NO_SUPPORT: &str = "This placement has no source to select on.";
/// Said when a pick names no triangle of the source as it stands.
pub const NO_TRIANGLE: &str = "No triangle has that index in the source as it stands.";
/// Said when a support has no named selection of that name.
pub const NO_SELECTION: &str = "No named selection has that name here.";
/// Said when a face id names no face of the source as it stands.
pub const NO_FACE: &str = "The source has no face with that id now.";
/// Said when a one-face selection is repaired onto several faces.
pub const ONE_FACE: &str = "A one-face selection is repaired onto exactly one face.";
/// Said when a source's stored edits do not replay.
pub const STOPPED: &str = "The source's stored edits do not replay; it takes no further edit.";

/// The base every support's source starts from: a flat panel 1.2 m wide and 0.8 m high in the
/// XY plane of the support's frame, centred on its origin and facing +Z, cut into 3 × 2 cells
/// of two triangles each. Its 12 faces have the stable ids 0 to 11, cell by cell from the
/// bottom left, row by row.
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

/// Applies one source edit with its operator: the new mesh and the map from its old faces to
/// its new ones. `None` when the edit names a face the mesh lacks.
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

/// A support's source as it stands, with the map of every edit it replayed.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub mesh: Mesh,
    /// `maps[k]` takes the faces of revision `k` to those of revision `k + 1`.
    pub maps: Vec<ElementMap>,
    /// The edits replayed, in order.
    pub edits: Vec<SourceEdit>,
    /// The first stored edit that did not replay, if one did not: nothing after it applies.
    pub stopped: Option<SourceEdit>,
}

impl Source {
    /// The revision replayed: how many edits applied.
    pub fn revision(&self) -> u32 {
        u32::try_from(self.maps.len()).unwrap_or(u32::MAX)
    }

    /// Where the face with stable id `face` is in the buffers now: a triangle index, which a
    /// reorder changes and the id does not.
    pub fn triangle(&self, face: u32) -> Option<usize> {
        self.mesh.face(face)
    }

    /// How many faces the source has now.
    pub fn faces(&self) -> usize {
        self.mesh.triangles.len()
    }
}

/// Replays `edits` over the base panel.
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

/// The centroid of the corners of `faces`, in the support's frame; `None` when one is not in
/// the mesh or there are none.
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

/// A point of the support's frame as a pose that only translates.
fn pose(point: [f64; 3]) -> Pose {
    Pose::at(point.map(Coordinate::binary))
}

/// Why a selection needs repair.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Why {
    /// The source has no such face at the selection's revision.
    Absent,
    /// The face was removed.
    Removed,
    /// The face split, and a one-face selector cannot choose among its pieces.
    SplitForOne,
    /// The operator could not say which face succeeds it.
    Ambiguous,
    /// The selection resolved at a revision the source has not replayed.
    Newer,
    /// The selection's placement has no source.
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

    /// What it says, after "needs repair: ".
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

/// What a named selection resolves to at its source's current revision.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// Its faces now, by stable id: a bitmap.
    Resolved(Bitmap),
    /// It needs repair. Its record keeps its faces and last pose; `candidates` are the faces
    /// that might succeed `face`, nearest the last pose first: offered, never taken.
    Unresolved {
        face: u32,
        why: Why,
        candidates: Vec<u32>,
    },
}

/// A named selection's resolution: its state, and what happened to each face it held.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolution {
    pub state: State,
    /// Each stored face and its change through the composed map (`None`: absent).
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

    /// Its faces now, when it resolved.
    pub fn resolved(&self) -> Option<&Bitmap> {
        match &self.state {
            State::Resolved(faces) => Some(faces),
            State::Unresolved { .. } => None,
        }
    }

    /// The faces offered for repair, nearest the last pose first.
    pub fn candidates(&self) -> &[u32] {
        match &self.state {
            State::Resolved(_) => &[],
            State::Unresolved { candidates, .. } => candidates,
        }
    }
}

/// The name of a change, as the inspector shows it.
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

/// Resolves `selection` against `source`: through the maps composed from the revision it last
/// resolved at to the source's current one.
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
            let distance = |id: u32| {
                centroid(&source.mesh, [id]).map_or(f64::INFINITY, |c| squared(c, last))
            };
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

/// The engine's inputs: a support's source edits, and a named selection's record by its
/// interned id.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Input {
    Source(SlotId),
    Named(u32),
}

/// The engine's queries: a support's replayed source, and a named selection's resolution.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Query {
    Source(SlotId),
    Resolve(u32),
}

/// A value of an input or a query.
#[derive(Clone, Debug)]
pub enum Value {
    Absent,
    Edits(Vec<SourceEdit>),
    /// A named selection's record and the support it is on.
    Named(SlotId, NamedSelection),
    Source(Arc<Source>),
    Resolution(Resolution),
}

/// Bytes with their length first, so two never run into each other.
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
                blob(hasher, &encode(selection));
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

/// How the queries are computed.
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

/// The named selections of one document, resolved through the incremental engine.
#[derive(Default)]
pub struct Selections {
    engine: Engine<SupportRules>,
    rules: SupportRules,
    /// Interned named selections: a support and a name, never reused.
    ids: HashMap<(SlotId, Text), u32>,
    names: Vec<(SlotId, Text)>,
    /// The named selections each support holds now, in name order.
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

    /// Brings the inputs of the supports at `slots` up to date with `doc`. An input set to the
    /// value it had marks nothing.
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
                self.engine
                    .set(Input::Named(id), Value::Named(slot, selection.clone()));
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

    /// Brings every support of `doc` up to date, and forgets those it no longer has.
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

    /// Follows one of the store's change sets: the supports it wrote.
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

    /// The resolution of the named selection `name` on the support at `slot`.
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

    /// Every named selection's resolution, support by support, in name order.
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

    /// The support at `slot`'s source as it stands.
    pub fn source(&mut self, slot: SlotId) -> Option<Arc<Source>> {
        if !self.held.contains_key(&slot) {
            return None;
        }
        match self.engine.get(&self.rules, Query::Source(slot)) {
            Value::Source(source) => Some(source),
            _ => None,
        }
    }

    /// The support and name of the interned named selection `id`.
    pub fn named(&self, id: u32) -> Option<&(SlotId, Text)> {
        self.names.get(usize::try_from(id).ok()?)
    }

    /// The queries that ran, were reused or were recalled since the last call, in order.
    pub fn take_log(&mut self) -> Vec<Entry<Query>> {
        self.engine.take_log()
    }

    pub fn take_stats(&mut self) -> Stats {
        self.engine.take_stats()
    }
}

/// What an outcome says in a "what recomputed" line.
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

/// The edit that names the faces at `triangles` of the support at `slot` (triangle indices into
/// the buffers as they stand, as a pick gives them) `name`: the faces are kept by stable id,
/// with the current revision and their centroid as the last pose. It replaces a selection of
/// that name.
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

/// The edit that applies `edit` to the source of the support at `slot`, after checking that it
/// replays.
pub fn revise(doc: &Document, slot: SlotId, edit: SourceEdit) -> Result<DocOp, &'static str> {
    let support = support_of(doc, slot)?;
    let source = replay(&support.edits);
    if source.stopped.is_some() {
        return Err(STOPPED);
    }
    apply(&source.mesh, edit).ok_or(NO_FACE)?;
    Ok(support_op(slot, support, support.edited(edit)))
}

/// The edit that repairs the named selection `name` on the support at `slot` onto `faces`
/// (stable ids of the source as it stands), chosen explicitly: it resolves at the current
/// revision, with their centroid as its last pose.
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

/// The panels fixture's ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Panels {
    pub definition: RevisionId,
    /// Panel A: its source holds "Upper band", the six faces of its top row.
    pub a: SlotId,
    /// Panel B: its source holds "Back face", one face.
    pub b: SlotId,
}

/// The name of panel A's band of faces.
pub const UPPER_BAND: &str = "Upper band";
/// The name of panel B's one face.
pub const BACK_FACE: &str = "Back face";

fn typed(mantissa: i128, scale: u8) -> Coordinate {
    Coordinate::typed(Decimal { mantissa, scale })
}

/// Two placements of a panel part, each with a support at the base revision: panel A at
/// (0, 1, −2) with "Upper band" (faces 6 to 11, any number), panel B at (1.5, 1, −2) with "Back
/// face" (face 4, one face).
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
    (
        doc,
        Panels {
            definition,
            a,
            b,
        },
    )
}

#[cfg(test)]
mod tests;
