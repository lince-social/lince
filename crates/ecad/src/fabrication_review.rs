//! Independent readers for the delivered fabrication set. Net attributes never join copper.
//!
//! [`compare`] reconstructs terminal partitions from the Gerber, Excellon and CSV profile for
//! every [`crate::Land`] variant, not only circular ones. [`readback_ipc2581`] is a second,
//! independent reader over **bounded** XML, driven by `quick-xml`: it refuses a doctype
//! declaration and an external DTD outright, resolves character references and the five XML
//! predefines so an escaped `&amp;` in a part name reads as the `&` it stands for, refuses every
//! other named entity by name, and it reconstructs copper islands from the layer features
//! themselves — net assignments alone cannot prove physical continuity. [`blocks_release`]
//! returns the reasons a delivery may not be published; it never aborts the document, so editing
//! stays available while a deliberately missing check blocks the release.
//!
//! The Gerber side reads every construct the writer emits and shares no code with it: the
//! standard `C`, `R` and `O` apertures, an `%AM` aperture macro built from circle (1), outline
//! (4) and centre-line (21) primitives with `$n` substitution and `+ - / x` arithmetic, and a
//! `G36` … `G37` filled region carrying its own `%TO.N` net. Every macro is reduced to one
//! polygon outline before the comparison, so the rest of the review is the one it always was.
//!
//! **This reviewer never states more copper than the delivery carries: it is exact, or it
//! refuses by name.** A macro of one primitive is that primitive. A macro of several is the
//! convex hull of their vertices only where the union is *proved* to be that hull, which this
//! reader admits for the rounded-rectangle construction and for nothing else; every
//! multi-primitive macro the writer emits is that construction, its rotated oval included. Any
//! other union is refused with the macro's name and the reason, because hulling it would state
//! copper the delivery does not carry, and an overstatement in a reviewer hides the very short
//! it invents. A circle is approximated by inscribed chords, so it never overstates one either,
//! and the chord count is adaptive: [`circle_chords`] takes the least multiple of four whose
//! shortfall is within [`MAX_SAGITTA_NM`] — half a micrometre in **absolute** terms, at any
//! radius — up to the [`MAX_CIRCLE_CHORDS`] ceiling, which it reports when it binds.
//!
//! Every angle the IPC-2581 delivery states about a land is checked, not merely parsed: the
//! `rotation` of a pad primitive is read back beside the pad and compared, in [`blocks_release`],
//! against the orientation this reader re-derives from the document with its own `land_rotation`.
//! An exporter that states a land's angle inside its own footprint instead of its angle on the
//! board passes every internal check and still ships wrong data to the shop, so the independent
//! reader is the thing that has to catch it.
//!
//! The IPC-2581 delivery reverses y for its positions, so it reverses every angle with them: a
//! land's board orientation is stated negated, an unmirrored placement's turn too, and a mirrored
//! placement's turn plus half a turn, because IPC-2581C turns a shape and then mirrors its x
//! (section 3.3 and Figure 3) where the crate reflects y and then turns. This reader re-derives
//! each of those with its own `ipc2581_turn` and `ipc2581_placement`, and it turns every pad
//! primitive by the angle it states, since position and angle now share the document's frame.
//!
//! A slot is read as one: a routed stroke in the drill file and a `SlotCavity` in the IPC-2581
//! delivery, each compared against the slot the document places. IPC-D-356A has no way to state
//! one, so [`blocks_release`] refuses a board with a slot and names the pad.
//!
//! Every package contact of a terminal is expected, not only its first: a repeated ground and an
//! exposed pad each need their own land, hole, mask opening and pad, on the terminal's net, under
//! the terminal's symbol pin for the first contact and under its own package pad for each other.
//! Those contacts are joined inside the package, so both readers take a terminal's contacts as
//! one node: a net reaching any of them reaches the terminal, and a short is a short between two
//! terminals, never between two contacts of one.
//!
//! Both solder mask artworks are read by the same reader, into the same polygon terms. Every
//! land a shop has to reach needs an opening on its own face, every opening has to sit over a
//! land, and an opening has to **cover** the land it exposes rather than merely equal it, since
//! the usual expansion makes it larger. A land with a hole through the board needs an opening
//! on both faces, a surface land only on its own. A land whose layer set names no mask face is
//! one the revision covers on purpose: no opening is expected over it, and an opening delivered
//! over it is reported.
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
    /// Openings read back from the two solder mask artworks, each one proved to cover a land.
    pub mask_openings: usize,
}

/// How many aperture macros one artwork may define before this reader refuses it.
pub const MAX_MACROS: usize = 64;
/// How many bytes one aperture macro body may carry.
pub const MAX_MACRO_BYTES: usize = 16 * 1024;
/// How many primitives one aperture macro body may carry.
pub const MAX_MACRO_PRIMITIVES: usize = 64;
/// How many vertices one outline primitive or one region contour may carry.
pub const MAX_OUTLINE_VERTICES: usize = 256;
/// How many filled regions one copper artwork may carry.
pub const MAX_REGIONS: usize = 256;
/// How many records one artwork may carry: flashes, tracks and regions together. The mask
/// artworks are bounded by it exactly as the copper ones are.
const MAX_RECORDS: usize = 4096;

