//! Stage ↔ Dynamics ↔ Content: poses with velocities, the scene's bodies, worlds, Areas, links,
//! batches and Record rules, Area events and the triggers' decisions (design: `04c` C10
//! "Dynamics sampling", C13; `02f` Part 12; `05z`; `01b` R24–R27, R40–R49; `05a` §2).
//!
//! The vocabulary below the snapshot types was written by the Dynamics workstream
//! (`crates/dynamics/src/contract.rs`, 24 November) and is kept here verbatim. Field meanings
//! follow `04c` C10 and C13, `02f` Part 12 and `05z`.

use crate::time::Ns;
use std::sync::Arc;

/// Row of the placement table; also the placement's root slot (C2.4).
pub type Row = u32;

/// An Area of Influence.
pub type AreaId = u32;

/// The fixed step of the simulation: 1/120 s.
pub const TICK_NS: u64 = 8_333_333;

/// Resolved pose: position of the box centre in world units, orientation, uniform scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub pos: [f64; 3],
    /// Unit quaternion x, y, z, w.
    pub rot: [f32; 4],
    pub scale: f32,
}

impl Pose {
    pub const IDENTITY_ROT: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

    /// A pose lying flat on the canvas plane, unscaled.
    pub fn flat(x: f64, y: f64) -> Pose {
        Pose {
            pos: [x, y, 0.0],
            rot: Self::IDENTITY_ROT,
            scale: 1.0,
        }
    }

    #[inline]
    pub fn is_rotated(&self) -> bool {
        self.rot != Self::IDENTITY_ROT
    }
}

/// Linear and angular velocity of a body: units per second and radians per second.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vel {
    pub lin: [f32; 3],
    pub ang: [f32; 3],
}

/// Poses and velocities at one tick, for every world. Handed over whole through an exchange
/// slot that always holds the newest ([`crate::sync::snapshot_slot`]); the Stage gives the
/// buffers back for reuse.
#[derive(Clone, Debug, Default)]
pub struct PoseSnapshot {
    pub tick: u64,
    /// Simulation time of the tick on `CLOCK_MONOTONIC`.
    pub t_ns: Ns,
    /// Every body whose pose changed since the previous snapshot the reader took — awake, just
    /// fell asleep (with zero velocity), or moved by a command — in ascending rows. One snapshot
    /// covers all worlds. A snapshot the reader skipped is merged into the next one by the
    /// publisher, so no change is ever lost.
    pub poses: Vec<(Row, Pose, Vel)>,
    /// Every body sleeps: the last snapshot before the thread parks.
    pub settled: bool,
    /// The watched Area's own force on each body within its reach at this tick, in ascending rows
    /// (acceleration, units per second squared; [`DynCmd::Watch`]). Empty while none is watched.
    pub forces: Vec<(Row, [f32; 2])>,
}

/// A workspace's physics world.
pub type WorldId = u32;
/// A group of items that move together and never collide with each other.
pub type GroupId = u32;
/// The identity of the Record a card shows (never its title or position, R17).
pub type RecordKey = u64;
/// A batch of cards placed "after physics steps".
pub type BatchId = u32;

/// Steps per second. The step never changes size (Y1).
pub const TICK_HZ: u32 = 120;
/// One step in seconds, as the solver integrates it.
pub const DT: f64 = 1.0 / TICK_HZ as f64;

/// How a body takes part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyKind {
    /// Moved by contacts and forces.
    Dynamic,
    /// Fixed in the world (pinned, or a room member fixed in place): pushes others and anchors
    /// its links; receives nothing (R27).
    Pinned,
}

/// Body flags.
pub mod body_flags {
    /// Never affected by Areas and never a member of one: temporary items, cards attached to a
    /// Time Castle (R44). Items pinned to the screen have no body at all.
    pub const AREA_EXEMPT: u32 = 1;
    /// Receives no graph-layout force while set: previewed, or waiting for an Area rule's change
    /// to be confirmed (R49). Still gives forces and anchors links.
    pub const LAYOUT_HOLD: u32 = 2;
    /// A room member fixed in place: never joins a graph layout (R49).
    pub const NOT_IN_LAYOUT: u32 = 4;
    /// The bits a command may set; the rest are the physics thread's own.
    pub const PUBLIC: u32 = AREA_EXEMPT | LAYOUT_HOLD | NOT_IN_LAYOUT;
}

