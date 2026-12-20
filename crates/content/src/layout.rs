//! Content layout (`02c` §6.1–6.2, `05e` §4–6).
//!
//! Five linear passes over the marked part of an item's rows: natural width (bottom-up), set
//! width (top-down), natural height at the known widths (bottom-up), set height, place. Width
//! is always settled before height, because the height of text depends on its width (L2). A
//! clean subtree whose assigned size did not change is skipped with everything under it.
//! Layout never reads where the item is, the camera or a scroll offset (L1), which is why moving,
//! panning and scrolling never cause layout.
//!
//! What layout changes is recorded for painting: a node whose size changed repaints its paint
//! boundary; a paint boundary that only moved gets a new local transform (no repaint); any
//! other node that moved repaints its boundary (`02c` pass 5).

use crate::rows::{NodeIdx, NodeKind, dirty};
use crate::style::{Align, Dir, LayoutStyle, Overflow, Sizing};
use crate::text::TextLayout;
use crate::world::World;
use smallvec::SmallVec;
use std::sync::Arc;

/// Bits that mean "the natural size below may have changed".
const MEASURE_BITS: u8 = dirty::MEASURE | dirty::STRUCT | dirty::CHILD;

type Kids = SmallVec<[NodeIdx; 16]>;

#[inline]
fn pad_x(l: &LayoutStyle) -> f32 {
    l.padding[0] + l.padding[2]
}

#[inline]
fn pad_y(l: &LayoutStyle) -> f32 {
    l.padding[1] + l.padding[3]
}

#[inline]
fn clamp_axis(l: &LayoutStyle, axis: usize, v: f32) -> f32 {
    v.min(l.max[axis]).max(l.min[axis])
}

fn kids(w: &World, n: NodeIdx) -> Kids {
    w.rows.children(n).collect()
}

#[inline]
fn style(w: &World, n: NodeIdx) -> LayoutStyle {
    w.layout_of(n)
}

#[inline]
fn is_dirty(w: &World, n: NodeIdx) -> bool {
    w.rows.dirty[n as usize] & MEASURE_BITS != 0
}

/// The laid-out text of a text node at wrap width `wrap`, cached on the node. A layout that
/// broke no line serves every width at least as wide as its text.
pub fn text_layout(w: &mut World, n: NodeIdx, wrap: f32) -> Arc<TextLayout> {
    let Some(td) = w.rows.text.get(&n) else {
        return Arc::new(TextLayout::default());
    };
    if let Some(l) = &td.layout
        && (td.mono.is_some()
            || l.wrap == wrap
            || (wrap >= l.max_content && l.wrap >= l.max_content))
    {
        return l.clone();
    }
    let st = *w.styles.t(td.style);
    let text = td.text.clone();
    let spans = td.spans.clone();
    let faces = td.faces.clone();
    let l = Arc::new(match td.mono {
        Some(m) => w
            .text
            .mono_line(&text, &st, spans.as_deref().unwrap_or(&[]), m),
        None => w.text.label_styled(
            &text,
            &st,
            wrap,
            spans.as_deref().unwrap_or(&[]),
            faces.as_deref().unwrap_or(&[]),
        ),
    });
    w.stats.text_layouts += 1;
    if let Some(td) = w.rows.text.get_mut(&n) {
        td.layout = Some(l.clone());
    }
    l
}

/// A field's natural width (`wrap` none: its text with no soft break taken) or its height at
/// wrap width `wrap`.
fn field_measure(w: &mut World, n: NodeIdx, wrap: Option<f32>) -> f32 {
    let World { fields, text, .. } = w;
    match (fields.get_mut(&n), wrap) {
        (Some(f), Some(wr)) => {
            f.field.set_width(wr);
            f.field.height(text)
        }
        (Some(f), None) => f.field.natural_width(text),
        (None, _) => 0.0,
    }
}

/// Natural width of `n`, cached until something below it changes.
pub fn nat_w(w: &mut World, n: NodeIdx) -> f32 {
    let i = n as usize;
    let c = w.rows.cache[i];
    if c.nat_w_ok && !is_dirty(w, n) {
        return c.nat_w;
    }
    let l = style(w, n);
    let v = match l.size[0] {
        Sizing::Fixed(v) => v,
        _ => {
            let content = match w.rows.kind[i] {
                NodeKind::Text => text_layout(w, n, f32::INFINITY).max_content,
                NodeKind::Editable => field_measure(w, n, None),
                NodeKind::List => 0.0,
                _ => match w.image_width(n) {
                    Some(pw) => pw,
                    None => children_nat_w(w, n, &l),
                },
            };
            content + pad_x(&l)
        }
    };
    let v = clamp_axis(&l, 0, v);
    let c = &mut w.rows.cache[i];
    c.nat_w = v;
    c.nat_w_ok = true;
    v
}

