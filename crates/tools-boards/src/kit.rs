//! The look and the small controls every board shares: colours, text styles, a frame, titles,
//! buttons, text inputs and status lines. Each control has a role and a name (X3), so screen
//! readers and the test protocol find it; buttons take the keyboard (Tab reaches them, Enter
//! and Space press them).

use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::{dirty, Action, Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::world::{FieldBinding, World};
use lince_controls::look;
use lince_controls::theme::Token;
use std::rc::Rc;
use std::sync::Arc;

/// A label in the interface's language: `kit::tr(kit::Tr::Save)`, from the product's catalogue
/// (`lince_content::lang`). A label the catalogue has no key for is plain English text; a name
/// that comes as English text (a table of constants) goes through `kit::tr_text`.
pub use lince_content::lang::{tr, tr_text, Token as Tr};

// The colours are the shared look's (`lince_controls::look`): references to the theme's tokens,
// which Content resolves and resolves again, in place, when the theme changes. Use them only in
// styles; never take one's channels apart (`crates/controls/HANDOFF.md`, "Theme").
/// Text.
pub const INK: u32 = look::INK;
/// Secondary text: counts, hints, ids.
pub const MUTED: u32 = look::MUTED;
/// Controls.
pub const ACCENT: u32 = look::ACCENT;
/// Errors and destructive controls.
pub const DANGER: u32 = look::DANGER;
/// A tool's frame.
pub const PANEL: u32 = look::PANEL;
/// Lists, fields, cards.
pub const SURFACE: u32 = look::SURFACE;
/// The selected row.
pub const SELECTED: u32 = look::SELECTED;
/// Field borders and separators.
pub const BORDER: u32 = look::BORDER;
/// A rule and a quote's bar: lighter than a field's border.
pub const EDGE: u32 = look::mixed(Token::Surface, Token::Ink, 3);
/// Emphasised text: between the text and the secondary text.
pub const EMPHASIS: u32 = look::mixed(Token::Ink, Token::Surface, 3);
/// Inline code.
pub const CODE: u32 = look::WARNING;
/// A code block's background: two steps off the panel.
pub const CODE_FILL: u32 = look::mixed(Token::Surface, Token::Ink, 2);

/// A text style of the shared face.
pub fn text(size: f32, colour: u32) -> TextStyle {
    TextStyle { face: 0, size, line_height: 1.3, colour }
}

/// The frame every tool draws its rows in: a column filling the item.
pub fn frame(w: &mut World, root: NodeIdx) -> NodeIdx {
    w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(10.0).gap(6.0), Visual { fill: PANEL, radius: 8.0, ..Visual::NONE })
}

/// A tool's title.
pub fn title(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    let t = w.label(parent, LayoutStyle::default(), text(15.0, INK), s);
    w.semantics(t, Semantics { role: Role::Label, name: Some(s.into()), ..Default::default() });
    t
}

/// A row of controls.
pub fn row(w: &mut World, parent: NodeIdx, gap: f32) -> NodeIdx {
    w.node(parent, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(gap), Visual::NONE)
}

/// A fixed label with a role and a name.
pub fn label(w: &mut World, parent: NodeIdx, size: f32, colour: u32, s: &str) -> NodeIdx {
    let n = w.label(parent, LayoutStyle::default(), text(size, colour), s);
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

/// The status line of a tool: named "status", its text its value, announced politely to
/// assistive technology when it changes (`05ah` step 2).
pub fn status(w: &mut World, parent: NodeIdx, f: impl FnMut(&mut World) -> Arc<str> + 'static) -> NodeIdx {
    let n = w.bound_label(parent, LayoutStyle::default().w(Sizing::Fill(1.0)), text(12.0, MUTED), f);
    w.semantics(n, Semantics { role: Role::Label, name: Some("status".into()), live: Some(Live::Polite), ..Default::default() });
    n
}

fn make_button(w: &mut World, n: NodeIdx, name: Option<Arc<str>>, f: impl Fn(&mut World) + 'static) {
    w.on_click(n, Action::Fn(Rc::new(move |w: &mut World, _| f(w))));
    w.rows.handlers.entry(n).or_default().focusable = true;
    w.semantics(n, Semantics { role: Role::Button, name, ..Default::default() });
}

/// A button with a fixed label; its accessible name is the label.
pub fn button(w: &mut World, parent: NodeIdx, s: &str, f: impl Fn(&mut World) + 'static) -> NodeIdx {
    let n = w.label(parent, LayoutStyle::default().pad(3.0), text(13.0, ACCENT), s);
    make_button(w, n, Some(s.into()), f);
    n
}

/// A button whose label a computation keeps current, under a fixed accessible name.
pub fn bound_button(w: &mut World, parent: NodeIdx, name: &str, label: impl FnMut(&mut World) -> Arc<str> + 'static, f: impl Fn(&mut World) + 'static) -> NodeIdx {
    let n = w.bound_label(parent, LayoutStyle::default().pad(3.0), text(13.0, ACCENT), label);
    make_button(w, n, Some(name.into()), f);
    n
}

/// A button named by its own (changing) text, as list rows' title buttons are.
pub fn text_button(w: &mut World, parent: NodeIdx, l: LayoutStyle, style: TextStyle, label: impl FnMut(&mut World) -> Arc<str> + 'static, f: impl Fn(&mut World) + 'static) -> NodeIdx {
    let n = w.bound_label(parent, l, style, label);
    make_button(w, n, None, f);
    n
}

/// The look of an editable field.
pub fn field_visual() -> Visual {
    Visual { fill: SURFACE, border: 1.0, border_colour: BORDER, radius: 4.0, shadow: None }
}

/// A one-line text input of its own (not bound to a Record), at most `max_chars` characters.
pub fn input(w: &mut World, parent: NodeIdx, name: &str, max_chars: usize) -> NodeIdx {
    let f = w.field(parent, LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0), field_visual(), text(13.0, INK), FieldBinding::Local, false);
    w.semantics(f, Semantics { role: Role::TextInput, name: Some(name.into()), ..Default::default() });
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.field.max_chars = max_chars;
    }
    f
}