/// A body as the Stage describes it.
#[derive(Clone, Debug, PartialEq)]
pub struct BodySpec {
    pub pose: Pose,
    /// The box in units, width and height, before Area scale. The collider is this box with the
    /// world's slab depth.
    pub size: [f64; 2],
    pub kind: BodyKind,
    pub group: Option<GroupId>,
    pub record: Option<RecordKey>,
    /// The Protein Area that spawned this card, if any.
    pub source: Option<AreaId>,
    pub flags: u32,
}

impl BodySpec {
    /// A free card lying flat at (x, y).
    pub fn card(x: f64, y: f64, w: f64, h: f64) -> BodySpec {
        BodySpec {
            pose: Pose::flat(x, y),
            size: [w, h],
            kind: BodyKind::Dynamic,
            group: None,
            record: None,
            source: None,
            flags: 0,
        }
    }
}

/// One property of a body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyChange {
    Record(Option<RecordKey>),
    Group(Option<GroupId>),
    Kind(BodyKind),
    /// [`body_flags`]; only the public bits are taken.
    Flags(u32),
}

/// Settings of one world (one workspace).
#[derive(Clone, Debug, PartialEq)]
pub struct WorldSettings {
    /// Physics on. Off: no stepping; membership is still worked out when an item is moved
    /// (`02f` §12.2 "Physics off").
    pub physics: bool,
    /// The workspace is shown in 3D: bodies are free. Flat: translation along z and rotation
    /// about x and y are locked, and there is no ground (`04c` C10).
    pub spatial: bool,
    /// Flat workspaces only: cards may turn about the plane's normal.
    pub rotation: bool,
    /// Depth of a card's collision box, units.
    pub slab: f64,
    /// Linear damping, per second: the canvas's friction.
    pub damping: f64,
    /// Units per second squared. Zero in flat workspaces.
    pub gravity: [f64; 3],
    /// A body slower than this, units per second, for half a second, may sleep.
    pub sleep_speed: f64,
    /// Solver iterations per step.
    pub solver_iterations: u8,
    /// All rules of the workspace paused: Area forces stop as well (R42).
    pub rules_paused: bool,
    /// A held body follows the pointer at most this fast, units per second; beyond it, it catches
    /// up over the next steps instead of jumping through its neighbours.
    pub max_drag_speed: f64,
    /// R42: the same direction for one Area and one Record this many times within 10 s pauses
    /// the Area (2–16, default 4).
    pub cycle_limit: u8,
    /// R42: rule changes that may wait for the backend (1–64, default 64).
    pub pending_limit: u8,
}

impl Default for WorldSettings {
    fn default() -> Self {
        WorldSettings {
            physics: true,
            spatial: false,
            rotation: false,
            slab: 16.0,
            damping: 4.0,
            gravity: [0.0; 3],
            sleep_speed: 2.0,
            solver_iterations: 4,
            rules_paused: false,
            max_drag_speed: 30_000.0,
            cycle_limit: 4,
            pending_limit: 64,
        }
    }
}

/// A drawn shape, in the Area's own frame (origin at its centre, unrotated).
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// Square tool: a rectangle of half-sizes `half`.
    Rect { half: [f64; 2] },
    /// Circle tool: an ellipse of semi-axes `half`.
    Ellipse { half: [f64; 2] },
    /// Polygon or freehand outline, at most 128 points, not self-intersecting.
    Polygon(Arc<[[f64; 2]]>),
}

/// Where an Area's forces and sorting act (`05z` §2). Membership, triggers, scale and immunity
/// always use the drawn shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reach {
    Unlimited,
    /// A square around the centre, of half-side (half the larger side + radius).
    Square {
        radius: f64,
    },
    /// The drawn shape grown by the radius.
    Shape {
        radius: f64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForceKind {
    Attract,
    Repel,
}

/// With R half the Area's smaller side and d the distance to the target (R45).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForceLaw {
    /// Attract: strength × min(d ÷ R, 1), nothing within half a unit. Repel: full strength.
    Simple,
    /// Strength × (R ÷ max(d, R))², toward or away from the target.
    Newtonian,
}

/// One attract or repel force of an Area. Strength is an acceleration, units per second
/// squared, so cards of any size respond alike (DECISIONS.md D-11).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Force {
    pub kind: ForceKind,
    pub law: ForceLaw,
    pub strength: f64,
    /// Target as an offset from the centre in the Area's frame; `None`: the centre (or, for a
    /// concave shape whose centre lies outside it, the nearest point inside).
    pub target: Option<[f64; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

/// Sorting (R46): a row along the axis, centred on the Area, 16 units between items.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sort {
    pub axis: Axis,
    pub reversed: bool,
    /// Pull toward the place, by the simple law. Default 100.
    pub strength: f64,
}

