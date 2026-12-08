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
}

impl Body {
    /// `solid` standing with its bottom face's centre at `at`.
    pub fn of(solid: &Solid, at: [f64; 3]) -> Body {
        Body {
            at: [at[0] + solid.swept / 2.0, at[1], at[2]],
            half: [solid.size[0] / 2.0, solid.size[1] / 2.0],
            height: solid.size[2],
            edge: solid.edge,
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

fn segment_distance(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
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
        })
        .collect()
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
