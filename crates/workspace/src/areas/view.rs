//! An Area on the canvas (parity AR20–AR33): its outline, the label of its effects, and — while
//! it is selected — the reach preview and the behaviour summary; while its target is being
//! placed, the handle. The selected Area's force arrows on the items it moves are the Stage's
//! (`lince_stage`'s `area_watch`), drawn from the physics.
//!
//! Everything is drawn with what a node already has: straight strokes over the Area's box
//! (`World::set_strokes`), a filled box and text. The strokes are computed from the spec and the
//! box's size ([`lines`]), so the Area follows a resize in the turn the Stage reports it. Only a
//! band along the box takes the pointer: the inside of an Area is canvas.

use super::{Areas, Entry, Outline, Reach, Spec};
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics, ValueHandler, ValueSpec};
use lince_content::style::{Align, Dir, LayoutStyle, Sizing, Visual, rgba};
use lince_content::text::keys::keysym;
use lince_content::vocab::ItemId;
use lince_content::world::{BodyHit, Builder, Stroke, World};
use lince_controls::icon::{self, Icon};
use lince_controls::look::{self, MUTED, SMALL};
use std::rc::Rc;
use std::sync::Arc;

/// The outline and the arrows of an Area that is on.
pub const LINE: u32 = look::ACCENT;
/// The same of an Area that is off.
pub const LINE_OFF: u32 = MUTED;
/// The reach preview.
pub const REACH: u32 = look::faded(look::ACCENT, 150);
/// The tint inside a Square Area.
pub const TINT: u32 = look::faded(look::ACCENT, 16);
/// The label's plate: the panel background, opaque (the old label's).
pub const PLATE: u32 = look::PANEL;
/// The label's greatest width.
pub const LABEL_MAX_W: f32 = 240.0;
/// The band along the box that takes the pointer.
pub const BAND: f32 = 10.0;
/// The target handle's side.
pub const HANDLE: f32 = 18.0;
/// At most this many dashes in a reach preview.
pub const MAX_DASHES: usize = 240;

fn seg(a: [f32; 2], b: [f32; 2], width: f32, colour: u32) -> Stroke {
    Stroke {
        a,
        b,
        width,
        colour,
    }
}

/// A closed line through `points`.
fn closed(out: &mut Vec<Stroke>, points: &[[f32; 2]], width: f32, colour: u32) {
    for (i, p) in points.iter().enumerate() {
        out.push(seg(*p, points[(i + 1) % points.len()], width, colour));
    }
}