/// The widest an inscribed chord may fall short of the arc it replaces, in nanometres: half a
/// micrometre, **whatever the radius**. A fixed chord count bounds that shortfall in proportion
/// to the radius instead, so a large round pad and a pour's rounded corner are approximated more
/// loosely in absolute terms than a small one; this bound is absolute.
pub const MAX_SAGITTA_NM: i64 = 500;
/// The fewest chords a circle is inscribed with. A multiple of four, so the four axis extremes
/// stay vertices and an unrotated round land keeps the extent it was authored with exactly.
pub const MIN_CIRCLE_CHORDS: usize = 8;
/// The most chords a circle is inscribed with, a multiple of four. This ceiling keeps a
/// pathological radius from exploding the vertex count; it holds [`MAX_SAGITTA_NM`] out to
/// [`MAX_SAGITTA_RADIUS_NM`] and no further, and past that radius [`circle_chords`] says so.
///
/// It is not [`MAX_OUTLINE_VERTICES`] and is deliberately larger: that limit bounds a vertex
/// list the *file* states for an outline primitive or a region contour, which stays enforced
/// where it is read, while this one bounds a circle this reader discretises for itself.
pub const MAX_CIRCLE_CHORDS: usize = 512;
/// A radius [`MAX_CIRCLE_CHORDS`] still holds [`MAX_SAGITTA_NM`] at: 26.5 mm, which is wider
/// than any land or corner radius a board carries. The true crossing is a few hundred nanometres
/// above this, so the ceiling binds only well past it.
pub const MAX_SAGITTA_RADIUS_NM: i64 = 26_500_000;

/// Which bound settled a circle's chord count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChordBound {
    /// The sagitta bound: the count is the least multiple of four whose chords fall short of the
    /// true arc by no more than [`MAX_SAGITTA_NM`], or [`MIN_CIRCLE_CHORDS`] where even that
    /// floor already clears it.
    Sagitta,
    /// The vertex ceiling [`MAX_CIRCLE_CHORDS`]: the radius is wider than
    /// [`MAX_SAGITTA_RADIUS_NM`], so the count stops at the ceiling and the shortfall is wider
    /// than [`MAX_SAGITTA_NM`]. The polygon is still inscribed, so the copper is still
    /// understated rather than overstated — only less tightly.
    Ceiling,
}

/// The shortfall of an `n`-chord inscribed polygon on a radius of `radius_nm`, in nanometres:
/// `r (1 - cos(pi / n))`, the sagitta of one chord.
fn sagitta(radius_nm: i64, chords: usize) -> f64 {
    radius_nm.max(0) as f64 * (1. - (std::f64::consts::PI / chords as f64).cos())
}

/// How many chords a circle of `radius_nm` is inscribed with, and the bound that settled the
/// count. The count is always a multiple of four, between [`MIN_CIRCLE_CHORDS`] and
/// [`MAX_CIRCLE_CHORDS`], and it is the **least** such count that holds [`MAX_SAGITTA_NM`]
/// wherever the ceiling does not bind.
///
/// It is a function of the radius alone, in whole nanometres, so the document side and the file
/// side of a comparison discretise one circle identically and two readings of one land are the
/// same ring rather than two approximations of it.
pub fn circle_chords(radius_nm: i64) -> (usize, ChordBound) {
    let bound = MAX_SAGITTA_NM as f64;
    // n >= pi / acos(1 - eps / r) solves r (1 - cos(pi / n)) = eps; the floor covers r <= eps,
    // where no chord count is needed at all.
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
    // The estimate is trigonometry in floating point; these two walks make the answer the exact
    // least multiple of four that clears the bound, as this reader measures it.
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
/// Exactly six decimals of millimetres, as nanometres.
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
/// Degrees from the placement list, in thousandths, exactly.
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

/// One routed slot of the drill file: the two ends of its centre line in nanometres, least
/// first, and the diameter of the tool that routes it, in micrometres.
type Slot = ([Point; 2], i64);

/// A rout coordinate, `X…Y…`, in exact nanometres: a slot's ends are wherever its offset and
/// its turn put them, not on the micrometre grid a drilled land keeps to.
fn rout_point(s: &str) -> Result<Point> {
    let (x, y) = s
        .strip_prefix('X')
        .and_then(|s| s.split_once('Y'))
        .ok_or_else(|| format!("invalid rout point {s:?}"))?;
    // The delivery states y up; the board frame this review compares in runs y down.
    Ok([mm_nm(x)?, -mm_nm(y)?])
}

/// The plated drill file: every drilled hole, and every slot routed as XNC states one (Ucamco,
/// "XNC", rev. 2019.02.16, sections 3.7 and 3.10 to 3.12): `G00` moves to one end in rout mode,
/// `M15` sets the tool down, one `G01` routes to the other end and `M16` lifts the tool. A slot is
/// one straight stroke, so a path of any other shape is refused rather than read as a slot, and
/// so is a drill hit while rout mode lasts.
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
    // The current point while rout mode lasts, and while the tool is down the stroke's end.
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
    /// The real polygon of this copper where it has one: a macro flash or a filled region.
    /// Empty where the round-ended segment in `land` already is the copper, so a delivery with
    /// no macro and no region joins exactly the pieces it always did.
    outline: Vec<Point>,
    /// The delivered figure of a flash, in micrometres: it is compared against the real pad.
    shape: Option<Figure>,
    label: String,
    pin: Option<Terminal>,
    /// A filled region declares a net without proving it: it founds a group only where no
    /// terminal does, and it never counts as a net's connection.
    region: bool,
}

