//! Counts and mesh-measured quantities (stage 030a, CNT.T01, D11.7 step one): how many of each
//! definition a selection contains, and the area and volume of closed meshes, as memoised queries
//! of the incremental engine.
//!
//! - **Counts are multiplicity over the definition graph.** A definition's [`Tally`] is its
//!   slots' definitions, one each, plus each slot's own tally: the engine asks a definition's
//!   children before the definition itself, so the tallies are folded in a topological order of
//!   the (acyclic) composition graph. A nested definition is counted once per placement path,
//!   never twice, and a definition's tally is computed once however often it is placed.
//! - **Unknowns stay unknown.** A definition whose contents the engine was not given counts as
//!   "at least" ([`Count::AtLeast`]), and the quantities above it are [`Missing::Incomplete`].
//! - **Measures come from meshes and say so.** A closed, consistently oriented shell has an area
//!   and a volume; an open one has an area and no volume ([`Missing::OpenMesh`]). Both carry the
//!   error class [`ERROR_CLASS`].
//! - **Exact measures come from the kernel through the same rows** (stage 063, D11.7 step two,
//!   D10.9). A definition whose placements carry an exact history (stage 062's
//!   `Placement::shape`) is measured by the kernel [`Takeoff::sync_exact`] is given: its length,
//!   area and volume, with [`Provenance::Exact`] naming the history. A row with an exact measure
//!   reads no mesh. Placements of one definition that carry different histories make its measure
//!   [`Missing::Ambiguous`], and a history that does not evaluate makes it
//!   [`Missing::KernelFailed`]: the line stays listed with its exact count, and the table names
//!   what to repair ([`Repair`]), as does a picked placement no longer in the document.
//! - **Counts need no geometry.** The count queries never read a mesh, so unloading the scene's
//!   meshes marks none of them and the counts read the same ([`Takeoff::unload_meshes`]).
//! - **Bound to its inputs.** A [`Header`] names the recipe and the revision of what was
//!   counted: the digest of the selection's tally, the recipe and the exact histories of the
//!   lines it lists. Earlier takeoffs stay readable by revision ([`exact::Revisions`]).
//!
//! [`Takeoff`] feeds the engine from a model [`Document`] of the one store: each definition's
//! slots and the selected placements, by definition. The document keeps composition acyclic
//! (`DocError::Cycle`), which the tallies rely on.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use lince_scene::doc::finish::{Feature, Shape};
use lince_scene::doc::{DocError, Document, MAX_DEPTH};
use lince_scene::ids::{RevisionId, SlotId};

use crate::digest::{Content, ContentHasher, Digest};
use crate::mesh::Mesh;
use crate::query::{Cx, Engine, Entry, Rules, Stats};

pub mod exact;

/// A definition as the engine sees it: a row [`Takeoff`] interns its revision key to.
pub type Def = u32;

/// A selection's id.
pub type Sel = u32;

/// The unit of a count: each.
pub const COUNT_UNIT: &str = "ea";
/// The unit of a length.
pub const LENGTH_UNIT: &str = "m";
/// The unit of an area.
pub const AREA_UNIT: &str = "m²";
/// The unit of a volume.
pub const VOLUME_UNIT: &str = "m³";
/// The error class of a measure taken from a mesh (exact measures come with stage 063).
pub const ERROR_CLASS: &str = "mesh-measured";
/// The error class of a measure the kernel took from an exact history (stage 063).
pub const EXACT_CLASS: &str = "exact";

/// The domain the revision of a header is hashed in.
const REVISION_DOMAIN: &str = "lince-incremental 2026-12-05 takeoff revision";
/// The domain an exact history is hashed in.
const HISTORY_DOMAIN: &str = "lince-incremental 2026-12-05 exact history";
/// The most kernel results a takeoff keeps for histories it may meet again.
const KERNEL_CACHE: usize = 256;

/// One placement of a definition: in another definition's slot, or a selected placement.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Child {
    pub definition: Def,
    /// Its uniform scale, composed with the frames above it that scale it.
    pub scale: f64,
}

impl Content for Child {
    fn feed(&self, hasher: &mut ContentHasher) {
        hasher.u32(self.definition).f64(self.scale);
    }
}

/// Which definitions a takeoff lists.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Scope {
    /// Definitions that hold no slots: the parts.
    Parts,
    /// Every definition met, assemblies included.
    All,
}

/// How a selection is read: its name and which definitions it lists.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Recipe {
    pub name: String,
    pub scope: Scope,
}

impl Recipe {
    /// The parts of a selection, each counted.
    pub fn parts() -> Recipe {
        Recipe {
            name: "Parts".into(),
            scope: Scope::Parts,
        }
    }

