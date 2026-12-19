//! Assembly interference by intervals (Workspace D10.7, stage 062): broad phase by a BVH of the
//! parts' boxes, then the distance of their tessellations with each tessellation's deflection as
//! an interval; the exact kernel is asked only for a pair whose interval straddles the clearance.
//!
//! A [`Body`] is an exact part of stage 062 standing upright in the assembly (translated, not
//! turned): its section is a convex polygon — a rectangle, or a chamfered octagon — grown by a
//! round of its fillet radius, extruded over its height. Its tessellation puts `segments` chords
//! on each quarter of a round, all inside the exact section, so the tessellated distance is at
//! least the exact one and at most the exact one plus both deflections:
//! `exact ∈ [mesh − δa − δb, mesh]` (in the section's plane; a vertical gap adds in quadrature).
//!
//! [`check`] sorts every pair: not a broad-phase candidate (its boxes, each grown by half the
//! clearance, do not meet: clear), clear by its interval, closer than the clearance by its
//! interval, or decided by the kernel ([`exact_distance`]), which it counts.
//!
//! ## Placed bodies, signed gaps and the bound (Ailuros 05)
//!
//! [`Placed`] carries one body into the assembly: its exact section as a convex polygon, the round
//! grown around it, its height interval, the slot path of the occurrence it stands for and the
//! error bound accumulated so far. Millimetres throughout (the stage-062 fixture
//! [`two_hundred`] and [`check`] keep their own metres).
//!
//! **The gap is signed.** [`clearance`] returns a negative [`Clearance::gap_mm`] for an
//! interference and a positive one for a fit, with a [`Witness`] keyed to each of the two
//! occurrences so the Inspector can frame both ends.
//!
//! **The bound is carried, never reset.** A [`Transform`] is a turn about the assembly's z axis
//! and a translation:
//!
//! - a translation adds nothing: it is exact in the body's own units;
//! - a turn adds `reach_mm · `[`TURN_SLOP`], with `reach_mm` the farthest section vertex from the
//!   assembly origin — the lever the turn's own representation error acts on;
//! - bounds accumulate along a path, so a body carried through *n* turns keeps every one of them;
//! - a pair's bound is the sum of both placements' bounds, plus any dimensional limits the caller
//!   adds with [`Clearance::with_limits`].
//!
//! A strictly positive lower bound establishes clearance, a negative upper bound establishes
//! interference, and an interval spanning zero requires refinement or a fit decision
//! ([`Clearance::clear`], [`Clearance::interfering`], [`Clearance::needs_refinement`]).
//!
//! **Insertion is checked apart from the static fit.** [`along_path`] reports the *first*
//! collision along a removal or insertion path and the minimum clearance over it. Between two
//! supplied poses a straight translation is solved, not sampled: the entry and exit parameters
//! come from the moving projection intervals on every candidate axis, so previewing only the
//! endpoints still finds a contact in between. A placement that tilts the extrusion axis is not
//! representable ([`Transform::from_matrix`] refuses it) rather than approximated.

pub mod spatial;

use std::f64::consts::FRAC_PI_2;

use crate::exact_finish::{Edge, Solid};

/// A part standing in the assembly.
#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    /// The centre of its bottom face in the assembly.
    pub at: [f64; 3],
    /// Half its length and width.
    pub half: [f64; 2],
    pub height: f64,
    pub edge: Edge,
    /// The slot path of the occurrence this body stands for: the nesting from the assembly's
    /// root. Empty for a bare fixture body; a result's witnesses are keyed by it.
    pub occurrence: Vec<lince_scene::ids::SlotId>,
}

impl Body {
    /// `solid` standing with its bottom face's centre at `at`.
    pub fn of(solid: &Solid, at: [f64; 3]) -> Body {
        Body {
            at: [at[0] + solid.swept / 2.0, at[1], at[2]],
            half: [solid.size[0] / 2.0, solid.size[1] / 2.0],
            height: solid.size[2],
            edge: solid.edge,
            occurrence: Vec::new(),
        }
    }

    /// A sharp-edged box of `size` centred in x and y on `centre`, standing on `centre[2]`, as the
    /// occurrence `occurrence`.
    pub fn box_mm(
        occurrence: Vec<lince_scene::ids::SlotId>,
        centre: [f64; 3],
        size: [f64; 3],
    ) -> Body {
        Body {
            at: [centre[0], centre[1], centre[2] - size[2] / 2.0],
            half: [size[0] / 2.0, size[1] / 2.0],
            height: size[2],
            edge: Edge::Sharp,
            occurrence,
        }
    }

    fn radius(&self) -> f64 {
        match self.edge {
            Edge::Fillet(r) => r,
            _ => 0.0,
        }
    }

    /// The exact section as a convex polygon and the round grown around it.
    fn core(&self) -> (Vec<[f64; 2]>, f64) {
        let [cx, cy] = [self.at[0], self.at[1]];
        let [hx, hy] = self.half;
        match self.edge {
            Edge::Sharp => (rect(cx, cy, hx, hy), 0.0),
            Edge::Fillet(r) => (rect(cx, cy, hx - r, hy - r), r),
            Edge::Chamfer(d) => (
                vec![
                    [cx + hx, cy - hy + d],
                    [cx + hx, cy + hy - d],
                    [cx + hx - d, cy + hy],
                    [cx - hx + d, cy + hy],
                    [cx - hx, cy + hy - d],
                    [cx - hx, cy - hy + d],
                    [cx - hx + d, cy - hy],
                    [cx + hx - d, cy - hy],
                ],
                0.0,
            ),
        }
    }

