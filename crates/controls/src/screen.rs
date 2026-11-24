//! Elements pinned to the screen (`05m` §10, `05u` #38): a placement any element can take; the
//! Stage draws pinned elements in its screen layer, in logical px of an output with the origin at
//! its top left, and they do not scale with the canvas.
//!
//! **Interim** (tools-workspace DECISIONS.md EL-03). The Stage carries these requests now
//! (`ShellRequest`, `lince_wire::screen`) and Content is adding `World` methods for them. Until
//! those are committed, what an element asks of the Stage is queued here as [`Request`]s, on the Content thread, and whoever plays the
//! Stage's part takes them with [`take`]: the test rig places the items in the stage double, the
//! Program will turn them into the Stage's own requests. The rules the Stage applies are written
//! here as plain functions ([`place_popup`]), so the stand-in and the Stage agree.

use lince_content::rows::NodeIdx;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use std::cell::{Cell, RefCell};

/// Item ids an element gives the items it declares itself (popups), well
/// above the Program's and the Stage's (tools-workspace DECISIONS.md EL-04).
pub const ITEM_BASE: ItemId = 0xC000_0000;

/// Margin a popup keeps from the edges of its output, in logical px.
pub const MARGIN: f32 = 8.0;
/// Gap between a control and the popup it opens.
pub const GAP: f32 = 4.0;

/// The screen's layers, bottom to top (`05m` §10).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Layer {
    /// The canvas corner controls and the workspace controls.
    Corner = 5,
    /// Panels: the edit panel.
    Panels = 7,
    /// The schedule editor, pickers, menus.
    Pickers = 8,
    /// Tooltips and confirmations.
    Tooltips = 9,
    /// The tutorial's card and highlight.
    Tutorial = 10,
}

/// Where a popup goes first, relative to its control.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Below,
    Above,
}

/// The rectangle of an output a pinned element covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CoverRect {
    /// The output less other programs' bars; not shrunk by the edit panel.
    Usable,
    /// The whole output.
    Output,
}

/// When the Stage shows a pinned element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Visible {
    Always,
    /// Exactly while the Stage's edit mode is on, flipped in the frame the mode flips.
    EditMode,
    /// While pointed at or focused: shown while the pointer is over `trigger` or over this item's
    /// regions and `hide_ms` after it leaves both; kept shown in edit mode and while the keyboard
    /// is inside it.
    Reveal { trigger: ItemId, hide_ms: u32 },
    /// Shown and hidden by request ([`Request::Show`], [`Request::Dismiss`]).
    OnRequest,
}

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

/// What an element asks of the Stage.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Keep `item`'s placement in output `output`'s screen layer equal to `rect`, configured again
    /// on every change, in `layer`, shown as `visible` says.
    Cover { item: ItemId, output: u8, rect: CoverRect, layer: Layer, visible: Visible },
    /// Show an [`Visible::OnRequest`] item, giving it the keyboard; the Stage remembers what had
    /// the keyboard before.
    Show { item: ItemId },
    /// Hide an item shown by request and give the keyboard back to what had it before it was
    /// shown (05d §7: keys typed meanwhile are delivered there in order).
    Dismiss { item: ItemId },
    /// While on, `item` takes the keyboard first (a dialog, Overview); the Stage remembers what had
    /// it to give it back.
    Modal { item: ItemId, on: bool },
    /// Show tooltip `item` for control `slot`/`rect` of item `anchor` (as [`Request::Popup`] names a
    /// control), placed by [`crate::tooltip::place_tooltip`]: centred above the control; hidden by
    /// the Stage on activation, on leaving, or after 10 s unless `anchored`.
    Tooltip { item: ItemId, anchor: ItemId, slot: u32, rect: [f32; 4], size: [f32; 2], anchored: bool },
    /// While on, every key goes to `item` first, including ones that are normally shortcuts (the
    /// shortcut editor capturing, `05d` §6 step 1).
    CaptureKeys { item: ItemId, on: bool },
    /// The tutorial's highlight: the screen dimmed except a cut-out over control `slot`/`rect` of
    /// item `target` (or the whole item when `rect` is `None`), following its placement through
    /// pans and drags; `None` takes it away (`05ac` §8).
    Highlight { target: Option<(ItemId, u32, Option<[f32; 4]>)> },
    /// Edit mode on or off (the Stage's flag).
    SetEditMode(bool),
    /// A camera action of the corner controls.
    Camera(CameraOp),
    /// Show `popup` next to control `node` of item `anchor`, in `layer`. `slot` and `rect` are the
    /// control's box in the space of inner node `slot` (0: the item's own space), as a hit region
    /// names it, so the Stage finds it with scroll offsets applied. `size` is the popup's box in
    /// logical px; `side` where it goes first. The Stage keeps it inside the output
    /// ([`place_popup`]), draws it above everything it overlaps, and gives it Live demand.
    Popup { popup: ItemId, anchor: ItemId, node: NodeIdx, slot: u32, rect: [f32; 4], size: [f32; 2], side: Side, layer: Layer },
    /// A popup's content changed size.
    PopupSize { popup: ItemId, size: [f32; 2] },
    /// Hide `popup`; its item has been removed.
    Close { popup: ItemId },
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

