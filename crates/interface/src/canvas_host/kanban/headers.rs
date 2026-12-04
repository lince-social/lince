//! The columns' headers, one above each column Area, as the old board's header Castles were
//! (`kanban/headers.rs` at `51684cbe`): on a store board seven items, the board's own item the
//! first column's and six header items; on a Canvas-made board the board's item is the strip of
//! all seven. A header is the column's
//! name and its entry quantity ("Todo: -1"), "+" (a blank Record in this column: the column's
//! entry quantity and Assertions, and "task"), the engine (the column's Area on the edit panel)
//! and the count of the board's Records in the column ("3 records").
//!
//! In a strip a header is as wide as its column's Area and follows its size; the counts are derived from
//! the board's rows and the columns' memberships, so they change only when those do.
use super::live::{Live, selected, source_rows};
use lince_components::kanban::COLUMNS;
use lince_content::bus::Value as CellValue;
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use lince_controls::icon::{self, Icon};
use lince_controls::look;
use std::rc::Rc;
use std::sync::Arc;

/// The old header's type: the title at 18 px on a 1.4 line, the count at 13 px.
const TITLE: f32 = 18.0;
const TITLE_LINE: f32 = 1.4;
const COUNT: f32 = 13.0;
/// The old header Castle's padding and gaps, and its first row's least height.
const PAD: f32 = 8.0;
const GAP: f32 = 4.0;
const ROW_MIN: f32 = 40.0;

/// The board's own item: the strip of all seven headers (a board made by the Canvas), or, for a
/// board whose headers are items of their own (`alone`, the store's), only the first column's,
/// as the old board's owner Sand was.
pub(super) fn builder(shared: Rc<Live>, alone: bool) -> Builder {
    Rc::new(move |w: &mut World, item, root| {
        let strip = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::row().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)),
            Visual::NONE,
        );
        w.semantics(
            strip,
            Semantics {
                role: Role::Group,
                name: Some("Kanban".into()),
                ..Default::default()
            },
        );
        let shown = if alone { 1 } else { COLUMNS.len() };
        for (index, (name, _, _)) in COLUMNS.into_iter().enumerate().take(shown) {
            header(w, strip, &shared, index + 1, name, !alone);
        }
        if alone {
            follow_width(w, item, &shared, 1);
        }
    })
}

/// The header of column `slot` as an item of its own, one of the board's header Sands.
pub(super) fn single(shared: Rc<Live>, slot: usize) -> Builder {
    Rc::new(move |w: &mut World, item, root| {
        let Some((name, _, _)) = slot.checked_sub(1).and_then(|i| COLUMNS.get(i)) else {
            return;
        };
        let strip = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::row().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)),
            Visual::NONE,
        );
        header(w, strip, &shared, slot, name, false);
        follow_width(w, item, &shared, slot);
    })
}

/// Header item `item` as wide as its column's Area, as the old board kept each header Sand: when
/// the column is resized, the header is too (from its top-left corner, as the Area grows from
/// its own; saved as a resize is).
fn follow_width(w: &mut World, item: ItemId, shared: &Rc<Live>, slot: usize) {
    let s = shared.clone();
    w.effect(move |w| {
        let Some(width) = column(w, &s, slot).map(|(column, _)| w.item_size(column)[0]) else {
            return;
        };
        let own = w.item_size(item);
        if width > 0.0
            && own[1] > 0.0
            && (width - own[0]).abs() > 0.5
            && let Some(adder) = w
                .ext::<crate::store::Placing>()
                .and_then(|p| p.adder.clone())
        {
            adder.resize(item, [width, own[1]]);
        }
    });
}

/// The Area of column `slot` while it is placed, with its entry in the Areas' list.
fn column(
    w: &mut World,
    shared: &Live,
    slot: usize,
) -> Option<(ItemId, lince_workspace::areas::Entry)> {
    let item = *w.get(shared.members).placements.get(&slot)?;
    let entry = crate::areas::install(w).entry(item)?;
    Some((item, entry))
}