    /// The tessellated section (inside the exact one) and its deflection.
    pub fn tessellation(&self, segments: usize) -> (Vec<[f64; 2]>, f64) {
        let r = self.radius();
        if r == 0.0 {
            return (self.core().0, 0.0);
        }
        let n = segments.max(1);
        let [cx, cy] = [self.at[0], self.at[1]];
        let [hx, hy] = [self.half[0] - r, self.half[1] - r];
        let mut out = Vec::with_capacity(4 * (n + 1));
        for (k, (sx, sy)) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)]
            .into_iter()
            .enumerate()
        {
            let start = FRAC_PI_2 * k as f64;
            for i in 0..=n {
                let a = start + FRAC_PI_2 * i as f64 / n as f64;
                out.push([cx + sx * hx + r * a.cos(), cy + sy * hy + r * a.sin()]);
            }
        }
        let deflection = r * (1.0 - (FRAC_PI_2 / (2.0 * n as f64)).cos());
        (out, deflection)
    }

    /// Its box, grown by `margin` on every side.
    fn bounds(&self, margin: f64) -> ([f64; 3], [f64; 3]) {
        (
            [
                self.at[0] - self.half[0] - margin,
                self.at[1] - self.half[1] - margin,
                self.at[2] - margin,
            ],
            [
                self.at[0] + self.half[0] + margin,
                self.at[1] + self.half[1] + margin,
                self.at[2] + self.height + margin,
            ],
        )
    }

    /// The vertical gap between two bodies (zero when their heights overlap).
    fn vertical_gap(&self, other: &Body) -> f64 {
        let (a0, a1) = (self.at[2], self.at[2] + self.height);
        let (b0, b1) = (other.at[2], other.at[2] + other.height);
        (b0 - a1).max(a0 - b1).max(0.0)
    }
}

fn rect(cx: f64, cy: f64, hx: f64, hy: f64) -> Vec<[f64; 2]> {
    vec![
        [cx + hx, cy - hy],
        [cx + hx, cy + hy],
        [cx - hx, cy + hy],
        [cx - hx, cy - hy],
    ]
}

/// The point of the segment `a`–`b` closest to `p`.
fn closest_on_segment(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    [a[0] + t * dx, a[1] + t * dy]
}

fn segment_distance(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let q = closest_on_segment(p, a, b);
    (p[0] - q[0]).hypot(p[1] - q[1])
}

fn edges(p: &[[f64; 2]]) -> impl Iterator<Item = ([f64; 2], [f64; 2])> + '_ {
    p.iter()
        .zip(p.iter().cycle().skip(1))
        .map(|(a, b)| (*a, *b))
}

/// Whether two convex polygons meet (no separating axis among their edges' normals).
fn overlap(a: &[[f64; 2]], b: &[[f64; 2]]) -> bool {
    for (p, q) in edges(a).chain(edges(b)) {
        let normal = [q[1] - p[1], p[0] - q[0]];
        if normal == [0.0, 0.0] {
            continue;
        }
        let project = |poly: &[[f64; 2]]| {
            poly.iter()
                .map(|v| v[0] * normal[0] + v[1] * normal[1])
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
                    (lo.min(x), hi.max(x))
                })
        };
        let ((a0, a1), (b0, b1)) = (project(a), project(b));
        if a1 < b0 || b1 < a0 {
            return false;
        }
    }
    true
}

/// The distance between two convex polygons: zero when they meet.
pub fn polygon_distance(a: &[[f64; 2]], b: &[[f64; 2]]) -> f64 {
    if overlap(a, b) {
        return 0.0;
    }
    let one = |p: &[[f64; 2]], q: &[[f64; 2]]| {
        p.iter()
            .flat_map(|v| edges(q).map(move |(s, e)| segment_distance(*v, s, e)))
            .fold(f64::INFINITY, f64::min)
    };
    one(a, b).min(one(b, a))
}

/// The kernel's answer: the exact distance between two bodies.
pub fn exact_distance(a: &Body, b: &Body) -> f64 {
    let ((pa, ra), (pb, rb)) = (a.core(), b.core());
    let flat = (polygon_distance(&pa, &pb) - ra - rb).max(0.0);
    flat.hypot(a.vertical_gap(b))
}

/// What the tessellations say of a pair: the interval the exact distance lies in.
pub fn interval(a: &Body, b: &Body, segments: usize) -> (f64, f64) {
    let ((ta, da), (tb, db)) = (a.tessellation(segments), b.tessellation(segments));
    let mesh = polygon_distance(&ta, &tb);
    let dz = a.vertical_gap(b);
    ((mesh - da - db).max(0.0).hypot(dz), mesh.hypot(dz))
}

/// A box hierarchy over the bodies' grown boxes: nodes in one array, leaves of one body.
struct Tree {
    nodes: Vec<Node>,
}

