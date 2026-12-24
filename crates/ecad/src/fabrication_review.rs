use crate::routing::physical::{Form, Piece};
use crate::routing::{AssemblyFrame, to_assembly};
use crate::rules::Object;
use crate::{
    Design, Document, Hole, Pin, Point, Result, Shape, Side,
    geometry::{Land, Sets, spacing_with},
};
use quick_xml::errors::{Error as XmlError, IllFormedError};
use quick_xml::escape::{EscapeError, resolve_predefined_entity};
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use std::collections::{BTreeMap, BTreeSet};

type Terminal = (String, String);
type Holes = BTreeMap<Point, i64>;

pub struct Review {
    pub packages: usize,
    pub holes: usize,
    pub terminals: usize,
    pub nets: usize,
    pub mask_openings: usize,
}

pub const MAX_MACROS: usize = 64;
pub const MAX_MACRO_BYTES: usize = 16 * 1024;
pub const MAX_MACRO_PRIMITIVES: usize = 64;
pub const MAX_OUTLINE_VERTICES: usize = 256;
pub const MAX_REGIONS: usize = 256;
const MAX_RECORDS: usize = 4096;

pub const MAX_SAGITTA_NM: i64 = 500;
pub const MIN_CIRCLE_CHORDS: usize = 8;
pub const MAX_CIRCLE_CHORDS: usize = 512;
pub const MAX_SAGITTA_RADIUS_NM: i64 = 26_500_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChordBound {
    Sagitta,
    Ceiling,
}

fn sagitta(radius_nm: i64, chords: usize) -> f64 {
    radius_nm.max(0) as f64 * (1. - (std::f64::consts::PI / chords as f64).cos())
}

pub fn circle_chords(radius_nm: i64) -> (usize, ChordBound) {
    let bound = MAX_SAGITTA_NM as f64;
    let estimate = if radius_nm > MAX_SAGITTA_NM {
        let step = (1. - bound / radius_nm as f64).acos();
        let exact = std::f64::consts::PI / step;
        if exact.is_finite() && exact > 0. {
            (exact.ceil() as usize).clamp(MIN_CIRCLE_CHORDS, MAX_CIRCLE_CHORDS)
        } else {
            MAX_CIRCLE_CHORDS
        }
    } else {
        MIN_CIRCLE_CHORDS
    };
    let mut chords = estimate.div_ceil(4) * 4;
    while chords > MIN_CIRCLE_CHORDS && sagitta(radius_nm, chords - 4) <= bound {
        chords -= 4;
    }
    while chords < MAX_CIRCLE_CHORDS && sagitta(radius_nm, chords) > bound {
        chords += 4;
    }
    let applied = if sagitta(radius_nm, chords) <= bound {
        ChordBound::Sagitta
    } else {
        ChordBound::Ceiling
    };
    (chords, applied)
}

fn um(nm: i64) -> Result<i64> {
    if nm % 1000 != 0 || nm.unsigned_abs() > 999_999_000 {
        return Err(format!("unrepresentable coordinate {nm} nm"));
    }
    Ok(nm / 1000)
}
fn point([x, y]: Point) -> Result<Point> {
    Ok([um(x)?, um(y)?])
}
fn integer(s: &str) -> Result<i64> {
    s.parse().map_err(|_| format!("invalid integer {s:?}"))
}
fn mm_nm(s: &str) -> Result<i64> {
    let (a, b) = s.split_once('.').ok_or("expected decimal mm")?;
    if b.len() != 6 || !b.bytes().all(|c| c.is_ascii_digit()) {
        return Err(format!("invalid mm value {s:?}"));
    }
    integer(&format!("{a}{b}"))
}
fn mm(s: &str) -> Result<i64> {
    um(mm_nm(s)?)
}
fn mdeg(s: &str) -> Result<i32> {
    let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
    if frac.len() > 3 {
        return Err(format!("invalid rotation {s:?}"));
    }
    let scale = 10i64.pow(3 - frac.len() as u32);
    let magnitude = whole.trim_start_matches('-').parse::<i64>().map_err(|_| {
        format!("invalid rotation {s:?}")
    })? * 1000
        + frac.parse::<i64>().unwrap_or(0) * scale;
    let signed = if s.starts_with('-') {
        -magnitude
    } else {
        magnitude
    };
    i32::try_from(signed).map_err(|_| format!("rotation {s:?} out of range"))
}

fn body<'a>(s: &'a str, start: &str, end: &str) -> Result<&'a str> {
    s.strip_prefix(start)
        .and_then(|s| s.strip_suffix(end))
        .ok_or_else(|| format!("unsupported record, expected {start:?} … {end:?}"))
}

type Slot = ([Point; 2], i64);

fn rout_point(s: &str) -> Result<Point> {
    let (x, y) = s
        .strip_prefix('X')
        .and_then(|s| s.split_once('Y'))
        .ok_or_else(|| format!("invalid rout point {s:?}"))?;
    Ok([mm_nm(x)?, -mm_nm(y)?])
}

fn plated(s: &str) -> Result<(Holes, BTreeSet<Slot>)> {
    let data = body(
        s,
        "M48\n; #@! TF.FileFunction,Plated,1,2,PTH\nMETRIC\n",
        "M30\n",
    )?;
    let (tools, records) = data
        .split_once("%\nG90\n")
        .ok_or("missing absolute drill mode")?;
    let mut sizes = BTreeMap::new();
    for line in tools.lines() {
        let (t, size) = line.split_once('C').ok_or("missing drill diameter")?;
        let diameter = mm(size)?;
        if !t.starts_with('T') || diameter <= 0 || sizes.insert(t, diameter).is_some() {
            return Err(format!("invalid drill tool {line}"));
        }
    }
    let mut holes = Holes::new();
    let mut slots = BTreeSet::new();
    let mut selected = None;
    let mut rout: Option<Point> = None;
    let mut down: Option<Option<Point>> = None;
    for line in records.lines() {
        if line.starts_with('T') {
            if down.is_some() {
                return Err("a tool change with the routing tool down".into());
            }
            selected = Some(*sizes.get(line).ok_or("unknown drill tool")?);
        } else if let Some(at) = line.strip_prefix("G00") {
            if down.is_some() {
                return Err("a rout move with the tool down".into());
            }
            rout = Some(rout_point(at)?);
        } else if line == "M15" {
            if rout.is_none() || down.is_some() {
                return Err("a tool down outside a rout".into());
            }
            down = Some(None);
        } else if let Some(at) = line.strip_prefix("G01") {
            match down {
                Some(None) => down = Some(Some(rout_point(at)?)),
                Some(Some(_)) => return Err("a rout of more than one stroke is not a slot".into()),
                None => return Err("a linear rout with the tool up".into()),
            }
        } else if line == "M16" {
            let start = rout.ok_or("a tool up outside a rout")?;
            let end = down.take().flatten().ok_or("a tool up without a stroke")?;
            let ends = if start <= end {
                [start, end]
            } else {
                [end, start]
            };
            if !slots.insert((ends, selected.ok_or("a rout without a tool")?)) {
                return Err(format!(
                    "duplicate slot from {:?} to {:?} nm",
                    ends[0], ends[1]
                ));
            }
            rout = Some(end);
        } else if line == "G05" {
            if down.is_some() {
                return Err("drill mode with the routing tool down".into());
            }
            rout = None;
        } else {
            if rout.is_some() {
                return Err(format!("a drill hit {line} in rout mode"));
            }
            let (x, y) = line
                .strip_prefix('X')
                .and_then(|s| s.split_once('Y'))
                .ok_or("invalid plated hole")?;
            let at = [mm(x)?, -mm(y)?];
            if holes
                .insert(at, selected.ok_or("missing drill selection")?)
                .is_some()
            {
                return Err(format!("duplicate drill at {at:?} µm"));
            }
        }
    }
    if down.is_some() {
        return Err("the routing tool is left down".into());
    }
    Ok((holes, slots))
}

struct Stroke {
    land: Land,
    outline: Vec<Point>,
    shape: Option<Figure>,
    label: String,
    pin: Option<Terminal>,
    region: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Figure {
    Standard(crate::Land),
    Outline(Vec<Point>),
}
impl Figure {
    fn extent(&self) -> Point {
        match self {
            Figure::Standard(land) => land.extent(),
            Figure::Outline(points) => {
                let span = |k: usize| {
                    let low = points.iter().map(|p| p[k]).min().unwrap_or(0);
                    let high = points.iter().map(|p| p[k]).max().unwrap_or(0);
                    high - low
                };
                [span(0), span(1)]
            }
        }
    }
    fn min_extent(&self) -> i64 {
        let [w, h] = self.extent();
        w.min(h)
    }
    fn outline_at(&self, at: Point) -> Vec<Point> {
        match self {
            Figure::Standard(_) => Vec::new(),
            Figure::Outline(points) => points
                .iter()
                .map(|p| [at[0] + p[0], at[1] + p[1]])
                .collect(),
        }
    }
}

fn aperture(definition: &str) -> Result<crate::Land> {
    let (kind, rest) = definition
        .split_once(',')
        .ok_or_else(|| format!("unsupported aperture {definition:?}"))?;
    let two = |rest: &str| -> Result<Point> {
        let (x, y) = rest
            .split_once('X')
            .ok_or_else(|| format!("unsupported aperture {definition:?}"))?;
        Ok([mm(x)?, mm(y)?])
    };
    Ok(match kind {
        "C" => crate::Land::Circle {
            diameter: mm(rest)?,
        },
        "R" => crate::Land::Rect { size: two(rest)? },
        "O" => crate::Land::Oval { size: two(rest)? },
        _ => return Err(format!("unsupported aperture {definition:?}")),
    })
}

fn micrometre(millimetres: f64) -> Result<i64> {
    let scaled = (millimetres * 1000.).round();
    if !scaled.is_finite() || scaled.abs() > 999_999. {
        return Err(format!("unrepresentable macro coordinate {millimetres} mm"));
    }
    Ok(scaled as i64)
}

fn nanometre(millimetres: f64) -> Result<i64> {
    let scaled = (millimetres * 1e6).round();
    if !scaled.is_finite() || scaled.abs() > 999_999_000. {
        return Err(format!("unrepresentable macro length {millimetres} mm"));
    }
    Ok(scaled as i64)
}

fn millidegree(degrees: f64) -> Result<i64> {
    let scaled = (degrees * 1000.).round();
    if !scaled.is_finite() || scaled.abs() > 360_000_000. {
        return Err(format!("unrepresentable macro rotation {degrees} degrees"));
    }
    Ok(scaled as i64)
}

fn turn([x, y]: [f64; 2], degrees: f64) -> [f64; 2] {
    if degrees == 0. {
        return [x, y];
    }
    let (sin, cos) = degrees.to_radians().sin_cos();
    [x * cos - y * sin, x * sin + y * cos]
}

fn circle(centre: [f64; 2], radius: f64) -> Result<Vec<Point>> {
    let (chords, _) = circle_chords(nanometre(radius)?);
    (0..chords)
        .map(|k| {
            let angle = std::f64::consts::TAU * k as f64 / chords as f64;
            Ok([
                micrometre(centre[0] + radius * angle.cos())?,
                micrometre(centre[1] + radius * angle.sin())?,
            ])
        })
        .collect()
}

fn rectangle(width: f64, height: f64, [x, y]: [f64; 2], rotation: f64) -> Result<Vec<Point>> {
    [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]]
        .into_iter()
        .map(|[u, v]| {
            let p = turn([x + u * width, y + v * height], rotation);
            Ok([micrometre(p[0])?, micrometre(p[1])?])
        })
        .collect()
}