/// Immunity: the Area as a shield against other Areas' effects (R47).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Immunity {
    None,
    /// Item inside, the other Area's centre outside.
    External,
    /// Both inside.
    Internal,
    /// Item inside.
    All,
    /// The other Area's centre inside, the item outside; forces only.
    Containment,
    /// One inside and the other outside.
    Isolation,
}

/// The five settings of a graph layout (R24, R49).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GraphLayout {
    /// Pull toward the Area's target, per unit of distance (0–100, default 1.6).
    pub centre_pull: f64,
    /// Repulsion between nearby cards (0–100,000, default 3,200).
    pub repulsion: f64,
    /// Preferred gap between the edges of linked cards (0–10,000, default 110).
    pub link_spacing: f64,
    /// Space to leave around neighbouring cards (0–10,000, default 24).
    pub clearance: f64,
    /// How quickly the layout's forces fade, per second (0.1–10, default 0.48).
    pub cooling: f64,
}

impl Default for GraphLayout {
    fn default() -> Self {
        GraphLayout {
            centre_pull: 1.6,
            repulsion: 3_200.0,
            link_spacing: 110.0,
            clearance: 24.0,
            cooling: 0.48,
        }
    }
}

/// A set of Records in the query's order (R44, R46): an Area's selector, or a rule's change
/// filter. Built off the physics thread: up to 100,000 ids.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordSet {
    /// (key, rank in the query's order), sorted by key.
    by_key: Box<[(RecordKey, u32)]>,
}

impl RecordSet {
    /// From keys in the query's order. A repeated key keeps its first rank.
    pub fn from_query_order(keys: impl IntoIterator<Item = RecordKey>) -> RecordSet {
        let mut v: Vec<(RecordKey, u32)> = keys
            .into_iter()
            .enumerate()
            .map(|(i, k)| (k, i as u32))
            .collect();
        v.sort_unstable();
        v.dedup_by_key(|e| e.0);
        RecordSet {
            by_key: v.into_boxed_slice(),
        }
    }

    pub fn contains(&self, key: RecordKey) -> bool {
        self.rank(key).is_some()
    }

    /// Position of `key` in the query's order.
    pub fn rank(&self, key: RecordKey) -> Option<u32> {
        self.by_key
            .binary_search_by_key(&key, |e| e.0)
            .ok()
            .map(|i| self.by_key[i].1)
    }

    pub fn len(&self) -> usize {
        self.by_key.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_key.is_empty()
    }
}

/// A uniform in-plane acceleration, expressed in the Area's rotated axes.
/// The calibration converts metres into the domain's coordinate units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AreaAcceleration {
    metres_per_second_squared: [f64; 2],
    units_per_metre: f64,
}

impl AreaAcceleration {
    pub fn new(metres_per_second_squared: [f64; 2], units_per_metre: f64) -> Option<Self> {
        let magnitude = metres_per_second_squared[0].hypot(metres_per_second_squared[1]);
        (units_per_metre.is_finite()
            && units_per_metre > 0.0
            && (magnitude * units_per_metre).is_finite()
            && magnitude * units_per_metre <= f64::from(f32::MAX))
        .then_some(Self {
            metres_per_second_squared,
            units_per_metre,
        })
    }

    pub fn local_units_per_second_squared(self) -> [f64; 2] {
        self.metres_per_second_squared
            .map(|v| v * self.units_per_metre)
    }
}

/// What the physics thread holds of one Area (`05z` §1).
#[derive(Clone, Debug, PartialEq)]
pub struct AreaSpec {
    pub centre: [f64; 2],
    /// Rotation of the Area's frame, radians.
    pub angle: f64,
    /// Height of the Area's plane (spatial worlds).
    pub plane: f64,
    /// Spatial worlds: how far the Area reaches from its plane (1–100,000).
    pub depth: f64,
    pub shape: Shape,
    /// The right edge does not count as inside, so two columns side by side never both contain a
    /// card on their shared edge.
    pub exclude_right_edge: bool,
    pub reach: Reach,
    /// At most two.
    pub forces: Vec<Force>,
    /// Optional physical field, scoped to shape membership.
    pub acceleration: Option<AreaAcceleration>,
    pub sort: Option<Sort>,
    /// Scale factor for items inside (1 = none).
    pub scale: f64,
    pub immunity: Immunity,
    /// The Records its Protein filter, or its matching rules, allow. `None`: neither — then
    /// attraction and repulsion affect nothing while sorting, scale and immunity affect every
    /// item (R44).
    pub selector: Option<Arc<RecordSet>>,
    /// A graph layout (relation view), when on.
    pub graph: Option<GraphLayout>,
    /// The Area has a Protein: its graph layout takes only the cards it spawned.
    pub own_cards_only: bool,
    /// The group of the Area's source: those cards never join its graph layout.
    pub source_group: Option<GroupId>,
    /// Enabled and not paused by the user.
    pub active: bool,
    /// Bodies the Area affects as if its selector allowed their Records, with or without one
    /// (Workspace stage 021: the elements the user added to it), sorted.
    pub members: Arc<[Row]>,
    /// Bodies the Area never affects, whatever its selector or its members say (Workspace stage
    /// 021: the elements the user made immune to it), sorted.
    pub immune: Arc<[Row]>,
}