struct Node {
    lo: [f64; 3],
    hi: [f64; 3],
    /// A leaf's body, or an inner node's two children.
    kind: Kind,
}

enum Kind {
    Leaf(usize),
    Inner(usize, usize),
}

fn meet(a: &([f64; 3], [f64; 3]), lo: &[f64; 3], hi: &[f64; 3]) -> bool {
    (0..3).all(|i| a.0[i] <= hi[i] && lo[i] <= a.1[i])
}

impl Tree {
    fn build(boxes: &[([f64; 3], [f64; 3])]) -> Tree {
        let mut tree = Tree { nodes: Vec::new() };
        let mut all: Vec<usize> = (0..boxes.len()).collect();
        if !all.is_empty() {
            tree.split(boxes, &mut all);
        }
        tree
    }

    /// Adds the node over `items` (split at the median of the longest axis) and returns it.
    fn split(&mut self, boxes: &[([f64; 3], [f64; 3])], items: &mut [usize]) -> usize {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for (blo, bhi) in items.iter().filter_map(|i| boxes.get(*i)) {
            lo = std::array::from_fn(|k| lo[k].min(blo[k]));
            hi = std::array::from_fn(|k| hi[k].max(bhi[k]));
        }
        let at = self.nodes.len();
        if let [only] = items {
            self.nodes.push(Node {
                lo,
                hi,
                kind: Kind::Leaf(*only),
            });
            return at;
        }
        self.nodes.push(Node {
            lo,
            hi,
            kind: Kind::Leaf(usize::MAX),
        });
        let axis = (0..3)
            .max_by(|a, b| (hi[*a] - lo[*a]).total_cmp(&(hi[*b] - lo[*b])))
            .unwrap_or(0);
        let centre = |i: &usize| boxes.get(*i).map_or(0.0, |(l, h)| l[axis] + h[axis]);
        items.sort_by(|a, b| centre(a).total_cmp(&centre(b)));
        let (left, right) = items.split_at_mut(items.len() / 2);
        let l = self.split(boxes, left);
        let r = self.split(boxes, right);
        if let Some(node) = self.nodes.get_mut(at) {
            node.kind = Kind::Inner(l, r);
        }
        at
    }

    /// Every body whose box meets `query`.
    fn query(&self, query: &([f64; 3], [f64; 3]), out: &mut Vec<usize>) {
        let mut stack = if self.nodes.is_empty() {
            vec![]
        } else {
            vec![0usize]
        };
        while let Some(n) = stack.pop() {
            let Some(node) = self.nodes.get(n) else {
                continue;
            };
            if !meet(query, &node.lo, &node.hi) {
                continue;
            }
            match node.kind {
                Kind::Leaf(i) => out.push(i),
                Kind::Inner(l, r) => {
                    stack.push(l);
                    stack.push(r);
                }
            }
        }
    }
}

/// How a pair was decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Its interval lies above the clearance.
    Clear,
    /// Its interval lies below the clearance: closer than allowed, without the kernel.
    Close,
    /// The kernel was asked: its exact distance is at least the clearance.
    KernelClear,
    /// The kernel was asked: its exact distance is under the clearance.
    KernelClose,
}

/// One candidate pair as [`check`] decided it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pair {
    pub a: usize,
    pub b: usize,
    pub verdict: Verdict,
    /// The interval the tessellations give.
    pub interval: (f64, f64),
    /// The kernel's distance, when it was asked.
    pub exact: Option<f64>,
}

/// What [`check`] found.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    /// Pairs whose grown boxes meet: the broad phase's candidates.
    pub candidates: usize,
    /// Every candidate pair as decided.
    pub pairs: Vec<Pair>,
    /// How many times the kernel was asked.
    pub kernel_calls: usize,
}

impl Report {
    /// The pairs closer than the clearance.
    pub fn close(&self) -> usize {
        self.pairs
            .iter()
            .filter(|p| matches!(p.verdict, Verdict::Close | Verdict::KernelClose))
            .count()
    }
}

/// Checks every pair of `bodies` against the clearance `clearance`, tessellating rounds with
/// `segments` chords a quarter.
pub fn check(bodies: &[Body], clearance: f64, segments: usize) -> Report {
    let grown: Vec<_> = bodies.iter().map(|b| b.bounds(clearance / 2.0)).collect();
    let tree = Tree::build(&grown);
    let mut report = Report {
        candidates: 0,
        pairs: Vec::new(),
        kernel_calls: 0,
    };
    let mut found = Vec::new();
    for (i, query) in grown.iter().enumerate() {
        found.clear();
        tree.query(query, &mut found);
        found.sort_unstable();
        for j in found.iter().copied().filter(|j| *j > i) {
            let (Some(a), Some(b)) = (bodies.get(i), bodies.get(j)) else {
                continue;
            };
            report.candidates += 1;
            let (lower, upper) = interval(a, b, segments);
            let (verdict, exact) = if lower > clearance {
                (Verdict::Clear, None)
            } else if upper < clearance {
                (Verdict::Close, None)
            } else {
                report.kernel_calls += 1;
                let d = exact_distance(a, b);
                let verdict = if d < clearance {
                    Verdict::KernelClose
                } else {
                    Verdict::KernelClear
                };
                (verdict, Some(d))
            };
            report.pairs.push(Pair {
                a: i,
                b: j,
                verdict,
                interval: (lower, upper),
                exact,
            });
        }
    }
    report
}