/// What one aperture puts on the copper, in micrometres.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Figure {
    /// A standard `C`, `R` or `O` aperture, exactly as the file states it.
    Standard(crate::Land),
    /// The polygon an aperture macro reduces to, about the flash point.
    Outline(Vec<Point>),
}
impl Figure {
    /// The bounding size, width then height.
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
    /// The inscribed width a clearance and an annulus are measured against.
    fn min_extent(&self) -> i64 {
        let [w, h] = self.extent();
        w.min(h)
    }
    /// The real polygon this figure covers flashed at `at`. A standard aperture keeps the
    /// round-ended segment the reader already measured, so an artwork of standard apertures
    /// measures byte for byte as it did before macros existed.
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

/// One Gerber aperture: a circle, a rectangle or an oval, in micrometres.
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

/// A macro coordinate in millimetres as the micrometre the rest of this reader works in. The
/// writer's own vertices sit on the micrometre grid, so a centre line and an outline survive
/// this exactly; only a circle's chords ever land between two micrometres.
fn micrometre(millimetres: f64) -> Result<i64> {
    let scaled = (millimetres * 1000.).round();
    if !scaled.is_finite() || scaled.abs() > 999_999. {
        return Err(format!("unrepresentable macro coordinate {millimetres} mm"));
    }
    Ok(scaled as i64)
}

/// A macro value in millimetres as the nanometre it was written as. Every length the writer can
/// state lies on the nanometre grid, so this is exact for all of them; it is the grid the
/// convexity proof in [`reduce`] compares its parameters on.
fn nanometre(millimetres: f64) -> Result<i64> {
    let scaled = (millimetres * 1e6).round();
    if !scaled.is_finite() || scaled.abs() > 999_999_000. {
        return Err(format!("unrepresentable macro length {millimetres} mm"));
    }
    Ok(scaled as i64)
}

/// A macro rotation in degrees as the millidegree it was written as.
fn millidegree(degrees: f64) -> Result<i64> {
    let scaled = (degrees * 1000.).round();
    if !scaled.is_finite() || scaled.abs() > 360_000_000. {
        return Err(format!("unrepresentable macro rotation {degrees} degrees"));
    }
    Ok(scaled as i64)
}

/// A point of the macro frame turned counter-clockwise about the macro origin, in degrees.
fn turn([x, y]: [f64; 2], degrees: f64) -> [f64; 2] {
    if degrees == 0. {
        return [x, y];
    }
    let (sin, cos) = degrees.to_radians().sin_cos();
    [x * cos - y * sin, x * sin + y * cos]
}

/// A circle primitive as an inscribed polygon of [`circle_chords`] chords, its first vertex on
/// the positive x axis. A circle is its own rotation, so a primitive's rotation turns its centre
/// and never its chord phase. The approximation never overstates copper — every vertex is on the
/// true circle and every chord inside it — and it falls short of the arc by at most
/// [`MAX_SAGITTA_NM`], in absolute terms, at every radius up to [`MAX_SAGITTA_RADIUS_NM`].
///
/// The chord count is taken from the radius in whole nanometres, which is the grid every length
/// the writer can state already lies on, so one circle discretises to one ring however it was
/// spelled.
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

/// A centre-line primitive: the rectangle `width` by `height` centred on `at`, turned about the
/// macro origin. Exact — no approximation takes part.
fn rectangle(width: f64, height: f64, [x, y]: [f64; 2], rotation: f64) -> Result<Vec<Point>> {
    [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]]
        .into_iter()
        .map(|[u, v]| {
            let p = turn([x + u * width, y + v * height], rotation);
            Ok([micrometre(p[0])?, micrometre(p[1])?])
        })
        .collect()
}

/// Only an exposed primitive is copper. Exposure 0 clears what the primitives before it drew,
/// which one polygon outline cannot state: keeping it would overstate the copper and dropping it
/// would understate it, so it is refused by name instead of guessed at.
fn exposed(site: &str, value: f64) -> Result<()> {
    if value == 1. {
        return Ok(());
    }
    Err(format!(
        "{site}: exposure {value}; only an exposed (1) primitive is read"
    ))
}

/// `(b - a) x (p - a)`, exactly: positive where `a`, `b`, `p` turn counter-clockwise.
fn cross(a: Point, b: Point, p: Point) -> i128 {
    i128::from(b[0] - a[0]) * i128::from(p[1] - a[1])
        - i128::from(b[1] - a[1]) * i128::from(p[0] - a[0])
}

/// Twice the signed area of a closed ring, exactly, in square micrometres.
fn doubled_area(ring: &[Point]) -> i128 {
    (0..ring.len())
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            i128::from(a[0]) * i128::from(b[1]) - i128::from(b[0]) * i128::from(a[1])
        })
        .sum()
}

/// The convex hull of a point set, counter-clockwise, without its collinear points.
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

/// A ring turned counter-clockwise where it is convex, and nothing where it is not. Convexity is
/// the sign of its consecutive turns: a ring that turns both ways is not convex, and neither is
/// one whose vertices all lie on one line.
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

