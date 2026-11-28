//! The look the controls and the workspace tools share, and the small parts they are made of: colours, text styles,
//! labels, buttons, text inputs, status lines. Every control has a role and a name (X3), so screen
//! readers and the test protocol find it; buttons take the keyboard (Tab reaches them, Enter and
//! Space press them, Content's defaults).
//!
//! Colours are references to the theme's tokens ([`crate::theme`]): constants, used wherever a
//! literal was, that Content resolves against the theme and resolves again when it changes, in
//! place. In every colour scheme they keep every text at a contrast of at least 3.0 against the
//! surface it sits on (`05am` §4). A tool's own colour is [`token`], [`mixed`] or [`faded`].

use lince_content::reactive::RtExt;
use lince_content::rows::{Action, Live, NodeIdx, NodeKind, Role, Semantics};
use crate::theme::Token;
use lince_content::style::{rgba, Align, LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::world::{FieldBinding, World};
use std::rc::Rc;
use std::sync::Arc;

pub use crate::theme::{faded, length, mixed, token};
/// A label in the interface's language: `look::tr(look::Tr::Save)`, from the product's catalogue
/// (`lince_content::lang`). A label the catalogue has no key for is plain English text; a name
/// that comes as English text (a table of constants) goes through `look::tr_text`.
pub use lince_content::lang::{tr, tr_text, Token as Tr};

/// Text and icons ("Interface text and icons").
pub const INK: u32 = token(Token::Ink);
/// Secondary text: hints, descriptions, counts.
pub const MUTED: u32 = mixed(Token::Ink, Token::Surface, 6);
/// Controls ("Accent and focus").
pub const ACCENT: u32 = token(Token::Accent);
/// Errors and destructive controls.
pub const DANGER: u32 = token(Token::Error);
/// Warnings.
pub const WARNING: u32 = token(Token::Warning);
/// A panel's frame ("Panel background").
pub const PANEL: u32 = token(Token::Surface);
/// Fields, menus, cards: a step off the panel they sit on.
pub const SURFACE: u32 = mixed(Token::Surface, Token::Ink, 1);
/// The highlighted or chosen row.
pub const SELECTED: u32 = mixed(Token::Surface, Token::Accent, 5);
/// Field borders and separators.
pub const BORDER: u32 = mixed(Token::Surface, Token::Ink, 6);
/// A slider's track.
pub const TRACK: u32 = mixed(Token::Surface, Token::Ink, 4);
/// The screen behind a modal (`05ac` §6: "the screen behind is dimmed").
pub const SCRIM: u32 = rgba(10, 12, 16, 120);
/// A control's corner radius ("Button roundness") and border thickness ("Control border
/// thickness"), for a `Visual`.
pub const RADIUS: f32 = length(Token::ControlRoundness);
pub const EDGE: f32 = length(Token::ControlBorder);

/// Body text size (the product's panels use 14 px labels and 12 px descriptions).
pub const BODY: f32 = 14.0;
pub const SMALL: f32 = 12.0;

/// A text style of the shared face.
pub fn text(size: f32, colour: u32) -> TextStyle {
    TextStyle { face: 0, size, line_height: 1.3, colour }
}

/// The look of an editable field.
pub fn field_visual() -> Visual {
    Visual { fill: SURFACE, border: EDGE, border_colour: BORDER, radius: RADIUS, shadow: None }
}

/// The look of a bordered control (a dropdown's toggle, a menu's choice).
pub fn control_visual() -> Visual {
    Visual { fill: SURFACE, border: EDGE, border_colour: ACCENT, radius: RADIUS, shadow: None }
}

/// The look of a popup or a panel floating above the canvas.
pub fn floating_visual() -> Visual {
    Visual { fill: SURFACE, border: EDGE, border_colour: BORDER, radius: RADIUS, shadow: Some(([0.0, 2.0, 6.0, 0.0], rgba(0, 0, 0, 70))) }
}

/// A row of controls.
pub fn row(w: &mut World, parent: NodeIdx, gap: f32) -> NodeIdx {
    w.node(parent, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(gap).align(Align::Start, Align::Centre), Visual::NONE)
}

/// A column filling its parent's width.
pub fn column(w: &mut World, parent: NodeIdx, gap: f32) -> NodeIdx {
    w.node(parent, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(gap), Visual::NONE)
}

/// A fixed label with a role and a name.
pub fn label(w: &mut World, parent: NodeIdx, size: f32, colour: u32, s: &str) -> NodeIdx {
    let n = w.label(parent, LayoutStyle::default(), text(size, colour), s);
    w.semantics(n, Semantics { role: Role::Label, name: Some(s.into()), ..Default::default() });
    n
}

/// A label that wraps inside its parent's width.
pub fn paragraph(w: &mut World, parent: NodeIdx, size: f32, colour: u32, s: &str) -> NodeIdx {
    let n = w.label(parent, LayoutStyle::default().w(Sizing::Fill(1.0)), text(size, colour), s);
    w.semantics(n, Semantics { role: Role::Label, name: Some(s.into()), ..Default::default() });
    n
}

/// A label kept current by a computation, named `name` for the test protocol (its text is its
/// value).
pub fn value_label(w: &mut World, parent: NodeIdx, l: LayoutStyle, size: f32, colour: u32, name: &str, f: impl FnMut(&mut World) -> Arc<str> + 'static) -> NodeIdx {
    let n = w.bound_label(parent, l, text(size, colour), f);
    w.semantics(n, Semantics { role: Role::Label, name: Some(name.into()), ..Default::default() });
    n
}

/// A status line: named `name`, its text its value, announced politely when it changes.
pub fn status(w: &mut World, parent: NodeIdx, name: &str, f: impl FnMut(&mut World) -> Arc<str> + 'static) -> NodeIdx {
    let n = w.bound_label(parent, LayoutStyle::default().w(Sizing::Fill(1.0)), text(SMALL, MUTED), f);
    w.semantics(n, Semantics { role: Role::Label, name: Some(name.into()), live: Some(Live::Polite), ..Default::default() });
    n
}

/// Makes `n` a focusable button named `name` that runs `f`.
pub fn make_button(w: &mut World, n: NodeIdx, name: Option<Arc<str>>, f: impl Fn(&mut World) + 'static) {
    w.on_click(n, Action::Fn(Rc::new(move |w: &mut World, _| f(w))));
    w.rows.handlers.entry(n).or_default().focusable = true;
    w.semantics(n, Semantics { role: Role::Button, name, ..Default::default() });
}

/// The tint a control takes while the pointer is over it.
pub const HOVER_TINT: u32 = faded(ACCENT, 36);

/// A hover highlight: `n` looks `hovered` while the pointer is over it and `rest` otherwise. The
/// Stage tells Content only when the pointer enters and leaves (`World::on_hover`, Content's
/// C-119): nothing per motion.
pub fn hover_visual(w: &mut World, n: NodeIdx, rest: Visual, hovered: Visual) {
    w.on_hover(n, move |w, n, on| w.set_visual(n, if on { hovered } else { rest }));
}

/// A text button with a fixed label; its accessible name is the label.
pub fn button(w: &mut World, parent: NodeIdx, s: &str, f: impl Fn(&mut World) + 'static) -> NodeIdx {
    let n = w.label(parent, LayoutStyle::default().pad(4.0), text(BODY, ACCENT), s);
    make_button(w, n, Some(s.into()), f);
    n
}

/// A bordered button (the product's square buttons), its label centred.
pub fn boxed_button(w: &mut World, parent: NodeIdx, l: LayoutStyle, s: &str, f: impl Fn(&mut World) + 'static) -> NodeIdx {
    let b = w.node(parent, NodeKind::Box, l.align(Align::Centre, Align::Centre), control_visual());
    w.label(b, LayoutStyle::default(), text(BODY, INK), s);
    make_button(w, b, Some(s.into()), f);
    b
}

/// A button whose label a computation keeps current, under a fixed accessible name.
pub fn bound_button(w: &mut World, parent: NodeIdx, name: &str, label: impl FnMut(&mut World) -> Arc<str> + 'static, f: impl Fn(&mut World) + 'static) -> NodeIdx {
    let n = w.bound_label(parent, LayoutStyle::default().pad(4.0), text(BODY, ACCENT), label);
    make_button(w, n, Some(name.into()), f);
    n
}

/// A one-line text input of its own (not bound to a Record), at most `max_chars` characters,
/// starting with `initial`.
pub fn input(w: &mut World, parent: NodeIdx, l: LayoutStyle, name: &str, initial: &str, max_chars: usize) -> NodeIdx {
    let f = w.field(parent, l, field_visual(), text(BODY, INK), FieldBinding::Local, false);
    w.semantics(f, Semantics { role: Role::TextInput, name: Some(name.into()), ..Default::default() });
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.field.max_chars = max_chars;
    }
    if !initial.is_empty() {
        w.set_field_text(f, initial);
    }
    f
}