/// The clearance of the 200-part assembly, metres.
pub const CLEARANCE: f64 = 0.02;
/// The chords on each quarter round of its coarse tessellation.
pub const COARSE: usize = 1;

/// The 200-part assembly: 300 × 200 × 100 mm parts with 20 mm rounds in 20 columns and 10 rows;
/// the first three columns and the first two rows touch, every other gap is 5 cm.
pub fn two_hundred() -> Vec<Body> {
    let (length, width, height, round) = (0.3, 0.2, 0.1, 0.02);
    let gap = |i: usize, touching: usize| if i < touching { 0.0 } else { 0.05 };
    let mut xs = vec![0.0];
    for c in 1..20 {
        let last = xs.last().copied().unwrap_or(0.0);
        xs.push(last + length + gap(c - 1, 2));
    }
    let mut ys = vec![0.0];
    for r in 1..10 {
        let last = ys.last().copied().unwrap_or(0.0);
        ys.push(last + width + gap(r - 1, 1));
    }
    ys.iter()
        .flat_map(|y| xs.iter().map(move |x| (*x, *y)))
        .map(|(x, y)| Body {
            at: [x, y, 0.0],
            half: [length / 2.0, width / 2.0],
            height,
            edge: Edge::Fillet(round),
            occurrence: Vec::new(),
        })
        .collect()
}


/// A turn's own representation error, as a fraction of the lever it acts on: the sine and cosine
/// of an angle are each correct to half an ulp, and a rotated coordinate is a sum of two of their
/// products, so eight ulps bound one turn.
pub const TURN_SLOP: f64 = 8.0 * f64::EPSILON;

/// The most parameters one straight segment is refined at, besides its two endpoints.
const MAX_EVENTS: usize = 64;

/// A rigid placement in the assembly: a turn about its z axis and a translation, millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub yaw_rad: f64,
    pub offset_mm: [f64; 3],
}

impl Transform {
    /// No turn and no motion.
    pub const IDENTITY: Transform = Transform {
        yaw_rad: 0.0,
        offset_mm: [0.0; 3],
    };

    pub fn translate(offset_mm: [f64; 3]) -> Transform {
        Transform {
            yaw_rad: 0.0,
            offset_mm,
        }
    }

    pub fn turn(yaw_rad: f64) -> Transform {
        Transform {
            yaw_rad,
            offset_mm: [0.0; 3],
        }
    }

    /// A placement from a rotation matrix (rows) and a translation. `None` when the matrix tilts
    /// the extrusion axis or is not the turn it claims: an upright prism is what this module
    /// carries exactly, and anything else is reported unsupported rather than approximated.
    pub fn from_matrix(rotation: [[f64; 3]; 3], offset_mm: [f64; 3]) -> Option<Transform> {
        if rotation.iter().flatten().any(|v| !v.is_finite()) {
            return None;
        }
        let yaw = rotation[1][0].atan2(rotation[0][0]);
        let (sin, cos) = yaw.sin_cos();
        let expected = [[cos, -sin, 0.0], [sin, cos, 0.0], [0.0, 0.0, 1.0]];
        let off = rotation
            .iter()
            .zip(expected.iter())
            .flat_map(|(r, e)| r.iter().zip(e.iter()))
            .any(|(a, b)| (a - b).abs() > 1e-9);
        if off {
            return None;
        }
        Some(Transform { yaw_rad: yaw, offset_mm })
    }

    fn turns(&self) -> bool {
        self.yaw_rad != 0.0
    }
}

/// One body carried into the assembly: its exact section as a convex polygon, the round grown
/// around that polygon, its height interval, the occurrence it stands for and the error bound
/// accumulated so far. Millimetres.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub occurrence: Vec<lince_scene::ids::SlotId>,
    pub section_mm: Vec<[f64; 2]>,
    pub round_mm: f64,
    pub z_mm: [f64; 2],
    /// The approximation carried this far. Exact placements start at zero; a tessellated one
    /// starts at its deflection; every turn adds to it and nothing resets it.
    pub bound_mm: f64,
    /// The farthest section point from the assembly origin: the lever the next turn's error acts
    /// on.
    pub reach_mm: f64,
}

impl Placed {
    /// `body` exactly: its core section and round, with no approximation.
    pub fn of(body: &Body) -> Placed {
        let (section, round) = body.core();
        Placed::new(body.occurrence.clone(), section, round, body, 0.0)
    }

    /// `body` as the display tessellates it, whose deflection is the bound it starts with.
    pub fn tessellated(body: &Body, segments: usize) -> Placed {
        let (section, deflection) = body.tessellation(segments);
        Placed::new(body.occurrence.clone(), section, 0.0, body, deflection)
    }