fn exposed(site: &str, value: f64) -> Result<()> {
    if value == 1. {
        return Ok(());
    }
    Err(format!(
        "{site}: exposure {value}; only an exposed (1) primitive is read"
    ))
}

fn cross(a: Point, b: Point, p: Point) -> i128 {
    i128::from(b[0] - a[0]) * i128::from(p[1] - a[1])
        - i128::from(b[1] - a[1]) * i128::from(p[0] - a[0])
}

fn doubled_area(ring: &[Point]) -> i128 {
    (0..ring.len())
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            i128::from(a[0]) * i128::from(b[1]) - i128::from(b[0]) * i128::from(a[1])
        })
        .sum()
}

fn hull(mut points: Vec<Point>) -> Vec<Point> {
    points.sort();
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let mut out: Vec<Point> = Vec::new();
    for reverse in [false, true] {
        let floor = out.len();
        for i in 0..points.len() {
            let p = points[if reverse { points.len() - 1 - i } else { i }];
            while out.len() >= floor + 2 && cross(out[out.len() - 2], out[out.len() - 1], p) <= 0 {
                out.pop();
            }
            out.push(p);
        }
        out.pop();
    }
    out
}

fn convex_ccw(ring: &[Point]) -> Option<Vec<Point>> {
    let n = ring.len();
    if n < 3 {
        return None;
    }
    let mut sign = 0i8;
    for turn in (0..n).map(|i| cross(ring[i], ring[(i + 1) % n], ring[(i + 2) % n])) {
        if turn != 0 {
            let this = if turn > 0 { 1 } else { -1 };
            if sign != 0 && sign != this {
                return None;
            }
            sign = this;
        }
    }
    match sign {
        1 => Some(ring.to_vec()),
        -1 => Some(ring.iter().rev().copied().collect()),
        _ => None,
    }
}

fn holds(ring: &[Point], p: Point) -> bool {
    (0..ring.len()).all(|i| cross(ring[i], ring[(i + 1) % ring.len()], p) >= 0)
}

fn ring_key(ring: &[Point]) -> Vec<Point> {
    let n = ring.len();
    let mut best: Option<Vec<Point>> = None;
    for reversed in [false, true] {
        let base: Vec<Point> = if reversed {
            ring.iter().rev().copied().collect()
        } else {
            ring.to_vec()
        };
        for start in 0..n {
            let candidate: Vec<Point> = (0..n).map(|i| base[(start + i) % n]).collect();
            if best.as_ref().is_none_or(|b| candidate < *b) {
                best = Some(candidate);
            }
        }
    }
    best.unwrap_or_default()
}

fn same_ring(a: &[Point], b: &[Point]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let (mut x, mut y) = (a.to_vec(), b.to_vec());
    x.sort();
    y.sort();
    x == y && ring_key(a) == ring_key(b)
}

fn covers(a: &[Point], b: &[Point]) -> bool {
    if same_ring(a, b) {
        return true;
    }
    match convex_ccw(a) {
        Some(ccw) => b.iter().all(|p| holds(&ccw, *p)),
        None => false,
    }
}

fn surrounds(ring: &[Point], ends: &[Point; 2], width_nm: i64) -> bool {
    let Some(ccw) = convex_ccw(ring) else {
        return false;
    };
    let ccw: Vec<Point> = ccw.iter().map(|p| p.map(|v| v * 1000)).collect();
    let r = i128::from(width_nm / 2);
    ends.iter().all(|&e| {
        (0..ccw.len()).all(|i| {
            let (a, b) = (ccw[i], ccw[(i + 1) % ccw.len()]);
            let inside = cross(a, b, e);
            let (dx, dy) = (i128::from(b[0] - a[0]), i128::from(b[1] - a[1]));
            inside >= 0
                && inside
                    .checked_mul(inside)
                    .zip((dx * dx + dy * dy).checked_mul(r * r))
                    .is_some_and(|(held, needed)| held >= needed)
        })
    })
}

