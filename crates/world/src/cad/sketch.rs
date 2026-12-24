use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{PI, TAU};
use std::fmt;

use nalgebra::{DMatrix, DVector, SymmetricEigen};

use super::history::{Error, Parameter};

pub const SNAP_MM: f64 = 0.001;
pub const MET: f64 = 1e-9;
pub const MAX_POINTS: usize = 128;
pub const MAX_CURVES: usize = 64;
pub const MAX_CONSTRAINTS: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    Line { a: usize, b: usize },
    Circle { centre: usize, radius: f64 },
    Arc {
        centre: usize,
        start: usize,
        end: usize,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Rule {
    Coincident { p: usize, q: usize },
    Fix { p: usize, x: Parameter, y: Parameter },
    Horizontal { line: usize },
    Vertical { line: usize },
    Distance { p: usize, q: usize, value: Parameter },
    Radius { curve: usize, value: Parameter },
    Angle { from: usize, to: usize, value: Parameter },
    Tangent { a: usize, b: usize },
    Symmetric { p: usize, q: usize, about: usize },
    On { p: usize, curve: usize },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Constraint {
    pub rule: Rule,
    pub suppressed: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawing {
    pub points: Vec<[f64; 2]>,
    pub curves: Vec<Curve>,
    pub constraints: Vec<Constraint>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Line { from: [f64; 2], to: [f64; 2] },
    Circle { centre: [f64; 2], radius: f64 },
    Arc {
        centre: [f64; 2],
        radius: f64,
        start_deg: f64,
        end_deg: f64,
    },
    Trim { curve: usize, at: [f64; 2] },
    Constrain(Rule),
    Suppress(usize),
    Restore(usize),
}

fn p(i: usize) -> String {
    format!("p{}", i + 1)
}
fn e(i: usize) -> String {
    format!("e{}", i + 1)
}
fn k(i: usize) -> String {
    format!("k{}", i + 1)
}
fn value_text(v: &Parameter) -> String {
    match v.drives() {
        Some(name) => name.to_owned(),
        None => format!("{} {}", v.text, v.unit),
    }
}
fn coordinate(v: f64) -> String {
    super::edit::number(v)
}

impl fmt::Display for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Rule::Coincident { p: a, q: b } => write!(f, "coincident {} {}", p(*a), p(*b)),
            Rule::Fix { p: a, x, y } => {
                write!(f, "fix {} = {}, {}", p(*a), value_text(x), value_text(y))
            }
            Rule::Horizontal { line } => write!(f, "horizontal {}", e(*line)),
            Rule::Vertical { line } => write!(f, "vertical {}", e(*line)),
            Rule::Distance { p: a, q: b, value } => {
                write!(f, "distance {} {} = {}", p(*a), p(*b), value_text(value))
            }
            Rule::Radius { curve, value } => {
                write!(f, "radius {} = {}", e(*curve), value_text(value))
            }
            Rule::Angle { from, to, value } => {
                write!(f, "angle {} {} = {}", e(*from), e(*to), value_text(value))
            }
            Rule::Tangent { a, b } => write!(f, "tangent {} {}", e(*a), e(*b)),
            Rule::Symmetric { p: a, q: b, about } => {
                write!(f, "symmetric {} {} about {}", p(*a), p(*b), e(*about))
            }
            Rule::On { p: a, curve } => write!(f, "on {} {}", p(*a), e(*curve)),
        }
    }
}

impl fmt::Display for Op {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let xy = |v: [f64; 2]| format!("{},{}", coordinate(v[0]), coordinate(v[1]));
        match self {
            Op::Line { from, to } => write!(f, "line {} {}", xy(*from), xy(*to)),
            Op::Circle { centre, radius } => {
                write!(f, "circle {} r {}", xy(*centre), coordinate(*radius))
            }
            Op::Arc {
                centre,
                radius,
                start_deg,
                end_deg,
            } => write!(
                f,
                "arc {} r {} from {} to {}",
                xy(*centre),
                coordinate(*radius),
                coordinate(*start_deg),
                coordinate(*end_deg)
            ),
            Op::Trim { curve, at } => write!(f, "trim {} at {}", e(*curve), xy(*at)),
            Op::Constrain(rule) => write!(f, "{rule}"),
            Op::Suppress(i) => write!(f, "suppress {}", k(*i)),
            Op::Restore(i) => write!(f, "restore {}", k(*i)),
        }
    }
}

fn refuse(reason: impl Into<String>) -> Error {
    Error::Refused {
        reason: reason.into(),
    }
}

fn index(word: &str, prefix: char) -> Result<usize, Error> {
    word.strip_prefix(prefix)
        .and_then(|n| n.parse::<usize>().ok())
        .filter(|n| *n >= 1)
        .map(|n| n - 1)
        .ok_or_else(|| refuse(format!("{word:?} is not a {prefix}-name such as {prefix}1")))
}

fn number(word: &str) -> Result<f64, Error> {
    word.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| refuse(format!("{word:?} is not a number")))
}

fn pair(word: &str) -> Result<[f64; 2], Error> {
    let word = word.trim().trim_end_matches("mm");
    let (x, y) = word
        .split_once(',')
        .ok_or_else(|| refuse(format!("{word:?} is not a point x,y in mm")))?;
    Ok([number(x)?, number(y)?])
}

