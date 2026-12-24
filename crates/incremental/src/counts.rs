use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use lince_scene::doc::finish::{Feature, Shape};
use lince_scene::doc::{DocError, Document, MAX_DEPTH};
use lince_scene::ids::{RevisionId, SlotId};

use crate::digest::{Content, ContentHasher, Digest};
use crate::mesh::Mesh;
use crate::query::{Cx, Engine, Entry, Rules, Stats};

pub mod exact;

pub type Def = u32;

pub type Sel = u32;

pub const COUNT_UNIT: &str = "ea";
pub const LENGTH_UNIT: &str = "m";
pub const AREA_UNIT: &str = "m²";
pub const VOLUME_UNIT: &str = "m³";
pub const ERROR_CLASS: &str = "mesh-measured";
pub const EXACT_CLASS: &str = "exact";

const REVISION_DOMAIN: &str = "lince-incremental 2026-12-05 takeoff revision";
const HISTORY_DOMAIN: &str = "lince-incremental 2026-12-05 exact history";
const KERNEL_CACHE: usize = 256;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Child {
    pub definition: Def,
    pub scale: f64,
}

impl Content for Child {
    fn feed(&self, hasher: &mut ContentHasher) {
        hasher.u32(self.definition).f64(self.scale);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Scope {
    Parts,
    All,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Recipe {
    pub name: String,
    pub scope: Scope,
}

impl Recipe {
    pub fn parts() -> Recipe {
        Recipe {
            name: "Parts".into(),
            scope: Scope::Parts,
        }
    }

    pub fn every_definition() -> Recipe {
        Recipe {
            name: "Every definition".into(),
            scope: Scope::All,
        }
    }
}

impl Content for Recipe {
    fn feed(&self, hasher: &mut ContentHasher) {
        hasher.str(&self.name).u8(match self.scope {
            Scope::Parts => 0,
            Scope::All => 1,
        });
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Multiplicity {
    pub count: u64,
    pub length_factor: f64,
    pub area_factor: f64,
    pub volume_factor: f64,
}

impl Multiplicity {
    pub fn one(scale: f64) -> Multiplicity {
        Multiplicity {
            count: 1,
            length_factor: scale,
            area_factor: scale * scale,
            volume_factor: scale * scale * scale,
        }
    }

    fn scaled(&self, scale: f64) -> Multiplicity {
        Multiplicity {
            count: self.count,
            length_factor: self.length_factor * scale,
            area_factor: self.area_factor * scale * scale,
            volume_factor: self.volume_factor * scale * scale * scale,
        }
    }

    fn plus(&self, other: &Multiplicity) -> Option<Multiplicity> {
        Some(Multiplicity {
            count: self.count.checked_add(other.count)?,
            length_factor: self.length_factor + other.length_factor,
            area_factor: self.area_factor + other.area_factor,
            volume_factor: self.volume_factor + other.volume_factor,
        })
    }
}

impl Content for Multiplicity {
    fn feed(&self, hasher: &mut ContentHasher) {
        hasher
            .u64(self.count)
            .f64(self.length_factor)
            .f64(self.area_factor)
            .f64(self.volume_factor);
    }
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Tally {
    pub counts: BTreeMap<Def, Multiplicity>,
    pub unknown: BTreeSet<Def>,
    pub overflow: bool,
}

impl Tally {
    fn add(&mut self, definition: Def, multiplicity: Multiplicity) {
        let entry = self.counts.entry(definition).or_default();
        match entry.plus(&multiplicity) {
            Some(sum) => *entry = sum,
            None => self.overflow = true,
        }
    }

    fn absorb(&mut self, child: &Child, inner: &Tally) {
        self.add(child.definition, Multiplicity::one(child.scale));
        for (definition, multiplicity) in &inner.counts {
            self.add(*definition, multiplicity.scaled(child.scale));
        }
        self.unknown.extend(inner.unknown.iter().copied());
        self.overflow |= inner.overflow;
    }

    pub fn complete(&self) -> bool {
        self.unknown.is_empty() && !self.overflow
    }
}

impl Content for Tally {
    fn feed(&self, hasher: &mut ContentHasher) {
        hasher.u64(self.counts.len() as u64);
        for (definition, multiplicity) in &self.counts {
            hasher.u32(*definition);
            multiplicity.feed(hasher);
        }
        hasher.u64(self.unknown.len() as u64);
        for definition in &self.unknown {
            hasher.u32(*definition);
        }
        hasher.u8(u8::from(self.overflow));
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Measured {
    Unloaded,
    Invalid,
    Shell { area: f64, volume: Option<f64> },
}

impl Content for Measured {
    fn feed(&self, hasher: &mut ContentHasher) {
        match self {
            Measured::Unloaded => {
                hasher.u8(0);
            }
            Measured::Invalid => {
                hasher.u8(1);
            }
            Measured::Shell { area, volume } => {
                hasher.u8(2).f64(*area);
                volume.feed(hasher);
            }
        }
    }
}

pub fn measure(mesh: &Mesh) -> Measured {
    if mesh.positions.iter().flatten().any(|c| !c.is_finite()) {
        return Measured::Invalid;
    }
    let mut edges: HashMap<(u32, u32), u32> = HashMap::new();
    let mut area = 0.0;
    let mut volume = 0.0;
    for triangle in &mesh.triangles {
        let [a, b, c] = *triangle;
        if a == b || b == c || a == c {
            return Measured::Invalid;
        }
        let point = |i: u32| mesh.positions.get(i as usize).copied();
        let (Some(p), Some(q), Some(r)) = (point(a), point(b), point(c)) else {
            return Measured::Invalid;
        };
        let u = sub(q, p);
        let v = sub(r, p);
        let n = cross(u, v);
        area += dot(n, n).sqrt() / 2.0;
        volume += dot(p, cross(q, r)) / 6.0;
        for edge in [(a, b), (b, c), (c, a)] {
            let seen = edges.entry(edge).or_insert(0);
            *seen = seen.saturating_add(1);
        }
    }
    let mut closed = !mesh.triangles.is_empty();
    for (&(a, b), &seen) in &edges {
        let back = edges.get(&(b, a)).copied().unwrap_or(0);
        if seen.saturating_add(back) > 2 {
            return Measured::Invalid;
        }
        if seen != 1 || back != 1 {
            closed = false;
        }
    }
    Measured::Shell {
        area,
        volume: closed.then_some(volume.abs()),
    }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Count {
    Exact(u64),
    AtLeast(u64),
}

impl Count {
    pub fn number(self) -> u64 {
        match self {
            Count::Exact(n) | Count::AtLeast(n) => n,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Missing {
    MeshUnloaded,
    OpenMesh,
    InvalidMesh,
    Incomplete,
    NotExact,
    Ambiguous,
    KernelFailed,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Quantity {
    Known(f64),
    Unknown(Missing),
}

impl Content for Quantity {
    fn feed(&self, hasher: &mut ContentHasher) {
        match self {
            Quantity::Known(value) => {
                hasher.u8(0).f64(*value);
            }
            Quantity::Unknown(missing) => {
                hasher.u8(1).u8(match missing {
                    Missing::MeshUnloaded => 0,
                    Missing::OpenMesh => 1,
                    Missing::InvalidMesh => 2,
                    Missing::Incomplete => 3,
                    Missing::NotExact => 4,
                    Missing::Ambiguous => 5,
                    Missing::KernelFailed => 6,
                });
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Provenance {
    Unmeasured,
    Mesh,
    Exact(Digest),
}

impl Provenance {
    pub fn class(self) -> Option<&'static str> {
        match self {
            Provenance::Unmeasured => None,
            Provenance::Mesh => Some(ERROR_CLASS),
            Provenance::Exact(_) => Some(EXACT_CLASS),
        }
    }
}

impl Content for Provenance {
    fn feed(&self, hasher: &mut ContentHasher) {
        match self {
            Provenance::Unmeasured => {
                hasher.u8(0);
            }
            Provenance::Mesh => {
                hasher.u8(1);
            }
            Provenance::Exact(history) => {
                hasher.u8(2).digest(history);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Row {
    pub definition: Def,
    pub count: Count,
    pub length: Quantity,
    pub area: Quantity,
    pub volume: Quantity,
    pub provenance: Provenance,
}

impl Content for Row {
    fn feed(&self, hasher: &mut ContentHasher) {
        hasher.u32(self.definition);
        match self.count {
            Count::Exact(n) => hasher.u8(0).u64(n),
            Count::AtLeast(n) => hasher.u8(1).u64(n),
        };
        self.length.feed(hasher);
        self.area.feed(hasher);
        self.volume.feed(hasher);
        self.provenance.feed(hasher);
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Header {
    pub revision: Digest,
    pub recipe: Recipe,
    pub rows: Vec<Def>,
    pub unknown: Vec<Def>,
}

impl Content for Header {
    fn feed(&self, hasher: &mut ContentHasher) {
        self.revision.feed(hasher);
        self.recipe.feed(hasher);
        self.rows.feed(hasher);
        self.unknown.feed(hasher);
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ExactSolid {
    pub size: [f64; 3],
    pub area: f64,
    pub volume: f64,
}

impl Content for ExactSolid {
    fn feed(&self, hasher: &mut ContentHasher) {
        self.size.feed(hasher);
        hasher.f64(self.area).f64(self.volume);
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Exact {
    Solid { history: Digest, solid: ExactSolid },
    Failed { history: Digest, why: String },
    Ambiguous(Vec<Digest>),
}

impl Content for Exact {
    fn feed(&self, hasher: &mut ContentHasher) {
        match self {
            Exact::Solid { history, solid } => {
                hasher.u8(0).digest(history);
                solid.feed(hasher);
            }
            Exact::Failed { history, why } => {
                hasher.u8(1).digest(history).str(why);
            }
            Exact::Ambiguous(histories) => {
                hasher.u8(2);
                histories.feed(hasher);
            }
        }
    }
}

pub fn history_digest(shape: &Shape) -> Digest {
    let mut hasher = ContentHasher::new(HISTORY_DOMAIN);
    hasher.u64(shape.features.len() as u64);
    for feature in &shape.features {
        hasher.str(feature.name());
        match *feature {
            Feature::Block { size } => size.feed(&mut hasher),
            Feature::Sweep { length } => {
                hasher.f64(length);
            }
            Feature::Fillet { radius } => {
                hasher.f64(radius);
            }
            Feature::Chamfer { distance } => {
                hasher.f64(distance);
            }
            Feature::Shell { thickness } => {
                hasher.f64(thickness);
            }
            Feature::Pattern {
                count,
                pitch,
                diameter,
            } => {
                hasher.u32(count).f64(pitch).f64(diameter);
            }
        }
    }
    hasher.finish()
}

#[derive(Clone, PartialEq, Debug)]
pub enum Repair {
    Gone(SlotId),
    Ambiguous {
        definition: RevisionId,
        placements: Vec<SlotId>,
    },
    Failed { definition: RevisionId, why: String },
}

pub type Kernel<'a> = &'a dyn Fn(&Shape) -> Result<ExactSolid, String>;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Field {
    Slots(Def),
    Selection(Sel),
    Recipe(Sel),
    Mesh(Def),
    Exact(Def),
}

#[derive(Clone, PartialEq, Debug)]
pub enum Value {
    Children(Vec<Child>),
    Recipe(Recipe),
    Mesh(Arc<Mesh>),
    Tally(Tally),
    Measured(Measured),
    Row(Row),
    Header(Header),
    Exact(Exact),
}

impl Content for Value {
    fn feed(&self, hasher: &mut ContentHasher) {
        match self {
            Value::Children(children) => {
                hasher.u8(0);
                children.feed(hasher);
            }
            Value::Recipe(recipe) => {
                hasher.u8(1);
                recipe.feed(hasher);
            }
            Value::Mesh(mesh) => {
                hasher.u8(2);
                mesh.positions.feed(hasher);
                mesh.triangles.feed(hasher);
            }
            Value::Tally(tally) => {
                hasher.u8(3);
                tally.feed(hasher);
            }
            Value::Measured(measured) => {
                hasher.u8(4);
                measured.feed(hasher);
            }
            Value::Row(row) => {
                hasher.u8(5);
                row.feed(hasher);
            }
            Value::Header(header) => {
                hasher.u8(6);
                header.feed(hasher);
            }
            Value::Exact(exact) => {
                hasher.u8(7);
                exact.feed(hasher);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Query {
    Tally(Def),
    Selected(Sel),
    Measure(Def),
    Header(Sel),
    Row(Sel, Def),
}

impl Query {
    pub fn is_count(self) -> bool {
        matches!(
            self,
            Query::Tally(_) | Query::Selected(_) | Query::Header(_)
        )
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CountRules;

impl CountRules {
    fn children(cx: &mut Cx<'_, CountRules>, field: Field) -> Option<Vec<Child>> {
        match cx.input(field) {
            Some(Value::Children(children)) => Some(children),
            _ => None,
        }
    }

    fn tally(value: Value) -> Tally {
        match value {
            Value::Tally(tally) => tally,
            _ => Tally::default(),
        }
    }

    fn fold(cx: &mut Cx<'_, CountRules>, children: &[Child]) -> Tally {
        let mut out = Tally::default();
        for child in children {
            let inner = CountRules::tally(cx.query(Query::Tally(child.definition)));
            out.absorb(child, &inner);
        }
        out
    }
}

impl Rules for CountRules {
    type Input = Field;
    type Query = Query;
    type Value = Value;

    fn compute(&self, query: Query, cx: &mut Cx<'_, CountRules>) -> Value {
        match query {
            Query::Tally(definition) => match CountRules::children(cx, Field::Slots(definition)) {
                Some(children) => Value::Tally(CountRules::fold(cx, &children)),
                None => Value::Tally(Tally {
                    unknown: BTreeSet::from([definition]),
                    ..Tally::default()
                }),
            },
            Query::Selected(sel) => {
                let children = CountRules::children(cx, Field::Selection(sel)).unwrap_or_default();
                Value::Tally(CountRules::fold(cx, &children))
            }
            Query::Measure(definition) => {
                Value::Measured(match cx.input(Field::Mesh(definition)) {
                    Some(Value::Mesh(mesh)) => measure(&mesh),
                    _ => Measured::Unloaded,
                })
            }
            Query::Header(sel) => {
                let recipe = match cx.input(Field::Recipe(sel)) {
                    Some(Value::Recipe(recipe)) => recipe,
                    _ => Recipe::parts(),
                };
                let tally = CountRules::tally(cx.query(Query::Selected(sel)));
                let mut rows = Vec::new();
                for (definition, multiplicity) in &tally.counts {
                    if multiplicity.count == 0 {
                        continue;
                    }
                    let listed = match recipe.scope {
                        Scope::All => true,
                        Scope::Parts => CountRules::children(cx, Field::Slots(*definition))
                            .is_some_and(|children| children.is_empty()),
                    };
                    if listed {
                        rows.push(*definition);
                    }
                }
                let mut hasher = ContentHasher::new(REVISION_DOMAIN);
                tally.feed(&mut hasher);
                recipe.feed(&mut hasher);
                for definition in &rows {
                    match cx.input(Field::Exact(*definition)) {
                        Some(Value::Exact(exact)) => {
                            hasher.u8(1);
                            exact.feed(&mut hasher);
                        }
                        _ => {
                            hasher.u8(0);
                        }
                    }
                }
                Value::Header(Header {
                    revision: hasher.finish(),
                    recipe,
                    rows,
                    unknown: tally.unknown.iter().copied().collect(),
                })
            }
            Query::Row(sel, definition) => {
                let tally = CountRules::tally(cx.query(Query::Selected(sel)));
                let multiplicity = tally.counts.get(&definition).copied().unwrap_or_default();
                let complete = tally.complete();
                let count = if complete {
                    Count::Exact(multiplicity.count)
                } else {
                    Count::AtLeast(multiplicity.count)
                };
                let unknown = Quantity::Unknown;
                let (length, area, volume, provenance) = match cx.input(Field::Exact(definition)) {
                    Some(Value::Exact(exact)) => match exact {
                        _ if !complete => (
                            unknown(Missing::Incomplete),
                            unknown(Missing::Incomplete),
                            unknown(Missing::Incomplete),
                            Provenance::Unmeasured,
                        ),
                        Exact::Solid { history, solid } => (
                            Quantity::Known(solid.size[0] * multiplicity.length_factor),
                            Quantity::Known(solid.area * multiplicity.area_factor),
                            Quantity::Known(solid.volume * multiplicity.volume_factor),
                            Provenance::Exact(history),
                        ),
                        Exact::Failed { .. } => (
                            unknown(Missing::KernelFailed),
                            unknown(Missing::KernelFailed),
                            unknown(Missing::KernelFailed),
                            Provenance::Unmeasured,
                        ),
                        Exact::Ambiguous(_) => (
                            unknown(Missing::Ambiguous),
                            unknown(Missing::Ambiguous),
                            unknown(Missing::Ambiguous),
                            Provenance::Unmeasured,
                        ),
                    },
                    _ => {
                        let measured = match cx.query(Query::Measure(definition)) {
                            Value::Measured(measured) => measured,
                            _ => Measured::Unloaded,
                        };
                        match measured {
                            _ if !complete => (
                                unknown(Missing::Incomplete),
                                unknown(Missing::Incomplete),
                                unknown(Missing::Incomplete),
                                Provenance::Unmeasured,
                            ),
                            Measured::Unloaded => (
                                unknown(Missing::MeshUnloaded),
                                unknown(Missing::MeshUnloaded),
                                unknown(Missing::MeshUnloaded),
                                Provenance::Unmeasured,
                            ),
                            Measured::Invalid => (
                                unknown(Missing::InvalidMesh),
                                unknown(Missing::InvalidMesh),
                                unknown(Missing::InvalidMesh),
                                Provenance::Unmeasured,
                            ),
                            Measured::Shell { area, volume } => (
                                unknown(Missing::NotExact),
                                Quantity::Known(area * multiplicity.area_factor),
                                match volume {
                                    Some(volume) => {
                                        Quantity::Known(volume * multiplicity.volume_factor)
                                    }
                                    None => unknown(Missing::OpenMesh),
                                },
                                Provenance::Mesh,
                            ),
                        }
                    }
                };
                Value::Row(Row {
                    definition,
                    count,
                    length,
                    area,
                    volume,
                    provenance,
                })
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Pick {
    Everything,
    Placements(BTreeSet<SlotId>),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Table {
    pub revision: Digest,
    pub recipe: Recipe,
    pub rows: Vec<(RevisionId, Row)>,
    pub unknown: Vec<RevisionId>,
    pub repair: Vec<Repair>,
}

const SELECTION: Sel = 0;

pub struct Takeoff {
    engine: Engine<CountRules>,
    keys: Vec<RevisionId>,
    rows: HashMap<RevisionId, Def>,
    fed: BTreeSet<Def>,
    meshes: BTreeSet<Def>,
    exact: BTreeSet<Def>,
    kernel_results: HashMap<Digest, Result<ExactSolid, String>>,
    kernel_calls: u64,
    repair: Vec<Repair>,
}

impl std::fmt::Debug for Takeoff {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Takeoff")
            .field("definitions", &self.keys.len())
            .field("meshes", &self.meshes.len())
            .field("exact", &self.exact.len())
            .finish()
    }
}

impl Takeoff {
    pub fn new(recipe: Recipe) -> Takeoff {
        let mut engine = Engine::new();
        engine.set(Field::Recipe(SELECTION), Value::Recipe(recipe));
        Takeoff {
            engine,
            keys: Vec::new(),
            rows: HashMap::new(),
            fed: BTreeSet::new(),
            meshes: BTreeSet::new(),
            exact: BTreeSet::new(),
            kernel_results: HashMap::new(),
            kernel_calls: 0,
            repair: Vec::new(),
        }
    }

    fn row(&mut self, key: RevisionId) -> Def {
        if let Some(row) = self.rows.get(&key) {
            return *row;
        }
        let row = Def::try_from(self.keys.len()).unwrap_or(Def::MAX);
        self.keys.push(key);
        self.rows.insert(key, row);
        row
    }

    pub fn key(&self, definition: Def) -> Option<RevisionId> {
        self.keys.get(definition as usize).copied()
    }

    pub fn sync(&mut self, doc: &Document, pick: &Pick) -> Result<(), DocError> {
        self.bring(doc, pick, None)
    }

    pub fn sync_exact(
        &mut self,
        doc: &Document,
        pick: &Pick,
        kernel: Kernel<'_>,
    ) -> Result<(), DocError> {
        self.bring(doc, pick, Some(kernel))
    }

    fn evaluate(
        &mut self,
        history: Digest,
        shape: &Shape,
        kernel: Kernel<'_>,
    ) -> Result<ExactSolid, String> {
        if let Some(known) = self.kernel_results.get(&history) {
            return known.clone();
        }
        self.kernel_calls = self.kernel_calls.saturating_add(1);
        let result = kernel(shape);
        if self.kernel_results.len() >= KERNEL_CACHE {
            self.kernel_results.clear();
        }
        self.kernel_results.insert(history, result.clone());
        result
    }

    fn bring_exact(&mut self, doc: &Document, kernel: Option<Kernel<'_>>) {
        let mut shaped: BTreeMap<RevisionId, Vec<(SlotId, &Shape)>> = BTreeMap::new();
        for (slot, placement) in &doc.placements {
            if let Some(shape) = &placement.shape {
                shaped
                    .entry(placement.definition)
                    .or_default()
                    .push((*slot, shape));
            }
        }
        let mut exact = BTreeSet::new();
        if let Some(kernel) = kernel {
            for (key, placements) in &shaped {
                let histories: BTreeSet<Digest> = placements
                    .iter()
                    .map(|(_, shape)| history_digest(shape))
                    .collect();
                let value = match (histories.len(), placements.first()) {
                    (1, Some((_, shape))) => {
                        let history = history_digest(shape);
                        match self.evaluate(history, shape, kernel) {
                            Ok(solid) => Exact::Solid { history, solid },
                            Err(why) => {
                                self.repair.push(Repair::Failed {
                                    definition: *key,
                                    why: why.clone(),
                                });
                                Exact::Failed { history, why }
                            }
                        }
                    }
                    _ => {
                        self.repair.push(Repair::Ambiguous {
                            definition: *key,
                            placements: placements.iter().map(|(slot, _)| *slot).collect(),
                        });
                        Exact::Ambiguous(histories.into_iter().collect())
                    }
                };
                let row = self.row(*key);
                self.engine.set(Field::Exact(row), Value::Exact(value));
                exact.insert(row);
            }
        }
        for gone in self.exact.difference(&exact) {
            self.engine.remove(Field::Exact(*gone));
        }
        self.exact = exact;
    }

    fn bring(
        &mut self,
        doc: &Document,
        pick: &Pick,
        kernel: Option<Kernel<'_>>,
    ) -> Result<(), DocError> {
        doc.validate()?;
        let mut fed = BTreeSet::new();
        for (key, definition) in &doc.definitions {
            let row = self.row(*key);
            let children: Vec<Child> = definition
                .slots
                .values()
                .map(|slot| Child {
                    definition: self.row(slot.definition),
                    scale: slot.pose.scale,
                })
                .collect();
            self.engine
                .set(Field::Slots(row), Value::Children(children));
            fed.insert(row);
        }
        for gone in self.fed.difference(&fed) {
            self.engine.remove(Field::Slots(*gone));
        }
        self.fed = fed;
        let mut selected = Vec::new();
        for (slot, placement) in &doc.placements {
            if let Pick::Placements(picked) = pick
                && !picked.contains(slot)
            {
                continue;
            }
            let mut scale = placement.pose.scale;
            let mut parent = placement.parent;
            for _ in 0..MAX_DEPTH {
                let Some(above) = parent.and_then(|p| doc.placements.get(&p)) else {
                    break;
                };
                scale *= above.pose.scale;
                parent = above.parent;
            }
            selected.push(Child {
                definition: self.row(placement.definition),
                scale,
            });
        }
        self.engine
            .set(Field::Selection(SELECTION), Value::Children(selected));
        self.repair.clear();
        if let Pick::Placements(picked) = pick {
            for slot in picked {
                if !doc.placements.contains_key(slot) {
                    self.repair.push(Repair::Gone(*slot));
                }
            }
        }
        self.bring_exact(doc, kernel);
        Ok(())
    }

    pub fn take_kernel_calls(&mut self) -> u64 {
        std::mem::take(&mut self.kernel_calls)
    }

    pub fn set_recipe(&mut self, recipe: Recipe) {
        self.engine
            .set(Field::Recipe(SELECTION), Value::Recipe(recipe));
    }

    pub fn load_mesh(&mut self, key: RevisionId, mesh: Mesh) {
        let row = self.row(key);
        self.engine
            .set(Field::Mesh(row), Value::Mesh(Arc::new(mesh)));
        self.meshes.insert(row);
    }

    pub fn unload_meshes(&mut self) {
        for row in std::mem::take(&mut self.meshes) {
            self.engine.remove(Field::Mesh(row));
        }
    }

    pub fn meshes_loaded(&self) -> bool {
        !self.meshes.is_empty()
    }

    pub fn table(&mut self) -> Table {
        let header = match self.engine.get(&CountRules, Query::Header(SELECTION)) {
            Value::Header(header) => header,
            _ => Header {
                revision: Digest([0; 32]),
                recipe: Recipe::parts(),
                rows: Vec::new(),
                unknown: Vec::new(),
            },
        };
        let mut rows = Vec::with_capacity(header.rows.len());
        for definition in &header.rows {
            if let (Value::Row(row), Some(key)) = (
                self.engine
                    .get(&CountRules, Query::Row(SELECTION, *definition)),
                self.key(*definition),
            ) {
                rows.push((key, row));
            }
        }
        Table {
            revision: header.revision,
            recipe: header.recipe,
            rows,
            unknown: header
                .unknown
                .iter()
                .filter_map(|definition| self.key(*definition))
                .collect(),
            repair: self.repair.clone(),
        }
    }

    pub fn count(&mut self, key: RevisionId) -> Count {
        let row = self.row(key);
        match self.engine.get(&CountRules, Query::Row(SELECTION, row)) {
            Value::Row(row) => row.count,
            _ => Count::AtLeast(0),
        }
    }

    pub fn is_current(&self, query: Query) -> bool {
        self.engine.state(query) == Some(false)
    }

    pub fn take_log(&mut self) -> Vec<Entry<Query>> {
        self.engine.take_log()
    }

    pub fn take_stats(&mut self) -> Stats {
        self.engine.take_stats()
    }

    pub fn definition(&self, key: RevisionId) -> Option<Def> {
        self.rows.get(&key).copied()
    }
}

#[derive(Clone, Debug)]
pub struct LampRoom {
    pub doc: Document,
    pub housing: RevisionId,
    pub module: RevisionId,
    pub shade: RevisionId,
    pub lone_housing: SlotId,
    pub modules: [SlotId; 2],
    pub housing_mesh: Mesh,
    pub shade_mesh: Mesh,
}

fn cube_positions() -> Vec<[f64; 3]> {
    (0u32..8)
        .map(|i| {
            let bit = |b: u32| if i & (1 << b) == 0 { 0.0 } else { 0.5 };
            [bit(0), bit(1), bit(2)]
        })
        .collect()
}

const CUBE: [[u32; 3]; 12] = [
    [0, 2, 1],
    [1, 2, 3],
    [0, 1, 4],
    [1, 5, 4],
    [2, 6, 3],
    [3, 6, 7],
    [0, 4, 2],
    [2, 4, 6],
    [1, 3, 5],
    [3, 7, 5],
    [4, 5, 6],
    [5, 7, 6],
];

pub fn closed_cube() -> Mesh {
    Mesh::new(cube_positions(), CUBE.to_vec())
}

pub fn open_box() -> Mesh {
    Mesh::new(cube_positions(), CUBE[..10].to_vec())
}

pub fn lamp_room() -> LampRoom {
    use lince_scene::doc::{Definition, DefinitionKind, Placement, Pose, Slot};
    use lince_scene::ids::ObjectId;

    let part = |name: &str, slots: BTreeMap<SlotId, Slot>| Definition {
        part: ObjectId::generate(),
        name: name.into(),
        kind: DefinitionKind::Part,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots,
    };
    let mut doc = Document::new();
    let housing = RevisionId::generate();
    let shade = RevisionId::generate();
    let module = RevisionId::generate();
    doc.definitions
        .insert(housing, part("Lamp housing", BTreeMap::new()));
    doc.definitions
        .insert(shade, part("Lamp shade", BTreeMap::new()));
    let slots = (0..2)
        .map(|_| {
            (
                SlotId::generate(),
                Slot {
                    definition: housing,
                    pose: Pose::IDENTITY,
                    parent: None,
                },
            )
        })
        .collect();
    doc.definitions.insert(module, part("Lamp module", slots));
    let lone_housing = SlotId::generate();
    doc.placements
        .insert(lone_housing, Placement::new(housing, Pose::IDENTITY));
    let modules = [SlotId::generate(), SlotId::generate()];
    for slot in modules {
        doc.placements
            .insert(slot, Placement::new(module, Pose::IDENTITY));
    }
    doc.placements
        .insert(SlotId::generate(), Placement::new(shade, Pose::IDENTITY));
    LampRoom {
        doc,
        housing,
        module,
        shade,
        lone_housing,
        modules,
        housing_mesh: closed_cube(),
        shade_mesh: open_box(),
    }
}

#[cfg(test)]
mod tests;