/// A fresh item id for an item an element declares.
pub fn next_item() -> ItemId {
    NEXT.with(|n| {
        let id = n.get();
        n.set(id.wrapping_add(1).max(ITEM_BASE));
        id
    })
}

/// The box of control `n` as a hit region names it: the inner slot of the space it is drawn in
/// (0: the item's own space) and its rectangle there.
pub fn anchor_of(w: &World, n: NodeIdx) -> (u32, [f32; 4]) {
    let item = w.rows.item[n as usize];
    let root = w.items.get(&item).map_or(lince_content::rows::NIL, |i| i.root);
    let space = if n == root { root } else { w.space_of(n) };
    let slot = if n == root || space == root { 0 } else { w.rows.inner[space as usize] };
    let pos = if n == root { [0.0, 0.0] } else { w.pos_in(n, space) };
    let b = w.rows.lbox[n as usize];
    (slot, [pos[0], pos[1], b.w, b.h])
}

/// Where a popup of `size` goes for a control whose box on screen is `anchor`, inside `area`
/// (the output, x, y, w, h): below the control (or above, as asked) with a gap of [`GAP`]; on the
/// other side when there is not room and the other side has more; shifted to stay [`MARGIN`]
/// inside the output; never taller or wider than the room there (its content then scrolls).
pub fn place_popup(anchor: [f32; 4], size: [f32; 2], area: [f32; 4], side: Side) -> [f32; 4] {
    let [ax, ay, aw, ah] = anchor;
    let (top, bottom) = (area[1] + MARGIN, area[1] + area[3] - MARGIN);
    let (left, right) = (area[0] + MARGIN, area[0] + area[2] - MARGIN);
    let below = (bottom - (ay + ah + GAP)).max(0.0);
    let above = ((ay - GAP) - top).max(0.0);
    let go_below = match side {
        Side::Below => size[1] <= below || below >= above,
        Side::Above => !(size[1] <= above || above >= below),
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
        // Room below: under the control, as wide as asked or as the control.
        assert_eq!(place_popup([100.0, 100.0, 200.0, 30.0], [160.0, 120.0], out, Side::Below), [100.0, 134.0, 200.0, 120.0]);
        // Near the bottom: above it.
        assert_eq!(place_popup([100.0, 520.0, 200.0, 30.0], [200.0, 120.0], out, Side::Below), [100.0, 396.0, 200.0, 120.0]);
        // Near the right edge: shifted inside the margin.
        let r = place_popup([700.0, 100.0, 90.0, 30.0], [300.0, 100.0], out, Side::Below);
        assert_eq!(r[0] + r[2], 792.0);
        // Taller than the room on either side: as tall as the larger side allows.
        let r = place_popup([100.0, 280.0, 100.0, 30.0], [100.0, 900.0], out, Side::Below);
        assert_eq!(r, [100.0, 314.0, 100.0, 278.0]);
    }

    #[test]
    fn ids_are_fresh_and_above_the_base() {
        let a = next_item();
        let b = next_item();
        assert!(a >= ITEM_BASE && b > a);
    }
}