/// Whether `ring`, counter-clockwise and convex, holds `p` on or inside its boundary.
fn holds(ring: &[Point], p: Point) -> bool {
    (0..ring.len()).all(|i| cross(ring[i], ring[(i + 1) % ring.len()], p) >= 0)
}

/// A ring's canonical form: the least of its rotations and of its reversal's, so the same
/// polygon written from another first vertex, or wound the other way, is the same ring. Two
/// lands are compared as the shapes they are, never as the text that states them.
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

/// Whether two closed rings are the same polygon. The sorted vertices settle it in every case
/// but a true match, which the canonical form then confirms.
fn same_ring(a: &[Point], b: &[Point]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let (mut x, mut y) = (a.to_vec(), b.to_vec());
    x.sort();
    y.sort();
    x == y && ring_key(a) == ring_key(b)
}

/// Whether the mask opening `a` covers the land `b`, both closed rings of absolute micrometres.
///
/// An opening that is the land's own ring covers it by identity, whatever shape that ring has.
/// Any other opening has to be convex and hold every vertex of the land: a convex set holds the
/// hull of the points it holds, so it then holds the whole land. A non-convex opening that is
/// not the land itself is reported rather than assumed covering, which is the direction that
/// never passes an uncovered pad. The inscribed chords of a circle shorten a round opening by at
/// most [`MAX_SAGITTA_NM`], so an expansion thinner than that reads as uncovered: a report that
/// is too careful, never one that is too kind.
fn covers(a: &[Point], b: &[Point]) -> bool {
    if same_ring(a, b) {
        return true;
    }
    match convex_ccw(a) {
        Some(ccw) => b.iter().all(|p| holds(&ccw, *p)),
        None => false,
    }
}

/// Whether the land `ring`, in absolute micrometres, holds a slot whole: both of its round ends,
/// of diameter `width_nm` about `ends` in nanometres. A convex ring holds the hull of the discs it
/// holds, and that hull is the slot; a disc is held where its centre lies inside every edge by at
/// least its radius, decided exactly in integers. A ring that is not convex is not trusted to
/// hold anything, which is the direction that never passes a slot breaking out of its land.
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

/// One primitive of an aperture macro: the polygon it covers, in micrometres about the macro
/// origin, and the parameters it was stated with, in nanometres and millidegrees about that same
/// origin before its own rotation turns it. The parameters are what [`convex_union`] proves a
/// union convex from — a bag of vertices cannot say which rectangle a circle rounds.
struct Drawn {
    outline: Vec<Point>,
    stated: Stated,
}

/// What a primitive states about itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stated {
    /// Primitive 1: the centre it is drawn about and its radius.
    Disc {
        centre: [i64; 2],
        radius: i64,
        turn_mdeg: i64,
    },
    /// Primitive 21: the centre it is drawn about and its full width and height.
    Bar {
        centre: [i64; 2],
        size: [i64; 2],
        turn_mdeg: i64,
    },
    /// Primitive 4: a vertex list, which states no construction a proof can read.
    Ring,
}

/// Prove that the union of these primitives is exactly its own convex hull, or say why it is not.
///
/// The one construction admitted is the rounded rectangle: `w` by `h` about the macro origin on
/// a corner radius `r`, under one shared rotation. That shape is the Minkowski sum of the
/// rectangle `w-2r` by `h-2r` with the disc of radius `r`, so it is convex, and it is exactly
/// the union of the two crossed centre rectangles `w-2r` by `h` and `w` by `h-2r` with the four
/// discs of radius `r` centred on that inner rectangle's corners. Every multi-primitive macro the
/// writer emits is this construction: the rounded land states all six pieces, and a turned oval
/// is the same at `r` half the narrow side, where one centre rectangle has no area and the four
/// corner discs fall together in pairs — a turned rectangle is a single primitive and never
/// arrives here at all.
///
/// Nothing is guessed. `r` is the discs' own radius and `w` and `h` follow from the discs' own
/// centres, after which every centre rectangle and every disc is *checked* against the
/// construction and every piece of it that has area has to be present. A union that is not this
/// one — two squares side by side, say — is refused, never hulled.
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
    // Centre rectangles alone are a cross unless they are all the one rectangle.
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
    // A corner disc of the rounded rectangle `w` by `h` sits at (±(w/2 - r), ±(h/2 - r)), so the
    // rectangle it rounds follows from the disc: w = 2|x| + 2r and h = 2|y| + 2r.
    let [x, y] = [discs[0][0].abs(), discs[0][1].abs()];
    let (w, h) = (2 * x + 2 * r, 2 * y + 2 * r);
    let corners: BTreeSet<[i64; 2]> = [[x, y], [-x, y], [-x, -y], [x, -y]].into_iter().collect();
    let stated: BTreeSet<[i64; 2]> = discs.iter().copied().collect();
    if stated != corners {
        return Err(format!(
            "corner circles at {stated:?} nm, not the {corners:?} nm of a {w} by {h} nm rounded rectangle"
        ));
    }
    // Every centre rectangle that has area has to be present, and no other one may be. A member
    // of the construction with no area is not written at all, here or by the writer: the
    // reduction dropped it before this proof ever saw it.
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

