//! An Area on the canvas (parity AR20–AR33): its outline, the label of its effects, the force
//! arrows toward or away from the target, the sorting arrow, and — while it is selected — the
//! reach preview and the behaviour summary; while its target is being placed, the handle.
//!
//! Everything is drawn with what a node already has: straight strokes over the Area's box
//! (`World::set_strokes`), a filled box and text. The strokes are computed from the spec and the
//! box's size ([`lines`]), so the Area follows a resize in the turn the Stage reports it. Only a
//! band along the box takes the pointer: the inside of an Area is canvas.

use super::{Areas, Entry, Outline, Reach, Spec};
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics, ValueHandler, ValueSpec};
use lince_content::style::{rgba, Align, Dir, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::vocab::ItemId;
use lince_content::world::{BodyHit, Builder, Stroke, World};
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
    Stroke { a, b, width, colour }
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
        // Dashes start at even multiples of the dash along the whole line.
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

/// An arrow from `a` to `b` with its head at `b`.
fn arrow(out: &mut Vec<Stroke>, a: [f32; 2], b: [f32; 2], width: f32, colour: u32) {
    let l = dist(a, b);
    if l < 1.0 {
        return;
    }
    let d = [(b[0] - a[0]) / l, (b[1] - a[1]) / l];
    let head = (l * 0.35).clamp(4.0, 12.0);
    out.push(seg(a, b, width, colour));
    for side in [-1.0f32, 1.0] {
        // The head's barbs: back along the shaft, turned 30° to each side.
        let (c, s) = (0.866f32, 0.5 * side);
        let back = [-(d[0] * c - d[1] * s), -(d[0] * s + d[1] * c)];
        out.push(seg(b, [b[0] + back[0] * head, b[1] + back[1] * head], width, colour));
    }
}

/// The outline of a reach limited to the shape grown by `r`, in a box of `size`: each corner
/// moved out along the mean of its two sides' outward normals (a preview: the physics rounds
/// the corners).
fn grown(outline: &Outline, size: [f32; 2], r: f32) -> Vec<[f32; 2]> {
    match outline {
        Outline::Square => vec![[-r, -r], [size[0] + r, -r], [size[0] + r, size[1] + r], [-r, size[1] + r]],
        Outline::Circle => (0..64)
            .map(|k| {
                let a = k as f32 * std::f32::consts::TAU / 64.0;
                [size[0] * 0.5 + (size[0] * 0.5 + r) * a.cos(), size[1] * 0.5 + (size[1] * 0.5 + r) * a.sin()]
            })
            .collect(),
        Outline::Drawn(_) => {
            let p = outline.points(size);
            let n = p.len();
            let twice_area: f32 = (0..n).map(|i| p[i][0] * p[(i + 1) % n][1] - p[(i + 1) % n][0] * p[i][1]).sum();
            let turn = if twice_area >= 0.0 { 1.0 } else { -1.0 };
            let normal = |a: [f32; 2], b: [f32; 2]| {
                let l = dist(a, b).max(1e-6);
                [(b[1] - a[1]) / l * turn, -(b[0] - a[0]) / l * turn]
            };
            (0..n)
                .map(|i| {
                    let (before, after) = (normal(p[(i + n - 1) % n], p[i]), normal(p[i], p[(i + 1) % n]));
                    let m = [before[0] + after[0], before[1] + after[1]];
                    let l = m[0].hypot(m[1]).max(1e-6);
                    [p[i][0] + m[0] / l * r, p[i][1] + m[1] / l * r]
                })
                .collect()
        }
    }
}

/// The strokes of an Area in a box of `size`: the outline; with a force, eight arrows toward
/// its target (attraction) or away from it (repulsion) and the target's cross; with sorting, an
/// arrow along its axis in its direction; and, when `selected`, the reach preview — the square
/// or the grown shape a limited reach ends at, dashed (an unlimited reach has no line: the
/// label says it).
pub fn lines(spec: &Spec, size: [f32; 2], selected: bool) -> Vec<Stroke> {
    let mut out = Vec::new();
    if !(size[0] > 0.0 && size[1] > 0.0) {
        return out;
    }
    // The accent, as the old outline was whatever the Area's colour; grey while it is off.
    let colour = if spec.enabled { LINE } else { LINE_OFF };
    // The old outline: 1 px, 2 px while the Area is selected.
    closed(&mut out, &spec.outline.points(size), if selected { 2.0 } else { 1.0 }, colour);
    let centre = [size[0] * 0.5, size[1] * 0.5];
    let small = size[0].min(size[1]);
    if let Some(pull) = spec.pull {
        let t = spec.target.map_or(centre, |t| [centre[0] + t[0], centre[1] + t[1]]);
        let (near, far) = (small * 0.12, small * 0.36);
        for k in 0..8 {
            let a = (k as f32 + 0.5) * std::f32::consts::TAU / 8.0;
            let (inner, outer) = ([t[0] + near * a.cos(), t[1] + near * a.sin()], [t[0] + far * a.cos(), t[1] + far * a.sin()]);
            if pull.repel {
                arrow(&mut out, inner, outer, 1.5, colour);
            } else {
                arrow(&mut out, outer, inner, 1.5, colour);
            }
        }
        // The target: a cross.
        let c = (small * 0.04).clamp(3.0, 8.0);
        out.push(seg([t[0] - c, t[1]], [t[0] + c, t[1]], 2.0, colour));
        out.push(seg([t[0], t[1] - c], [t[0], t[1] + c], 2.0, colour));
    }
    if let Some(sort) = spec.sort {
        // Along the axis, near the bottom (horizontal) or the right (vertical) of the box.
        let (mut a, mut b) = if sort.vertical { ([size[0] * 0.9, size[1] * 0.15], [size[0] * 0.9, size[1] * 0.85]) } else { ([size[0] * 0.15, size[1] * 0.9], [size[0] * 0.85, size[1] * 0.9]) };
        if sort.reversed {
            std::mem::swap(&mut a, &mut b);
        }
        arrow(&mut out, a, b, 2.0, colour);
    }
    if selected {
        match spec.reach {
            Reach::Unlimited => {}
            Reach::Square(r) => {
                let h = size[0].max(size[1]) * 0.5 + r;
                dashed(&mut out, &[[centre[0] - h, centre[1] - h], [centre[0] + h, centre[1] - h], [centre[0] + h, centre[1] + h], [centre[0] - h, centre[1] + h]], 1.5, REACH);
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
        "Matching · No filter: the force moves nothing; sorting, size and immunity take every Sand".to_string()
    } else if status.is_empty() {
        format!("Matching · {}", spec.filter.trim())
    } else {
        format!("Matching · {} · {status}", spec.filter.trim())
    });
    if let Some(t) = spec.target {
        lines.push(format!("Target · {}, {} from the centre", super::number(t[0]), super::number(t[1])));
    }
    if let Some(s) = spec.sort {
        lines.push(format!("Sorting · {} {} · strength {}", if s.vertical { "Vertical" } else { "Horizontal" }, super::sort_arrow(s), super::number(s.strength)));
    }
    lines.push(format!("Depth · {}", super::number(spec.depth.unwrap_or(size[0].min(size[1])).clamp(*super::DEPTH.start(), *super::DEPTH.end()))));
    // Its Record changes on entry and on exit (quantity, Assertions, assignments), and what a
    // new Record made inside it starts with.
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

/// The old volume over every Area's shape: (128, 102, 217) at half opacity, drawn over the Area's
/// own colour whatever it is (`topology::areas`: the shape's material, alpha 0.5).
pub const VOLUME: [u8; 4] = [128, 102, 217, 128];

/// An Area's fill on the canvas as the old interface showed it, in a box of `size`: the old
/// volume over the Area's colour at its opacity (the default colour, [`super::page::DEFAULT_BACKGROUND`],
/// when it has none), as one colour — the two layers composed — on a Square's box or a Circle's
/// box rounded by half its smaller side. A drawn outline has no fill.
pub fn area_fill(spec: &Spec, size: [f32; 2]) -> (u32, f32) {
    let radius = if spec.outline == Outline::Circle { size[0].min(size[1]).max(0.0) * 0.5 } else { 0.0 };
    if matches!(spec.outline, Outline::Drawn(_)) {
        return (0, radius);
    }
    let c = spec.background.unwrap_or(super::page::DEFAULT_BACKGROUND);
    (over(VOLUME, c), radius)
}

/// The old behaviour summary's rows inside an Area (`topology::area_summary`): one per behaviour
/// — hole, force, Record changes, sorting, immunity, size — each cut to 35 characters, or "No
/// behaviors".
pub fn behaviours(spec: &Spec) -> Vec<String> {
    let mut rows = Vec::new();
    if spec.hole {
        rows.push("Hole · workspace below".to_string());
    }
    let filter = if spec.filter.trim().is_empty() { "general".to_string() } else { spec.filter.trim().to_string() };
    if let Some(p) = spec.pull.filter(|p| p.strength > 0.0) {
        rows.push(format!("{} · {}", if p.repel { "Repels" } else { "Attracts" }, if spec.filter.trim().is_empty() { "choose properties" } else { &filter }));
    }
    rows.extend(super::changes::summary(spec));
    if let Some(s) = spec.sort {
        rows.push(format!("Sorts · {} · {}", if s.vertical { "vertical" } else { "horizontal" }, if s.reversed { "reverse" } else { "forward" }));
    }
    if spec.immunity != lince_content::vocab::Immunity::None {
        rows.push(format!("Immunity · {}", super::immunity_name(spec.immunity)));
    }
    if (spec.scale - 1.0).abs() > 1e-4 {
        rows.push(format!("Size × {} · {filter}", super::number(spec.scale)));
    }
    if rows.is_empty() {
        rows.push(NO_BEHAVIOURS.to_string());
    }
    rows.into_iter().map(|r| compact(&r, ROW_CHARS)).collect()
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
    (size[0] * 0.9 / desired[0]).min(size[1] * 0.9 / desired[1].max(1.0)).clamp(0.0, 1.0)
}

/// Straight-alpha `top` over straight-alpha `under`, as a premultiplied colour.
fn over(top: [u8; 4], under: [u8; 4]) -> u32 {
    let (at, au) = (f32::from(top[3]) / 255.0, f32::from(under[3]) / 255.0);
    let a = at + au * (1.0 - at);
    if a <= 0.0 {
        return 0;
    }
    let ch = |i: usize| ((f32::from(top[i]) * at + f32::from(under[i]) * au * (1.0 - at)) / a).round().clamp(0.0, 255.0) as u8;
    rgba(ch(0), ch(1), ch(2), (a * 255.0).round() as u8)
}

/// Where the target handle's corner is in a box of `size` for a target offset.
fn handle_at(size: [f32; 2], target: Option<[f32; 2]>) -> [f32; 2] {
    let t = target.unwrap_or([0.0, 0.0]);
    [(size[0] * 0.5 + t[0] - HANDLE * 0.5).clamp(0.0, (size[0] - HANDLE).max(0.0)), (size[1] * 0.5 + t[1] - HANDLE * 0.5).clamp(0.0, (size[1] - HANDLE).max(0.0))]
}

/// The target offset the handle stands for at `fraction` of its track (the handle travels the
/// box less its own side).
fn target_at(size: [f32; 2], fraction: [f32; 2]) -> [f32; 2] {
    [(fraction[0] - 0.5) * (size[0] - HANDLE).max(0.0), (fraction[1] - 0.5) * (size[1] - HANDLE).max(0.0)]
}

/// The builder of an Area's element.
pub fn area(areas: Rc<Areas>, entry: Entry) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::Band(BAND);
        }
        let fill = LayoutStyle { dir: Dir::Free, ..LayoutStyle::default() }.w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0));
        let frame = w.node(root, NodeKind::Box, fill, Visual::NONE);
        let name = w.peek(entry.spec).map_or_else(|| Arc::<str>::from(super::UNNAMED), |s| s.name);
        w.semantics(frame, Semantics { role: Role::Group, name: Some(format!("Area {name}").into()), ..Default::default() });
        // The outline, the arrows and the reach preview.
        let (a, e) = (areas.clone(), entry.clone());
        w.effect(move |w| {
            let spec = w.get(e.spec);
            let size = w.item_size(item);
            let selected = w.with(a.selection, |s| s.contains(&item));
            // As the old interface drew them: the outline and the arrows in edit mode only; outside
            // it an Area is its colour.
            let strokes: Rc<[Stroke]> = if w.get(a.edit) { lines(&spec, size, selected).into() } else { Rc::from(Vec::new()) };
            let (tint, radius) = area_fill(&spec, size);
            w.untrack(|w| {
                w.set_strokes(frame, strokes);
                w.set_visual(frame, Visual { fill: tint, radius, ..Visual::NONE });
            });
        });
        // The old behaviour summary: a column of rows at the Area's middle, scaled to fit it,
        // built again when the Area or its box changes.
        let e = entry.clone();
        w.effect(move |w| {
            let spec = w.get(e.spec);
            let size = w.item_size(item);
            let rows = behaviours(&spec);
            let k = summary_scale(size, rows.len());
            let (bw, rh, gap) = (ROW_W * k, ROW_H * k, ROW_GAP * k);
            let bh = (rows.len() as f32 * (rh + gap) - gap).max(0.0);
            w.untrack(|w| {
                let band = w.node(frame, NodeKind::Box, LayoutStyle { free_pos: [(size[0] - bw) * 0.5, (size[1] - bh) * 0.5], gap: [0.0, gap], ..LayoutStyle::column().fixed(bw, bh) }, Visual::NONE);
                w.semantics(band, Semantics { role: Role::Group, name: Some("Area behaviors".into()), ..Default::default() });
                for r in rows {
                    let row = w.node(band, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fixed(rh)), Visual { fill: look::PANEL, border: k, border_colour: look::ACCENT, radius: 0.0, shadow: None });
                    let tint = w.node(row, NodeKind::Box, LayoutStyle { padding: [8.0 * k, 0.0, 8.0 * k, 0.0], ..LayoutStyle::row().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).align(Align::Start, Align::Centre).clip() }, Visual { fill: ROW_TINT, ..Visual::NONE });
                    w.label(tint, LayoutStyle::default(), look::text(look::BODY * k, look::INK), &r);
                }
            });
        });
        // The label: the name and the effects; under it, while selected, the summary.
        // The old label: at the Area's top-left corner, 12 px accent text on the panel background,
        // at most 240 px wide.
        // In edit mode only, as the outline.
        let plate = w.node(frame, NodeKind::Box, LayoutStyle { free_pos: [0.0, 0.0], max: [LABEL_MAX_W, f32::INFINITY], ..LayoutStyle::column() }.gap(2.0), Visual::NONE);
        let a = areas.clone();
        w.effect(move |w| {
            let on = w.get(a.edit);
            w.untrack(|w| w.set_visual(plate, Visual { fill: if on { PLATE } else { 0 }, ..Visual::NONE }));
        });
        let (a, e) = (areas.clone(), entry.clone());
        let label = w.bound_label(plate, LayoutStyle::default(), look::text(SMALL, LINE), move |w| if w.get(a.edit) { w.with(e.spec, |s| format!("{} · {}", s.name, s.effects()).into()) } else { Arc::from("") });
        w.semantics(label, Semantics { role: Role::Label, name: Some("Area effects".into()), ..Default::default() });
        let (a, e) = (areas.clone(), entry.clone());
        let more = w.bound_label(plate, LayoutStyle::default(), look::text(SMALL, MUTED), move |w| {
            if !w.with(a.selection, |s| s.contains(&item)) {
                return Arc::from("");
            }
            let size = w.item_size(item);
            let status = w.get(e.status);
            let standing = w.get(e.standing);
            w.with(e.spec, |s| {
                let mut text = summary(s, &status, size);
                // Whether its Record changes are enabled, in the status line's words.
                if s.changes_on && !s.changes.is_empty() {
                    text.push_str("\nRecord changes · ");
                    text.push_str(standing.title());
                }
                text.into()
            })
        });
        w.semantics(more, Semantics { role: Role::Label, name: Some("Area behaviour".into()), ..Default::default() });
        // The target's handle, while this Area's target is being placed (AR40–AR43): a track over
        // the whole box whose handle the Stage drags; each move sets the target, Escape puts
        // back the one it had and ends the tool.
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
                let track = w.node(frame, NodeKind::Box, LayoutStyle { dir: Dir::Free, ..LayoutStyle::default() }.w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)), Visual { fill: TINT, ..Visual::NONE });
                let thumb = w.owner_node(track, NodeKind::Box, LayoutStyle { free_pos: handle_at(size, before), ..LayoutStyle::default() }.fixed(HANDLE, HANDLE), Visual { fill: LINE, border: 2.0, border_colour: PLATE, radius: HANDLE * 0.5, shadow: None });
                w.semantics(track, Semantics { role: Role::Slider, name: Some("Area target".into()), ..Default::default() });
                let (a1, e1) = (a.clone(), e.clone());
                let on_move: ValueHandler = Rc::new(move |w: &mut World, _n, f: [f32; 2], _phase| {
                    let size = w.items.get(&e1.item).map_or([0.0, 0.0], |i| i.size);
                    let t = target_at(size, f);
                    a1.edit(w, e1.item, |s| s.target = Some(t));
                });
                let h = w.rows.handlers.entry(track).or_default();
                h.value = Some((ValueSpec { axes: [true, true], steps: [0, 0], thumb: Some(thumb) }, on_move));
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
    fn ar_an_areas_strokes_are_its_outline_its_arrows_and_its_reach() {
        let mut s = Spec::new(Outline::Square);
        assert_eq!(lines(&s, [200.0, 100.0], false).len(), 4, "the four sides");
        assert!(lines(&s, [0.0, 100.0], false).is_empty(), "no box yet");
        s.pull = Some(Pull { repel: false, newtonian: false, strength: 800.0 });
        // Eight arrows of three strokes and the target's cross.
        assert_eq!(lines(&s, [200.0, 100.0], false).len(), 4 + 8 * 3 + 2);
        s.sort = Some(Sorting { vertical: false, reversed: true, strength: 100.0 });
        let with_sort = lines(&s, [200.0, 100.0], false);
        assert_eq!(with_sort.len(), 4 + 8 * 3 + 2 + 3);
        // A reversed horizontal sort points left: its shaft ends left of where it starts.
        let shaft = with_sort[4 + 8 * 3 + 2];
        assert!(shaft.b[0] < shaft.a[0]);
        // The reach shows only while selected, dashed.
        s.reach = Reach::Square(50.0);
        assert_eq!(lines(&s, [200.0, 100.0], false).len(), with_sort.len());
        let selected = lines(&s, [200.0, 100.0], true);
        assert!(selected.len() > with_sort.len() && selected.len() <= with_sort.len() + 2 * MAX_DASHES);
        // The square's half-side is half the larger side plus the radius.
        assert!(selected.iter().any(|l| l.colour == REACH && (l.a[0] - (100.0 - 150.0)).abs() < 0.01));
    }

    #[test]
    fn ar_an_area_shows_the_old_volume_over_its_colour_and_its_behaviours() {
        // The default colour under the old volume: the same purple at three quarters.
        let s = Spec::new(Outline::Square);
        assert_eq!(area_fill(&s, [320.0, 320.0]), (rgba(128, 102, 217, 192), 0.0));
        assert_eq!(area_fill(&Spec::new(Outline::Circle), [320.0, 200.0]).1, 100.0);
        assert_eq!(behaviours(&s), vec![NO_BEHAVIOURS.to_string()]);
        let mut s = s;
        s.pull = Some(Pull { repel: true, newtonian: false, strength: 10.0 });
        s.sort = Some(Sorting { vertical: true, reversed: false, strength: 1.0 });
        assert_eq!(behaviours(&s), vec!["Repels · choose properties".to_string(), "Sorts · vertical · forward".to_string()]);
        // The old summary fits 90 % of a 320 px Area: 288 of its 304 px.
        assert!((summary_scale([320.0, 320.0], 1) * ROW_W - 288.0).abs() < 0.01);
    }

    #[test]
    fn ar_the_target_handle_and_the_fraction_agree() {
        let size = [300.0, 200.0];
        assert_eq!(target_at(size, [0.5, 0.5]), [0.0, 0.0]);
        let t = target_at(size, [1.0, 0.0]);
        assert_eq!(t, [(300.0 - HANDLE) * 0.5, -(200.0 - HANDLE) * 0.5]);
        assert_eq!(handle_at(size, Some(t)), [300.0 - HANDLE, 0.0]);
        assert_eq!(handle_at(size, None), [150.0 - HANDLE * 0.5, 100.0 - HANDLE * 0.5]);
    }

    #[test]
    fn ar_a_grown_drawn_outline_moves_every_corner_outwards() {
        let o = Outline::Drawn(vec![[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]].into());
        let g = grown(&o, [100.0, 100.0], 10.0);
        assert!(g[0][0] < 0.0 && g[0][1] < 0.0 && g[2][0] > 100.0 && g[2][1] > 100.0);
        // The same outline drawn the other way round grows the same way.
        let back = Outline::Drawn(vec![[-0.5, 0.5], [0.5, 0.5], [0.5, -0.5], [-0.5, -0.5]].into());
        let g = grown(&back, [100.0, 100.0], 10.0);
        assert!(g[0][0] < 0.0 && g[0][1] > 100.0);
    }
}
