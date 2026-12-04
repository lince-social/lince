//! Plane geometry of Areas and cards: frames, drawn shapes, distances.
//!
//! Everything here is in the plane of the canvas (x, y). Shapes live in their Area's frame:
//! origin at the Area's centre, axes turned by the Area's angle.

use lince_wire::Shape;
use std::sync::Arc;

pub type V2 = [f64; 2];

#[inline]
pub fn sub(a: V2, b: V2) -> V2 {
    [a[0] - b[0], a[1] - b[1]]
}

#[inline]
pub fn add(a: V2, b: V2) -> V2 {
    [a[0] + b[0], a[1] + b[1]]
}

#[inline]
pub fn scale(a: V2, s: f64) -> V2 {
    [a[0] * s, a[1] * s]
}

#[inline]
pub fn dot(a: V2, b: V2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

#[inline]
pub fn len(a: V2) -> f64 {
    dot(a, a).sqrt()
}

/// An Area's frame: where its centre is and how it is turned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub centre: V2,
    pub cos: f64,
    pub sin: f64,
}

impl Frame {
    pub fn new(centre: V2, angle: f64) -> Frame {
        let (sin, cos) = angle.sin_cos();
        Frame { centre, cos, sin }
    }

    /// World point → frame coordinates.
    #[inline]
    pub fn to_local(&self, p: V2) -> V2 {
        let d = sub(p, self.centre);
        [
            d[0] * self.cos + d[1] * self.sin,
            -d[0] * self.sin + d[1] * self.cos,
        ]
    }

    /// Frame coordinates → world point.
    #[inline]
    pub fn to_world(&self, l: V2) -> V2 {
        add(self.centre, self.dir_to_world(l))
    }

    /// Frame direction → world direction.
    #[inline]
    pub fn dir_to_world(&self, l: V2) -> V2 {
        [
            l[0] * self.cos - l[1] * self.sin,
            l[0] * self.sin + l[1] * self.cos,
        ]
    }
}

/// Axis-aligned box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: V2,
    pub max: V2,
}

impl Aabb {
    pub fn from_points(pts: impl IntoIterator<Item = V2>) -> Aabb {
        let mut b = Aabb {
            min: [f64::INFINITY; 2],
            max: [f64::NEG_INFINITY; 2],
        };
        for p in pts {
            b.min = [b.min[0].min(p[0]), b.min[1].min(p[1])];
            b.max = [b.max[0].max(p[0]), b.max[1].max(p[1])];
        }
        b
    }

    #[inline]
    pub fn contains(&self, p: V2) -> bool {
        p[0] >= self.min[0] && p[0] <= self.max[0] && p[1] >= self.min[1] && p[1] <= self.max[1]
    }

    pub fn grown(&self, r: f64) -> Aabb {
        Aabb {
            min: [self.min[0] - r, self.min[1] - r],
            max: [self.max[0] + r, self.max[1] + r],
        }
    }

    pub fn union(&self, o: &Aabb) -> Aabb {
        Aabb {
            min: [self.min[0].min(o.min[0]), self.min[1].min(o.min[1])],
            max: [self.max[0].max(o.max[0]), self.max[1].max(o.max[1])],
        }
    }

    pub fn size(&self) -> V2 {
        sub(self.max, self.min)
    }

    /// The box of this box's corners after a frame takes them to the world.
    pub fn through(&self, f: &Frame) -> Aabb {
        Aabb::from_points([
            f.to_world(self.min),
            f.to_world([self.max[0], self.min[1]]),
            f.to_world(self.max),
            f.to_world([self.min[0], self.max[1]]),
        ])
    }
}

/// Distance from the centre of an axis-aligned box to its boundary along the unit direction
/// `dir`: where the line between two card centres leaves the card (R25; the `Edge` primitive
/// draws a link from the same construction).
#[inline]
pub fn box_edge_distance(half: V2, dir: V2) -> f64 {
    let ax = dir[0].abs();
    let ay = dir[1].abs();
    let tx = if ax > 1e-12 {
        half[0] / ax
    } else {
        f64::INFINITY
    };
    let ty = if ay > 1e-12 {
        half[1] / ay
    } else {
        f64::INFINITY
    };
    let t = tx.min(ty);
    if t.is_finite() { t } else { 0.0 }
}

/// Closest point of the segment `a`–`b` to `p`.
#[inline]
fn closest_on_segment(p: V2, a: V2, b: V2) -> V2 {
    let ab = sub(b, a);
    let l2 = dot(ab, ab);
    if l2 <= 1e-24 {
        return a;
    }
    let t = (dot(sub(p, a), ab) / l2).clamp(0.0, 1.0);
    add(a, scale(ab, t))
}

/// A drawn shape, prepared for repeated tests.
#[derive(Clone, Debug, PartialEq)]
pub enum ShapeGeom {
    Rect { half: V2 },
    Ellipse { half: V2 },
    Polygon { pts: Arc<[V2]>, bounds: Aabb },
}

