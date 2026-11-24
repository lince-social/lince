//! Popups: a menu or a picker opened from a control, shown as an item of its own pinned to the
//! screen, above everything it overlaps (`05am` §3 steps 4 and 7: "a popup is
//! published; it is a layer above the item"; `05k`: the Stage owns the popup's
//! placement).
//!
//! Opening one declares its item and builds it at once, in the handler that opens it, so the
//! next key already finds its rows (`05d` §7: every key acts on the target that results from the
//! keys before it); the Stage places it next to its control ([`crate::screen::Request::Popup`]).
//! One chain of popups is open at a time: opening a popup from a control that is not inside an
//! open popup closes the others; a popup opened from inside another (a nested picker) closes only
//! what was above its parent. A popup closes with its control: when the control's rows go, so
//! does the popup.

use crate::screen::{self, Layer, Request, Side};
use lince_content::rows::NodeIdx;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use std::cell::RefCell;
use std::rc::Rc;

/// What runs when a popup closes, whatever closed it.
pub type OnClose = Rc<dyn Fn(&mut World)>;

struct Open {
    popup: ItemId,
    /// The item of the control that opened it.
    anchor_item: ItemId,
    on_close: Option<OnClose>,
}

thread_local! {
    static OPEN: RefCell<Vec<Open>> = const { RefCell::new(Vec::new()) };
}

/// How a popup is shown.
#[derive(Clone, Debug)]
pub struct PopupDef {
    /// The popup's stored title (the accessible name of its placement).
    pub title: String,
    /// Its box, in logical px.
    pub size: [f32; 2],
    pub side: Side,
    pub layer: Layer,
}

/// Opens a popup for control `anchor`: its item is declared and built now with `build`, and the
/// Stage is asked to place it. `on_close` runs once when it closes, whatever closes it.
pub fn open(w: &mut World, anchor: NodeIdx, def: PopupDef, build: Builder, on_close: Option<OnClose>) -> ItemId {
    let anchor_item = w.rows.item[anchor as usize];
    // A control inside an open popup keeps that popup and what is below it; anything else closes
    // every open popup first.
    let keep = OPEN.with(|o| o.borrow().iter().position(|p| p.popup == anchor_item).map_or(0, |i| i + 1));
    close_from(w, keep);
    let popup = screen::next_item();
    w.add_item(popup, &def.title, build);
    w.build_item(popup);
    let (slot, rect) = screen::anchor_of(w, anchor);
    screen::push(Request::Popup { popup, anchor: anchor_item, node: anchor, slot, rect, size: def.size, side: def.side, layer: def.layer });
    OPEN.with(|o| o.borrow_mut().push(Open { popup, anchor_item, on_close }));
    popup
}

/// Whether `popup` is open.
pub fn is_open(popup: ItemId) -> bool {
    OPEN.with(|o| o.borrow().iter().any(|p| p.popup == popup))
}

/// The open popups, bottom first.
pub fn open_popups() -> Vec<ItemId> {
    OPEN.with(|o| o.borrow().iter().map(|p| p.popup).collect())
}

/// Closes `popup` and every popup opened above it.
pub fn close(w: &mut World, popup: ItemId) {
    if let Some(i) = OPEN.with(|o| o.borrow().iter().position(|p| p.popup == popup)) {
        close_from(w, i);
    }
}

/// Closes every open popup (Escape at the top level, a press outside, a workspace switch).
pub fn close_all(w: &mut World) {
    close_from(w, 0);
}

/// Closes the popups opened from controls of `item` (its rows went).
pub fn close_for(w: &mut World, item: ItemId) {
    if let Some(i) = OPEN.with(|o| o.borrow().iter().position(|p| p.anchor_item == item)) {
        close_from(w, i);
    }
}

/// Makes `Escape` on any focusable control under `root` run `f` (close the popup and give the
/// keyboard back), before the control's own keys; a control's other keys are untouched.
pub fn escape_closes(w: &mut World, root: lince_content::rows::NodeIdx, f: Rc<dyn Fn(&mut World)>) {
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        stack.extend(w.rows.children(n));
        let Some(h) = w.rows.handlers.get_mut(&n) else { continue };
        if !h.focusable {
            continue;
        }
        let old = h.key.take();
        let f = f.clone();
        h.key = Some(Rc::new(move |w: &mut World, node, ks, repeat| {
            if ks == lince_content::text::keys::keysym::ESCAPE {
                f(w);
                return true;
            }
            old.as_ref().is_some_and(|o| o(w, node, ks, repeat))
        }));
    }
}

/// Changes the size of an open popup (its content grew or shrank).
pub fn resize(popup: ItemId, size: [f32; 2]) {
    if is_open(popup) {
        screen::push(Request::PopupSize { popup, size });
    }
}

fn close_from(w: &mut World, i: usize) {
    loop {
        let top = OPEN.with(|o| {
            let mut o = o.borrow_mut();
            if o.len() > i { o.pop() } else { None }
        });
        let Some(p) = top else { break };
        w.remove_item(p.popup);
        screen::push(Request::Close { popup: p.popup });
        if let Some(f) = p.on_close {
            f(w);
        }
    }
}
