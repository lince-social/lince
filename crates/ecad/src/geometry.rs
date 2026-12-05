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
