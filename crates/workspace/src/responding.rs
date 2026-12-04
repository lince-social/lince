//! Programs not responding (the Compositor's W-09; EL-46, EL-52): an ordinary element per window
//! whose program stops answering pings, made then and gone when it answers, placed on the window
//! itself — centred on its top edge, following it as it moves and as the canvas pans and zooms
//! (`World::pin_to_window`, stage DS-74) — and removable and restylable by the user for as long as
//! it is there, like any element. It says "“{title}” is not responding.", then "Wait" (the window
//! leaves the notices until it answers and stops again) and "End program" (`World::close_windows`:
//! the glue ends a program that is not responding instead of asking it to close). When the window
//! unmaps the Stage hides the notice and says so (`ShellEvent::PopupDismissed`), and it goes.

use crate::model::Model;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::{ItemId, Pose, Visible, WindowId, layer};
use lince_content::world::{BodyHit, Builder, DeclareAt, World};
use lince_controls::look::{self, BODY, INK};
use std::cell::RefCell;
use std::rc::Rc;

/// The element's stored title and its accessible name.
pub const TITLE: &str = "Not responding";
/// Its box: as wide as this, as tall as its card (one line of text, then its two buttons).
pub const WIDTH: f32 = 420.0;
pub const HEIGHT: f32 = 76.0;
/// Where it sits on its window: its centre on the window's top edge, horizontally centred.
pub const ANCHOR: [f32; 2] = [0.5, 0.0];
pub const OFFSET: [f32; 2] = [0.0, -HEIGHT * 0.5];
/// The longest title a line names before it is cut (the line stays one line).
pub const TITLE_CHARS: usize = 40;

/// The words of a window's line and of its two buttons' accessible names.
pub fn line(title: &str) -> String {
    format!("“{}” is not responding.", short(title))
}
pub fn wait_name(title: &str) -> String {
    format!("Wait for {title}")
}
pub fn end_name(title: &str) -> String {
    format!("End {title}")
}

/// A title cut to [`TITLE_CHARS`] characters, with an ellipsis when it was longer.
fn short(title: &str) -> String {
    if title.chars().count() <= TITLE_CHARS {
        return title.to_string();
    }
    let mut s: String = title.chars().take(TITLE_CHARS - 1).collect();
    s.push('…');
    s
}

/// What the notices keep apart from their rows.
pub struct RespondingState {
    /// Each window's notice while it shows, and the workspace it was made in.
    notices: RefCell<Vec<(WindowId, ItemId, u8)>>,
    /// Windows the user waits for, until they answer (leave the model's set).
    pub waited: Signal<Vec<WindowId>>,
    /// Closed notices' ids, the turn each closed in and its workspace: the next notice in the same
    /// workspace takes one (the Stage never recycles a placement's row).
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

    /// The notice of window `window`, while it shows.
    pub fn notice_of(&self, window: WindowId) -> Option<ItemId> {
        self.notices
            .borrow()
            .iter()
            .find(|n| n.0 == window)
            .map(|n| n.1)
    }

    /// How many notices show.
    pub fn count(&self) -> usize {
        self.notices.borrow().len()
    }
}

/// The windows the notices show (tracked): those not responding that the user does not wait for.
pub fn shown(w: &mut World, m: &Model, st: &RespondingState) -> Vec<WindowId> {
    let waited = w.get(st.waited);
    w.with(m.not_responding, |set| {
        set.iter()
            .filter(|id| !waited.contains(id))
            .copied()
            .collect()
    })
}

/// Keeps one notice per window in step with the model's set: made when a window to show appears,
/// gone when it no longer is; a waited window that answered is forgotten. One computation, run only
/// when the set or the waits change.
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

/// The Stage hid element `popup` because its window unmapped (`ShellEvent::PopupDismissed`): a
/// notice goes. Anything else is not a notice and is left alone.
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

/// Window `window`'s notice goes: hidden (unless the Stage did, `hide` false) and its rows freed;
/// its id serves the next notice.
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

/// A notice's builder: a card with its window's line and two buttons.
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
