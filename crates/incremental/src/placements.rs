//! The first queries over a scene of placements (INC.T01): the bounds of an occurrence in its
//! frame, the effective value of an overridden field and the resolution of a named selection,
//! with the scene's bounds and count above them.
//!
//! The inputs are the store's versioned fields as this crate sees them: an occurrence's pose and
//! definition, a definition's extent and defaults, an occurrence's overrides, and the occurrences
//! of each chunk of the snapshot (M1.R6). Occurrences are addressed by a 32-bit stable element
//! id; the store's `Pid` maps to it through its intern table (M2.R3).
//!
//! Scene-wide answers fold per-chunk answers, so moving one occurrence runs its bounds, its
//! chunk's bounds and the scene's bounds: [`EDIT_RUN_BOUND`] queries, whatever the scene's size.

use crate::bitmap::Bitmap;
use crate::digest::{Content, ContentHasher};
use crate::query::{Cx, Rules};

/// A stable element id: an occurrence here.
pub type Elem = u32;

/// The most queries a pose edit runs: the occurrence's bounds, its chunk's, the scene's.
pub const EDIT_RUN_BOUND: u64 = 3;

/// A rigid pose with a uniform scale, relative to the occurrence's frame parent (M2.R6).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pose {
    pub translation: [f64; 3],
    /// A unit quaternion, `[x, y, z, w]`.
    pub rotation: [f64; 4],
    pub scale: f64,
}

impl Pose {
    pub fn at(translation: [f64; 3]) -> Pose {
        Pose {
            translation,
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: 1.0,
        }
    }

    /// The rotation as a matrix, rows first.
    fn matrix(&self) -> [[f64; 3]; 3] {
        let [x, y, z, w] = self.rotation;
        [
            [
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y - z * w),
                2.0 * (x * z + y * w),
            ],
            [
                2.0 * (x * y + z * w),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z - x * w),
            ],
            [
                2.0 * (x * z - y * w),
                2.0 * (y * z + x * w),
                1.0 - 2.0 * (x * x + y * y),
            ],
        ]
    }
}

impl Content for Pose {
    fn feed(&self, hasher: &mut ContentHasher) {
        self.translation.feed(hasher);
        self.rotation.feed(hasher);
        self.scale.feed(hasher);
    }
}

/// An axis-aligned box in a frame. The empty box has `min` above `max`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Aabb {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl Aabb {
    pub const EMPTY: Aabb = Aabb {
        min: [f64::INFINITY; 3],
        max: [f64::NEG_INFINITY; 3],
    };

    pub fn is_empty(&self) -> bool {
        (0..3).any(|i| self.min[i] > self.max[i])
    }

    pub fn union(&self, other: &Aabb) -> Aabb {
        Aabb {
            min: std::array::from_fn(|i| self.min[i].min(other.min[i])),
            max: std::array::from_fn(|i| self.max[i].max(other.max[i])),
        }
    }

    /// The box of a definition's local box of half extents `half`, centred on its origin, placed
    /// by `pose`.
    pub fn placed(pose: &Pose, half: [f64; 3]) -> Aabb {
        let m = pose.matrix();
        let mut out = Aabb::EMPTY;
        for (i, row) in m.iter().enumerate() {
            let reach: f64 = row
                .iter()
                .zip(half)
                .map(|(r, h)| r.abs() * h * pose.scale)
                .sum();
            out.min[i] = pose.translation[i] - reach;
            out.max[i] = pose.translation[i] + reach;
        }
        out
    }
}

impl Content for Aabb {
    fn feed(&self, hasher: &mut ContentHasher) {
        self.min.feed(hasher);
        self.max.feed(hasher);
    }
}

/// A field a definition gives and an occurrence may override.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Prop(pub u32);

/// A named selection's id.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct SelId(pub u32);

/// How a named selection finds its members.
#[derive(Clone, PartialEq, Debug)]
pub enum Selector {
    /// Every occurrence of a definition.
    OfDefinition(u32),
    /// These stable ids.
    Explicit(Bitmap),
}

impl Content for Selector {
    fn feed(&self, hasher: &mut ContentHasher) {
        match self {
            Selector::OfDefinition(definition) => {
                hasher.u8(0).u32(*definition);
            }
            Selector::Explicit(ids) => {
                hasher.u8(1);
                ids.feed(hasher);
            }
        }
    }
}

/// A versioned field of the scene.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Field {
    /// An occurrence's pose: [`Value::Pose`].
    Pose(Elem),
    /// An occurrence's definition: [`Value::Id`].
    Definition(Elem),
    /// A definition's half extents: [`Value::Extent`].
    Extent(u32),
    /// An occurrence's override of a field: [`Value::Number`].
    Override(Elem, Prop),
    /// A definition's value of a field: [`Value::Number`].
    Default(u32, Prop),
    /// The occurrences of a chunk of the snapshot: [`Value::Members`].
    Chunk(u32),
    /// How many chunks there are: [`Value::Count`].
    Chunks,
    /// A named selection's selector: [`Value::Selector`].
    Selector(SelId),
}

/// A value of a field or a query.
#[derive(Clone, PartialEq, Debug)]
pub enum Value {
    Absent,
    Pose(Pose),
    Id(u32),
    Extent([f64; 3]),
    Number(f64),
    Members(Vec<Elem>),
    Count(u64),
    Bounds(Aabb),
    Selector(Selector),
    Selection(Bitmap),
}

