//! Shared readouts. Each cell can wrap without moving the other
//! column. Action rows have one keyboard stop and one full-width hit target.
use super::{
    BODY, BUTTON_MIN_H, CHOICE_PAD, DIVIDER, INK, LINE, MUTED, ROW_GAP, SMALL, choice, make_button,
    report, text,
};
use lince_content::{
    reactive::RtExt,
    rows::{NodeIdx, NodeKind, Role, Semantics},
    style::{Align, LayoutStyle, Sizing, Visual},
    world::World,
};
use std::sync::Arc;

fn line() -> LayoutStyle {
    LayoutStyle::row()
        .w(Sizing::Fill(1.))
        .min_h(BUTTON_MIN_H)
        .pad_xy(CHOICE_PAD[0], CHOICE_PAD[1] - LINE)
        .gap(ROW_GAP[0])
        .align(Align::Start, Align::Centre)
}

/// Children of a row, each with a share of the available width. Use the
/// same weights for the header and the body so wrapping keeps them aligned.
pub fn table_cells<const N: usize>(w: &mut World, row: NodeIdx, weights: [f32; N]) -> [NodeIdx; N] {
    weights.map(|weight| {
        w.node(
            row,
            NodeKind::Box,
            super::column_layout()
                .w(Sizing::Fill(weight))
                .gap(ROW_GAP[1]),
            Visual::NONE,
        )
    })
}

const READING_COLUMNS: [f32; 2] = [2., 1.];

/// Header for a name and reading, with the same marker gutter as data_row.
pub fn table_header(w: &mut World, parent: NodeIdx, name: &str, value: &str) -> NodeIdx {
    let row = w.node(
        parent,
        NodeKind::Box,
        line(),
        Visual {
            border: LINE,
            ..Visual::NONE
        },
    );
    w.node(
        row,
        NodeKind::Box,
        LayoutStyle::default().fixed(3., BODY),
        Visual::NONE,
    );
    for (cell, title) in table_cells(w, row, READING_COLUMNS)
        .into_iter()
        .zip([name, value])
    {
        let n = w.label(
            cell,
            LayoutStyle::default().w(Sizing::Fill(1.)),
            text(SMALL, MUTED),
            title,
        );
        w.semantics(
            n,
            Semantics {
                role: Role::Label,
                name: Some(title.into()),
                ..Default::default()
            },
        );
    }
    row
}

/// A selectable row. The accessible name identifies the object; the value
/// follows the reading, including its unit, independently of the selection.
pub fn data_row(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    reading: impl FnMut(&mut World) -> Arc<str> + 'static,
    selected: impl Fn(&mut World) -> bool + 'static,
    choose: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let row = w.node(parent, NodeKind::Box, line(), Visual::NONE);
    make_button(w, row, Some(name.into()), choose);
    choice(w, row, selected, |_| false, |_, _| {});
    let [name_cell, value_cell] = table_cells(w, row, READING_COLUMNS);
    w.label(
        name_cell,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        text(BODY, INK),
        name,
    );
    let value = w.memo(reading);
    w.bound_label(
        value_cell,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        text(BODY, INK),
        move |w| w.read(value),
    );
    w.effect(move |w| {
        let text = w.read(value);
        if let Some(sem) = w.rows.semantics.get_mut(&row) {
            sem.value = Some(text);
            w.sem_dirty.insert(row);
        }
    });
    row
}

/// A live status and optional real fraction. No made-up percentage for an
/// indeterminate job. Keep the text readable and copyable on either surface.
pub fn progress(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    state: impl FnMut(&mut World) -> (Arc<str>, Option<(u64, u64)>) + 'static,
) -> NodeIdx {
    let state = w.memo(state);
    let status = report(w, parent, name, move |w| {
        let (note, amount) = w.read(state);
        match amount {
            Some((done, total)) if total > 0 => format!("{note} · {done} / {total}").into(),
            _ => note,
        }
    });
    let track = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row().w(Sizing::Fill(1.)).h(Sizing::Fixed(4.)),
        Visual {
            fill: DIVIDER,
            ..Visual::NONE
        },
    );
    let done = w.node(
        track,
        NodeKind::Box,
        LayoutStyle::default(),
        Visual {
            fill: INK,
            ..Visual::NONE
        },
    );
    let left = w.node(track, NodeKind::Box, LayoutStyle::default(), Visual::NONE);
    w.effect(move |w| {
        let amount = w.read(state).1.filter(|&(_, total)| total > 0);
        let height = if amount.is_some() { 4. } else { 0. };
        w.set_layout(
            track,
            LayoutStyle::row()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fixed(height))
                .clip(),
        );
        let Some((done_count, total)) = amount else {
            return;
        };
        let fraction = done_count.min(total) as f32 / total as f32;
        for (part, weight) in [(done, fraction), (left, 1. - fraction)] {
            let width = if weight > 0. {
                Sizing::Fill(weight)
            } else {
                Sizing::Fixed(0.)
            };
            w.set_layout(part, LayoutStyle::default().w(width).h(Sizing::Fill(1.)));
        }
    });
    status
}
