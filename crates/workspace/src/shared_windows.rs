use crate::model::Model;
use lince_content::reactive::RtExt;
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::{ItemId, Pose, Visible, WindowId, layer};
use lince_content::world::{BodyHit, Builder, DeclareAt, World};
use lince_controls::look::{self, INK, SMALL};
use std::cell::RefCell;
use std::rc::Rc;

pub const TITLE: &str = "Shared with the call";
pub const WIDTH: f32 = 420.0;
pub const HEIGHT: f32 = 52.0;
pub const ANCHOR: [f32; 2] = [0.5, 1.0];
pub const OFFSET: [f32; 2] = [0.0, HEIGHT * 0.5];
const TITLE_CHARS: usize = 40;

pub fn line(title: &str, operators: u8) -> String {
    let title = if title.chars().count() <= TITLE_CHARS {
        title.to_string()
    } else {
        let mut s: String = title.chars().take(TITLE_CHARS - 1).collect();
        s.push('…');
        s
    };
    match operators {
        0 => format!("“{title}” is shared with the call."),
        1 => format!("“{title}” is shared with the call and one guest can operate it."),
        n => format!("“{title}” is shared with the call and {n} guests can operate it."),
    }
}

#[derive(Default)]
pub struct SharedState {
    notices: RefCell<Vec<(WindowId, u8, ItemId, u8)>>,
    free: RefCell<Vec<(ItemId, u64, u8)>>,
}

impl SharedState {
    pub fn notice_of(&self, window: WindowId) -> Option<ItemId> {
        self.notices
            .borrow()
            .iter()
            .find(|n| n.0 == window)
            .map(|n| n.2)
    }
}

pub fn follow(w: &mut World, m: Rc<Model>, st: Rc<SharedState>) {
    w.effect(move |w| {
        let set = w.get(m.shared_windows);
        w.untrack(|w| {
            let gone: Vec<(WindowId, u8, ItemId, u8)> = st
                .notices
                .borrow()
                .iter()
                .filter(|n| !set.contains(&(n.0, n.1)))
                .copied()
                .collect();
            for n in gone {
                close(w, &st, n.0, true);
            }
            for &(window, operators) in &set {
                if st.notice_of(window).is_none() {
                    open(w, &m, &st, window, operators);
                }
            }
        });
    });
}

pub fn dismissed(w: &mut World, st: &SharedState, popup: ItemId) {
    let window = st
        .notices
        .borrow()
        .iter()
        .find(|n| n.2 == popup)
        .map(|n| n.0);
    if let Some(window) = window {
        close(w, st, window, false);
    }
}

fn open(w: &mut World, m: &Rc<Model>, st: &Rc<SharedState>, window: WindowId, operators: u8) {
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
    st.notices
        .borrow_mut()
        .push((window, operators, item, workspace));
    w.declare(
        item,
        TITLE,
        notice(m.clone(), window, operators),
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

fn close(w: &mut World, st: &SharedState, window: WindowId, hide: bool) {
    let found = {
        let mut ns = st.notices.borrow_mut();
        ns.iter()
            .position(|n| n.0 == window)
            .map(|k| ns.swap_remove(k))
    };
    let Some((_, _, item, workspace)) = found else {
        return;
    };
    if hide {
        w.dismiss(item);
    }
    w.remove_item(item);
    st.free.borrow_mut().push((item, w.now_ns, workspace));
}

fn notice(m: Rc<Model>, window: WindowId, operators: u8) -> Builder {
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
                .pad(10.0)
                .gap(2.0),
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
        let title = m.window_title(w, window);
        look::paragraph(w, card, SMALL, INK, &line(&title, operators));
        look::paragraph(
            w,
            card,
            SMALL,
            INK,
            "Change it in Edit → Park → External capture.",
        );
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_says_how_many_guests_operate_the_window() {
        assert_eq!(line("Editor", 0), "“Editor” is shared with the call.");
        assert_eq!(
            line("Editor", 2),
            "“Editor” is shared with the call and 2 guests can operate it."
        );
        assert!(line(&"x".repeat(80), 1).contains('…'));
    }
}