/// The copper of one aperture macro as a single polygon outline, exactly — never more.
///
/// A primitive of no area puts no copper down, so it is dropped first: that is exact, and it
/// keeps a degenerate member of a construction from standing in the way of the proof. A macro of
/// one remaining primitive is that primitive, a non-convex outline included. A macro of several
/// is the convex hull of their vertices only where [`convex_union`] proves the union is that
/// hull; any other union is refused with this macro's name and the reason, because hulling it
/// would state copper the delivery does not carry.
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

/// One arithmetic expression of a macro body or an `%ADD` argument, in the macro's own units.
/// `$k` is the k-th instantiation argument; `+`, `-`, `/` and `x` are the whole grammar, `x`
/// being the multiplication symbol because `*` ends a macro statement. A sign on a decimal is
/// part of the number, which is how an outline primitive writes a coordinate left of the macro
/// origin. A minus applied to anything else, and a parenthesis, are refused by name: the writer
/// emits neither, and guessing at one would move copper silently.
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
/// `term (('+' | '-') term)*`, left to right.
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
/// `factor (('x' | 'X' | '/') factor)*`, left to right, binding tighter than `+` and `-`.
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
/// A signed decimal number or a `$k` instantiation argument.
fn factor(text: &str, bytes: &[u8], at: &mut usize, args: &[f64]) -> Result<f64> {
    // A minus directly on a decimal is that decimal's sign; anywhere else it is refused below.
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

/// One macro primitive as the polygon it covers, in micrometres about the macro origin.
/// Implemented: 1 (circle), 4 (outline) and 21 (centre line). Every other code is refused by
/// its own number rather than guessed at.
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

/// One `%ADD` of an aperture macro: every primitive of the body evaluated against this
/// instantiation's arguments, reduced to one polygon about the flash point.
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

/// The aperture block of one artwork: the `%AM` macro definitions, then the `%ADD` definitions
/// that instantiate them, each reduced to the figure it puts on the copper. A macro opens with
/// `%AM<name>*`, carries one primitive statement per line and closes on a line that is just `%`.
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
            // The macro is drawn in the delivery's y-up frame: reflected into the board frame,
            // with its vertex order reversed so the ring keeps its turning sense.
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

/// One position record: `X…Y…D<op>*`, in micrometres of the board frame. The artwork states y
/// up, as every Gerber does and as KiCad's own does; the board frame runs y down.
fn position(line: &str, suffix: &str) -> Result<Point> {
    let (x, y) = body(line, "X", suffix)?
        .split_once('Y')
        .ok_or("invalid artwork position")?;
    point([integer(x)?, -integer(y)?])
}

/// The closed contour of one `G36` … `G37` region, in micrometres, without its repeated first
/// point. A contour is one `D02` move and then `D01` draws that return to where they started; a
/// contour that does not close, and an aperture flash between `G36` and `G37`, are each refused
/// by name.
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
        // A filled region takes no aperture at all: its own net attribute opens the record.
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
        // A macro aperture dragged along a track sweeps a shape no outline of this reader
        // states, so it is refused rather than measured as the aperture standing still.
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

/// One solder mask artwork: every opening it carries, as the point it was put at and the
/// absolute polygon it covers, in micrometres. A mask states no net and no `%TD`: an opening
/// belongs to whatever copper it exposes, which the comparison establishes rather than believes.
/// Bounded exactly as a copper artwork is — the same aperture macro limits through
/// [`apertures`], the same contour and region limits, the same record count — and every record
/// that is not an opening is refused by name rather than skipped.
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
        // A mask opening may be a filled region as much as a flash; it carries no net either way.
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

// CSV subset of the board profile. Quoted cells can contain commas and escaped quotes.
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
        // The list states y up and every turn reversed with it, as KiCad's position file does.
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

/// The orientation of a land in the board frame: the occurrence's turn with the land's own, and
/// the land's own reversed where the package is reflected onto the back face. Re-derived here
/// from the document; this reader never calls the writer's own code.
fn land_rotation(i: &crate::Instance, land_mdeg: i32) -> i32 {
    let total = if i.mirrored {
        i.rotation_mdeg - land_mdeg
    } else {
        i.rotation_mdeg + land_mdeg
    };
    total.rem_euclid(360_000)
}

/// The rounded rectangle `size` on corner `radius`, turned `rotation_mdeg`, as the very
/// primitives an aperture macro states it with: the two crossed centre rectangles and the four
/// corner circles. Sizes are nanometres, as the document holds them. A degenerate member — a
/// centre rectangle of no width, corners that fall together — is kept here and dropped by
/// [`reduce`], which is what a macro that never stated it reads back as.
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

/// The polygon a land covers about its own centre, in micrometres, turned `rotation_mdeg` in the
/// board frame. Sizes arrive in nanometres. A rectangle and a circle are exact; a stadium and a
/// rounded rectangle go through the same reduction an aperture macro of them goes through, so the
/// comparison is between the document's parameters and the file's, never between two different
/// approximations of one shape.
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
        // No aperture of this reader is an outlined standard land: an outlined pad is read from
        // the board polygon the document states for it, which arrives already turned.
        crate::Land::Polygon { outline } => {
            outline.iter().copied().map(point).collect::<Result<_>>()?
        }
    })
}

