//! Programs not responding (the Compositor's W-09; EL-46): an ordinary element, made when a
//! program's window stops answering pings and gone when none is left to show, pinned at the top
//! centre of the screen like any element (removable, restylable by the user for as long as it is
//! there). One line per window: "“{title}” is not responding.", then "Wait" (the window leaves the
//! notice until it answers and stops again) and "End program" (`World::close_windows`: the glue
//! ends a program that is not responding instead of asking it to close).

use crate::model::Model;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::{layer, ItemId, Pose, ScreenPin, Visible, WindowId};
use lince_content::world::{BodyHit, Builder, DeclareAt, World};
use lince_controls::look::{self, BODY, INK};
use std::cell::Cell;
use std::rc::Rc;

/// The element's stored title and its accessible name.
pub const TITLE: &str = "Not responding";
/// Its width, and how far below the top of the usable rectangle it sits.
pub const WIDTH: f32 = 420.0;
pub const TOP: f32 = 16.0;

/// The words of a window's line and of its two buttons' accessible names.
pub fn line(title: &str) -> String {
    format!("“{title}” is not responding.")
}
pub fn wait_name(title: &str) -> String {
    format!("Wait for {title}")
}
pub fn end_name(title: &str) -> String {
    format!("End {title}")
}

/// What the notice keeps apart from its rows.
pub struct RespondingState {
    /// The notice while it is there.
    pub item: Cell<Option<ItemId>>,
    /// Windows the user waits for, until they answer (leave the model's set).
    pub waited: Signal<Vec<WindowId>>,
    /// The workspace it was made in.
    workspace: Cell<u8>,
    /// A closed notice's id, the turn it closed in and its workspace: the next notice in the same
    /// workspace takes it (the Stage never recycles a placement's row).
    free: Cell<Option<(ItemId, u64, u8)>>,
}

impl RespondingState {
    pub fn new(w: &mut World) -> RespondingState {
        RespondingState { item: Cell::new(None), waited: w.signal(Vec::new()), workspace: Cell::new(0), free: Cell::new(None) }
    }
}

/// The windows the notice shows (tracked): those not responding that the user does not wait for.
pub fn shown(w: &mut World, m: &Model, st: &RespondingState) -> Vec<WindowId> {
    let waited = w.get(st.waited);
    w.with(m.not_responding, |set| set.iter().filter(|id| !waited.contains(id)).copied().collect())
}

/// Keeps the notice in step with the model's set: made when a window to show appears, gone when
/// none is left; a waited window that answered is forgotten. One computation, run only when the
/// set or the waits change.
pub fn follow(w: &mut World, m: Rc<Model>, st: Rc<RespondingState>) {
    w.effect(move |w| {
        let windows = shown(w, &m, &st);
        let set = w.get(m.not_responding);
        w.untrack(|w| {
            let waited = w.peek(st.waited).unwrap_or_default();
            if waited.iter().any(|id| !set.contains(id)) {
                w.set(st.waited, waited.into_iter().filter(|id| set.contains(id)).collect());
            }
            match (windows.is_empty(), st.item.get()) {
                (false, None) => open(w, &m, &st),
                (true, Some(item)) => close(w, &st, item),
                _ => {}
            }
        });
    });
}

fn open(w: &mut World, m: &Rc<Model>, st: &Rc<RespondingState>) {
    // Made on the output the first output's workspace shows (EL-50): a pinned element shows where
    // its workspace does.
    let (now, workspace) = (w.now_ns, m.notice_workspace(w));
    let item = match st.free.get() {
        Some((id, at, ws)) if at != now && ws == workspace => {
            st.free.set(None);
            id
        }
        _ => w.alloc_item().unwrap_or_else(lince_controls::screen::next_item),
    };
    st.item.set(Some(item));
    st.workspace.set(workspace);
    w.declare(item, TITLE, notice(m.clone(), st.clone()), DeclareAt { workspace, pose: Pose::flat(0.0, 0.0), size: [WIDTH, 80.0], layer: layer::TUTORIAL });
    w.pin(item, Some(ScreenPin { anchor: [0.5, 0.0], offset: [0.0, TOP], scale: 1.0 }));
    w.set_visible(item, Visible::Shown(true));
    w.build_item(item);
}

fn close(w: &mut World, st: &RespondingState, item: ItemId) {
    st.item.set(None);
    w.dismiss(item);
    w.remove_item(item);
    st.free.set(Some((item, w.now_ns, st.workspace.get())));
}

/// The notice's builder: a card as tall as its lines.
fn notice(m: Rc<Model>, st: Rc<RespondingState>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        w.set_layout(root, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit));
        let card = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).pad(12.0).gap(10.0), look::floating_visual());
        w.semantics(card, Semantics { role: Role::Group, name: Some(TITLE.into()), live: Some(Live::Polite), ..Default::default() });
        look::block_input(w, card);
        let (m, st) = (m.clone(), st.clone());
        w.effect(move |w| {
            for id in shown(w, &m, &st) {
                let title = m.window_title(w, id);
                let row = look::column(w, card, 6.0);
                look::paragraph(w, row, BODY, INK, &line(&title));
                let buttons = look::row(w, row, 8.0);
                let st2 = st.clone();
                let wait = look::button(w, buttons, "Wait", move |w| {
                    let mut v = w.peek(st2.waited).unwrap_or_default();
                    if !v.contains(&id) {
                        v.push(id);
                        w.set(st2.waited, v);
                    }
                });
                w.semantics(wait, Semantics { role: Role::Button, name: Some(wait_name(&title).into()), ..Default::default() });
                let end = look::button(w, buttons, "End program", move |w| w.close_windows(vec![id]));
                w.semantics(end, Semantics { role: Role::Button, name: Some(end_name(&title).into()), ..Default::default() });
            }
        });
    })
}