pub fn parse_rule(text: &str) -> Result<Rule, Error> {
    let (left, value) = match text.split_once('=') {
        Some((left, value)) => (left, Some(value.trim())),
        None => (text, None),
    };
    let words: Vec<&str> = left.split_whitespace().collect();
    let need = |unit: &str| -> Result<Parameter, Error> {
        let value = value.ok_or_else(|| refuse(format!("{} needs = and a value", text.trim())))?;
        Parameter::typed(value, unit)
    };
    let none = || -> Result<(), Error> {
        match value {
            None => Ok(()),
            Some(_) => Err(refuse(format!("{} takes no value", text.trim()))),
        }
    };
    let rule = match words.as_slice() {
        ["coincident", a, b] => {
            none()?;
            Rule::Coincident {
                p: index(a, 'p')?,
                q: index(b, 'p')?,
            }
        }
        ["fix", a] => {
            let value = value.ok_or_else(|| refuse("fix needs = x, y in mm"))?;
            let (x, y) = value
                .split_once(',')
                .ok_or_else(|| refuse("fix needs = x, y in mm"))?;
            Rule::Fix {
                p: index(a, 'p')?,
                x: Parameter::typed(x, "mm")?,
                y: Parameter::typed(y, "mm")?,
            }
        }
        ["horizontal", l] => {
            none()?;
            Rule::Horizontal {
                line: index(l, 'e')?,
            }
        }
        ["vertical", l] => {
            none()?;
            Rule::Vertical {
                line: index(l, 'e')?,
            }
        }
        ["distance", a, b] => Rule::Distance {
            p: index(a, 'p')?,
            q: index(b, 'p')?,
            value: need("mm")?,
        },
        ["radius", c] => Rule::Radius {
            curve: index(c, 'e')?,
            value: need("mm")?,
        },
        ["angle", a, b] => Rule::Angle {
            from: index(a, 'e')?,
            to: index(b, 'e')?,
            value: need("deg")?,
        },
        ["tangent", a, b] => {
            none()?;
            Rule::Tangent {
                a: index(a, 'e')?,
                b: index(b, 'e')?,
            }
        }
        ["symmetric", a, b, "about", l] | ["symmetric", a, b, l] => {
            none()?;
            Rule::Symmetric {
                p: index(a, 'p')?,
                q: index(b, 'p')?,
                about: index(l, 'e')?,
            }
        }
        ["on", a, c] => {
            none()?;
            Rule::On {
                p: index(a, 'p')?,
                curve: index(c, 'e')?,
            }
        }
        _ => {
            return Err(refuse(format!(
                "{:?} is not a drawing command: line x,y x,y · circle x,y r R · arc x,y r R from \
                 A to B · trim eN at x,y · suppress kN · restore kN · coincident, fix, \
                 horizontal, vertical, distance, radius, angle, tangent, symmetric or on",
                text.trim()
            )));
        }
    };
    Ok(rule)
}

pub fn parse_op(text: &str) -> Result<Op, Error> {
    let words: Vec<&str> = text.split_whitespace().collect();
    match words.as_slice() {
        ["line", a, b] => Ok(Op::Line {
            from: pair(a)?,
            to: pair(b)?,
        }),
        ["circle", c, "r", r] => Ok(Op::Circle {
            centre: pair(c)?,
            radius: number(r.trim_end_matches("mm"))?,
        }),
        ["arc", c, "r", r, "from", a, "to", b] => Ok(Op::Arc {
            centre: pair(c)?,
            radius: number(r.trim_end_matches("mm"))?,
            start_deg: number(a)?,
            end_deg: number(b)?,
        }),
        ["trim", c, "at", at] => Ok(Op::Trim {
            curve: index(c, 'e')?,
            at: pair(at)?,
        }),
        ["suppress", c] => Ok(Op::Suppress(index(c, 'k')?)),
        ["restore", c] => Ok(Op::Restore(index(c, 'k')?)),
        _ => parse_rule(text).map(Op::Constrain),
    }
}

impl Drawing {
    fn point_at(&mut self, at: [f64; 2]) -> Result<usize, String> {
        if let Some(i) = self
            .points
            .iter()
            .position(|q| (q[0] - at[0]).hypot(q[1] - at[1]) <= SNAP_MM)
        {
            return Ok(i);
        }
        if self.points.len() >= MAX_POINTS {
            return Err(format!("a drawing holds at most {MAX_POINTS} points"));
        }
        if at.iter().any(|v| !v.is_finite() || v.abs() > 1e5) {
            return Err("a point needs finite coordinates within 100 m".into());
        }
        self.points.push(at);
        Ok(self.points.len() - 1)
    }

    fn add_curve(&mut self, curve: Curve) -> Result<usize, String> {
        if self.curves.len() >= MAX_CURVES {
            return Err(format!("a drawing holds at most {MAX_CURVES} curves"));
        }
        self.curves.push(curve);
        Ok(self.curves.len() - 1)
    }

    fn add_rule(&mut self, rule: Rule) -> Result<usize, String> {
        self.check(&rule)?;
        if self.constraints.len() >= MAX_CONSTRAINTS {
            return Err(format!("a drawing holds at most {MAX_CONSTRAINTS} constraints"));
        }
        self.constraints.push(Constraint {
            rule,
            suppressed: false,
        });
        Ok(self.constraints.len() - 1)
    }

    fn point(&self, i: usize) -> Result<(), String> {
        (i < self.points.len())
            .then_some(())
            .ok_or_else(|| format!("the drawing has no {}", p(i)))
    }

    fn curve(&self, i: usize) -> Result<Curve, String> {
        self.curves
            .get(i)
            .copied()
            .ok_or_else(|| format!("the drawing has no {}", e(i)))
    }

    fn line(&self, i: usize) -> Result<(), String> {
        match self.curve(i)? {
            Curve::Line { .. } => Ok(()),
            _ => Err(format!("{} is not a line", e(i))),
        }
    }

    fn round(&self, i: usize) -> Result<(), String> {
        match self.curve(i)? {
            Curve::Line { .. } => Err(format!("{} is a line, not a circle or an arc", e(i))),
            _ => Ok(()),
        }
    }

    pub fn check(&self, rule: &Rule) -> Result<(), String> {
        match rule {
            Rule::Coincident { p: a, q: b } | Rule::Distance { p: a, q: b, .. } => {
                self.point(*a)?;
                self.point(*b)?;
                if a == b {
                    return Err(format!("{} is named twice", p(*a)));
                }
            }
            Rule::Fix { p: a, .. } => self.point(*a)?,
            Rule::Horizontal { line } | Rule::Vertical { line } => self.line(*line)?,
            Rule::Radius { curve, .. } => self.round(*curve)?,
            Rule::Angle { from, to, .. } => {
                self.line(*from)?;
                self.line(*to)?;
                if from == to {
                    return Err(format!("an angle needs two lines, not {} twice", e(*from)));
                }
            }
            Rule::Tangent { a, b } => {
                self.curve(*a)?;
                self.curve(*b)?;
                if a == b || (self.line(*a).is_ok() && self.line(*b).is_ok()) {
                    return Err(format!(
                        "a tangency needs a circle or an arc, and two curves, not {} and {}",
                        e(*a),
                        e(*b)
                    ));
                }
            }
            Rule::Symmetric { p: a, q: b, about } => {
                self.point(*a)?;
                self.point(*b)?;
                self.line(*about)?;
            }
            Rule::On { p: a, curve } => {
                self.point(*a)?;
                self.curve(*curve)?;
            }
        }
        Ok(())
    }

