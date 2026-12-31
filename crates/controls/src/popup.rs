use crate::screen;
use lince_content::reactive::RtExt;
use lince_content::rows::{KeyHandler, NodeIdx};
use lince_content::vocab::{ItemId, PopupSide, Pose};
use lince_content::world::{Builder, DeclareAt, ShellEvent, World};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub type OnClose = Rc<dyn Fn(&mut World)>;

struct Open {
    popup: ItemId,
    anchor_item: ItemId,
    anchor: NodeIdx,
    binding: u32,
    on_close: Option<OnClose>,
}

thread_local! {
    static OPEN: RefCell<Vec<Open>> = const { RefCell::new(Vec::new()) };
    static LISTENING: Cell<bool> = const { Cell::new(false) };
    static FREE: RefCell<Vec<(ItemId, u64)>> = const { RefCell::new(Vec::new()) };
}

fn take_id(w: &mut World) -> ItemId {
    let now = w.now_ns;
    let reused = FREE.with(|f| {
        let mut f = f.borrow_mut();
        let i = f.iter().position(|&(_, t)| t != now)?;
        Some(f.swap_remove(i).0)
    });
    reused
        .or_else(|| w.alloc_item())
        .unwrap_or_else(screen::next_item)
}

#[derive(Clone, Debug)]
pub struct PopupDef {
    pub title: String,
    pub size: [f32; 2],
    pub side: PopupSide,
    pub layer: u8,
}

fn listen(w: &mut World) {
    if LISTENING.with(|l| l.replace(true)) {
        return;
    }
    let root = w.rt.root();
    w.within(root, |w| {
        w.on_shell(Rc::new(|w: &mut World, ev: &ShellEvent| {
            if let ShellEvent::PopupDismissed { popup } = ev {
                close(w, *popup);
            }
        }));
    });
}

pub fn open(
    w: &mut World,
    anchor: NodeIdx,
    def: PopupDef,
    build: Builder,
    on_close: Option<OnClose>,
) -> Option<ItemId> {
    if w.rows.is_live(anchor)
        && let Some(id) = anchored(anchor, w.rows.ver[anchor as usize])
    {
        close(w, id);
        return None;
    }
    open_at(w, anchor, None, def, build, on_close)
}

pub fn open_at(
    w: &mut World,
    anchor: NodeIdx,
    point: Option<[f32; 2]>,
    def: PopupDef,
    build: Builder,
    on_close: Option<OnClose>,
) -> Option<ItemId> {
    if !w.rows.is_live(anchor) {
        return None;
    }
    listen(w);
    let binding = w.rows.ver[anchor as usize];
    let anchor_item = w.rows.item[anchor as usize];
    let keep = OPEN.with(|o| {
        o.borrow()
            .iter()
            .position(|p| p.popup == anchor_item)
            .map_or(0, |i| i + 1)
    });
    close_from(w, keep);
    if !w.rows.is_live(anchor) || w.rows.ver[anchor as usize] != binding {
        return None;
    }
    w.region_of(anchor)?;
    let mut parent = anchor;
    let mut build = build;
    while w.rows.is_live(parent) {
        if w.private_control_root(parent, None) {
            let inner = build;
            build = Rc::new(move |w, id, root| {
                w.part_key(root, "geist-authority");
                inner(w, id, root);
                w.part_key(root, "geist-authority");
            });
            break;
        }
        parent = w.rows.parent[parent as usize];
    }
    let popup = take_id(w);
    w.declare(
        popup,
        &def.title,
        build,
        DeclareAt {
            workspace: 0,
            pose: Pose::flat(0.0, 0.0),
            size: def.size,
            layer: def.layer,
        },
    );
    w.inherit_item_theme(popup, anchor_item);
    w.build_item(popup);
    if !w.popup_at(popup, anchor, point, def.size, def.side, def.layer) {
        w.remove_item(popup);
        w.close_popup(popup);
        FREE.with(|f| f.borrow_mut().push((popup, w.now_ns)));
        return None;
    }
    OPEN.with(|o| {
        o.borrow_mut().push(Open {
            popup,
            anchor_item,
            anchor,
            binding,
            on_close,
        })
    });
    Some(popup)
}

pub fn picker_trigger(w: &mut World, anchor: NodeIdx) {
    crate::dropdown::set_expanded(w, anchor, false);
    let binding = w.rows.ver[anchor as usize];
    w.on_cleanup(move |w| {
        if let Some(id) = anchored(anchor, binding) {
            close(w, id);
        }
    });
}

fn anchored(anchor: NodeIdx, binding: u32) -> Option<ItemId> {
    OPEN.with(|o| {
        o.borrow()
            .iter()
            .find(|p| p.anchor == anchor && p.binding == binding)
            .map(|p| p.popup)
    })
}

