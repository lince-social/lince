//! The look and the small controls the Record components share: colours, text styles, a frame, titles,
//! buttons, inputs, status lines and keyed children. Every control has a role and a name (X3), so
//! screen readers and the test protocol find it; buttons take the keyboard (Tab reaches them,
//! Enter and Space press them).

use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics, dirty};
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::world::World;
use lince_controls::look;
use lince_controls::theme::Token;
use std::sync::Arc;

/// A label in the interface's language: `kit::tr(kit::Tr::Save)`, from the product's catalogue
/// (`lince_content::lang`). A label the catalogue has no key for is plain English text; a name
/// that comes as English text (a table of constants) goes through `kit::tr_text`.
pub use lince_content::lang::{Token as Tr, tr, tr_text};

pub use look::{
    ACCENT, BORDER, DANGER, DIVIDER as EDGE, INK, INK as SAND_INK, MUTED, PANEL, SELECTED, SURFACE,
    WARNING as WARN,
};
/// Emphasised text: between the text and the secondary text.
pub const EMPHASIS: u32 = look::mixed(Token::Ink, Token::Surface, 3);
/// A code block's background: two steps off the panel.
pub const CODE_FILL: u32 = look::mixed(Token::Surface, Token::Ink, 2);

pub use look::{
    castle_visual, field_visual as editor_visual, panel_visual as popup_visual, sand_visual,
};

pub fn button_visual(fill: u32) -> Visual {
    Visual {
        fill,
        ..look::button_visual()
    }
}

/// A bordered button named and tooltipped by its label.
pub fn boxed_button(
    w: &mut World,
    parent: NodeIdx,
    s: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        look::button_size(LayoutStyle::row()).align(
            lince_content::style::Align::Centre,
            lince_content::style::Align::Centre,
        ),
        button_visual(0),
    );
    w.label(b, LayoutStyle::default(), text(look::BODY, SAND_INK), s);
    make_button(w, b, Some(s.into()), f);
    tip(w, b, s);
    b
}

/// A filled button of a Castle's form (`protein_castle::ui::button`): the buttons' frame on
/// "Panel background", 8 × 5 px padding, its 14 px label in the item's text colour, named `name`
/// (its tooltip too, when it differs from the label).
pub fn surface_button(
    w: &mut World,
    parent: NodeIdx,
    label: &str,
    name: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        look::button_size(LayoutStyle::row()).align(
            lince_content::style::Align::Centre,
            lince_content::style::Align::Centre,
        ),
        button_visual(PANEL),
    );
    w.label(b, LayoutStyle::default(), text(look::BODY, SAND_INK), label);
    make_button(w, b, Some(name.into()), f);
    if label != name {
        tip(w, b, name);
    }
    b
}

/// A borderless button (`sand::Borderless`): its label `size` px in the item's text colour, named
/// `name` (its tooltip too, when it differs from the label).
pub fn plain_button(
    w: &mut World,
    parent: NodeIdx,
    label: &str,
    size: f32,
    name: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.label(
        parent,
        LayoutStyle::default().pad(3.0),
        text(size, SAND_INK),
        label,
    );
    make_button(w, b, Some(name.into()), f);
    if label != name {
        tip(w, b, name);
    }
    b
}

/// A button of a panel that is not a Sand (`record_creation::button`): the buttons' frame, at
/// least 32 px tall, 6 px inside, its 14 px label in the interface's text colour. Its accessible name is its
/// label.
pub fn form_button(
    w: &mut World,
    parent: NodeIdx,
    s: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row().pad(6.0).min_h(32.0).align(
            lince_content::style::Align::Start,
            lince_content::style::Align::Centre,
        ),
        button_visual(0),
    );
    w.label(b, LayoutStyle::default(), text(14.0, INK), s);
    make_button(w, b, Some(s.into()), f);
    b
}

pub use look::text;

/// The frame a component draws its rows in: a column filling the item, on the Sand's own surface, 10 px
/// inside, 8 px between its rows (`sand_panel::frame`).
pub fn frame(w: &mut World, root: NodeIdx) -> NodeIdx {
    w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .pad(look::PANEL_PAD)
            .gap(look::PANEL_GAP),
        sand_visual(),
    )
}

/// A component's title, named by its text.
pub fn title(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    let t = w.label(parent, LayoutStyle::default(), text(15.0, INK), s);
    w.semantics(
        t,
        Semantics {
            role: Role::Label,
            name: Some(s.into()),
            ..Default::default()
        },
    );
    t
}

/// A row of controls.
pub fn row(w: &mut World, parent: NodeIdx, gap: f32) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row().w(Sizing::Fill(1.0)).gap(gap),
        Visual::NONE,
    )
}

/// A column filling its parent's width.
pub fn column(w: &mut World, parent: NodeIdx, gap: f32) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(gap),
        Visual::NONE,
    )
}

pub use look::{label, value_label};

/// A label kept current by a computation, named `name`, that takes no room while its text is
/// empty (the old interface spawned such a line only when it had something to say).
pub fn line_when_said(
    w: &mut World,
    parent: NodeIdx,
    size: f32,
    colour: u32,
    name: &str,
    live: bool,
    f: impl FnMut(&mut World) -> Arc<str> + 'static,
) -> NodeIdx {
    let said = w.memo(f);
    let shown = LayoutStyle::default().w(Sizing::Fill(1.0));
    let n = w.bound_label(parent, shown, text(size, colour), move |w| w.read(said));
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some(name.into()),
            live: live.then_some(Live::Polite),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        let empty = w.read(said).is_empty();
        w.untrack(|w| {
            w.set_layout(
                n,
                if empty {
                    shown.h(Sizing::Fixed(0.0))
                } else {
                    shown
                },
            )
        });
    });
    n
}

