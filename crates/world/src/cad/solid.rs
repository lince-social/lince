use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use serde::{Deserialize, Serialize};

use super::sketch::{Analysis, Curve, Drawing, SNAP_MM};

pub const METHOD: &str = "cad.solids/1";
pub const SCHEMA: &str = "ailuros.solids/1";
pub const MAX_STEPS: usize = 8192;
pub const MAX_SEGMENTS: usize = 1024;
pub const MAX_SECTIONS: usize = 64;
pub const TOLERANCE_MM: f64 = 0.001;
pub const MAX_MM: f64 = 1e5;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub origin: [f64; 3],
    pub x: [f64; 3],
    pub y: [f64; 3],
    pub normal: [f64; 3],
}

impl Frame {
    pub const BASE: Frame = Frame {
        origin: [0., 0., 0.],
        x: [1., 0., 0.],
        y: [0., 1., 0.],
        normal: [0., 0., 1.],
    };

    pub fn at_height(z: f64) -> Frame {
        Frame {
            origin: [0., 0., z],
            ..Frame::BASE
        }
    }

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

    pub fn point(&self, local: [f64; 2]) -> [f64; 3] {
        std::array::from_fn(|i| self.origin[i] + local[0] * self.x[i] + local[1] * self.y[i])
    }

    pub fn local(&self, p: [f64; 3]) -> [f64; 3] {
        let d = sub3(p, self.origin);
        [dot3(d, self.x), dot3(d, self.y), dot3(d, self.normal)]
    }

    pub fn local_direction(&self, d: [f64; 3]) -> [f64; 3] {
        [dot3(d, self.x), dot3(d, self.y), dot3(d, self.normal)]
    }

    pub fn offset(&self, distance: f64) -> Frame {
        Frame {
            origin: std::array::from_fn(|i| self.origin[i] + distance * self.normal[i]),
            ..*self
        }
    }