fn children_nat_w(w: &mut World, n: NodeIdx, l: &LayoutStyle) -> f32 {
    let ks = kids(w, n);
    if ks.is_empty() {
        return 0.0;
    }
    let gaps = l.gap[0] * (ks.len() as f32 - 1.0);
    match l.dir {
        Dir::Row | Dir::Wrap => ks.iter().map(|&c| nat_w(w, c)).sum::<f32>() + gaps,
        Dir::Column => ks.iter().map(|&c| nat_w(w, c)).fold(0.0, f32::max),
        Dir::Free => ks
            .iter()
            .map(|&c| style(w, c).free_pos[0] + nat_w(w, c))
            .fold(0.0, f32::max),
        Dir::Grid { cols } => {
            let cols = cols.max(1) as f32;
            let cell = ks.iter().map(|&c| nat_w(w, c)).fold(0.0, f32::max);
            cols * cell + l.gap[0] * (cols - 1.0)
        }
    }
}

/// Assigns `width` to `n` and distributes its content width to the children.
pub fn set_w(w: &mut World, n: NodeIdx, width: f32) {
    let i = n as usize;
    let old = w.rows.lbox[i].w;
    w.rows.lbox[i].w = width;
    if old != width {
        w.layout_resized.insert(n);
    } else if !is_dirty(w, n) {
        return;
    }
    let l = style(w, n);
    let inner = (width - pad_x(&l)).max(0.0);
    match w.rows.kind[i] {
        NodeKind::Text | NodeKind::Editable => return,
        NodeKind::List => {
            for c in kids(w, n) {
                set_w(w, c, inner);
            }
            return;
        }
        _ => {}
    }
    let ks = kids(w, n);
    if ks.is_empty() {
        return;
    }
    let scroll_x = l.overflow[0] == Overflow::Scroll;
    let avail = if scroll_x { f32::INFINITY } else { inner };
    match l.dir {
        Dir::Row => {
            let mut widths: SmallVec<[f32; 16]> = SmallVec::new();
            let mut fixed = 0.0;
            let mut fills: SmallVec<[(usize, f32); 8]> = SmallVec::new();
            for (k, &c) in ks.iter().enumerate() {
                let cl = style(w, c);
                let wc = match cl.size[0] {
                    Sizing::Fixed(v) => clamp_axis(&cl, 0, v),
                    Sizing::Fit => nat_w(w, c).min(avail).max(cl.min[0]),
                    Sizing::Fill(weight) => {
                        fills.push((k, weight.max(0.0)));
                        if scroll_x { nat_w(w, c) } else { 0.0 }
                    }
                };
                if !matches!(cl.size[0], Sizing::Fill(_)) {
                    fixed += wc;
                }
                widths.push(wc);
            }
            if !scroll_x && !fills.is_empty() {
                let gaps = l.gap[0] * (ks.len() as f32 - 1.0);
                distribute(
                    w,
                    &ks,
                    &mut widths,
                    &fills,
                    (inner - fixed - gaps).max(0.0),
                    0,
                );
            }
            for (k, &c) in ks.iter().enumerate() {
                set_w(w, c, widths[k]);
            }
        }
        Dir::Column | Dir::Free => {
            for c in ks {
                let cl = style(w, c);
                let wc = match cl.size[0] {
                    Sizing::Fixed(v) => clamp_axis(&cl, 0, v),
                    Sizing::Fill(_) => {
                        clamp_axis(&cl, 0, if scroll_x { nat_w(w, c) } else { inner })
                    }
                    Sizing::Fit if l.align[0] == Align::Stretch && !scroll_x => {
                        clamp_axis(&cl, 0, inner)
                    }
                    Sizing::Fit => nat_w(w, c).min(avail).max(cl.min[0]),
                };
                set_w(w, c, wc);
            }
        }
        Dir::Wrap => {
            let mut ws: SmallVec<[f32; 16]> = SmallVec::new();
            for &c in &ks {
                let cl = style(w, c);
                let wc = match cl.size[0] {
                    Sizing::Fixed(v) => clamp_axis(&cl, 0, v),
                    Sizing::Fit | Sizing::Fill(_) => nat_w(w, c).min(avail).max(cl.min[0]),
                };
                ws.push(wc);
            }
            if !scroll_x {
                for (a, b) in wrap_lines(&ws, inner, l.gap[0]) {
                    let fills: SmallVec<[(usize, f32); 8]> = (a..b)
                        .filter_map(|k| match style(w, ks[k]).size[0] {
                            Sizing::Fill(weight) => Some((k, weight.max(0.0))),
                            _ => None,
                        })
                        .collect();
                    if fills.is_empty() {
                        continue;
                    }
                    let used: f32 = (a..b)
                        .filter(|k| !fills.iter().any(|f| f.0 == *k))
                        .map(|k| ws[k])
                        .sum::<f32>()
                        + l.gap[0] * (b - a - 1) as f32;
                    distribute(w, &ks, &mut ws, &fills, (inner - used).max(0.0), 0);
                }
            }
            for (k, &c) in ks.iter().enumerate() {
                set_w(w, c, ws[k]);
            }
        }
        Dir::Grid { cols } => {
            let cols = cols.max(1) as f32;
            let cell = ((inner - l.gap[0] * (cols - 1.0)) / cols).max(0.0);
            for c in ks {
                let cl = style(w, c);
                let wc = match cl.size[0] {
                    Sizing::Fixed(v) => clamp_axis(&cl, 0, v),
                    Sizing::Fill(_) => clamp_axis(&cl, 0, cell),
                    Sizing::Fit => nat_w(w, c).min(cell).max(cl.min[0]),
                };
                set_w(w, c, wc);
            }
        }
    }
}