pub fn picker(
    w: &mut World,
    anchor: NodeIdx,
    def: PopupDef,
    build: Builder,
    on_close: Option<OnClose>,
) -> Option<ItemId> {
    if !w.rows.is_live(anchor) {
        return None;
    }
    let binding = w.rows.ver[anchor as usize];
    if let Some(id) = anchored(anchor, binding) {
        close(w, id);
        return None;
    }
    let closed: OnClose = Rc::new(move |w| {
        if let Some(f) = &on_close {
            f(w);
        }
        if w.rows.is_live(anchor) && w.rows.ver[anchor as usize] == binding {
            crate::dropdown::set_expanded(w, anchor, false);
            if w.focus.is_none() {
                w.set_focus(Some(anchor));
            }
        }
    });
    let body: Builder = Rc::new(move |w, item, root| {
        build(w, item, root);
        w.keep_tab(item, true);
        w.on_cleanup(move |w| w.keep_tab(item, false));
        if !w.focus.is_some_and(|(id, _)| id == item)
            && let Some(n) = w.focus_order_under(root).first().copied()
        {
            w.set_focus(Some(n));
        }
    });
    let opened = open(w, anchor, def, body, Some(closed));
    if w.rows.is_live(anchor) && w.rows.ver[anchor as usize] == binding {
        crate::dropdown::set_expanded(w, anchor, opened.is_some());
        if opened.is_none() && w.focus.is_none() {
            w.set_focus(Some(anchor));
        }
    }
    opened
}

pub fn panel_button(
    w: &mut World,
    parent: NodeIdx,
    title: &str,
    size: [f32; 2],
    build: Builder,
) -> NodeIdx {
    panel_with_setup(w, parent, title, size, |_, _| {}, build)
}

pub fn panel_with_setup(
    w: &mut World,
    parent: NodeIdx,
    title: &str,
    size: [f32; 2],
    setup: impl Fn(&mut World, ItemId) + 'static,
    build: Builder,
) -> NodeIdx {
    panel_at(
        w,
        parent,
        title,
        size,
        PopupSide::BelowCentred,
        setup,
        build,
    )
}

pub fn side_panel_button(
    w: &mut World,
    parent: NodeIdx,
    title: &str,
    size: [f32; 2],
    build: Builder,
) -> NodeIdx {
    panel_at(w, parent, title, size, PopupSide::Beside, |_, _| {}, build)
}

fn panel_at(
    w: &mut World,
    parent: NodeIdx,
    title: &str,
    size: [f32; 2],
    side: PopupSide,
    setup: impl Fn(&mut World, ItemId) + 'static,
    build: Builder,
) -> NodeIdx {
    use crate::look;
    let trigger = w.label(
        parent,
        look::button_layout(),
        look::text(look::BODY, look::INK),
        title,
    );
    w.set_visual(trigger, look::control_visual());
    panel_on(w, trigger, title, size, side, setup, build)
}

pub fn side_panel_icon(
    w: &mut World,
    parent: NodeIdx,
    icon: crate::icon::Icon,
    title: &str,
    size: [f32; 2],
    build: Builder,
) -> NodeIdx {
    let trigger = crate::icon::light_trigger(w, parent, icon, crate::look::INK);
    panel_on(w, trigger, title, size, PopupSide::Beside, |_, _| {}, build)
}

fn panel_on(
    w: &mut World,
    trigger: NodeIdx,
    title: &str,
    size: [f32; 2],
    side: PopupSide,
    setup: impl Fn(&mut World, ItemId) + 'static,
    build: Builder,
) -> NodeIdx {
    use crate::{icon, look};
    use lince_content::rows::{NodeKind, Role, Semantics};
    use lince_content::style::{LayoutStyle, Sizing};
    let title = title.to_owned();
    let content: Builder = {
        let title = title.clone();
        Rc::new(move |w, item, root| {
            setup(w, item);
            let frame = w.node(
                root,
                NodeKind::Box,
                look::column_layout()
                    .h(Sizing::Fill(1.))
                    .pad(look::PANEL_PAD)
                    .gap(look::PANEL_GAP)
                    .clip(),
                look::floating_visual(),
            );
            w.semantics(
                frame,
                Semantics {
                    role: Role::Dialog,
                    name: Some(title.as_str().into()),
                    ..Default::default()
                },
            );
            look::block_input(w, frame);
            let head = look::row(w, frame, look::ROW_GAP[0]);
            w.label(
                head,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::text(look::TITLE, look::INK),
                &title,
            );
            let dismiss = move |w: &mut World| close(w, item);
            let x = icon::icon_button_sized(
                w,
                head,
                icon::Icon::Close,
                &format!("Close {}", title.to_lowercase()),
                14.,
                7.,
                dismiss,
            );
            look::flat_button(w, x, 0);
            let body = look::form_body(w, frame);
            build(w, item, body);
            escape_closes(w, frame, Rc::new(dismiss));
            if !w.focus.is_some_and(|(id, _)| id == item) {
                w.set_focus(Some(x));
            }
        })
    };
    look::make_button(w, trigger, Some(title.as_str().into()), move |w| {
        picker(
            w,
            trigger,
            PopupDef {
                title: title.clone(),
                size,
                side,
                layer: lince_content::vocab::layer::MENU,
            },
            content.clone(),
            None,
        );
    });
    picker_trigger(w, trigger);
    trigger
}

