use crate::model::Model;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::{ItemId, Pose, Visible, WindowId, layer};
use lince_content::world::{BodyHit, Builder, DeclareAt, World};
use lince_controls::look::{self, BODY, INK};
use std::cell::RefCell;
use std::rc::Rc;

pub const TITLE: &str = "Not responding";
pub const WIDTH: f32 = 420.0;
pub const HEIGHT: f32 = 76.0;
pub const ANCHOR: [f32; 2] = [0.5, 0.0];
pub const OFFSET: [f32; 2] = [0.0, -HEIGHT * 0.5];
pub const TITLE_CHARS: usize = 40;

pub fn line(title: &str) -> String {
    format!("“{}” is not responding.", short(title))
}
pub fn wait_name(title: &str) -> String {
    format!("Wait for {title}")
}
pub fn end_name(title: &str) -> String {
    format!("End {title}")
}

fn short(title: &str) -> String {
    if title.chars().count() <= TITLE_CHARS {
        return title.to_string();
    }
    let mut s: String = title.chars().take(TITLE_CHARS - 1).collect();
    s.push('…');
    s
}

pub struct RespondingState {
    notices: RefCell<Vec<(WindowId, ItemId, u8)>>,
    pub waited: Signal<Vec<WindowId>>,
    free: RefCell<Vec<(ItemId, u64, u8)>>,
}

impl RespondingState {
    pub fn new(w: &mut World) -> RespondingState {
        RespondingState {
            notices: RefCell::new(Vec::new()),
            waited: w.signal(Vec::new()),
            free: RefCell::new(Vec::new()),
        }
    }

    pub fn notice_of(&self, window: WindowId) -> Option<ItemId> {
        self.notices
            .borrow()
            .iter()
            .find(|n| n.0 == window)
            .map(|n| n.1)
    }

    pub fn count(&self) -> usize {
        self.notices.borrow().len()
    }
}

pub fn shown(w: &mut World, m: &Model, st: &RespondingState) -> Vec<WindowId> {
    let waited = w.get(st.waited);
    w.with(m.not_responding, |set| {
        set.iter()
            .filter(|id| !waited.contains(id))
            .copied()
            .collect()
    })
}

pub fn follow(w: &mut World, m: Rc<Model>, st: Rc<RespondingState>) {
    w.effect(move |w| {
        let windows = shown(w, &m, &st);
        let set = w.get(m.not_responding);
        w.untrack(|w| {
            let waited = w.peek(st.waited).unwrap_or_default();
            if waited.iter().any(|id| !set.contains(id)) {
                w.set(
                    st.waited,
                    waited.into_iter().filter(|id| set.contains(id)).collect(),
                );
            }
            let gone: Vec<(WindowId, ItemId, u8)> = st
                .notices
                .borrow()
                .iter()
                .filter(|n| !windows.contains(&n.0))
                .copied()
                .collect();
            for n in gone {
                close(w, &st, n.0, true);
            }
            for &window in &windows {
                if st.notice_of(window).is_none() {
                    open(w, &m, &st, window);
                }
            }
        });
    });
}

pub fn dismissed(w: &mut World, st: &RespondingState, popup: ItemId) {
    let window = st
        .notices
        .borrow()
        .iter()
        .find(|n| n.1 == popup)
        .map(|n| n.0);
    if let Some(window) = window {
        close(w, st, window, false);
    }
}

fn open(w: &mut World, m: &Rc<Model>, st: &Rc<RespondingState>, window: WindowId) {
    let (now, workspace) = (w.now_ns, m.notice_workspace(w));
    let reuse = {
        let mut free = st.free.borrow_mut();
        free.iter()
            .position(|&(_, at, ws)| at != now && ws == workspace)
            .map(|k| free.swap_remove(k).0)
    };
    let item = reuse.unwrap_or_else(|| {
        w.alloc_item()
            .unwrap_or_else(lince_controls::screen::next_item)
    });
    st.notices.borrow_mut().push((window, item, workspace));
    w.declare(
        item,
        TITLE,
        notice(m.clone(), st.clone(), window),
        DeclareAt {
            workspace,
            pose: Pose::flat(0.0, 0.0),
            size: [WIDTH, HEIGHT],
            layer: layer::TUTORIAL,
        },
    );
    w.set_visible(item, Visible::Shown(true));
    w.pin_to_window(item, window, ANCHOR, OFFSET);
    w.build_item(item);
}

fn close(w: &mut World, st: &RespondingState, window: WindowId, hide: bool) {
    let found = {
        let mut ns = st.notices.borrow_mut();
        ns.iter()
            .position(|n| n.0 == window)
            .map(|k| ns.swap_remove(k))
    };
    let Some((_, item, workspace)) = found else {
        return;
    };
    if hide {
        w.dismiss(item);
    }
    w.remove_item(item);
    st.free.borrow_mut().push((item, w.now_ns, workspace));
}

fn notice(m: Rc<Model>, st: Rc<RespondingState>, window: WindowId) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        w.set_layout(
            root,
            LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit),
        );
        let card = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .pad(12.0)
                .gap(6.0),
            look::floating_visual(),
        );
        w.semantics(
            card,
            Semantics {
                role: Role::Group,
                name: Some(TITLE.into()),
                live: Some(Live::Polite),
                ..Default::default()
            },
        );
        look::block_input(w, card);
        let (m, st) = (m.clone(), st.clone());
        let title = m.window_title(w, window);
        look::paragraph(w, card, BODY, INK, &line(&title));
        let buttons = look::row(w, card, 8.0);
        let st2 = st.clone();
        let wait = look::button(w, buttons, "Wait", move |w| {
            let mut v = w.peek(st2.waited).unwrap_or_default();
            if !v.contains(&window) {
                v.push(window);
                w.set(st2.waited, v);
            }
        });
        w.semantics(
            wait,
            Semantics {
                role: Role::Button,
                name: Some(wait_name(&title).into()),
                ..Default::default()
            },
        );
        let end = look::button(w, buttons, "End program", move |w| {
            w.close_windows(vec![window])
        });
        w.semantics(
            end,
            Semantics {
                role: Role::Button,
                name: Some(end_name(&title).into()),
                ..Default::default()
            },
        );
    })
}