impl ShapeGeom {
    pub fn new(shape: &Shape) -> ShapeGeom {
        let pos = |v: f64| if v.is_finite() { v.abs().max(0.5) } else { 0.5 };
        match shape {
            Shape::Rect { half } => ShapeGeom::Rect {
                half: [pos(half[0]), pos(half[1])],
            },
            Shape::Ellipse { half } => ShapeGeom::Ellipse {
                half: [pos(half[0]), pos(half[1])],
            },
            Shape::Polygon(pts) if pts.len() >= 3 => {
                let bounds = Aabb::from_points(pts.iter().copied());
                ShapeGeom::Polygon {
                    pts: pts.clone(),
                    bounds,
                }
            }
            Shape::Polygon(_) => ShapeGeom::Rect { half: [0.5, 0.5] },
        }
    }

    /// Bounds in the Area's frame.
    pub fn bounds(&self) -> Aabb {
        match self {
            ShapeGeom::Rect { half } | ShapeGeom::Ellipse { half } => Aabb {
                min: [-half[0], -half[1]],
                max: *half,
            },
            ShapeGeom::Polygon { bounds, .. } => *bounds,
        }
    }

    /// R: half the smaller side of the shape's bounds (R45).
    pub fn half_smaller_side(&self) -> f64 {
        let s = self.bounds().size();
        (s[0].min(s[1]) * 0.5).max(0.5)
    }

    /// Half the larger side of the shape's bounds.
    pub fn half_larger_side(&self) -> f64 {
        let s = self.bounds().size();
        (s[0].max(s[1]) * 0.5).max(0.5)
    }