impl Content for Value {
    fn feed(&self, hasher: &mut ContentHasher) {
        match self {
            Value::Absent => {
                hasher.u8(0);
            }
            Value::Pose(pose) => {
                hasher.u8(1);
                pose.feed(hasher);
            }
            Value::Id(id) => {
                hasher.u8(2).u32(*id);
            }
            Value::Extent(half) => {
                hasher.u8(3);
                half.feed(hasher);
            }
            Value::Number(number) => {
                hasher.u8(4).f64(*number);
            }
            Value::Members(members) => {
                hasher.u8(5);
                members.feed(hasher);
            }
            Value::Count(count) => {
                hasher.u8(6).u64(*count);
            }
            Value::Bounds(bounds) => {
                hasher.u8(7);
                bounds.feed(hasher);
            }
            Value::Selector(selector) => {
                hasher.u8(8);
                selector.feed(hasher);
            }
            Value::Selection(ids) => {
                hasher.u8(9);
                ids.feed(hasher);
            }
        }
    }
}

/// The queries over the scene.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Query {
    /// An occurrence's bounds in its frame.
    Bounds(Elem),
    ChunkBounds(u32),
    SceneBounds,
    ChunkCount(u32),
    /// How many occurrences the scene has.
    Count,
    /// An occurrence's value of a field: its override, else its definition's.
    Effective(Elem, Prop),
    ChunkSelection(SelId, u32),
    /// A named selection's members.
    Selection(SelId),
}

/// How the scene's queries are computed.
pub struct SceneRules;

impl SceneRules {
    fn members(cx: &mut Cx<'_, SceneRules>, chunk: u32) -> Vec<Elem> {
        match cx.input(Field::Chunk(chunk)) {
            Some(Value::Members(members)) => members,
            _ => Vec::new(),
        }
    }

    fn chunks(cx: &mut Cx<'_, SceneRules>) -> u32 {
        match cx.input(Field::Chunks) {
            Some(Value::Count(n)) => u32::try_from(n).unwrap_or(u32::MAX),
            _ => 0,
        }
    }

    fn definition(cx: &mut Cx<'_, SceneRules>, elem: Elem) -> Option<u32> {
        match cx.input(Field::Definition(elem)) {
            Some(Value::Id(definition)) => Some(definition),
            _ => None,
        }
    }

    fn bounds(value: Value) -> Aabb {
        match value {
            Value::Bounds(bounds) => bounds,
            _ => Aabb::EMPTY,
        }
    }
}

impl Rules for SceneRules {
    type Input = Field;
    type Query = Query;
    type Value = Value;

    fn compute(&self, query: Query, cx: &mut Cx<'_, SceneRules>) -> Value {
        match query {
            Query::Bounds(elem) => {
                let Some(Value::Pose(pose)) = cx.input(Field::Pose(elem)) else {
                    return Value::Bounds(Aabb::EMPTY);
                };
                let Some(definition) = SceneRules::definition(cx, elem) else {
                    return Value::Bounds(Aabb::EMPTY);
                };
                match cx.input(Field::Extent(definition)) {
                    Some(Value::Extent(half)) => Value::Bounds(Aabb::placed(&pose, half)),
                    _ => Value::Bounds(Aabb::placed(&pose, [0.0; 3])),
                }
            }
            Query::ChunkBounds(chunk) => {
                let mut out = Aabb::EMPTY;
                for elem in SceneRules::members(cx, chunk) {
                    out = out.union(&SceneRules::bounds(cx.query(Query::Bounds(elem))));
                }
                Value::Bounds(out)
            }
            Query::SceneBounds => {
                let mut out = Aabb::EMPTY;
                for chunk in 0..SceneRules::chunks(cx) {
                    out = out.union(&SceneRules::bounds(cx.query(Query::ChunkBounds(chunk))));
                }
                Value::Bounds(out)
            }
            Query::ChunkCount(chunk) => Value::Count(SceneRules::members(cx, chunk).len() as u64),
            Query::Count => {
                let mut total = 0;
                for chunk in 0..SceneRules::chunks(cx) {
                    if let Value::Count(n) = cx.query(Query::ChunkCount(chunk)) {
                        total += n;
                    }
                }
                Value::Count(total)
            }
            Query::Effective(elem, prop) => {
                if let Some(value @ Value::Number(_)) = cx.input(Field::Override(elem, prop)) {
                    return value;
                }
                let Some(definition) = SceneRules::definition(cx, elem) else {
                    return Value::Absent;
                };
                match cx.input(Field::Default(definition, prop)) {
                    Some(value @ Value::Number(_)) => value,
                    _ => Value::Absent,
                }
            }
            Query::ChunkSelection(sel, chunk) => {
                let Some(Value::Selector(Selector::OfDefinition(wanted))) =
                    cx.input(Field::Selector(sel))
                else {
                    return Value::Selection(Bitmap::new());
                };
                let mut ids = Bitmap::new();
                for elem in SceneRules::members(cx, chunk) {
                    if SceneRules::definition(cx, elem) == Some(wanted) {
                        ids.insert(elem);
                    }
                }
                Value::Selection(ids)
            }
            Query::Selection(sel) => match cx.input(Field::Selector(sel)) {
                Some(Value::Selector(Selector::Explicit(ids))) => Value::Selection(ids),
                Some(Value::Selector(Selector::OfDefinition(_))) => {
                    let mut ids = Bitmap::new();
                    for chunk in 0..SceneRules::chunks(cx) {
                        if let Value::Selection(part) = cx.query(Query::ChunkSelection(sel, chunk))
                        {
                            ids.union_with(&part);
                        }
                    }
                    Value::Selection(ids)
                }
                _ => Value::Selection(Bitmap::new()),
            },
        }
    }
}

#[cfg(test)]
mod tests;