/// The lines of a wrapping row: ranges of children whose widths `ws` fit in `inner` with `gap`
/// between them (a child wider than a line has a line of its own).
fn wrap_lines(ws: &[f32], inner: f32, gap: f32) -> SmallVec<[(usize, usize); 8]> {
    let mut out = SmallVec::new();
    let (mut start, mut x) = (0, 0.0);
    for (k, &wc) in ws.iter().enumerate() {
        if k > start && x + gap + wc > inner + 0.01 {
            out.push((start, k));
            start = k;
            x = wc;
        } else {
            x += if k > start { gap + wc } else { wc };
        }
    }
    if start < ws.len() {
        out.push((start, ws.len()));
    }
    out
}

/// The lines of wrapping row `n` at the widths its children were given.
fn wrap_lines_of(w: &World, ks: &[NodeIdx], inner: f32, gap: f32) -> SmallVec<[(usize, usize); 8]> {
    let ws: SmallVec<[f32; 16]> = ks.iter().map(|&c| w.rows.lbox[c as usize].w).collect();
    wrap_lines(&ws, inner, gap)
}

/// Shares `leftover` among the `Fill` children by weight, clamped to their min and max, with
/// redistribution among the unclamped (at most one round per child, `02c` pass 2).
fn distribute(
    w: &World,
    ks: &[NodeIdx],
    sizes: &mut [f32],
    fills: &[(usize, f32)],
    mut leftover: f32,
    axis: usize,
) {
    // A wrapping row has already packed each line using natural widths. A
    // share can expand a column, but taking back space its fixed children
    // need would paint (and hit) those children over the next control.
    // Plain rows and columns start their Fill allocations at zero.
    let mut open: SmallVec<[(usize, f32, f32); 8]> =
        fills.iter().map(|&(k, weight)| (k, weight, sizes[k])).collect();
    for _ in 0..fills.len() {
        if open.is_empty() {
            break;
        }
        let total: f32 = open.iter().map(|f| f.1).sum();
        let count = open.len() as f32;
        let share = |weight: f32| {
            if total > 0.0 {
                leftover * weight / total
            } else {
                leftover / count
            }
        };
        let mut adjustment = 0.0;
        for &(k, weight, floor) in &open {
            let request = share(weight);
            let cl = w.styles.l(w.rows.lstyle[ks[k] as usize]);
            let size = clamp_axis(cl, axis, request.max(floor));
            sizes[k] = size;
            adjustment += size - request;
        }
        if adjustment == 0.0 {
            break;
        }
        // A floor and a ceiling can bind in the same pass. Freeze only
        // the side that still binds after the remaining shares change.
        let mut taken = 0.0;
        open.retain(|&mut (k, weight, _)| {
            let delta = sizes[k] - share(weight);
            if (adjustment > 0.0 && delta > 0.0) || (adjustment < 0.0 && delta < 0.0) {
                taken += sizes[k];
                false
            } else {
                true
            }
        });
        leftover = (leftover - taken).max(0.0);
    }
}