    /// Every definition of a selection, assemblies too.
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

/// How often one definition occurs below another, and the factors its measures take there.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Multiplicity {
    pub count: u64,
    /// The sum over its occurrences of each one's scale: its length's factor.
    pub length_factor: f64,
    /// The sum over its occurrences of the square of each one's scale: its area's factor.
    pub area_factor: f64,
    /// The sum of the cube of each one's scale: its volume's factor.
    pub volume_factor: f64,
}

impl Multiplicity {
    /// One occurrence at `scale`.
    pub fn one(scale: f64) -> Multiplicity {
        Multiplicity {
            count: 1,
            length_factor: scale,
            area_factor: scale * scale,
            volume_factor: scale * scale * scale,
        }
    }

    /// These occurrences inside a placement at `scale`.
    fn scaled(&self, scale: f64) -> Multiplicity {
        Multiplicity {
            count: self.count,
            length_factor: self.length_factor * scale,
            area_factor: self.area_factor * scale * scale,
            volume_factor: self.volume_factor * scale * scale * scale,
        }
    }

    /// Both together; `None` when the count passes `u64`.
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

/// The occurrences of every definition below a definition or in a selection.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Tally {
    /// By definition, ascending.
    pub counts: BTreeMap<Def, Multiplicity>,
    /// Definitions met whose contents are not known: whatever they hold is not counted.
    pub unknown: BTreeSet<Def>,
    /// A count passed `u64`: the counts are lower bounds.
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

    /// Adds one occurrence of `child` and, inside it, what `inner` (its definition's tally)
    /// holds.
    fn absorb(&mut self, child: &Child, inner: &Tally) {
        self.add(child.definition, Multiplicity::one(child.scale));
        for (definition, multiplicity) in &inner.counts {
            self.add(*definition, multiplicity.scaled(child.scale));
        }
        self.unknown.extend(inner.unknown.iter().copied());
        self.overflow |= inner.overflow;
    }

    /// Whether every count is exact.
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

/// What a mesh measures.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Measured {
    /// No mesh is loaded for the definition.
    Unloaded,
    /// The mesh is not well formed: an index out of range, a degenerate triangle, a coordinate
    /// that is not finite, or an edge shared by more than two triangles.
    Invalid,
    /// Its area, and its volume when it is a closed, consistently oriented shell.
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

/// The area and volume of `mesh`. A shell is closed and oriented when every directed edge of
/// its triangles is met exactly once and its reverse exactly once; its volume is then the
/// divergence sum, by magnitude (an inward-facing shell measures the same). Triangles that
/// disagree on orientation, or a border, leave it with no volume; an edge shared by more than
/// two triangles makes it invalid.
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

/// A count: exact, or a lower bound when something below was not known.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Count {
    Exact(u64),
    AtLeast(u64),
}

impl Count {
    /// The number counted, exact or not.
    pub fn number(self) -> u64 {
        match self {
            Count::Exact(n) | Count::AtLeast(n) => n,
        }
    }
}

/// Why a quantity is not known.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Missing {
    /// The definition's mesh is not loaded.
    MeshUnloaded,
    /// The mesh is open: it bounds no volume.
    OpenMesh,
    /// The mesh is not well formed.
    InvalidMesh,
    /// The count is not exact, so neither is any total.
    Incomplete,
    /// A mesh gives no exact length: only an exact history does (stage 063).
    NotExact,
    /// The definition's placements carry different exact histories: which one its line measures
    /// is ambiguous until they are repaired.
    Ambiguous,
    /// The definition's exact history does not evaluate.
    KernelFailed,
}

/// A measured total, or why it is unknown.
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

/// Where a line's measures come from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Provenance {
    /// Nothing measured them: they are unknown.
    Unmeasured,
    /// A mesh ([`ERROR_CLASS`]).
    Mesh,
    /// The kernel, from the exact history with this digest ([`EXACT_CLASS`]).
    Exact(Digest),
}

