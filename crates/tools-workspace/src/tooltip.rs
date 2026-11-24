//! Tooltips (`05ac` §5, parity TT): the name of a control, shown in a small item of the screen layer
//! that the Stage centres above the control and keeps inside the output.
//!
//! The control's hit region carries the tooltip text; the Stage tells Content once, on entering it
//! or on keyboard focus (`UiEvent::Tooltip`, approved), and the tooltip element builds its rows: one
//! wrapping paragraph, 14 px, at most 280 px wide, on the surface colour with an accent border. It
//! never takes the pointer. Hiding — on activation, on leaving, or after 10 seconds unless it is
//! anchored to its button — is the Stage's; nothing here runs a timer.

use lince_controls::look::{self, ACCENT, INK};
use lince_controls::screen::{self, Request};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::{BodyHit, Builder, World};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// The tooltip's greatest width (TT16: the theme's "Tooltip width", 280 px by default).
pub const MAX_WIDTH: f32 = 280.0;
/// Its padding.
pub const PAD: f32 = 8.0;
/// Between the control and the tooltip (TT18).
pub const GAP: f32 = 8.0;
/// Kept inside the output's edges (TT17, TT18).
pub const INSET: f32 = 4.0;

/// Where a tooltip of `size` goes for a control whose box on screen is `control`, inside `area`
/// (TT17–TT18): centred on the control, `GAP` above it; when that would come within `INSET` of the
/// top, `GAP` below it instead — except an anchored tooltip, which stays above; kept `INSET` inside
/// the left and right edges.
pub fn place_tooltip(control: [f32; 4], size: [f32; 2], area: [f32; 4], anchored: bool) -> [f32; 4] {
    let [cx, cy, cw, ch] = control;
    let (left, right) = (area[0] + INSET, area[0] + area[2] - INSET);
    let (top, bottom) = (area[1] + INSET, area[1] + area[3] - INSET);
    let w = size[0].min(right - left).max(0.0);
    let x = (cx + cw * 0.5 - w * 0.5).clamp(left, (right - w).max(left));
    let above = cy - GAP - size[1];
    let y = if above >= top || anchored { above.max(top) } else { (cy + ch + GAP).min((bottom - size[1]).max(top)) };
    [x, y, w, size[1]]
}

/// The tooltip's size for `text`: one line up to [`MAX_WIDTH`], then wrapping (an estimate the
/// item corrects with its natural size once laid out).
pub fn estimate(text: &str) -> [f32; 2] {
    let chars = text.chars().count() as f32;
    let line = chars * 7.2;
    let inner = MAX_WIDTH - 2.0 * PAD;
    let lines = (line / inner).ceil().max(1.0);
    [line.min(inner) + 2.0 * PAD, lines * 18.2 + 2.0 * PAD]
}

/// One output's tooltip, kept apart from its rows.
pub struct TooltipState {
    pub item: Cell<ItemId>,
    /// The text shown; empty while hidden.
    pub text: Signal<Arc<str>>,
    /// The control it names.
    pub control: Cell<NodeIdx>,
}

impl TooltipState {
    pub fn new(w: &mut World) -> TooltipState {
        TooltipState { item: Cell::new(0), text: w.signal(Arc::from("")), control: Cell::new(lince_content::rows::NIL) }
    }
}

/// Shows `text` as the tooltip of control `n` (the Stage said the pointer entered it or the
/// keyboard reached it). One tooltip at a time: the latest wins (TT9). An empty text hides it.
pub fn show(w: &mut World, st: &TooltipState, n: NodeIdx, text: &str, anchored: bool) {
    if text.trim().is_empty() || !w.rows.is_live(n) {
        return hide(w, st);
    }
    let item = st.item.get();
    st.control.set(n);
    w.set(st.text, Arc::from(text));
    let (slot, rect) = screen::anchor_of(w, n);
    let anchor = w.rows.item[n as usize];
    screen::push(Request::Tooltip { item, anchor, slot, rect, size: estimate(text), anchored });
    w.build_item(item);
}

/// Hides the tooltip.
pub fn hide(w: &mut World, st: &TooltipState) {
    if w.peek(st.text).is_some_and(|t| !t.is_empty()) {
        w.set(st.text, Arc::from(""));
        screen::push(Request::Dismiss { item: st.item.get() });
    }
    st.control.set(lince_content::rows::NIL);
}

/// The tooltip's builder: one wrapping paragraph; no region, so the pointer passes through it.
pub fn tooltip(st: Rc<TooltipState>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        st.item.set(item);
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        w.set_root_style(item, LayoutStyle { padding: [PAD; 4], max: [MAX_WIDTH, f32::INFINITY], ..LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)) }, Visual { fill: look::SURFACE, border: 1.0, border_colour: ACCENT, radius: 4.0, shadow: None });
        let text = st.text;
        let l = w.bound_label(root, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(look::BODY, INK), move |w| w.get(text));
        w.semantics(l, Semantics { role: Role::Label, name: Some("Tooltip".into()), ..Default::default() });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tooltip_is_centred_above_its_control_and_flips_below_near_the_top() {
        let out = [0.0, 0.0, 800.0, 600.0];
        assert_eq!(place_tooltip([100.0, 300.0, 40.0, 40.0], [100.0, 30.0], out, false), [70.0, 262.0, 100.0, 30.0]);
        // Near the top: below, unless anchored.
        assert_eq!(place_tooltip([100.0, 10.0, 40.0, 40.0], [100.0, 30.0], out, false), [70.0, 58.0, 100.0, 30.0]);
        assert_eq!(place_tooltip([100.0, 10.0, 40.0, 40.0], [100.0, 30.0], out, true)[1], 4.0);
        // Near the left edge: kept 4 px inside.
        assert_eq!(place_tooltip([0.0, 300.0, 20.0, 20.0], [100.0, 30.0], out, false)[0], 4.0);
    }
}