/// Natural height of `n` at its assigned width.
pub fn nat_h(w: &mut World, n: NodeIdx) -> f32 {
    let i = n as usize;
    let width = w.rows.lbox[i].w;
    let c = w.rows.cache[i];
    if c.nat_h_ok && c.h_for_w == width && !is_dirty(w, n) {
        return c.nat_h;
    }
    let l = style(w, n);
    let v = match l.size[1] {
        Sizing::Fixed(v) => v,
        _ => {
            let inner_w = (width - pad_x(&l)).max(0.0);
            let content = match w.rows.kind[i] {
                NodeKind::Text => text_layout(w, n, inner_w).height,
                NodeKind::Editable => field_measure(w, n, Some(inner_w)),
                NodeKind::List => 0.0,
                _ => match w.image_aspect(n) {
                    Some(a) => inner_w * a,
                    None => children_nat_h(w, n, &l),
                },
            };
            content + pad_y(&l)
        }
    };
    let v = clamp_axis(&l, 1, v);
    let c = &mut w.rows.cache[i];
    c.nat_h = v;
    c.h_for_w = width;
    c.nat_h_ok = true;
    v
}

fn children_nat_h(w: &mut World, n: NodeIdx, l: &LayoutStyle) -> f32 {
    let ks = kids(w, n);
    if ks.is_empty() {
        return 0.0;
    }
    let gaps = l.gap[1] * (ks.len() as f32 - 1.0);
    match l.dir {
        Dir::Column => ks.iter().map(|&c| nat_h(w, c)).sum::<f32>() + gaps,
        Dir::Row => ks.iter().map(|&c| nat_h(w, c)).fold(0.0, f32::max),
        Dir::Wrap => {
            let inner = (w.rows.lbox[n as usize].w - pad_x(l)).max(0.0);
            let lines = wrap_lines_of(w, &ks, inner, l.gap[0]);
            let mut total = 0.0;
            for &(a, b) in &lines {
                total += ks[a..b].iter().map(|&c| nat_h(w, c)).fold(0.0, f32::max);
            }
            total + l.gap[1] * (lines.len().max(1) as f32 - 1.0)
        }
        Dir::Free => ks
            .iter()
            .map(|&c| style(w, c).free_pos[1] + nat_h(w, c))
            .fold(0.0, f32::max),
        Dir::Grid { cols } => {
            let cols = cols.max(1) as usize;
            let mut total = 0.0;
            let rows = ks.len().div_ceil(cols);
            for r in 0..rows {
                let row_h = ks[r * cols..((r + 1) * cols).min(ks.len())]
                    .iter()
                    .map(|&c| nat_h(w, c))
                    .fold(0.0, f32::max);
                total += row_h;
            }
            total + l.gap[1] * (rows as f32 - 1.0)
        }
    }
}

