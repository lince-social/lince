//! Elements pinned to the screen (`05m` §10, `05u` #38): a placement any element can take; the
//! Stage draws pinned elements in its screen layer, in logical px of an output with the origin at
//! its top left, and they do not scale with the canvas. Elements ask for pinned placements, popups,
//! modes and key capture through Content's `World` methods (`cover`, `popup`, `dismiss`, `modal`,
//! `capture_keys`, `set_edit_mode`, …).
//!
//! **Interim** (tools-workspace DECISIONS.md EL-03, EL-04). Two requests the Stage does not carry
//! yet — the corner controls' camera actions and the tutorial's highlight — are queued here as
//! [`Request`]s for whoever plays the Stage's part ([`take`]); and until the Stage grants Content a
//! block of item ids (`World::alloc_item`), [`next_item`] gives popups ids. The Stage's placement
//! rule for popups is written here as a pure function ([`place_popup`]) so tests and the Stage
//! agree.

use lince_content::vocab::{ItemId, PopupSide};
use std::cell::{Cell, RefCell};

/// Item ids for items an element declares itself while `World::alloc_item` has none to give.
pub const ITEM_BASE: ItemId = 0xC000_0000;

/// Margin a popup keeps from the edges of its output, in logical px.
pub const MARGIN: f32 = 8.0;
/// Gap between a control and the popup it opens.
pub const GAP: f32 = 4.0;

/// The corner controls' camera actions, set at once by the Stage (`05ac` §9).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CameraOp {
    /// The camera's centre to the canvas origin; the zoom and the items stay.
    Recenter,
    /// The zoom multiplied by this factor (1.2 in, 1 / 1.2 out) around the view's centre, kept
    /// between 0.0001 and 3.
    Zoom(f64),
    /// The zoom to 1, keeping the centre.
    ResetZoom,
    /// Every item of the active workspace placed around the view's centre (CC19–CC21).
    BringHere,
}

/// What an element asks of the Stage that Content does not carry yet.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// A camera action of the corner controls (`ShellRequest::Camera`, approved).
    Camera(CameraOp),
    /// The tutorial's highlight: the screen dimmed except a cut-out over control `slot`/`rect` of
    /// item `target` (or the whole item when `rect` is `None`), following its placement through
    /// pans and drags; `None` takes it away (`05ac` §8).
    Highlight { target: Option<(ItemId, u32, Option<[f32; 4]>)> },
}

thread_local! {
    static QUEUE: RefCell<Vec<Request>> = const { RefCell::new(Vec::new()) };
    static NEXT: Cell<ItemId> = const { Cell::new(ITEM_BASE) };
}

/// Queues a request for the Stage.
pub fn push(r: Request) {
    QUEUE.with(|q| q.borrow_mut().push(r));
}

/// Takes the requests queued since the last call, oldest first.
pub fn take() -> Vec<Request> {
    QUEUE.with(|q| std::mem::take(&mut *q.borrow_mut()))
}

/// A fresh item id while the Stage has granted Content none.
pub fn next_item() -> ItemId {
    NEXT.with(|n| {
        let id = n.get();
        n.set(id.wrapping_add(1).max(ITEM_BASE));
        id
    })
}

/// Where a popup of `size` goes for a control whose box on screen is `anchor`, inside `area`
/// (the output, x, y, w, h): on `side` of the control with a gap of [`GAP`]; on the other side when
/// there is not room and the other side has more; shifted to stay [`MARGIN`] inside the output;
/// never taller or wider than the room there (its content then scrolls).
pub fn place_popup(anchor: [f32; 4], size: [f32; 2], area: [f32; 4], side: PopupSide) -> [f32; 4] {
    let [ax, ay, aw, ah] = anchor;
    let (top, bottom) = (area[1] + MARGIN, area[1] + area[3] - MARGIN);
    let (left, right) = (area[0] + MARGIN, area[0] + area[2] - MARGIN);
    let below = (bottom - (ay + ah + GAP)).max(0.0);
    let above = ((ay - GAP) - top).max(0.0);
    let go_below = match side {
        PopupSide::Below => size[1] <= below || below >= above,
        PopupSide::Above => !(size[1] <= above || above >= below),
    };
    let room = if go_below { below } else { above };
    let h = size[1].min(room.max(0.0)).min(bottom - top).max(0.0);
    let y = if go_below { ay + ah + GAP } else { ay - GAP - h };
    let w = size[0].max(aw.min(right - left)).min(right - left).max(0.0);
    let x = ax.clamp(left, (right - w).max(left));
    [x, y.clamp(top, (bottom - h).max(top)), w, h]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_popup_goes_below_its_control_and_flips_when_there_is_no_room() {
        let out = [0.0, 0.0, 800.0, 600.0];
        assert_eq!(place_popup([100.0, 100.0, 200.0, 30.0], [160.0, 120.0], out, PopupSide::Below), [100.0, 134.0, 200.0, 120.0]);
        assert_eq!(place_popup([100.0, 520.0, 200.0, 30.0], [200.0, 120.0], out, PopupSide::Below), [100.0, 396.0, 200.0, 120.0]);
        let r = place_popup([700.0, 100.0, 90.0, 30.0], [300.0, 100.0], out, PopupSide::Below);
        assert_eq!(r[0] + r[2], 792.0);
        assert_eq!(place_popup([100.0, 280.0, 100.0, 30.0], [100.0, 900.0], out, PopupSide::Below), [100.0, 314.0, 100.0, 278.0]);
    }

    #[test]
    fn ids_are_fresh_and_above_the_base() {
        let a = next_item();
        let b = next_item();
        assert!(a >= ITEM_BASE && b > a);
    }
}