    /// Is the frame point `l` inside? With `exclude_right`, points on the right edge are outside
    /// (two columns side by side never both contain a card on their shared edge, `05z` §2).
    pub fn inside(&self, l: V2, exclude_right: bool) -> bool {
        match self {
            ShapeGeom::Rect { half } => {
                let in_x = if exclude_right {
                    l[0] >= -half[0] && l[0] < half[0]
                } else {
                    l[0].abs() <= half[0]
                };
                in_x && l[1].abs() <= half[1]
            }
            ShapeGeom::Ellipse { half } => {
                let q = (l[0] / half[0]).powi(2) + (l[1] / half[1]).powi(2);
                if exclude_right && l[0] > 0.0 {
                    q < 1.0
                } else {
                    q <= 1.0
                }
            }
            ShapeGeom::Polygon { pts, bounds } => {
                if !bounds.contains(l) {
                    return false;
                }
                let mut inside = false;
                let n = pts.len();
                let mut j = n - 1;
                for i in 0..n {
                    let (a, b) = (pts[i], pts[j]);
                    if (a[1] > l[1]) != (b[1] > l[1]) {
                        let x = a[0] + (l[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
                        if l[0] < x {
                            inside = !inside;
                        }
                    }
                    j = i;
                }
                if !inside && !exclude_right {
                    inside = self.boundary_distance(l) <= 1e-9;
                }
                inside
            }
        }
    }

    /// Distance from the frame point `l` to the closed shape: 0 inside.
    pub fn distance(&self, l: V2) -> f64 {
        match self {
            ShapeGeom::Rect { half } => {
                let dx = (l[0].abs() - half[0]).max(0.0);
                let dy = (l[1].abs() - half[1]).max(0.0);
                (dx * dx + dy * dy).sqrt()
            }
            ShapeGeom::Ellipse { half } => {
                let k0 = len([l[0] / half[0], l[1] / half[1]]);
                if k0 <= 1.0 {
                    return 0.0;
                }
                let k1 = len([l[0] / (half[0] * half[0]), l[1] / (half[1] * half[1])]);
                if k1 <= 1e-24 {
                    0.0
                } else {
                    k0 * (k0 - 1.0) / k1
                }
            }
            ShapeGeom::Polygon { .. } => {
                if self.inside(l, false) {
                    0.0
                } else {
                    self.boundary_distance(l)
                }
            }
        }
    }

    fn boundary_distance(&self, l: V2) -> f64 {
        len(sub(l, self.nearest_boundary_point(l)))
    }

    /// The point of the shape's boundary nearest to `l`.
    pub fn nearest_boundary_point(&self, l: V2) -> V2 {
        match self {
            ShapeGeom::Rect { half } => {
                let c = [l[0].clamp(-half[0], half[0]), l[1].clamp(-half[1], half[1])];
                if c != l {
                    return c;
                }
                let dx = half[0] - l[0].abs();
                let dy = half[1] - l[1].abs();
                if dx < dy {
                    [half[0].copysign(l[0]), l[1]]
                } else {
                    [l[0], half[1].copysign(l[1])]
                }
            }
            ShapeGeom::Ellipse { half } => {
                let k = len([l[0] / half[0], l[1] / half[1]]);
                if k <= 1e-12 {
                    [half[0], 0.0]
                } else {
                    scale(l, 1.0 / k)
                }
            }
            ShapeGeom::Polygon { pts, .. } => {
                let n = pts.len();
                let mut best = pts[0];
                let mut best_d = f64::INFINITY;
                let mut j = n - 1;
                for i in 0..n {
                    let c = closest_on_segment(l, pts[j], pts[i]);
                    let d = dot(sub(c, l), sub(c, l));
                    if d < best_d {
                        best_d = d;
                        best = c;
                    }
                    j = i;
                }
                best
            }
        }
    }

    /// The default target of an Area's forces in its frame: its centre, or — for a concave
    /// shape whose centre lies outside it — the nearest point inside (R45).
    pub fn default_target(&self) -> V2 {
        if self.inside([0.0, 0.0], false) {
            [0.0, 0.0]
        } else {
            self.nearest_boundary_point([0.0, 0.0])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poly(pts: &[V2]) -> ShapeGeom {
        ShapeGeom::new(&Shape::Polygon(pts.to_vec().into()))
    }

    #[test]
    fn frame_round_trip_and_rotation() {
        let f = Frame::new([100.0, 50.0], std::f64::consts::FRAC_PI_2);
        let l = f.to_local([100.0, 60.0]);
        assert!((l[0] - 10.0).abs() < 1e-12 && l[1].abs() < 1e-12, "{l:?}");
        let w = f.to_world([3.0, -4.0]);
        let back = f.to_local(w);
        assert!((back[0] - 3.0).abs() < 1e-12 && (back[1] + 4.0).abs() < 1e-12);
    }

    #[test]
    fn rect_right_edge_rule() {
        let r = ShapeGeom::new(&Shape::Rect {
            half: [100.0, 50.0],
        });
        assert!(r.inside([100.0, 0.0], false));
        assert!(
            !r.inside([100.0, 0.0], true),
            "the right edge is excluded when asked"
        );
        assert!(r.inside([-100.0, 0.0], true), "the left edge stays inside");
        let left = Frame::new([0.0, 0.0], 0.0);
        let right = Frame::new([200.0, 0.0], 0.0);
        let p = [100.0, 10.0];
        let a = r.inside(left.to_local(p), true);
        let b = r.inside(right.to_local(p), true);
        assert!(a ^ b && b);
    }

    #[test]
    fn ellipse_inside_and_distance() {
        let c = ShapeGeom::new(&Shape::Ellipse {
            half: [200.0, 200.0],
        });
        assert!(c.inside([141.0, 141.0], false));
        assert!(!c.inside([142.0, 142.0], false));
        assert!(
            (c.distance([300.0, 0.0]) - 100.0).abs() < 1e-9,
            "exact on a circle"
        );
        assert_eq!(c.distance([10.0, 10.0]), 0.0);
        assert_eq!(c.half_smaller_side(), 200.0);
    }

    #[test]
    fn polygon_inside_distance_and_concave_target() {
        let l = poly(&[
            [-100.0, -100.0],
            [100.0, -100.0],
            [100.0, -60.0],
            [-60.0, -60.0],
            [-60.0, 100.0],
            [-100.0, 100.0],
        ]);
        assert!(l.inside([-80.0, 0.0], false));
        assert!(
            !l.inside([0.0, 0.0], false),
            "the centre lies outside the L"
        );
        let t = l.default_target();
        assert!(
            l.inside(t, false),
            "the target is the nearest point inside: {t:?}"
        );
        assert!((t[0] - -60.0).abs() < 1e-9 || (t[1] - -60.0).abs() < 1e-9);
        assert!((l.distance([0.0, 0.0]) - 60.0).abs() < 1e-9);
        assert!(l.inside([100.0, -80.0], false));
        assert!(!l.inside([100.0, -80.0], true));
    }

    #[test]
    fn box_edge_distance_matches_the_example_of_05g() {
        assert!((box_edge_distance([160.0, 48.0], [1.0, 0.0]) - 160.0).abs() < 1e-12);
        assert!((box_edge_distance([160.0, 48.0], [0.0, -1.0]) - 48.0).abs() < 1e-12);
        let d = std::f64::consts::FRAC_1_SQRT_2;
        assert!((box_edge_distance([160.0, 48.0], [d, d]) - 48.0 / d).abs() < 1e-9);
    }

    #[test]
    fn rotated_bounds() {
        let f = Frame::new([0.0, 0.0], std::f64::consts::FRAC_PI_4);
        let b = Aabb {
            min: [-10.0, -10.0],
            max: [10.0, 10.0],
        }
        .through(&f);
        let e = 10.0 * std::f64::consts::SQRT_2;
        assert!((b.max[0] - e).abs() < 1e-9 && (b.min[1] + e).abs() < 1e-9);
    }
}
