//! A press held on a control: the control hears the pointer while the press lasts, and how it
//! ended (a row dragged to another place in its list, a handle pulled).
//!
//! The Stage already sends the pointer's motion to the control a press is held on (its implicit
//! grab, `Grab::Content`): this module gives it to the control that asked for it with
//! [`World::on_held`]. Nothing is sent or computed for a control that did not ask, and nothing
//! runs between pointer events.
//!
//! - [`Held::Begin`] at the press, with the point in the control's own box;
//! - [`Held::Move`] whenever the pointer moved, with the travel since the press in the item's own
//!   units (logical px of its layout) — the units of its controls' boxes, so the control can
//!   tell what the pointer is over from its own layout;
//! - [`Held::End`] once: released, or taken away (the Stage cancelled the press for a gesture of
//!   its own, or another press began).
//!
//! The control's click, when it has one, still runs at a release: a control that dragged
//! something notes it in its `End` and ignores that click. A drag out of the canvas
//! ([`World::drag_out`]) or onto a preview on the same control starts at 5 px as before; the
//! Stage then cancels the press, which ends this one too.

use std::rc::Rc;

use crate::rows::NodeIdx;
use crate::vocab::ItemId;
use crate::world::World;

/// What a control hears of a press held on it ([`World::on_held`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Held {
    /// The press began at `point` of the control's own box (logical px).
    Begin { point: [f32; 2] },
    /// The pointer is `travel` away from where the press began, in the item's own units.
    Move { travel: [f32; 2] },
    /// The press is over: released (`true`), or taken away with nothing to do.
    End { released: bool },
}

/// What hears a held press: (world, control, what happened).
pub type HeldFn = Rc<dyn Fn(&mut World, NodeIdx, Held)>;

/// The press held now, on a control that hears it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HeldPress {
    item: ItemId,
    node: NodeIdx,
    /// Where the travel is counted from, in the item's space: the press's point when the
    /// control's region lies in the item's own space, else the first motion's (as a drag out's).
    from: Option<[f32; 2]>,
    travel: [f32; 2],
}

impl World {
    /// Control `node` hears the presses held on it: their start, the pointer's travel while they
    /// last, and their end ([`Held`]).
    pub fn on_held(&mut self, node: NodeIdx, hear: HeldFn) {
        self.rows.handlers.entry(node).or_default().held = Some(hear);
        self.hit_dirty.insert(self.rows.item[node as usize]);
    }

    fn held_fn(&self, n: NodeIdx) -> Option<HeldFn> {
        if !self.rows.is_live(n) {
            return None;
        }
        self.rows.handlers.get(&n).and_then(|h| h.held.clone())
    }

    /// A press on `n` of `item` at `local` (its region's space).
    pub(crate) fn held_press(&mut self, item: ItemId, n: NodeIdx, local: [f32; 2]) {
        // A press whose end never came (the Stage restarted the grab) ends here.
        self.held_end(false);
        let Some(hear) = self.held_fn(n) else {
            return;
        };
        let from = self.region_of(n).filter(|r| r.1 == 0).map(|_| local);
        self.drags.held = Some(HeldPress { item, node: n, from, travel: [0.0, 0.0] });
        let point = self.node_local(n, local);
        hear(self, n, Held::Begin { point });
    }

    /// The pointer moved while the press on `n` is held (`local` in the item's space).
    pub(crate) fn held_motion(&mut self, item: ItemId, n: NodeIdx, local: [f32; 2]) {
        let Some(mut p) = self.drags.held else {
            return;
        };
        if (p.item, p.node) != (item, n) {
            return;
        }
        let Some(from) = p.from else {
            p.from = Some(local);
            self.drags.held = Some(p);
            return;
        };
        let travel = [local[0] - from[0], local[1] - from[1]];
        if travel == p.travel {
            return;
        }
        p.travel = travel;
        self.drags.held = Some(p);
        if let Some(hear) = self.held_fn(n) {
            hear(self, n, Held::Move { travel });
        }
    }

    /// The held press ended: released, or cancelled.
    pub(crate) fn held_end(&mut self, released: bool) {
        let Some(p) = self.drags.held.take() else {
            return;
        };
        if let Some(hear) = self.held_fn(p.node) {
            hear(self, p.node, Held::End { released });
        }
    }
}