/// One column's header under `strip`: in a strip (`in_strip`) as wide as its column's Area; as an
/// item of its own, the item's width.
fn header(
    w: &mut World,
    strip: lince_content::rows::NodeIdx,
    shared: &Rc<Live>,
    slot: usize,
    fallback: &'static str,
    in_strip: bool,
) {
    let cell_style = |width: Option<f32>| {
        LayoutStyle::column()
            .w(width.map_or(Sizing::Fill(1.0), Sizing::Fixed))
            .h(Sizing::Fill(1.0))
            .pad(PAD)
            .gap(GAP)
            .clip()
    };
    let cell = w.node(
        strip,
        NodeKind::Box,
        cell_style(in_strip.then_some(super::COLUMN[0])),
        look::castle_visual(),
    );
    w.semantics(
        cell,
        Semantics {
            role: Role::Group,
            name: Some(format!("{fallback} header").into()),
            ..Default::default()
        },
    );
    if in_strip {
        let s = shared.clone();
        let mut width = super::COLUMN[0];
        w.effect(move |w| {
            let now =
                column(w, &s, slot).map_or(super::COLUMN[0], |(item, _)| w.item_size(item)[0]);
            if now > 0.0 && now != width {
                width = now;
                w.untrack(|w| w.set_layout(cell, cell_style(Some(now))));
            }
        });
    }
    let row = w.node(
        cell,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.0))
            .min_h(ROW_MIN)
            .gap(GAP)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let s = shared.clone();
    let title = w.bound_label(
        row,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        lince_content::style::TextStyle {
            line_height: TITLE_LINE,
            ..look::text(TITLE, look::INK)
        },
        move |w| match column(w, &s, slot) {
            Some((_, entry)) => w.with(entry.spec, |spec| {
                let quantity = if spec.changes.enter.quantity.trim().is_empty() {
                    "—"
                } else {
                    spec.changes.enter.quantity.trim()
                };
                Arc::from(format!("{}: {quantity}", spec.name))
            }),
            None => Arc::from(fallback),
        },
    );
    w.semantics(
        title,
        Semantics {
            role: Role::Label,
            name: Some(format!("{fallback} column").into()),
            ..Default::default()
        },
    );
    let s = shared.clone();
    icon::icon_button(
        w,
        row,
        Icon::Plus,
        &format!("Create a blank Record in the {fallback} column"),
        move |w| add(w, &s, slot),
    );
    let s = shared.clone();
    icon::icon_button(
        w,
        row,
        Icon::Engine,
        &format!("Configure the {fallback} column and all its behaviors"),
        move |w| configure(w, &s, slot),
    );
    let s = shared.clone();
    let count = w.bound_label(
        cell,
        LayoutStyle::default(),
        look::text(COUNT, look::INK),
        move |w| {
            let members = w.get(s.members);
            let n = w.get(s.feed).map_or(0, |(board, sub)| {
                source_rows(w, board, sub)
                    .into_iter()
                    .filter(|(_, record)| selected(&members, *record) == Some(slot))
                    .count()
            });
            Arc::from(format!("{n} records"))
        },
    );
    w.semantics(
        count,
        Semantics {
            role: Role::Label,
            name: Some(format!("{fallback} count").into()),
            ..Default::default()
        },
    );
}

/// A blank Record in column `slot`, as the old board made it: the column's entry quantity (an
/// operation applied to 0) and its entry Assertions with "task", less those it retracts.
fn add(w: &mut World, shared: &Live, slot: usize) {
    let Some((_, entry)) = column(w, shared, slot) else {
        return;
    };
    let Some(spec) = w.peek(entry.spec) else {
        return;
    };
    let enter = &spec.changes.enter;
    let Some(quantity) = from_zero(&enter.quantity) else {
        return;
    };
    let mut tags: Vec<String> = enter
        .assert
        .iter()
        .map(|t| t.to_string())
        .chain(std::iter::once("task".to_string()))
        .filter(|t| !enter.retract.iter().any(|r| **r == **t))
        .collect();
    tags.sort();
    tags.dedup();
    let mut values = Vec::new();
    if let Some(q) = w.schema.id("quantity") {
        values.push((
            q,
            if quantity.fract() == 0.0 && quantity.abs() < 9.0e15 {
                CellValue::Int(quantity as i64)
            } else {
                CellValue::Float(quantity)
            },
        ));
    }
    if let Some(c) = w.schema.id("concept") {
        values.extend(tags.into_iter().map(|t| (c, CellValue::Text(t.into()))));
    }
    w.create_record(values);
}

/// A crossing's quantity operation applied to 0: "-1" or "=-1" sets it, "+=2", "-=2", "*=2" and
/// "/=2" change it; empty leaves 0. `None` for what does not read.
fn from_zero(op: &str) -> Option<f64> {
    let op = op.trim();
    if op.is_empty() {
        return Some(0.0);
    }
    let (sign, rest) = match op.get(..2) {
        Some("+=") => (1.0, &op[2..]),
        Some("-=") => (-1.0, &op[2..]),
        Some("*=" | "/=") => {
            return op[2..]
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(|_| 0.0);
        }
        _ => (1.0, op.strip_prefix('=').unwrap_or(op)),
    };
    rest.trim()
        .parse::<f64>()
        .ok()
        .map(|v| sign * v)
        .filter(|v| v.is_finite())
}

/// The column's Area on the edit panel's Areas tab, in edit mode.
fn configure(w: &mut World, shared: &Live, slot: usize) {
    let Some((item, _)) = column(w, shared, slot) else {
        return;
    };
    let Some(placing) = w.ext::<crate::store::Placing>() else {
        return;
    };
    let areas = crate::areas::install(w);
    w.set(areas.chosen, Some(item));
    w.select(vec![item]);
    w.set(
        placing.workspace.panel_state().tab,
        lince_workspace::edit::Tab::Areas,
    );
    placing.workspace.set_edit_mode(w, true);
    w.set_edit_mode(true);
}

#[cfg(test)]
mod tests {
    use super::from_zero;

    /// A column's entry quantity read as the value a blank Record starts with.
    #[test]
    fn an_entry_quantity_applied_to_zero() {
        assert_eq!(from_zero("-1"), Some(-1.0));
        assert_eq!(from_zero("2"), Some(2.0));
        assert_eq!(from_zero(""), Some(0.0));
        assert_eq!(from_zero("+=3"), Some(3.0));
        assert_eq!(from_zero("-=3"), Some(-3.0));
        assert_eq!(from_zero("*=3"), Some(0.0));
        assert_eq!(from_zero("x"), None);
    }
}
