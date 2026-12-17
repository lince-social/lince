//! Areas of influence the user draws (`01` §3.3, `01b` R44–R47).
//!
//! An Area is an ordinary element of the canvas: its box is the Stage's, so it is selected,
//! moved, resized and deleted like any other, and saved with the workspace. What makes it an Area
//! is its [`Spec`] — the drawn outline, the reach, the force and its target, sorting, the size
//! multiplier, immunity, the depth and the Records its force moves. The Program keeps one
//! [`Entry`] per Area in [`Areas`] (a World extension), declares what the physics thread needs of
//! it and saves it; the components here show and change it:
//!
//! - [`view`]: the Area on the canvas — its outline, the label of its effects, the force arrows,
//!   the reach preview and the behaviour summary, and the target's handle while it is dragged;
//! - [`page`]: the Areas tab of the edit panel.
//!
//! Drawing a new Area with the pointer is the Program's (`crates/interface/src/area_draw.rs`): it
//! takes the tool in hand from [`Areas::tool`] and asks for the Area like the page does.
//!
//! Nothing here knows a canvas position: a new Area is asked for as an offset from the view's
//! centre ([`Host::create`]), and an Area's parts are laid out inside its own box.

pub mod changes;
pub mod creation;
mod game;
pub mod navigation;
pub mod page;
pub mod view;

use lince_content::reactive::{RtExt, Signal};
use lince_content::vocab::{AreaId, GraphLayout, Immunity, ItemId, RecordSet};
use lince_content::world::{ShellEvent, World};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// Areas per canvas (`01` §3.3).
pub const MAX_AREAS: usize = 256;
/// Points of a drawn outline.
pub const MAX_POINTS: usize = 128;
/// The longest Area name.
pub const MAX_NAME: usize = 80;
/// A box side, in workspace units.
pub const SIDE: std::ops::RangeInclusive<f32> = 1.0..=100_000.0;
/// The reach radius beyond the boundary.
pub const RADIUS: std::ops::RangeInclusive<f32> = 0.0..=100_000.0;
/// The depth behind the Area's plane.
pub const DEPTH: std::ops::RangeInclusive<f32> = 1.0..=100_000.0;
/// A force's or the sorting's strength.
pub const STRENGTH: std::ops::RangeInclusive<f32> = 0.0..=1_000_000.0;
/// The size multiplier (R46).
pub const SCALE: std::ops::RangeInclusive<f32> = 0.05..=20.0;
/// The side of an Area made from the panel without drawing (the old "Add square" / "Add circle":
/// 320 × 320).
pub const NEW_SIDE: f32 = 320.0;
/// A drawn box smaller than this on either side, in screen px, is a slip of the hand: nothing is made.
pub const MIN_DRAWN_PX: f32 = 8.0;
/// The strength a force starts with when it is turned on.
pub const NEW_STRENGTH: f32 = 800.0;
/// The name an Area has until the user names it.
pub const UNNAMED: &str = "Area of influence";
/// What the "Selected objects" controls say with no object selected (Workspace stage 021).
pub const SELECT_OBJECTS: &str =
    "Select objects on the canvas first. The Area stays chosen in the list above.";
/// What "Target follows: Selected object" says with no object selected.
pub const SELECT_ANCHOR: &str = "Select the object the target follows on the canvas first.";
/// What it says when a list would grow past [`MAX_OBJECTS`].
pub const TOO_MANY_OBJECTS: &str = "Not saved. An Area names at most 256 objects in each list.";

/// A fresh item id while the Stage has granted Content none (the Program's drawing layer).
pub use lince_controls::screen::next_item as spare_item;

/// What the user draws an Area with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    Square,
    Circle,
    Drawn,
}

impl Tool {
    pub const ALL: [Tool; 3] = [Tool::Square, Tool::Circle, Tool::Drawn];

    pub fn label(self) -> &'static str {
        match self {
            Tool::Square => "Square",
            Tool::Circle => "Circle",
            Tool::Drawn => "Drawn",
        }
    }
}

/// An Area's drawn outline inside its box.
#[derive(Clone, Debug, PartialEq)]
pub enum Outline {
    /// The box itself.
    Square,
    /// The ellipse inscribed in the box.
    Circle,
    /// A closed outline of 3 to [`MAX_POINTS`] points that does not cross itself, each a fraction
    /// of the box from its centre (−0.5 to 0.5 on both axes), so it is resized with the box.
    Drawn(Arc<[[f32; 2]]>),
}

impl Outline {
    pub fn tool(&self) -> Tool {
        match self {
            Outline::Square => Tool::Square,
            Outline::Circle => Tool::Circle,
            Outline::Drawn(_) => Tool::Drawn,
        }
    }

    /// The outline as a closed line in a box of `size`, from the box's top-left corner: the
    /// first point is not repeated at the end. A circle is 64 segments.
    pub fn points(&self, size: [f32; 2]) -> Vec<[f32; 2]> {
        let at = |p: [f32; 2]| [(p[0] + 0.5) * size[0], (p[1] + 0.5) * size[1]];
        match self {
            Outline::Square => vec![
                [0.0, 0.0],
                [size[0], 0.0],
                [size[0], size[1]],
                [0.0, size[1]],
            ],
            Outline::Circle => (0..64)
                .map(|k| {
                    let a = k as f32 * std::f32::consts::TAU / 64.0;
                    at([0.5 * a.cos(), 0.5 * a.sin()])
                })
                .collect(),
            Outline::Drawn(points) => points.iter().map(|p| at(*p)).collect(),
        }
    }
}

/// Where an Area's force and sorting act (R45). Entry, size and immunity always use the outline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reach {
    Unlimited,
    /// A square around the Area, each side moved out by the radius.
    Square(f32),
    /// The outline grown by the radius.
    Shape(f32),
}

impl Reach {
    pub fn radius(self) -> f32 {
        match self {
            Reach::Unlimited => 0.0,
            Reach::Square(r) | Reach::Shape(r) => r,
        }
    }

    /// The reach preview's line (the selected Area's).
    pub fn label(self) -> String {
        match self {
            Reach::Unlimited => "Force range · Unlimited".to_string(),
            Reach::Square(r) => format!("Force range · Square, {} beyond the Area", number(r)),
            Reach::Shape(r) => format!("Force range · Follows the shape, {} beyond it", number(r)),
        }
    }
}

/// An Area's attraction or repulsion (R45). A strength of zero is no force: `Spec::pull` is
/// `None` then.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pull {
    pub repel: bool,
    /// The Newtonian law; else the simple one.
    pub newtonian: bool,
    pub strength: f32,
}