impl AreaSpec {
    /// A rectangle with no effect, active.
    pub fn rect(centre: [f64; 2], half: [f64; 2]) -> AreaSpec {
        AreaSpec {
            centre,
            angle: 0.0,
            plane: 0.0,
            depth: 1_000.0,
            shape: Shape::Rect { half },
            exclude_right_edge: false,
            reach: Reach::Unlimited,
            forces: Vec::new(),
            acceleration: None,
            sort: None,
            scale: 1.0,
            immunity: Immunity::None,
            selector: None,
            graph: None,
            own_cards_only: false,
            source_group: None,
            active: true,
            members: Arc::from(Vec::<Row>::new()),
            immune: Arc::from(Vec::<Row>::new()),
        }
    }
}

/// Which side of a drawn shape's boundary a Record crossed to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Edge {
    Enter,
    Exit,
}

/// An exact decimal: `mantissa × 10^(−scale)`, kept with no trailing zero in the mantissa so
/// that equal values compare equal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Decimal {
    mantissa: i128,
    scale: u32,
}

impl Decimal {
    pub fn new(mantissa: i128, scale: u32) -> Decimal {
        let (mut m, mut s) = (mantissa, scale);
        while s > 0 && m % 10 == 0 {
            m /= 10;
            s -= 1;
        }
        if m == 0 {
            s = 0;
        }
        Decimal {
            mantissa: m,
            scale: s,
        }
    }

    pub fn int(v: i64) -> Decimal {
        Decimal::new(v as i128, 0)
    }

    /// Parses `-4`, `0.5`, `+12.250`.
    pub fn parse(s: &str) -> Option<Decimal> {
        let s = s.trim();
        let (neg, digits) = match s.as_bytes().first()? {
            b'-' => (true, &s[1..]),
            b'+' => (false, &s[1..]),
            _ => (false, s),
        };
        let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
        if (int.is_empty() && frac.is_empty())
            || !int.bytes().chain(frac.bytes()).all(|b| b.is_ascii_digit())
            || frac.len() > 28
        {
            return None;
        }
        let mut m: i128 = 0;
        for b in int.bytes().chain(frac.bytes()) {
            m = m.checked_mul(10)?.checked_add((b - b'0') as i128)?;
        }
        Some(Decimal::new(if neg { -m } else { m }, frac.len() as u32))
    }

    pub fn mantissa(&self) -> i128 {
        self.mantissa
    }

    pub fn scale(&self) -> u32 {
        self.scale
    }

    pub fn is_zero(&self) -> bool {
        self.mantissa == 0
    }
}

/// What a rule does to the Record's quantity (R40).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum QuantityOp {
    Set(Decimal),
    Add(Decimal),
    Sub(Decimal),
    Mul(Decimal),
    Div(Decimal),
}

/// An entry or leaving rule (R40).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rule {
    pub quantity: Option<QuantityOp>,
    pub assert: Vec<String>,
    pub retract: Vec<String>,
    pub assign: Vec<String>,
    pub unassign: Vec<String>,
}

/// The rules of one Area, as Content holds them; the physics thread decides with them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AreaRules {
    pub entry: Option<Rule>,
    pub leaving: Option<Rule>,
    /// Previewed and then enabled by the user; enabling changes nothing for Records already
    /// inside (R43).
    pub enabled: bool,
    /// The change filter: only these Records are affected (R43). `None`: every Record.
    pub filter: Option<Arc<RecordSet>>,
}

/// The combined change of one move (R41): what Content writes through the edit path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub record: RecordKey,
    pub quantity: Option<QuantityOp>,
    /// Sorted, each once.
    pub assert: Vec<String>,
    pub retract: Vec<String>,
    pub assign: Vec<String>,
    pub unassign: Vec<String>,
    /// The rules that took part.
    pub fired: Vec<(AreaId, Edge)>,
}