struct Drawn {
    outline: Vec<Point>,
    stated: Stated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stated {
    Disc {
        centre: [i64; 2],
        radius: i64,
        turn_mdeg: i64,
    },
    Bar {
        centre: [i64; 2],
        size: [i64; 2],
        turn_mdeg: i64,
    },
    Ring,
}

fn convex_union(shapes: &[&Drawn]) -> Result<()> {
    let mut rotation: Option<i64> = None;
    let mut radius: Option<i64> = None;
    let mut bars: Vec<[i64; 2]> = Vec::new();
    let mut discs: Vec<[i64; 2]> = Vec::new();
    for s in shapes {
        let turned = match s.stated {
            Stated::Ring => {
                return Err("an outline primitive states no construction this proof reads".into());
            }
            Stated::Bar {
                centre,
                size,
                turn_mdeg,
            } => {
                if centre != [0, 0] {
                    return Err(format!(
                        "a centre line drawn about {centre:?} nm rather than the macro origin"
                    ));
                }
                if size[0] < 0 || size[1] < 0 {
                    return Err(format!("a centre line of {size:?} nm, which is not an extent"));
                }
                bars.push(size);
                turn_mdeg
            }
            Stated::Disc {
                centre,
                radius: r,
                turn_mdeg,
            } => {
                if *radius.get_or_insert(r) != r {
                    return Err("circles of more than one radius".into());
                }
                discs.push(centre);
                turn_mdeg
            }
        };
        if *rotation.get_or_insert(turned) != turned {
            return Err("primitives turned by more than one rotation".into());
        }
    }
    let Some(r) = radius else {
        return if bars.windows(2).all(|pair| pair[0] == pair[1]) {
            Ok(())
        } else {
            Err("centre lines of more than one size and no corner circle to round them".into())
        };
    };
    if r <= 0 {
        return Err("a corner circle of no radius".into());
    }
    let [x, y] = [discs[0][0].abs(), discs[0][1].abs()];
    let (w, h) = (2 * x + 2 * r, 2 * y + 2 * r);
    let corners: BTreeSet<[i64; 2]> = [[x, y], [-x, y], [-x, -y], [x, -y]].into_iter().collect();
    let stated: BTreeSet<[i64; 2]> = discs.iter().copied().collect();
    if stated != corners {
        return Err(format!(
            "corner circles at {stated:?} nm, not the {corners:?} nm of a {w} by {h} nm rounded rectangle"
        ));
    }
    let crossed: BTreeSet<[i64; 2]> = [[w - 2 * r, h], [w, h - 2 * r]]
        .into_iter()
        .filter(|size| size[0] > 0 && size[1] > 0)
        .collect();
    let drawn: BTreeSet<[i64; 2]> = bars.iter().copied().collect();
    if drawn != crossed {
        return Err(format!(
            "centre lines {drawn:?} nm, not the {crossed:?} nm of a {w} by {h} nm rounded rectangle on a {r} nm corner"
        ));
    }
    Ok(())
}

fn reduce(name: &str, shapes: &[Drawn]) -> Result<Vec<Point>> {
    if shapes.is_empty() {
        return Err(format!("aperture macro {name} defines no primitive"));
    }
    let drawn: Vec<&Drawn> = shapes
        .iter()
        .filter(|s| doubled_area(&s.outline) != 0)
        .collect();
    match drawn.as_slice() {
        [] => Err(format!("aperture macro {name} defines no copper")),
        [only] => Ok(only.outline.clone()),
        many => {
            convex_union(many).map_err(|why| {
                format!(
                    "aperture macro {name}: the union of its {} primitives is not proved convex: {why}",
                    many.len()
                )
            })?;
            Ok(hull(many.iter().flat_map(|s| s.outline.iter().copied()).collect()))
        }
    }
}

fn evaluate(expression: &str, args: &[f64]) -> Result<f64> {
    let bytes = expression.as_bytes();
    let mut at = 0;
    let value = sum(expression, bytes, &mut at, args)?;
    if at != bytes.len() {
        return Err(format!(
            "macro arithmetic {expression:?}: unexpected {:?} at byte {at}",
            &expression[at..]
        ));
    }
    Ok(value)
}
fn sum(text: &str, bytes: &[u8], at: &mut usize, args: &[f64]) -> Result<f64> {
    let mut total = product(text, bytes, at, args)?;
    while let Some(&c) = bytes.get(*at) {
        match c {
            b'+' => {
                *at += 1;
                total += product(text, bytes, at, args)?;
            }
            b'-' => {
                *at += 1;
                total -= product(text, bytes, at, args)?;
            }
            _ => break,
        }
    }
    Ok(total)
}
fn product(text: &str, bytes: &[u8], at: &mut usize, args: &[f64]) -> Result<f64> {
    let mut total = factor(text, bytes, at, args)?;
    while let Some(&c) = bytes.get(*at) {
        match c {
            b'x' | b'X' => {
                *at += 1;
                total *= factor(text, bytes, at, args)?;
            }
            b'/' => {
                *at += 1;
                let divisor = factor(text, bytes, at, args)?;
                if divisor == 0. {
                    return Err(format!("macro arithmetic {text:?}: division by zero"));
                }
                total /= divisor;
            }
            _ => break,
        }
    }
    Ok(total)
}
fn factor(text: &str, bytes: &[u8], at: &mut usize, args: &[f64]) -> Result<f64> {
    let negative = bytes.get(*at) == Some(&b'-')
        && bytes
            .get(*at + 1)
            .is_some_and(|c| c.is_ascii_digit() || *c == b'.');
    if negative {
        *at += 1;
    }
    match bytes.get(*at) {
        Some(b'$') => {
            *at += 1;
            let from = *at;
            while bytes.get(*at).is_some_and(u8::is_ascii_digit) {
                *at += 1;
            }
            let index: usize = text[from..*at]
                .parse()
                .map_err(|_| format!("macro arithmetic {text:?}: a parameter without a number"))?;
            args.get(index.wrapping_sub(1)).copied().ok_or_else(|| {
                format!("macro arithmetic {text:?}: ${index} has no instantiation argument")
            })
        }
        Some(b'(') => Err(format!(
            "macro arithmetic {text:?}: parenthesised arithmetic is not implemented"
        )),
        Some(b'-') => Err(format!(
            "macro arithmetic {text:?}: a minus on anything but a decimal is not implemented"
        )),
        Some(c) if c.is_ascii_digit() || *c == b'.' => {
            let from = *at;
            let mut dot = false;
            while let Some(&c) = bytes.get(*at) {
                match c {
                    b'.' if !dot => dot = true,
                    _ if c.is_ascii_digit() => (),
                    _ => break,
                }
                *at += 1;
            }
            let value: f64 = text[from..*at]
                .parse()
                .map_err(|_| format!("macro arithmetic {text:?}: invalid number"))?;
            Ok(if negative { -value } else { value })
        }
        _ => Err(format!(
            "macro arithmetic {text:?}: expected a number at byte {at}"
        )),
    }
}

fn primitive(name: &str, index: usize, statement: &str, args: &[f64]) -> Result<Drawn> {
    let site = format!("aperture macro {name}, primitive {index}");
    let mut fields = statement.split(',');
    let code = fields.next().unwrap_or_default();
    let mut operands = Vec::new();
    for (i, f) in fields.enumerate() {
        operands
            .push(evaluate(f, args).map_err(|why| format!("{site}, operand {}: {why}", i + 1))?);
    }
    let count = operands.len();
    match code {
        "1" => {
            if count != 4 && count != 5 {
                return Err(format!(
                    "{site}: a circle takes 4 or 5 operands, not {count}"
                ));
            }
            exposed(&site, operands[0])?;
            let rotation = operands.get(4).copied().unwrap_or(0.);
            Ok(Drawn {
                outline: circle(turn([operands[2], operands[3]], rotation), operands[1] / 2.)?,
                stated: Stated::Disc {
                    centre: [nanometre(operands[2])?, nanometre(operands[3])?],
                    radius: nanometre(operands[1] / 2.)?,
                    turn_mdeg: millidegree(rotation)?,
                },
            })
        }
        "21" => {
            if count != 6 {
                return Err(format!(
                    "{site}: a centre line takes 6 operands, not {count}"
                ));
            }
            exposed(&site, operands[0])?;
            Ok(Drawn {
                outline: rectangle(
                    operands[1],
                    operands[2],
                    [operands[3], operands[4]],
                    operands[5],
                )?,
                stated: Stated::Bar {
                    centre: [nanometre(operands[3])?, nanometre(operands[4])?],
                    size: [nanometre(operands[1])?, nanometre(operands[2])?],
                    turn_mdeg: millidegree(operands[5])?,
                },
            })
        }
        "4" => {
            if count < 4 {
                return Err(format!("{site}: an outline takes at least 4 operands"));
            }
            exposed(&site, operands[0])?;
            let vertices = operands[1];
            if vertices.fract() != 0. || vertices < 3. {
                return Err(format!("{site}: an outline of {vertices} vertices"));
            }
            if vertices > MAX_OUTLINE_VERTICES as f64 {
                return Err(format!(
                    "{site}: an outline of {vertices} vertices exceeds the {MAX_OUTLINE_VERTICES} vertex limit"
                ));
            }
            let n = vertices as usize;
            if count != 2 * n + 5 {
                return Err(format!(
                    "{site}: an outline of {n} vertices needs {} operands, not {count}",
                    2 * n + 5
                ));
            }
            let rotation = operands[count - 1];
            let mut points = Vec::new();
            for pair in operands[2..count - 1].chunks(2) {
                let p = turn([pair[0], pair[1]], rotation);
                points.push([micrometre(p[0])?, micrometre(p[1])?]);
            }
            if points.first() != points.last() {
                return Err(format!(
                    "{site}: the outline does not close on its first point"
                ));
            }
            points.pop();
            Ok(Drawn {
                outline: points,
                stated: Stated::Ring,
            })
        }
        other => Err(format!("{site}: primitive {other} is not implemented")),
    }
}

fn instantiate(name: &str, statements: &[&str], args: &str) -> Result<Vec<Point>> {
    let values: Vec<f64> = if args.is_empty() {
        Vec::new()
    } else {
        args.split('X')
            .enumerate()
            .map(|(i, a)| {
                evaluate(a, &[])
                    .map_err(|why| format!("%ADD of macro {name}, argument {}: {why}", i + 1))
            })
            .collect::<Result<_>>()?
    };
    let shapes: Vec<Drawn> = statements
        .iter()
        .enumerate()
        .map(|(i, s)| primitive(name, i + 1, s, &values))
        .collect::<Result<_>>()?;
    reduce(name, &shapes)
}

fn apertures(tools: &str) -> Result<BTreeMap<&str, Figure>> {
    let mut macros: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut out = BTreeMap::new();
    let mut lines = tools.lines();
    while let Some(line) = lines.next() {
        if let Some(name) = line.strip_prefix("%AM").and_then(|l| l.strip_suffix('*')) {
            if name.is_empty() || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
                return Err(format!("unsupported aperture macro name {name:?}"));
            }
            if macros.len() >= MAX_MACROS {
                return Err(format!(
                    "the artwork defines more aperture macros than the {MAX_MACROS} macro limit"
                ));
            }
            let mut statements: Vec<&str> = Vec::new();
            let mut bytes = 0;
            loop {
                let statement = lines
                    .next()
                    .ok_or_else(|| format!("aperture macro {name} is never closed by %"))?;
                if statement == "%" {
                    break;
                }
                bytes += statement.len() + 1;
                if bytes > MAX_MACRO_BYTES {
                    return Err(format!(
                        "aperture macro {name} carries {bytes} bytes, past the {MAX_MACRO_BYTES} byte body limit"
                    ));
                }
                if statements.len() >= MAX_MACRO_PRIMITIVES {
                    return Err(format!(
                        "aperture macro {name} carries more primitives than the {MAX_MACRO_PRIMITIVES} primitive limit"
                    ));
                }
                statements.push(statement.strip_suffix('*').ok_or_else(|| {
                    format!("aperture macro {name}: unterminated primitive {statement:?}")
                })?);
            }
            if macros.insert(name, statements).is_some() {
                return Err(format!("aperture macro {name} is defined twice"));
            }
            continue;
        }
        let definition = body(line, "%ADD", "*%")?;
        let split = definition
            .find(|c: char| !c.is_ascii_digit())
            .ok_or("expected an aperture shape")?;
        let (id, shape) = definition.split_at(split);
        let (kind, args) = shape.split_once(',').unwrap_or((shape, ""));
        let figure = match macros.get(kind) {
            Some(statements) => Figure::Outline(
                instantiate(kind, statements, args)?
                    .into_iter()
                    .rev()
                    .map(|[x, y]| [x, -y])
                    .collect(),
            ),
            None if matches!(kind, "C" | "R" | "O") => Figure::Standard(aperture(shape)?),
            None => {
                return Err(format!(
                    "%ADD{id} names {kind:?}, which no aperture macro of this artwork defines"
                ));
            }
        };
        if figure.min_extent() <= 0 || out.insert(id, figure).is_some() {
            return Err("invalid aperture".into());
        }
    }
    Ok(out)
}

fn position(line: &str, suffix: &str) -> Result<Point> {
    let (x, y) = body(line, "X", suffix)?
        .split_once('Y')
        .ok_or("invalid artwork position")?;
    point([integer(x)?, -integer(y)?])
}

fn contour<'a>(lines: &mut impl Iterator<Item = &'a str>) -> Result<Vec<Point>> {
    match lines.next() {
        Some("G36*") => (),
        other => {
            return Err(format!(
                "a net attribute followed by {other:?}, not by a G36 region"
            ));
        }
    }
    let mut points = Vec::new();
    loop {
        let line = lines.next().ok_or("a G36 region that no G37 closes")?;
        if line == "G37*" {
            break;
        }
        if line.ends_with("D03*") {
            return Err(format!("an aperture flash {line:?} inside a G36 region"));
        }
        if points.len() > MAX_OUTLINE_VERTICES {
            return Err(format!(
                "a region contour longer than the {MAX_OUTLINE_VERTICES} vertex limit"
            ));
        }
        points.push(position(
            line,
            if points.is_empty() { "D02*" } else { "D01*" },
        )?);
    }
    if points.len() < 4 || points.first() != points.last() {
        return Err(format!(
            "a region contour of {} points that does not close on its first point",
            points.len()
        ));
    }
    points.pop();
    Ok(points)
}

fn copper(s: &str, top: bool, strokes: &mut Vec<Stroke>) -> Result<()> {
    let layer = if top { "L1,Top" } else { "L2,Bot" };
    let header = format!("%FSLAX46Y46*%\n%MOMM*%\n%TF.FileFunction,Copper,{layer}*%\n%LPD*%\n");
    let (tools, records) = body(s, &header, "M02*\n")?
        .split_once("G01*\n")
        .ok_or("expected linear artwork")?;
    let apertures = apertures(tools)?;
    let side = if top { Side::Top } else { Side::Bottom };
    let mut regions = 0;
    let mut lines = records.lines().peekable();
    while let Some(record) = lines.next() {
        if let Some(net) = record
            .strip_prefix("%TO.N,")
            .and_then(|l| l.strip_suffix("*%"))
        {
            regions += 1;
            if regions > MAX_REGIONS {
                return Err(format!(
                    "the artwork carries more filled regions than the {MAX_REGIONS} region limit"
                ));
            }
            let outline = contour(&mut lines)?;
            if lines.next() != Some("%TD*%") || strokes.len() >= MAX_RECORDS {
                return Err("invalid or oversized artwork for connectivity review".into());
            }
            strokes.push(Stroke {
                land: Land {
                    id: Object::Copper(strokes.len() as u64),
                    side,
                    start: outline[0],
                    end: outline[0],
                    diameter: 0,
                    drill: 0,
                    net: None,
                },
                outline,
                shape: None,
                label: net.to_owned(),
                pin: None,
                region: true,
            });
            continue;
        }
        let shape = apertures
            .get(body(record, "D", "*")?)
            .cloned()
            .ok_or("unknown aperture")?;
        let diameter = shape.min_extent();
        let label = body(lines.next().ok_or("missing net")?, "%TO.N,", "*%")?.to_owned();
        let pin = if let Some(p) = lines.next_if(|s| s.starts_with("%TO.P,")) {
            let (reference, number) = body(p, "%TO.P,", "*%")?
                .split_once(',')
                .ok_or("invalid TO.P")?;
            Some((reference.to_owned(), number.to_owned()))
        } else {
            None
        };
        let first = lines.next().ok_or("missing artwork position")?;
        let (start, end, flash) = if first.ends_with("D03*") {
            let at = position(first, "D03*")?;
            (at, at, true)
        } else {
            if pin.is_some() {
                return Err("terminal attached to track".into());
            }
            (
                position(first, "D02*")?,
                position(lines.next().ok_or("missing track end")?, "D01*")?,
                false,
            )
        };
        if !flash && matches!(shape, Figure::Outline(_)) {
            return Err(format!(
                "a macro aperture drawn as a track from {start:?} µm is not read"
            ));
        }
        if lines.next() != Some("%TD*%") || strokes.len() >= MAX_RECORDS {
            return Err("invalid or oversized artwork for connectivity review".into());
        }
        let land = Land {
            id: Object::Copper(strokes.len() as u64),
            side,
            start,
            end,
            diameter,
            drill: 0,
            net: None,
        };
        strokes.push(Stroke {
            land,
            outline: if flash {
                shape.outline_at(start)
            } else {
                Vec::new()
            },
            shape: flash.then_some(shape),
            label,
            pin,
            region: false,
        });
    }
    Ok(())
}