/// An Area's sorting (R46).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sorting {
    pub vertical: bool,
    pub reversed: bool,
    pub strength: f32,
}

/// The immunity modes in the order the panel offers them, with their names.
pub const IMMUNITIES: [(Immunity, &str); 6] = [
    (Immunity::None, "Off"),
    (Immunity::Isolation, "Isolation"),
    (Immunity::External, "External"),
    (Immunity::Internal, "Internal"),
    (Immunity::Containment, "Containment"),
    (Immunity::All, "All"),
];

pub fn immunity_name(i: Immunity) -> &'static str {
    IMMUNITIES
        .iter()
        .find(|(m, _)| *m == i)
        .map_or("Off", |(_, n)| n)
}

/// Elements an Area may name as its members, and as immune to it (each list).
pub const MAX_OBJECTS: usize = 256;

/// What an Area's force target follows (Workspace stage 021): its point, plus the binding's
/// offset, is the target while the Area is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    /// The pointer, while it is over the canvas that shows the Area.
    Cursor,
    /// The centre of the camera of that canvas.
    Camera,
    /// The centre of another element of the Area's workspace.
    Item(ItemId),
}

/// A force target bound to an anchor, `offset` workspace units from the anchor's point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Binding {
    pub anchor: Anchor,
    pub offset: [f32; 2],
}

/// The choices of the "Target follows" dropdown, in its order.
pub const FOLLOWS: [&str; 4] = ["Nothing", "Cursor", "Camera", "Selected object"];

/// One Area as the user set it.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub name: Arc<str>,
    pub outline: Outline,
    pub reach: Reach,
    /// In the 3D view, how far behind its plane the Area acts. `None`: its smaller side.
    pub depth: Option<f32>,
    /// Off: kept and drawn, doing nothing.
    pub enabled: bool,
    pub pull: Option<Pull>,
    /// The force's target as an offset from the Area's centre, in workspace units. `None`: the
    /// centre.
    pub target: Option<[f32; 2]>,
    pub navigation: lince_content::vocab::AreaNavigation,
    pub sort: Option<Sorting>,
    pub scale: f32,
    pub immunity: Immunity,
    /// Older files only shielded Area effects. New Isolation also fences UI delivery.
    pub isolate_ui: bool,
    /// The Protein query of the Records the force moves (R44). Empty: no filter — the force
    /// moves nothing, while sorting, the size multiplier and immunity take every item.
    pub filter: Arc<str>,
    /// What a matching Record's quantity, Assertions and people become when one of its Sands
    /// crosses the outline (R40–R43; [`changes`]).
    pub changes: changes::Changes,
    /// Off: the Record changes are kept and do nothing.
    pub changes_on: bool,
    /// What a new Record made inside the Area starts with ([`creation`]).
    pub creation: creation::Defaults,
    /// The Area's background: straight-alpha sRGB, its alpha the opacity; the outline takes the
    /// colour opaque. `None`: the theme's accent, lightly.
    pub background: Option<[u8; 4]>,
    /// A hole to the workspace before this one: that workspace's background and items show
    /// through the Area ([`hole_part`]; stage DR-110). Only while the Area is on.
    pub hole: bool,
    /// The graph layout of the matching Sands within reach and the links between them (the old
    /// "Graph layout" section): `None` while off.
    pub graph: Option<GraphLayout>,
    /// What the force's target follows (Workspace stage 021): `None`, it stays at
    /// [`Spec::target`]. An anchor that cannot be found leaves the target where it last was.
    pub binding: Option<Binding>,
    /// Elements added to the Area (Workspace stage 021): its effects take them whatever its filter
    /// says, with or without a Record. At most [`MAX_OBJECTS`].
    pub members: Arc<[ItemId]>,
    /// Elements immune to the Area (Workspace stage 021): it never affects them, whatever its
    /// filter or its members say. At most [`MAX_OBJECTS`].
    pub immune: Arc<[ItemId]>,
}

/// The ranges of a graph layout's five settings (the old `graph_layout::Settings::valid`).
pub const CENTRE_PULL: std::ops::RangeInclusive<f64> = 0.0..=100.0;
pub const REPULSION: std::ops::RangeInclusive<f64> = 0.0..=100_000.0;
pub const LINK_SPACING: std::ops::RangeInclusive<f64> = 0.0..=10_000.0;
pub const CLEARANCE: std::ops::RangeInclusive<f64> = 0.0..=10_000.0;
pub const COOLING: std::ops::RangeInclusive<f64> = 0.1..=10.0;

/// Whether every setting of graph layout `g` is in its range.
pub fn graph_ok(g: &GraphLayout) -> bool {
    let ok = |v: f64, r: &std::ops::RangeInclusive<f64>| v.is_finite() && r.contains(&v);
    ok(g.centre_pull, &CENTRE_PULL)
        && ok(g.repulsion, &REPULSION)
        && ok(g.link_spacing, &LINK_SPACING)
        && ok(g.clearance, &CLEARANCE)
        && ok(g.cooling, &COOLING)
}

impl Spec {
    fn blocks_ui_events(&self) -> bool {
        self.enabled && self.immunity == Immunity::Isolation && self.isolate_ui
    }
    pub fn new(outline: Outline) -> Spec {
        Spec {
            name: Arc::from(UNNAMED),
            outline,
            reach: Reach::Unlimited,
            depth: None,
            enabled: true,
            pull: None,
            target: None,
            navigation: Default::default(),
            sort: None,
            scale: 1.0,
            immunity: Immunity::None,
            isolate_ui: false,
            filter: Arc::from(""),
            changes: changes::Changes::default(),
            changes_on: true,
            creation: creation::Defaults::default(),
            background: None,
            hole: false,
            graph: None,
            binding: None,
            members: Arc::from(Vec::<ItemId>::new()),
            immune: Arc::from(Vec::<ItemId>::new()),
        }
    }

    /// The selected objects' standing in the Area: how many are members and how many immune, in
    /// words ("Selected objects" status; Workspace stage 021).
    pub fn objects(&self) -> String {
        match (self.members.len(), self.immune.len()) {
            (0, 0) => {
                "No objects added. The filter alone chooses what the Area affects.".to_string()
            }
            (m, i) => format!(
                "{m} {} added · {i} immune",
                if m == 1 { "object" } else { "objects" }
            ),
        }
    }

    /// What the force's target follows, in words ("Target follows" status).
    pub fn follows(&self) -> String {
        let Some(b) = self.binding else {
            return "Target follows nothing: it stays where it is set.".to_string();
        };
        let what = match b.anchor {
            Anchor::Cursor => "the cursor",
            Anchor::Camera => "the camera",
            Anchor::Item(_) => "an object",
        };
        format!(
            "Target follows {what}, offset {}, {}",
            number(b.offset[0]),
            number(b.offset[1])
        )
    }

