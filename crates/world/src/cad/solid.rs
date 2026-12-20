//! The solid geometry of a part, independent of any kernel (Ailuros 04, "Build solids by
//! extrusion, revolution, Boolean operations, drilling, rounding, shelling and patterns. Support
//! several bodies, named datums and sections.").
//!
//! [`super::history`] stays the design authority: its ordered features, named dimensions and
//! persistent references decide *what* the part is. A rebuild lowers every live feature into one
//! [`Program`] ([`super::history::Built::program`]): plain geometry with every parameter resolved,
//! every profile closed and every face chosen by a point and a normal, never by a kernel's own
//! face index. A kernel evaluates the program in a confined worker under the one method
//! [`METHOD`] and answers an [`Evaluation`]; whichever kernel stands behind that method, the
//! program and the answer are these types, so the kernel can change without the part changing.
//!
//! - **Profiles** ([`region_of`]) are the closed outlines of a drawing ([`super::sketch`]): its
//!   lines, arcs and circles joined end to end into loops, the largest the outline and the others
//!   holes in it. An open end, a branch, a crossing or a hole outside the outline is refused by
//!   name.
//! - **Bodies** are keyed by the feature that made them. A Boolean consumes its two bodies and
//!   makes one; every other body stays, so a part may hold several.
//! - **Sections** cut every live body at the end of the program, each by a plane.
//! - **Exact plane measures** ([`Loop::moments`], [`Region::area`], [`Region::centroid`]) are the
//!   area and first moments of a profile by Green's theorem over its exact lines and arcs, with no
//!   tessellation.
//!
//! Lengths are millimetres, angles in a [`Step`] degrees, angles in a [`Segment`] radians.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use serde::{Deserialize, Serialize};

use super::sketch::{Analysis, Curve, Drawing, SNAP_MM};

/// The one worker method that evaluates a [`Program`]: input the program's JSON, answer an
/// [`Evaluation`]'s JSON.
pub const METHOD: &str = "cad.solids/1";
/// The encoding of a [`Program`] and of its [`Evaluation`].
pub const SCHEMA: &str = "ailuros.solids/1";
/// The most steps one program may hold: a history holds at most this many features, and a
/// pattern places at most 64 copies.
pub const MAX_STEPS: usize = 8192;
/// The most segments one region may hold.
pub const MAX_SEGMENTS: usize = 1024;
/// The most sections one program may cut.
pub const MAX_SECTIONS: usize = 64;
/// The model precision a kernel is asked to keep, mm: 04's absolute coordinate limit. It is not
/// a manufacturing tolerance.
pub const TOLERANCE_MM: f64 = 0.001;
/// The largest coordinate a program may name, mm (100 m).
pub const MAX_MM: f64 = 1e5;

/// A plane with its own axes: points of a drawing are `origin + u x + v y`. `normal` is the
/// plane's normal for a datum or a drawing (`x × y`), and the outward normal for the cap of a
/// body, which may be `−(x × y)`: a cap keeps the axes of the drawing it was extruded from.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub origin: [f64; 3],
    pub x: [f64; 3],
    pub y: [f64; 3],
    pub normal: [f64; 3],
}

impl Frame {
    /// The part's base plane, z = 0.
    pub const BASE: Frame = Frame {
        origin: [0., 0., 0.],
        x: [1., 0., 0.],
        y: [0., 1., 0.],
        normal: [0., 0., 1.],
    };

    /// The base plane raised to `z`.
    pub fn at_height(z: f64) -> Frame {
        Frame {
            origin: [0., 0., z],
            ..Frame::BASE
        }
    }

    /// A datum plane through `origin`, tilted `tilt_deg` about the part's x axis and then turned
    /// `turn_deg` about its z axis: `R = Rz(turn) · Rx(tilt)` applied to the base plane's axes.
    /// A tilt of 90° stands the plane upright, its y axis along the part's z axis.
    pub fn rotated(origin: [f64; 3], tilt_deg: f64, turn_deg: f64) -> Frame {
        let (sa, ca) = tilt_deg.to_radians().sin_cos();
        let (st, ct) = turn_deg.to_radians().sin_cos();
        Frame {
            origin,
            x: clean([ct, st, 0.]),
            y: clean([-st * ca, ct * ca, sa]),
            normal: clean([st * sa, -ct * sa, ca]),
        }
    }

    /// The point `local` of the plane, in the part's frame.
    pub fn point(&self, local: [f64; 2]) -> [f64; 3] {
        std::array::from_fn(|i| self.origin[i] + local[0] * self.x[i] + local[1] * self.y[i])
    }

    /// `p` in this frame's coordinates: along `x`, along `y`, and along `normal`.
    pub fn local(&self, p: [f64; 3]) -> [f64; 3] {
        let d = sub3(p, self.origin);
        [dot3(d, self.x), dot3(d, self.y), dot3(d, self.normal)]
    }

    /// A direction of the part in this frame's coordinates.
    pub fn local_direction(&self, d: [f64; 3]) -> [f64; 3] {
        [dot3(d, self.x), dot3(d, self.y), dot3(d, self.normal)]
    }

    /// This plane moved `distance` along its normal.
    pub fn offset(&self, distance: f64) -> Frame {
        Frame {
            origin: std::array::from_fn(|i| self.origin[i] + distance * self.normal[i]),
            ..*self
        }
    }

    /// Whether this is a plane parallel to the base with the base's own axes.
    pub fn horizontal(&self) -> bool {
        let near =
            |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(p, q)| (p - q).abs() <= 1e-12);
        near(self.x, [1., 0., 0.])
            && near(self.y, [0., 1., 0.])
            && near(self.normal, [0., 0., 1.])
    }

    /// Refuses a frame that is not finite, whose axes are not unit and square, or whose normal is
    /// not across both axes.
    pub fn check(&self) -> Result<(), String> {
        let all = [self.origin, self.x, self.y, self.normal];
        if all.iter().flatten().any(|v| !v.is_finite())
            || self.origin.iter().any(|v| v.abs() > MAX_MM)
        {
            return Err("a frame needs finite coordinates within 100 m".into());
        }
        let unit = |v: [f64; 3]| (dot3(v, v) - 1.).abs() <= 1e-9;
        if !unit(self.x) || !unit(self.y) || !unit(self.normal) {
            return Err("a frame's axes and normal must be unit vectors".into());
        }
        if dot3(self.x, self.y).abs() > 1e-9
            || (dot3(cross3(self.x, self.y), self.normal).abs() - 1.).abs() > 1e-9
        {
            return Err("a frame's axes must be square and its normal across both".into());
        }
        Ok(())
    }
}