fn mask(s: &str, top: bool) -> Result<Vec<(Point, Vec<Point>)>> {
    let layer = if top { "Soldermask,Top" } else { "Soldermask,Bot" };
    let header = format!("%FSLAX46Y46*%\n%MOMM*%\n%TF.FileFunction,{layer}*%\n%LPD*%\n");
    let (tools, records) = body(s, &header, "M02*\n")?
        .split_once("G01*\n")
        .ok_or("expected linear mask artwork")?;
    let apertures = apertures(tools)?;
    let mut out: Vec<(Point, Vec<Point>)> = Vec::new();
    let mut regions = 0;
    let mut selected: Option<Figure> = None;
    let mut lines = records.lines();
    while let Some(record) = lines.next() {
        if out.len() >= MAX_RECORDS {
            return Err(format!(
                "the mask artwork carries more openings than the {MAX_RECORDS} record limit"
            ));
        }
        if record == "G36*" {
            regions += 1;
            if regions > MAX_REGIONS {
                return Err(format!(
                    "the mask artwork carries more filled regions than the {MAX_REGIONS} region limit"
                ));
            }
            let outline = {
                let mut rest = std::iter::once(record).chain(lines.by_ref());
                contour(&mut rest)?
            };
            out.push((outline[0], outline));
            continue;
        }
        if let Some(tool) = record.strip_prefix('D').and_then(|r| r.strip_suffix('*')) {
            selected = Some(
                apertures
                    .get(tool)
                    .cloned()
                    .ok_or_else(|| format!("unknown mask aperture D{tool}"))?,
            );
            continue;
        }
        if record.ends_with("D03*") {
            let at = position(record, "D03*")?;
            let figure = selected
                .clone()
                .ok_or_else(|| format!("a mask opening at {at:?} µm before any aperture"))?;
            out.push((at, placed(&figure, at)?));
            continue;
        }
        return Err(format!(
            "a mask record {record:?} that is not an opening is not read"
        ));
    }
    Ok(out)
}

fn csv(text: &str, header: &str) -> Result<Vec<[String; 6]>> {
    let mut lines = text.lines();
    if lines.next() != Some(header) {
        return Err("incorrect CSV columns".into());
    }
    lines
        .map(|line| {
            let mut cells = Vec::new();
            let mut chars = line.chars().peekable();
            loop {
                let mut cell = String::new();
                if chars.next_if_eq(&'"').is_some() {
                    loop {
                        let c = chars.next().ok_or("incomplete quoted CSV field")?;
                        if c == '"' && chars.next_if_eq(&'"').is_none() {
                            break;
                        }
                        cell.push(c);
                    }
                } else {
                    while let Some(c) = chars.next_if(|c| *c != ',') {
                        cell.push(c);
                    }
                }
                cells.push(cell);
                match chars.next() {
                    None => break,
                    Some(',') if cells.len() < 6 => (),
                    _ => return Err("invalid CSV separator".into()),
                }
            }
            cells
                .try_into()
                .map_err(|_| "invalid CSV field count".into())
        })
        .collect()
}

fn assembly(design: &Design, bom: &str, placements: &str) -> Result<()> {
    let mut expected = BTreeMap::new();
    let mut groups: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
    for i in design.instances.values() {
        expected.insert(i.label.as_str(), i);
        groups.entry(i.part).or_default().insert(i.label.as_str());
    }
    for [library, version, symbol, footprint, quantity, refs] in
        csv(bom, "library,version,symbol,footprint,quantity,references")?
    {
        let labels = refs.split_whitespace().collect::<BTreeSet<_>>();
        let i = labels
            .first()
            .and_then(|l| expected.get(l))
            .ok_or("unknown BOM reference")?;
        let part = &design.parts[&i.part];
        if groups.remove(&i.part).as_ref() != Some(&labels)
            || integer(&quantity)? != labels.len() as i64
            || refs.split_whitespace().count() != labels.len()
            || library != part.library
            || version != part.version
            || symbol != part.symbol
            || footprint != part.footprint
        {
            return Err(format!("BOM group differs for {refs}"));
        }
    }
    if !groups.is_empty() {
        return Err("missing BOM group".into());
    }
    for [reference, footprint, x, y, angle, side] in csv(
        placements,
        "reference,footprint,x_mm,y_mm,rotation_deg,side",
    )? {
        let i = expected
            .remove(reference.as_str())
            .ok_or("unknown or duplicate placement")?;
        let face = if i.mirrored { "Bottom" } else { "Top" };
        if footprint != design.parts[&i.part].footprint
            || [mm(&x)?, -mm(&y)?] != point(i.board_at)?
            || mdeg(&angle)?
                != i.rotation_mdeg
                    .checked_neg()
                    .unwrap_or(0)
                    .rem_euclid(360_000)
            || side != face
        {
            return Err(format!("placement differs for {reference}"));
        }
    }
    if !expected.is_empty() {
        return Err("missing placement".into());
    }
    Ok(())
}

fn land_rotation(i: &crate::Instance, land_mdeg: i32) -> i32 {
    let total = if i.mirrored {
        i.rotation_mdeg - land_mdeg
    } else {
        i.rotation_mdeg + land_mdeg
    };
    total.rem_euclid(360_000)
}

fn rounded(size: Point, radius: i64, rotation_mdeg: i32) -> Result<Vec<Drawn>> {
    let (w, h) = (size[0] as f64 / 1e6, size[1] as f64 / 1e6);
    let r = radius as f64 / 1e6;
    let rotation = f64::from(rotation_mdeg) / 1000.;
    let turn_mdeg = millidegree(rotation)?;
    let mut out = Vec::new();
    for [bw, bh] in [[w - 2. * r, h], [w, h - 2. * r]] {
        out.push(Drawn {
            outline: rectangle(bw, bh, [0., 0.], rotation)?,
            stated: Stated::Bar {
                centre: [0, 0],
                size: [nanometre(bw)?, nanometre(bh)?],
                turn_mdeg,
            },
        });
    }
    for (x, y) in [
        (w / 2. - r, h / 2. - r),
        (r - w / 2., h / 2. - r),
        (r - w / 2., r - h / 2.),
        (w / 2. - r, r - h / 2.),
    ] {
        out.push(Drawn {
            outline: circle(turn([x, y], rotation), r)?,
            stated: Stated::Disc {
                centre: [nanometre(x)?, nanometre(y)?],
                radius: nanometre(r)?,
                turn_mdeg,
            },
        });
    }
    Ok(out)
}

fn land_outline(land: &crate::Land, rotation_mdeg: i32) -> Result<Vec<Point>> {
    let degrees = f64::from(rotation_mdeg) / 1000.;
    Ok(match land {
        crate::Land::Circle { diameter } => circle([0., 0.], *diameter as f64 / 2e6)?,
        crate::Land::Rect { size } => rectangle(
            size[0] as f64 / 1e6,
            size[1] as f64 / 1e6,
            [0., 0.],
            degrees,
        )?,
        crate::Land::Oval { size } => reduce(
            "an oval land",
            &rounded(*size, size[0].min(size[1]) / 2, rotation_mdeg)?,
        )?,
        crate::Land::RoundRect { size, radius } => {
            reduce("a rounded land", &rounded(*size, *radius, rotation_mdeg)?)?
        }
        crate::Land::Polygon { outline } => {
            outline.iter().copied().map(point).collect::<Result<_>>()?
        }
    })
}

fn as_nanometres(land: &crate::Land) -> crate::Land {
    let up = |v: i64| v * 1000;
    match land {
        crate::Land::Circle { diameter } => crate::Land::Circle {
            diameter: up(*diameter),
        },
        crate::Land::Rect { size } => crate::Land::Rect { size: size.map(up) },
        crate::Land::Oval { size } => crate::Land::Oval { size: size.map(up) },
        crate::Land::RoundRect { size, radius } => crate::Land::RoundRect {
            size: size.map(up),
            radius: up(*radius),
        },
        crate::Land::Polygon { outline } => crate::Land::Polygon {
            outline: outline.iter().map(|p| p.map(up)).collect(),
        },
    }
}

fn figure_outline(figure: &Figure) -> Result<Vec<Point>> {
    match figure {
        Figure::Outline(points) => Ok(points.clone()),
        Figure::Standard(land) => land_outline(&as_nanometres(land), 0),
    }
}

fn placed(figure: &Figure, at: Point) -> Result<Vec<Point>> {
    Ok(figure_outline(figure)?
        .into_iter()
        .map(|p| [at[0] + p[0], at[1] + p[1]])
        .collect())
}

fn delivered_ring(
    land: &crate::Land,
    rotation_mdeg: i32,
    local: &[Point],
    at: Point,
) -> Result<Vec<Point>> {
    let own = match land {
        crate::Land::Polygon { .. } => {
            if local.len() < 3 {
                return Err("an outlined land without a board polygon".into());
            }
            local.iter().copied().map(point).collect::<Result<Vec<_>>>()?
        }
        other => land_outline(other, rotation_mdeg)?,
    };
    Ok(own.into_iter().map(|p| [at[0] + p[0], at[1] + p[1]]).collect())
}

fn mask_opened(layers: &crate::LayerSet) -> bool {
    layers
        .mask
        .iter()
        .any(|name| matches!(name.as_str(), "F.Mask" | "B.Mask" | "*.Mask"))
}

