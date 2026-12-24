use crate::model::Model;
use lince_content::reactive::{Memo, RtExt, ScopeId, Signal};
use lince_content::rows::{Action, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::vocab::{ItemId, Placed, PopupSide, Pose, layer};
use lince_content::world::{BodyHit, Builder, DeclareAt, World};
use lince_controls::look::{self, ACCENT, BORDER, INK, PANEL, SELECTED, SMALL};
use lince_controls::popup::{self, PopupDef};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub const TITLE: &str = "Compact group tabs";
pub const HEIGHT: f32 = 36.0;
pub const WIDTH: f32 = 400.0;
pub const TAB_MAX: f32 = 164.0;
pub const TAB_MIN: f32 = 72.0;
pub const GAP: f32 = 4.0;
pub const PAD: f32 = 2.0;
pub const MORE: &str = "More tabs";
pub const MORE_W: f32 = 32.0;
pub const TITLE_CHARS: usize = 16;
pub const MORE_ROW_H: f32 = 32.0;
pub const MORE_POPUP_W: f32 = 240.0;

pub fn caption(i: usize, name: &str) -> String {
    format!("{} · {}", i + 1, crate::edit::cut(name, TITLE_CHARS))
}

pub fn fitting(width: f32, n: usize) -> usize {
    let room = width - 2.0 * PAD;
    if n as f32 * TAB_MIN + n.saturating_sub(1) as f32 * GAP <= room {
        return n;
    }
    let k = ((room - MORE_W) / (TAB_MIN + GAP)).floor();
    (if k >= 1.0 { k as usize } else { 1 }).min(n)
}

pub fn window(first: usize, k: usize, n: usize, active: usize) -> usize {
    let first = first.min(n.saturating_sub(k));
    if active < first {
        active
    } else if active >= first + k {
        (active + 1).saturating_sub(k).min(n.saturating_sub(k))
    } else {
        first
    }
}

pub struct StripState {
    pub members: Signal<Vec<Placed>>,
    pub active: Signal<u32>,
    first: Cell<usize>,
    tabs: RefCell<Vec<(Placed, NodeIdx)>>,
}

impl StripState {
    pub fn tab_of(&self, member: Placed) -> Option<NodeIdx> {
        self.tabs
            .borrow()
            .iter()
            .find(|t| t.0 == member)
            .map(|t| t.1)
    }

    pub fn in_view(&self) -> Vec<Placed> {
        self.tabs.borrow().iter().map(|t| t.0).collect()
    }
}

struct Strip {
    group: u32,
    workspace: u8,
    item: ItemId,
    scope: ScopeId,
    st: Rc<StripState>,
}

pub struct TabsState {
    scope: ScopeId,
    strips: RefCell<Vec<Strip>>,
    free: RefCell<Vec<(ItemId, u64)>>,
}

impl TabsState {
    pub fn new(scope: ScopeId) -> TabsState {
        TabsState {
            scope,
            strips: RefCell::new(Vec::new()),
            free: RefCell::new(Vec::new()),
        }
    }

    pub fn strip_of(&self, group: u32) -> Option<(ItemId, u8)> {
        self.strips
            .borrow()
            .iter()
            .find(|s| s.group == group)
            .map(|s| (s.item, s.workspace))
    }

    pub fn state_of(&self, group: u32) -> Option<Rc<StripState>> {
        self.strips
            .borrow()
            .iter()
            .find(|s| s.group == group)
            .map(|s| s.st.clone())
    }

    pub fn count(&self) -> usize {
        self.strips.borrow().len()
    }

    pub fn strips(&self) -> Vec<(u32, ItemId, u8)> {
        self.strips
            .borrow()
            .iter()
            .map(|s| (s.group, s.item, s.workspace))
            .collect()
    }
}

pub fn group(
    w: &mut World,
    st: &TabsState,
    m: &Rc<Model>,
    workspace: u8,
    group: u32,
    members: &[Placed],
    active: u32,
) {
    if members.is_empty() {
        end(w, st, group);
        return;
    }
    let known = st.state_of(group);
    match known {
        Some(s) => {
            if w.with(s.members, |v| v.as_slice() != members) {
                w.set(s.members, members.to_vec());
            }
            w.set(s.active, active);
        }
        None => open(w, st, m, workspace, group, members, active),
    }
}

pub fn dismissed(w: &mut World, st: &TabsState, popup: ItemId) {
    let group = st
        .strips
        .borrow()
        .iter()
        .find(|s| s.item == popup)
        .map(|s| s.group);
    if let Some(group) = group {
        end(w, st, group);
    }
}

fn open(
    w: &mut World,
    st: &TabsState,
    m: &Rc<Model>,
    workspace: u8,
    group: u32,
    members: &[Placed],
    active: u32,
) {
    let now = w.now_ns;
    let reuse = {
        let mut free = st.free.borrow_mut();
        free.iter()
            .position(|&(_, at)| at != now)
            .map(|k| free.swap_remove(k).0)
    };
    let item = reuse.unwrap_or_else(|| {
        w.alloc_item()
            .unwrap_or_else(lince_controls::screen::next_item)
    });
    let scope = w.new_scope_in(st.scope);
    let s = w.within(scope, |w| {
        Rc::new(StripState {
            members: w.signal(members.to_vec()),
            active: w.signal(active),
            first: Cell::new(0),
            tabs: RefCell::new(Vec::new()),
        })
    });
    st.strips.borrow_mut().push(Strip {
        group,
        workspace,
        item,
        scope,
        st: s.clone(),
    });
    w.declare(
        item,
        TITLE,
        strip(m.clone(), s),
        DeclareAt {
            workspace,
            pose: Pose::flat(0.0, 0.0),
            size: [WIDTH, HEIGHT],
            layer: 0,
        },
    );
    w.tab_strip(item, group, HEIGHT);
}

fn end(w: &mut World, st: &TabsState, group: u32) {
    let found = {
        let mut strips = st.strips.borrow_mut();
        strips
            .iter()
            .position(|s| s.group == group)
            .map(|k| strips.swap_remove(k))
    };
    let Some(s) = found else { return };
    popup::close_for(w, s.item);
    w.remove_item(s.item);
    w.dispose(s.scope);
    st.free.borrow_mut().push((s.item, w.now_ns));
}

fn shown_now(w: &World, st: &StripState) -> Option<Placed> {
    let a = w.peek(st.active)? as usize;
    w.peek(st.members)?.get(a).copied()
}

fn tab_visual(on: bool) -> Visual {
    Visual {
        fill: if on { SELECTED } else { 0 },
        border: 1.0,
        border_colour: if on { ACCENT } else { BORDER },
        radius: 4.0,
        shadow: None,
    }
}

fn paint(w: &mut World, t: NodeIdx, on: bool) {
    if !w.rows.is_live(t) {
        return;
    }
    w.set_visual(t, tab_visual(on));
    if let Some(sem) = w.rows.semantics.get_mut(&t) {
        sem.selected = Some(on);
    }
    w.sem_dirty.insert(t);
}

fn strip(m: Rc<Model>, st: Rc<StripState>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        w.set_layout(
            root,
            LayoutStyle::row().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)),
        );
        let bar = w.node(
            root,
            NodeKind::Box,
            LayoutStyle {
                padding: [PAD; 4],
                ..LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .gap(GAP)
                    .align(Align::Start, Align::Centre)
            },
            Visual {
                fill: PANEL,
                border: 1.0,
                border_colour: BORDER,
                ..Visual::NONE
            },
        );
        w.semantics(
            bar,
            Semantics {
                role: Role::TabList,
                name: Some(TITLE.into()),
                ..Default::default()
            },
        );
        let s = st.clone();
        w.on_click(
            bar,
            Action::Fn(Rc::new(move |w: &mut World, _| {
                if let Some(shown) = shown_now(w, &s) {
                    w.activate(shown);
                }
            })),
        );
        let s = st.clone();
        let win: Memo<(usize, usize)> = w.memo(move |w| {
            let n = w.with(s.members, |v| v.len());
            let k = fitting(w.item_size(item)[0], n);
            let active = (w.get(s.active) as usize).min(n.saturating_sub(1));
            let first = window(s.first.get(), k, n, active);
            s.first.set(first);
            (first, k)
        });
        let (s, m1) = (st.clone(), m.clone());
        w.effect(move |w| {
            let (first, k) = w.read(win);
            let members = w.get(s.members);
            w.untrack(|w| {
                let shown = shown_now(w, &s);
                let n = members.len();
                let mut tabs = Vec::with_capacity(k);
                for (i, &member) in members.iter().enumerate().skip(first).take(k) {
                    tabs.push((
                        member,
                        tab(w, bar, &m1, &s, member, i, n, Some(member) == shown),
                    ));
                }
                *s.tabs.borrow_mut() = tabs;
                if k < n {
                    let more = w.node(
                        bar,
                        NodeKind::Box,
                        LayoutStyle::row()
                            .w(Sizing::Fixed(MORE_W))
                            .h(Sizing::Fill(1.0))
                            .align(Align::Centre, Align::Centre),
                        look::control_visual(),
                    );
                    w.label(more, LayoutStyle::default(), look::text(SMALL, INK), "…");
                    let (s2, m2) = (s.clone(), m1.clone());
                    look::make_button(w, more, Some(MORE.into()), move |w| {
                        open_more(w, more, &s2, &m2)
                    });
                    look::tip(w, more, MORE, false);
                }
            });
        });
        let s = st.clone();
        let shown: Memo<Option<Placed>> = w.memo(move |w| {
            let a = w.get(s.active) as usize;
            w.with(s.members, |v| v.get(a).copied())
        });
        let s = st.clone();
        let mut was = shown_now(w, &st);
        w.effect(move |w| {
            let now = w.read(shown);
            if now == was {
                return;
            }
            w.untrack(|w| {
                for (member, on) in [(was, false), (now, true)] {
                    if let Some(t) = member.and_then(|member| s.tab_of(member)) {
                        paint(w, t, on);
                    }
                }
            });
            was = now;
        });
        let s = st.clone();
        w.on_cleanup(move |_w| s.tabs.borrow_mut().clear());
    })
}