/// A datum axis: a point on it and its unit direction, in the part's frame.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Axis {
    pub origin: [f64; 3],
    pub direction: [f64; 3],
}

/// One piece of a profile's outline, in its plane's coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Segment {
    Line {
        from: [f64; 2],
        to: [f64; 2],
    },
    /// The round piece about `centre` from the angle `start_rad`, sweeping `sweep_rad`
    /// (counter-clockwise when positive). A whole circle sweeps ±2π.
    Arc {
        centre: [f64; 2],
        radius: f64,
        start_rad: f64,
        sweep_rad: f64,
    },
}

impl Segment {
    pub fn start(&self) -> [f64; 2] {
        match *self {
            Segment::Line { from, .. } => from,
            Segment::Arc {
                centre,
                radius,
                start_rad,
                ..
            } => on_circle(centre, radius, start_rad),
        }
    }

    pub fn end(&self) -> [f64; 2] {
        match *self {
            Segment::Line { to, .. } => to,
            Segment::Arc {
                centre,
                radius,
                start_rad,
                sweep_rad,
            } => on_circle(centre, radius, start_rad + sweep_rad),
        }
    }

    /// The same piece run the other way.
    pub fn reversed(&self) -> Segment {
        match *self {
            Segment::Line { from, to } => Segment::Line { from: to, to: from },
            Segment::Arc {
                centre,
                radius,
                start_rad,
                sweep_rad,
            } => Segment::Arc {
                centre,
                radius,
                start_rad: start_rad + sweep_rad,
                sweep_rad: -sweep_rad,
            },
        }
    }

    /// The point halfway along it.
    pub fn midpoint(&self) -> [f64; 2] {
        match *self {
            Segment::Line { from, to } => [(from[0] + to[0]) / 2., (from[1] + to[1]) / 2.],
            Segment::Arc {
                centre,
                radius,
                start_rad,
                sweep_rad,
            } => on_circle(centre, radius, start_rad + sweep_rad / 2.),
        }
    }

    /// The same piece scaled `f` times about the plane's origin.
    pub fn scaled(&self, f: f64) -> Segment {
        match *self {
            Segment::Line { from, to } => Segment::Line {
                from: from.map(|v| v * f),
                to: to.map(|v| v * f),
            },
            Segment::Arc {
                centre,
                radius,
                start_rad,
                sweep_rad,
            } => Segment::Arc {
                centre: centre.map(|v| v * f),
                radius: radius * f,
                start_rad,
                sweep_rad,
            },
        }
    }

    /// Its length, mm.
    pub fn length(&self) -> f64 {
        match *self {
            Segment::Line { from, to } => (to[0] - from[0]).hypot(to[1] - from[1]),
            Segment::Arc {
                radius, sweep_rad, ..
            } => radius * sweep_rad.abs(),
        }
    }

    /// This piece's share of the enclosed area and of its first moments `∫∫x dA`, `∫∫y dA`, by
    /// Green's theorem along the direction it runs: exact for lines and arcs.
    pub fn moments(&self) -> [f64; 3] {
        match *self {
            Segment::Line { from: a, to: b } => [
                (a[0] * b[1] - b[0] * a[1]) / 2.,
                (b[1] - a[1]) * (a[0] * a[0] + a[0] * b[0] + b[0] * b[0]) / 6.,
                -(b[0] - a[0]) * (a[1] * a[1] + a[1] * b[1] + b[1] * b[1]) / 6.,
            ],
            Segment::Arc {
                centre: [cx, cy],
                radius: r,
                start_rad: t0,
                sweep_rad,
            } => {
                let t1 = t0 + sweep_rad;
                let c2 = |t: f64| t / 2. + (2. * t).sin() / 4.;
                let c3 = |t: f64| t.sin() - t.sin().powi(3) / 3.;
                let s2 = |t: f64| t / 2. - (2. * t).sin() / 4.;
                let s3 = |t: f64| -t.cos() + t.cos().powi(3) / 3.;
                let area = (r * r * sweep_rad + r * cx * (t1.sin() - t0.sin())
                    - r * cy * (t1.cos() - t0.cos()))
                    / 2.;
                let mx = (cx * cx * r * (t1.sin() - t0.sin())
                    + 2. * cx * r * r * (c2(t1) - c2(t0))
                    + r * r * r * (c3(t1) - c3(t0)))
                    / 2.;
                let my = (cy * cy * r * (t0.cos() - t1.cos())
                    + 2. * cy * r * r * (s2(t1) - s2(t0))
                    + r * r * r * (s3(t1) - s3(t0)))
                    / 2.;
                [area, mx, my]
            }
        }
    }

    /// The least and greatest signed distance of this piece from the line through `origin`
    /// along the unit `direction` (positive on its left), exact for arcs.
    fn distance_range(&self, origin: [f64; 2], direction: [f64; 2]) -> [f64; 2] {
        let d = |q: [f64; 2]| direction[0] * (q[1] - origin[1]) - direction[1] * (q[0] - origin[0]);
        let (a, b) = (d(self.start()), d(self.end()));
        let mut range = [a.min(b), a.max(b)];
        if let Segment::Arc {
            centre,
            radius,
            start_rad,
            sweep_rad,
        } = *self
        {
            // d(t) = d(centre) + r sin(t − φ): greatest at φ + π/2, least at φ − π/2.
            let phi = direction[1].atan2(direction[0]);
            let dc = d(centre);
            if within(phi + TAU / 4., start_rad, sweep_rad) {
                range[1] = range[1].max(dc + radius);
            }
            if within(phi - TAU / 4., start_rad, sweep_rad) {
                range[0] = range[0].min(dc - radius);
            }
        }
        range
    }

    /// Points along the piece, ends included: a line's two ends, an arc every `TAU / 64` at
    /// least four times.
    fn samples(&self) -> Vec<[f64; 2]> {
        match *self {
            Segment::Line { from, to } => vec![from, to],
            Segment::Arc {
                centre,
                radius,
                start_rad,
                sweep_rad,
            } => {
                let n = ((sweep_rad.abs() / (TAU / 64.)).ceil() as usize).max(4);
                (0..=n)
                    .map(|k| on_circle(centre, radius, start_rad + sweep_rad * k as f64 / n as f64))
                    .collect()
            }
        }
    }