    pub fn apply(&self, op: &Op) -> Result<Drawing, String> {
        let mut next = self.clone();
        match op {
            Op::Line { from, to } => {
                let a = next.point_at(*from)?;
                let b = next.point_at(*to)?;
                if a == b {
                    return Err("a line needs two distinct ends".into());
                }
                next.add_curve(Curve::Line { a, b })?;
            }
            Op::Circle { centre, radius } => {
                if !(radius.is_finite() && *radius > SNAP_MM) {
                    return Err(format!("a circle needs a radius above {SNAP_MM} mm"));
                }
                let centre = next.point_at(*centre)?;
                next.add_curve(Curve::Circle {
                    centre,
                    radius: *radius,
                })?;
            }
            Op::Arc {
                centre,
                radius,
                start_deg,
                end_deg,
            } => {
                if !(radius.is_finite() && *radius > SNAP_MM) {
                    return Err(format!("an arc needs a radius above {SNAP_MM} mm"));
                }
                let at = |deg: f64| {
                    let t = deg.to_radians();
                    [centre[0] + radius * t.cos(), centre[1] + radius * t.sin()]
                };
                let c = next.point_at(*centre)?;
                let start = next.point_at(at(*start_deg))?;
                let end = next.point_at(at(*end_deg))?;
                if start == end {
                    return Err("an arc needs distinct start and end angles".into());
                }
                next.add_curve(Curve::Arc {
                    centre: c,
                    start,
                    end,
                })?;
            }
            Op::Trim { curve, at } => next.trim(*curve, *at)?,
            Op::Constrain(rule) => {
                next.add_rule(rule.clone())?;
            }
            Op::Suppress(i) | Op::Restore(i) => {
                let c = next
                    .constraints
                    .get_mut(*i)
                    .ok_or_else(|| format!("the drawing has no {}", k(*i)))?;
                c.suppressed = matches!(op, Op::Suppress(_));
            }
        }
        Ok(next)
    }

    fn crossings(&self, i: usize) -> Vec<([f64; 2], usize)> {
        let mut out = Vec::new();
        for j in (0..self.curves.len()).filter(|j| *j != i) {
            for at in meet(self, self.curves[i], self.curves[j]) {
                out.push((at, j));
            }
        }
        out
    }

    fn cut_point(&mut self, at: [f64; 2], against: usize) -> Result<usize, String> {
        let before = self.points.len();
        let point = self.point_at(at)?;
        if point == before {
            self.add_rule(Rule::On {
                p: point,
                curve: against,
            })?;
        }
        Ok(point)
    }

    fn trim(&mut self, i: usize, pick: [f64; 2]) -> Result<(), String> {
        let curve = self.curve(i)?;
        let crossings = self.crossings(i);
        let nothing = || format!("{} crosses no other curve there: nothing to trim against", e(i));
        match curve {
            Curve::Line { a, b } => {
                let (pa, pb) = (self.points[a], self.points[b]);
                let param = |q: [f64; 2]| {
                    let d = sub(pb, pa);
                    dot(sub(q, pa), d) / dot(d, d).max(1e-24)
                };
                let t0 = param(pick).clamp(0., 1.);
                let inner: Vec<(f64, [f64; 2], usize)> = crossings
                    .iter()
                    .map(|(q, j)| (param(*q), *q, *j))
                    .filter(|(t, _, _)| *t > 1e-9 && *t < 1. - 1e-9)
                    .collect();
                let lo = inner
                    .iter()
                    .filter(|c| c.0 < t0)
                    .max_by(|x, y| x.0.total_cmp(&y.0))
                    .copied();
                let hi = inner
                    .iter()
                    .filter(|c| c.0 > t0)
                    .min_by(|x, y| x.0.total_cmp(&y.0))
                    .copied();
                match (lo, hi) {
                    (None, None) => return Err(nothing()),
                    (None, Some((_, q, j))) => {
                        let start = self.cut_point(q, j)?;
                        self.curves[i] = Curve::Line { a: start, b };
                    }
                    (Some((_, q, j)), None) => {
                        let end = self.cut_point(q, j)?;
                        self.curves[i] = Curve::Line { a, b: end };
                    }
                    (Some((_, q1, j1)), Some((_, q2, j2))) => {
                        let end = self.cut_point(q1, j1)?;
                        let start = self.cut_point(q2, j2)?;
                        self.curves[i] = Curve::Line { a, b: end };
                        self.add_curve(Curve::Line { a: start, b })?;
                    }
                }
            }
            Curve::Circle { centre, .. } => {
                let c = self.points[centre];
                let angle = |q: [f64; 2]| (q[1] - c[1]).atan2(q[0] - c[0]).rem_euclid(TAU);
                let t0 = angle(pick);
                let mut around: Vec<(f64, [f64; 2], usize)> =
                    crossings.iter().map(|(q, j)| (angle(*q), *q, *j)).collect();
                around.sort_by(|x, y| x.0.total_cmp(&y.0));
                around.dedup_by(|x, y| (x.0 - y.0).abs() < 1e-9);
                if around.len() < 2 {
                    return Err(format!(
                        "{} crosses other curves in fewer than two places: nothing to trim \
                         between",
                        e(i)
                    ));
                }
                let after = around
                    .iter()
                    .find(|x| x.0 > t0)
                    .copied()
                    .unwrap_or(around[0]);
                let before = around
                    .iter()
                    .rev()
                    .find(|x| x.0 < t0)
                    .copied()
                    .unwrap_or(around[around.len() - 1]);
                let start = self.cut_point(after.1, after.2)?;
                let end = self.cut_point(before.1, before.2)?;
                self.curves[i] = Curve::Arc { centre, start, end };
            }
            Curve::Arc { centre, start, end } => {
                let c = self.points[centre];
                let s = (self.points[start][1] - c[1])
                    .atan2(self.points[start][0] - c[0])
                    .rem_euclid(TAU);
                let along = |q: [f64; 2]| ((q[1] - c[1]).atan2(q[0] - c[0]) - s).rem_euclid(TAU);
                let span = along(self.points[end]);
                let t0 = along(pick).min(span);
                let inner: Vec<(f64, [f64; 2], usize)> = crossings
                    .iter()
                    .map(|(q, j)| (along(*q), *q, *j))
                    .filter(|(t, _, _)| *t > 1e-9 && *t < span - 1e-9)
                    .collect();
                let lo = inner
                    .iter()
                    .filter(|x| x.0 < t0)
                    .max_by(|x, y| x.0.total_cmp(&y.0))
                    .copied();
                let hi = inner
                    .iter()
                    .filter(|x| x.0 > t0)
                    .min_by(|x, y| x.0.total_cmp(&y.0))
                    .copied();
                match (lo, hi) {
                    (None, None) => return Err(nothing()),
                    (None, Some((_, q, j))) => {
                        let new_start = self.cut_point(q, j)?;
                        self.curves[i] = Curve::Arc {
                            centre,
                            start: new_start,
                            end,
                        };
                    }
                    (Some((_, q, j)), None) => {
                        let new_end = self.cut_point(q, j)?;
                        self.curves[i] = Curve::Arc {
                            centre,
                            start,
                            end: new_end,
                        };
                    }
                    (Some((_, q1, j1)), Some((_, q2, j2))) => {
                        let new_end = self.cut_point(q1, j1)?;
                        let new_start = self.cut_point(q2, j2)?;
                        self.curves[i] = Curve::Arc {
                            centre,
                            start,
                            end: new_end,
                        };
                        self.add_curve(Curve::Arc {
                            centre,
                            start: new_start,
                            end,
                        })?;
                    }
                }
            }
        }
        Ok(())
    }