/// A file aperture states its land in micrometres; this is that same land in the nanometres the
/// shared reduction works in. The two units meet only here.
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

/// The polygon one aperture puts on the copper, in micrometres about the flash point. A standard
/// aperture is reduced here exactly as a macro is, so a round land and a macro of the same radius
/// read back as the same ring: the review compares two shapes, never two spellings of one shape.
fn figure_outline(figure: &Figure) -> Result<Vec<Point>> {
    match figure {
        Figure::Outline(points) => Ok(points.clone()),
        Figure::Standard(land) => land_outline(&as_nanometres(land), 0),
    }
}

/// The polygon a figure covers flashed at `at`, in absolute micrometres.
fn placed(figure: &Figure, at: Point) -> Result<Vec<Point>> {
    Ok(figure_outline(figure)?
        .into_iter()
        .map(|p| [at[0] + p[0], at[1] + p[1]])
        .collect())
}

/// The polygon a terminal's land has to be delivered as, in absolute micrometres about `at`.
/// `local` is an outlined land's real board polygon about its own flash point, in nanometres,
/// which the document states directly.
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

/// Whether the revision exposes this land at all. The layer set names the mask faces a pad takes;
/// *which* face an opening belongs on is settled by the copper it exposes, so the set is read here
/// only to tell a land the revision deliberately covers from one it means to expose. A set naming
/// no mask face at all is a covered land.
fn mask_opened(layers: &crate::LayerSet) -> bool {
    layers
        .mask
        .iter()
        .any(|name| matches!(name.as_str(), "F.Mask" | "B.Mask" | "*.Mask"))
}

/// Reconstruct terminal partitions from the delivered files. Require a plated annulus
/// on both sides at each drill. A single-sided flash cannot conduct through the board.
///
/// A macro aperture and a filled region take part as the polygons they reduce to, so copper
/// poured over a pad of another net reads as the short it is.
///
/// Both solder mask artworks are read the same way and compared against the copper they have to
/// open over: a land the revision exposes needs an opening on its own face, that opening has to
/// cover the land rather than merely meet it, and an opening that covers no land is reported too.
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
    // The terminal each delivered contact belongs to, named as its first contact is. A
    // terminal's contacts are joined inside its package, so a repeated ground or an exposed pad
    // is one node with the terminal's first pad, whatever copper the board adds between them.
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
            // Every package contact of the terminal is a land of its own, re-derived here from
            // the document: the first under the terminal's symbol pin, each further one under
            // its own package pad.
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
                // A slot is routed along the centre line the document places it on; only a
                // round hole is drilled at the land.
                if c.hole.routed() {
                    let slot = crate::contact_slot(i, c).ok_or("a slot outside the board frame")?;
                    let [a, b] = slot.ends;
                    let ends = if a <= b { [a, b] } else { [b, a] };
                    expected_slots.insert((ends, um(slot.width)?), pin.clone());
                } else if c.hole.drill() > 0 {
                    // A round hole is drilled at its own centre, which a drill offset moves off
                    // the land.
                    let centre =
                        crate::contact_hole_at(i, c).ok_or("a hole outside the board frame")?;
                    expected.insert(point(centre)?, um(c.hole.drill())?);
                }
                let land = &c.land;
                // An outlined land is delivered as its own board polygon about the flash point,
                // which the document states directly; nothing of the writer is consulted for it.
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
    // A slot conducts through the board where its land surrounds it on both faces: the pin's
    // flash on each face has to hold both round ends of the slot whole.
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
    // The package joins a terminal's further contacts to its first: each flash of a repeated
    // ground or an exposed pad is one node with the first flash of the terminal it belongs to.
    // Flashes of one contact are still joined only by the copper and holes read above.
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
    // A filled region declares a net it cannot prove. Where it reaches a terminal group the two
    // names have to agree, and where it reaches none it founds a group of its own so that its
    // copper is still accounted for. It is never counted as a net's connection.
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
    // The solder mask, against the copper it has to open over. Every delivered land is a land
    // the comparison above already proved equal to the one the revision states, so measuring the
    // mask against the delivered flash measures it against the revision.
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
            // An opening that holds the land's centre is there and too small; none at all is a
            // land the mask never opened over, or opened over on the other face only.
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

/// The bounds a delivered XML document is read under. Defaults: 4 MiB of input, 32 nested
/// elements, 65 536 elements and 4 096 bytes in one attribute value. A doctype declaration and an
/// external DTD are refused outright, at any size, and so is any entity the five XML predefines do
/// not define.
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

/// One element of the bounded document: its local name, its attributes and the elements inside
/// it. There is no parent link: every reader here descends from a known element — the document,
/// a step, a layer feature — and none of them ever walks back up, so storing one would be a
/// second edge to keep correct for no reader's benefit.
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

/// The IPC-2581 namespace the delivery must declare.
pub const IPC2581_NAMESPACE: &str = "http://webstds.ipc.org/2581";

/// Rust strings already guarantee UTF-8 scalar values. XML 1.0 further
/// excludes most C0 controls and the two noncharacters U+FFFE and U+FFFF.
fn xml_chars(text: &str) -> Result<()> {
    if let Some(c) = text.chars().find(|&c| {
        (c < ' ' && !matches!(c, '\t' | '\n' | '\r')) || matches!(c, '\u{fffe}' | '\u{ffff}')
    }) {
        return Err(format!("invalid XML character U+{:04X}", c as u32));
    }
    Ok(())
}