    fn finite(&self) -> bool {
        match *self {
            Segment::Line { from, to } => from.iter().chain(&to).all(|v| v.is_finite() && v.abs() <= MAX_MM),
            Segment::Arc {
                centre,
                radius,
                start_rad,
                sweep_rad,
            } => {
                centre.iter().all(|v| v.is_finite() && v.abs() <= MAX_MM)
                    && radius.is_finite()
                    && radius > 0.
                    && radius <= MAX_MM
                    && start_rad.is_finite()
                    && sweep_rad.is_finite()
                    && sweep_rad != 0.
                    && sweep_rad.abs() <= TAU + 1e-12
            }
        }
    }
}

/// A closed outline: each segment starts where the one before it ends, and the last ends where
/// the first starts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loop {
    pub segments: Vec<Segment>,
}

impl Loop {
    /// The enclosed area and the first moments `[A, ∫∫x dA, ∫∫y dA]`, positive for a
    /// counter-clockwise loop.
    pub fn moments(&self) -> [f64; 3] {
        self.segments.iter().fold([0.; 3], |acc, s| {
            let m = s.moments();
            [acc[0] + m[0], acc[1] + m[1], acc[2] + m[2]]
        })
    }

    /// The signed enclosed area, mm²: positive counter-clockwise.
    pub fn area(&self) -> f64 {
        self.moments()[0]
    }

    /// The same outline run the other way.
    pub fn reversed(&self) -> Loop {
        Loop {
            segments: self.segments.iter().rev().map(Segment::reversed).collect(),
        }
    }

    /// Whether each segment starts where the one before it ends, within [`SNAP_MM`].
    pub fn closed(&self) -> bool {
        let n = self.segments.len();
        n > 0
            && (0..n).all(|i| {
                let (a, b) = (self.segments[i].end(), self.segments[(i + 1) % n].start());
                (a[0] - b[0]).hypot(a[1] - b[1]) <= SNAP_MM
            })
    }

    /// Sample the loop in order for a drawing. Dimensions still use the analytic segments.
    pub fn polyline(&self) -> Vec<[f64; 2]> {
        let mut out = Vec::new();
        for s in &self.segments {
            let points = s.samples();
            let skip = usize::from(!out.is_empty());
            out.extend(points.into_iter().skip(skip));
        }
        out
    }
}

/// A profile: one counter-clockwise outline and the clockwise holes inside it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Region {
    pub outer: Loop,
    pub holes: Vec<Loop>,
}

impl Region {
    /// Whether `p` lies inside the outline and in none of its holes, the arcs taken as their
    /// sampled polylines.
    pub fn contains(&self, p: [f64; 2]) -> bool {
        inside(&self.outer.polyline(), p) && !self.holes.iter().any(|h| inside(&h.polyline(), p))
    }

    /// A `width × depth` rectangle centred on the plane's origin.
    pub fn rectangle(width: f64, depth: f64) -> Region {
        Region::rectangle_at([0., 0.], width, depth)
    }

    /// A `width × depth` rectangle centred on `centre`.
    pub fn rectangle_at(centre: [f64; 2], width: f64, depth: f64) -> Region {
        let (hx, hy) = (width / 2., depth / 2.);
        let corners = [
            [centre[0] - hx, centre[1] - hy],
            [centre[0] + hx, centre[1] - hy],
            [centre[0] + hx, centre[1] + hy],
            [centre[0] - hx, centre[1] + hy],
        ];
        Region {
            outer: Loop {
                segments: (0..4)
                    .map(|i| Segment::Line {
                        from: corners[i],
                        to: corners[(i + 1) % 4],
                    })
                    .collect(),
            },
            holes: Vec::new(),
        }
    }

    /// The same region scaled `f` times about the plane's origin.
    pub fn scaled(&self, f: f64) -> Region {
        let scale = |l: &Loop| Loop {
            segments: l.segments.iter().map(|s| s.scaled(f)).collect(),
        };
        Region {
            outer: scale(&self.outer),
            holes: self.holes.iter().map(scale).collect(),
        }
    }

    /// `[A, ∫∫x dA, ∫∫y dA]` of the outline less its holes.
    pub fn moments(&self) -> [f64; 3] {
        self.holes.iter().fold(self.outer.moments(), |acc, h| {
            let m = h.moments();
            [acc[0] + m[0], acc[1] + m[1], acc[2] + m[2]]
        })
    }

    /// The area, mm².
    pub fn area(&self) -> f64 {
        self.moments()[0]
    }

    /// The centroid in the plane's coordinates.
    pub fn centroid(&self) -> [f64; 2] {
        let [a, mx, my] = self.moments();
        [mx / a, my / a]
    }

    /// The least and greatest signed distance of the region from the line through `origin`
    /// along the unit `direction`, positive on its left.
    pub fn distance_range(&self, origin: [f64; 2], direction: [f64; 2]) -> [f64; 2] {
        self.outer
            .segments
            .iter()
            .map(|s| s.distance_range(origin, direction))
            .fold([f64::INFINITY, f64::NEG_INFINITY], |acc, r| {
                [acc[0].min(r[0]), acc[1].max(r[1])]
            })
    }

    /// Refuses a region whose loops are not closed, run the wrong way, cross one another or
    /// leave the outline, or that encloses no area.
    pub fn check(&self) -> Result<(), String> {
        let count = self.outer.segments.len()
            + self.holes.iter().map(|h| h.segments.len()).sum::<usize>();
        if count == 0 || count > MAX_SEGMENTS {
            return Err(format!("a profile holds 1 to {MAX_SEGMENTS} segments, not {count}"));
        }
        let loops: Vec<&Loop> = std::iter::once(&self.outer).chain(&self.holes).collect();
        for (i, l) in loops.iter().enumerate() {
            if l.segments.iter().any(|s| !s.finite()) {
                return Err("a profile segment is not finite, or an arc has no radius or sweep".into());
            }
            if !l.closed() {
                return Err(format!("loop {} of the profile is not closed", i + 1));
            }
            let area = l.area();
            if area.abs() <= SNAP_MM * SNAP_MM {
                return Err(format!("loop {} of the profile encloses no area", i + 1));
            }
            if (i == 0) != (area > 0.) {
                return Err(if i == 0 {
                    "the outline must run counter-clockwise".into()
                } else {
                    format!("hole {i} must run clockwise")
                });
            }
        }
        crossings(&loops)?;
        let outline = self.outer.polyline();
        for (i, h) in self.holes.iter().enumerate() {
            if !inside(&outline, h.segments[0].start()) {
                return Err(format!("hole {} lies outside the outline", i + 1));
            }
            for (j, other) in self.holes.iter().enumerate() {
                if i != j && inside(&other.polyline(), h.segments[0].start()) {
                    return Err(format!("hole {} lies inside hole {}", i + 1, j + 1));
                }
            }
        }
        Ok(())
    }
}