    pub fn samples(
        &self,
        i: usize,
        points: &[[f64; 2]],
        radii: &BTreeMap<usize, f64>,
    ) -> Vec<[f64; 2]> {
        match self.curves.get(i) {
            None => Vec::new(),
            Some(Curve::Line { a, b }) => vec![points[*a], points[*b]],
            Some(Curve::Circle { centre, radius }) => {
                let c = points[*centre];
                let r = radii.get(&i).copied().unwrap_or(*radius);
                (0..=64)
                    .map(|n| {
                        let t = TAU * n as f64 / 64.;
                        [c[0] + r * t.cos(), c[1] + r * t.sin()]
                    })
                    .collect()
            }
            Some(Curve::Arc { centre, start, end }) => {
                let c = points[*centre];
                let s = points[*start];
                let r = (s[0] - c[0]).hypot(s[1] - c[1]);
                let a0 = (s[1] - c[1]).atan2(s[0] - c[0]);
                let q = points[*end];
                let span = ((q[1] - c[1]).atan2(q[0] - c[0]) - a0).rem_euclid(TAU);
                (0..=32)
                    .map(|n| {
                        let t = a0 + span * n as f64 / 32.;
                        [c[0] + r * t.cos(), c[1] + r * t.sin()]
                    })
                    .collect()
            }
        }
    }

    pub fn curve_points(&self, i: usize) -> Vec<usize> {
        match self.curves.get(i) {
            Some(Curve::Line { a, b }) => vec![*a, *b],
            Some(Curve::Circle { centre, .. }) => vec![*centre],
            Some(Curve::Arc { centre, start, end }) => vec![*centre, *start, *end],
            None => Vec::new(),
        }
    }
}

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn norm(a: [f64; 2]) -> f64 {
    a[0].hypot(a[1])
}

enum Shape {
    Segment([f64; 2], [f64; 2]),
    Round([f64; 2], f64, f64, f64),
}

fn shape(d: &Drawing, c: Curve) -> Shape {
    match c {
        Curve::Line { a, b } => Shape::Segment(d.points[a], d.points[b]),
        Curve::Circle { centre, radius } => Shape::Round(d.points[centre], radius, 0., TAU),
        Curve::Arc { centre, start, end } => {
            let c = d.points[centre];
            let s = d.points[start];
            let q = d.points[end];
            let from = (s[1] - c[1]).atan2(s[0] - c[0]);
            let span = ((q[1] - c[1]).atan2(q[0] - c[0]) - from).rem_euclid(TAU);
            Shape::Round(c, norm(sub(s, c)), from, span)
        }
    }
}

fn on_shape(s: &Shape, q: [f64; 2]) -> bool {
    match s {
        Shape::Segment(a, b) => {
            let d = sub(*b, *a);
            let t = dot(sub(q, *a), d) / dot(d, d).max(1e-24);
            (-1e-9..=1. + 1e-9).contains(&t)
        }
        Shape::Round(c, _, from, span) => {
            *span >= TAU - 1e-12
                || ((q[1] - c[1]).atan2(q[0] - c[0]) - from).rem_euclid(TAU) <= span + 1e-9
        }
    }
}