/// The committed text of a field, trimmed.
pub fn field_text(w: &World, f: NodeIdx) -> String {
    w.field_text(f).map(|s| s.trim().to_string()).unwrap_or_default()
}

/// Runs `action` when Enter is pressed in field `f` (not while composing, not on key repeat).
pub fn on_submit(w: &mut World, f: NodeIdx, action: impl Fn(&mut World) + 'static) {
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.on_submit = Some(Action::Fn(Rc::new(move |w: &mut World, _| action(w))));
    }
}

/// Gives `n` a key handler (it runs before Content's defaults; return `true` when the key was
/// used) and makes it focusable.
pub fn on_key(w: &mut World, n: NodeIdx, f: impl Fn(&mut World, NodeIdx, u32, bool) -> bool + 'static) {
    let h = w.rows.handlers.entry(n).or_default();
    h.focusable = true;
    h.key = Some(Rc::new(f));
}

/// A region that takes presses without acting on them: the canvas below does not get them (a
/// panel's background, a dialog's card). It is the element's body: in edit mode a press there moves
/// the element, while a press on a control (a CLICK, TEXT or FOCUSABLE region) reaches the control.
/// For an opaque frame, solid in both modes (stage DS-38); see-through gaps take [`edit_body`].
pub fn block_input(w: &mut World, n: NodeIdx) {
    w.rows.handlers.entry(n).or_default();
    let item = w.rows.item[n as usize];
    w.hit_dirty.insert(item);
}