/// What contradicted what (`05z` §6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Conflict {
    /// Two different quantity operations remain.
    Quantity,
    /// A concept both asserted and retracted.
    Concept(String),
    /// A person both assigned and unassigned.
    Person(String),
    /// The change contradicts the entry rule of an Area the Record is still inside.
    StillInside(AreaId),
    /// The backend refused the change (R22).
    Refused,
}

/// Why an Area was paused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseReason {
    /// The same direction repeated too often within 10 seconds.
    Cycle,
    /// Too many pairs of Area and Record remembered.
    Memory,
}

/// A static collider's id, chosen by its sender (a World object or terrain tile key).
pub type StaticId = u64;

/// The shape of a static collider of a spatial world, in world units (`05g` §10–15): cards
/// collide with it; it never moves and never collides with other statics. The Stage sends them
/// from World's model as it builds its camera's colliders (`lince_world::collide::Colliders`): an
/// oriented box becomes [`StaticShape::Box`], a model instance's triangles a
/// [`StaticShape::Mesh`], a resident terrain tile's grid [`StaticShape::Heights`]. Flat worlds
/// keep them without simulating them.
#[derive(Clone, Debug, PartialEq)]
pub enum StaticShape {
    /// An oriented box: a slab or a room proxy. `rot` is a unit quaternion x, y, z, w.
    Box {
        centre: [f64; 3],
        rot: [f32; 4],
        half: [f32; 3],
    },
    /// Triangles under a pose with a uniform scale: a model instance.
    Mesh {
        pose: Pose,
        vertices: Arc<[[f32; 3]]>,
        triangles: Arc<[[u32; 3]]>,
    },
    /// A height grid: a terrain tile. `columns × rows` heights, row by row along +y from
    /// `origin` (the grid's corner of least x and y), `step` units apart; each a height along +z
    /// above `origin[2]`.
    Heights {
        origin: [f64; 3],
        step: f64,
        columns: u32,
        rows: u32,
        heights: Arc<[f32]>,
    },
}

impl StaticShape {
    /// Whether the shape can be built: finite numbers, a mesh with valid triangles, a grid of at
    /// least 2 × 2 heights that match its size.
    pub fn is_valid(&self) -> bool {
        match self {
            StaticShape::Box { centre, rot, half } => {
                centre.iter().all(|v| v.is_finite())
                    && rot.iter().all(|v| v.is_finite())
                    && half.iter().all(|v| v.is_finite() && *v > 0.0)
            }
            StaticShape::Mesh {
                pose,
                vertices,
                triangles,
            } => {
                pose.pos.iter().all(|v| v.is_finite())
                    && pose.scale.is_finite()
                    && pose.scale > 0.0
                    && !triangles.is_empty()
                    && vertices.iter().all(|p| p.iter().all(|v| v.is_finite()))
                    && triangles
                        .iter()
                        .all(|t| t.iter().all(|&i| (i as usize) < vertices.len()))
            }
            StaticShape::Heights {
                origin,
                step,
                columns,
                rows,
                heights,
            } => {
                origin.iter().all(|v| v.is_finite())
                    && step.is_finite()
                    && *step > 0.0
                    && *columns >= 2
                    && *rows >= 2
                    && heights.len() == *columns as usize * *rows as usize
                    && heights.iter().all(|h| h.is_finite())
            }
        }
    }

    /// The box around the shape, as (least corner, greatest corner).
    pub fn bounds(&self) -> ([f64; 3], [f64; 3]) {
        match self {
            StaticShape::Box { centre, rot, half } => {
                let m = rotation_matrix(*rot);
                let mut e = [0.0f64; 3];
                for (i, ei) in e.iter_mut().enumerate() {
                    *ei = (0..3).map(|j| m[i][j].abs() * f64::from(half[j])).sum();
                }
                (
                    [centre[0] - e[0], centre[1] - e[1], centre[2] - e[2]],
                    [centre[0] + e[0], centre[1] + e[1], centre[2] + e[2]],
                )
            }
            StaticShape::Mesh { pose, vertices, .. } => {
                let m = rotation_matrix(pose.rot);
                let s = f64::from(pose.scale);
                let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
                for v in vertices.iter() {
                    let v = [
                        f64::from(v[0]) * s,
                        f64::from(v[1]) * s,
                        f64::from(v[2]) * s,
                    ];
                    for i in 0..3 {
                        let w = pose.pos[i] + m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2];
                        lo[i] = lo[i].min(w);
                        hi[i] = hi[i].max(w);
                    }
                }
                (lo, hi)
            }
            StaticShape::Heights {
                origin,
                step,
                columns,
                rows,
                heights,
            } => {
                let (lo_h, hi_h) = heights
                    .iter()
                    .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &h| {
                        (lo.min(h), hi.max(h))
                    });
                (
                    [origin[0], origin[1], origin[2] + f64::from(lo_h)],
                    [
                        origin[0] + step * f64::from(columns.saturating_sub(1)),
                        origin[1] + step * f64::from(rows.saturating_sub(1)),
                        origin[2] + f64::from(hi_h),
                    ],
                )
            }
        }
    }
}

