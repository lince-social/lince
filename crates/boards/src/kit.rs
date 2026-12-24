use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics, dirty};
use lince_content::style::{Align, LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::world::World;
use lince_controls::look;
use lince_controls::theme::{Token, token};
use std::rc::Rc;
use std::sync::Arc;

pub use lince_content::lang::{Token as Tr, tr, tr_text};

pub use look::{
    ACCENT, BODY, BORDER, DANGER, DIVIDER as EDGE, EDGE as CONTROL_BORDER, INK, LEAD, MUTED, PANEL,
    RADIUS as CONTROL_RADIUS, SECTION, SELECTED, SMALL, STATUS, SUBTITLE, SURFACE,
    SURFACE as BACKGROUND, TITLE,
};

pub const EMPHASIS: u32 = look::mixed(Token::Ink, Token::Surface, 3);
pub const CODE: u32 = look::WARNING;
pub const CODE_FILL: u32 = look::mixed(Token::Surface, Token::Ink, 2);

pub fn text(size: f32, colour: u32) -> TextStyle {
    TextStyle {
        line_height: 1.3,
        ..look::text(size, colour)
    }
}

pub const CANVAS: u32 = token(Token::CanvasBackground);

pub fn frame(w: &mut World, root: NodeIdx) -> NodeIdx {
    w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .pad(look::CASTLE_PAD)
            .gap(look::CASTLE_GAP)
            .clip(),
        look::castle_visual(),
    )
}

pub fn header(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .gap(look::CASTLE_GAP)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    )
}

pub use look::{button_visual, floating_visual as card_visual};

pub fn pad_xy(l: LayoutStyle, x: f32, y: f32) -> LayoutStyle {
    l.pad_xy(x, y)
}

pub fn button_layout(l: LayoutStyle) -> LayoutStyle {
    look::button_size(l).align(l.align[0], Align::Centre)
}

fn button_box(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        button_layout(LayoutStyle::row()),
        button_visual(),
    )
}

pub fn title(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    let t = w.label(parent, LayoutStyle::default(), text(look::SECTION, INK), s);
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

pub fn label(w: &mut World, parent: NodeIdx, size: f32, colour: u32, s: &str) -> NodeIdx {
    let n = w.label(parent, LayoutStyle::default(), text(size, colour), s);
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some(s.into()),
            ..Default::default()
        },
    );
    n
}

pub fn value_label(
    w: &mut World,
    parent: NodeIdx,
    l: LayoutStyle,
    size: f32,
    colour: u32,
    name: &str,
    f: impl FnMut(&mut World) -> Arc<str> + 'static,
) -> NodeIdx {
    let n = w.bound_label(parent, l, text(size, colour), f);
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some(name.into()),
            ..Default::default()
        },
    );
    n
}

pub fn status(
    w: &mut World,
    parent: NodeIdx,
    f: impl FnMut(&mut World) -> Arc<str> + 'static,
) -> NodeIdx {
    look::live_output(w, parent, "status", text(look::STATUS, INK), f)
}

use look::make_button;

pub fn button(
    w: &mut World,
    parent: NodeIdx,
    s: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = button_box(w, parent);
    w.label(b, LayoutStyle::default(), text(14.0, INK), s);
    make_button(w, b, Some(s.into()), f);
    b
}

pub fn bound_button(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    label: impl FnMut(&mut World) -> Arc<str> + 'static,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = button_box(w, parent);
    w.bound_label(b, LayoutStyle::default(), text(14.0, INK), label);
    make_button(w, b, Some(name.into()), f);
    b
}