pub fn compare(doc: &Document, files: &BTreeMap<String, String>) -> Result<Review> {
    let get = |name: &str| {
        files
            .get(name)
            .filter(|f| f.len() <= 4 * 1024 * 1024)
            .map(String::as_str)
            .ok_or_else(|| format!("missing or oversized {name}"))
    };
    let d = doc.design();
    assembly(d, get("bom.csv")?, get("placement.csv")?)?;
    let (holes, slots) = plated(get("plated.xnc")?)?;
    let mut strokes = vec![];
    copper(get("top.gbr")?, true, &mut strokes)?;
    copper(get("bottom.gbr")?, false, &mut strokes)?;
    let mask_top = mask(get("mask-top.gbr")?, true)?;
    let mask_bottom = mask(get("mask-bottom.gbr")?, false)?;
    let mut expected = Holes::new();
    let mut expected_slots: BTreeMap<Slot, Terminal> = BTreeMap::new();
    let mut exposed: BTreeMap<Terminal, bool> = BTreeMap::new();
    let mut pads = BTreeMap::new();
    let mut terminals = BTreeMap::new();
    let mut package: BTreeMap<Terminal, Terminal> = BTreeMap::new();
    let mut terminal_count = 0;
    for (&instance, i) in &d.instances {
        for (&terminal, t) in &d.parts[&i.part].terminals {
            let selection = d
                .select(Pin { instance, terminal })
                .ok_or("missing terminal")?;
            terminal_count += 1;
            let owner = (
                i.label.clone(),
                crate::fabrication::contact_name(t, 0, &t.resolved_contacts()[0]).to_owned(),
            );
            for (k, c) in t.resolved_contacts().iter().enumerate() {
                let pin = (
                    i.label.clone(),
                    crate::fabrication::contact_name(t, k, c).to_owned(),
                );
                if package.insert(pin.clone(), owner.clone()).is_some() {
                    return Err(format!("two package contacts are both named {pin:?}"));
                }
                let board_at =
                    crate::contact_at(i, c.offset).ok_or("a pad outside the board frame")?;
                let at = point(board_at)?;
                if c.hole.routed() {
                    let slot = crate::contact_slot(i, c).ok_or("a slot outside the board frame")?;
                    let [a, b] = slot.ends;
                    let ends = if a <= b { [a, b] } else { [b, a] };
                    expected_slots.insert((ends, um(slot.width)?), pin.clone());
                } else if c.hole.drill() > 0 {
                    let centre =
                        crate::contact_hole_at(i, c).ok_or("a hole outside the board frame")?;
                    expected.insert(point(centre)?, um(c.hole.drill())?);
                }
                let land = &c.land;
                let local: Vec<Point> = match land {
                    crate::Land::Polygon { .. } => crate::contact_land_outline(i, c)
                        .into_iter()
                        .map(|v| [v[0] - board_at[0], v[1] - board_at[1]])
                        .collect(),
                    _ => Vec::new(),
                };
                let ring = ring_key(&delivered_ring(
                    land,
                    land_rotation(i, c.rotation_mdeg),
                    &local,
                    at,
                )?);
                let face = crate::contact_side(i, c);
                for top in [true, false] {
                    if c.hole.through() || face == Side::Both || (face == Side::Top) == top {
                        pads.insert((pin.clone(), top), ring.clone());
                    }
                }
                exposed.insert(pin.clone(), mask_opened(&c.layers));
                terminals.insert(pin, selection.net);
            }
        }
    }
    for c in d.board.copper.values() {
        if let Shape::Via { drill, .. } = &c.shape {
            expected.insert(point(c.at)?, um(*drill)?);
        }
    }
    if holes != expected {
        let at = holes
            .keys()
            .chain(expected.keys())
            .find(|p| holes.get(*p) != expected.get(*p));
        return Err(format!("plated hole or diameter mismatch at {at:?} µm"));
    }
    if let Some((ends, width)) = slots
        .iter()
        .chain(expected_slots.keys())
        .find(|s| slots.contains(*s) != expected_slots.contains_key(*s))
    {
        return Err(format!(
            "routed slot mismatch: {width} µm from {:?} to {:?} nm",
            ends[0], ends[1]
        ));
    }
    let mut sets = Sets::new(strokes.len());
    let mut annuli = BTreeMap::new();
    for (idx, s) in strokes.iter().enumerate() {
        let a = &s.land;
        let top = a.side == Side::Top;
        if let Some(pin) = &s.pin {
            let delivered = match &s.shape {
                Some(shape) => Some(ring_key(&placed(shape, a.start)?)),
                None => None,
            };
            if pads.remove(&(pin.clone(), top)) != delivered {
                return Err(format!("incorrect TO.P or land for {pin:?}"));
            }
        }
        if a.start == a.end && holes.get(&a.start).is_some_and(|drill| *drill < a.diameter) {
            annuli.insert((a.start, top), idx);
        }
        for (j, other) in strokes[..idx].iter().enumerate() {
            if a.side == other.land.side
                && spacing_with(a, &s.outline, &other.land, &other.outline).0 <= 0.0
            {
                sets.join(idx, j);
            }
        }
    }
    if !pads.is_empty() {
        return Err("missing terminal flash".into());
    }
    for &at in holes.keys() {
        let layer = |top| {
            annuli
                .get(&(at, top))
                .copied()
                .ok_or_else(|| format!("missing annulus at {at:?} µm"))
        };
        sets.join(layer(true)?, layer(false)?);
    }
    for ((ends, width), pin) in &expected_slots {
        let face = |top: bool| -> Result<usize> {
            strokes
                .iter()
                .enumerate()
                .find_map(|(idx, s)| {
                    let shape = s.shape.as_ref()?;
                    let ring = placed(shape, s.land.start).ok()?;
                    (s.pin.as_ref() == Some(pin)
                        && (s.land.side == Side::Top) == top
                        && surrounds(&ring, ends, *width * 1000))
                    .then_some(idx)
                })
                .ok_or_else(|| format!("missing annulus around the slot of {pin:?}"))
        };
        sets.join(face(true)?, face(false)?);
    }
    let mut first_flash: BTreeMap<&Terminal, usize> = BTreeMap::new();
    for (idx, s) in strokes.iter().enumerate() {
        if let Some(pin) = &s.pin {
            first_flash.entry(pin).or_insert(idx);
        }
    }
    for (idx, s) in strokes.iter().enumerate() {
        if let Some(pin) = &s.pin
            && let Some(owner) = package.get(pin)
            && owner != pin
            && let Some(&first) = first_flash.get(owner)
        {
            sets.join(idx, first);
        }
    }
    let same_terminal = |a: &Terminal, b: &Terminal| {
        package.get(a).unwrap_or(a) == package.get(b).unwrap_or(b)
    };
    let mut groups = BTreeMap::new();
    let mut connected = BTreeMap::new();
    for (idx, s) in strokes.iter().enumerate() {
        let Some(pin) = &s.pin else { continue };
        let net = terminals[pin];
        let root = sets.root(idx);
        if let Some((old, other)) = groups.insert(root, (net, pin)) {
            if old != net || (net.is_none() && !same_terminal(other, pin)) {
                return Err(format!("short between {pin:?} and {other:?}"));
            }
        }
        if let Some(id) = net
            && connected.insert(id, root).is_some_and(|old| old != root)
        {
            return Err(format!("open copper on {} at {pin:?}", d.nets[&id].name));
        }
    }
    let mut poured: BTreeMap<usize, &str> = BTreeMap::new();
    for (idx, s) in strokes.iter().enumerate() {
        if !s.region {
            continue;
        }
        let root = sets.root(idx);
        let at = s.land.start;
        if let Some(&(net, pin)) = groups.get(&root) {
            let name = net.map_or("N/C", |id| d.nets[&id].name.as_str());
            if name != s.label {
                return Err(format!(
                    "short between the {} region at {at:?} µm and {name} at {pin:?}",
                    s.label
                ));
            }
        } else if let Some(other) = poured.insert(root, s.label.as_str())
            && other != s.label
        {
            return Err(format!(
                "short between the {} region at {at:?} µm and the {other} region",
                s.label
            ));
        }
    }
    for (idx, s) in strokes.iter().enumerate() {
        let root = sets.root(idx);
        match groups.get(&root) {
            Some(&(net, pin)) => {
                let name = net.map_or("N/C", |id| d.nets[&id].name.as_str());
                if name != s.label {
                    return Err(format!("TO.N differs from copper at {pin:?}"));
                }
            }
            None => {
                let name = *poured
                    .get(&root)
                    .ok_or("isolated copper without terminal")?;
                if name != s.label {
                    return Err(format!(
                        "TO.N differs from the {name} region at {:?} µm",
                        s.land.start
                    ));
                }
            }
        }
    }
    let mut lands: BTreeMap<bool, Vec<(Terminal, Point, Vec<Point>, bool)>> = BTreeMap::new();
    for s in &strokes {
        if let (Some(pin), Some(shape)) = (&s.pin, &s.shape) {
            lands.entry(s.land.side == Side::Top).or_default().push((
                pin.clone(),
                s.land.start,
                placed(shape, s.land.start)?,
                exposed.get(pin).copied().unwrap_or(true),
            ));
        }
    }
    let mut mask_openings = 0;
    for (top, delivered) in [(true, &mask_top), (false, &mask_bottom)] {
        let face = if top { "top" } else { "bottom" };
        let here = lands.get(&top).map(Vec::as_slice).unwrap_or_default();
        mask_openings += delivered.len();
        for (pin, centre, land, open) in here {
            if !*open || delivered.iter().any(|(_, opening)| covers(opening, land)) {
                continue;
            }
            return Err(
                match delivered.iter().find(|(_, o)| covers(o, &[*centre])) {
                    Some((at, _)) => format!(
                        "the {face} mask opening at {at:?} µm does not cover the land of {pin:?}"
                    ),
                    None => format!("the {face} mask has no opening over {pin:?}"),
                },
            );
        }
        for (at, opening) in delivered {
            match here.iter().find(|(_, _, land, _)| covers(opening, land)) {
                None => return Err(format!("a {face} mask opening at {at:?} µm covers no land")),
                Some((pin, _, _, false)) => {
                    return Err(format!(
                        "the {face} mask opens over {pin:?}, which the revision covers"
                    ));
                }
                Some(_) => (),
            }
        }
    }
    Ok(Review {
        packages: d.instances.len(),
        holes: holes.len(),
        terminals: terminal_count,
        nets: connected.len(),
        mask_openings,
    })
}

pub mod shop;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadLimits {
    pub max_bytes: usize,
    pub max_depth: usize,
    pub max_elements: usize,
    pub max_attr_bytes: usize,
}
impl Default for ReadLimits {
    fn default() -> Self {
        Self {
            max_bytes: 4 * 1024 * 1024,
            max_depth: 32,
            max_elements: 65_536,
            max_attr_bytes: 4_096,
        }
    }
}

#[derive(Clone, Debug)]
struct Node {
    name: String,
    attrs: BTreeMap<String, String>,
    children: Vec<usize>,
}
impl Node {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.get(name).map(String::as_str)
    }
}

pub const IPC2581_NAMESPACE: &str = "http://webstds.ipc.org/2581";