fn meet(d: &Drawing, x: Curve, y: Curve) -> Vec<[f64; 2]> {
    let (sx, sy) = (shape(d, x), shape(d, y));
    let found: Vec<[f64; 2]> = match (&sx, &sy) {
        (Shape::Segment(a, b), Shape::Segment(c, e)) => {
            let (r, s) = (sub(*b, *a), sub(*e, *c));
            let den = cross(r, s);
            if den.abs() < 1e-12 {
                Vec::new()
            } else {
                let t = cross(sub(*c, *a), s) / den;
                vec![[a[0] + t * r[0], a[1] + t * r[1]]]
            }
        }
        (Shape::Segment(a, b), Shape::Round(c, r, ..))
        | (Shape::Round(c, r, ..), Shape::Segment(a, b)) => {
            let dv = sub(*b, *a);
            let f = sub(*a, *c);
            let (qa, qb, qc) = (dot(dv, dv), 2. * dot(f, dv), dot(f, f) - r * r);
            let disc = qb * qb - 4. * qa * qc;
            if qa < 1e-24 || disc < 0. {
                Vec::new()
            } else {
                let root = disc.sqrt();
                [(-qb - root) / (2. * qa), (-qb + root) / (2. * qa)]
                    .iter()
                    .map(|t| [a[0] + t * dv[0], a[1] + t * dv[1]])
                    .collect()
            }
        }
        (Shape::Round(c1, r1, ..), Shape::Round(c2, r2, ..)) => {
            let dv = sub(*c2, *c1);
            let dist = norm(dv);
            if dist < 1e-12 || dist > r1 + r2 || dist < (r1 - r2).abs() {
                Vec::new()
            } else {
                let along = (r1 * r1 - r2 * r2 + dist * dist) / (2. * dist);
                let h = (r1 * r1 - along * along).max(0.).sqrt();
                let m = [c1[0] + along * dv[0] / dist, c1[1] + along * dv[1] / dist];
                vec![
                    [m[0] - h * dv[1] / dist, m[1] + h * dv[0] / dist],
                    [m[0] + h * dv[1] / dist, m[1] - h * dv[0] / dist],
                ]
            }
        }
    };
    found
        .into_iter()
        .filter(|q| on_shape(&sx, *q) && on_shape(&sy, *q))
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Owner {
    Constraint(usize),
    Arc(usize),
}

struct Unknowns {
    point: BTreeMap<usize, usize>,
    radius: BTreeMap<usize, usize>,
    start: Vec<f64>,
}

impl Unknowns {
    fn of(d: &Drawing) -> Unknowns {
        let mut used = BTreeSet::new();
        for (i, _) in d.curves.iter().enumerate() {
            used.extend(d.curve_points(i));
        }
        for c in d.constraints.iter().filter(|c| !c.suppressed) {
            match &c.rule {
                Rule::Coincident { p, q } | Rule::Distance { p, q, .. } => {
                    used.extend([*p, *q]);
                }
                Rule::Symmetric { p, q, .. } => used.extend([*p, *q]),
                Rule::Fix { p, .. } | Rule::On { p, .. } => {
                    used.insert(*p);
                }
                _ => {}
            }
        }
        let mut point = BTreeMap::new();
        let mut radius = BTreeMap::new();
        let mut start = Vec::new();
        for p in used {
            point.insert(p, start.len());
            start.extend(d.points[p]);
        }
        for (i, c) in d.curves.iter().enumerate() {
            if let Curve::Circle { radius: r, .. } = c {
                radius.insert(i, start.len());
                start.push(*r);
            }
        }
        Unknowns {
            point,
            radius,
            start,
        }
    }
}

#[derive(Clone)]
struct Values(BTreeMap<usize, Vec<f64>>);

fn values(
    d: &Drawing,
    value: &dyn Fn(&Parameter, &str) -> Result<f64, String>,
) -> Result<Values, String> {
    let mut out = BTreeMap::new();
    for (i, c) in d.constraints.iter().enumerate().filter(|(_, c)| !c.suppressed) {
        d.check(&c.rule).map_err(|why| format!("{}: {why}", k(i)))?;
        let read = |p: &Parameter, unit: &str| {
            value(p, unit).map_err(|why| format!("{}: {why}", k(i)))
        };
        let v = match &c.rule {
            Rule::Fix { x, y, .. } => vec![read(x, "mm")?, read(y, "mm")?],
            Rule::Distance { value, .. } => {
                let v = read(value, "mm")?;
                if v < 0. {
                    return Err(format!("{}: a distance cannot be negative", k(i)));
                }
                vec![v]
            }
            Rule::Radius { value, .. } => {
                let v = read(value, "mm")?;
                if v <= 0. {
                    return Err(format!("{}: a radius must be positive", k(i)));
                }
                vec![v]
            }
            Rule::Angle { value, .. } => vec![read(value, "deg")?.to_radians()],
            _ => Vec::new(),
        };
        out.insert(i, v);
    }
    Ok(Values(out))
}

fn residuals(
    d: &Drawing,
    u: &Unknowns,
    vals: &Values,
    owners: &[Owner],
    x: &[f64],
) -> Vec<(Owner, f64)> {
    let pt = |i: usize| match u.point.get(&i) {
        Some(&at) => [x[at], x[at + 1]],
        None => d.points[i],
    };
    let radius = |c: usize| match d.curves[c] {
        Curve::Circle { radius, .. } => u.radius.get(&c).map_or(radius, |&at| x[at]),
        Curve::Arc { centre, start, .. } => norm(sub(pt(start), pt(centre))),
        Curve::Line { .. } => 0.,
    };
    let centre = |c: usize| match d.curves[c] {
        Curve::Circle { centre, .. } | Curve::Arc { centre, .. } => pt(centre),
        Curve::Line { a, .. } => pt(a),
    };
    let ends = |l: usize| match d.curves[l] {
        Curve::Line { a, b } => (pt(a), pt(b)),
        _ => ([0., 0.], [1., 0.]),
    };
    let off = |l: usize, q: [f64; 2]| {
        let (a, b) = ends(l);
        cross(sub(b, a), sub(q, a)) / norm(sub(b, a)).max(1e-12)
    };
    let mut out = Vec::new();
    for &owner in owners {
        match owner {
            Owner::Arc(c) => {
                if let Curve::Arc { centre: m, start, end } = d.curves[c] {
                    let o = pt(m);
                    out.push((owner, norm(sub(pt(end), o)) - norm(sub(pt(start), o))));
                }
            }
            Owner::Constraint(i) => {
                let v = vals.0.get(&i).cloned().unwrap_or_default();
                match &d.constraints[i].rule {
                    Rule::Coincident { p, q } => {
                        let r = sub(pt(*p), pt(*q));
                        out.extend([(owner, r[0]), (owner, r[1])]);
                    }
                    Rule::Fix { p, .. } => {
                        let q = pt(*p);
                        out.extend([(owner, q[0] - v[0]), (owner, q[1] - v[1])]);
                    }
                    Rule::Horizontal { line } => {
                        let (a, b) = ends(*line);
                        out.push((owner, b[1] - a[1]));
                    }
                    Rule::Vertical { line } => {
                        let (a, b) = ends(*line);
                        out.push((owner, b[0] - a[0]));
                    }
                    Rule::Distance { p, q, .. } => {
                        out.push((owner, norm(sub(pt(*p), pt(*q))) - v[0]))
                    }
                    Rule::Radius { curve, .. } => out.push((owner, radius(*curve) - v[0])),
                    Rule::Angle { from, to, .. } => {
                        let (a, b) = ends(*from);
                        let (c, e) = ends(*to);
                        let (s, t) = (sub(b, a), sub(e, c));
                        let angle = cross(s, t).atan2(dot(s, t));
                        let diff = (angle - v[0] + PI).rem_euclid(TAU) - PI;
                        out.push((owner, diff));
                    }
                    Rule::Tangent { a, b } => {
                        let line = |c: usize| matches!(d.curves[c], Curve::Line { .. });
                        let r = if line(*a) || line(*b) {
                            let (l, c) = if line(*a) { (*a, *b) } else { (*b, *a) };
                            off(l, centre(c)).abs() - radius(c)
                        } else {
                            let (r1, r2) = (radius(*a), radius(*b));
                            let dist = norm(sub(centre(*a), centre(*b)));
                            if dist < r1.max(r2) {
                                dist - (r1 - r2).abs()
                            } else {
                                dist - (r1 + r2)
                            }
                        };
                        out.push((owner, r));
                    }
                    Rule::Symmetric { p, q, about } => {
                        let (a, b) = ends(*about);
                        let (pp, qq) = (pt(*p), pt(*q));
                        let mid = [(pp[0] + qq[0]) / 2., (pp[1] + qq[1]) / 2.];
                        let dir = sub(b, a);
                        out.push((owner, off(*about, mid)));
                        out.push((owner, dot(sub(qq, pp), dir) / norm(dir).max(1e-12)));
                    }
                    Rule::On { p, curve } => {
                        let q = pt(*p);
                        let r = match d.curves[*curve] {
                            Curve::Line { .. } => off(*curve, q),
                            _ => norm(sub(q, centre(*curve))) - radius(*curve),
                        };
                        out.push((owner, r));
                    }
                }
            }
        }
    }
    out
}

fn jacobian(
    d: &Drawing,
    u: &Unknowns,
    vals: &Values,
    owners: &[Owner],
    x: &[f64],
    m: usize,
) -> DMatrix<f64> {
    let mut j = DMatrix::zeros(m, x.len());
    let mut probe = x.to_vec();
    for c in 0..x.len() {
        let h = 1e-6 * x[c].abs().max(1.);
        probe[c] = x[c] + h;
        let up = residuals(d, u, vals, owners, &probe);
        probe[c] = x[c] - h;
        let down = residuals(d, u, vals, owners, &probe);
        probe[c] = x[c];
        for r in 0..m {
            j[(r, c)] = (up[r].1 - down[r].1) / (2. * h);
        }
    }
    j
}

struct Solved {
    x: Vec<f64>,
    worst: f64,
    rows: Vec<(Owner, f64)>,
}

fn solve(d: &Drawing, u: &Unknowns, vals: &Values, owners: &[Owner], x: &[f64]) -> Solved {
    let mut x = x.to_vec();
    let mut rows = residuals(d, u, vals, owners, &x);
    fn cost(rows: &[(Owner, f64)]) -> f64 {
        rows.iter().map(|r| r.1 * r.1).sum()
    }
    let mut now = cost(&rows);
    let mut lambda = 1e-3;
    let n = x.len();
    for _ in 0..200 {
        let worst = rows.iter().map(|r| r.1.abs()).fold(0., f64::max);
        if worst <= MET * 1e-2 || n == 0 || rows.is_empty() {
            break;
        }
        let j = jacobian(d, u, vals, owners, &x, rows.len());
        let f = DVector::from_iterator(rows.len(), rows.iter().map(|r| r.1));
        let jt = j.transpose();
        let g = &jt * &f;
        let a = &jt * &j;
        let mut improved = false;
        for _ in 0..30 {
            let mut damped = a.clone();
            for c in 0..n {
                damped[(c, c)] += lambda * (a[(c, c)].max(1e-9));
            }
            let Some(chol) = damped.cholesky() else {
                lambda *= 10.;
                continue;
            };
            let step = chol.solve(&(-&g));
            let trial: Vec<f64> = x.iter().zip(step.iter()).map(|(a, b)| a + b).collect();
            let next = residuals(d, u, vals, owners, &trial);
            let then = cost(&next);
            if then < now {
                x = trial;
                rows = next;
                now = then;
                lambda = (lambda / 3.).max(1e-12);
                improved = true;
                break;
            }
            lambda *= 4.;
        }
        if !improved {
            break;
        }
    }
    let worst = rows.iter().map(|r| r.1.abs()).fold(0., f64::max);
    Solved { x, worst, rows }
}

fn rank(j: &DMatrix<f64>) -> (usize, Vec<f64>, DMatrix<f64>) {
    if j.ncols() == 0 {
        return (0, Vec::new(), DMatrix::zeros(0, 0));
    }
    let eigen = SymmetricEigen::new(j.transpose() * j);
    let values: Vec<f64> = eigen.eigenvalues.iter().copied().collect();
    let top = values.iter().copied().fold(0., f64::max).max(1.);
    let rank = values.iter().filter(|v| **v > 1e-14 * top).count();
    (rank, values, eigen.eigenvectors)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Conflict {
    pub repeats: bool,
    pub constraints: Vec<usize>,
    pub arcs: Vec<usize>,
    pub repairs: Vec<usize>,
}

impl fmt::Display for Conflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut names: Vec<String> = self.constraints.iter().map(|i| k(*i)).collect();
        names.extend(self.arcs.iter().map(|c| format!("the radius of arc {}", e(*c))));
        write!(
            f,
            "constraints {} {}",
            names.join(", "),
            if self.repeats {
                "repeat one another"
            } else {
                "contradict one another"
            }
        )?;
        if !self.repairs.is_empty() {
            write!(
                f,
                " · repairs: {}",
                self.repairs
                    .iter()
                    .map(|i| format!("suppress {}", k(*i)))
                    .collect::<Vec<_>>()
                    .join(" | ")
            )?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Analysis {
    pub points: Vec<[f64; 2]>,
    pub radii: BTreeMap<usize, f64>,
    pub freedoms: usize,
    pub free_points: BTreeSet<usize>,
    pub free_radii: BTreeSet<usize>,
    pub conflict: Option<Conflict>,
}

impl Analysis {
    pub fn free_curve(&self, d: &Drawing, i: usize) -> bool {
        self.free_radii.contains(&i)
            || d.curve_points(i)
                .iter()
                .any(|p| self.free_points.contains(p))
    }

    pub fn freedoms_text(&self, d: &Drawing) -> String {
        if self.freedoms == 0 {
            return "0 freedoms: the drawing is fully constrained".to_owned();
        }
        let mut free: Vec<String> = self.free_points.iter().map(|i| p(*i)).collect();
        free.extend(self.free_radii.iter().map(|c| format!("radius of {}", e(*c))));
        let curves: Vec<String> = (0..d.curves.len())
            .filter(|i| self.free_curve(d, *i))
            .map(e)
            .collect();
        format!(
            "{} freedom(s) left · free: {} · curves that can still move: {}",
            self.freedoms,
            free.join(", "),
            if curves.is_empty() {
                "none".to_owned()
            } else {
                curves.join(", ")
            }
        )
    }
}

fn live_owners(d: &Drawing) -> Vec<Owner> {
    let mut owners: Vec<Owner> = d
        .curves
        .iter()
        .enumerate()
        .filter(|(_, c)| matches!(c, Curve::Arc { .. }))
        .map(|(i, _)| Owner::Arc(i))
        .collect();
    owners.extend(
        d.constraints
            .iter()
            .enumerate()
            .filter(|(_, c)| !c.suppressed)
            .map(|(i, _)| Owner::Constraint(i)),
    );
    owners
}

fn holds(d: &Drawing, u: &Unknowns, vals: &Values, owners: &[Owner], x: &[f64]) -> (Solved, bool) {
    let solved = solve(d, u, vals, owners, x);
    if solved.worst > MET {
        return (solved, false);
    }
    let m = solved.rows.len();
    let j = jacobian(d, u, vals, owners, &solved.x, m);
    let (r, _, _) = rank(&j);
    let ok = r == m;
    (solved, ok)
}

pub fn analyse(
    d: &Drawing,
    value: &dyn Fn(&Parameter, &str) -> Result<f64, String>,
) -> Result<Analysis, String> {
    let vals = values(d, value)?;
    let u = Unknowns::of(d);
    let owners = live_owners(d);
    let (whole, fine) = holds(d, &u, &vals, &owners, &u.start);
    let (x, conflict, taken) = if fine {
        (whole.x, None, owners)
    } else {
        let mut taken: Vec<Owner> = owners
            .iter()
            .copied()
            .filter(|o| matches!(o, Owner::Arc(_)))
            .collect();
        let mut x = u.start.clone();
        let mut found = None;
        for owner in owners.iter().copied().filter(|o| matches!(o, Owner::Constraint(_))) {
            let mut trial = taken.clone();
            trial.push(owner);
            let (solved, ok) = holds(d, &u, &vals, &trial, &x);
            if ok {
                taken = trial;
                x = solved.x;
                continue;
            }
            let repeats = solved.worst <= MET;
            let m = solved.rows.len();
            let weights: Vec<f64> = if repeats {
                let j = jacobian(d, &u, &vals, &trial, &solved.x, m);
                let eigen = SymmetricEigen::new(&j * j.transpose());
                let at = eigen
                    .eigenvalues
                    .iter()
                    .enumerate()
                    .min_by(|a, b| a.1.total_cmp(b.1))
                    .map_or(0, |(i, _)| i);
                eigen.eigenvectors.column(at).iter().copied().collect()
            } else {
                solved.rows.iter().map(|r| r.1).collect()
            };
            let top = weights.iter().map(|w| w.abs()).fold(0., f64::max).max(1e-300);
            let mut set: BTreeSet<Owner> = BTreeSet::from([owner]);
            for (row, w) in solved.rows.iter().zip(&weights) {
                if w.abs() > 1e-6 * top {
                    set.insert(row.0);
                }
            }
            let constraints: Vec<usize> = set
                .iter()
                .filter_map(|o| match o {
                    Owner::Constraint(i) => Some(*i),
                    Owner::Arc(_) => None,
                })
                .collect();
            let arc_set: Vec<usize> = set
                .iter()
                .filter_map(|o| match o {
                    Owner::Arc(c) => Some(*c),
                    Owner::Constraint(_) => None,
                })
                .collect();
            let repairs = constraints
                .iter()
                .copied()
                .filter(|i| {
                    let mut without = d.clone();
                    without.constraints[*i].suppressed = true;
                    let u = Unknowns::of(&without);
                    match values(&without, value) {
                        Ok(vals) => holds(&without, &u, &vals, &live_owners(&without), &u.start).1,
                        Err(_) => false,
                    }
                })
                .collect();
            found = Some(Conflict {
                repeats,
                constraints,
                arcs: arc_set,
                repairs,
            });
            break;
        }
        (x, found, taken)
    };
    let m = residuals(d, &u, &vals, &taken, &x).len();
    let j = jacobian(d, &u, &vals, &taken, &x, m);
    let (r, eigenvalues, eigenvectors) = rank(&j);
    let n = x.len();
    let top = eigenvalues.iter().copied().fold(0., f64::max).max(1.);
    let mut free_points = BTreeSet::new();
    let mut free_radii = BTreeSet::new();
    for (col, value) in eigenvalues.iter().enumerate() {
        if *value > 1e-14 * top {
            continue;
        }
        let v = eigenvectors.column(col);
        for (&point, &at) in &u.point {
            if v[at].abs() > 1e-6 || v[at + 1].abs() > 1e-6 {
                free_points.insert(point);
            }
        }
        for (&curve, &at) in &u.radius {
            if v[at].abs() > 1e-6 {
                free_radii.insert(curve);
            }
        }
    }
    let mut points = d.points.clone();
    for (&point, &at) in &u.point {
        points[point] = [x[at], x[at + 1]];
    }
    let radii = u.radius.iter().map(|(&c, &at)| (c, x[at])).collect();
    Ok(Analysis {
        points,
        radii,
        freedoms: n - r,
        free_points,
        free_radii,
        conflict,
    })
}

impl Drawing {
    pub fn settled(&self, analysis: &Analysis) -> Drawing {
        let mut next = self.clone();
        next.points = analysis.points.clone();
        for (i, c) in next.curves.iter_mut().enumerate() {
            if let (Curve::Circle { radius, .. }, Some(r)) = (c, analysis.radii.get(&i)) {
                *radius = *r;
            }
        }
        next
    }

    pub fn geometry_text(&self, analysis: &Analysis) -> String {
        if self.points.is_empty() {
            return "nothing drawn yet".to_owned();
        }
        let points: Vec<String> = analysis
            .points
            .iter()
            .enumerate()
            .map(|(i, q)| format!("{} ({}, {})", p(i), coordinate(q[0]), coordinate(q[1])))
            .collect();
        let curves: Vec<String> = self
            .curves
            .iter()
            .enumerate()
            .map(|(i, c)| match *c {
                Curve::Line { a, b } => format!("{} line {} {}", e(i), p(a), p(b)),
                Curve::Circle { centre, radius } => format!(
                    "{} circle about {} r {}",
                    e(i),
                    p(centre),
                    coordinate(analysis.radii.get(&i).copied().unwrap_or(radius))
                ),
                Curve::Arc { centre, start, end } => {
                    format!("{} arc about {} from {} to {}", e(i), p(centre), p(start), p(end))
                }
            })
            .collect();
        format!("{} · {}", points.join(" | "), curves.join(" | "))
    }

    pub fn constraints_text(&self) -> String {
        if self.constraints.is_empty() {
            return "no constraints".to_owned();
        }
        self.constraints
            .iter()
            .enumerate()
            .map(|(i, c)| {
                format!(
                    "{} {}{}",
                    k(i),
                    c.rule,
                    if c.suppressed { " (suppressed)" } else { "" }
                )
            })
            .collect::<Vec<_>>()
            .join(" | ")
    }

    pub fn anchor(&self, i: usize, analysis: &Analysis) -> [f64; 2] {
        let s = self.samples(i, &analysis.points, &analysis.radii);
        match self.curves[i] {
            Curve::Line { .. } => [(s[0][0] + s[1][0]) / 2., (s[0][1] + s[1][1]) / 2.],
            Curve::Circle { .. } => s[0],
            Curve::Arc { .. } => s[s.len() / 2],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(p: &Parameter, unit: &str) -> Result<f64, String> {
        if p.unit != unit {
            return Err(format!("{} is not in {unit}", p.text));
        }
        p.drives()
            .map_or(Ok(p.value), |name| Err(format!("no dimension {name} here")))
    }

    fn drawn(ops: &[&str]) -> Drawing {
        ops.iter().fold(Drawing::default(), |d, op| {
            d.apply(&parse_op(op).expect(op)).expect(op)
        })
    }

    #[test]
    fn a_rectangle_solves_to_its_dimensions_and_leaves_no_freedom() {
        let d = drawn(&[
            "line 0,0 70,1",
            "line 70,1 72,38",
            "line 72,38 -1,41",
            "line -1,41 0,0",
        ]);
        assert_eq!(d.points.len(), 4);
        let free = analyse(&d, &plain).unwrap();
        assert_eq!(free.freedoms, 8);
        let d = [
            "fix p1 = 0, 0",
            "horizontal e1",
            "vertical e2",
            "horizontal e3",
            "vertical e4",
            "distance p1 p2 = 80 mm",
        ]
        .iter()
        .fold(d, |d, op| d.apply(&parse_op(op).unwrap()).unwrap());
        let one_left = analyse(&d, &plain).unwrap();
        assert_eq!(one_left.freedoms, 1);
        assert_eq!(one_left.free_points, BTreeSet::from([2, 3]));
        let d = d.apply(&parse_op("distance p2 p3 = 40 mm").unwrap()).unwrap();
        let done = analyse(&d, &plain).unwrap();
        assert_eq!(done.freedoms, 0);
        assert!(done.conflict.is_none());
        for (got, want) in done.points.iter().zip([[0., 0.], [80., 0.], [80., 40.], [0., 40.]]) {
            assert!((got[0] - want[0]).abs() < 1e-6 && (got[1] - want[1]).abs() < 1e-6, "{got:?}");
        }
        let d = d.apply(&parse_op("distance p4 p3 = 82 mm").unwrap()).unwrap();
        let conflict = analyse(&d, &plain).unwrap().conflict.expect("a conflict");
        assert!(!conflict.repeats);
        assert!(conflict.constraints.contains(&5) && conflict.constraints.contains(&7));
        assert!(conflict.repairs.contains(&5) && conflict.repairs.contains(&7));
        let repaired = d.apply(&Op::Suppress(7)).unwrap();
        assert!(analyse(&repaired, &plain).unwrap().conflict.is_none());
        let restored = repaired.apply(&Op::Restore(7)).unwrap();
        assert!(analyse(&restored, &plain).unwrap().conflict.is_some());
        let twice = repaired.apply(&parse_op("distance p4 p3 = 80 mm").unwrap()).unwrap();
        let repeat = analyse(&twice, &plain).unwrap().conflict.expect("a repeat");
        assert!(repeat.repeats);
    }

    #[test]
    fn angles_tangency_and_symmetry_hold_where_solved() {
        let d = drawn(&[
            "line 0,0 50,0",
            "line 0,0 30,40",
            "fix p1 = 0, 0",
            "horizontal e1",
            "distance p1 p2 = 50 mm",
            "distance p1 p3 = 50 mm",
            "angle e1 e2 = 60 deg",
        ]);
        let a = analyse(&d, &plain).unwrap();
        assert_eq!(a.freedoms, 0);
        assert!((a.points[2][0] - 25.).abs() < 1e-6);
        assert!((a.points[2][1] - 25. * 3f64.sqrt()).abs() < 1e-6);
        let t = drawn(&[
            "line 0,0 50,0",
            "circle 20,14 r 9",
            "fix p1 = 0, 0",
            "fix p2 = 50, 0",
            "radius e2 = 10 mm",
            "tangent e1 e2",
        ]);
        let a = analyse(&t, &plain).unwrap();
        assert!((a.points[2][1] - 10.).abs() < 1e-6, "{:?}", a.points[2]);
        assert_eq!(a.freedoms, 1);
        let s = drawn(&[
            "line 0,-10 0,10",
            "fix p1 = 0, -10",
            "fix p2 = 0, 10",
            "line -7,3 9,4",
            "symmetric p3 p4 about e1",
            "fix p3 = -6, 2",
        ]);
        let a = analyse(&s, &plain).unwrap();
        assert!((a.points[3][0] - 6.).abs() < 1e-6 && (a.points[3][1] - 2.).abs() < 1e-6);
    }

    #[test]
    fn trimming_cuts_between_neighbouring_crossings() {
        let d = drawn(&["line 0,0 100,0", "line 30,-10 30,10", "line 60,-10 60,10"]);
        let t = d.apply(&parse_op("trim e1 at 45,0").unwrap()).unwrap();
        assert_eq!(t.curves.len(), 4);
        let ends: Vec<[f64; 2]> = [0, 3]
            .iter()
            .flat_map(|i| t.curve_points(*i))
            .map(|p| t.points[p])
            .collect();
        for (got, want) in ends.iter().zip([[0., 0.], [30., 0.], [60., 0.], [100., 0.]]) {
            assert!((got[0] - want[0]).abs() < 1e-9 && (got[1] - want[1]).abs() < 1e-9);
        }
        assert!(t.constraints.iter().any(|c| c.rule == Rule::On { p: 6, curve: 1 }));
        assert!(t.constraints.iter().any(|c| c.rule == Rule::On { p: 7, curve: 2 }));
        assert!(d.apply(&parse_op("trim e2 at 30,5").unwrap()).is_ok());
        let lone = drawn(&["line 0,0 10,0"]);
        assert!(lone.apply(&parse_op("trim e1 at 5,0").unwrap()).is_err());
        let c = drawn(&["circle 0,0 r 10", "line -20,0 20,0"]);
        let arc = c.apply(&parse_op("trim e1 at 0,10").unwrap()).unwrap();
        match arc.curves[0] {
            Curve::Arc { start, end, .. } => {
                assert!((arc.points[start][0] + 10.).abs() < 1e-9);
                assert!((arc.points[end][0] - 10.).abs() < 1e-9);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn rules_read_back_as_shown() {
        for text in [
            "coincident p1 p2",
            "fix p1 = 0 mm, 10.50 mm",
            "horizontal e1",
            "vertical e2",
            "distance p1 p2 = 80 mm",
            "radius e3 = hole_r",
            "angle e1 e2 = 90 deg",
            "tangent e1 e3",
            "symmetric p1 p2 about e4",
            "on p4 e2",
        ] {
            let rule = parse_rule(text).expect(text);
            assert_eq!(rule.to_string(), text);
        }
        assert!(parse_rule("distance p1 p2 = 8 cm").is_err());
        assert!(parse_rule("angle e1 e2 = 90 mm").is_err());
        assert!(parse_rule("distance p1 p2").is_err());
        assert!(parse_op("wobble e1").is_err());
    }
}