/// The rotation matrix of a quaternion (x, y, z, w), normalised first (identity when it cannot be).
pub fn rotation_matrix(q: [f32; 4]) -> [[f64; 3]; 3] {
    let (mut x, mut y, mut z, mut w) = (
        f64::from(q[0]),
        f64::from(q[1]),
        f64::from(q[2]),
        f64::from(q[3]),
    );
    let l = (x * x + y * y + z * z + w * w).sqrt();
    if l.is_finite() && l > 1e-12 {
        (x, y, z, w) = (x / l, y / l, z / l, w / l);
    } else {
        (x, y, z, w) = (0.0, 0.0, 0.0, 1.0);
    }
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

/// The frame of a visible Kanban column. Ordinary flat Areas keep their world
/// XY shape in the body index. Oriented Areas keep their local aperture separately.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardFace {
    pub frame: Pose,
    pub oriented: bool,
}

/// A released card whose placement is managed by a layout rather than a
/// physics body. The two samples and their rules are captured by the trusted
/// local board. Dynamics checks its own areas and rule state before deciding.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanarDrop {
    pub press: u64,
    pub row: Row,
    pub record: RecordKey,
    pub from: [f64; 3],
    pub to: [f64; 3],
    pub source: (AreaId, AreaSpec, Option<AreaRules>),
    pub destination: (AreaId, AreaSpec, Option<AreaRules>),
    /// The exact installed face frames of a spatial pickup and release.
    pub planes: Option<[CardFace; 2]>,
    /// Other materialized flat columns with a signed inward volume in this view.
    pub flat_faces: Vec<(AreaId, Pose, AreaSpec)>,
}

/// Stage or Content → Dynamics. Body commands are addressed by row (rows are unique across the
/// canvas); the thread knows each row's world.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum DynCmd {
    /// Wake every world.
    Wake,
    /// Bring every world to rest at once: bodies sleep, layouts cool; the settled snapshot is
    /// published.
    Settle,
    Stop,
    /// A card is held by the pointer: picked up by the first, moved toward the newest target by
    /// the next ones. At most once per composed frame.
    Hold {
        row: Row,
        target: Pose,
    },
    /// The held card was released. It keeps the velocity of the drag.
    Release {
        row: Row,
    },
    /// `Escape` during a drag: the card returns to where it was picked up; nothing is written.
    Cancel {
        row: Row,
    },
    /// Creates a world, or changes its settings.
    World {
        world: WorldId,
        settings: WorldSettings,
    },
    DropWorld {
        world: WorldId,
    },
    /// A card appears (silently: appearing inside an Area is not a crossing).
    AddBody {
        world: WorldId,
        row: Row,
        body: BodySpec,
    },
    RemoveBody {
        row: Row,
    },
    /// A new box size (a card opened or closed).
    Resize {
        row: Row,
        size: [f64; 2],
    },
    /// Moved by the user or a layout: placed there at rest.
    Move {
        row: Row,
        pose: Pose,
    },
    SetBody {
        row: Row,
        change: BodyChange,
    },
    SetArea {
        world: WorldId,
        area: AreaId,
        spec: Box<AreaSpec>,
    },
    RemoveArea {
        area: AreaId,
    },
    /// An Area's Record rules (Content's data; the physics thread decides with them). Carries
    /// its world because the rules may arrive before the Area.
    SetRules {
        world: WorldId,
        area: AreaId,
        rules: Option<Box<AreaRules>>,
    },
    /// An oriented Kanban aperture, consulted only for a released derived card.
    SetCardPlane {
        world: WorldId,
        area: AreaId,
        frame: Pose,
        spec: Box<AreaSpec>,
    },
    PlanarDrop {
        world: WorldId,
        drop: Box<PlanarDrop>,
    },
    /// The links among a world's cards (both ends shown), undirected (R28).
    SetLinks {
        world: WorldId,
        links: Arc<[(Row, Row)]>,
    },
    /// Settle new cards "after physics steps" (`05g` §5, `05u` #32): simulated back to back
    /// with collisions against each other and the world's other bodies held still, under the
    /// Areas' forces, without publishing; then the cards join at rest in one snapshot.
    SettleBatch {
        world: WorldId,
        batch: BatchId,
        bodies: Vec<(Row, BodySpec)>,
        ticks: u32,
    },
    CancelBatch {
        batch: BatchId,
    },
    /// The influence report of one body (`05z` §3, R44).
    Explain {
        row: Row,
        query: u32,
    },
    /// The backend answered a Record change the triggers asked for.
    Receipt {
        world: WorldId,
        record: RecordKey,
        accepted: bool,
    },
    /// The user resumed a paused or suspended Area.
    Resume {
        area: AreaId,
    },
    /// A static collider of `world` appears, changes shape (the same id), or goes (`None`).
    SetStatic {
        world: WorldId,
        id: StaticId,
        shape: Option<Arc<StaticShape>>,
    },
    /// Watch Area `area` (`None`: none): every snapshot published from now on carries its own
    /// force on each body within its reach ([`PoseSnapshot::forces`]), so its force arrows can be
    /// drawn; nothing is computed while none is watched. The Stage watches the drawn Area selected
    /// in edit mode.
    Watch {
        area: Option<AreaId>,
    },
}