fn xml_chars(text: &str) -> Result<()> {
    if let Some(c) = text.chars().find(|&c| {
        (c < ' ' && !matches!(c, '\t' | '\n' | '\r')) || matches!(c, '\u{fffe}' | '\u{ffff}')
    }) {
        return Err(format!("invalid XML character U+{:04X}", c as u32));
    }
    Ok(())
}

fn scan(text: &str, limits: &ReadLimits) -> Result<Vec<Node>> {
    if text.len() > limits.max_bytes {
        return Err(format!(
            "delivery of {} bytes exceeds the {} byte read limit",
            text.len(),
            limits.max_bytes
        ));
    }
    xml_chars(text)?;
    let mut reader = Reader::from_str(text);
    let config = reader.config_mut();
    config.check_end_names = true;
    config.allow_unmatched_ends = false;
    config.expand_empty_elements = false;
    config.allow_dangling_amp = false;

    let mut nodes: Vec<Node> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    loop {
        match reader.read_event().map_err(refusal)? {
            Event::Eof => break,
            Event::DocType(_) => return Err("doctype declaration or DTD refused".into()),
            Event::CData(_) => return Err("markup declaration refused".into()),
            Event::GeneralRef(reference) => {
                resolve(&reference)?;
            }
            Event::Start(start) => {
                let index = open(&mut nodes, &stack, &start, limits)?;
                if stack.len() >= limits.max_depth {
                    return Err(format!(
                        "delivery nests past the {} element depth limit",
                        limits.max_depth
                    ));
                }
                stack.push(index);
            }
            Event::Empty(start) => {
                open(&mut nodes, &stack, &start, limits)?;
            }
            Event::End(_) => {
                stack.pop();
            }
            Event::Decl(decl) => {
                if let Some(encoding) = decl.encoding() {
                    let encoding = encoding.map_err(|e| format!("invalid XML encoding: {e}"))?;
                    if !encoding.eq_ignore_ascii_case("UTF-8") {
                        return Err(format!("the delivery declares {encoding}, expected UTF-8"));
                    }
                }
            }
            Event::Text(_) | Event::Comment(_) | Event::PI(_) => (),
        }
    }
    if !stack.is_empty() {
        return Err("unclosed element".into());
    }
    if nodes.is_empty() {
        return Err("empty delivery".into());
    }
    Ok(nodes)
}

fn open(
    nodes: &mut Vec<Node>,
    stack: &[usize],
    start: &BytesStart<'_>,
    limits: &ReadLimits,
) -> Result<usize> {
    let name = start.local_name().as_ref().to_owned();
    if name.is_empty() {
        return Err("element without a name".into());
    }
    let attrs = attributes(start, limits)?;
    if nodes.len() >= limits.max_elements {
        return Err(format!(
            "delivery exceeds the {} element limit",
            limits.max_elements
        ));
    }
    let parent = stack.last().copied();
    let index = nodes.len();
    nodes.push(Node {
        name,
        attrs,
        children: Vec::new(),
    });
    if let Some(p) = parent {
        nodes[p].children.push(index);
    }
    Ok(index)
}

fn attributes(start: &BytesStart<'_>, limits: &ReadLimits) -> Result<BTreeMap<String, String>> {
    let mut attrs = BTreeMap::new();
    for attribute in start.attributes() {
        let attribute = attribute.map_err(|why| format!("malformed attribute: {why}"))?;
        let key = attribute.key.as_ref().to_owned();
        if attribute.value.len() > limits.max_attr_bytes {
            return Err(format!(
                "attribute {key} carries {} bytes, past the {} byte limit",
                attribute.value.len(),
                limits.max_attr_bytes
            ));
        }
        let value = attribute
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(refusal)?;
        xml_chars(&value)?;
        attrs.insert(key, value.into_owned());
    }
    Ok(attrs)
}

fn resolve(reference: &BytesRef<'_>) -> Result<String> {
    if let Some(character) = reference.resolve_char_ref().map_err(refusal)? {
        let decoded = character.to_string();
        xml_chars(&decoded)?;
        return Ok(decoded);
    }
    let name: &str = reference;
    resolve_predefined_entity(name)
        .map(str::to_owned)
        .ok_or_else(|| format!("entity reference refused: unknown entity &{name};"))
}

fn refusal(error: XmlError) -> String {
    match error {
        XmlError::Escape(EscapeError::UnrecognizedEntity(_, name)) => {
            format!("entity reference refused: unknown entity &{name};")
        }
        XmlError::Escape(other) => format!("entity reference refused: {other}"),
        XmlError::IllFormed(IllFormedError::MismatchedEndTag { expected, found }) => {
            format!("{expected:?} closed by {found:?}")
        }
        XmlError::IllFormed(IllFormedError::UnmatchedEndTag(_)) => {
            "unbalanced closing element".into()
        }
        XmlError::IllFormed(IllFormedError::MissingEndTag(_)) => "unclosed element".into(),
        other => format!("malformed delivery: {other}"),
    }
}

fn named<'a>(nodes: &'a [Node], name: &'static str) -> impl Iterator<Item = &'a Node> + 'a {
    nodes.iter().filter(move |n| n.name == name)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Readback {
    pub drills: Vec<(Point, Hole, bool, String, String)>,
    pub placements: Vec<(String, Point, i32, Side)>,
    pub holes: Vec<(Point, Hole, bool)>,
    pub vias: Vec<(Point, Hole)>,
    pub groups: Vec<BTreeSet<String>>,
    pub nets: BTreeMap<String, BTreeSet<String>>,
    pub pads: Vec<(String, Point, usize)>,
    pub pad_rotations: Vec<(String, i32)>,
    pub slots: Vec<(String, Point, Point, i32)>,
}

pub fn check_stack(xml: &str, expected: &[crate::rules::stack::Ply]) -> Result<()> {
    use crate::rules::stack::Ply;
    let nodes = scan(xml, &ReadLimits::default())?;
    let mut layers = BTreeMap::new();
    for layer in named(&nodes, "Layer") {
        let key = layer.attr("name").ok_or("Unnamed delivered layer")?;
        if layers.insert(key, layer.attr("layerFunction")).is_some() {
            return Err(format!("Repeated delivered layer {key}"));
        }
    }
    let mut sequence = BTreeMap::new();
    for item in named(&nodes, "StackupLayer") {
        let i = item.attr("sequence").and_then(|n| n.parse::<usize>().ok())
            .ok_or("Invalid stack layer sequence")?;
        let name = item.attr("layerOrGroupRef").ok_or("Missing physical layer")?;
        let thickness = xml_nm(item.attr("thickness").ok_or("Missing physical thickness")?)?;
        if sequence.insert(i, (name, thickness)).is_some() {
            return Err(format!("Repeated stack layer {i}"));
        }
    }
    if sequence.len() != expected.len() { return Err("The number of physical layers changed".into()); }
    let mut sum = 0_i64;
    for (index, ply) in expected.iter().enumerate() {
        let number = index + 1;
        let &(name, nm) = sequence.get(&number).ok_or("Gap in physical layer numbering")?;
        let function = layers.get(name).copied().flatten().ok_or("Unknown layer reference")?;
        let matched = match ply {
            Ply::Copper { name: want, thickness } => function == "CONDUCTOR" && name == want && *thickness == nm,
            Ply::Dielectric { kind, material, thickness, permittivity } =>
                matches!(function, "DIELBASE" | "DIELPREG") && *thickness == nm
                && name.ends_with(&format!("-{kind}-{material}-Er{permittivity}")),
        };
        if !matched || nm <= 0 { return Err(format!("Layer {number} ({name}) differs from the board construction")); }
        sum = sum.checked_add(nm).ok_or("Physical layer thickness overflow")?;
    }
    let mut stacks = named(&nodes, "Stackup");
    let thickness = stacks.next().and_then(|n| n.attr("overallThickness")).ok_or("Missing stack thickness")?;
    if stacks.next().is_some() || sum != xml_nm(thickness)? {
        return Err("The finished thickness disagrees with the physical stack".into());
    }
    Ok(())
}

fn xml_nm(value: &str) -> Result<i64> {
    crate::exact_nm(value)
}