    fn new(
        occurrence: Vec<lince_scene::ids::SlotId>,
        section_mm: Vec<[f64; 2]>,
        round_mm: f64,
        body: &Body,
        bound_mm: f64,
    ) -> Placed {
        let reach_mm = reach(&section_mm, round_mm);
        Placed {
            occurrence,
            section_mm,
            round_mm,
            z_mm: [body.at[2], body.at[2] + body.height],
            bound_mm,
            reach_mm,
        }
    }

    /// This placement carried through `t`. A translation adds nothing to the bound; a turn adds
    /// `reach_mm · TURN_SLOP`.
    pub fn moved(&self, t: &Transform) -> Placed {
        let bound_mm = if t.turns() {
            self.bound_mm + self.reach_mm * TURN_SLOP
        } else {
            self.bound_mm
        };
        let (sin, cos) = t.yaw_rad.sin_cos();
        let section_mm: Vec<[f64; 2]> = self
            .section_mm
            .iter()
            .map(|v| {
                [
                    v[0] * cos - v[1] * sin + t.offset_mm[0],
                    v[0] * sin + v[1] * cos + t.offset_mm[1],
                ]
            })
            .collect();
        let reach_mm = reach(&section_mm, self.round_mm);
        Placed {
            occurrence: self.occurrence.clone(),
            section_mm,
            round_mm: self.round_mm,
            z_mm: [self.z_mm[0] + t.offset_mm[2], self.z_mm[1] + t.offset_mm[2]],
            bound_mm,
            reach_mm,
        }
    }
}

fn reach(section: &[[f64; 2]], round: f64) -> f64 {
    section
        .iter()
        .map(|v| v[0].hypot(v[1]))
        .fold(0.0_f64, f64::max)
        + round
}

/// Where a result touches one of the two occurrences, so the Inspector can frame both ends.
#[derive(Clone, Debug, PartialEq)]
pub struct Witness {
    /// The slot path of the occurrence, from the assembly's root.
    pub occurrence: Vec<lince_scene::ids::SlotId>,
    pub point_mm: [f64; 3],
    /// Which element of that occurrence the point lies on, when it is named.
    pub feature: Option<String>,
}

/// One pair's clearance. A **negative** gap is an interference: the sign is the result.
#[derive(Clone, Debug, PartialEq)]
pub struct Clearance {
    pub gap_mm: f64,
    /// The one-sided error bound on `gap_mm`: both placements' bounds and any dimensional limits.
    pub bound_mm: f64,
    pub witness: [Witness; 2],
}

impl Clearance {
    /// The interval the true gap lies in.
    pub fn interval_mm(&self) -> (f64, f64) {
        (self.gap_mm - self.bound_mm, self.gap_mm + self.bound_mm)
    }

    /// A strictly positive lower bound establishes clearance.
    pub fn clear(&self) -> bool {
        self.interval_mm().0 > 0.0
    }

    /// A negative upper bound establishes interference.
    pub fn interfering(&self) -> bool {
        self.interval_mm().1 < 0.0
    }

    /// An interval spanning zero requires refinement or a fit decision.
    pub fn needs_refinement(&self) -> bool {
        !self.clear() && !self.interfering()
    }

    /// The same result with the combined dimensional limits of the two parts added to its bound.
    /// The nominal gap never moves: only what is established by it changes.
    pub fn with_limits(mut self, limits_mm: f64) -> Clearance {
        self.bound_mm += limits_mm.abs();
        self
    }
}

/// What [`along_path`] found. The static fit and the insertion path are separate results: this
/// one answers only the path.
#[derive(Clone, Debug, PartialEq)]
pub struct PathResult {
    /// The first pose (or the segment leaving it) whose gap is at most the tolerance.
    pub first_collision: Option<(usize, Clearance)>,
    /// The least clearance over the whole path.
    pub minimum: Clearance,
    /// How far the moving body had travelled at the first collision, millimetres.
    pub travel_mm: Option<f64>,
}

