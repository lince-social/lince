use crate::time::Ns;
use std::sync::Arc;

pub type Row = u32;

pub type AreaId = u32;

pub const TICK_NS: u64 = 8_333_333;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub pos: [f64; 3],
    pub rot: [f32; 4],
    pub scale: f32,
}

impl Pose {
    pub const IDENTITY_ROT: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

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

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vel {
    pub lin: [f32; 3],
    pub ang: [f32; 3],
}

#[derive(Clone, Debug, Default)]
pub struct PoseSnapshot {
    pub tick: u64,
    pub t_ns: Ns,
    pub poses: Vec<(Row, Pose, Vel)>,
    pub settled: bool,
    pub forces: Vec<(Row, [f32; 2])>,
}

pub type WorldId = u32;
pub type GroupId = u32;
pub type RecordKey = u64;
pub type BatchId = u32;

pub const TICK_HZ: u32 = 120;
pub const DT: f64 = 1.0 / TICK_HZ as f64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyKind {
    Dynamic,
    Pinned,
}

pub mod body_flags {
    pub const AREA_EXEMPT: u32 = 1;
    pub const LAYOUT_HOLD: u32 = 2;
    pub const NOT_IN_LAYOUT: u32 = 4;
    pub const PUBLIC: u32 = AREA_EXEMPT | LAYOUT_HOLD | NOT_IN_LAYOUT;
}

#[derive(Clone, Debug, PartialEq)]
pub struct BodySpec {
    pub pose: Pose,
    pub size: [f64; 2],
    pub kind: BodyKind,
    pub group: Option<GroupId>,
    pub record: Option<RecordKey>,
    pub source: Option<AreaId>,
    pub flags: u32,
}

impl BodySpec {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyChange {
    Record(Option<RecordKey>),
    Group(Option<GroupId>),
    Kind(BodyKind),
    Flags(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorldSettings {
    pub physics: bool,
    pub spatial: bool,
    pub rotation: bool,
    pub slab: f64,
    pub damping: f64,
    pub gravity: [f64; 3],
    pub sleep_speed: f64,
    pub solver_iterations: u8,
    pub rules_paused: bool,
    pub max_drag_speed: f64,
    pub cycle_limit: u8,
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

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Rect { half: [f64; 2] },
    Ellipse { half: [f64; 2] },
    Polygon(Arc<[[f64; 2]]>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reach {
    Unlimited,
    Square { radius: f64 },
    Shape { radius: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForceKind {
    Attract,
    Repel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForceLaw {
    Simple,
    Newtonian,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Force {
    pub kind: ForceKind,
    pub law: ForceLaw,
    pub strength: f64,
    pub target: Option<[f64; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sort {
    pub axis: Axis,
    pub reversed: bool,
    pub strength: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Immunity {
    None,
    External,
    Internal,
    All,
    Containment,
    Isolation,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrbitForces {
    pub charge: f64,
    pub link_distance: f64,
    pub collision_spacing: f64,
    pub center_force: f64,
    pub cooling_rate: f64,
    pub wake_reach: f64,
    pub velocity_decay: f64,
    pub page_ms: u16,
    pub center_selected: bool,
}

impl Default for OrbitForces {
    fn default() -> Self {
        Self {
            charge: -500.0,
            link_distance: 195.0,
            collision_spacing: 20.0,
            center_force: 0.04,
            cooling_rate: 0.08,
            wake_reach: 100.0,
            velocity_decay: 0.30,
            page_ms: 625,
            center_selected: true,
        }
    }
}

impl OrbitForces {
    pub const MAX_PAGE_MS: u16 = 2000;
    pub const RANGES: [[f64; 3]; 7] = [
        [-600., -20., 10.],
        [30., 240., 5.],
        [10., 60., 1.],
        [0., 1., 0.01],
        [0.002, 0.25, 0.001],
        [0., 100., 1.],
        [0.1, 0.85, 0.01],
    ];

    pub fn values(self) -> [f64; 7] {
        [
            self.charge,
            self.link_distance,
            self.collision_spacing,
            self.center_force,
            self.cooling_rate,
            self.wake_reach,
            self.velocity_decay,
        ]
    }

    pub fn checked(values: [f64; 7]) -> Option<Self> {
        let [
            charge,
            link_distance,
            collision_spacing,
            center_force,
            cooling_rate,
            wake_reach,
            velocity_decay,
        ] = values;
        values
            .into_iter()
            .zip(Self::RANGES)
            .all(|(v, [lo, hi, _])| (lo..=hi).contains(&v))
            .then_some(Self {
                charge,
                link_distance,
                collision_spacing,
                center_force,
                cooling_rate,
                wake_reach,
                velocity_decay,
                ..Self::default()
            })
    }

    pub fn radius(degree: usize) -> f64 {
        11.0 + (degree as f64 * 1.5).min(8.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GraphLayout {
    pub orbit: Option<OrbitForces>,
    pub centre_pull: f64,
    pub repulsion: f64,
    pub link_spacing: f64,
    pub clearance: f64,
    pub cooling: f64,
}

impl Default for GraphLayout {
    fn default() -> Self {
        GraphLayout {
            orbit: None,
            centre_pull: 1.6,
            repulsion: 3_200.0,
            link_spacing: 110.0,
            clearance: 24.0,
            cooling: 0.48,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordSet {
    by_key: Box<[(RecordKey, u32)]>,
}

impl RecordSet {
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

#[derive(Clone, Debug, PartialEq)]
pub struct AreaSpec {
    pub centre: [f64; 2],
    pub angle: f64,
    pub plane: f64,
    pub depth: f64,
    pub shape: Shape,
    pub exclude_right_edge: bool,
    pub reach: Reach,
    pub forces: Vec<Force>,
    pub acceleration: Option<AreaAcceleration>,
    pub sort: Option<Sort>,
    pub scale: f64,
    pub immunity: Immunity,
    pub selector: Option<Arc<RecordSet>>,
    pub graph: Option<GraphLayout>,
    pub own_cards_only: bool,
    pub source_group: Option<GroupId>,
    pub active: bool,
    pub members: Arc<[Row]>,
    pub immune: Arc<[Row]>,
}

impl AreaSpec {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Edge {
    Enter,
    Exit,
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum QuantityOp {
    Set(Decimal),
    Add(Decimal),
    Sub(Decimal),
    Mul(Decimal),
    Div(Decimal),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rule {
    pub quantity: Option<QuantityOp>,
    pub assert: Vec<String>,
    pub retract: Vec<String>,
    pub assign: Vec<String>,
    pub unassign: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AreaRules {
    pub entry: Option<Rule>,
    pub leaving: Option<Rule>,
    pub enabled: bool,
    pub filter: Option<Arc<RecordSet>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub record: RecordKey,
    pub quantity: Option<QuantityOp>,
    pub assert: Vec<String>,
    pub retract: Vec<String>,
    pub assign: Vec<String>,
    pub unassign: Vec<String>,
    pub fired: Vec<(AreaId, Edge)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Conflict {
    Quantity,
    Concept(String),
    Person(String),
    StillInside(AreaId),
    Refused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseReason {
    Cycle,
    Memory,
}

pub type StaticId = u64;

#[derive(Clone, Debug, PartialEq)]
pub enum StaticShape {
    Box {
        centre: [f64; 3],
        rot: [f32; 4],
        half: [f32; 3],
    },
    Mesh {
        pose: Pose,
        vertices: Arc<[[f32; 3]]>,
        triangles: Arc<[[u32; 3]]>,
    },
    Heights {
        origin: [f64; 3],
        step: f64,
        columns: u32,
        rows: u32,
        heights: Arc<[f32]>,
    },
}

impl StaticShape {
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardFace {
    pub frame: Pose,
    pub oriented: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlanarDrop {
    pub press: u64,
    pub row: Row,
    pub record: RecordKey,
    pub from: [f64; 3],
    pub to: [f64; 3],
    pub source: (AreaId, AreaSpec, Option<AreaRules>),
    pub destination: (AreaId, AreaSpec, Option<AreaRules>),
    pub planes: Option<[CardFace; 2]>,
    pub flat_faces: Vec<(AreaId, Pose, AreaSpec)>,
}

pub type CrossingAnswer = Result<(WorldId, Option<Change>), &'static str>;

#[derive(Clone, Debug)]
pub struct CrossingReview(Arc<Review>);

#[derive(Debug)]
struct Review {
    id: String,
    answer: std::sync::mpsc::Sender<CrossingAnswer>,
    valid: std::sync::atomic::AtomicBool,
    digest: std::sync::OnceLock<String>,
    started: std::time::Instant,
}

impl PartialEq for CrossingReview {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl CrossingReview {
    pub fn open(id: String) -> (Self, std::sync::mpsc::Receiver<CrossingAnswer>) {
        let (answer, rx) = std::sync::mpsc::channel();
        (
            Self(Arc::new(Review {
                id,
                answer,
                valid: true.into(),
                digest: std::sync::OnceLock::new(),
                started: std::time::Instant::now(),
            })),
            rx,
        )
    }

    pub fn answer(&self, result: CrossingAnswer) {
        let _ = self.0.answer.send(result);
    }

    pub fn id(&self) -> &str {
        &self.0.id
    }

    pub fn approve(&self, digest: String) -> bool {
        self.valid() && self.0.digest.set(digest).is_ok()
    }

    pub fn digest(&self) -> Option<&str> {
        self.0.digest.get().map(String::as_str)
    }

    pub fn revoke(&self) {
        self.0
            .valid
            .store(false, std::sync::atomic::Ordering::Release);
    }

    pub fn valid(&self) -> bool {
        self.0.valid.load(std::sync::atomic::Ordering::Acquire)
            && self.0.started.elapsed() < std::time::Duration::from_secs(30)
    }
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum DynCmd {
    Wake,
    Settle,
    Stop,
    Hold {
        row: Row,
        target: Pose,
    },
    Review {
        row: Row,
        record: RecordKey,
        review: CrossingReview,
    },
    Release {
        row: Row,
    },
    DropAtRest {
        row: Row,
    },
    Cancel {
        row: Row,
    },
    World {
        world: WorldId,
        settings: WorldSettings,
    },
    DropWorld {
        world: WorldId,
    },
    AddBody {
        world: WorldId,
        row: Row,
        body: BodySpec,
    },
    RemoveBody {
        row: Row,
    },
    Resize {
        row: Row,
        size: [f64; 2],
    },
    Move {
        row: Row,
        pose: Pose,
    },
    Restore {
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
    SetRules {
        world: WorldId,
        area: AreaId,
        rules: Option<Box<AreaRules>>,
    },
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
    SetLinks {
        world: WorldId,
        links: Arc<[(Row, Row)]>,
    },
    OrbitPage {
        world: WorldId,
        area: AreaId,
        remove: Vec<Row>,
        add: Vec<(Row, BodySpec)>,
        links: Arc<[(Row, Row)]>,
        duration_ms: u16,
    },
    SettleBatch {
        world: WorldId,
        batch: BatchId,
        bodies: Vec<(Row, BodySpec)>,
        ticks: u32,
    },
    CancelBatch {
        batch: BatchId,
    },
    Explain {
        row: Row,
        query: u32,
    },
    Receipt {
        world: WorldId,
        record: RecordKey,
        accepted: bool,
    },
    Resume {
        area: AreaId,
    },
    SetStatic {
        world: WorldId,
        id: StaticId,
        shape: Option<Arc<StaticShape>>,
    },
    Watch {
        area: Option<AreaId>,
    },
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum DynEvent {
    Awake,
    Settled,
    Area(AreaChange),
    Membership(AreaChange),
    Scale { row: Row, scale: f32 },
    Placed { batch: BatchId, rows: Box<[Row]> },
    Removed { rows: Box<[Row]> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Influence {
    Active,
    Exempt,
    Inactive,
    Immune { shield: AreaId },
    OutOfReach,
    NoMatch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InfluenceLine {
    pub area: AreaId,
    pub influence: Influence,
    pub inside: bool,
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum DynContentEvent {
    ReviewedWrite {
        world: WorldId,
        row: Row,
        change: Change,
        review: CrossingReview,
    },
    ReviewedRelease {
        row: Row,
        record: RecordKey,
        review: CrossingReview,
        emitted: bool,
    },
    Released {
        row: Row,
        record: u64,
    },
    Write {
        world: WorldId,
        tick: u64,
        row: Row,
        change: Change,
    },
    PlanarWrite {
        world: WorldId,
        press: u64,
        change: Change,
    },
    Suspended {
        world: WorldId,
        areas: Box<[AreaId]>,
        conflict: Conflict,
    },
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
    BatchCancelled {
        world: WorldId,
        batch: BatchId,
    },
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct AreaChange {
    pub tick: u64,
    pub row: Row,
    pub left: Box<[AreaId]>,
    pub entered: Box<[AreaId]>,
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
