//! Copper areas in board nanometres, and the exact distance between two of them.
//!
//! A [`Land`] is a round-ended segment: a circular pad, a track, a via barrel or one zero-width
//! edge of a copper region. [`Land::spacing`] measures two of those exactly. A land that is not
//! round carries its real board polygon beside it, and [`spacing_with`] measures polygon to
//! polygon or polygon to capsule, so a clearance to a rectangular pad's corner reads as the
//! corner rather than as the inscribed width.
use crate::rules::Object;
use crate::{Point, Side};
use rstar::{AABB, RTreeObject};

pub(crate) struct Land {
    pub id: Object,
    pub net: Option<u64>,
    pub side: Side,
    pub start: Point,
    pub end: Point,
    pub diameter: i64,
    pub drill: i64,
}
impl Land {
    pub fn bounds(&self, gap: i64) -> AABB<[f64; 2]> {
        let r = self.diameter as f64 / 2. + gap as f64;
        let low = std::array::from_fn(|i| self.start[i].min(self.end[i]) as f64 - r);
        let high = std::array::from_fn(|i| self.start[i].max(self.end[i]) as f64 + r);
        AABB::from_corners(low, high)
    }
    pub fn spacing(&self, other: &Land) -> (f64, Point) {
        let (a, b, c, d) = (self.start, self.end, other.start, other.end);
        if intersects(a, b, c, d) {
            let denom = cross(a, b, d) - cross(a, b, c);
            let q = if denom != 0 {
                let t = cross(c, d, a) as f64 / denom as f64;
                std::array::from_fn(|i| (a[i] as f64 + t * (b[i] - a[i]) as f64).round() as i64)
            } else {
                // Collinear overlap includes at least one of the four endpoints.
                [a, b, c, d]
                    .into_iter()
                    .find(|p| intersects(*p, *p, a, b) && intersects(*p, *p, c, d))
                    .unwrap()
            };
            return (-((self.diameter + other.diameter) as f64) / 2., q);
        }
        let candidates = [
            (a, c, d, false),
            (b, c, d, false),
            (c, a, b, true),
            (d, a, b, true),
        ];
        let (distance, left, right) = candidates
            .into_iter()
            .map(|(point, u, v, swap)| {
                let projected = closest(point, u, v);
                let at = point.map(|v| v as f64);
                let dist = (at[0] - projected[0]).hypot(at[1] - projected[1]);
                if swap {
                    (dist, projected, at)
                } else {
                    (dist, at, projected)
                }
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap();
        // The repair marker is midway between the nearest facing copper edges.
        let r1 = self.diameter as f64 / 2.;
        let r2 = other.diameter as f64 / 2.;
        let t = ((distance + r1 - r2) / (2. * distance)).clamp(0., 1.);
        let location = std::array::from_fn(|i| (left[i] + (right[i] - left[i]) * t).round() as i64);
        (distance - r1 - r2, location)
    }
}
pub struct Indexed(pub usize, pub AABB<[f64; 2]>);
impl RTreeObject for Indexed {
    type Envelope = AABB<[f64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        self.1
    }
}

fn cross(a: Point, b: Point, c: Point) -> i128 {
    i128::from(b[0] - a[0]) * i128::from(c[1] - a[1])
        - i128::from(b[1] - a[1]) * i128::from(c[0] - a[0])
}
fn intersects(a: Point, b: Point, c: Point, d: Point) -> bool {
    (0..2).all(|i| a[i].min(b[i]) <= c[i].max(d[i]) && c[i].min(d[i]) <= a[i].max(b[i]))
        && cross(a, b, c).signum() * cross(a, b, d).signum() <= 0
        && cross(c, d, a).signum() * cross(c, d, b).signum() <= 0
}
fn closest(p: Point, a: Point, b: Point) -> [f64; 2] {
    let x = (p[0] - a[0]) as f64;
    let y = (p[1] - a[1]) as f64;
    let dx = (b[0] - a[0]) as f64;
    let dy = (b[1] - a[1]) as f64;
    let t = if dx == 0. && dy == 0. {
        0.
    } else {
        ((x * dx + y * dy) / (dx * dx + dy * dy)).clamp(0., 1.)
    };
    [a[0] as f64 + t * dx, a[1] as f64 + t * dy]
}

pub struct Sets(Vec<usize>);
impl Sets {
    pub fn new(n: usize) -> Self {
        Self((0..n).collect())
    }
    pub fn root(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }
    pub fn join(&mut self, i: usize, j: usize) {
        let a = self.root(i);
        let b = self.root(j);
        self.0[b] = a;
    }
}

/// The bounds of a land that carries a real outline: the polygon's own box when there is one,
/// the round-ended segment's box otherwise. A rectangular land is wider at its corner than its
/// inscribed width, so the broad phase has to see the polygon or it would drop the pair before
/// the exact measure ever runs.
pub fn bounds_of(land: &Land, outline: &[Point], gap: i64) -> AABB<[f64; 2]> {
    if outline.len() < 3 {
        return land.bounds(gap);
    }
    let g = gap as f64;
    let low = std::array::from_fn(|i| outline.iter().map(|p| p[i]).min().unwrap_or(0) as f64 - g);
    let high = std::array::from_fn(|i| outline.iter().map(|p| p[i]).max().unwrap_or(0) as f64 + g);
    AABB::from_corners(low, high)
}

/// The true minimum distance between two pieces of copper, negative where they overlap, with
/// the repair marker midway between the nearest facing edges.
///
/// An empty outline means the round-ended segment in the land already is the exact copper: a
/// circular pad, a track or a via barrel. A non-empty one is the land's real board polygon, and
/// then the measure is polygon to polygon or polygon to capsule, so a clearance to a corner
/// reads as the corner and not as the inscribed width.
pub fn spacing_with(a: &Land, a_outline: &[Point], b: &Land, b_outline: &[Point]) -> (f64, Point) {
    if a_outline.len() < 3 && b_outline.len() < 3 {
        return a.spacing(b);
    }
    let (a_edges, a_reach) = ring(a, a_outline);
    let (b_edges, b_reach) = ring(b, b_outline);
    let mut best = (f64::INFINITY, [0., 0.], [0., 0.]);
    for &(p, q) in &a_edges {
        for &(u, v) in &b_edges {
            let found = closest_pair(p, q, u, v);
            if found.0 < best.0 {
                best = found;
            }
        }
    }
    let (edge, left, right) = best;
    // The repair marker is midway between the nearest facing copper edges.
    let t = if edge > 0. {
        ((edge + a_reach - b_reach) / (2. * edge)).clamp(0., 1.)
    } else {
        0.5
    };
    let location = std::array::from_fn(|i| (left[i] + (right[i] - left[i]) * t).round() as i64);
    let gap = edge - a_reach - b_reach;
    // One area wholly inside the other has a positive edge distance and no clearance at all.
    let swallowed = (a_outline.len() >= 3 && contains(a_outline, probe(b, b_outline)))
        || (b_outline.len() >= 3 && contains(b_outline, probe(a, a_outline)));
    (if swallowed { -gap.abs() } else { gap }, location)
}

/// The boundary of a land as closed segments, and how far its copper reaches beyond them: a
/// polygon reaches nothing, a round-ended segment reaches its own radius.
fn ring(land: &Land, outline: &[Point]) -> (Vec<(Point, Point)>, f64) {
    if outline.len() >= 3 {
        let edges = (0..outline.len())
            .map(|i| (outline[i], outline[(i + 1) % outline.len()]))
            .collect();
        (edges, 0.)
    } else {
        (vec![(land.start, land.end)], land.diameter as f64 / 2.)
    }
}
/// A point certain to lie in a land's area, for the containment test.
fn probe(land: &Land, outline: &[Point]) -> Point {
    outline.first().copied().unwrap_or(land.start)
}

/// The nearest pair of points of two closed segments, with the distance between them.
fn closest_pair(a: Point, b: Point, c: Point, d: Point) -> (f64, [f64; 2], [f64; 2]) {
    if intersects(a, b, c, d) {
        let p = meeting(a, b, c, d);
        return (0., p, p);
    }
    let candidates = [
        (a, c, d, false),
        (b, c, d, false),
        (c, a, b, true),
        (d, a, b, true),
    ];
    candidates
        .into_iter()
        .map(|(point, u, v, swap)| {
            let projected = closest(point, u, v);
            let at = point.map(|v| v as f64);
            let dist = (at[0] - projected[0]).hypot(at[1] - projected[1]);
            if swap {
                (dist, projected, at)
            } else {
                (dist, at, projected)
            }
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap_or((f64::INFINITY, [0., 0.], [0., 0.]))
}

/// A common point of two meeting segments.
fn meeting(a: Point, b: Point, c: Point, d: Point) -> [f64; 2] {
    let denom = cross(a, b, d) - cross(a, b, c);
    if denom != 0 {
        let t = cross(c, d, a) as f64 / denom as f64;
        return std::array::from_fn(|i| a[i] as f64 + t * (b[i] - a[i]) as f64);
    }
    // Collinear overlap includes at least one of the four endpoints.
    [a, b, c, d]
        .into_iter()
        .find(|p| intersects(*p, *p, a, b) && intersects(*p, *p, c, d))
        .unwrap_or(a)
        .map(|v| v as f64)
}

/// Whether `p` lies inside or on the ring `points`.
fn contains(points: &[Point], p: Point) -> bool {
    crate::routing::physical::inside(points, p)
}