/// Assigns `height` to `n` and distributes its content height to the children.
pub fn set_h(w: &mut World, n: NodeIdx, height: f32) {
    let i = n as usize;
    let old = w.rows.lbox[i].h;
    w.rows.lbox[i].h = height;
    if old != height {
        w.layout_resized.insert(n);
    } else if !is_dirty(w, n) && !w.layout_resized.contains(&n) {
        return;
    }
    let l = style(w, n);
    let inner = (height - pad_y(&l)).max(0.0);
    match w.rows.kind[i] {
        NodeKind::Text | NodeKind::Editable => return,
        NodeKind::List => {
            crate::list::layout_rows(w, n);
            return;
        }
        _ => {}
    }
    let ks = kids(w, n);
    if ks.is_empty() {
        return;
    }
    let scroll_y = l.overflow[1] == Overflow::Scroll;
    let avail = if scroll_y { f32::INFINITY } else { inner };
    match l.dir {
        Dir::Column => {
            let mut hs: SmallVec<[f32; 16]> = SmallVec::new();
            let mut fixed = 0.0;
            let mut fills: SmallVec<[(usize, f32); 8]> = SmallVec::new();
            for (k, &c) in ks.iter().enumerate() {
                let cl = style(w, c);
                let hc = match cl.size[1] {
                    Sizing::Fixed(v) => clamp_axis(&cl, 1, v),
                    Sizing::Fit => nat_h(w, c).min(avail).max(cl.min[1]),
                    Sizing::Fill(weight) => {
                        fills.push((k, weight.max(0.0)));
                        if scroll_y { nat_h(w, c) } else { 0.0 }
                    }
                };
                if !matches!(cl.size[1], Sizing::Fill(_)) {
                    fixed += hc;
                }
                hs.push(hc);
            }
            if !scroll_y && !fills.is_empty() {
                let gaps = l.gap[1] * (ks.len() as f32 - 1.0);
                distribute(w, &ks, &mut hs, &fills, (inner - fixed - gaps).max(0.0), 1);
            }
            for (k, &c) in ks.iter().enumerate() {
                set_h(w, c, hs[k]);
            }
        }
        Dir::Row | Dir::Free => {
            for c in ks {
                let cl = style(w, c);
                let hc = match cl.size[1] {
                    Sizing::Fixed(v) => clamp_axis(&cl, 1, v),
                    Sizing::Fill(_) => {
                        clamp_axis(&cl, 1, if scroll_y { nat_h(w, c) } else { inner })
                    }
                    Sizing::Fit if l.align[1] == Align::Stretch && !scroll_y => {
                        clamp_axis(&cl, 1, inner)
                    }
                    Sizing::Fit => nat_h(w, c).min(avail).max(cl.min[1]),
                };
                set_h(w, c, hc);
            }
        }
        Dir::Wrap => {
            let inner_w = (w.rows.lbox[i].w - pad_x(&l)).max(0.0);
            for (a, b) in wrap_lines_of(w, &ks, inner_w, l.gap[0]) {
                let row_h = ks[a..b].iter().map(|&c| nat_h(w, c)).fold(0.0, f32::max);
                for &c in &ks[a..b] {
                    let cl = style(w, c);
                    let hc = match cl.size[1] {
                        Sizing::Fixed(v) => clamp_axis(&cl, 1, v),
                        Sizing::Fill(_) => clamp_axis(&cl, 1, row_h),
                        Sizing::Fit if l.align[1] == Align::Stretch => clamp_axis(&cl, 1, row_h),
                        Sizing::Fit => nat_h(w, c),
                    };
                    set_h(w, c, hc);
                }
            }
        }
        Dir::Grid { cols } => {
            let cols = cols.max(1) as usize;
            for r in 0..ks.len().div_ceil(cols) {
                let row = &ks[r * cols..((r + 1) * cols).min(ks.len())];
                let row_h = row.iter().map(|&c| nat_h(w, c)).fold(0.0, f32::max);
                for &c in row {
                    let cl = style(w, c);
                    let hc = match cl.size[1] {
                        Sizing::Fixed(v) => clamp_axis(&cl, 1, v),
                        Sizing::Fill(_) => row_h,
                        Sizing::Fit => nat_h(w, c),
                    };
                    set_h(w, c, hc);
                }
            }
        }
    }
}

fn offset(align: Align, free: f32) -> f32 {
    match align {
        Align::Centre => free * 0.5,
        Align::End => free,
        Align::Start | Align::Stretch => 0.0,
    }
}