pub fn is_open(popup: ItemId) -> bool {
    OPEN.with(|o| o.borrow().iter().any(|p| p.popup == popup))
}

pub fn open_popups() -> Vec<ItemId> {
    OPEN.with(|o| o.borrow().iter().map(|p| p.popup).collect())
}

pub fn close(w: &mut World, popup: ItemId) {
    if let Some(i) = OPEN.with(|o| o.borrow().iter().position(|p| p.popup == popup)) {
        close_from(w, i);
    }
}

pub fn close_all(w: &mut World) {
    close_from(w, 0);
}

pub fn close_for(w: &mut World, item: ItemId) {
    if let Some(i) = OPEN.with(|o| o.borrow().iter().position(|p| p.anchor_item == item)) {
        close_from(w, i);
    }
}

pub fn escape_closes(w: &mut World, root: NodeIdx, f: Rc<dyn Fn(&mut World)>) {
    let wrapped: Wrapped = Rc::default();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        stack.extend(w.rows.children(n));
        wrap(w, n, &f, &wrapped);
    }
    let (f2, known) = (f.clone(), wrapped.clone());
    w.effect(move |w| {
        let Some(n) = w.focus_tracked() else { return };
        w.untrack(|w| {
            if w.rows.is_live(root) && is_under(w, n, root) {
                wrap(w, n, &f2, &known);
            }
        });
    });
    let Some(item) = w.rows.item.get(root as usize).copied() else {
        return;
    };
    let mut item_root = root;
    while let Some(p) = w
        .rows
        .parent
        .get(item_root as usize)
        .copied()
        .filter(|p| *p != item_root && w.rows.is_live(*p))
    {
        item_root = p;
    }
    let alive = Rc::new(Cell::new(true));
    let a = alive.clone();
    w.on_cleanup(move |_| a.set(false));
    let h = w.rows.handlers.entry(item_root).or_default();
    let old = h.key.take();
    h.key = Some(Rc::new(move |w: &mut World, node, ks, repeat| {
        if ks == lince_content::text::keys::keysym::ESCAPE && alive.get() && w.rows.is_live(root) {
            let inside = match w.focus {
                Some((i, n)) if i == item => is_under(w, n, root),
                _ => true,
            };
            if inside {
                f(w);
                return true;
            }
        }
        old.as_ref().is_some_and(|o| o(w, node, ks, repeat))
    }));
}

type Wrapped = Rc<RefCell<rustc_hash::FxHashMap<NodeIdx, KeyHandler>>>;

fn wrap(w: &mut World, n: NodeIdx, f: &Rc<dyn Fn(&mut World)>, wrapped: &Wrapped) {
    let Some(h) = w.rows.handlers.get_mut(&n) else {
        return;
    };
    if !h.focusable {
        return;
    }
    if let (Some(now), Some(given)) = (&h.key, wrapped.borrow().get(&n))
        && Rc::ptr_eq(now, given)
    {
        return;
    }
    let old = h.key.take();
    let f = f.clone();
    let key: KeyHandler = Rc::new(move |w: &mut World, node, ks, repeat| {
        if ks == lince_content::text::keys::keysym::ESCAPE {
            if w.rows
                .semantics
                .get(&node)
                .is_some_and(|s| s.expanded == Some(true))
                && old.as_ref().is_some_and(|o| o(w, node, ks, repeat))
            {
                return true;
            }
            f(w);
            return true;
        }
        old.as_ref().is_some_and(|o| o(w, node, ks, repeat))
    });
    h.key = Some(key.clone());
    wrapped.borrow_mut().insert(n, key);
}

fn is_under(w: &World, mut n: NodeIdx, root: NodeIdx) -> bool {
    loop {
        if n == root {
            return true;
        }
        match w.rows.parent.get(n as usize) {
            Some(p) if w.rows.is_live(n) && *p != n => n = *p,
            _ => return false,
        }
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
        w.close_popup(p.popup);
        FREE.with(|f| f.borrow_mut().push((p.popup, w.now_ns)));
        if let Some(f) = p.on_close {
            f(w);
        }
    }
}