pub fn readback_ipc2581(xml: &str, limits: ReadLimits) -> Result<Readback> {
    let nodes = scan(xml, &limits)?;
    let root = &nodes[0];
    if root.name != "IPC-2581" {
        return Err(format!("{} is not an IPC-2581 delivery", root.name));
    }
    if !root
        .attrs
        .iter()
        .any(|(k, v)| (k == "xmlns" || k.starts_with("xmlns:")) && v == IPC2581_NAMESPACE)
    {
        return Err("the delivery does not declare the IPC-2581 namespace".into());
    }
    if root.attr("revision") != Some("C") {
        return Err(format!(
            "unsupported IPC-2581 revision {:?}",
            root.attr("revision").unwrap_or("absent")
        ));
    }
    let kids = |n: &Node| -> Vec<&Node> { n.children.iter().map(|c| &nodes[*c]).collect() };
    let child = |n: &Node, name: &str| -> Option<usize> {
        n.children.iter().copied().find(|c| nodes[*c].name == name)
    };
    let location = |n: &Node, what: &str| -> Result<Point> {
        let place = child(n, "Location")
            .map(|c| &nodes[c])
            .ok_or_else(|| format!("{what} has no location"))?;
        Ok([
            xml_nm(place.attr("x").ok_or("a location without x")?)?,
            xml_nm(place.attr("y").ok_or("a location without y")?)?,
        ])
    };
    let xform = |n: &Node| -> Result<(i32, bool)> {
        match child(n, "Xform").map(|c| &nodes[c]) {
            None => Ok((0, false)),
            Some(x) => Ok((
                x.attr("rotation").map(mdeg).transpose()?.unwrap_or(0),
                x.attr("mirror") == Some("true"),
            )),
        }
    };

    let conductors: Vec<&str> = named(&nodes, "Layer")
        .filter(|l| l.attr("layerFunction") == Some("CONDUCTOR"))
        .map(|l| {
            l.attr("name")
                .ok_or_else(|| "a layer without a name".to_owned())
        })
        .collect::<Result<_>>()?;
    if conductors.is_empty() {
        return Err("the delivery declares no conductor layer".into());
    }
    let mut sequence: BTreeMap<&str, f64> = BTreeMap::new();
    for layer in named(&nodes, "StackupLayer") {
        if let (Some(name), Some(at)) = (layer.attr("layerOrGroupRef"), layer.attr("sequence")) {
            let at = at
                .parse::<f64>()
                .map_err(|_| format!("stackup layer {name} has sequence {at:?}"))?;
            sequence.insert(name, at);
        }
    }
    let mut order: Vec<(f64, usize, &str)> = conductors
        .iter()
        .enumerate()
        .map(|(k, name)| (sequence.get(name).copied().unwrap_or(k as f64), k, *name))
        .collect();
    if conductors.iter().any(|name| !sequence.contains_key(name)) {
        order.sort_by_key(|(_, k, _)| *k);
    } else {
        order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    }
    let index: BTreeMap<&str, usize> = order
        .iter()
        .enumerate()
        .map(|(i, (_, _, name))| (*name, i))
        .collect();
    let bottom = index.len() - 1;
    let mut drills: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for layer in named(&nodes, "Layer").filter(|l| l.attr("layerFunction") == Some("DRILL")) {
        let name = layer.attr("name").ok_or("a layer without a name")?;
        let span = match child(layer, "Span").map(|c| &nodes[c]) {
            None => (0, bottom),
            Some(span) => {
                let end = |key: &str, default: usize| -> Result<usize> {
                    match span.attr(key) {
                        None => Ok(default),
                        Some(l) => index.get(l).copied().ok_or_else(|| {
                            format!("drill layer {name} spans {l:?}, which is no conductor layer")
                        }),
                    }
                };
                let (a, b) = (end("fromLayer", 0)?, end("toLayer", bottom)?);
                (a.min(b), a.max(b))
            }
        };
        drills.insert(name, span);
    }

    let mut out = Readback::default();
    let ends = |(a,b): (usize,usize)| (order[a].2.to_string(),order[b].2.to_string());
    for part in named(&nodes, "Component") {
        let reference = part.attr("refDes").ok_or("a component without a refDes")?;
        let at = location(part, &format!("component {reference}"))?;
        let (turn, _) = xform(part)?;
        let side = match part.attr("layerRef") {
            Some(name) if index.get(name) == Some(&0) => Side::Top,
            Some(name) if index.get(name) == Some(&bottom) => Side::Bottom,
            _ => Side::Both,
        };
        out.placements.push((reference.to_owned(), at, turn, side));
    }

    let mut pieces: Vec<Piece> = Vec::new();
    let mut owners: Vec<Option<String>> = Vec::new();
    let mut spans: Vec<([Point; 2], (usize, usize))> = Vec::new();
    for feature in named(&nodes, "LayerFeature") {
        let layer = feature
            .attr("layerRef")
            .ok_or("a layer feature without a layer")?;
        if let Some(&span) = drills.get(layer) {
            for set in kids(feature).into_iter().filter(|s| s.name == "Set") {
                for item in kids(set) {
                    match item.name.as_str() {
                        "Hole" => {
                            let diameter =
                                xml_nm(item.attr("diameter").ok_or("a hole without a diameter")?)?;
                            let at = [
                                xml_nm(item.attr("x").ok_or("a hole without x")?)?,
                                xml_nm(item.attr("y").ok_or("a hole without y")?)?,
                            ];
                            let plated = item.attr("platingStatus") != Some("NONPLATED");
                            if plated {
                                spans.push(([at, at], span));
                            }
                            let (first,last) = ends(span);
                            out.drills.push((at,Hole::Round { diameter },plated,first,last));
                            match item.attr("platingStatus") {
                                Some("VIA") | Some("VIA_CAPPED") => {
                                    out.vias.push((at, Hole::Round { diameter }))
                                }
                                Some("PLATED") => {
                                    out.holes.push((at, Hole::Round { diameter }, true))
                                }
                                Some("NONPLATED") => {
                                    out.holes.push((at, Hole::Round { diameter }, false))
                                }
                                other => {
                                    return Err(format!(
                                        "hole plating status {:?} is not read",
                                        other.unwrap_or("absent")
                                    ));
                                }
                            }
                        }
                        "SlotCavity" => {
                            let name = item.attr("name").ok_or("a slot without a name")?;
                            let at = location(item, &format!("slot {name}"))?;
                            let oval = child(item, "Oval").map(|c| &nodes[c]).ok_or_else(|| {
                                format!("slot {name}: a feature that is not an Oval is not read")
                            })?;
                            let size = [
                                xml_nm(oval.attr("width").ok_or("an oval without a width")?)?,
                                xml_nm(oval.attr("height").ok_or("an oval without a height")?)?,
                            ];
                            let (turn, _) = xform(item)?;
                            let plated = match item.attr("platingStatus") {
                                Some("PLATED") | Some("VIA") | Some("VIA_CAPPED") => true,
                                Some("NONPLATED") => false,
                                other => {
                                    return Err(format!(
                                        "slot plating status {:?} is not read",
                                        other.unwrap_or("absent")
                                    ));
                                }
                            };
                            let (long, short) = (size[0].max(size[1]), size[0].min(size[1]));
                            let axis =
                                f64::from(turn) / 1000. + if size[1] > size[0] { 90. } else { 0. };
                            let (sin, cos) = axis.to_radians().sin_cos();
                            let half = (long - short) as f64 / 2.;
                            let end = |k: f64| {
                                [
                                    at[0] + (k * half * cos).round() as i64,
                                    at[1] + (k * half * sin).round() as i64,
                                ]
                            };
                            if plated {
                                spans.push(([end(-1.), end(1.)], span));
                            }
                            let (first,last) = ends(span);
                            out.drills.push((at,Hole::Slot { size, offset:[0,0] },plated,first,last));
                            out.holes.push((
                                at,
                                Hole::Slot {
                                    size,
                                    offset: [0, 0],
                                },
                                plated,
                            ));
                            out.slots.push((name.to_owned(), at, size, turn));
                        }
                        _ => (),
                    }
                }
            }
            continue;
        }
        let Some(&on) = index.get(layer) else {
            continue;
        };
        for set in kids(feature).into_iter().filter(|s| s.name == "Set") {
            let net = set.attr("net").unwrap_or("N/C").to_owned();
            for item in kids(set) {
                let mut push = |form: Form, owner: Option<String>| {
                    pieces.push(Piece {
                        object: Object::Copper(pieces.len() as u64),
                        net: None,
                        span: (on, on),
                        form,
                    });
                    owners.push(owner);
                };
                match item.name.as_str() {
                    "Pad" => {
                        let at = location(item, "a pad")?;
                        let (stated_turn, _) = xform(item)?;
                        let shape = kids(item)
                            .into_iter()
                            .find(|c| !matches!(c.name.as_str(), "Xform" | "Location" | "PinRef"))
                            .ok_or("a pad without a feature")?;
                        let form = pad_form(&nodes, shape, at, stated_turn)?;
                        let owner = match child(item, "PinRef").map(|c| &nodes[c]) {
                            None => None,
                            Some(reference) => {
                                let part =
                                    reference.attr("componentRef").ok_or("a pin without a part")?;
                                let pin = reference.attr("pin").ok_or("a pin without a number")?;
                                let name = format!("{part}.{pin}");
                                out.nets.entry(net.clone()).or_default().insert(name.clone());
                                out.pads.push((name.clone(), at, on));
                                if shape.name != "Contour" {
                                    out.pad_rotations.push((name.clone(), stated_turn));
                                }
                                Some(name)
                            }
                        };
                        push(form, owner);
                    }
                    "Features" => {
                        for shape in kids(item) {
                            match shape.name.as_str() {
                                "Line" => {
                                    let read = |key: &str| -> Result<i64> {
                                        xml_nm(
                                            shape
                                                .attr(key)
                                                .ok_or_else(|| format!("a line without {key}"))?,
                                        )
                                    };
                                    let desc = child(shape, "LineDesc")
                                        .map(|c| &nodes[c])
                                        .ok_or("a line whose width is not stated by a LineDesc is not read")?;
                                    let width = xml_nm(
                                        desc.attr("lineWidth").ok_or("a line without a width")?,
                                    )?;
                                    push(
                                        Form::Capsule {
                                            a: [read("startX")?, read("startY")?],
                                            b: [read("endX")?, read("endY")?],
                                            width,
                                        },
                                        None,
                                    );
                                }
                                "Contour" => {
                                    let points = contour_points(&nodes, shape, [0, 0])?;
                                    push(Form::Polygon { points }, None);
                                }
                                "Xform" | "Location" => (),
                                other => {
                                    return Err(format!(
                                        "a {other} copper feature on {layer} is not read"
                                    ));
                                }
                            }
                        }
                    }
                    _ => (),
                }
            }
        }
    }
    for ([a, b], span) in spans {
        pieces.push(Piece {
            object: Object::Copper(pieces.len() as u64),
            net: None,
            span,
            form: Form::Capsule { a, b, width: 1 },
        });
        owners.push(None);
    }
    let mut sets = Sets::new(pieces.len());
    for (i, a) in pieces.iter().enumerate() {
        for (j, b) in pieces.iter().enumerate().skip(i.saturating_add(1)) {
            if a.touches(b) {
                sets.join(i, j);
            }
        }
    }
    let mut islands: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
    for (i, owner) in owners.iter().enumerate() {
        let root = sets.root(i);
        let group = islands.entry(root).or_default();
        if let Some(name) = owner {
            group.insert(name.clone());
        }
    }
    out.groups = islands.into_values().filter(|g| !g.is_empty()).collect();
    out.placements.sort();
    out.holes.sort();
    out.vias.sort();
    out.pads.sort();
    out.pad_rotations.sort();
    out.slots.sort();
    Ok(out)
}

fn contour_points(nodes: &[Node], contour: &Node, at: Point) -> Result<Vec<Point>> {
    let polygon = contour
        .children
        .iter()
        .map(|c| &nodes[*c])
        .find(|c| c.name == "Polygon")
        .ok_or("a contour without a polygon")?;
    let mut points = Vec::new();
    for step in polygon.children.iter().map(|c| &nodes[*c]) {
        match step.name.as_str() {
            "PolyBegin" | "PolyStepSegment" => points.push([
                at[0] + xml_nm(step.attr("x").ok_or("a step without x")?)?,
                at[1] + xml_nm(step.attr("y").ok_or("a step without y")?)?,
            ]),
            "PolyStepCurve" => return Err("a curved contour step is not read".into()),
            _ => (),
        }
    }
    if points.len() > 1 && points.first() == points.last() {
        points.pop();
    }
    if points.len() < 3 {
        return Err("a contour of fewer than three vertices".into());
    }
    Ok(points)
}