#[allow(
    clippy::too_many_arguments,
    reason = "one tab's place, member and state"
)]
fn tab(
    w: &mut World,
    bar: NodeIdx,
    m: &Rc<Model>,
    st: &Rc<StripState>,
    member: Placed,
    i: usize,
    n: usize,
    on: bool,
) -> NodeIdx {
    let t = w.node(
        bar,
        NodeKind::Box,
        LayoutStyle {
            padding: [6.0, 2.0, 6.0, 2.0],
            min: [TAB_MIN, 0.0],
            max: [TAB_MAX, f32::INFINITY],
            ..LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .align(Align::Start, Align::Centre)
                .clip()
        },
        tab_visual(on),
    );
    look::make_button(w, t, None, move |w| w.activate(member));
    w.semantics(
        t,
        Semantics {
            role: Role::Tab,
            selected: Some(on),
            set: Some((i as u32 + 1, n as u32)),
            ..Default::default()
        },
    );
    look::tip(w, t, "", false);
    let m = m.clone();
    w.bound_label(
        t,
        LayoutStyle::default(),
        look::text(SMALL, INK),
        move |w| {
            let name = m.placed_name(w, member);
            w.rows.handlers.entry(t).or_default().tooltip = Some(name.clone());
            if let Some(sem) = w.rows.semantics.get_mut(&t)
                && sem.name.as_ref() != Some(&name)
            {
                sem.name = Some(name.clone());
                w.sem_dirty.insert(t);
            }
            caption(i, &name).into()
        },
    );
    let s = st.clone();
    look::on_key(w, t, move |w, n, ks, _repeat| {
        let to = {
            let tabs = s.tabs.borrow();
            let Some(k) = tabs.iter().position(|t| t.1 == n) else {
                return false;
            };
            let to = match ks {
                keysym::LEFT => k.checked_sub(1),
                keysym::RIGHT => Some(k + 1).filter(|k| *k < tabs.len()),
                keysym::HOME => Some(0),
                keysym::END => tabs.len().checked_sub(1),
                _ => return false,
            };
            to.map(|k| tabs[k].1)
        };
        if let Some(t) = to {
            w.set_focus(Some(t));
        }
        true
    });
    t
}