/// A closed dashed line through `points`: dashes as long as their gaps, at most [`MAX_DASHES`].
fn dashed(out: &mut Vec<Stroke>, points: &[[f32; 2]], width: f32, colour: u32) {
    let n = points.len();
    let length: f32 = (0..n).map(|i| dist(points[i], points[(i + 1) % n])).sum();
    if !length.is_finite() || length <= 0.0 {
        return;
    }
    let dash = (length / MAX_DASHES as f32).max(8.0);
    let (mut along, mut made) = (0.0f32, 0usize);
    for i in 0..n {
        let (a, b) = (points[i], points[(i + 1) % n]);
        let l = dist(a, b);
        if l <= 0.0 {
            continue;
        }
        let at = |t: f32| [a[0] + (b[0] - a[0]) * t / l, a[1] + (b[1] - a[1]) * t / l];
        let mut t = 0.0f32;
        while t < l && made < MAX_DASHES * 2 {
            let phase = (along + t) % (2.0 * dash);
            if phase < dash {
                let end = (t + dash - phase).min(l);
                out.push(seg(at(t), at(end), width, colour));
                made += 1;
                t = end + dash;
            } else {
                t += 2.0 * dash - phase;
            }
        }
        along += l;
    }
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The outline of a reach limited to the shape grown by `r`, in a box of `size`: each corner
/// moved out along the mean of its two sides' outward normals (a preview: the physics rounds
/// the corners).
fn grown(outline: &Outline, size: [f32; 2], r: f32) -> Vec<[f32; 2]> {
    match outline {
        Outline::Square => vec![
            [-r, -r],
            [size[0] + r, -r],
            [size[0] + r, size[1] + r],
            [-r, size[1] + r],
        ],
        Outline::Circle => (0..64)
            .map(|k| {
                let a = k as f32 * std::f32::consts::TAU / 64.0;
                [
                    size[0] * 0.5 + (size[0] * 0.5 + r) * a.cos(),
                    size[1] * 0.5 + (size[1] * 0.5 + r) * a.sin(),
                ]
            })
            .collect(),
        Outline::Drawn(_) => {
            let p = outline.points(size);
            let n = p.len();
            let twice_area: f32 = (0..n)
                .map(|i| p[i][0] * p[(i + 1) % n][1] - p[(i + 1) % n][0] * p[i][1])
                .sum();
            let turn = if twice_area >= 0.0 { 1.0 } else { -1.0 };
            let normal = |a: [f32; 2], b: [f32; 2]| {
                let l = dist(a, b).max(1e-6);
                [(b[1] - a[1]) / l * turn, -(b[0] - a[0]) / l * turn]
            };
            (0..n)
                .map(|i| {
                    let (before, after) = (
                        normal(p[(i + n - 1) % n], p[i]),
                        normal(p[i], p[(i + 1) % n]),
                    );
                    let m = [before[0] + after[0], before[1] + after[1]];
                    let l = m[0].hypot(m[1]).max(1e-6);
                    [p[i][0] + m[0] / l * r, p[i][1] + m[1] / l * r]
                })
                .collect()
        }
    }
}

/// The strokes of an Area in a box of `size`: the outline and, when `selected`, the reach
/// preview — the square or the grown shape a limited reach ends at, dashed (an unlimited reach
/// has no line: the label says it). As the old interface, nothing is drawn inside the Area for
/// its force: the selected Area's force shows as an arrow on each item it moves, which the Stage
/// draws from the physics' forces (`lince_stage`'s `area_watch`, `DynCmd::Watch`).
pub fn lines(spec: &Spec, size: [f32; 2], selected: bool) -> Vec<Stroke> {
    let mut out = Vec::new();
    if !(size[0] > 0.0 && size[1] > 0.0) {
        return out;
    }
    let colour = if spec.enabled { LINE } else { LINE_OFF };
    closed(
        &mut out,
        &spec.outline.points(size),
        if selected { 2.0 } else { 1.0 },
        colour,
    );
    let centre = [size[0] * 0.5, size[1] * 0.5];
    if selected {
        match spec.reach {
            Reach::Unlimited => {}
            Reach::Square(r) => {
                let h = size[0].max(size[1]) * 0.5 + r;
                dashed(
                    &mut out,
                    &[
                        [centre[0] - h, centre[1] - h],
                        [centre[0] + h, centre[1] - h],
                        [centre[0] + h, centre[1] + h],
                        [centre[0] - h, centre[1] + h],
                    ],
                    1.5,
                    REACH,
                );
            }
            Reach::Shape(r) => dashed(&mut out, &grown(&spec.outline, size, r), 1.5, REACH),
        }
    }
    out
}

/// The behaviour summary of a selected Area (AR30): its reach, what it matches, sorting, the
/// size multiplier, immunity and the depth, one per line.
pub fn summary(spec: &Spec, status: &str, size: [f32; 2]) -> String {
    let mut lines = vec![spec.reach.label()];
    lines.push(if spec.filter.trim().is_empty() {
        "Matching · No filter: the force moves nothing; sorting, size and immunity take every Sand"
            .to_string()
    } else if status.is_empty() {
        format!("Matching · {}", spec.filter.trim())
    } else {
        format!("Matching · {} · {status}", spec.filter.trim())
    });
    if let Some(t) = spec.target {
        lines.push(format!(
            "Target · {}, {} from the centre",
            super::number(t[0]),
            super::number(t[1])
        ));
    }
    if let Some(s) = spec.sort {
        lines.push(format!(
            "Sorting · {} {} · strength {}",
            if s.vertical { "Vertical" } else { "Horizontal" },
            super::sort_arrow(s),
            super::number(s.strength)
        ));
    }
    lines.push(format!(
        "Depth · {}",
        super::number(
            spec.depth
                .unwrap_or(size[0].min(size[1]))
                .clamp(*super::DEPTH.start(), *super::DEPTH.end())
        )
    ));
    lines.extend(super::changes::summary(spec));
    let creation = spec.creation.describe();
    if !creation.is_empty() {
        lines.push(format!("New Records · {creation}"));
    }
    lines.join("\n")
}

/// The fill of an Area's box and its corner radius, in a box of `size`: what an Area shows on the
/// canvas, as the old interface drew it ([`area_fill`]: the old volume over the Area's colour,
/// the default colour at half opacity when it has none). The Kanban's columns take it too.
pub fn background(spec: &Spec, size: [f32; 2]) -> (u32, f32) {
    area_fill(spec, size)
}

/// An Area's fill on the canvas as the old interface showed it, in a box of `size`: the Area's
/// colour at its opacity (`topology::areas::fill_color`; the default colour,
/// [`super::page::DEFAULT_BACKGROUND`], when it has none) on a Square's box or a Circle's box
/// rounded by half its smaller side. The old purple "volume" was its edge outline, drawn in edit
/// mode only (the outline here). A drawn outline has no fill.
pub fn area_fill(spec: &Spec, size: [f32; 2]) -> (u32, f32) {
    let radius = if spec.outline == Outline::Circle {
        size[0].min(size[1]).max(0.0) * 0.5
    } else {
        0.0
    };
    if matches!(spec.outline, Outline::Drawn(_)) {
        return (0, radius);
    }
    let c = spec.background.unwrap_or(super::page::DEFAULT_BACKGROUND);
    (rgba(c[0], c[1], c[2], c[3]), radius)
}

/// [`area_fill`] as the old interface showed it over the canvas: the old renderer mixed the
/// Area's colour and the canvas in linear light, so a teal at 22 % over Lince Dark's canvas is
/// (41, 87, 107), not the (32, 51, 62) of a mix of sRGB values. Content mixes sRGB values; the
/// fill keeps the Area's opacity (the grid shows through it as much as it did) and takes the
/// premultiplied colour that gives the old mix over the theme's canvas background. Read in a
/// tracked scope: it follows the theme.
pub fn fill_on_canvas(w: &mut World, spec: &Spec, size: [f32; 2]) -> (u32, f32) {
    let (fill, radius) = area_fill(spec, size);
    if fill == 0 {
        return (0, radius);
    }
    let themes = lince_controls::theme::themes(w);
    themes.track(w);
    let canvas = match themes
        .resolve(None, lince_controls::theme::Token::CanvasBackground)
        .0
    {
        lince_controls::theme::TokenValue::Color([r, g, b, _]) => [r, g, b],
        lince_controls::theme::TokenValue::Number(_) => return (fill, radius),
    };
    let c = spec.background.unwrap_or_else(|| {
        match themes.resolve(None, lince_controls::theme::Token::Accent).0 {
            lince_controls::theme::TokenValue::Color([r, g, b, _]) => {
                [r, g, b, super::page::DEFAULT_BACKGROUND[3]]
            }
            lince_controls::theme::TokenValue::Number(_) => super::page::DEFAULT_BACKGROUND,
        }
    });
    (linear_over(c, canvas), radius)
}

/// Straight-alpha `c` mixed in linear light over the opaque `canvas`, as the premultiplied colour
/// at `c`'s opacity that gives the same result when Content mixes it over that canvas.
fn linear_over(c: [u8; 4], canvas: [u8; 3]) -> u32 {
    let lin = |v: u8| {
        let s = f32::from(v) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    let srgb = |l: f32| {
        let s = if l <= 0.003_130_8 {
            l * 12.92
        } else {
            1.055 * l.powf(1.0 / 2.4) - 0.055
        };
        s * 255.0
    };
    let a = f32::from(c[3]) / 255.0;
    let ch = |k: usize| {
        let target = srgb(a * lin(c[k]) + (1.0 - a) * lin(canvas[k]));
        (target - (1.0 - a) * f32::from(canvas[k]))
            .round()
            .clamp(0.0, 255.0) as u32
    };
    ch(0) | (ch(1) << 8) | (ch(2) << 16) | (u32::from(c[3]) << 24)
}

/// The old volume's colour: (128, 102, 217) at half opacity (`topology::areas`), the old Area's
/// edge outline in edit mode; the behaviour rows take its tint.
pub const VOLUME: [u8; 4] = [128, 102, 217, 128];

/// A filter as the old summary read its matching rules: "Kind = task", "Slug = milk or Slug =
/// eggs", "Text contains showoff-physics" — the conditions of a Protein filter in words, joined
/// by "or" in an "any" group and "and" otherwise; a filter with none of those conditions is "a
/// Protein filter"; one that is no Protein (the adapter's own matchers) as it is written.
pub fn readable_filter(filter: &str) -> String {
    let f = filter.trim();
    if !f.starts_with('{') {
        return f.to_string();
    }
    const WORDS: [(&str, &str); 6] = [
        ("kind_eq", "Kind = "),
        ("slug_eq", "Slug = "),
        ("uid_eq", "UID = "),
        ("quantity_eq", "Quantity = "),
        ("text_contains", "Text contains "),
        ("record_eq", "Record = "),
    ];
    let mut parts: Vec<(usize, String)> = Vec::new();
    for (key, word) in WORDS {
        let pattern = format!("\"{key}\":\"");
        let mut from = 0;
        while let Some(i) = f[from..].find(&pattern) {
            let start = from + i + pattern.len();
            let Some(len) = f[start..].find('"') else {
                break;
            };
            parts.push((start, format!("{word}{}", &f[start..start + len])));
            from = start + len;
        }
    }
    if parts.is_empty() {
        return "a Protein filter".to_string();
    }
    parts.sort_by_key(|p| p.0);
    let join = if f.contains("\"any\"") {
        " or "
    } else {
        " and "
    };
    parts
        .into_iter()
        .map(|p| p.1)
        .collect::<Vec<_>>()
        .join(join)
}

/// The old behaviour summary's rows inside an Area (`topology::area_summary`): one per behaviour
/// — hole, force, Record changes, sorting, immunity, size — each cut to 35 characters, or "No
/// behaviors".
pub fn behaviours(spec: &Spec) -> Vec<String> {
    behaviour_rows(spec).into_iter().map(|r| r.1).collect()
}

/// What a behaviour row stands for: what its remove button takes away (the old `Remove`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Behaviour {
    Hole,
    Force,
    Entry,
    Exit,
    Sorting,
    Immunity,
    Scale,
}

impl Behaviour {
    /// Takes the behaviour off `s`, as the old remove button did.
    pub fn remove(self, s: &mut Spec) {
        match self {
            Behaviour::Hole => s.hole = false,
            Behaviour::Force => s.pull = None,
            Behaviour::Entry => s.changes.enter = Default::default(),
            Behaviour::Exit => s.changes.leave = Default::default(),
            Behaviour::Sorting => s.sort = None,
            Behaviour::Immunity => s.immunity = lince_content::vocab::Immunity::None,
            Behaviour::Scale => s.scale = 1.0,
        }
    }
}

/// [`behaviours`] with what each row stands for; "No behaviors" stands for none.
pub fn behaviour_rows(spec: &Spec) -> Vec<(Option<Behaviour>, String)> {
    let mut rows = Vec::new();
    if spec.hole {
        rows.push((Some(Behaviour::Hole), "Hole · workspace below".to_string()));
    }
    let filter = if spec.filter.trim().is_empty() {
        "general".to_string()
    } else {
        readable_filter(&spec.filter)
    };
    if let Some(p) = spec.pull.filter(|p| p.strength > 0.0) {
        rows.push((
            Some(Behaviour::Force),
            format!(
                "{} · {}",
                if p.repel { "Repels" } else { "Attracts" },
                if spec.filter.trim().is_empty() {
                    "choose properties"
                } else {
                    &filter
                }
            ),
        ));
    }
    if spec.changes_on {
        for (enter, b) in [(true, Behaviour::Entry), (false, Behaviour::Exit)] {
            if let Some(line) = super::changes::crossing_summary(spec, enter) {
                rows.push((Some(b), line));
            }
        }
    }
    if let Some(s) = spec.sort {
        rows.push((
            Some(Behaviour::Sorting),
            format!(
                "Sorts · {} · {}",
                if s.vertical { "vertical" } else { "horizontal" },
                if s.reversed { "reverse" } else { "forward" }
            ),
        ));
    }
    if spec.immunity != lince_content::vocab::Immunity::None {
        rows.push((
            Some(Behaviour::Immunity),
            format!("Immunity · {}", super::immunity_name(spec.immunity)),
        ));
    }
    if (spec.scale - 1.0).abs() > 1e-4 {
        rows.push((
            Some(Behaviour::Scale),
            format!("Size × {} · {filter}", super::number(spec.scale)),
        ));
    }
    if rows.is_empty() {
        rows.push((None, NO_BEHAVIOURS.to_string()));
    }
    rows.into_iter()
        .map(|(b, r)| (b, compact(&r, ROW_CHARS)))
        .collect()
}

/// `text` cut to `limit` characters, the last an ellipsis.
fn compact(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut s: String = text.chars().take(limit.saturating_sub(1)).collect();
    s.push('…');
    s
}

/// The behaviour summary: its rows' text, their width, height and gap, and the room it takes of
/// the Area at most (the old summary's 304 × 28 rows, 4 apart, within 90 % of the box).
pub const NO_BEHAVIOURS: &str = "No behaviors";
pub const ROW_CHARS: usize = 35;
pub const ROW_W: f32 = 304.0;
pub const ROW_H: f32 = 28.0;
pub const ROW_GAP: f32 = 4.0;
/// The old volume as it lay over the summary's rows.
const ROW_TINT: u32 = rgba(VOLUME[0], VOLUME[1], VOLUME[2], 100);

/// The summary's scale in a box of `size` for `rows` rows: as large as fits 90 % of the box, at
/// most 1.
pub fn summary_scale(size: [f32; 2], rows: usize) -> f32 {
    let desired = [ROW_W, rows as f32 * (ROW_H + ROW_GAP) - ROW_GAP];
    (size[0] * 0.9 / desired[0])
        .min(size[1] * 0.9 / desired[1].max(1.0))
        .clamp(0.0, 1.0)
}

/// Where the target handle's corner is in a box of `size` for a target offset.
fn handle_at(size: [f32; 2], target: Option<[f32; 2]>) -> [f32; 2] {
    let t = target.unwrap_or([0.0, 0.0]);
    [
        (size[0] * 0.5 + t[0] - HANDLE * 0.5).clamp(0.0, (size[0] - HANDLE).max(0.0)),
        (size[1] * 0.5 + t[1] - HANDLE * 0.5).clamp(0.0, (size[1] - HANDLE).max(0.0)),
    ]
}

/// The target offset the handle stands for at `fraction` of its track (the handle travels the
/// box less its own side).
fn target_at(size: [f32; 2], fraction: [f32; 2]) -> [f32; 2] {
    [
        (fraction[0] - 0.5) * (size[0] - HANDLE).max(0.0),
        (fraction[1] - 0.5) * (size[1] - HANDLE).max(0.0),
    ]
}

/// A behaviour row's remove button (the old `area_summary` row's): the Delete glyph, 16 in a box of
/// 24 at the summary's scale `k`, at the row's right end; shown, and reachable, only while the
/// pointer is over the row or the button. A press takes behaviour `b` off Area `item`.
fn remove_button(
    w: &mut World,
    row: NodeIdx,
    areas: &Rc<Areas>,
    item: ItemId,
    b: Behaviour,
    k: f32,
) {
    let button = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::row()
            .fixed(0.0, 0.0)
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    let glyph = icon::glyph(w, button, Icon::Delete, 0.0, 0);
    let a = areas.clone();
    look::make_button(w, button, Some(REMOVE_BEHAVIOUR.into()), move |w| {
        if w.peek(a.edit).unwrap_or(false) {
            a.edit(w, item, |s| b.remove(s));
        }
    });
    let pointed = w.signal(0u32);
    for n in [row, button] {
        w.on_hover(n, move |w, _n, on| {
            let p = w.peek(pointed).unwrap_or(0);
            w.set(pointed, if on { p + 1 } else { p.saturating_sub(1) });
        });
    }
    w.effect(move |w| {
        let on = w.get(pointed) > 0;
        let (side, inner) = if on { (24.0 * k, 16.0 * k) } else { (0.0, 0.0) };
        w.untrack(|w| {
            w.set_layout(
                button,
                LayoutStyle::row()
                    .fixed(side, side)
                    .align(Align::Centre, Align::Centre),
            );
            w.set_layout(glyph, LayoutStyle::default().fixed(inner, inner));
            w.set_glyph_tint(glyph, if on { look::INK } else { 0 });
            w.rows.handlers.entry(button).or_default().focusable = on;
        });
    });
}

/// The remove button's name (the old one's).
pub const REMOVE_BEHAVIOUR: &str = "Remove behavior";

/// The builder of an Area's element.
pub fn area(areas: Rc<Areas>, entry: Entry) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::Band(BAND);
        }
        let fill = LayoutStyle {
            dir: Dir::Free,
            ..LayoutStyle::default()
        }
        .w(Sizing::Fill(1.0))
        .h(Sizing::Fill(1.0));
        let frame = w.node(root, NodeKind::Box, fill, Visual::NONE);
        let name = w
            .peek(entry.spec)
            .map_or_else(|| Arc::<str>::from(super::UNNAMED), |s| s.name);
        w.semantics(
            frame,
            Semantics {
                role: Role::Group,
                name: Some(format!("Area {name}").into()),
                ..Default::default()
            },
        );
        let (a, e) = (areas.clone(), entry.clone());
        w.effect(move |w| {
            let spec = w.get(e.spec);
            let size = w.item_size(item);
            let selected = w.with(a.selection, |s| s.contains(&item));
            let strokes: Rc<[Stroke]> = if w.get(a.edit) {
                lines(&spec, size, selected).into()
            } else {
                Rc::from(Vec::new())
            };
            let (tint, radius) = fill_on_canvas(w, &spec, size);
            w.untrack(|w| {
                w.set_strokes(frame, strokes);
                w.set_visual(
                    frame,
                    Visual {
                        fill: tint,
                        radius,
                        ..Visual::NONE
                    },
                );
            });
        });
        let (a, e) = (areas.clone(), entry.clone());
        w.effect(move |w| {
            let spec = w.get(e.spec);
            let size = w.item_size(item);
            if !w.get(a.edit) {
                return;
            }
            let rows = behaviour_rows(&spec);
            let k = summary_scale(size, rows.len());
            let (bw, rh, gap) = (ROW_W * k, ROW_H * k, ROW_GAP * k);
            let bh = (rows.len() as f32 * (rh + gap) - gap).max(0.0);
            let areas = a.clone();
            w.untrack(|w| {
                let band = w.node(
                    frame,
                    NodeKind::Box,
                    LayoutStyle {
                        free_pos: [(size[0] - bw) * 0.5, (size[1] - bh) * 0.5],
                        gap: [0.0, gap],
                        ..LayoutStyle::column().fixed(bw, bh)
                    },
                    Visual::NONE,
                );
                w.semantics(
                    band,
                    Semantics {
                        role: Role::Group,
                        name: Some("Area behaviors".into()),
                        ..Default::default()
                    },
                );
                for (behaviour, r) in rows {
                    let row = w.node(
                        band,
                        NodeKind::Box,
                        LayoutStyle::column()
                            .w(Sizing::Fill(1.0))
                            .h(Sizing::Fixed(rh)),
                        Visual {
                            fill: look::PANEL,
                            border: k,
                            border_colour: look::ACCENT,
                            radius: 0.0,
                            shadow: None,
                        },
                    );
                    let tint = w.node(
                        row,
                        NodeKind::Box,
                        LayoutStyle {
                            padding: [8.0 * k, 0.0, 8.0 * k, 0.0],
                            ..LayoutStyle::row()
                                .w(Sizing::Fill(1.0))
                                .h(Sizing::Fill(1.0))
                                .align(Align::Start, Align::Centre)
                                .clip()
                        },
                        Visual {
                            fill: ROW_TINT,
                            ..Visual::NONE
                        },
                    );
                    w.label(
                        tint,
                        LayoutStyle::default().w(Sizing::Fill(1.0)),
                        look::text(look::BODY * k, look::INK),
                        &r,
                    );
                    if let Some(b) = behaviour {
                        remove_button(w, tint, &areas, item, b, k);
                    }
                }
            });
        });
        let plate = w.node(
            frame,
            NodeKind::Box,
            LayoutStyle {
                free_pos: [0.0, 0.0],
                max: [LABEL_MAX_W, f32::INFINITY],
                ..LayoutStyle::column()
            }
            .gap(2.0),
            Visual::NONE,
        );
        let a = areas.clone();
        w.effect(move |w| {
            let on = w.get(a.edit);
            w.untrack(|w| {
                w.set_visual(
                    plate,
                    Visual {
                        fill: if on { PLATE } else { 0 },
                        ..Visual::NONE
                    },
                )
            });
        });
        let (a, e) = (areas.clone(), entry.clone());
        let label = w.bound_label(
            plate,
            LayoutStyle::default(),
            look::text(SMALL, LINE),
            move |w| {
                if w.get(a.edit) {
                    w.with(e.spec, |s| format!("{} · {}", s.name, s.effects()).into())
                } else {
                    Arc::from("")
                }
            },
        );
        w.semantics(
            label,
            Semantics {
                role: Role::Label,
                name: Some("Area effects".into()),
                ..Default::default()
            },
        );
        let (a, e) = (areas.clone(), entry.clone());
        w.effect(move |w| {
            if w.get(a.targeting) != Some(item) {
                return;
            }
            let (a, e) = (a.clone(), e.clone());
            w.untrack(move |w| {
                let size = w.items.get(&item).map_or([0.0, 0.0], |i| i.size);
                let before = w.peek(e.spec).and_then(|s| s.target);
                w.hit_dirty.insert(item);
                let track = w.node(
                    frame,
                    NodeKind::Box,
                    LayoutStyle {
                        dir: Dir::Free,
                        ..LayoutStyle::default()
                    }
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
                    Visual {
                        fill: TINT,
                        ..Visual::NONE
                    },
                );
                let thumb = w.owner_node(
                    track,
                    NodeKind::Box,
                    LayoutStyle {
                        free_pos: handle_at(size, before),
                        ..LayoutStyle::default()
                    }
                    .fixed(HANDLE, HANDLE),
                    Visual {
                        fill: LINE,
                        border: 2.0,
                        border_colour: PLATE,
                        radius: HANDLE * 0.5,
                        shadow: None,
                    },
                );
                w.semantics(
                    track,
                    Semantics {
                        role: Role::Slider,
                        name: Some("Area target".into()),
                        ..Default::default()
                    },
                );
                let (a1, e1) = (a.clone(), e.clone());
                let on_move: ValueHandler =
                    Rc::new(move |w: &mut World, _n, f: [f32; 2], _phase| {
                        let size = w.items.get(&e1.item).map_or([0.0, 0.0], |i| i.size);
                        let t = target_at(size, f);
                        a1.edit(w, e1.item, |s| s.target = Some(t));
                    });
                let h = w.rows.handlers.entry(track).or_default();
                h.value = Some((
                    ValueSpec {
                        axes: [true, true],
                        steps: [0, 0],
                        thumb: Some(thumb),
                    },
                    on_move,
                ));
                h.focusable = true;
                look::on_key(w, track, move |w, _n, ks, _repeat| {
                    if ks == keysym::ESCAPE {
                        return a.cancel_target(w);
                    }
                    if ks == keysym::RETURN {
                        w.set(a.targeting, None);
                        return true;
                    }
                    false
                });
            });
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::areas::{Pull, Sorting};

    #[test]
    fn ar_an_areas_strokes_are_its_outline_and_its_reach() {
        let mut s = Spec::new(Outline::Square);
        assert_eq!(lines(&s, [200.0, 100.0], false).len(), 4, "the four sides");
        assert!(lines(&s, [0.0, 100.0], false).is_empty(), "no box yet");
        s.pull = Some(Pull {
            repel: false,
            newtonian: false,
            strength: 800.0,
        });
        s.sort = Some(Sorting {
            vertical: false,
            reversed: true,
            strength: 100.0,
        });
        let with_sort = lines(&s, [200.0, 100.0], false);
        assert_eq!(with_sort.len(), 4);
        s.reach = Reach::Square(50.0);
        assert_eq!(lines(&s, [200.0, 100.0], false).len(), with_sort.len());
        let selected = lines(&s, [200.0, 100.0], true);
        assert!(
            selected.len() > with_sort.len() && selected.len() <= with_sort.len() + 2 * MAX_DASHES
        );
        assert!(
            selected
                .iter()
                .any(|l| l.colour == REACH && (l.a[0] - (100.0 - 150.0)).abs() < 0.01)
        );
    }

    #[test]
    fn ar_an_area_shows_its_colour_and_its_behaviours() {
        let s = Spec::new(Outline::Square);
        assert_eq!(
            area_fill(&s, [320.0, 320.0]),
            (rgba(128, 102, 217, 128), 0.0)
        );
        let mut teal = s.clone();
        teal.background = Some([80, 170, 210, 56]);
        assert_eq!(area_fill(&teal, [320.0, 320.0]).0, rgba(80, 170, 210, 56));
        let mix = |c: [u8; 4], canvas: [u8; 3]| {
            let p = linear_over(c, canvas);
            let a = f32::from(c[3]) / 255.0;
            [0, 8, 16]
                .map(|s| ((p >> s) & 255) as f32 + (1.0 - a) * f32::from(canvas[(s / 8) as usize]))
                .map(|v| v.round() as i32)
        };
        let near =
            |got: [i32; 3], old: [i32; 3]| got.iter().zip(old).all(|(g, o)| (g - o).abs() <= 1);
        assert!(
            near(mix([80, 170, 210, 56], [18, 18, 20]), [41, 87, 107]),
            "{:?}",
            mix([80, 170, 210, 56], [18, 18, 20])
        );
        assert!(
            near(mix([80, 170, 210, 56], [248, 250, 252]), [224, 235, 244]),
            "{:?}",
            mix([80, 170, 210, 56], [248, 250, 252])
        );
        assert!(
            near(mix([128, 102, 217, 128], [18, 18, 20]), [94, 75, 160]),
            "{:?}",
            mix([128, 102, 217, 128], [18, 18, 20])
        );
        assert_eq!(
            readable_filter(r#"{"source":"record","where":[{"any":[{"kind_eq":"task"}]}]}"#),
            "Kind = task"
        );
        assert_eq!(
            readable_filter(
                r#"{"source":"record","where":[{"any":[{"slug_eq":"a"},{"text_contains":"b"}]}]}"#
            ),
            "Slug = a or Text contains b"
        );
        assert_eq!(
            readable_filter(
                r#"{"source":"record","where":[{"all":[{"slug_eq":"a"},{"quantity_eq":"1"}]}]}"#
            ),
            "Slug = a and Quantity = 1"
        );
        assert_eq!(
            readable_filter(r#"{"source":"record"}"#),
            "a Protein filter"
        );
        assert_eq!(
            area_fill(&Spec::new(Outline::Circle), [320.0, 200.0]).1,
            100.0
        );
        assert_eq!(behaviours(&s), vec![NO_BEHAVIOURS.to_string()]);
        let mut s = s;
        s.pull = Some(Pull {
            repel: true,
            newtonian: false,
            strength: 10.0,
        });
        s.sort = Some(Sorting {
            vertical: true,
            reversed: false,
            strength: 1.0,
        });
        assert_eq!(
            behaviours(&s),
            vec![
                "Repels · choose properties".to_string(),
                "Sorts · vertical · forward".to_string()
            ]
        );
        let rows = behaviour_rows(&s);
        assert_eq!(
            rows.iter().map(|r| r.0).collect::<Vec<_>>(),
            [Some(Behaviour::Force), Some(Behaviour::Sorting)]
        );
        let mut t = s.clone();
        Behaviour::Force.remove(&mut t);
        assert!(t.valid() && t.pull.is_none() && t.sort.is_some());
        Behaviour::Sorting.remove(&mut t);
        assert_eq!(behaviour_rows(&t), vec![(None, NO_BEHAVIOURS.to_string())]);
        assert!((summary_scale([320.0, 320.0], 1) * ROW_W - 288.0).abs() < 0.01);
    }

    #[test]
    fn ar_the_target_handle_and_the_fraction_agree() {
        let size = [300.0, 200.0];
        assert_eq!(target_at(size, [0.5, 0.5]), [0.0, 0.0]);
        let t = target_at(size, [1.0, 0.0]);
        assert_eq!(t, [(300.0 - HANDLE) * 0.5, -(200.0 - HANDLE) * 0.5]);
        assert_eq!(handle_at(size, Some(t)), [300.0 - HANDLE, 0.0]);
        assert_eq!(
            handle_at(size, None),
            [150.0 - HANDLE * 0.5, 100.0 - HANDLE * 0.5]
        );
    }

    #[test]
    fn ar_a_grown_drawn_outline_moves_every_corner_outwards() {
        let o = Outline::Drawn(vec![[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]].into());
        let g = grown(&o, [100.0, 100.0], 10.0);
        assert!(g[0][0] < 0.0 && g[0][1] < 0.0 && g[2][0] > 100.0 && g[2][1] > 100.0);
        let back = Outline::Drawn(vec![[-0.5, 0.5], [0.5, 0.5], [0.5, -0.5], [-0.5, -0.5]].into());
        let g = grown(&back, [100.0, 100.0], 10.0);
        assert!(g[0][0] < 0.0 && g[0][1] > 100.0);
    }
}