impl Provenance {
    /// Its error class: the measure's kind, or none.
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

/// One definition's line of a takeoff: how many, and their total length, area and volume.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Row {
    pub definition: Def,
    pub count: Count,
    /// The sum of each occurrence's overall length (along its x), from an exact history only.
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

/// What a takeoff lists and what it is bound to.
#[derive(Clone, PartialEq, Debug)]
pub struct Header {
    /// The digest of the selection's tally, the recipe and the exact histories of the lines.
    pub revision: Digest,
    pub recipe: Recipe,
    /// The definitions listed, ascending.
    pub rows: Vec<Def>,
    /// Definitions met whose contents are not known.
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

/// What the kernel measures of one exact part (stage 063), in its frame units: its overall size
/// (length along x, width along y, height along z) and the exact area of its faces and its
/// volume.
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

/// What the kernel made of a definition's exact history.
#[derive(Clone, PartialEq, Debug)]
pub enum Exact {
    /// The history (by its digest) evaluated to this solid.
    Solid { history: Digest, solid: ExactSolid },
    /// The history did not evaluate: the kernel's reason.
    Failed { history: Digest, why: String },
    /// The definition's placements carry these different histories.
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

/// The digest of an exact history's features: equal histories measure the same, so the kernel
/// is asked once for each. Anchors do not change a measure and are left out.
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

/// What a takeoff's selection needs repaired before every line it lists can be measured. The
/// lines stay listed meanwhile, with their counts.
#[derive(Clone, PartialEq, Debug)]
pub enum Repair {
    /// A picked placement no longer in the document: nothing of it is counted.
    Gone(SlotId),
    /// A definition whose placements carry different exact histories.
    Ambiguous {
        definition: RevisionId,
        placements: Vec<SlotId>,
    },
    /// A definition whose exact history does not evaluate.
    Failed { definition: RevisionId, why: String },
}

/// The kernel a takeoff measures exact histories with: the solid, or why the history does not
/// evaluate (stage 062's adapter is `lince_world::exact_finish::evaluate`).
pub type Kernel<'a> = &'a dyn Fn(&Shape) -> Result<ExactSolid, String>;

/// An input of the counts.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Field {
    /// A definition's slots, each by the definition it places: [`Value::Children`]. Absent: its
    /// contents are not known.
    Slots(Def),
    /// The placements a selection holds: [`Value::Children`].
    Selection(Sel),
    /// How a selection is read: [`Value::Recipe`].
    Recipe(Sel),
    /// A definition's mesh: [`Value::Mesh`]. Absent: not loaded.
    Mesh(Def),
    /// What the kernel made of a definition's exact history: [`Value::Exact`]. Absent: it has
    /// none, or no kernel was given.
    Exact(Def),
}

/// A value of an input or a query.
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

/// The count queries.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Query {
    /// What a definition holds below it.
    Tally(Def),
    /// What a selection holds.
    Selected(Sel),
    /// What a definition's mesh measures.
    Measure(Def),
    /// What a selection's takeoff lists and its revision.
    Header(Sel),
    /// One definition's line of a selection's takeoff.
    Row(Sel, Def),
}

impl Query {
    /// Whether the query is a count: one that reads no mesh.
    pub fn is_count(self) -> bool {
        matches!(
            self,
            Query::Tally(_) | Query::Selected(_) | Query::Header(_)
        )
    }
}

/// How the count queries are computed.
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

    /// The tally of `children`, each with its definition's own tally inside it.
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
                // An exact history wins over a mesh, and a row that has one reads no mesh.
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

/// Which placements of a document a takeoff counts.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Pick {
    /// Every placement.
    Everything,
    /// These placements; one no longer in the document counts nothing and is named for repair
    /// ([`Repair::Gone`]).
    Placements(BTreeSet<SlotId>),
}

/// A takeoff read: the header and each listed definition's line, by revision key.
#[derive(Clone, PartialEq, Debug)]
pub struct Table {
    pub revision: Digest,
    pub recipe: Recipe,
    pub rows: Vec<(RevisionId, Row)>,
    /// Definitions whose contents were not known.
    pub unknown: Vec<RevisionId>,
    /// What the selection needs repaired: the lines stay listed meanwhile.
    pub repair: Vec<Repair>,
}

/// The selection a [`Takeoff`] reads.
const SELECTION: Sel = 0;

/// Counts and measures over a model document: the incremental engine fed with the document's
/// definitions and one selection of its placements.
pub struct Takeoff {
    engine: Engine<CountRules>,
    keys: Vec<RevisionId>,
    rows: HashMap<RevisionId, Def>,
    /// The definitions whose slots were set at the last sync.
    fed: BTreeSet<Def>,
    /// The definitions with a mesh loaded.
    meshes: BTreeSet<Def>,
    /// The definitions whose exact measure was set at the last sync.
    exact: BTreeSet<Def>,
    /// What the kernel made of each history met, by its digest.
    kernel_results: HashMap<Digest, Result<ExactSolid, String>>,
    /// How many times the kernel was asked since the last [`Takeoff::take_kernel_calls`].
    kernel_calls: u64,
    /// What the last sync found to repair.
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
    /// An empty takeoff read with `recipe`.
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

    /// The engine's row for a definition key, interned on first sight.
    fn row(&mut self, key: RevisionId) -> Def {
        if let Some(row) = self.rows.get(&key) {
            return *row;
        }
        let row = Def::try_from(self.keys.len()).unwrap_or(Def::MAX);
        self.keys.push(key);
        self.rows.insert(key, row);
        row
    }