    /// The label of the Area's effects, as it shows on the canvas beside its name: the force,
    /// then sorting, immunity and the size multiplier when it has them.
    pub fn effects(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        parts.push(match self.pull {
            None => "No force".to_string(),
            Some(p) => format!(
                "{} {}{}",
                if p.repel { "Repel" } else { "Attract" },
                number(p.strength),
                if p.newtonian { " · Newtonian" } else { "" }
            ),
        });
        if self.navigation.destination.is_some() {
            parts.push("Portal".to_string());
        }
        if self.navigation.linear.is_some()
            || self.navigation.angular.is_some()
            || self.navigation.rotation.is_some()
        {
            parts.push("Player motion".to_string());
        }
        if let Some(s) = self.sort {
            parts.push(format!("Sorting {}", sort_arrow(s)));
        }
        if self.immunity != Immunity::None {
            let name = if self.immunity == Immunity::Isolation && !self.isolate_ui {
                "Isolation (effects only)"
            } else {
                immunity_name(self.immunity)
            };
            parts.push(format!("Immunity: {name}"));
        }
        if (self.scale - 1.0).abs() > 1e-4 {
            parts.push(format!("Size ×{}", number(self.scale)));
        }
        if !self.enabled {
            parts.push("Off".to_string());
        }
        parts.join(" · ")
    }

    /// Why the force moves nothing, if it does not (the panel's line under the force controls).
    pub fn force_note(&self) -> &'static str {
        match (self.enabled, self.pull, self.filter.trim().is_empty()) {
            (false, _, _) => "The Area is off. Turn it on to apply its force.",
            (true, None, _) => {
                "Force is off. Raise the strength and choose a filter to move Sands."
            }
            (true, Some(_), true) => "Choose a filter below. No Sands are affected yet.",
            (true, Some(_), false) => {
                "Attracts or repels matching Sands within reach while workspace physics is on. Zero strength turns the force off."
            }
        }
    }

    /// Whether every number is in its range and the outline is one the physics accepts.
    pub fn valid(&self) -> bool {
        let finite = |v: f32, r: &std::ops::RangeInclusive<f32>| v.is_finite() && r.contains(&v);
        let name = self.name.trim();
        !name.is_empty()
            && name.chars().count() <= MAX_NAME
            && finite(self.reach.radius(), &RADIUS)
            && self.depth.is_none_or(|d| finite(d, &DEPTH))
            && self
                .pull
                .is_none_or(|p| finite(p.strength, &STRENGTH) && p.strength > 0.0)
            && self
                .target
                .is_none_or(|t| t.iter().all(|v| v.is_finite() && v.abs() <= *SIDE.end()))
            && self.sort.is_none_or(|s| finite(s.strength, &STRENGTH))
            && finite(self.scale, &SCALE)
            && self.changes.valid()
            && self.creation.valid()
            && self.graph.as_ref().is_none_or(graph_ok)
            && self.binding.is_none_or(|b| {
                b.offset
                    .iter()
                    .all(|v| v.is_finite() && v.abs() <= *SIDE.end())
            })
            && self.members.len() <= MAX_OBJECTS
            && self.immune.len() <= MAX_OBJECTS
            && match &self.outline {
                Outline::Square | Outline::Circle => true,
                Outline::Drawn(points) => outline_ok(points),
            }
    }
}

/// The arrow of a sorting direction.
pub fn sort_arrow(s: Sorting) -> &'static str {
    match (s.vertical, s.reversed) {
        (false, false) => "→",
        (false, true) => "←",
        (true, false) => "↓",
        (true, true) => "↑",
    }
}

/// A number as the labels and fields show it: no trailing zeros, at most two decimals.
pub fn number(v: f32) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

/// A number typed in a field, in `range`.
pub fn parse(text: &str, range: &std::ops::RangeInclusive<f32>) -> Option<f32> {
    text.trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite() && range.contains(v))
}

fn cross(o: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

/// Whether segments ab and cd cross or touch.
fn segments_meet(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]) -> bool {
    let (d1, d2, d3, d4) = (
        cross(c, d, a),
        cross(c, d, b),
        cross(a, b, c),
        cross(a, b, d),
    );
    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
    {
        return true;
    }
    let on = |p: [f32; 2], q: [f32; 2], r: [f32; 2]| {
        r[0] >= p[0].min(q[0])
            && r[0] <= p[0].max(q[0])
            && r[1] >= p[1].min(q[1])
            && r[1] <= p[1].max(q[1])
    };
    (d1 == 0.0 && on(c, d, a))
        || (d2 == 0.0 && on(c, d, b))
        || (d3 == 0.0 && on(a, b, c))
        || (d4 == 0.0 && on(a, b, d))
}

/// Whether a closed outline is one an Area may have: 3 to [`MAX_POINTS`] finite points, some
/// area, and no two sides that cross or touch (neighbours share their corner only).
pub fn outline_ok(points: &[[f32; 2]]) -> bool {
    let n = points.len();
    if !(3..=MAX_POINTS).contains(&n)
        || points
            .iter()
            .any(|p| !p[0].is_finite() || !p[1].is_finite())
    {
        return false;
    }
    let twice_area: f32 = (0..n)
        .map(|i| points[i][0] * points[(i + 1) % n][1] - points[(i + 1) % n][0] * points[i][1])
        .sum();
    if twice_area.abs() < 1e-6 {
        return false;
    }
    for i in 0..n {
        for j in i + 1..n {
            if j == i + 1 || (i == 0 && j == n - 1) {
                continue;
            }
            if segments_meet(
                points[i],
                points[(i + 1) % n],
                points[j],
                points[(j + 1) % n],
            ) {
                return false;
            }
        }
    }
    true
}

/// Adds a sample to a freehand line being drawn: skipped when it is nearer than `min` to the
/// last one; when the line is full every other point is dropped, so a long stroke keeps its
/// whole course at half the detail (never more than [`MAX_POINTS`] points).
pub fn sample(points: &mut Vec<[f32; 2]>, p: [f32; 2], min: f32) {
    if points
        .last()
        .is_some_and(|l| (l[0] - p[0]).hypot(l[1] - p[1]) < min)
    {
        return;
    }
    if points.len() >= MAX_POINTS {
        let last = points[points.len() - 1];
        let mut kept: Vec<[f32; 2]> = points.iter().step_by(2).copied().collect();
        if kept.last() != Some(&last) {
            kept.push(last);
        }
        *points = kept;
    }
    points.push(p);
}