/// The closed profile of `drawing` at the solution `analysis`: every curve but `leave_out`
/// joined end to end into loops. The loop of largest area is the outline, run counter-clockwise;
/// every other loop is a hole in it, run clockwise. Refused by name when an outline is open,
/// branches, crosses itself or another loop, or when a loop lies outside the outline.
pub fn region_of(
    drawing: &Drawing,
    analysis: &Analysis,
    leave_out: Option<usize>,
) -> Result<Region, String> {
    let points = &analysis.points;
    let used: Vec<usize> = (0..drawing.curves.len())
        .filter(|i| Some(*i) != leave_out)
        .collect();
    if used.is_empty() {
        return Err("the drawing has no curves to close into a profile".into());
    }
    // A point within SNAP_MM of an earlier one is the same node of the outline.
    let mut node = vec![0usize; points.len()];
    for i in 0..points.len() {
        let same = (0..i)
            .find(|j| (points[*j][0] - points[i][0]).hypot(points[*j][1] - points[i][1]) <= SNAP_MM);
        node[i] = match same {
            Some(j) => node[j],
            None => i,
        };
    }
    let mut loops: Vec<Loop> = Vec::new();
    // Each open piece: its curve, its two nodes and the segment from the first to the second.
    let mut pieces: Vec<(usize, usize, usize, Segment)> = Vec::new();
    for &i in &used {
        match drawing.curves[i] {
            Curve::Circle { centre, radius } => {
                let r = analysis.radii.get(&i).copied().unwrap_or(radius);
                loops.push(Loop {
                    segments: vec![Segment::Arc {
                        centre: points[centre],
                        radius: r,
                        start_rad: 0.,
                        sweep_rad: TAU,
                    }],
                });
            }
            Curve::Line { a, b } => {
                if node[a] == node[b] {
                    return Err(format!("e{} has no length", i + 1));
                }
                pieces.push((
                    i,
                    node[a],
                    node[b],
                    Segment::Line {
                        from: points[a],
                        to: points[b],
                    },
                ));
            }
            Curve::Arc { centre, start, end } => {
                if node[start] == node[end] {
                    return Err(format!("e{} begins and ends at one point", i + 1));
                }
                let c = points[centre];
                let (s, q) = (points[start], points[end]);
                let start_rad = (s[1] - c[1]).atan2(s[0] - c[0]);
                let sweep_rad = ((q[1] - c[1]).atan2(q[0] - c[0]) - start_rad).rem_euclid(TAU);
                pieces.push((
                    i,
                    node[start],
                    node[end],
                    Segment::Arc {
                        centre: c,
                        radius: (s[0] - c[0]).hypot(s[1] - c[1]),
                        start_rad,
                        sweep_rad,
                    },
                ));
            }
        }
    }
    let mut degree: BTreeMap<usize, usize> = BTreeMap::new();
    for (_, a, b, _) in &pieces {
        *degree.entry(*a).or_default() += 1;
        *degree.entry(*b).or_default() += 1;
    }
    for (n, d) in &degree {
        match d {
            2 => {}
            1 => return Err(format!("the outline is open at p{}", n + 1)),
            d => {
                return Err(format!(
                    "p{} joins {d} curves: an outline cannot branch",
                    n + 1
                ));
            }
        }
    }
    let mut taken = vec![false; pieces.len()];
    for first in 0..pieces.len() {
        if taken[first] {
            continue;
        }
        taken[first] = true;
        let (_, start, mut at, seg) = pieces[first];
        let mut segments = vec![seg];
        while at != start {
            let Some(next) = (0..pieces.len())
                .find(|k| !taken[*k] && (pieces[*k].1 == at || pieces[*k].2 == at))
            else {
                return Err(format!("the outline is open at p{}", at + 1));
            };
            taken[next] = true;
            let (_, a, b, seg) = pieces[next];
            if a == at {
                segments.push(seg);
                at = b;
            } else {
                segments.push(seg.reversed());
                at = a;
            }
        }
        loops.push(Loop { segments });
    }
    let biggest = (0..loops.len())
        .max_by(|a, b| loops[*a].area().abs().total_cmp(&loops[*b].area().abs()))
        .ok_or("the drawing has no closed outline")?;
    let mut outer = loops.remove(biggest);
    if outer.area() < 0. {
        outer = outer.reversed();
    }
    let holes = loops
        .into_iter()
        .map(|l| if l.area() > 0. { l.reversed() } else { l })
        .collect();
    let region = Region { outer, holes };
    region.check()?;
    Ok(region)
}

/// How a Boolean combines its two bodies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BooleanOp {
    Union,
    Subtract,
    Intersect,
}

