//! Dragging a row of the assertion view to another place (A30–A33).
//!
//! A press held on a row, or on its title, hears the pointer through Content's held press
//! (`World::on_held`). Past 5 px of travel the row under the pointer shows a 3 px line at its
//! top (the dragged row drops before it) or at its bottom (after it, from its middle down).
//! Releasing moves the row there: the displayed order becomes the manual order and the status
//! says "Order changed · Renumber to save"; nothing is saved (A31). A drop in place changes
//! nothing. A press the Stage takes away ends the drag with no change (A32), and no drag starts
//! while numbers are being saved (A33).
//!
//! The rows are the list's: every row is [`ROW_H`] high and row `i` starts at `i * ROW_H` of the
//! list's content, so the row under the pointer comes from the pressed row's index, the height
//! of the press in it and the travel — no hit test and nothing per frame. The line is two
//! strokes at most, repainted only for the row that gains it and the row that loses it.

use lince_content::held::Held;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::world::{Stroke, World};
use std::cell::Cell;
use std::rc::Rc;

/// A row's height in the list, logical px (the list's `row_h`): the product's 36 px row and the 6 px
/// under it.
pub(super) const ROW_H: f32 = 42.0;
/// The space under each row, inside its height.
pub(super) const ROW_GAP: f32 = 6.0;
/// The travel after which a held press drags its row (A30), in the item's units.
const TRAVEL: f32 = 5.0;
/// The drop line's width (A30).
const LINE: f32 = 3.0;

/// The drag of one view.
pub(super) struct RowDrag {
    /// The row a press is held on and the height of the press in it.
    press: Cell<Option<(usize, f32)>>,
    /// Where the dragged row would drop: the row under the pointer, and after it (`true`) or
    /// before it. None until the press has travelled.
    pub target: Signal<Option<(u32, bool)>>,
    /// A drag ended at the release whose click comes next: that click does nothing.
    swallow: Cell<bool>,
}

impl RowDrag {
    pub fn new(w: &mut World) -> RowDrag {
        RowDrag { press: Cell::new(None), target: w.signal(None), swallow: Cell::new(false) }
    }

    /// Whether the click that follows a release belongs to a drag that just ended (and so opens
    /// nothing). Asked once per click.
    pub fn swallowed(&self) -> bool {
        self.swallow.replace(false)
    }
}

/// Where a pointer `y` px down the list's content points among `count` rows: the row under it
/// and whether it is in the row's lower half.
pub(super) fn target_at(y: f32, count: usize) -> Option<(u32, bool)> {
    if count == 0 || !y.is_finite() {
        return None;
    }
    let last = count - 1;
    let over = ((y / ROW_H).floor().max(0.0) as usize).min(last);
    let after = y - over as f32 * ROW_H >= ROW_H * 0.5;
    Some((over as u32, after))
}

/// The place row `from` takes among the others when dropped at `target`, or `None` for a drop
/// in place: the index it has once it was taken out and put back.
pub(super) fn dropped_at(from: usize, target: (u32, bool), count: usize) -> Option<usize> {
    if from >= count {
        return None;
    }
    let before = (target.0 as usize + usize::from(target.1)).min(count);
    if before == from || before == from + 1 {
        return None;
    }
    Some(if before > from { before - 1 } else { before })
}

/// What a view gives the drag: how many rows it shows, whether a drag may start, and the move.
pub(super) struct Hooks {
    pub count: Rc<dyn Fn(&mut World) -> usize>,
    /// False while numbers are being saved (A33).
    pub allowed: Rc<dyn Fn(&mut World) -> bool>,
    /// Row `from` goes to place `to` (A31).
    pub moved: Rc<dyn Fn(&mut World, usize, usize)>,
}

