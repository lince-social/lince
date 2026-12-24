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

pub const MAX_WIDTH: f32 = 280.0;
pub const PAD: f32 = 8.0;

fn style() -> lince_content::style::TextStyle {
    look::text(look::BODY, INK)
}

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
    let width = (layout.max_content.ceil() + inset).min(max);
    Some([width, top + layout.height.ceil() + bottom])
}

pub struct TooltipState {
    pub item: Cell<ItemId>,
    pub text: Signal<Arc<str>>,
    pub control: Cell<NodeIdx>,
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

    pub fn shown(&self) -> Option<NodeIdx> {
        let c = self.control.get();
        (c != NIL).then_some(c)
    }
}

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

pub fn hidden(st: &TooltipState, n: NodeIdx) {
    if st.control.get() == n {
        st.control.set(NIL);
        st.by_keyboard.set(false);
    }
}

pub fn hide(w: &mut World, st: &TooltipState) {
    if st.control.get() != NIL {
        w.hide_tooltip();
    }
    st.control.set(NIL);
    st.by_keyboard.set(false);
}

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