    /// The definition key of an engine row.
    pub fn key(&self, definition: Def) -> Option<RevisionId> {
        self.keys.get(definition as usize).copied()
    }

    /// Brings the inputs to `doc`: every definition's slots and the picked placements. A value
    /// equal to the one set before marks nothing, so only what an edit touched recomputes.
    /// Refuses a document that does not validate (a cycle would never finish counting). Exact
    /// histories are not measured: see [`Takeoff::sync_exact`].
    pub fn sync(&mut self, doc: &Document, pick: &Pick) -> Result<(), DocError> {
        self.bring(doc, pick, None)
    }

    /// [`Takeoff::sync`], and each definition whose placements carry an exact history measured
    /// by `kernel`. The kernel is asked once for each history it has not met: adding a placement
    /// of a history already measured asks it nothing.
    pub fn sync_exact(
        &mut self,
        doc: &Document,
        pick: &Pick,
        kernel: Kernel<'_>,
    ) -> Result<(), DocError> {
        self.bring(doc, pick, Some(kernel))
    }

    /// What the kernel makes of `shape`, asked only for a history not met before.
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

    /// Sets each definition's exact measure from the histories its placements carry, and
    /// notes what needs repair.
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

    /// How many times the kernel was asked since the last call.
    pub fn take_kernel_calls(&mut self) -> u64 {
        std::mem::take(&mut self.kernel_calls)
    }

    /// Reads the selection with another recipe.
    pub fn set_recipe(&mut self, recipe: Recipe) {
        self.engine
            .set(Field::Recipe(SELECTION), Value::Recipe(recipe));
    }

    /// Loads a definition's mesh.
    pub fn load_mesh(&mut self, key: RevisionId, mesh: Mesh) {
        let row = self.row(key);
        self.engine
            .set(Field::Mesh(row), Value::Mesh(Arc::new(mesh)));
        self.meshes.insert(row);
    }

    /// Unloads every mesh: counts are untouched, measures become unknown.
    pub fn unload_meshes(&mut self) {
        for row in std::mem::take(&mut self.meshes) {
            self.engine.remove(Field::Mesh(row));
        }
    }

    /// Whether any mesh is loaded.
    pub fn meshes_loaded(&self) -> bool {
        !self.meshes.is_empty()
    }

    /// The takeoff: its header, then each listed definition's line.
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

    /// The count of one definition in the selection.
    pub fn count(&mut self, key: RevisionId) -> Count {
        let row = self.row(key);
        match self.engine.get(&CountRules, Query::Row(SELECTION, row)) {
            Value::Row(row) => row.count,
            _ => Count::AtLeast(0),
        }
    }

    /// Whether `query` has a memo that is up to date.
    pub fn is_current(&self, query: Query) -> bool {
        self.engine.state(query) == Some(false)
    }

    /// The queries that ran, were reused or recalled since the last call.
    pub fn take_log(&mut self) -> Vec<Entry<Query>> {
        self.engine.take_log()
    }

    pub fn take_stats(&mut self) -> Stats {
        self.engine.take_stats()
    }

    /// The engine's row for a key it has seen.
    pub fn definition(&self, key: RevisionId) -> Option<Def> {
        self.rows.get(&key).copied()
    }
}

/// Fixture B49: a room with a lamp housing placed once, a module of two housings placed twice
/// and a shade placed once; the housing's mesh is a closed half-metre cube (1.5 m², 0.125 m³),
/// the shade's the same cube without its top (1.25 m², no volume).
#[derive(Clone, Debug)]
pub struct LampRoom {
    pub doc: Document,
    pub housing: RevisionId,
    pub module: RevisionId,
    pub shade: RevisionId,
    /// The housing placed directly in the room.
    pub lone_housing: SlotId,
    /// The module's two placements.
    pub modules: [SlotId; 2],
    pub housing_mesh: Mesh,
    pub shade_mesh: Mesh,
}

/// The half-metre cube's corners: corner `i` has x, y, z from bits 0, 1, 2 of `i`.
fn cube_positions() -> Vec<[f64; 3]> {
    (0u32..8)
        .map(|i| {
            let bit = |b: u32| if i & (1 << b) == 0 { 0.0 } else { 0.5 };
            [bit(0), bit(1), bit(2)]
        })
        .collect()
}

/// The cube's twelve triangles, facing out; the last two are its top.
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

/// The closed half-metre cube.
pub fn closed_cube() -> Mesh {
    Mesh::new(cube_positions(), CUBE.to_vec())
}

/// The half-metre cube without its top.
pub fn open_box() -> Mesh {
    Mesh::new(cube_positions(), CUBE[..10].to_vec())
}

/// Builds fixture B49.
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