/// The signed clearance of two placed bodies, with a witness keyed to each occurrence.
///
/// Exact for sharp sections. Where a round is interfering the depth is taken on the section's own
/// edge normals, which is the true depth for a polygon and at most one chord optimistic inside an
/// arc; the difference is bounded by each placement's `bound_mm` once it is tessellated.
pub fn clearance(a: &Placed, b: &Placed) -> Clearance {
    let bound_mm = a.bound_mm + b.bound_mm;
    let vertical = (b.z_mm[0] - a.z_mm[1]).max(a.z_mm[0] - b.z_mm[1]);
    let (horizontal, wa, wb) = if overlap(&a.section_mm, &b.section_mm) {
        let (depth, pa, pb) = penetration(a, b);
        (-depth, pa, pb)
    } else {
        let (core, pa, pb) = polygon_closest(&a.section_mm, &b.section_mm);
        let unit = if core > 0.0 {
            [(pb[0] - pa[0]) / core, (pb[1] - pa[1]) / core]
        } else {
            [0.0, 0.0]
        };
        (
            core - a.round_mm - b.round_mm,
            [pa[0] + unit[0] * a.round_mm, pa[1] + unit[1] * a.round_mm],
            [pb[0] - unit[0] * b.round_mm, pb[1] - unit[1] * b.round_mm],
        )
    };
    // Separated in the section's plane, and separated in height.
    let flat = horizontal >= 0.0;
    let apart = vertical >= 0.0;
    let gap_mm = match (flat, apart) {
        (true, true) => horizontal.hypot(vertical),
        (true, false) => horizontal,
        (false, true) => vertical,
        // Both interfere: the shallower push-out is the interference.
        (false, false) => horizontal.max(vertical),
    };
    // Whichever measure limits the pair names the features the witnesses lie on.
    let by_section = match (flat, apart) {
        (true, false) => true,
        (false, true) => false,
        _ => horizontal >= vertical,
    };
    let (za, zb, vertical_names) = if vertical > 0.0 && a.z_mm[1] <= b.z_mm[0] {
        (a.z_mm[1], b.z_mm[0], ["top face", "bottom face"])
    } else if vertical > 0.0 {
        (a.z_mm[0], b.z_mm[1], ["bottom face", "top face"])
    } else {
        let mid = (a.z_mm[0].max(b.z_mm[0]) + a.z_mm[1].min(b.z_mm[1])) / 2.0;
        (mid, mid, ["section", "section"])
    };
    let names = if by_section {
        ["section", "section"]
    } else {
        vertical_names
    };
    Clearance {
        gap_mm,
        bound_mm,
        witness: [
            Witness {
                occurrence: a.occurrence.clone(),
                point_mm: [wa[0], wa[1], za],
                feature: Some(names[0].to_owned()),
            },
            Witness {
                occurrence: b.occurrence.clone(),
                point_mm: [wb[0], wb[1], zb],
                feature: Some(names[1].to_owned()),
            },
        ],
    }
}

/// The least distance between two disjoint convex polygons and the pair of points realising it,
/// the first on `a`.
pub fn polygon_closest(a: &[[f64; 2]], b: &[[f64; 2]]) -> (f64, [f64; 2], [f64; 2]) {
    let mut best = (f64::INFINITY, [0.0; 2], [0.0; 2]);
    for p in a {
        for (s, e) in edges(b) {
            let q = closest_on_segment(*p, s, e);
            let d = (p[0] - q[0]).hypot(p[1] - q[1]);
            if d < best.0 {
                best = (d, *p, q);
            }
        }
    }
    for p in b {
        for (s, e) in edges(a) {
            let q = closest_on_segment(*p, s, e);
            let d = (p[0] - q[0]).hypot(p[1] - q[1]);
            if d < best.0 {
                best = (d, q, *p);
            }
        }
    }
    if best.0.is_finite() {
        best
    } else {
        (0.0, [0.0; 2], [0.0; 2])
    }
}

fn project(section: &[[f64; 2]], n: [f64; 2]) -> (f64, f64) {
    section
        .iter()
        .map(|v| v[0] * n[0] + v[1] * n[1])
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
            (lo.min(x), hi.max(x))
        })
}

fn support(section: &[[f64; 2]], n: [f64; 2]) -> [f64; 2] {
    section
        .iter()
        .copied()
        .reduce(|best, v| {
            if v[0] * n[0] + v[1] * n[1] > best[0] * n[0] + best[1] * n[1] {
                v
            } else {
                best
            }
        })
        .unwrap_or([0.0; 2])
}

/// The depth by which two overlapping sections interfere and a witness point on each, along the
/// shallowest edge normal of either.
fn penetration(a: &Placed, b: &Placed) -> (f64, [f64; 2], [f64; 2]) {
    let mut best = (f64::INFINITY, [0.0; 2], [0.0; 2]);
    for (p, q) in edges(&a.section_mm).chain(edges(&b.section_mm)) {
        let normal = [q[1] - p[1], p[0] - q[0]];
        let len = normal[0].hypot(normal[1]);
        if len == 0.0 {
            continue;
        }
        let n = [normal[0] / len, normal[1] / len];
        let (a0, a1) = project(&a.section_mm, n);
        let (b0, b1) = project(&b.section_mm, n);
        let (alo, ahi) = (a0 - a.round_mm, a1 + a.round_mm);
        let (blo, bhi) = (b0 - b.round_mm, b1 + b.round_mm);
        let depth = ahi.min(bhi) - alo.max(blo);
        if depth < best.0 {
            let forward = (ahi - blo) <= (bhi - alo);
            let dir = if forward { n } else { [-n[0], -n[1]] };
            let pa = support(&a.section_mm, dir);
            let pb = support(&b.section_mm, [-dir[0], -dir[1]]);
            best = (
                depth.max(0.0),
                [pa[0] + dir[0] * a.round_mm, pa[1] + dir[1] * a.round_mm],
                [pb[0] - dir[0] * b.round_mm, pb[1] - dir[1] * b.round_mm],
            );
        }
    }
    if best.0.is_finite() {
        best
    } else {
        (0.0, [0.0; 2], [0.0; 2])
    }
}

/// Narrows `[lo, hi]` to the parameters where one axis' intervals still overlap. `false` when the
/// axis separates the two for every parameter.
fn clip(lo: &mut f64, hi: &mut f64, speed: f64, lower: f64, upper: f64) -> bool {
    if speed == 0.0 {
        return lower <= 0.0 && 0.0 <= upper;
    }
    let (mut t0, mut t1) = (lower / speed, upper / speed);
    if speed < 0.0 {
        std::mem::swap(&mut t0, &mut t1);
    }
    *lo = lo.max(t0);
    *hi = hi.min(t1);
    *lo <= *hi
}