/// The element's body in edit mode only (stage DS-38, `hit_flags::EDIT_BODY`): over `n` (a
/// toolbar's row, whose gaps between its controls show the canvas), in edit mode a press selects
/// and moves the element and its edges resize it, and outside edit mode the pointer passes through
/// to what lies below. Its region comes before its children's, so the controls on it stay above
/// it and keep their presses in both modes.
pub fn edit_body(w: &mut World, n: NodeIdx) {
    w.rows.handlers.entry(n).or_default().edit_body = true;
    let item = w.rows.item[n as usize];
    w.hit_dirty.insert(item);
}

/// Gives control `n` a tooltip: the tooltip element shows `text` when the pointer enters the control
/// or the keyboard reaches it (`05ac` §5, TT2); `anchored`: it never times out (the toolbar's
/// controls, CC12, TT13). The text is the control's name, as its accessible name is (TT1).
pub fn tip(w: &mut World, n: NodeIdx, text: &str, anchored: bool) {
    let h = w.rows.handlers.entry(n).or_default();
    h.tooltip = Some(text.into());
    h.tooltip_anchored = anchored;
    let item = w.rows.item[n as usize];
    w.hit_dirty.insert(item);
}

/// A caption of control `control` kept current by a computation, which is also the control's
/// tooltip (a toggle that reads "Tiling on": TT1, a new label changes both): one computation for
/// both. Only the text changes, read when the tooltip shows, so the hit map is not rebuilt.
pub fn tip_label(w: &mut World, control: NodeIdx, l: LayoutStyle, style: TextStyle, anchored: bool, mut f: impl FnMut(&mut World) -> Arc<str> + 'static) -> NodeIdx {
    tip(w, control, "", anchored);
    w.bound_label(control, l, style, move |w| {
        let t = f(w);
        w.rows.handlers.entry(control).or_default().tooltip = Some(t.clone());
        t
    })
}

/// The info mark's side (TT6).
pub const INFO: f32 = 16.0;