/// Dynamics → Stage.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum DynEvent {
    /// A world left rest: snapshots are published again.
    Awake,
    /// Every world came to rest: the snapshot published with this event is settled, and none
    /// follows until one leaves rest again. Sent once, on entering rest, so the Stage can clear
    /// its "awake" state for workspaces no view shows (no frame samples them) without a frame or
    /// a timer.
    Settled,
    /// A placement left and entered drawn shapes in one step: one change. `held`: only a
    /// preview (highlight) per step; on the release one `held = false` change, from the pickup
    /// to the final place, follows (R43).
    Area(AreaChange),
    /// A placement's Areas changed without its crossing a boundary: a body added inside an
    /// Area, an Area drawn, moved or changed over it, a flag that exempts it. Membership only
    /// (`held` is always false): what counts crossings (triggers, sounds, Kanban moves) never
    /// sees it, so nothing is counted twice; what keeps membership applies it as a crossing.
    Membership(AreaChange),
    /// A body's Area scale changed: retarget the spring on its root scale (`02f` §12.2).
    Scale { row: Row, scale: f32 },
    /// The cards of a batch joined their world; their poses are in the snapshot published with
    /// this event. Show their placements.
    Placed { batch: BatchId, rows: Box<[Row]> },
    /// The bodies of these rows are gone (`DynCmd::RemoveBody`): no snapshot published after this
    /// event names them, until a body is added at the row again. Sent after the first snapshot
    /// published once they went (or with no snapshot when none could name them). The Stage gives
    /// such a row back to its table only then (stage DS-67).
    Removed { rows: Box<[Row]> },
}

/// Why an Area does or does not act on a body, in the order the checks run (`05z` §3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Influence {
    /// Its forces, sorting or scale act on the body.
    Active,
    /// The body is never affected by Areas (temporary, attached).
    Exempt,
    /// Disabled or paused, or the workspace's rules are paused.
    Inactive,
    /// Shielded by this Area's immunity.
    Immune {
        shield: AreaId,
    },
    OutOfReach,
    /// Its filter or rules do not match the body's Record, or it has neither and only forces.
    NoMatch,
}

/// One line of the influence report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InfluenceLine {
    pub area: AreaId,
    pub influence: Influence,
    /// The body's centre is inside the drawn shape (membership, triggers, scale).
    pub inside: bool,
}

/// Dynamics → Content, through its own ring. The triggers' decisions, the influence report,
/// the fate of batches. Record writes go to Content directly; the Stage does not forward them.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum DynContentEvent {
    /// Write this change through the ordinary edit path, shown at once (`05z` §6); play the
    /// boundary sound if set. Answer with [`DynCmd::Receipt`] when the backend has answered.
    Write {
        world: WorldId,
        tick: u64,
        row: Row,
        change: Change,
    },
    /// A one-shot decision. Content revalidates the initiating board scope before writing.
    PlanarWrite {
        world: WorldId,
        press: u64,
        change: Change,
    },
    /// Nothing written; these Areas' property changes are suspended: "Property changes inactive.
    /// Overlapping Areas request conflicting Record changes."
    Suspended {
        world: WorldId,
        areas: Box<[AreaId]>,
        conflict: Conflict,
    },
    /// Nothing written; the Area is paused, forces included, until the user resumes it.
    Paused {
        world: WorldId,
        area: AreaId,
        reason: PauseReason,
    },
    Influence {
        row: Row,
        query: u32,
        lines: Box<[InfluenceLine]>,
    },
    BatchPlaced {
        world: WorldId,
        batch: BatchId,
    },
    /// Cancelled before it finished: its cards never joined.
    BatchCancelled {
        world: WorldId,
        batch: BatchId,
    },
}