/// One step of a [`Program`], every value resolved. A body is named by its key; a face or an
/// edge by a point on it (and a face also by its outward normal), never by a kernel's index.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum Step {
    /// A new body: `region` on `frame` swept `height_mm` along the frame's normal, its section
    /// scaled about the frame's origin linearly from 1 at the frame to `top_scale` at the top.
    Extrude {
        body: String,
        frame: Frame,
        region: Region,
        height_mm: f64,
        top_scale: f64,
    },
    /// A new body: `region` on `frame` turned `angle_deg` by the right-hand rule about the axis
    /// through `axis_origin` along `axis_direction`, both in the frame's coordinates: a region on
    /// the axis' left (towards the frame's `x × y` side of it) starts moving along `x × y`. The
    /// region lies wholly on one side of the axis.
    Revolve {
        body: String,
        frame: Frame,
        region: Region,
        axis_origin: [f64; 2],
        axis_direction: [f64; 2],
        angle_deg: f64,
    },
    /// `target` combined with `tool`; both are consumed and `body` holds the result. `body` may
    /// be `target`'s own key: the body keeps its name.
    Boolean {
        body: String,
        operation: BooleanOp,
        target: String,
        tool: String,
    },
    /// A round hole into `body` from `origin` along the unit `direction`, `depth_mm` deep or
    /// through every material it meets when `None`.
    Hole {
        body: String,
        origin: [f64; 3],
        direction: [f64; 3],
        diameter_mm: f64,
        depth_mm: Option<f64>,
    },
    /// The edge of `body` through `edge_point` rounded to `radius_mm`.
    Fillet {
        body: String,
        edge_point: [f64; 3],
        radius_mm: f64,
    },
    /// The edge of `body` through `edge_point` broken by a 45° chamfer of `distance_mm`.
    Chamfer {
        body: String,
        edge_point: [f64; 3],
        distance_mm: f64,
    },
    /// `body` hollowed to walls of `thickness_mm`, open at its face through `face_point` whose
    /// outward normal is `face_normal`.
    Shell {
        body: String,
        face_point: [f64; 3],
        face_normal: [f64; 3],
        thickness_mm: f64,
    },
    /// A new body: the one solid of the STEP file `file` (`mechanical/imports/<name>.step`)
    /// whose SHA-256 is `sha256`, read in the part's frame. The history keeps only the file's
    /// name and version; the text travels in `step`, attached from the project just before a
    /// kernel runs ([`Program::attach`]) and never saved in the part.
    Import {
        body: String,
        file: String,
        sha256: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<String>,
    },
}

impl Step {
    /// The body this step makes or changes.
    pub fn body(&self) -> &str {
        match self {
            Step::Extrude { body, .. }
            | Step::Revolve { body, .. }
            | Step::Boolean { body, .. }
            | Step::Hole { body, .. }
            | Step::Fillet { body, .. }
            | Step::Chamfer { body, .. }
            | Step::Shell { body, .. }
            | Step::Import { body, .. } => body,
        }
    }

    /// What the step does, as a builder reads it.
    pub fn word(&self) -> &'static str {
        match self {
            Step::Extrude { .. } => "extrusion",
            Step::Revolve { .. } => "revolution",
            Step::Boolean {
                operation: BooleanOp::Union,
                ..
            } => "union",
            Step::Boolean {
                operation: BooleanOp::Subtract,
                ..
            } => "subtraction",
            Step::Boolean {
                operation: BooleanOp::Intersect,
                ..
            } => "intersection",
            Step::Hole { .. } => "hole",
            Step::Fillet { .. } => "round",
            Step::Chamfer { .. } => "chamfer",
            Step::Shell { .. } => "shell",
            Step::Import { .. } => "import",
        }
    }
}

/// A plane cutting every live body at the end of a program.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SectionPlane {
    pub section: String,
    pub origin: [f64; 3],
    pub normal: [f64; 3],
}

/// A part's solid geometry, in the order its features made it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Program {
    pub schema: String,
    pub tolerance_mm: f64,
    pub steps: Vec<Step>,
    pub sections: Vec<SectionPlane>,
    /// The planar faces whose descendants the kernel reports ([`Evaluation::faces`]); absent
    /// when none is watched.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub faces: Vec<FaceWatch>,
}

/// The most faces one program may watch.
pub const MAX_FACES: usize = 256;

/// A planar face a feature or the assembly datum refers to, watched through the whole program:
/// the kernel answers what it became in `body` at the end ([`FaceMatch`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaceWatch {
    /// The reference as the part names it: `3/face:top`.
    pub reference: String,
    /// The live body that holds the face at the end of the program.
    pub body: String,
    /// The face's plane as made, its normal pointing out of the body.
    pub frame: Frame,
    /// Its outline as made, in `frame`'s coordinates: a final face is a descendant when it lies
    /// on the plane, faces the same way, and a point inside it falls inside this outline.
    pub region: Region,
    /// The journaled choice: a point on the descendant the builder chose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chosen: Option<[f64; 3]>,
}

/// One face of a final body descended from a watched face.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Descendant {
    /// A point inside it, in the part's frame.
    pub point_mm: [f64; 3],
    pub area_mm2: f64,
    /// Its outer boundary in the watch's frame coordinates, for drawing it.
    pub outline: Vec<[f64; 2]>,
}

/// What a watched face became: no descendant (removed), one (the same face) or several (split).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaceMatch {
    pub reference: String,
    pub descendants: Vec<Descendant>,
    /// The descendant that holds the watch's chosen point, when one was chosen and one does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chosen: Option<usize>,
}

impl FaceMatch {
    /// The match in [`crate::cad_history`]'s terms, each descendant by its index.
    pub fn matched(&self) -> crate::cad_history::Match {
        use crate::cad_history::Match;
        match self.descendants.len() {
            0 => Match::Removed,
            1 => Match::Exact(0),
            n => Match::Split((0..n as u64).collect()),
        }
    }
}

impl Default for Program {
    fn default() -> Program {
        Program {
            schema: SCHEMA.to_owned(),
            tolerance_mm: TOLERANCE_MM,
            steps: Vec::new(),
            sections: Vec::new(),
            faces: Vec::new(),
        }
    }
}

impl Program {
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// A program read and checked ([`Program::check`]).
    pub fn from_json(bytes: &[u8]) -> Result<Program, String> {
        let program: Program =
            serde_json::from_slice(bytes).map_err(|e| format!("unreadable solid program: {e}"))?;
        program.check()?;
        Ok(program)
    }

    /// The bodies the program leaves, by key: every body made and not consumed by a Boolean.
    pub fn live_bodies(&self) -> Result<BTreeSet<String>, String> {
        let mut live = BTreeSet::new();
        for (i, step) in self.steps.iter().enumerate() {
            let at = |why: String| format!("step {} ({}): {why}", i + 1, step.word());
            match step {
                Step::Extrude { body, .. }
                | Step::Revolve { body, .. }
                | Step::Import { body, .. } => {
                    if !live.insert(body.clone()) {
                        return Err(at(format!("body {body} already exists")));
                    }
                }
                Step::Boolean {
                    body, target, tool, ..
                } => {
                    if target == tool {
                        return Err(at(format!("body {target} cannot be combined with itself")));
                    }
                    for used in [target, tool] {
                        if !live.remove(used) {
                            return Err(at(format!("body {used} does not exist here")));
                        }
                    }
                    if !live.insert(body.clone()) {
                        return Err(at(format!("body {body} already exists")));
                    }
                }
                Step::Hole { body, .. }
                | Step::Fillet { body, .. }
                | Step::Chamfer { body, .. }
                | Step::Shell { body, .. } => {
                    if !live.contains(body) {
                        return Err(at(format!("body {body} does not exist here")));
                    }
                }
            }
        }
        Ok(live)
    }

