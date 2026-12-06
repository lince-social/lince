//! Tooltips (`05ac` §5, parity TT): the name of a control, in a small element of the screen's
//! tooltip layer that the Stage places centred above the control, keeps inside the output and
//! follows while the control moves.
//!
//! The Stage tells, the tooltip element shows, the Stage places and hides (stage DS-32). A control
//! carries its text in its handlers (`look::tip`); entering it, the Stage tells Content at once
//! (`ShellEvent::Tooltip`, no hover delay, TT10), and the element sizes its one paragraph to the
//! text and asks the Stage to show it there (`World::show_tooltip`). The Stage hides it on any
//! press, when the pointer leaves the control, when the control's element hides, and 10 s after
//! it showed unless it is anchored (TT11–TT13), and says so (`on: false`). Keyboard focus is
//! Content's call: a control reached by keyboard navigation shows its tooltip too, and the element
//! hides it when the keyboard leaves (TT2, TT11). The element never takes the pointer and runs no
//! timer; help for ordinary controls shows through info marks only while the tooltip setting is
//! on (`look::help`, TT4–TT8).

use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NIL, NodeIdx, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::ItemId;
use lince_content::world::{BodyHit, Builder, World};
use lince_controls::look::{self, INK};
use lince_controls::theme::Token;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// The tooltip's greatest width (TT16: the theme's "Tooltip width", 280 px by default).
pub const MAX_WIDTH: f32 = 280.0;
/// Its padding.
pub const PAD: f32 = 8.0;

/// Its text's style (TT16: 14 px, ink on the surface colour).
fn style() -> lince_content::style::TextStyle {
    look::text(look::BODY, INK)
}

/// Measures the paragraph inside the same themed padding and border used to draw it.
fn size_for(w: &mut World, item: ItemId, text: &str) -> Option<[f32; 2]> {
    let root = w.items.get(&item)?.root;
    if root == NIL {
        return None;
    }
    let [left, top, right, bottom] = w.layout_of(root).padding;
    let inset = left + right;
    let max = w.theme_of(item).numbers[Token::TooltipWidth as usize];
    let max = if max > 0.0 { max } else { MAX_WIDTH };
    let style = w.styles.resolved_text(w.styles.scope_of(item), style());
    let layout = w.text.label(text, &style, (max - inset).max(0.0));
    // A wrapped paragraph keeps the width it was measured at. Shorter text fits naturally.
    let width = (layout.max_content.ceil() + inset).min(max);
    Some([width, top + layout.height.ceil() + bottom])
}

/// One canvas's tooltip, kept apart from its rows (TT9: one at a time, the latest wins).
pub struct TooltipState {
    pub item: Cell<ItemId>,
    /// The text shown last, kept while hidden (showing it again rebuilds nothing).
    pub text: Signal<Arc<str>>,
    /// The control it names while shown; `NIL` while hidden.
    pub control: Cell<NodeIdx>,
    /// Shown for keyboard focus: hidden here when the keyboard leaves the control.
    by_keyboard: Cell<bool>,
}

impl TooltipState {
    pub fn new(w: &mut World) -> TooltipState {
        TooltipState {
            item: Cell::new(0),
            text: w.signal(Arc::from("")),
            control: Cell::new(NIL),
            by_keyboard: Cell::new(false),
        }
    }

    /// Whether it is shown, and for which control.
    pub fn shown(&self) -> Option<NodeIdx> {
        let c = self.control.get();
        (c != NIL).then_some(c)
    }
}

/// Shows `text` as the tooltip of control `n`: the pointer entered it, or the keyboard reached it
/// (`by_keyboard`). An empty text, or a control that is gone, hides it instead.
pub fn show(
    w: &mut World,
    st: &TooltipState,
    n: NodeIdx,
    text: &str,
    anchored: bool,
    by_keyboard: bool,
) {
    if text.trim().is_empty() || !w.rows.is_live(n) {
        return hide(w, st);
    }
    let item = st.item.get();
    if w.peek(st.text).is_none_or(|t| *t != *text) {
        w.set(st.text, Arc::from(text));
    }
    w.build_item(item);
    let Some(size) = size_for(w, item, text) else {
        return hide(w, st);
    };
    if w.show_tooltip(item, n, size, anchored) {
        st.control.set(n);
        st.by_keyboard.set(by_keyboard);
    }
}

/// The Stage hid the tooltip of control `n` (a press, the pointer left, its element hid, its time
/// ran out): nothing to ask, only to forget.
pub fn hidden(st: &TooltipState, n: NodeIdx) {
    if st.control.get() == n {
        st.control.set(NIL);
        st.by_keyboard.set(false);
    }
}

/// Hides the tooltip from here (the keyboard left its control, its text emptied): the Stage hides
/// it as a press does (`World::hide_tooltip`, stage DS-41) and says nothing back.
pub fn hide(w: &mut World, st: &TooltipState) {
    if st.control.get() != NIL {
        w.hide_tooltip();
    }
    st.control.set(NIL);
    st.by_keyboard.set(false);
}

/// The keyboard focus moved to `now` (`World::focus_tracked`), by keyboard navigation when
/// `by_keyboard`: a tooltip shown for keyboard focus leaves with it, and a control reached by
/// navigation that carries a tooltip shows it (TT2; not when a press focuses it).
pub fn focus_moved(w: &mut World, st: &TooltipState, now: Option<NodeIdx>, by_keyboard: bool) {
    if st.by_keyboard.get() && st.shown() != now {
        hide(w, st);
    }
    let Some(n) = now.filter(|_| by_keyboard) else {
        return;
    };
    if st.shown() == Some(n) {
        return;
    }
    let Some((text, anchored)) = w
        .rows
        .handlers
        .get(&n)
        .and_then(|h| h.tooltip.clone().map(|t| (t, h.tooltip_anchored)))
    else {
        return;
    };
    show(w, st, n, &text, anchored, true);
}

/// The tooltip's builder: one wrapping paragraph; no region, so the pointer passes through it.
pub fn tooltip(st: Rc<TooltipState>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        st.item.set(item);
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        w.set_layout(
            root,
            LayoutStyle::column()
                .pad(PAD)
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .clip(),
        );
        w.set_visual(root, look::tip_visual());
        let text = st.text;
        let l = w.bound_label(
            root,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            style(),
            move |w| w.get(text),
        );
        w.semantics(
            l,
            Semantics {
                role: Role::Label,
                name: Some("Tooltip".into()),
                ..Default::default()
            },
        );
    })
}