/// A freehand line as an Area: its bounding box (centre and size, in the line's own units) and
/// the outline inside it. `None` when the box is thinner than `min_side` or the line crosses
/// itself.
pub fn drawn(points: &[[f32; 2]], min_side: f32) -> Option<([f32; 2], [f32; 2], Outline)> {
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for p in points {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let size = [hi[0] - lo[0], hi[1] - lo[1]];
    if points.len() < 3 || !size.iter().all(|s| s.is_finite() && *s >= min_side) {
        return None;
    }
    let centre = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];
    let fractions: Vec<[f32; 2]> = points
        .iter()
        .map(|p| [(p[0] - centre[0]) / size[0], (p[1] - centre[1]) / size[1]])
        .collect();
    outline_ok(&fractions).then(|| (centre, size, Outline::Drawn(fractions.into())))
}

/// A Square or a Circle dragged from `start` to `end`: its centre and its side. Both sides are
/// the longer of the drag's two, so the shape is regular and one corner stays at `start`.
pub fn regular(start: [f32; 2], end: [f32; 2]) -> ([f32; 2], f32) {
    let d = [end[0] - start[0], end[1] - start[1]];
    let side = d[0].abs().max(d[1].abs());
    let sign = |v: f32| if v < 0.0 { -1.0 } else { 1.0 };
    (
        [
            start[0] + sign(d[0]) * side * 0.5,
            start[1] + sign(d[1]) * side * 0.5,
        ],
        side,
    )
}

/// Cells a side of the grid a drawn outline's opening is searched on.
const HOLE_GRID: usize = 16;

/// Whether point `p` is inside the closed outline `points` (the even–odd rule).
fn inside_outline(points: &[[f32; 2]], p: [f32; 2]) -> bool {
    let n = points.len();
    let mut within = false;
    for i in 0..n {
        let (a, b) = (points[i], points[(i + 1) % n]);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < a[0] + (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1])
        {
            within = !within;
        }
    }
    within
}

/// The part of an Area's box that its hole opens (stage DR-110), as x, y, w, h in fractions of
/// the box. The Stage shows a hole in an upright rectangle, so this is the box itself for a
/// Square, the square inscribed in the ellipse for a Circle, and for a drawn outline the
/// largest rectangle of a 16 × 16 grid over the box whose cells lie inside the outline (a cell
/// does when its four corners and its centre do). `None`: a drawn outline too thin for a cell.
pub fn hole_part(outline: &Outline) -> Option<[f32; 4]> {
    const N: usize = HOLE_GRID;
    match outline {
        Outline::Square => Some([0.0, 0.0, 1.0, 1.0]),
        Outline::Circle => {
            let side = std::f32::consts::FRAC_1_SQRT_2;
            Some([(1.0 - side) * 0.5, (1.0 - side) * 0.5, side, side])
        }
        Outline::Drawn(points) => {
            let at = |k: usize| k as f32 / N as f32 - 0.5;
            let half = 0.5 / N as f32;
            let mut corner = [[false; N + 1]; N + 1];
            for (j, row) in corner.iter_mut().enumerate() {
                for (i, c) in row.iter_mut().enumerate() {
                    *c = inside_outline(points, [at(i), at(j)]);
                }
            }
            let mut above = [0usize; N];
            let mut best = (0usize, 0usize, 0usize, 0usize, 0usize);
            for j in 0..N {
                for i in 0..N {
                    let open = corner[j][i]
                        && corner[j][i + 1]
                        && corner[j + 1][i]
                        && corner[j + 1][i + 1]
                        && inside_outline(points, [at(i) + half, at(j) + half]);
                    above[i] = if open { above[i] + 1 } else { 0 };
                }
                for i in 0..N {
                    let mut h = above[i];
                    let mut k = i;
                    while k < N && h > 0 {
                        h = h.min(above[k]);
                        if h == 0 {
                            break;
                        }
                        let w = k - i + 1;
                        if w * h > best.0 {
                            best = (w * h, i, j + 1 - h, w, h);
                        }
                        k += 1;
                    }
                }
            }
            let f = |cells: usize| cells as f32 / N as f32;
            (best.0 > 0).then(|| [f(best.1), f(best.2), f(best.3), f(best.4)])
        }
    }
}

/// One Area the Program declared.
#[derive(Clone, Debug)]
pub struct Entry {
    pub item: ItemId,
    /// The Stage workspace it is in.
    pub workspace: u8,
    pub spec: Signal<Spec>,
    /// What the Program says of it: how many Records its filter matches, or why none.
    pub status: Signal<Arc<str>>,
    /// The exact authorized key set used for this Area's existing selector.
    /// A missing set is distinct from a query with no matches.
    pub selector: Signal<Option<Arc<RecordSet>>>,
    /// Preview scope never changes the existing Area effects or grants.
    pub preview: Signal<PreviewScope>,
    /// Where its Record changes stand: enabled, or the reason they are inactive
    /// ([`changes::follow`]).
    pub standing: Signal<changes::Standing>,
    /// The fields of its "Record changes" section that hold a text that was not accepted, one
    /// bit each: the changes stay inactive while there is one.
    pub bad_drafts: Signal<u16>,
    /// The name of the workspace its hole shows, as the Program says it; empty while there is
    /// none to show (the Area is on the first workspace) or the hole is closed.
    pub hole_shows: Signal<Arc<str>>,
}

/// A new Area the components ask the Program for.
#[derive(Clone, Debug, PartialEq)]
pub struct NewArea {
    pub spec: Spec,
    /// Its centre as an offset from the centre of the view, in workspace units.
    pub at: [f64; 2],
    /// Its box, in workspace units.
    pub size: [f32; 2],
}

/// Read-only combinations of explicit members, Protein matches and the
/// settled physics boundary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreviewScope {
    Listed,
    Inside,
    #[default]
    Both,
    Either,
}

impl PreviewScope {
    pub const ALL: [Self; 4] = [Self::Listed, Self::Inside, Self::Both, Self::Either];

    pub fn label(self) -> &'static str {
        match self {
            Self::Listed => "Listed or matching objects",
            Self::Inside => "Objects inside the Area",
            Self::Both => "Listed or matching objects inside",
            Self::Either => "Listed, matching or inside",
        }
    }
}