    /// Refuses a program a kernel must not be asked to run: another schema, too many steps or
    /// sections, a value that is not finite or not positive where it must be, a direction that
    /// is not a unit vector, a region that is not closed, or a body used before it exists.
    pub fn check(&self) -> Result<(), String> {
        if self.schema != SCHEMA {
            return Err(format!("expected solid program {SCHEMA}, found {}", self.schema));
        }
        if !(self.tolerance_mm.is_finite() && self.tolerance_mm > 0. && self.tolerance_mm <= 1.) {
            return Err("the model precision must be above 0 and at most 1 mm".into());
        }
        if self.steps.len() > MAX_STEPS || self.sections.len() > MAX_SECTIONS {
            return Err(format!(
                "a solid program holds at most {MAX_STEPS} steps and {MAX_SECTIONS} sections"
            ));
        }
        let point = |p: &[f64; 3]| p.iter().all(|v| v.is_finite() && v.abs() <= MAX_MM);
        let unit = |d: &[f64; 3]| d.iter().all(|v| v.is_finite()) && (dot3(*d, *d) - 1.).abs() <= 1e-9;
        let size = |v: f64| v.is_finite() && v > 0. && v <= MAX_MM;
        let key = |k: &str| {
            !k.is_empty() && k.len() <= 64 && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        };
        if self.faces.len() > MAX_FACES {
            return Err(format!("a solid program watches at most {MAX_FACES} faces"));
        }
        let mut watched = BTreeSet::new();
        for w in &self.faces {
            let at = |why: &str| format!("watched face {}: {why}", w.reference);
            if w.reference.is_empty() || w.reference.len() > 128 || !watched.insert(&w.reference) {
                return Err(at("a reference is named once, in at most 128 bytes"));
            }
            if !key(&w.body) {
                return Err(at("a body key is letters, digits, dots and dashes"));
            }
            w.frame.check().map_err(|e| at(&e))?;
            w.region.check().map_err(|e| at(&e))?;
            if w.chosen.is_some_and(|p| !point(&p)) {
                return Err(at("the chosen point is not finite"));
            }
        }
        for (i, step) in self.steps.iter().enumerate() {
            let at = |why: &str| format!("step {} ({}): {why}", i + 1, step.word());
            if !key(step.body()) {
                return Err(at("a body key is letters, digits, dots and dashes"));
            }
            match step {
                Step::Extrude {
                    frame,
                    region,
                    height_mm,
                    top_scale,
                    ..
                } => {
                    frame.check().map_err(|e| at(&e))?;
                    region.check().map_err(|e| at(&e))?;
                    if !size(*height_mm) {
                        return Err(at("the height must be positive"));
                    }
                    if !(top_scale.is_finite() && (0.1..=10.).contains(top_scale)) {
                        return Err(at("the top scale must be from 0.1 to 10"));
                    }
                }
                Step::Revolve {
                    frame,
                    region,
                    axis_origin,
                    axis_direction,
                    angle_deg,
                    ..
                } => {
                    frame.check().map_err(|e| at(&e))?;
                    region.check().map_err(|e| at(&e))?;
                    if axis_origin.iter().any(|v| !v.is_finite())
                        || (axis_direction[0].hypot(axis_direction[1]) - 1.).abs() > 1e-9
                    {
                        return Err(at("the axis needs a finite point and a unit direction"));
                    }
                    if !(angle_deg.is_finite() && *angle_deg > 0. && *angle_deg <= 360.) {
                        return Err(at("the angle must be above 0 and at most 360°"));
                    }
                    let [low, high] = region.distance_range(*axis_origin, *axis_direction);
                    if low < -SNAP_MM && high > SNAP_MM {
                        return Err(at("the profile crosses the axis"));
                    }
                }
                Step::Boolean { target, tool, .. } => {
                    if !key(target) || !key(tool) {
                        return Err(at("a body key is letters, digits, dots and dashes"));
                    }
                }
                Step::Hole {
                    origin,
                    direction,
                    diameter_mm,
                    depth_mm,
                    ..
                } => {
                    if !point(origin) || !unit(direction) {
                        return Err(at("the hole needs a finite origin and a unit direction"));
                    }
                    if !size(*diameter_mm) || depth_mm.is_some_and(|d| !size(d)) {
                        return Err(at("the diameter and depth must be positive"));
                    }
                }
                Step::Fillet {
                    edge_point,
                    radius_mm: s,
                    ..
                }
                | Step::Chamfer {
                    edge_point,
                    distance_mm: s,
                    ..
                } => {
                    if !point(edge_point) || !size(*s) {
                        return Err(at("the edge needs a finite point and a positive size"));
                    }
                }
                Step::Shell {
                    face_point,
                    face_normal,
                    thickness_mm,
                    ..
                } => {
                    if !point(face_point) || !unit(face_normal) || !size(*thickness_mm) {
                        return Err(at(
                            "the open face needs a finite point, a unit normal and a positive wall",
                        ));
                    }
                }
                Step::Import {
                    file, sha256, step, ..
                } => {
                    if crate::cad::exchange::import_name(file).is_none() {
                        return Err(at("an import is mechanical/imports/<name>.step"));
                    }
                    if !crate::cad::exchange::is_digest(sha256) {
                        return Err(at("an import names its file's SHA-256"));
                    }
                    if step
                        .as_ref()
                        .is_some_and(|t| t.len() > crate::cad::exchange::MAX_STEP_BYTES)
                    {
                        return Err(at("the imported file is above the size an import reads"));
                    }
                }
            }
        }
        self.live_bodies()?;
        let mut names = BTreeSet::new();
        for s in &self.sections {
            if !key(&s.section) || !names.insert(&s.section) {
                return Err(format!("section {} is named twice or badly", s.section));
            }
            if !point(&s.origin) || !unit(&s.normal) {
                return Err(format!(
                    "section {} needs a finite point and a unit normal",
                    s.section
                ));
            }
        }
        Ok(())
    }

