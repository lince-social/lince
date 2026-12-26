use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics, dirty};
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::world::World;
use lince_controls::look;
use lince_controls::theme::Token;
use std::sync::Arc;

pub use lince_content::lang::{Token as Tr, tr, tr_text};

pub use look::{
    ACCENT, BODY, BORDER, DANGER, DIVIDER as EDGE, INK, INK as SAND_INK, LEAD, MUTED, PANEL,
    SECTION, SELECTED, SMALL, STATUS, SUBTITLE, SURFACE, TITLE, WARNING as WARN,
};
pub const EMPHASIS: u32 = look::mixed(Token::Ink, Token::Surface, 3);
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

pub fn boxed_button(
    w: &mut World,
    parent: NodeIdx,
    s: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = look::boxed_button(w, parent, look::button_size(LayoutStyle::row()), s, f);
    tip(w, b, s);
    b
}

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
        LayoutStyle::default()
            .pad(look::INPUT_PAD)
            .min_w(look::MIN_TARGET)
            .min_h(look::BUTTON_MIN_H),
        text(size, SAND_INK),
        label,
    );
    make_button(w, b, Some(name.into()), f);
    if label != name {
        tip(w, b, name);
    }
    b
}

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
    w.label(b, LayoutStyle::default(), text(look::BODY, INK), s);
    make_button(w, b, Some(s.into()), f);
    b
}

pub use look::text;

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

pub fn title(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    let t = w.label(parent, LayoutStyle::default(), text(look::SUBTITLE, INK), s);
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

pub fn row(w: &mut World, parent: NodeIdx, gap: f32) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row().w(Sizing::Fill(1.0)).gap(gap),
        Visual::NONE,
    )
}

pub fn column(w: &mut World, parent: NodeIdx, gap: f32) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(gap),
        Visual::NONE,
    )
}

pub use look::{label, value_label};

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
    look::copyable_output(w, n);
    w.effect(move |w| {
        let empty = w.read(said).is_empty();
        w.untrack(|w| {
            w.set_layout(
                n,
                if empty {
                    shown.h(Sizing::Fixed(0.0)).clip()
                } else {
                    shown
                },
            )
        });
    });
    n
}

pub fn status(
    w: &mut World,
    parent: NodeIdx,
    f: impl FnMut(&mut World) -> Arc<str> + 'static,
) -> NodeIdx {
    look::live_output(w, parent, "status", text(look::STATUS, MUTED), f)
}

use look::make_button;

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

pub fn button(
    w: &mut World,
    parent: NodeIdx,
    s: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    boxed_button(w, parent, s, f)
}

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

pub fn tip(w: &mut World, n: NodeIdx, text: &str) {
    look::tip(w, n, text, false);
}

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

pub fn kept<T: 'static>(w: &mut World, scope: ScopeId, v: T) -> Signal<T> {
    w.within(scope, |w| w.signal(v))
}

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