/// A bounded pull over the document, driven by `quick-xml`. There is no DTD support and no
/// external resolution: a doctype is refused outright rather than honoured. Character references
/// and the five predefined entities resolve; any other named entity is an error that names it.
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
    // A mismatched close is an error, never silence; an empty element stays one event; a lone
    // `&` is ill-formed rather than literal text.
    config.check_end_names = true;
    config.allow_unmatched_ends = false;
    config.expand_empty_elements = false;
    config.allow_dangling_amp = false;

    let mut nodes: Vec<Node> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    loop {
        match reader.read_event().map_err(refusal)? {
            Event::Eof => break,
            // A DTD is a declaration this reader has no business honouring, whatever it says.
            Event::DocType(_) => return Err("doctype declaration or DTD refused".into()),
            Event::CData(_) => return Err("markup declaration refused".into()),
            // Text is not read, but a reference inside it is still resolved, so an unknown
            // entity is refused by name rather than passing as an empty string.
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
                // `check_end_names` already proved this closes the open element.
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

/// Record one opened element, counting it against the element bound and reading its attributes.
/// Returns its index in the walked list.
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
    // The one edge the tree keeps: the enclosing element gains this one as a child.
    if let Some(p) = parent {
        nodes[p].children.push(index);
    }
    Ok(index)
}

/// The attributes of one element, keyed by the name as written so that `xmlns` and `xmlns:ipc`
/// stay distinguishable. Each raw value is measured against the bound before it is unescaped.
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

/// One reference in text: a character reference or one of the five XML predefines. Anything else
/// is refused by name, because a silently empty expansion would read as missing data.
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

/// A `quick-xml` failure in this reader's own words, keeping the wording each refusal already had.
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

/// Every element of `nodes` with this local name.
fn named<'a>(nodes: &'a [Node], name: &'static str) -> impl Iterator<Item = &'a Node> + 'a {
    nodes.iter().filter(move |n| n.name == name)
}

/// What an independent reader reconstructs from an IPC-2581C delivery. `groups` is built from
/// the copper geometry alone; `nets` is what the file claims. Comparing the two is the only way
/// to show that a broken path with unchanged net attributes is in fact broken.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Readback {
    /// Every drilled feature, including the named ends of its actual span.
    pub drills: Vec<(Point, Hole, bool, String, String)>,
    pub placements: Vec<(String, Point, i32, Side)>,
    /// Component holes: where, the hole itself, and whether it is plated.
    pub holes: Vec<(Point, Hole, bool)>,
    pub vias: Vec<(Point, Hole)>,
    /// Connected groups of component pins, reconstructed from the copper.
    pub groups: Vec<BTreeSet<String>>,
    /// The pin sets the file assigns to each net name, counted once per pin per net.
    pub nets: BTreeMap<String, BTreeSet<String>>,
    /// Every delivered pad: its pin, its centre and the copper layer it stands on.
    pub pads: Vec<(String, Point, usize)>,
    /// The orientation every delivered pad **states**, in thousandths of a degree, beside the pin
    /// it names. Read and kept rather than believed: [`blocks_release`] compares it against the
    /// orientation re-derived from the document, which is the only way a stated angle can be
    /// shown wrong. A pad that states no `rotation` reads back as zero, which is what a reader
    /// that cannot find one has to assume.
    pub pad_rotations: Vec<(String, i32)>,
    /// Every delivered `SlotCavity`: the pin it names, its centre, its oval's width and height
    /// and the rotation it states, in thousandths of a degree. Its hole is in `holes` as well.
    pub slots: Vec<(String, Point, Point, i32)>,
}

/// Independently reconstruct IPC-2581C physical spans, including dielectric
/// sublayers. A matching layer count alone cannot establish a matching stack.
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

/// An exact decimal in millimetres from the delivery, in nanometres.
fn xml_nm(value: &str) -> Result<i64> {
    crate::exact_nm(value)
}

/// Read a delivered IPC-2581 revision C document, independently of the exporter.
///
/// It reads the schema's own constructs and nothing else: each `CONDUCTOR` layer in the order
/// the stackup's `sequence` gives it (document order where the stackup states none), each
/// `DRILL` layer's `Span`, a `Component`'s `Xform` and `Location`, a `Pad`'s `Xform`, `Location`,
/// primitive and `PinRef`, a `Line` with its `LineDesc`, a `Contour`, a `Hole` and a
/// `SlotCavity`. A dictionary reference (`StandardPrimitiveRef`, `UserPrimitiveRef`,
/// `LineDescRef`) is refused by name rather than guessed at.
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
    // The turn an `Xform` child states, zero where there is none, and its mirror.
    let xform = |n: &Node| -> Result<(i32, bool)> {
        match child(n, "Xform").map(|c| &nodes[c]) {
            None => Ok((0, false)),
            Some(x) => Ok((
                x.attr("rotation").map(mdeg).transpose()?.unwrap_or(0),
                x.attr("mirror") == Some("true"),
            )),
        }
    };

    // The copper stack: conductor layers by the stackup's sequence.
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
    // Each drill layer and the copper span its `Span` names; the whole stack where it names none.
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

    // Copper, layer by layer, as geometry. The net attribute is recorded beside it, never used
    // to join two pieces. Every hole's centre line joins the copper it passes through.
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
                        // The schema's SlotCavity: a Location, an optional Xform and one feature,
                        // which this reader takes as an Oval. Its long axis, turned by the stated
                        // rotation in the document's own frame, is the centre line the plated
                        // barrel runs along.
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
                        // The orientation the pad's Xform states, in the document's own frame,
                        // where it and the position are both reversed. It turns the primitive's
                        // own extent below, and it is kept beside the pad so that
                        // [`blocks_release`] can compare it against the document.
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
                                // An outline is stated already turned: it has no angle of its own.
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