pub fn text_button(
    w: &mut World,
    parent: NodeIdx,
    l: LayoutStyle,
    style: TextStyle,
    label: impl FnMut(&mut World) -> Arc<str> + 'static,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(parent, NodeKind::Box, button_layout(l), button_visual());
    let ll = if matches!(l.size[0], Sizing::Fill(_)) {
        LayoutStyle::default().w(Sizing::Fill(1.0))
    } else {
        LayoutStyle::default()
    };
    w.bound_label(b, ll, style, label);
    make_button(w, b, None, f);
    b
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

thread_local! {
    static SHOWN: std::cell::RefCell<Vec<(u8, u8)>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn follow_shown(w: &mut World) {
    let root = w.rt.root();
    w.within(root, |w| {
        w.on_shell(Rc::new(
            |_w: &mut World, ev: &lince_content::world::ShellEvent| {
                if let lince_content::world::ShellEvent::WorkspaceShown { output, workspace } = ev {
                    SHOWN.with(|s| {
                        let mut s = s.borrow_mut();
                        s.retain(|(o, _)| o != output);
                        s.push((*output, *workspace));
                    });
                }
            },
        ));
    });
}

pub const DIALOG_WIDTH: f32 = 400.0;

pub fn dialog(
    w: &mut World,
    title: &str,
    about: lince_content::vocab::ItemId,
    build: impl Fn(&mut World, NodeIdx) + 'static,
) -> Option<lince_content::vocab::ItemId> {
    use lince_content::vocab::{CoverRect, Pose, Visible, layer};
    let item = w
        .alloc_item()
        .unwrap_or_else(lince_controls::screen::next_item);
    let workspace = SHOWN.with(|s| {
        s.borrow()
            .iter()
            .min_by_key(|(o, _)| *o)
            .map_or(0, |(_, ws)| *ws)
    });
    let name: Arc<str> = Arc::from(title);
    let builder: lince_content::world::Builder =
        Rc::new(move |w: &mut World, _item, root: NodeIdx| {
            w.set_layout(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .align(Align::Centre, Align::Centre),
            );
            w.set_visual(
                root,
                Visual {
                    fill: look::SCRIM,
                    ..Visual::NONE
                },
            );
            let card = w.node(
                root,
                NodeKind::Box,
                LayoutStyle {
                    max: [DIALOG_WIDTH, f32::INFINITY],
                    ..LayoutStyle::column()
                        .w(Sizing::Fill(0.95))
                        .pad(16.0)
                        .gap(12.0)
                },
                Visual {
                    fill: BACKGROUND,
                    ..Visual::NONE
                },
            );
            w.semantics(
                card,
                Semantics {
                    role: Role::Dialog,
                    name: Some(name.clone()),
                    modal: true,
                    ..Default::default()
                },
            );
            look::block_input(w, card);
            build(w, card);
        });
    w.declare_beside(
        item,
        title,
        builder,
        about,
        lince_content::world::DeclareAt {
            workspace,
            pose: Pose::flat(0.0, 0.0),
            size: [DIALOG_WIDTH, 240.0],
            layer: layer::TUTORIAL,
        },
    );
    w.fill(item, Some(CoverRect::Output));
    w.set_visible(item, Visible::Shown(true));
    w.modal(item, true);
    w.build_item(item);
    Some(item)
}

pub fn close_dialog(w: &mut World, item: lince_content::vocab::ItemId) {
    w.modal(item, false);
    w.dismiss(item);
    w.remove_item(item);
}

pub fn set_field_text(w: &mut World, f: NodeIdx, s: &str) {
    w.set_field_text(f, s);
}

pub fn sub_rows(
    w: &mut World,
    sub: lince_content::bus::SubId,
) -> Vec<lince_content::bus::RecordId> {
    let keys = w.sub_keys(sub);
    let recs = w
        .store
        .subs
        .get(&sub)
        .map(|s| s.records.clone())
        .unwrap_or_default();
    keys.into_iter()
        .map(|k| recs.get(&k).copied().unwrap_or(k))
        .collect()
}

pub fn kept<T: 'static>(w: &mut World, scope: ScopeId, v: T) -> Signal<T> {
    w.within(scope, |w| w.signal(v))
}

pub fn keyed<K: Copy + Eq + std::hash::Hash + 'static>(
    w: &mut World,
    parent: NodeIdx,
    keys: impl FnMut(&mut World) -> Vec<K> + 'static,
    build: impl Fn(&mut World, NodeIdx, K) -> NodeIdx + 'static,
) {
    keyed_before(w, parent, Rc::new(std::cell::Cell::new(None)), keys, build);
}

pub fn keyed_before<K: Copy + Eq + std::hash::Hash + 'static>(
    w: &mut World,
    parent: NodeIdx,
    tail: Rc<std::cell::Cell<Option<NodeIdx>>>,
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
            let tail = tail.get().filter(|t| w.rows.is_live(*t));
            let tail_last = tail.is_none_or(|t| w.rows.children(parent).last() == Some(t));
            if actual != wanted || !tail_last {
                reorder(w, parent, wanted.into_iter().chain(tail));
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