    pub fn horizontal(&self) -> bool {
        let near =
            |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(p, q)| (p - q).abs() <= 1e-12);
        near(self.x, [1., 0., 0.])
            && near(self.y, [0., 1., 0.])
            && near(self.normal, [0., 0., 1.])
    }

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

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Axis {
    pub origin: [f64; 3],
    pub direction: [f64; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Segment {
    Line {
        from: [f64; 2],
        to: [f64; 2],
    },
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

    pub fn length(&self) -> f64 {
        match *self {
            Segment::Line { from, to } => (to[0] - from[0]).hypot(to[1] - from[1]),
            Segment::Arc {
                radius, sweep_rad, ..
            } => radius * sweep_rad.abs(),
        }
    }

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

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loop {
    pub segments: Vec<Segment>,
}

impl Loop {
    pub fn moments(&self) -> [f64; 3] {
        self.segments.iter().fold([0.; 3], |acc, s| {
            let m = s.moments();
            [acc[0] + m[0], acc[1] + m[1], acc[2] + m[2]]
        })
    }

    pub fn area(&self) -> f64 {
        self.moments()[0]
    }

    pub fn reversed(&self) -> Loop {
        Loop {
            segments: self.segments.iter().rev().map(Segment::reversed).collect(),
        }
    }

    pub fn closed(&self) -> bool {
        let n = self.segments.len();
        n > 0
            && (0..n).all(|i| {
                let (a, b) = (self.segments[i].end(), self.segments[(i + 1) % n].start());
                (a[0] - b[0]).hypot(a[1] - b[1]) <= SNAP_MM
            })
    }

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

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Region {
    pub outer: Loop,
    pub holes: Vec<Loop>,
}

impl Region {
    pub fn contains(&self, p: [f64; 2]) -> bool {
        inside(&self.outer.polyline(), p) && !self.holes.iter().any(|h| inside(&h.polyline(), p))
    }

    pub fn rectangle(width: f64, depth: f64) -> Region {
        Region::rectangle_at([0., 0.], width, depth)
    }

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

    pub fn scaled(&self, f: f64) -> Region {
        let scale = |l: &Loop| Loop {
            segments: l.segments.iter().map(|s| s.scaled(f)).collect(),
        };
        Region {
            outer: scale(&self.outer),
            holes: self.holes.iter().map(scale).collect(),
        }
    }

    pub fn moments(&self) -> [f64; 3] {
        self.holes.iter().fold(self.outer.moments(), |acc, h| {
            let m = h.moments();
            [acc[0] + m[0], acc[1] + m[1], acc[2] + m[2]]
        })
    }

    pub fn area(&self) -> f64 {
        self.moments()[0]
    }

    pub fn centroid(&self) -> [f64; 2] {
        let [a, mx, my] = self.moments();
        [mx / a, my / a]
    }

    pub fn distance_range(&self, origin: [f64; 2], direction: [f64; 2]) -> [f64; 2] {
        self.outer
            .segments
            .iter()
            .map(|s| s.distance_range(origin, direction))
            .fold([f64::INFINITY, f64::NEG_INFINITY], |acc, r| {
                [acc[0].min(r[0]), acc[1].max(r[1])]
            })
    }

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BooleanOp {
    Union,
    Subtract,
    Intersect,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum Step {
    Extrude {
        body: String,
        frame: Frame,
        region: Region,
        height_mm: f64,
        top_scale: f64,
    },
    Revolve {
        body: String,
        frame: Frame,
        region: Region,
        axis_origin: [f64; 2],
        axis_direction: [f64; 2],
        angle_deg: f64,
    },
    Boolean {
        body: String,
        operation: BooleanOp,
        target: String,
        tool: String,
    },
    Hole {
        body: String,
        origin: [f64; 3],
        direction: [f64; 3],
        diameter_mm: f64,
        depth_mm: Option<f64>,
    },
    Fillet {
        body: String,
        edge_point: [f64; 3],
        radius_mm: f64,
    },
    Chamfer {
        body: String,
        edge_point: [f64; 3],
        distance_mm: f64,
    },
    Shell {
        body: String,
        face_point: [f64; 3],
        face_normal: [f64; 3],
        thickness_mm: f64,
    },
    Import {
        body: String,
        file: String,
        sha256: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<String>,
    },
}

impl Step {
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SectionPlane {
    pub section: String,
    pub origin: [f64; 3],
    pub normal: [f64; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Program {
    pub schema: String,
    pub tolerance_mm: f64,
    pub steps: Vec<Step>,
    pub sections: Vec<SectionPlane>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub faces: Vec<FaceWatch>,
}

pub const MAX_FACES: usize = 256;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaceWatch {
    pub reference: String,
    pub body: String,
    pub frame: Frame,
    pub region: Region,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chosen: Option<[f64; 3]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Descendant {
    pub point_mm: [f64; 3],
    pub area_mm2: f64,
    pub outline: Vec<[f64; 2]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaceMatch {
    pub reference: String,
    pub descendants: Vec<Descendant>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chosen: Option<usize>,
}

impl FaceMatch {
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

    pub fn from_json(bytes: &[u8]) -> Result<Program, String> {
        let program: Program =
            serde_json::from_slice(bytes).map_err(|e| format!("unreadable solid program: {e}"))?;
        program.check()?;
        Ok(program)
    }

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

    pub fn imports(&self) -> bool {
        self.steps.iter().any(|s| matches!(s, Step::Import { .. }))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BodyMeasure {
    pub body: String,
    pub volume_mm3: f64,
    pub volume_error_mm3: f64,
    pub area_mm2: f64,
    pub centroid_mm: [f64; 3],
    pub extent_mm: [[f64; 2]; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SectionMeasure {
    pub section: String,
    pub body: String,
    pub area_mm2: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evaluation {
    pub schema: String,
    pub kernel: String,
    pub version: String,
    pub bodies: Vec<BodyMeasure>,
    pub sections: Vec<SectionMeasure>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub faces: Vec<FaceMatch>,
}

impl Evaluation {
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    pub fn from_json(bytes: &[u8], program: &Program) -> Result<Evaluation, String> {
        let e: Evaluation =
            serde_json::from_slice(bytes).map_err(|e| format!("unreadable solid evaluation: {e}"))?;
        e.check(program)?;
        Ok(e)
    }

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

    pub fn face(&self, reference: &str) -> Option<&FaceMatch> {
        self.faces.iter().find(|m| m.reference == reference)
    }

    pub fn body(&self, body: &str) -> Option<&BodyMeasure> {
        self.bodies.iter().find(|b| b.body == body)
    }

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

fn within(t: f64, start: f64, sweep: f64) -> bool {
    let (from, span) = if sweep >= 0. {
        (start, sweep)
    } else {
        (start + sweep, -sweep)
    };
    (t - from).rem_euclid(TAU) <= span + 1e-12
}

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

fn crossings(loops: &[&Loop]) -> Result<(), String> {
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
        let [low, high] = region.distance_range([0., 0.], [1., 0.]);
        assert!(low.abs() < 1e-12 && (high - 4.).abs() < 1e-12);
    }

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