/// The Program's side: it places a new Area, declares it and saves it. What the user changes of
/// an Area afterwards is the entry's signal, which the Program follows.
pub trait Host {
    /// `false`: nothing can be added now (no saved scene to add to).
    fn create(&self, w: &mut World, area: NewArea) -> bool;
    /// The Program resolves placement identities and any live data restrictions.
    fn membership_preview(
        &self,
        _w: &mut World,
        _areas: &Areas,
        _entry: &Entry,
        _items: &[ItemId],
    ) -> Arc<str> {
        Arc::from("Membership preview is unavailable here.")
    }
    /// An Assertion of an Area's creation defaults in words, from the entry the draft assertion
    /// editor gave ([`creation::Defaults::assertions`]). The entry itself when the host says
    /// nothing better.
    fn assertion_label(&self, entry: &str) -> String {
        entry.to_string()
    }
}

/// The Areas, a World extension ([`Areas::of`]).
pub struct Areas {
    entries: RefCell<Vec<Entry>>,
    /// Changed when an Area comes or goes.
    pub generation: Signal<u32>,
    /// The Area the page edits when the selection names none.
    pub chosen: Signal<Option<ItemId>>,
    /// The drawing tool in hand: the Program's drawing layer shows while there is one.
    pub tool: Signal<Option<Tool>>,
    /// The Area whose target handle is being placed on the canvas ([`view`]).
    pub targeting: Signal<Option<ItemId>>,
    /// The page's status line: what the last action did, or why it did nothing.
    pub notice: Signal<Arc<str>>,
    /// Elements a target followed that were removed (Workspace stage 021): the target stays where
    /// it last was, and the page says so.
    pub lost: Signal<Vec<ItemId>>,
    /// The Stage's selection and edit mode, as the shell says them.
    pub selection: Signal<Vec<ItemId>>,
    pub edit: Signal<bool>,
    host: RefCell<Option<Rc<dyn Host>>>,
    /// The zoom of the canvas each Stage workspace shows, and the workspace the first output
    /// shows, as the shell says them.
    zooms: RefCell<Vec<(u8, f64)>>,
    shown: Cell<u8>,
    /// The target the Area had when its target tool was taken: Escape puts it back.
    target_before: Cell<Option<[f32; 2]>>,
    /// The next Area declared is selected (the old "Add square" / "Add circle" selected theirs).
    select_new: Cell<bool>,
    /// The Areas each element is inside, as the physics thread reported its settled crossings
    /// (an element it does not move is in none).
    inside: RefCell<rustc_hash::FxHashMap<ItemId, Vec<AreaId>>>,
    // Reverse lookup for the live preview. Only committed crossings and
    // removals maintain this index, independent of redraws and selection.
    occupants: RefCell<rustc_hash::FxHashMap<AreaId, std::collections::BTreeSet<ItemId>>>,
    membership_revision: Signal<u32>,
    scope: lince_content::reactive::ScopeId,
}

impl std::fmt::Debug for Areas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Areas")
            .field("entries", &self.entries.borrow().len())
            .finish_non_exhaustive()
    }
}