    /// Attaches the text of every imported file: `read(file)` gives the bytes the project holds
    /// for it now and their SHA-256. A file that is gone, or whose bytes are no longer the version
    /// the part was built on, is refused by name: the builder imports it again to accept it.
    pub fn attach(
        &mut self,
        read: &dyn Fn(&str) -> Option<(Vec<u8>, String)>,
    ) -> Result<(), String> {
        for step in &mut self.steps {
            if let Step::Import {
                file, sha256, step, ..
            } = step
            {
                let (bytes, digest) =
                    read(file).ok_or_else(|| format!("{file} is not in the project"))?;
                if digest != *sha256 {
                    return Err(format!(
                        "{file} changed since the part imported it (version {} is now {}): \
                         import it again to accept the new version",
                        &sha256[..12.min(sha256.len())],
                        &digest[..12.min(digest.len())]
                    ));
                }
                let text = String::from_utf8(bytes)
                    .map_err(|_| format!("{file} is not a STEP text file"))?;
                *step = Some(text);
            }
        }
        Ok(())
    }

    /// Refuses a program with an import whose text is not attached: what a kernel checks before
    /// running it.
    pub fn attached(&self) -> Result<(), String> {
        for step in &self.steps {
            if let Step::Import {
                file, step: None, ..
            } = step
            {
                return Err(format!("{file} is not attached to the program"));
            }
        }
        Ok(())
    }

    /// Whether the program builds on an imported solid.
    pub fn imports(&self) -> bool {
        self.steps.iter().any(|s| matches!(s, Step::Import { .. }))
    }
}

/// What a kernel measured of one body.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BodyMeasure {
    pub body: String,
    pub volume_mm3: f64,
    /// The kernel's own bound on its volume error, mm³.
    pub volume_error_mm3: f64,
    pub area_mm2: f64,
    pub centroid_mm: [f64; 3],
    /// `[[x0, x1], [y0, y1], [z0, z1]]`.
    pub extent_mm: [[f64; 2]; 3],
}

/// The area of one body cut by one section plane, 0 when the plane misses it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SectionMeasure {
    pub section: String,
    pub body: String,
    pub area_mm2: f64,
}

/// A kernel's answer to a [`Program`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evaluation {
    pub schema: String,
    /// The kernel and its version, as the worker states them.
    pub kernel: String,
    pub version: String,
    pub bodies: Vec<BodyMeasure>,
    pub sections: Vec<SectionMeasure>,
    /// One answer for each watched face of the program, in its order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub faces: Vec<FaceMatch>,
}

impl Evaluation {
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// An answer read and checked against the program it answers ([`Evaluation::check`]).
    pub fn from_json(bytes: &[u8], program: &Program) -> Result<Evaluation, String> {
        let e: Evaluation =
            serde_json::from_slice(bytes).map_err(|e| format!("unreadable solid evaluation: {e}"))?;
        e.check(program)?;
        Ok(e)
    }

    /// Refuses an answer that does not measure every live body of `program` exactly once, with a
    /// positive finite volume and area, or that leaves out a section of a live body.
    pub fn check(&self, program: &Program) -> Result<(), String> {
        if self.schema != SCHEMA || self.kernel.trim().is_empty() || self.version.trim().is_empty() {
            return Err("the evaluation names no schema, kernel or version".into());
        }
        let live = program.live_bodies()?;
        let measured: BTreeSet<&String> = self.bodies.iter().map(|b| &b.body).collect();
        if measured.len() != self.bodies.len()
            || measured.len() != live.len()
            || !live.iter().all(|b| measured.contains(b))
        {
            return Err(format!(
                "the evaluation measures bodies {:?}, but the program leaves {:?}",
                measured, live
            ));
        }
        for b in &self.bodies {
            let finite = [b.volume_mm3, b.volume_error_mm3, b.area_mm2]
                .iter()
                .chain(&b.centroid_mm)
                .chain(b.extent_mm.iter().flatten())
                .all(|v| v.is_finite());
            if !finite || b.volume_mm3 <= 0. || b.area_mm2 <= 0. || b.volume_error_mm3 < 0. {
                return Err(format!("body {} has no positive finite volume and area", b.body));
            }
        }
        for s in &program.sections {
            for body in &live {
                let found = self
                    .sections
                    .iter()
                    .filter(|m| m.section == s.section && &m.body == body)
                    .count();
                if found != 1 {
                    return Err(format!(
                        "section {} of body {body} is measured {found} times",
                        s.section
                    ));
                }
            }
        }
        if self.sections.len() != program.sections.len() * live.len()
            || self
                .sections
                .iter()
                .any(|m| !m.area_mm2.is_finite() || m.area_mm2 < 0.)
        {
            return Err("a section area is missing, extra, negative or not finite".into());
        }
        if self.faces.len() != program.faces.len() {
            return Err(format!(
                "the evaluation answers {} watched faces, but the program watches {}",
                self.faces.len(),
                program.faces.len()
            ));
        }
        for (m, w) in self.faces.iter().zip(&program.faces) {
            if m.reference != w.reference {
                return Err(format!(
                    "the evaluation answers {} where the program watches {}",
                    m.reference, w.reference
                ));
            }
            if !live.contains(&w.body) {
                return Err(format!("watched face {} is on no live body", w.reference));
            }
            let finite = m.descendants.iter().all(|d| {
                d.point_mm.iter().all(|v| v.is_finite())
                    && d.area_mm2.is_finite()
                    && d.area_mm2 > 0.
                    && d.outline.iter().flatten().all(|v| v.is_finite())
            });
            let chosen = match (m.chosen, w.chosen) {
                (Some(k), Some(_)) => k < m.descendants.len(),
                (Some(_), None) => false,
                (None, _) => true,
            };
            if !finite || !chosen || m.descendants.len() > MAX_FACES {
                return Err(format!(
                    "watched face {}: a descendant is not finite and positive, or the choice is \
                     not one of them",
                    m.reference
                ));
            }
        }
        Ok(())
    }

    /// The answer for the watched face `reference`.
    pub fn face(&self, reference: &str) -> Option<&FaceMatch> {
        self.faces.iter().find(|m| m.reference == reference)
    }

    /// The measure of `body`.
    pub fn body(&self, body: &str) -> Option<&BodyMeasure> {
        self.bodies.iter().find(|b| b.body == body)
    }