/// Positions the children of `n` and records what moved. Visits only dirty or resized nodes,
/// and clears the layout bits of what it visits.
pub fn place(w: &mut World, n: NodeIdx, resized: bool) {
    let i = n as usize;
    let was_dirty = is_dirty(w, n);
    w.rows.dirty[i] &= !(MEASURE_BITS | dirty::PLACE);
    if !was_dirty && !resized {
        return;
    }
    let l = style(w, n);
    let b = w.rows.lbox[i];
    match w.rows.kind[i] {
        NodeKind::Text => return,
        NodeKind::Editable => {
            if w.rows.first[i] != crate::rows::NIL {
                crate::field_rows::place(w, n);
            }
            return;
        }
        NodeKind::List => {
            crate::list::place_rows(w, n);
            return;
        }
        _ => {}
    }
    if !w.terms.is_empty() && crate::term::place(w, n) {
        return;
    }
    let ks = kids(w, n);
    let (inner_w, inner_h) = ((b.w - pad_x(&l)).max(0.0), (b.h - pad_y(&l)).max(0.0));
    let (px, py) = (l.padding[0], l.padding[1]);
    match l.dir {
        Dir::Row => {
            let total: f32 = ks.iter().map(|&c| w.rows.lbox[c as usize].w).sum::<f32>()
                + l.gap[0] * (ks.len().max(1) as f32 - 1.0);
            let mut x = px + offset(l.align[0], (inner_w - total).max(0.0));
            for &c in &ks {
                let cb = w.rows.lbox[c as usize];
                set_pos(w, c, x, py + offset(l.align[1], inner_h - cb.h));
                x += cb.w + l.gap[0];
            }
        }
        Dir::Column => {
            let total: f32 = ks.iter().map(|&c| w.rows.lbox[c as usize].h).sum::<f32>()
                + l.gap[1] * (ks.len().max(1) as f32 - 1.0);
            let mut y = py + offset(l.align[1], (inner_h - total).max(0.0));
            for &c in &ks {
                let cb = w.rows.lbox[c as usize];
                set_pos(w, c, px + offset(l.align[0], inner_w - cb.w), y);
                y += cb.h + l.gap[1];
            }
        }
        Dir::Free => {
            for &c in &ks {
                let fp = style(w, c).free_pos;
                set_pos(w, c, px + fp[0], py + fp[1]);
            }
        }
        Dir::Wrap => {
            let lines = wrap_lines_of(w, &ks, inner_w, l.gap[0]);
            let heights: SmallVec<[f32; 8]> = lines
                .iter()
                .map(|&(a, b)| {
                    ks[a..b]
                        .iter()
                        .map(|&c| w.rows.lbox[c as usize].h)
                        .fold(0.0, f32::max)
                })
                .collect();
            let mut y = py;
            for (&(a, b), &row_h) in lines.iter().zip(&heights) {
                let line_w = ks[a..b]
                    .iter()
                    .map(|&c| w.rows.lbox[c as usize].w)
                    .sum::<f32>()
                    + l.gap[0] * (b - a - 1) as f32;
                let mut x = px + offset(l.align[0], (inner_w - line_w).max(0.0));
                for &c in &ks[a..b] {
                    let cb = w.rows.lbox[c as usize];
                    set_pos(w, c, x, y + offset(l.align[1], row_h - cb.h));
                    x += cb.w + l.gap[0];
                }
                y += row_h + l.gap[1];
            }
        }
        Dir::Grid { cols } => {
            let cols = cols.max(1) as usize;
            let cell = ((inner_w - l.gap[0] * (cols as f32 - 1.0)) / cols as f32).max(0.0);
            let mut y = py;
            for r in 0..ks.len().div_ceil(cols) {
                let row = &ks[r * cols..((r + 1) * cols).min(ks.len())];
                let row_h = row
                    .iter()
                    .map(|&c| w.rows.lbox[c as usize].h)
                    .fold(0.0, f32::max);
                for (k, &c) in row.iter().enumerate() {
                    set_pos(w, c, px + k as f32 * (cell + l.gap[0]), y);
                }
                y += row_h + l.gap[1];
            }
        }
    }
    for c in ks {
        let r = w.layout_resized.contains(&c);
        place(w, c, r);
    }
}

/// Moves a node inside its parent. A paint boundary only gets a new local transform; any other
/// node repaints the boundary that draws it.
pub fn set_pos(w: &mut World, c: NodeIdx, x: f32, y: f32) {
    let b = &mut w.rows.lbox[c as usize];
    if b.x == x && b.y == y {
        return;
    }
    b.x = x;
    b.y = y;
    w.moved(c);
}

/// Lays out an item from its root at `size`. An axis whose root style is `Fit` takes the
/// content's natural size; the other takes the configured size. Returns the root's size.
pub fn layout_root(w: &mut World, root: NodeIdx, size: [f32; 2]) -> [f32; 2] {
    w.layout_resized.clear();
    let l = style(w, root);
    let width = match l.size[0] {
        Sizing::Fit => nat_w(w, root),
        Sizing::Fixed(v) => v,
        Sizing::Fill(_) => size[0],
    };
    set_w(w, root, width);
    let height = match l.size[1] {
        Sizing::Fit => nat_h(w, root),
        Sizing::Fixed(v) => v,
        Sizing::Fill(_) => size[1],
    };
    set_h(w, root, height);
    place(w, root, true);
    for n in std::mem::take(&mut w.layout_resized) {
        w.resized(n);
    }
    w.stats.layouts += 1;
    [width, height]
}