impl Areas {
    /// The program's Areas; made at the first call, in a scope of its own under the root, so
    /// its signals outlive every item's rows.
    pub fn of(w: &mut World) -> Rc<Areas> {
        if let Some(a) = w.ext::<Areas>() {
            return a;
        }
        let root = w.rt.root();
        let scope = w.new_scope_in(root);
        let a = w.within(scope, |w| {
            Rc::new(Areas {
                entries: RefCell::new(Vec::new()),
                generation: w.signal(0),
                chosen: w.signal(None),
                tool: w.signal(None),
                targeting: w.signal(None),
                notice: w.signal(Arc::from("")),
                lost: w.signal(Vec::new()),
                selection: w.signal(Vec::new()),
                edit: w.signal(false),
                host: RefCell::new(None),
                zooms: RefCell::new(Vec::new()),
                shown: Cell::new(0),
                target_before: Cell::new(None),
                select_new: Cell::new(false),
                inside: RefCell::default(),
                occupants: RefCell::default(),
                membership_revision: w.signal(0),
                scope,
            })
        });
        let heard = a.clone();
        w.within(scope, |w| {
            w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| match ev {
                ShellEvent::Selection { items, .. } => w.set(heard.selection, items.clone()),
                ShellEvent::Mode { edit } => {
                    w.set(heard.edit, *edit);
                    if !*edit {
                        w.set(heard.tool, None);
                        w.set(heard.targeting, None);
                    }
                }
                ShellEvent::CanvasZoom { workspace, zoom } => {
                    let mut z = heard.zooms.borrow_mut();
                    match z.iter_mut().find(|(ws, _)| ws == workspace) {
                        Some(e) => e.1 = *zoom,
                        None => z.push((*workspace, *zoom)),
                    }
                }
                ShellEvent::WorkspaceShown {
                    output: 0,
                    workspace,
                } => {
                    heard.shown.set(*workspace);
                    w.set(heard.tool, None);
                    w.set(heard.targeting, None);
                }
                // Crossings and membership set without one (a body that started inside, an
                // Area drawn over it) keep the same record of which Areas hold an element.
                ShellEvent::AreaCrossing { item, change }
                | ShellEvent::AreaMembership { item, change }
                    if !change.held =>
                {
                    let mut inside = heard.inside.borrow_mut();
                    let now = inside.entry(*item).or_default();
                    now.retain(|a| !change.left.contains(a));
                    for a in change.entered.iter() {
                        if !now.contains(a) {
                            now.push(*a);
                        }
                    }
                    if now.is_empty() {
                        inside.remove(item);
                    }
                    drop(inside);
                    let mut occupants = heard.occupants.borrow_mut();
                    for id in change.left.iter() {
                        if let Some(members) = occupants.get_mut(id) {
                            members.remove(item);
                            if members.is_empty() {
                                occupants.remove(id);
                            }
                        }
                    }
                    for &id in change.entered.iter() {
                        occupants.entry(id).or_default().insert(*item);
                    }
                    drop(occupants);
                    w.update_generation(heard.membership_revision);
                }
                _ => {}
            }));
        });
        w.set_ext(a.clone());
        w.set_ext(Rc::new(lince_content::world::EventFence {
            allows: Self::allows_event,
            watch: |w| {
                if let Some(areas) = w.ext::<Areas>() {
                    w.get(areas.membership_revision);
                    w.get(areas.generation);
                    for e in areas.entries.borrow().iter() {
                        w.with(e.spec, |_| ());
                    }
                }
            },
        }));
        a
    }

    /// The zoom of the canvas the first output shows (1 until the shell says one).
    pub fn zoom(&self) -> f64 {
        let ws = self.shown.get();
        self.zooms
            .borrow()
            .iter()
            .find(|(w, _)| *w == ws)
            .map_or(1.0, |(_, z)| *z)
            .max(1e-6)
    }

    /// The Stage workspace the first output shows.
    pub fn shown(&self) -> u8 {
        self.shown.get()
    }

    pub fn set_host(&self, host: Rc<dyn Host>) {
        *self.host.borrow_mut() = Some(host);
    }

    /// Asks the Program for a new Area; says in the page's status line why there is none.
    pub fn create(&self, w: &mut World, area: NewArea) -> bool {
        if self.entries.borrow().len() >= MAX_AREAS {
            w.set(self.notice, Arc::from("This canvas already has 256 Areas."));
            return false;
        }
        if !area.spec.valid() || !area.size.iter().all(|s| s.is_finite() && SIDE.contains(s)) {
            w.set(
                self.notice,
                Arc::from("Use at least three points. The outline cannot cross or touch itself."),
            );
            return false;
        }
        let host = self.host.borrow().clone();
        let made = host.is_some_and(|h| h.create(w, area));
        w.set(
            self.notice,
            Arc::from(if made {
                "Area added."
            } else {
                "Areas are not available in this run."
            }),
        );
        made
    }

    /// The Program declared an Area: its entry, made once per item (an item declared again keeps
    /// its signals and takes the new values).
    pub fn insert(&self, w: &mut World, item: ItemId, workspace: u8, spec: Spec) -> Entry {
        if let Some(e) = self.entry(item) {
            w.set(e.spec, spec);
            return e;
        }
        let e = w.within(self.scope, |w| Entry {
            item,
            workspace,
            spec: w.signal(spec),
            status: w.signal(Arc::from("")),
            selector: w.signal(None),
            preview: w.signal(PreviewScope::default()),
            standing: w.signal(changes::Standing::default()),
            bad_drafts: w.signal(0),
            hole_shows: w.signal(Arc::from("")),
        });
        self.entries.borrow_mut().push(e.clone());
        w.update_generation(self.generation);
        if self.select_new.replace(false) {
            w.select(vec![item]);
        }
        e
    }

    /// [`Areas::create`], the Area selected once it is declared (the old "Add square" and "Add
    /// circle").
    pub fn create_selected(&self, w: &mut World, area: NewArea) -> bool {
        self.select_new.set(true);
        let made = self.create(w, area);
        if !made {
            self.select_new.set(false);
        }
        made
    }

    /// Items removed: their Areas go, and no Area names them as a member or as immune any more.
    /// A target that followed one stays where it last was ([`Areas::lost`]).
    pub fn forget(&self, w: &mut World, items: &[ItemId]) {
        let gone = |l: &[ItemId]| l.iter().any(|i| items.contains(i));
        for e in self.all() {
            let Some(spec) = w.peek(e.spec) else {
                continue;
            };
            if let Some(Binding {
                anchor: Anchor::Item(a),
                ..
            }) = spec.binding
                && items.contains(&a)
            {
                let mut lost = w.peek(self.lost).unwrap_or_default();
                if !lost.contains(&a) {
                    lost.push(a);
                    w.set(self.lost, lost);
                }
            }
            if gone(&spec.members[..]) || gone(&spec.immune[..]) {
                let mut kept = spec;
                kept.members = kept
                    .members
                    .iter()
                    .copied()
                    .filter(|i| !items.contains(i))
                    .collect();
                kept.immune = kept
                    .immune
                    .iter()
                    .copied()
                    .filter(|i| !items.contains(i))
                    .collect();
                w.set(e.spec, kept);
            }
        }
        let before = self.entries.borrow().len();
        self.entries
            .borrow_mut()
            .retain(|e| !items.contains(&e.item));
        let mut inside = self.inside.borrow_mut();
        let mut occupants = self.occupants.borrow_mut();
        let mut changed = false;
        for item in items {
            if let Some(areas) = inside.remove(item) {
                changed = true;
                for id in areas {
                    if let Some(members) = occupants.get_mut(&id) {
                        members.remove(item);
                        if members.is_empty() {
                            occupants.remove(&id);
                        }
                    }
                }
            }
            if let Some(id) = w.area_id(*item, 0)
                && let Some(members) = occupants.remove(&id)
            {
                changed = true;
                for member in members {
                    if let Some(ids) = inside.get_mut(&member) {
                        ids.retain(|&area| area != id);
                        if ids.is_empty() {
                            inside.remove(&member);
                        }
                    }
                }
            }
        }
        drop(occupants);
        drop(inside);
        if changed {
            w.update_generation(self.membership_revision);
        }
        if self.entries.borrow().len() == before {
            return;
        }
        w.update_generation(self.generation);
        for s in [self.chosen, self.targeting] {
            if w.peek(s).flatten().is_some_and(|i| items.contains(&i)) {
                w.set(s, None);
            }
        }
    }

    /// The selected elements that are not Areas: what the "Selected objects" controls act on
    /// (Workspace stage 021).
    pub fn selected_objects(&self, w: &mut World) -> Vec<ItemId> {
        let selection = w.peek(self.selection).unwrap_or_default();
        let entries = self.entries.borrow();
        selection
            .into_iter()
            .filter(|i| !entries.iter().any(|e| e.item == *i))
            .collect()
    }

    /// The selected objects become members of Area `item` (`immune` false) or immune to it
    /// (`immune` true), and leave the other list. Says in the page's status line what it did, or
    /// why nothing changed.
    pub fn apply_to_selected(&self, w: &mut World, item: ItemId, immune: bool) -> bool {
        let chosen = self.selected_objects(w);
        if chosen.is_empty() {
            w.set(self.notice, Arc::from(SELECT_OBJECTS));
            return false;
        }
        let done = self.edit(w, item, |s| {
            let (into, from) = if immune {
                (&mut s.immune, &mut s.members)
            } else {
                (&mut s.members, &mut s.immune)
            };
            let mut kept: Vec<ItemId> = into.to_vec();
            for i in &chosen {
                if !kept.contains(i) {
                    kept.push(*i);
                }
            }
            *into = Arc::from(kept);
            *from = from
                .iter()
                .copied()
                .filter(|i| !chosen.contains(i))
                .collect();
        });
        let n = chosen.len();
        let what = if n == 1 { "object" } else { "objects" };
        w.set(
            self.notice,
            Arc::from(match (done, immune) {
                (false, _) => TOO_MANY_OBJECTS.to_string(),
                (true, false) => format!("Added {n} selected {what} to the Area."),
                (true, true) => format!("Made {n} selected {what} immune to the Area."),
            }),
        );
        done
    }

    /// The selected objects are neither members of Area `item` nor immune to it any more.
    pub fn remove_selected(&self, w: &mut World, item: ItemId) -> bool {
        let chosen = self.selected_objects(w);
        if chosen.is_empty() {
            w.set(self.notice, Arc::from(SELECT_OBJECTS));
            return false;
        }
        let done = self.edit(w, item, |s| {
            s.members = s
                .members
                .iter()
                .copied()
                .filter(|i| !chosen.contains(i))
                .collect();
            s.immune = s
                .immune
                .iter()
                .copied()
                .filter(|i| !chosen.contains(i))
                .collect();
        });
        if done {
            w.set(
                self.notice,
                Arc::from("The selected objects follow the filter again."),
            );
        }
        done
    }

    /// What Area `item`'s force target follows, by its place in [`FOLLOWS`]: nothing, the cursor,
    /// the camera, or the first selected object (refused, with a word in the status line, when
    /// none is selected). The offset is kept across anchors.
    pub fn follow(&self, w: &mut World, item: ItemId, choice: usize) -> bool {
        let anchor = match choice {
            0 => None,
            1 => Some(Anchor::Cursor),
            2 => Some(Anchor::Camera),
            _ => match self.selected_objects(w).first() {
                Some(o) => Some(Anchor::Item(*o)),
                None => {
                    w.set(self.notice, Arc::from(SELECT_ANCHOR));
                    return false;
                }
            },
        };
        let done = self.edit(w, item, |s| {
            let offset = s.binding.map_or([0.0, 0.0], |b| b.offset);
            s.binding = anchor.map(|anchor| Binding { anchor, offset });
        });
        if done && let Some(Anchor::Item(a)) = anchor {
            let mut lost = w.peek(self.lost).unwrap_or_default();
            if lost.contains(&a) {
                lost.retain(|l| *l != a);
                w.set(self.lost, lost);
            }
        }
        done
    }

    /// Takes the target tool for Area `item`: its handle shows on the canvas ([`view`]).
    pub fn place_target(&self, w: &mut World, item: ItemId) {
        let Some(e) = self.entry(item) else { return };
        self.target_before
            .set(w.peek(e.spec).and_then(|s| s.target));
        w.set(self.tool, None);
        w.set(self.targeting, Some(item));
        w.set(
            self.notice,
            Arc::from("Drag the handle inside the Area. Escape puts the target back."),
        );
    }

    /// Escape while a target is placed: the target the Area had when the tool was taken comes
    /// back, and the tool is put down. `false`: no target was being placed.
    pub fn cancel_target(&self, w: &mut World) -> bool {
        let Some(item) = w.peek(self.targeting).flatten() else {
            return false;
        };
        let before = self.target_before.get();
        self.edit(w, item, |s| s.target = before);
        w.set(self.targeting, None);
        w.set(self.notice, Arc::from("Target unchanged."));
        true
    }

    /// Compare both endpoints, not just their nearest containing Area. Two outlines
    /// can overlap without either being a parent of the other.
    fn allows_event(w: &World, from: Option<ItemId>, to: Option<ItemId>) -> bool {
        let Some(areas) = w.ext::<Self>() else {
            return true;
        };
        let inside = areas.inside.borrow();
        let containing = |item: Option<ItemId>| item.and_then(|i| inside.get(&i));
        let a = containing(from);
        let b = containing(to);
        if a == b {
            return true;
        }
        areas.entries.borrow().iter().all(|e| {
            let Some(id) = w.area_id(e.item, 0) else {
                return true;
            };
            let same = a.is_some_and(|v| v.contains(&id)) == b.is_some_and(|v| v.contains(&id));
            same || !w.peek(e.spec).is_some_and(|s| s.blocks_ui_events())
        })
    }

    pub fn entry(&self, item: ItemId) -> Option<Entry> {
        self.entries
            .borrow()
            .iter()
            .find(|e| e.item == item)
            .cloned()
    }

    /// The Areas of Stage workspace `workspace`, in the order they came.
    pub fn in_workspace(&self, workspace: u8) -> Vec<Entry> {
        self.entries
            .borrow()
            .iter()
            .filter(|e| e.workspace == workspace)
            .cloned()
            .collect()
    }

    pub fn count(&self) -> usize {
        self.entries.borrow().len()
    }

    /// Every Area, in the order they came.
    pub fn all(&self) -> Vec<Entry> {
        self.entries.borrow().clone()
    }

    /// The Areas element `item` is inside, as the physics thread reported them.
    pub fn inside(&self, item: ItemId) -> Vec<AreaId> {
        self.inside.borrow().get(&item).cloned().unwrap_or_default()
    }

    /// An Assertion of an Area's creation defaults in words ([`Host::assertion_label`]).
    pub fn assertion_label(&self, entry: &str) -> String {
        let host = self.host.borrow().clone();
        host.map_or_else(|| entry.to_string(), |h| h.assertion_label(entry))
    }

    /// Changes an Area: `f` edits a copy of its spec, which replaces it when it is valid and
    /// different. `false`: no such Area, or the change is out of range (nothing is changed).
    pub fn edit(&self, w: &mut World, item: ItemId, f: impl FnOnce(&mut Spec)) -> bool {
        let Some(e) = self.entry(item) else {
            return false;
        };
        let Some(mut spec) = w.peek(e.spec) else {
            return false;
        };
        let before = spec.clone();
        f(&mut spec);
        if !spec.valid() {
            return false;
        }
        report(w, item, &before, &spec);
        w.set(e.spec, spec);
        true
    }
}

