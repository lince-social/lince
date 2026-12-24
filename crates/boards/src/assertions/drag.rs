use lince_content::held::Held;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::world::{Stroke, World};
use std::cell::Cell;
use std::rc::Rc;

pub(super) const ROW_H: f32 = 42.0;
pub(super) const ROW_GAP: f32 = 6.0;
const TRAVEL: f32 = 5.0;
const LINE: f32 = 3.0;

pub(super) struct RowDrag {
    press: Cell<Option<(usize, f32)>>,
    pub target: Signal<Option<(u32, bool)>>,
    swallow: Cell<bool>,
}

impl RowDrag {
    pub fn new(w: &mut World) -> RowDrag {
        RowDrag {
            press: Cell::new(None),
            target: w.signal(None),
            swallow: Cell::new(false),
        }
    }

    pub fn swallowed(&self) -> bool {
        self.swallow.replace(false)
    }
}

pub(super) fn target_at(y: f32, count: usize) -> Option<(u32, bool)> {
    if count == 0 || !y.is_finite() {
        return None;
    }
    let last = count - 1;
    let over = ((y / ROW_H).floor().max(0.0) as usize).min(last);
    let after = y - over as f32 * ROW_H >= ROW_H * 0.5;
    Some((over as u32, after))
}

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

pub(super) struct Hooks {
    pub count: Rc<dyn Fn(&mut World) -> usize>,
    pub allowed: Rc<dyn Fn(&mut World) -> bool>,
    #[expect(
        clippy::type_complexity,
        reason = "a host's callback, spelled where it is installed"
    )]
    pub moved: Rc<dyn Fn(&mut World, usize, usize)>,
}

pub(super) fn install(
    w: &mut World,
    row: NodeIdx,
    handles: &[NodeIdx],
    index: Signal<u32>,
    drag: &Rc<RowDrag>,
    hooks: &Rc<Hooks>,
) {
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
                    let offset = match (w.region_of(n), w.region_of(row)) {
                        (Some((_, a, hb)), Some((_, b, rb))) if a == b => hb[1] - rb[1],
                        _ => 0.0,
                    };
                    let i = w.peek(index).unwrap_or(0) as usize;
                    d.press
                        .set(Some((i, (point[1] + offset).clamp(0.0, ROW_H))));
                }
                Held::Move { travel } => {
                    let Some((i, y0)) = d.press.get() else { return };
                    let dragging = w.peek(d.target).flatten().is_some();
                    if !dragging && travel[0] * travel[0] + travel[1] * travel[1] < TRAVEL * TRAVEL
                    {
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
                    let Some(target) = w.peek(d.target).flatten() else {
                        return;
                    };
                    w.set(d.target, None);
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
    let target = drag.target;
    let mine = w.memo(move |w| {
        let i = w.get(index);
        w.get(target).filter(|t| t.0 == i).map(|t| t.1)
    });
    w.effect(move |w| {
        let strokes: Rc<[Stroke]> = match w.read(mine) {
            Some(after) if w.rows.is_live(row) => {
                let width = w.rows.lbox[row as usize].w;
                let y = if after {
                    ROW_H - ROW_GAP - LINE * 0.5
                } else {
                    LINE * 0.5
                };
                Rc::from(vec![Stroke {
                    a: [0.0, y],
                    b: [width, y],
                    width: LINE,
                    colour: crate::kit::ACCENT,
                }])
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
        assert_eq!(target_at(-30.0, 3), Some((0, false)));
        assert_eq!(target_at(500.0, 3), Some((2, true)));
        assert_eq!(target_at(10.0, 0), None);
    }

    #[test]
    fn a_drop_moves_the_row_and_a_drop_in_place_does_nothing() {
        assert_eq!(dropped_at(1, (1, false), 4), None);
        assert_eq!(dropped_at(1, (1, true), 4), None);
        assert_eq!(dropped_at(1, (0, true), 4), None);
        assert_eq!(dropped_at(1, (2, false), 4), None);
        assert_eq!(dropped_at(1, (0, false), 4), Some(0));
        assert_eq!(dropped_at(1, (3, true), 4), Some(3));
        assert_eq!(dropped_at(1, (2, true), 4), Some(2));
        assert_eq!(dropped_at(3, (1, false), 4), Some(1));
        assert_eq!(dropped_at(9, (1, false), 4), None);
    }
}