/// The committed text of a field, trimmed.
pub fn field_text(w: &World, f: NodeIdx) -> String {
    w.field_text(f).map(|s| s.trim().to_string()).unwrap_or_default()
}

/// Replaces a field's text (clearing it after a send).
pub fn set_field_text(w: &mut World, f: NodeIdx, s: &str) {
    w.set_field_text(f, s);
}

/// Runs `action` when Enter is pressed in field `f` (not while composing, not on key repeat:
/// the field reports Enter only then).
pub fn on_submit(w: &mut World, f: NodeIdx, action: impl Fn(&mut World) + 'static) {
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.on_submit = Some(Action::Fn(Rc::new(move |w: &mut World, _| action(w))));
    }
}

/// The rows of subscription `sub`, as Records, tracked.
pub fn sub_rows(w: &mut World, sub: lince_content::bus::SubId) -> Vec<lince_content::bus::RecordId> {
    let keys = w.sub_keys(sub);
    let recs = w.store.subs.get(&sub).map(|s| s.records.clone()).unwrap_or_default();
    keys.into_iter().map(|k| recs.get(&k).copied().unwrap_or(k)).collect()
}

/// A signal created outside every item's scope: view state that survives the item being
/// released and rebuilt (PORTING §5).
pub fn kept<T: 'static>(w: &mut World, scope: ScopeId, v: T) -> Signal<T> {
    w.within(scope, |w| w.signal(v))
}

/// Children of `parent` kept in step with a list of keys (a few dozen at most: toasts, open
/// sections). A key that appears gets its rows, built by `build` in a scope of its own; a key
/// that goes has its scope disposed; a key that moves keeps its rows, which are moved, not
/// rebuilt. Unchanged keys cost nothing. Everything belongs to the scope this is called in.
pub fn keyed<K: Copy + Eq + std::hash::Hash + 'static>(w: &mut World, parent: NodeIdx, mut keys: impl FnMut(&mut World) -> Vec<K> + 'static, build: impl Fn(&mut World, NodeIdx, K) -> NodeIdx + 'static) {
    let host = w.current_scope();
    let mut shown: Vec<(K, ScopeId, NodeIdx)> = Vec::new();
    w.effect(move |w| {
        let want = keys(w);
        w.untrack(|w| {
            // Gone: their scopes go, and their rows with them.
            let mut kept: Vec<(K, ScopeId, NodeIdx)> = Vec::with_capacity(want.len());
            for (k, s, n) in shown.drain(..) {
                if want.contains(&k) {
                    kept.push((k, s, n));
                } else if w.rt.scope_alive(s) {
                    w.dispose(s);
                }
            }
            // The children as they stand: the kept rows in their old order, then the new rows,
            // which `build` appends.
            let mut actual: Vec<NodeIdx> = kept.iter().map(|e| e.2).collect();
            let mut next: Vec<(K, ScopeId, NodeIdx)> = Vec::with_capacity(want.len());
            for k in &want {
                if next.iter().any(|e| e.0 == *k) {
                    continue;
                }
                match kept.iter().position(|x| x.0 == *k) {
                    Some(j) => next.push(kept.swap_remove(j)),
                    None => {
                        // New: built in a scope of its own under the host.
                        let s = w.new_scope_in(host);
                        let n = w.within(s, |w| build(w, parent, *k));
                        actual.push(n);
                        next.push((*k, s, n));
                    }
                }
            }
            let wanted: Vec<NodeIdx> = next.iter().map(|e| e.2).collect();
            if actual != wanted {
                reorder(w, parent, wanted.into_iter());
            }
            shown = next;
        });
    });
}

/// Puts the given children of `parent` in this order, after any other children. Owners move
/// without being re-encoded.
fn reorder(w: &mut World, parent: NodeIdx, order: impl Iterator<Item = NodeIdx>) {
    let order: Vec<NodeIdx> = order.filter(|n| w.rows.is_live(*n)).collect();
    for &n in &order {
        w.rows.detach(n);
        w.rows.append(parent, n);
        w.rows.mark(n, dirty::PLACE);
        if w.owners.contains_key(&n) {
            w.moved_owners.insert(n);
        }
    }
    let item = w.rows.item[parent as usize];
    w.rows.mark(parent, dirty::STRUCT | dirty::MEASURE);
    let b = w.rows.content_boundary(parent);
    w.paint_dirty.insert(b);
    w.layout_dirty.insert(item);
    w.hit_dirty.insert(item);
}