/// Says what a change to Area `item` did, by the names a lesson's step waits for
/// (`World::report_operation`): a force that attracts or repels, a size multiplier, the Area
/// turned off, and a filter of the Records it matches.
fn report(w: &mut World, item: ItemId, before: &Spec, now: &Spec) {
    if now.filter != before.filter && !now.filter.is_empty() {
        w.report_operation(item, "match a Record with an Area");
    }
    if now.enabled
        && now.pull != before.pull
        && let Some(pull) = now.pull
    {
        w.report_operation(
            item,
            if pull.repel {
                "repel with an Area"
            } else {
                "attract with an Area"
            },
        );
    }
    if now.enabled && now.scale != before.scale && now.scale != 1.0 {
        w.report_operation(item, "scale with an Area");
    }
    if before.enabled && !now.enabled {
        w.report_operation(item, "disable an Area effect");
    }
}

/// Bumps a generation signal.
trait Generation {
    fn update_generation(&mut self, s: Signal<u32>);
}

impl Generation for World {
    fn update_generation(&mut self, s: Signal<u32>) {
        let g = self.peek(s).unwrap_or(0);
        self.set(s, g.wrapping_add(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ar_an_outline_needs_three_points_some_area_and_no_crossing() {
        let square = [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]];
        assert!(outline_ok(&square));
        assert!(!outline_ok(&square[..2]), "two points");
        assert!(
            !outline_ok(&[[0.0, 0.0], [0.2, 0.2], [0.4, 0.4]]),
            "no area"
        );
        assert!(!outline_ok(&[
            [-0.5, -0.5],
            [0.5, 0.5],
            [0.5, -0.5],
            [-0.5, 0.5]
        ]));
        assert!(outline_ok(&[
            [-0.5, -0.5],
            [0.5, -0.5],
            [0.0, 0.0],
            [0.5, 0.5],
            [-0.5, 0.5]
        ]));
    }

    #[test]
    fn ar_a_freehand_line_keeps_at_most_128_points_and_its_last_one() {
        let mut points = Vec::new();
        for k in 0..1_000 {
            sample(
                &mut points,
                [k as f32 * 4.0, (k as f32 * 0.1).sin() * 50.0],
                3.0,
            );
            assert!(points.len() <= MAX_POINTS);
        }
        assert_eq!(points.last().map(|p| p[0]), Some(3_996.0));
        assert_eq!(points[0], [0.0, 0.0], "the start stays");
        let n = points.len();
        let last = points[n - 1];
        sample(&mut points, [last[0] + 1.0, last[1]], 3.0);
        assert_eq!(points.len(), n);
    }

    #[test]
    fn ar_a_drawn_line_becomes_a_box_and_fractions_of_it() {
        let (centre, size, outline) = drawn(
            &[
                [100.0, 100.0],
                [300.0, 100.0],
                [300.0, 200.0],
                [100.0, 200.0],
            ],
            8.0,
        )
        .expect("a box");
        assert_eq!((centre, size), ([200.0, 150.0], [200.0, 100.0]));
        assert_eq!(
            outline,
            Outline::Drawn(vec![[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]].into())
        );
        assert_eq!(
            outline.points([200.0, 100.0]),
            vec![[0.0, 0.0], [200.0, 0.0], [200.0, 100.0], [0.0, 100.0]]
        );
        assert!(
            drawn(&[[0.0, 0.0], [3.0, 0.0], [3.0, 3.0]], 8.0).is_none(),
            "a slip of the hand"
        );
    }

    #[test]
    fn ar_a_square_is_regular_and_keeps_the_corner_it_started_from() {
        assert_eq!(regular([10.0, 10.0], [110.0, 60.0]), ([60.0, 60.0], 100.0));
        assert_eq!(
            regular([10.0, 10.0], [-30.0, -90.0]),
            ([-40.0, -40.0], 100.0)
        );
    }

    #[test]
    fn ar_the_effects_label_names_what_the_area_does() {
        let mut s = Spec::new(Outline::Square);
        assert_eq!(s.effects(), "No force");
        s.pull = Some(Pull {
            repel: false,
            newtonian: true,
            strength: 800.0,
        });
        s.sort = Some(Sorting {
            vertical: true,
            reversed: false,
            strength: 100.0,
        });
        s.immunity = Immunity::Isolation;
        s.scale = 1.5;
        assert_eq!(
            s.effects(),
            "Attract 800 · Newtonian · Sorting ↓ · Immunity: Isolation (effects only) · Size ×1.5"
        );
        assert!(!s.blocks_ui_events());
        s.isolate_ui = true;
        assert!(s.blocks_ui_events());
        assert_eq!(
            s.effects(),
            "Attract 800 · Newtonian · Sorting ↓ · Immunity: Isolation · Size ×1.5"
        );
        assert_eq!(Reach::Unlimited.label(), "Force range · Unlimited");
        assert!(s.valid());
        s.scale = 40.0;
        assert!(!s.valid(), "a size multiplier out of its range");
    }

    /// Workspace stage 021: the selected objects' standing and the target's binding in words, and
    /// their limits.
    #[test]
    fn ar_objects_and_a_bound_target_are_said_and_bounded() {
        let mut s = Spec::new(Outline::Circle);
        assert!(s.objects().starts_with("No objects added"));
        assert!(s.follows().starts_with("Target follows nothing"));
        s.members = Arc::from(vec![4, 9]);
        s.immune = Arc::from(vec![7]);
        assert_eq!(s.objects(), "2 objects added · 1 immune");
        s.binding = Some(Binding {
            anchor: Anchor::Item(9),
            offset: [0.0, -40.0],
        });
        assert_eq!(s.follows(), "Target follows an object, offset 0, -40");
        assert!(s.valid());
        assert_eq!(
            s.effects(),
            "No force",
            "the canvas label keeps the old look"
        );
        s.binding = Some(Binding {
            anchor: Anchor::Cursor,
            offset: [f32::NAN, 0.0],
        });
        assert!(!s.valid(), "an offset that is not a number");
        s.binding = None;
        s.members = (0..=MAX_OBJECTS as u32).collect();
        assert!(!s.valid(), "more members than an Area names");
    }

    #[test]
    fn ar_a_holes_opening_is_an_upright_rectangle_inside_the_outline() {
        assert_eq!(hole_part(&Outline::Square), Some([0.0, 0.0, 1.0, 1.0]));
        let c = hole_part(&Outline::Circle).expect("a circle has an opening");
        assert!((c[0] + c[2] * 0.5 - 0.5).abs() < 1e-6 && (c[1] + c[3] * 0.5 - 0.5).abs() < 1e-6);
        let corner = [c[0] - 0.5, c[1] - 0.5];
        assert!((corner[0].hypot(corner[1]) - 0.5).abs() < 1e-5);
        let triangle: Arc<[[f32; 2]]> = vec![[-0.5, -0.5], [0.5, -0.5], [0.0, 0.5]].into();
        let t = hole_part(&Outline::Drawn(triangle.clone())).expect("a triangle has an opening");
        for p in [
            [t[0], t[1]],
            [t[0] + t[2], t[1]],
            [t[0], t[1] + t[3]],
            [t[0] + t[2], t[1] + t[3]],
        ] {
            let q = [(p[0] - 0.5) * 0.999, (p[1] - 0.5) * 0.999];
            assert!(
                inside_outline(&triangle, q),
                "{p:?} is outside the triangle"
            );
        }
        assert!(t[2] * t[3] > 0.12 && t[2] * t[3] <= 0.25, "{t:?}");
        let sliver: Arc<[[f32; 2]]> = vec![[-0.5, -0.5], [0.5, -0.5], [0.5, -0.49]].into();
        assert_eq!(hole_part(&Outline::Drawn(sliver)), None);
    }
}