/// One axis of the pair: its unit direction in the section's plane (or the vertical axis), the
/// two grown intervals and the relative speed along it.
fn axes(a: &Placed, b: &Placed, delta: [f64; 3], pad: f64) -> Vec<(f64, f64, f64)> {
    let mut out = Vec::new();
    for (p, q) in edges(&a.section_mm).chain(edges(&b.section_mm)) {
        let normal = [q[1] - p[1], p[0] - q[0]];
        let len = normal[0].hypot(normal[1]);
        if len == 0.0 {
            continue;
        }
        let n = [normal[0] / len, normal[1] / len];
        let (a0, a1) = project(&a.section_mm, n);
        let (b0, b1) = project(&b.section_mm, n);
        let grow = a.round_mm + b.round_mm + pad;
        out.push((
            delta[0] * n[0] + delta[1] * n[1],
            b0 - a1 - grow,
            b1 - a0 + grow,
        ));
    }
    out.push((
        delta[2],
        b.z_mm[0] - a.z_mm[1] - pad,
        b.z_mm[1] - a.z_mm[0] + pad,
    ));
    out
}

/// The parameters of a straight translation `delta` over which the two bodies are within
/// `tolerance_mm`, exactly for sharp sections. The tolerance is applied on each axis, so a
/// diagonal approach is reported at most `tolerance_mm · (√3 − 1)` early, never late.
fn sweep(a: &Placed, b: &Placed, delta: [f64; 3], tolerance_mm: f64) -> Option<(f64, f64)> {
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    for (speed, lower, upper) in axes(a, b, delta, tolerance_mm) {
        if !clip(&mut lo, &mut hi, speed, lower, upper) {
            return None;
        }
    }
    Some((lo, hi))
}

/// The parameters a straight segment is refined at: every parameter where one axis' projections
/// start or stop overlapping, and the midpoints between them. For a translation of convex
/// sections these are the only places the limiting pair of features can change.
fn events(a: &Placed, b: &Placed, delta: [f64; 3]) -> Vec<f64> {
    let mut out = vec![0.0, 1.0];
    for (speed, lower, upper) in axes(a, b, delta, 0.0) {
        if speed == 0.0 {
            continue;
        }
        for t in [lower / speed, upper / speed] {
            if (0.0..=1.0).contains(&t) {
                out.push(t);
            }
        }
    }
    out.sort_by(f64::total_cmp);
    out.dedup_by(|x, y| (*x - *y).abs() < 1e-12);
    out.truncate(MAX_EVENTS);
    let mut with_mid = Vec::with_capacity(out.len() * 2);
    for pair in out.windows(2) {
        with_mid.push(pair[0]);
        with_mid.push((pair[0] + pair[1]) / 2.0);
    }
    if let Some(last) = out.last() {
        with_mid.push(*last);
    }
    with_mid
}

/// Inspects an insertion or removal path: the **first** collision along it and the least
/// clearance over it, checked apart from the static fit.
///
/// `path` holds the moving body's successive placements; `b` stands still. Between two poses of
/// the same turn the straight translation is solved, not sampled, so previewing only the endpoints
/// still finds a contact in between. A segment that also turns is checked at its endpoints, and
/// the bound is carried through the motion between them: no point of the body moves farther from
/// either endpoint than the segment's lever, its travel plus its reach times its turn, so the gap
/// in between is at least `(g₀ + g₁ − lever) / 2` where that is below both endpoint gaps. The
/// minimum's bound is widened until its interval reaches the lowest gap any segment admits, so a
/// turning segment that might touch in between reads as needing refinement, never as clear. An
/// empty path is the body at rest.
pub fn along_path(a: &Body, b: &Body, path: &[Transform], tolerance_mm: f64) -> PathResult {
    let rest = Placed::of(a);
    let other = Placed::of(b);
    if path.is_empty() {
        return PathResult {
            first_collision: None,
            minimum: clearance(&rest, &other),
            travel_mm: None,
        };
    }
    let poses: Vec<Placed> = path.iter().map(|t| rest.moved(t)).collect();
    let mut minimum: Option<Clearance> = None;
    // The lowest gap any pose or segment admits: the minimum's interval reaches down to it.
    let mut floor = f64::INFINITY;
    let mut first: Option<(usize, Clearance)> = None;
    let mut travel_mm = None;
    let mut travelled = 0.0_f64;
    for (i, pose) in poses.iter().enumerate() {
        let here = clearance(pose, &other);
        if first.is_none() && here.gap_mm <= tolerance_mm {
            travel_mm = Some(travelled);
            first = Some((i, here.clone()));
        }
        floor = floor.min(here.gap_mm - here.bound_mm);
        let (here_gap, here_bound) = (here.gap_mm, here.bound_mm);
        keep_least(&mut minimum, here);
        let (Some(next), Some(next_pose)) = (path.get(i + 1), poses.get(i + 1)) else {
            continue;
        };
        let straight = next.yaw_rad == path[i].yaw_rad;
        let delta = [
            next.offset_mm[0] - path[i].offset_mm[0],
            next.offset_mm[1] - path[i].offset_mm[1],
            next.offset_mm[2] - path[i].offset_mm[2],
        ];
        let length = delta[0].hypot(delta[1]).hypot(delta[2]);
        if straight {
            for t in events(pose, &other, delta) {
                let at = pose.moved(&Transform::translate([
                    delta[0] * t,
                    delta[1] * t,
                    delta[2] * t,
                ]));
                let c = clearance(&at, &other);
                floor = floor.min(c.gap_mm - c.bound_mm);
                keep_least(&mut minimum, c);
            }
            if first.is_none()
                && let Some((enter, _)) = sweep(pose, &other, delta, tolerance_mm)
            {
                let enter = enter.clamp(0.0, 1.0);
                let at = pose.moved(&Transform::translate([
                    delta[0] * enter,
                    delta[1] * enter,
                    delta[2] * enter,
                ]));
                travel_mm = Some(travelled + enter * length);
                first = Some((i, clearance(&at, &other)));
            }
        } else {
            let there = clearance(next_pose, &other);
            // No point moves farther than the lever from either end of the segment.
            let lever = length + rest.reach_mm * (next.yaw_rad - path[i].yaw_rad).abs();
            let between = (here_gap + there.gap_mm - lever) / 2.0;
            let bound = here_bound.max(there.bound_mm);
            floor = floor
                .min(there.gap_mm - there.bound_mm)
                .min(between - bound);
            keep_least(&mut minimum, there);
        }
        travelled += length;
    }
    let mut minimum = minimum.unwrap_or_else(|| clearance(&rest, &other));
    if floor.is_finite() {
        minimum.bound_mm = minimum.bound_mm.max(minimum.gap_mm - floor);
    }
    PathResult {
        first_collision: first,
        minimum,
        travel_mm,
    }
}