/// One placement's crossing of Area boundaries.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct AreaChange {
    pub tick: u64,
    pub row: Row,
    pub left: Box<[AreaId]>,
    pub entered: Box<[AreaId]>,
    /// The card is held: the change is only previewed until the release.
    pub held: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_set_keeps_the_query_order_as_rank() {
        let s = RecordSet::from_query_order([42, 7, 99, 7, 3]);
        assert_eq!(s.len(), 4);
        assert_eq!(s.rank(42), Some(0));
        assert_eq!(s.rank(7), Some(1), "a repeated key keeps its first rank");
        assert_eq!(s.rank(99), Some(2));
        assert_eq!(s.rank(3), Some(4));
        assert!(!s.contains(5));
    }

    #[test]
    fn bounds_and_validity_of_each_static_shape() {
        let b = StaticShape::Box {
            centre: [10.0, 0.0, 0.0],
            rot: [
                0.0,
                0.0,
                std::f32::consts::FRAC_1_SQRT_2,
                std::f32::consts::FRAC_1_SQRT_2,
            ],
            half: [4.0, 1.0, 2.0],
        };
        let (lo, hi) = b.bounds();
        assert!(
            (lo[0] - 9.0).abs() < 1e-5 && (hi[1] - 4.0).abs() < 1e-5 && (hi[2] - 2.0).abs() < 1e-6,
            "{lo:?} {hi:?}"
        );
        assert!(b.is_valid());
        let h = StaticShape::Heights {
            origin: [0.0, 0.0, 5.0],
            step: 8.0,
            columns: 3,
            rows: 2,
            heights: Arc::from(vec![0.0, 1.0, 2.0, -1.0, 0.0, 3.0]),
        };
        assert_eq!(h.bounds(), ([0.0, 0.0, 4.0], [16.0, 8.0, 8.0]));
        assert!(h.is_valid());
        let bad = StaticShape::Heights {
            origin: [0.0; 3],
            step: 8.0,
            columns: 3,
            rows: 2,
            heights: Arc::from(vec![0.0; 5]),
        };
        assert!(!bad.is_valid());
        let m = StaticShape::Mesh {
            pose: Pose {
                pos: [0.0, 0.0, 0.0],
                rot: Pose::IDENTITY_ROT,
                scale: 2.0,
            },
            vertices: Arc::from(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.5]]),
            triangles: Arc::from(vec![[0, 1, 2]]),
        };
        assert_eq!(m.bounds(), ([0.0, 0.0, 0.0], [2.0, 2.0, 1.0]));
        assert!(m.is_valid());
        let dangling = StaticShape::Mesh {
            pose: Pose::flat(0.0, 0.0),
            vertices: Arc::from(vec![[0.0, 0.0, 0.0]]),
            triangles: Arc::from(vec![[0, 1, 2]]),
        };
        assert!(!dangling.is_valid(), "a triangle naming a missing vertex");
        let cmd = DynCmd::SetStatic {
            world: 3,
            id: 9,
            shape: Some(Arc::new(b)),
        };
        assert!(matches!(cmd, DynCmd::SetStatic { shape: Some(_), .. }));
    }

    #[test]
    fn tick_constants_agree() {
        assert_eq!(TICK_NS, 1_000_000_000 / TICK_HZ as u64);
        assert!((DT - TICK_NS as f64 * 1e-9).abs() < 1e-9);
    }

    #[test]
    fn decimals_are_exact_and_canonical() {
        assert_eq!(Decimal::parse("-4"), Some(Decimal::int(-4)));
        assert_eq!(Decimal::parse("0.50"), Decimal::parse("0.5"));
        assert_eq!(Decimal::parse("+12.250"), Some(Decimal::new(1225, 2)));
        assert_eq!(Decimal::parse("0.000"), Some(Decimal::int(0)));
        assert!(
            Decimal::parse("1.2.3").is_none()
                && Decimal::parse("").is_none()
                && Decimal::parse("x").is_none()
        );
    }
}