/// Row `row` of the list, showing the Record at `index`, is dragged by a press held on any of
/// `handles` (the row itself, its title), and shows the drop line while it is the target.
pub(super) fn install(w: &mut World, row: NodeIdx, handles: &[NodeIdx], index: Signal<u32>, drag: &Rc<RowDrag>, hooks: &Rc<Hooks>) {
    for &handle in handles {
        let (d, h) = (drag.clone(), hooks.clone());
        w.on_held(
            handle,
            Rc::new(move |w: &mut World, n: NodeIdx, held: Held| match held {
                Held::Begin { point } => {
                    d.swallow.set(false);
                    d.press.set(None);
                    if !(h.allowed)(w) {
                        return;
                    }
                    // The press's height in the row: the handle's own box lies in the row's.
                    let offset = match (w.region_of(n), w.region_of(row)) {
                        (Some((_, a, hb)), Some((_, b, rb))) if a == b => hb[1] - rb[1],
                        _ => 0.0,
                    };
                    let i = w.peek(index).unwrap_or(0) as usize;
                    d.press.set(Some((i, (point[1] + offset).clamp(0.0, ROW_H))));
                }
                Held::Move { travel } => {
                    let Some((i, y0)) = d.press.get() else { return };
                    let dragging = w.peek(d.target).flatten().is_some();
                    if !dragging && travel[0] * travel[0] + travel[1] * travel[1] < TRAVEL * TRAVEL {
                        return;
                    }
                    let count = (h.count)(w);
                    let target = target_at(i as f32 * ROW_H + y0 + travel[1], count);
                    if w.peek(d.target).flatten() != target {
                        w.set(d.target, target);
                    }
                }
                Held::End { released } => {
                    let Some((i, _)) = d.press.take() else { return };
                    let Some(target) = w.peek(d.target).flatten() else { return };
                    w.set(d.target, None);
                    // The release that ends a drag is no click on the title (the row itself has
                    // no click to swallow).
                    d.swallow.set(released && n != row);
                    if !released || !(h.allowed)(w) {
                        return;
                    }
                    let count = (h.count)(w);
                    if let Some(to) = dropped_at(i, target, count) {
                        (h.moved)(w, i, to);
                    }
                }
            }),
        );
    }
    // The drop line: on this row only while it is the target.
    let target = drag.target;
    let mine = w.memo(move |w| {
        let i = w.get(index);
        w.get(target).filter(|t| t.0 == i).map(|t| t.1)
    });
    w.effect(move |w| {
        let strokes: Rc<[Stroke]> = match w.read(mine) {
            Some(after) if w.rows.is_live(row) => {
                let width = w.rows.lbox[row as usize].w;
                // The row's top or bottom edge, as the product's 3 px accent border.
                let y = if after { ROW_H - ROW_GAP - LINE * 0.5 } else { LINE * 0.5 };
                Rc::from(vec![Stroke { a: [0.0, y], b: [width, y], width: LINE, colour: crate::kit::ACCENT }])
            }
            _ => Rc::from(Vec::new()),
        };
        if w.rows.is_live(row) {
            w.set_strokes(row, strokes);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pointer_names_the_row_under_it_and_its_half() {
        assert_eq!(target_at(0.0, 3), Some((0, false)));
        assert_eq!(target_at(ROW_H * 0.5 - 0.1, 3), Some((0, false)));
        assert_eq!(target_at(ROW_H * 0.5, 3), Some((0, true)));
        assert_eq!(target_at(85.0, 3), Some((2, false)));
        // Above the first row and below the last: the ends.
        assert_eq!(target_at(-30.0, 3), Some((0, false)));
        assert_eq!(target_at(500.0, 3), Some((2, true)));
        assert_eq!(target_at(10.0, 0), None);
    }

    #[test]
    fn a_drop_moves_the_row_and_a_drop_in_place_does_nothing() {
        // Row 1 of four, dropped on itself or on the edges it already touches.
        assert_eq!(dropped_at(1, (1, false), 4), None);
        assert_eq!(dropped_at(1, (1, true), 4), None);
        assert_eq!(dropped_at(1, (0, true), 4), None);
        assert_eq!(dropped_at(1, (2, false), 4), None);
        // Before the first, after the last, and past its neighbour.
        assert_eq!(dropped_at(1, (0, false), 4), Some(0));
        assert_eq!(dropped_at(1, (3, true), 4), Some(3));
        assert_eq!(dropped_at(1, (2, true), 4), Some(2));
        assert_eq!(dropped_at(3, (1, false), 4), Some(1));
        assert_eq!(dropped_at(9, (1, false), 4), None);
    }
}