/// Help for a control, shown through an info mark only while the tooltip setting is on (TT4–TT8,
/// `World::tooltip_setting`, off by default): a 16 × 16 mark appended to `row` (call this right
/// after the control, so the mark follows it), a button in the Tab order named "Info: {text}"
/// whose tooltip is the help; pressing it does nothing to the control (TT7). With the setting off
/// nothing is built and the layout is unchanged; turning it off takes every mark away (TT8).
pub fn help(w: &mut World, row: NodeIdx, help: impl Into<Arc<str>>) {
    let help: Arc<str> = help.into();
    if help.trim().is_empty() {
        return;
    }
    w.effect(move |w| {
        if !w.tooltip_setting() {
            return;
        }
        w.untrack(|w| {
            let mark = w.node(row, NodeKind::Box, LayoutStyle::row().fixed(INFO, INFO).align(Align::Centre, Align::Centre), Visual { fill: SURFACE, border: 1.0, border_colour: MUTED, radius: INFO * 0.5, shadow: None });
            w.label(mark, LayoutStyle::default(), text(10.0, MUTED), "i");
            make_button(w, mark, Some(format!("Info: {help}").into()), |_w| {});
            tip(w, mark, &help, false);
        });
    });
}

/// A signal-backed message for a status line, set from handlers.
pub fn say(w: &mut World, s: lince_content::reactive::Signal<Arc<str>>, msg: &str) {
    w.set(s, Arc::from(msg));
}

/// A button whose text a computation keeps current and whose accessible name is that text (a
/// toggle that reads "Tiling on" or "Tiling off").
pub fn toggle(w: &mut World, parent: NodeIdx, label: impl FnMut(&mut World) -> Arc<str> + 'static, f: impl Fn(&mut World) + 'static) -> NodeIdx {
    let n = w.bound_label(parent, LayoutStyle::default().pad(4.0), text(BODY, ACCENT), label);
    make_button(w, n, None, f);
    n
}

/// A section heading.
pub fn heading(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    let n = w.label(parent, LayoutStyle::default(), text(16.0, INK), s);
    w.semantics(n, Semantics { role: Role::Label, name: Some(s.into()), ..Default::default() });
    n
}

/// Children of `parent` kept in step with a list of keys: a key that appears gets its rows,
/// built by `build` in a scope of its own; a key that goes has its scope disposed; a key that
/// stays keeps its rows (and the text, caret and focus of its fields), moved into place, not
/// rebuilt. Everything belongs to the scope this is called in.
pub fn keyed<K: Clone + PartialEq + 'static>(w: &mut World, parent: NodeIdx, mut keys: impl FnMut(&mut World) -> Vec<K> + 'static, build: impl Fn(&mut World, NodeIdx, &K) -> NodeIdx + 'static) {
    use lince_content::reactive::ScopeId;
    let host = w.current_scope();
    let mut shown: Vec<(K, ScopeId, NodeIdx)> = Vec::new();
    w.effect(move |w| {
        let want = keys(w);
        w.untrack(|w| {
            let mut kept: Vec<(K, ScopeId, NodeIdx)> = Vec::with_capacity(want.len());
            for (k, s, n) in shown.drain(..) {
                if want.contains(&k) {
                    kept.push((k, s, n));
                } else if w.rt.scope_alive(s) {
                    w.dispose(s);
                }
            }
            let mut next: Vec<(K, ScopeId, NodeIdx)> = Vec::with_capacity(want.len());
            for k in &want {
                if next.iter().any(|e| e.0 == *k) {
                    continue;
                }
                match kept.iter().position(|x| x.0 == *k) {
                    Some(j) => next.push(kept.swap_remove(j)),
                    None => {
                        let s = w.new_scope_in(host);
                        let n = w.within(s, |w| build(w, parent, k));
                        next.push((k.clone(), s, n));
                    }
                }
            }
            // Children in the wanted order (owners move without being re-encoded).
            let order: Vec<NodeIdx> = next.iter().map(|e| e.2).filter(|n| w.rows.is_live(*n)).collect();
            let actual: Vec<NodeIdx> = w.rows.children(parent).filter(|c| order.contains(c)).collect();
            if actual != order {
                for &n in &order {
                    w.rows.detach(n);
                    w.rows.append(parent, n);
                    w.rows.mark(n, lince_content::rows::dirty::PLACE);
                    if w.owners.contains_key(&n) {
                        w.moved_owners.insert(n);
                    }
                }
                let item = w.rows.item[parent as usize];
                w.rows.mark(parent, lince_content::rows::dirty::STRUCT | lince_content::rows::dirty::MEASURE);
                let b = w.rows.content_boundary(parent);
                w.paint_dirty.insert(b);
                w.layout_dirty.insert(item);
                w.hit_dirty.insert(item);
            }
            shown = next;
        });
    });
}
