//! Exact contact between pieces of copper, independent of any net attribute.
//!
//! A piece is either a capsule — a round-ended segment, which covers a circular land, a track
//! and a via barrel — or a simple polygon, which covers a rectangular, oval, rounded or custom
//! land and a copper region. Two pieces touch when their closed areas meet **and** their layer
//! spans overlap, so a crossing on two faces is not contact and a via that spans both is.
use crate::rules::Object;
use crate::{Id, Point};

/// The area a piece of copper covers in the board plane.
#[derive(Clone, Debug)]
pub(crate) enum Form {
    /// A segment of full width `width`; `a == b` is a disc of that diameter.
    Capsule { a: Point, b: Point, width: i64 },
    /// A simple closed ring, at least three vertices.
    Polygon { points: Vec<Point> },
}

/// One piece of physical copper on an inclusive span of copper layer indices.
#[derive(Clone, Debug)]
pub(crate) struct Piece {
    pub object: Object,
    pub net: Option<Id>,
    pub span: (usize, usize),
    pub form: Form,
}

impl Form {
    /// The axis-aligned bounds of the area, as floating point nanometres.
    pub(crate) fn bounds(&self) -> ([f64; 2], [f64; 2]) {
        match self {
            Form::Capsule { a, b, width } => {
                let r = *width as f64 / 2.;
                (
                    std::array::from_fn(|i| a[i].min(b[i]) as f64 - r),
                    std::array::from_fn(|i| a[i].max(b[i]) as f64 + r),
                )
            }
            Form::Polygon { points } => {
                let low = std::array::from_fn(|i| {
                    points.iter().map(|p| p[i]).min().unwrap_or(0) as f64
                });
                let high = std::array::from_fn(|i| {
                    points.iter().map(|p| p[i]).max().unwrap_or(0) as f64
                });
                (low, high)
            }
        }
    }
    /// Whether the two closed areas meet.
    pub(crate) fn touches(&self, other: &Form) -> bool {
        match (self, other) {
            (
                Form::Capsule { a, b, width },
                Form::Capsule {
                    a: c,
                    b: d,
                    width: s,
                },
            ) => segment_distance(*a, *b, *c, *d) <= (*width as f64 + *s as f64) / 2.,
            (Form::Polygon { points }, Form::Capsule { a, b, width })
            | (Form::Capsule { a, b, width }, Form::Polygon { points }) => {
                let reach = *width as f64 / 2.;
                if inside(points, *a) || inside(points, *b) {
                    return true;
                }
                edges(points).any(|(p, q)| segment_distance(p, q, *a, *b) <= reach)
            }
            (Form::Polygon { points }, Form::Polygon { points: other }) => {
                points.first().is_some_and(|p| inside(other, *p))
                    || other.first().is_some_and(|p| inside(points, *p))
                    || edges(points)
                        .any(|(a, b)| edges(other).any(|(c, d)| segments_cross(a, b, c, d)))
            }
        }
    }
}

impl Piece {
    /// Whether the pieces share copper: overlapping layer spans and meeting areas.
    pub(crate) fn touches(&self, other: &Piece) -> bool {
        if self.span.1 < other.span.0 || other.span.1 < self.span.0 {
            return false;
        }
        let (alow, ahigh) = self.form.bounds();
        let (blow, bhigh) = other.form.bounds();
        if (0..2).any(|i| ahigh[i] < blow[i] || bhigh[i] < alow[i]) {
            return false;
        }
        self.form.touches(&other.form)
    }
}

fn edges(points: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    (0..points.len()).map(move |i| (points[i], points[(i + 1) % points.len()]))
}

fn cross(a: Point, b: Point, c: Point) -> i128 {
    i128::from(b[0] - a[0]) * i128::from(c[1] - a[1])
        - i128::from(b[1] - a[1]) * i128::from(c[0] - a[0])
}

/// Whether the closed segments `ab` and `cd` have a common point.
pub(crate) fn segments_cross(a: Point, b: Point, c: Point, d: Point) -> bool {
    (0..2).all(|i| a[i].min(b[i]) <= c[i].max(d[i]) && c[i].min(d[i]) <= a[i].max(b[i]))
        && cross(a, b, c).signum() * cross(a, b, d).signum() <= 0
        && cross(c, d, a).signum() * cross(c, d, b).signum() <= 0
}

/// The distance between two closed segments, zero where they meet.
pub(crate) fn segment_distance(a: Point, b: Point, c: Point, d: Point) -> f64 {
    if segments_cross(a, b, c, d) {
        return 0.;
    }
    [
        point_segment(a, c, d),
        point_segment(b, c, d),
        point_segment(c, a, b),
        point_segment(d, a, b),
    ]
    .into_iter()
    .fold(f64::INFINITY, f64::min)
}

/// The distance from `p` to the closed segment `ab`.
pub(crate) fn point_segment(p: Point, a: Point, b: Point) -> f64 {
    let (x, y) = ((p[0] - a[0]) as f64, (p[1] - a[1]) as f64);
    let (dx, dy) = ((b[0] - a[0]) as f64, (b[1] - a[1]) as f64);
    let t = if dx == 0. && dy == 0. {
        0.
    } else {
        ((x * dx + y * dy) / (dx * dx + dy * dy)).clamp(0., 1.)
    };
    (x - t * dx).hypot(y - t * dy)
}

/// Whether `p` lies inside or on the ring `points`, by crossing number.
pub(crate) fn inside(points: &[Point], p: Point) -> bool {
    if points.len() < 3 {
        return false;
    }
    let mut within = false;
    for (a, b) in edges(points) {
        if point_segment(p, a, b) == 0. {
            return true;
        }
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let side = cross(a, b, p);
            if (side > 0) == (b[1] > a[1]) {
                within = !within;
            }
        }
    }
    within
}