    /// The area of `body` cut by `section`.
    pub fn section(&self, section: &str, body: &str) -> Option<f64> {
        self.sections
            .iter()
            .find(|m| m.section == section && m.body == body)
            .map(|m| m.area_mm2)
    }
}

fn on_circle(c: [f64; 2], r: f64, t: f64) -> [f64; 2] {
    [c[0] + r * t.cos(), c[1] + r * t.sin()]
}

/// Whether the angle `t` lies on the arc from `start` sweeping `sweep` (either sign).
fn within(t: f64, start: f64, sweep: f64) -> bool {
    let (from, span) = if sweep >= 0. {
        (start, sweep)
    } else {
        (start + sweep, -sweep)
    };
    (t - from).rem_euclid(TAU) <= span + 1e-12
}

/// Whether `p` lies inside the closed polyline `ring` (even–odd rule).
fn inside(ring: &[[f64; 2]], p: [f64; 2]) -> bool {
    let mut odd = false;
    let n = ring.len();
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
            if p[0] < x {
                odd = !odd;
            }
        }
    }
    odd
}

/// Refuses loops that cross themselves or one another: two pieces of different segments meeting
/// anywhere but at a shared end.
fn crossings(loops: &[&Loop]) -> Result<(), String> {
    // Each piece: its loop, its segment and its two ends.
    let mut pieces: Vec<(usize, usize, [f64; 2], [f64; 2])> = Vec::new();
    for (l, lp) in loops.iter().enumerate() {
        for (s, seg) in lp.segments.iter().enumerate() {
            let points = seg.samples();
            for w in points.windows(2) {
                pieces.push((l, s, w[0], w[1]));
            }
        }
    }
    for i in 0..pieces.len() {
        for j in i + 1..pieces.len() {
            let (li, si, a, b) = pieces[i];
            let (lj, sj, c, d) = pieces[j];
            if li == lj && si == sj {
                continue;
            }
            if cross_strictly(a, b, c, d) {
                return Err(if li == lj {
                    format!("loop {} of the profile crosses itself", li + 1)
                } else {
                    format!("loops {} and {} of the profile cross", li + 1, lj + 1)
                });
            }
        }
    }
    Ok(())
}

/// Whether the segments `ab` and `cd` meet at a point inside both, away from their ends.
fn cross_strictly(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let r = [b[0] - a[0], b[1] - a[1]];
    let s = [d[0] - c[0], d[1] - c[1]];
    let denom = r[0] * s[1] - r[1] * s[0];
    if denom.abs() <= 1e-15 {
        return false;
    }
    let q = [c[0] - a[0], c[1] - a[1]];
    let t = (q[0] * s[1] - q[1] * s[0]) / denom;
    let u = (q[0] * r[1] - q[1] * r[0]) / denom;
    let margin = 1e-9;
    t > margin && t < 1. - margin && u > margin && u < 1. - margin
}

/// Rounds away the float noise of a rotation, so a quarter turn gives exact axes.
fn clean(v: [f64; 3]) -> [f64; 3] {
    v.map(|x| if x.abs() < 1e-15 { 0. } else { x })
}

pub(crate) fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    /// Green's theorem over exact lines and arcs, against hand areas: a 30 × 10 rectangle, a
    /// circle of radius 5 at (12, 3), and a half disc of radius 4 whose centroid lies 4r/3π above
    /// its diameter.
    #[test]
    fn exact_areas_and_centroids_of_lines_and_arcs() {
        let rect = Region::rectangle_at([15., 5.], 30., 10.);
        assert!((rect.area() - 300.).abs() < 1e-12);
        let [cx, cy] = rect.centroid();
        assert!((cx - 15.).abs() < 1e-12 && (cy - 5.).abs() < 1e-12);

        let circle = Loop {
            segments: vec![Segment::Arc {
                centre: [12., 3.],
                radius: 5.,
                start_rad: 0.,
                sweep_rad: TAU,
            }],
        };
        let [a, mx, my] = circle.moments();
        assert!((a - 25. * PI).abs() < 1e-9);
        assert!((mx / a - 12.).abs() < 1e-9 && (my / a - 3.).abs() < 1e-9);

        let half = Loop {
            segments: vec![
                Segment::Line {
                    from: [-4., 0.],
                    to: [4., 0.],
                },
                Segment::Arc {
                    centre: [0., 0.],
                    radius: 4.,
                    start_rad: 0.,
                    sweep_rad: PI,
                },
            ],
        };
        assert!(half.closed());
        let region = Region {
            outer: half,
            holes: Vec::new(),
        };
        region.check().expect("a closed half disc");
        assert!((region.area() - 8. * PI).abs() < 1e-9);
        assert!((region.centroid()[1] - 16. / (3. * PI)).abs() < 1e-12);
        // Its distance from the x axis runs from 0 to the radius.
        let [low, high] = region.distance_range([0., 0.], [1., 0.]);
        assert!(low.abs() < 1e-12 && (high - 4.).abs() < 1e-12);
    }

    /// A hole outside the outline, a clockwise outline and crossing loops are refused.
    #[test]
    fn a_region_is_closed_counter_clockwise_and_uncrossed() {
        let mut region = Region::rectangle(20., 10.);
        region.holes.push(
            Region::rectangle_at([30., 0.], 2., 2.).outer.reversed(),
        );
        assert!(region.check().unwrap_err().contains("outside the outline"));
        region.holes = vec![Region::rectangle_at([9., 0.], 4., 2.).outer.reversed()];
        assert!(region.check().unwrap_err().contains("cross"));
        let backwards = Region {
            outer: Region::rectangle(20., 10.).outer.reversed(),
            holes: Vec::new(),
        };
        assert!(backwards.check().unwrap_err().contains("counter-clockwise"));
    }

    /// A 90° tilt stands the plane upright: its y axis is the part's z axis.
    #[test]
    fn a_tilted_datum_plane_has_square_axes() {
        let upright = Frame::rotated([0., 0., 0.], 90., 0.);
        assert_eq!(upright.x, [1., 0., 0.]);
        assert_eq!(upright.y, [0., 0., 1.]);
        assert_eq!(upright.normal, [0., -1., 0.]);
        upright.check().expect("an orthonormal frame");
        assert_eq!(upright.point([3., 7.]), [3., 0., 7.]);
        let turned = Frame::rotated([1., 2., 3.], 30., 45.);
        turned.check().expect("an orthonormal frame");
    }
}