fn pad_form(nodes: &[Node], shape: &Node, at: Point, turn: i32) -> Result<Form> {
    let size = |key: &str| -> Result<i64> {
        xml_nm(
            shape
                .attr(key)
                .ok_or_else(|| format!("a {} without {key}", shape.name))?,
        )
    };
    let (sin, cos) = (f64::from(turn) / 1000.).to_radians().sin_cos();
    let place = |[x, y]: [f64; 2]| -> Point {
        [
            at[0] + (x * cos - y * sin).round() as i64,
            at[1] + (x * sin + y * cos).round() as i64,
        ]
    };
    Ok(match shape.name.as_str() {
        "Circle" => Form::Capsule {
            a: at,
            b: at,
            width: size("diameter")?,
        },
        "RectCenter" => {
            let (w, h) = (size("width")? as f64 / 2., size("height")? as f64 / 2.);
            Form::Polygon {
                points: [[-w, -h], [w, -h], [w, h], [-w, h]]
                    .into_iter()
                    .map(place)
                    .collect(),
            }
        }
        "Oval" => {
            let (w, h) = (size("width")?, size("height")?);
            let half = (w.max(h) - w.min(h)) as f64 / 2.;
            let axis = if w >= h { [half, 0.] } else { [0., half] };
            Form::Capsule {
                a: place([-axis[0], -axis[1]]),
                b: place(axis),
                width: w.min(h),
            }
        }
        "RectRound" => {
            let (w, h) = (size("width")? as f64 / 2., size("height")? as f64 / 2.);
            let r = (size("radius")? as f64).min(w.min(h));
            let mut points = Vec::new();
            for (cx, cy, start) in [
                (w - r, h - r, 0.),
                (r - w, h - r, 90.),
                (r - w, r - h, 180.),
                (w - r, r - h, 270.),
            ] {
                for k in 0..=4 {
                    let a = (start + 22.5 * f64::from(k)).to_radians();
                    points.push(place([cx + r * a.cos(), cy + r * a.sin()]));
                }
            }
            points.dedup();
            Form::Polygon { points }
        }
        "Contour" => Form::Polygon {
            points: contour_points(nodes, shape, at)?,
        },
        other => {
            return Err(format!(
                "a pad drawn with {other} is not read; this reader takes Circle, RectCenter, Oval, RectRound and Contour"
            ));
        }
    })
}

fn ipc2581_turn(board_mdeg: i32) -> i32 {
    board_mdeg.checked_neg().unwrap_or(0).rem_euclid(360_000)
}

fn ipc2581_placement(i: &crate::Instance) -> i32 {
    if i.mirrored {
        (i.rotation_mdeg + 180_000).rem_euclid(360_000)
    } else {
        ipc2581_turn(i.rotation_mdeg)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blocking {
    pub reason: String,
    pub objects: Vec<String>,
}

pub fn blocks_release(
    readback: &Readback,
    doc: &Document,
    reviewed: bool,
    source_digest: &str,
    published_digest: &str,
) -> Vec<Blocking> {
    let mut out = Vec::new();
    let mut block = |reason: String, objects: Vec<String>| out.push(Blocking { reason, objects });
    if !reviewed {
        block(
            "the manufacturing review has not been recorded for this revision".into(),
            Vec::new(),
        );
    }
    if source_digest != published_digest {
        block(
            "the source changed after the review was recorded".into(),
            vec![source_digest.to_owned(), published_digest.to_owned()],
        );
    }
    out.extend(review(readback, doc, true, true));
    out
}

pub fn blocks_placement(readback: &Readback, doc: &Document) -> Vec<Blocking> {
    review(readback, doc, false, true)
}

fn review(readback: &Readback, doc: &Document, connectivity: bool, requires_d356: bool) -> Vec<Blocking> {
    let mut out = Vec::new();
    let mut block = |reason: String, objects: Vec<String>| out.push(Blocking { reason, objects });
    let d = doc.design();
    let frame = AssemblyFrame {
        stack_nm: 1_600_000,
        origin_nm: [0, 0],
    };
    let mut expected_face = BTreeMap::new();
    let mut expected_rotation = BTreeMap::new();
    for i in d.instances.values() {
        expected_rotation.insert(i.label.as_str(), ipc2581_placement(i));
        expected_face.insert(
            i.label.as_str(),
            if i.mirrored {
                Side::Bottom
            } else {
                Side::Top
            },
        );
    }
    for (reference, _, _, side) in &readback.placements {
        match expected_face.get(reference.as_str()) {
            None => block(
                format!("the delivery places {reference}, which the revision does not"),
                vec![reference.clone()],
            ),
            Some(face) if face != side => block(
                format!("a mirrored bottom placement: {reference} is delivered on the other face"),
                vec![reference.clone()],
            ),
            Some(_) => (),
        }
    }
    for (reference, _, stated, _) in &readback.placements {
        if let Some(expected) = expected_rotation.get(reference.as_str())
            && stated.rem_euclid(360_000) != *expected
        {
            block(
                format!(
                    "{reference} states a {} mdeg rotation, not the {expected} mdeg its placement takes in the delivery's y-reversed frame",
                    stated.rem_euclid(360_000)
                ),
                vec![reference.clone()],
            );
        }
    }
    let mut expected_pads = BTreeMap::new();
    let mut expected_turn = BTreeMap::new();
    let mut package: BTreeMap<String, String> = BTreeMap::new();
    for (&instance, i) in &d.instances {
        for (&terminal, t) in &d.parts[&i.part].terminals {
            if d.select(Pin { instance, terminal }).is_none() {
                continue;
            }
            let owner = format!(
                "{}.{}",
                i.label,
                crate::fabrication::contact_name(t, 0, &t.resolved_contacts()[0])
            );
            for (k, c) in t.resolved_contacts().iter().enumerate() {
                let Some(board_at) = crate::contact_at(i, c.offset) else {
                    continue;
                };
                let face = if c.hole.through() {
                    Side::Both
                } else {
                    crate::contact_side(i, c)
                };
                let [x, y, _] = to_assembly(&frame, board_at, face);
                let name = if k == 0 {
                    owner.clone()
                } else {
                    format!("{}.{}", i.label, c.pad)
                };
                expected_turn.insert(
                    name.clone(),
                    ipc2581_turn(land_rotation(i, c.rotation_mdeg)),
                );
                expected_pads.insert(name.clone(), [x, y]);
                package.insert(name, owner.clone());
            }
        }
    }
    for (name, stated) in &readback.pad_rotations {
        if let Some(expected) = expected_turn.get(name)
            && stated.rem_euclid(360_000) != *expected
        {
            block(
                format!(
                    "pad {name} states a {} mdeg orientation, not the {expected} mdeg the land has on the board, reversed with the delivery's y",
                    stated.rem_euclid(360_000)
                ),
                vec![name.clone()],
            );
        }
    }
    for (name, at, _) in &readback.pads {
        match expected_pads.get(name) {
            None => block(
                format!("the delivery carries pad {name}, which the revision does not"),
                vec![name.clone()],
            ),
            Some(expected) if expected != at => block(
                format!(
                    "pad {name} lands at {at:?} nm, away from the accepted placement at {expected:?} nm"
                ),
                vec![name.clone()],
            ),
            Some(_) => (),
        }
    }
    for name in expected_pads.keys() {
        if !readback.pads.iter().any(|(pad, _, _)| pad == name) {
            block(
                format!("the delivery omits pad {name}"),
                vec![name.clone()],
            );
        }
    }
    let mut expected_slots = BTreeMap::new();
    for i in d.instances.values() {
        for t in d.parts[&i.part].terminals.values() {
            for (k, c) in t.resolved_contacts().iter().enumerate() {
                if !c.hole.routed() {
                    continue;
                }
                let name = format!(
                    "{}.{}",
                    i.label,
                    crate::fabrication::contact_name(t, k, c)
                );
                if requires_d356 {
                    block(
                        format!(
                            "pad {name} (footprint pad {}) is a slot, which an IPC-D-356A test record can state only as a round hole at its land",
                            c.pad
                        ),
                        vec![name.clone()],
                    );
                }
                if let Some(slot) = crate::contact_slot(i, c) {
                    let [x, y, _] = to_assembly(&frame, slot.centre, Side::Both);
                    expected_slots.insert(
                        name,
                        (
                            [x, y],
                            [slot.length, slot.width],
                            ipc2581_turn(slot.axis_mdeg) % 180_000,
                        ),
                    );
                }
            }
        }
    }
    for (name, at, size, turn) in &readback.slots {
        let (size, turn) = if size[1] > size[0] {
            ([size[1], size[0]], turn + 90_000)
        } else {
            (*size, *turn)
        };
        let stated = (*at, size, turn.rem_euclid(180_000));
        match expected_slots.remove(name) {
            None => block(
                format!("the delivery carries a slot at pad {name}, which the revision does not"),
                vec![name.clone()],
            ),
            Some(expected) if expected != stated => block(
                format!(
                    "the slot of pad {name} is delivered {} by {} nm at {:?} nm turned {} mdeg, not {} by {} nm at {:?} nm turned {} mdeg",
                    stated.1[0],
                    stated.1[1],
                    stated.0,
                    stated.2,
                    expected.1[0],
                    expected.1[1],
                    expected.0,
                    expected.2
                ),
                vec![name.clone()],
            ),
            Some(_) => (),
        }
    }
    for name in expected_slots.into_keys() {
        block(
            format!("the delivery omits the slot of pad {name}"),
            vec![name],
        );
    }
    if connectivity {
        let mut intended: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for net in d.nets.values() {
            for pin in &net.pins {
                if let (Some(i), Some(s)) = (d.instances.get(&pin.instance), d.select(*pin)) {
                    let named = intended.entry(net.name.clone()).or_default();
                    named.insert(format!("{}.{}", i.label, s.symbol_pin));
                    if let Some(t) = d
                        .parts
                        .get(&i.part)
                        .and_then(|p| p.terminals.get(&pin.terminal))
                    {
                        for c in &t.extra {
                            named.insert(format!("{}.{}", i.label, c.pad));
                        }
                    }
                }
            }
        }
        let delivered: BTreeMap<String, BTreeSet<String>> = readback
            .nets
            .iter()
            .filter(|(name, _)| name.as_str() != "N/C")
            .map(|(name, pins)| (name.clone(), pins.clone()))
            .collect();
        if delivered != intended {
            block(
                "the delivered net assignment differs from the accepted revision".into(),
                intended.keys().cloned().collect(),
            );
        }
        let declared: BTreeSet<BTreeSet<String>> = delivered.values().cloned().collect();
        let owner = |name: &String| package.get(name).cloned().unwrap_or_else(|| name.clone());
        let mut merged: Vec<BTreeSet<String>> = Vec::new();
        for island in &readback.groups {
            let owners: BTreeSet<String> = island.iter().map(owner).collect();
            let mut joined = island.clone();
            let mut kept = Vec::new();
            for group in merged {
                if group.iter().any(|name| owners.contains(&owner(name))) {
                    joined.extend(group);
                } else {
                    kept.push(group);
                }
            }
            kept.push(joined);
            merged = kept;
        }
        let physical: BTreeSet<BTreeSet<String>> = merged.into_iter().collect();
        if declared != physical {
            let mut objects: Vec<String> = declared
                .symmetric_difference(&physical)
                .flat_map(|g| g.iter().cloned())
                .collect();
            objects.sort();
            objects.dedup();
            block(
                "the copper does not carry the continuity the delivery declares".into(),
                objects,
            );
        }
    }
    out
}