fn keep_least(best: &mut Option<Clearance>, candidate: Clearance) {
    match best {
        Some(current) if current.gap_mm <= candidate.gap_mm => (),
        _ => *best = Some(candidate),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exact_finish::evaluate;
    use lince_scene::doc::finish::Feature;

    const R: f64 = 0.02;

    fn assembly() -> Vec<Body> {
        let bodies = two_hundred();
        // The same part as the exact adapter evaluates it.
        let solid = evaluate(&[
            Feature::Block {
                size: [0.3, 0.2, 0.1],
            },
            Feature::Fillet { radius: R },
        ])
        .expect("a rounded part");
        assert_eq!(Body::of(&solid, bodies[0].at), bodies[0]);
        bodies
    }

    #[test]
    fn the_interval_holds_the_exact_distance() {
        let bodies = assembly();
        for (a, b) in [(0, 21), (0, 1), (0, 20), (5, 6), (0, 199)] {
            let (lower, upper) = interval(&bodies[a], &bodies[b], 1);
            let exact = exact_distance(&bodies[a], &bodies[b]);
            assert!(lower <= exact + 1e-12 && exact <= upper + 1e-12, "{a} {b}");
        }
        // Diagonal corners of touching parts: the rounds keep them √2·2R − 2R apart.
        let diagonal = exact_distance(&bodies[0], &bodies[21]);
        assert!((diagonal - (2.0 * R * std::f64::consts::SQRT_2 - 2.0 * R)).abs() < 1e-12);
    }

    /// Completion check 2: in an assembly of 200 parts only the pairs whose interval straddles
    /// the clearance reach the kernel, counted against every pair checked by brute force.
    #[test]
    fn only_straddling_pairs_reach_the_kernel() {
        let bodies = assembly();
        assert_eq!(bodies.len(), 200);
        let report = check(&bodies, CLEARANCE, 1);
        let mut candidates = 0;
        let mut straddling = 0;
        for i in 0..bodies.len() {
            for j in i + 1..bodies.len() {
                let (a, b) = (&bodies[i], &bodies[j]);
                let (alo, ahi) = a.bounds(CLEARANCE / 2.0);
                if !meet(
                    &(alo, ahi),
                    &b.bounds(CLEARANCE / 2.0).0,
                    &b.bounds(CLEARANCE / 2.0).1,
                ) {
                    assert!(exact_distance(a, b) > CLEARANCE, "{i} {j}");
                    continue;
                }
                candidates += 1;
                let (lower, upper) = interval(a, b, 1);
                if lower <= CLEARANCE && CLEARANCE <= upper {
                    straddling += 1;
                }
            }
        }
        // Touching faces: 2 × 10 along x and 20 along y; the four diagonals of the touching
        // corner block straddle.
        assert_eq!((report.candidates, candidates), (44, 44));
        assert_eq!((report.kernel_calls, straddling), (4, 4));
        assert!(
            report
                .pairs
                .iter()
                .filter(|p| p.exact.is_some())
                .all(|p| p.verdict == Verdict::KernelClose)
        );
        assert_eq!(report.close(), 44);
        // A finer tessellation narrows the intervals: no pair needs the kernel.
        assert_eq!(check(&bodies, CLEARANCE, 8).kernel_calls, 0);
    }
}