fn open_more(w: &mut World, more: NodeIdx, st: &Rc<StripState>, m: &Rc<Model>) {
    let members = w.peek(st.members).unwrap_or_default();
    let shown = st.in_view();
    let rest: Vec<(usize, Placed)> = members
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, member)| !shown.contains(member))
        .collect();
    if rest.is_empty() {
        return;
    }
    let size = [MORE_POPUP_W, rest.len() as f32 * (MORE_ROW_H + 4.0) + 8.0];
    let m = m.clone();
    let build: Builder = Rc::new(move |w: &mut World, _popup: ItemId, root: NodeIdx| {
        w.set_layout(
            root,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0)),
        );
        w.set_visual(root, look::floating_visual());
        w.semantics(
            root,
            Semantics {
                role: Role::Group,
                name: Some(MORE.into()),
                ..Default::default()
            },
        );
        look::block_input(w, root);
        let scroll = w.node(
            root,
            NodeKind::Scroll,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .scroll_y(),
            Visual::NONE,
        );
        let col = w.node(
            scroll,
            NodeKind::Box,
            LayoutStyle {
                padding: [4.0; 4],
                ..LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0)
            },
            Visual::NONE,
        );
        for &(i, member) in &rest {
            let name = w.untrack(|w| m.placed_name(w, member));
            let row = w.node(
                col,
                NodeKind::Box,
                LayoutStyle {
                    padding: [8.0, 0.0, 8.0, 0.0],
                    ..LayoutStyle::row()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fixed(MORE_ROW_H))
                        .align(Align::Start, Align::Centre)
                        .clip()
                },
                look::control_visual(),
            );
            w.label(
                row,
                LayoutStyle::default(),
                look::text(SMALL, INK),
                &format!("{} · {}", i + 1, crate::edit::cut(&name, 28)),
            );
            look::make_button(w, row, Some(name), move |w| {
                popup::close_all(w);
                w.activate(member);
            });
        }
        popup::escape_closes(w, root, Rc::new(|w: &mut World| popup::close_all(w)));
    });
    popup::open(
        w,
        more,
        PopupDef {
            title: MORE.into(),
            size,
            side: PopupSide::Below,
            layer: layer::MENU,
        },
        build,
        None,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tab_shows_while_each_keeps_its_least_width_then_more_takes_the_rest() {
        assert_eq!(fitting(400.0, 5), 5);
        assert_eq!(fitting(400.0, 6), 4);
        assert_eq!(fitting(400.0, 60), 4);
        assert_eq!(fitting(90.0, 3), 1);
        assert_eq!(fitting(0.0, 3), 1);
        assert_eq!(fitting(1904.0, 2), 2);
    }

    #[test]
    fn the_shown_members_tab_stays_in_view_and_the_tabs_keep_their_place() {
        assert_eq!(window(0, 4, 10, 3), 0);
        assert_eq!(window(0, 4, 10, 4), 1);
        assert_eq!(window(0, 4, 10, 9), 6);
        assert_eq!(window(6, 4, 10, 2), 2);
        assert_eq!(window(6, 4, 7, 6), 3);
        assert_eq!(window(6, 4, 3, 0), 0);
        assert_eq!(window(0, 1, 3, 2), 2);
    }

    #[test]
    fn a_caption_numbers_its_member_and_cuts_its_name() {
        assert_eq!(caption(0, "Notes"), "1 · Notes");
        assert_eq!(
            caption(11, "A very long window title indeed"),
            "12 · A very long wind…"
        );
    }
}