/// The status line of a component: named "status", its text its value, announced politely to
/// assistive technology when it changes.
pub fn status(
    w: &mut World,
    parent: NodeIdx,
    f: impl FnMut(&mut World) -> Arc<str> + 'static,
) -> NodeIdx {
    let n = w.bound_label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        text(look::STATUS, MUTED),
        f,
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some("status".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    n
}

use look::make_button;

/// The old Castles' button (`sand_panel::button`, the look every button took): the buttons' frame,
/// 8 × 5 px inside, at least 30 px tall, its 14 px label in the item's text colour.
fn button_box(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        look::button_size(LayoutStyle::row()).align(
            lince_content::style::Align::Centre,
            lince_content::style::Align::Centre,
        ),
        button_visual(0),
    )
}

/// A button with a fixed label (the old Castles' bordered button); its accessible name and its
/// tooltip are the label.
pub fn button(
    w: &mut World,
    parent: NodeIdx,
    s: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    boxed_button(w, parent, s, f)
}

/// A button whose accessible name says more than its label (a short word under a full sentence,
/// as an icon button's): the name is its tooltip too.
pub fn named_button(
    w: &mut World,
    parent: NodeIdx,
    label: &str,
    name: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let n = button_box(w, parent);
    w.label(n, LayoutStyle::default(), text(look::BODY, SAND_INK), label);
    make_button(w, n, Some(name.into()), f);
    tip(w, n, name);
    n
}

/// Gives control `n` the tooltip `text` (shown on hover, or when the keyboard reaches it).
pub fn tip(w: &mut World, n: NodeIdx, text: &str) {
    w.rows.handlers.entry(n).or_default().tooltip = Some(text.into());
    let item = w.rows.item[n as usize];
    w.hit_dirty.insert(item);
}

/// A button whose label a computation keeps current, under a fixed accessible name.
pub fn bound_button(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    label: impl FnMut(&mut World) -> Arc<str> + 'static,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let n = button_box(w, parent);
    w.bound_label(n, LayoutStyle::default(), text(look::BODY, SAND_INK), label);
    make_button(w, n, Some(name.into()), f);
    n
}

/// A button named by its own (changing) text, as list rows' title buttons are.
pub fn text_button(
    w: &mut World,
    parent: NodeIdx,
    l: LayoutStyle,
    style: TextStyle,
    label: impl FnMut(&mut World) -> Arc<str> + 'static,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let n = w.bound_label(parent, l, style, label);
    make_button(w, n, None, f);
    n
}

pub use look::{field_text, field_visual, on_submit};

/// A local one-line field. The caller owns the length limit.
pub fn input(w: &mut World, parent: NodeIdx, name: &str, max_chars: usize) -> NodeIdx {
    look::input(
        w,
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        name,
        "",
        max_chars,
    )
}

/// A new identity as the backend writes them: `prefix`, "_" and a ULID (the time in milliseconds
/// and 80 random bits, Crockford base 32): a Record's (`r`), a schema field's or a choice's.
pub fn new_id(prefix: &str) -> Arc<str> {
    use std::hash::{BuildHasher, Hasher};
    const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let random = |n: u64| {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(n ^ millis);
        h.finish()
    };
    let entropy = (u128::from(random(1)) << 64 | u128::from(random(2))) & ((1 << 80) - 1);
    let value = (u128::from(millis) << 80) | entropy;
    let mut s = String::with_capacity(prefix.len() + 27);
    s.push_str(prefix);
    s.push('_');
    for i in (0..26).rev() {
        s.push(char::from(ALPHABET[((value >> (i * 5)) & 31) as usize]));
    }
    Arc::from(s)
}

/// A signal created outside every item's scope: view state that survives the item being
/// released and rebuilt (PORTING §5).
pub fn kept<T: 'static>(w: &mut World, scope: ScopeId, v: T) -> Signal<T> {
    w.within(scope, |w| w.signal(v))
}

/// Children of `parent` kept in step with a list of keys (a few dozen at most: sections, chips,
/// open rows). A key that appears gets its rows, built by `build` in a scope of its own; a key
/// that goes has its scope disposed; a key that moves keeps its rows, which are moved, not
/// rebuilt. Unchanged keys cost nothing. Everything belongs to the scope this is called in.
pub fn keyed<K: Copy + Eq + std::hash::Hash + 'static>(
    w: &mut World,
    parent: NodeIdx,
    mut keys: impl FnMut(&mut World) -> Vec<K> + 'static,
    build: impl Fn(&mut World, NodeIdx, K) -> NodeIdx + 'static,
) {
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
            let mut actual: Vec<NodeIdx> = kept.iter().map(|e| e.2).collect();
            let mut next: Vec<(K, ScopeId, NodeIdx)> = Vec::with_capacity(want.len());
            for k in &want {
                if next.iter().any(|e| e.0 == *k) {
                    continue;
                }
                match kept.iter().position(|x| x.0 == *k) {
                    Some(j) => next.push(kept.swap_remove(j)),
                    None => {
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