/// Lays out one detached subtree (a list row) at a width; its height is its natural height,
/// or `height` when given.
pub fn layout_subtree(w: &mut World, n: NodeIdx, width: f32, height: Option<f32>) -> f32 {
    let saved = std::mem::take(&mut w.layout_resized);
    set_w(w, n, width);
    let h = height.unwrap_or_else(|| nat_h(w, n));
    set_h(w, n, h);
    place(w, n, true);
    for x in std::mem::replace(&mut w.layout_resized, saved) {
        w.resized(x);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rows::NodeKind;
    use crate::style::Visual;

    #[test]
    fn wrapping_columns_keep_wide_fields_clear_of_the_next_button() {
        let mut w = crate::world::tests::world();
        let root = w
            .rows
            .alloc(NodeKind::Box, 1, Default::default(), Default::default());
        w.set_layout(root, LayoutStyle::wrap().w(Sizing::Fill(1.0)).gaps(8.0, 6.0));
        let mut field = |width: f32, cap: f32| {
            let column = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)).max_w(cap),
                Visual::NONE,
            );
            let input = w.node(
                column,
                NodeKind::Box,
                LayoutStyle::default().fixed(width, 30.0),
                Visual::NONE,
            );
            (column, input)
        };
        let (short, _) = field(60.0, 140.0);
        let (wide, cavities) = field(260.0, 300.0);
        let author = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::default().fixed(96.0, 30.0),
            Visual::NONE,
        );
        for (width, short_width, wide_width, button_y) in [
            (480.0, 108.0, 260.0, 0.0),
            (340.0, 72.0, 260.0, 36.0),
            (540.0, 140.0, 288.0, 0.0),
        ] {
            layout_root(&mut w, root, [width, 400.0]);
            let b = |n: NodeIdx| w.rows.lbox[n as usize];
            assert_eq!(b(short).w, short_width);
            assert_eq!(b(wide).w, wide_width);
            assert!(b(wide).w >= b(cavities).w);
            assert_eq!(b(author).y, button_y);
            assert!(b(author).x + b(author).w <= width);
            if button_y == 0.0 {
                assert!(b(wide).x + b(cavities).w + 8.0 <= b(author).x);
            }
        }
    }

    /// A wrapping row puts children on a line while they fit, then starts a new line; a Fill child
    /// takes what is left of its line; lines are `gap[1]` apart.
    #[test]
    fn a_wrapping_row_breaks_lines_and_fills_the_rest_of_a_line() {
        let mut w = crate::world::tests::world();
        let root = w
            .rows
            .alloc(NodeKind::Box, 1, Default::default(), Default::default());
        w.set_layout(root, LayoutStyle::column().w(Sizing::Fill(1.0)));
        let row = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::wrap().w(Sizing::Fill(1.0)).gaps(8.0, 6.0),
            Visual::NONE,
        );
        let kids: Vec<NodeIdx> = (0..3)
            .map(|_| {
                w.node(
                    row,
                    NodeKind::Box,
                    LayoutStyle::default().fixed(40.0, 20.0),
                    Visual::NONE,
                )
            })
            .collect();
        let fill = w.node(
            row,
            NodeKind::Box,
            LayoutStyle::default()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fixed(10.0))
                .min_w(30.0),
            Visual::NONE,
        );
        let size = layout_root(&mut w, root, [100.0, 400.0]);
        let b = |n: NodeIdx| w.rows.lbox[n as usize];
        assert_eq!((b(kids[0]).x, b(kids[0]).y), (0.0, 0.0));
        assert_eq!((b(kids[1]).x, b(kids[1]).y), (48.0, 0.0));
        assert_eq!((b(kids[2]).x, b(kids[2]).y), (0.0, 26.0));
        assert_eq!((b(fill).x, b(fill).y, b(fill).w), (48.0, 26.0, 52.0));
        assert_eq!(b(row).h, 46.0);
        assert_eq!(size[0], 100.0);
    }
}