/// The vertices of a `Contour`'s `Polygon`, offset by `at`, without the repeated closing vertex.
/// Only straight steps are read; a curved one is refused rather than flattened by a guess.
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

/// The copper of one pad primitive at `at`, turned `turn` thousandths of a degree in the
/// document's frame. Never more copper than the primitive states: a rounded corner is its
/// inscribed chords.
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

/// A board angle in the IPC-2581 delivery's own frame. That frame reverses y, and reversing an
/// axis reverses every turn. Re-derived here; this reader never calls the writer's own code.
fn ipc2581_turn(board_mdeg: i32) -> i32 {
    board_mdeg.checked_neg().unwrap_or(0).rem_euclid(360_000)
}

/// The `rotation` a placement takes in that frame beside its `mirror`. IPC-2581C turns a shape
/// counter-clockwise and then mirrors it by setting x to −x (section 3.3, "2) apply rotation;
/// 3) mirror image", and Figure 3); the crate reflects y and then turns by θ. In the reversed
/// frame an unmirrored part is a turn of −θ, and a mirrored one is a turn of θ + 180° then the x
/// mirror, since Mx·R(θ + 180°) = R(−θ)·My.
fn ipc2581_placement(i: &crate::Instance) -> i32 {
    if i.mirrored {
        (i.rotation_mdeg + 180_000).rem_euclid(360_000)
    } else {
        ipc2581_turn(i.rotation_mdeg)
    }
}

/// One reason a delivery may not be published. Editing the document stays available: a blocked
/// release is a list of reasons, never an error that aborts the source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blocking {
    pub reason: String,
    pub objects: Vec<String>,
}

/// Why this readback may not be published against `doc`. A mirrored bottom placement, a missing
/// review and a changed source are each a distinct reason, and so is copper that does not carry
/// the continuity the file claims.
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

/// What the delivery states wrong about where and how each part, land and slot sits: a placement
/// on the other face or turned the wrong way, a land moved or turned, and every slot, which
/// IPC-D-356A cannot state. The checks of [`blocks_release`] that need neither a recorded review
/// nor routed copper, so a board is held back by them from its first delivery.
pub fn blocks_placement(readback: &Readback, doc: &Document) -> Vec<Blocking> {
    review(readback, doc, false, true)
}

/// The geometry checks, then with `connectivity` the declared nets and the copper continuity.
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
    // The turn each placement states, against the one its board pose takes in the delivery's
    // reversed frame. A wrong turn keeps every pad centre the file states and still tells an
    // assembler to put the package down the wrong way round.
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
    // Transformed pad centres, in one frame. A reflection about an unchanged origin keeps every
    // summary and still moves the copper.
    let mut expected_pads = BTreeMap::new();
    // And the orientation each land actually has on the board, re-derived here from the
    // document's own placement and land angles. A delivery that states a land's angle inside its
    // own footprint keeps every position, every face and every net name intact, so this is the
    // only comparison that can show the stated angle wrong.
    let mut expected_turn = BTreeMap::new();
    // Every package contact is a pad the delivery has to carry: the first under the terminal's
    // symbol pin, each further one, a repeated ground or an exposed pad, under its own package
    // pad. `package` names the terminal each contact belongs to, by its first contact's name.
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
    // Slots. IPC-D-356A cannot state one, so a board with a slot is not released, by pad; and the
    // slot the IPC-2581 delivery states has to be the slot the document places.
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
        // An oval taller than it is wide is the same slot a quarter turn round, and an axis
        // half a turn round is the same axis.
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
        // Declared nets against the accepted revision.
        let mut intended: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for net in d.nets.values() {
            for pin in &net.pins {
                if let (Some(i), Some(s)) = (d.instances.get(&pin.instance), d.select(*pin)) {
                    let named = intended.entry(net.name.clone()).or_default();
                    named.insert(format!("{}.{}", i.label, s.symbol_pin));
                    // A terminal's further contacts carry its net under their own pads.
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
        // An unconnected contact is not a net: it is left out of both comparisons.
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
        // Physical continuity. Net assignments alone cannot prove it: the islands come from copper.
        let declared: BTreeSet<BTreeSet<String>> = delivered.values().cloned().collect();
        // The package joins a terminal's contacts: copper islands that hold contacts of one terminal
        // are one group, as a repeated ground and its exposed pad are one node inside the part. The
        // islands themselves still come from the copper alone. Merged groups never share a terminal,
        // so each island joins every group it shares one with and the result is the closure.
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
