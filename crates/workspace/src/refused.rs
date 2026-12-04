//! A refused command's reason (EL-50; main's request, from the 3D camera's controller, stage
//! DW-18): an ordinary element, made when the Stage refuses a command and says why
//! (`ShellEvent::CommandRefused`), gone by itself [`SHOW_NS`] after the newest refusal or at its
//! "Dismiss". It is pinned at the bottom centre of the usable rectangle, above the toolbar's row,
//! on the output the first output's workspace shows (`Model::notice_workspace`), removable and
//! restylable by the user for as long as it is there, like any element. A new reason replaces the
//! one shown; the same reason again only restarts the time. While the keyboard is inside it, it
//! waits another round. The group commands keep their line on the edit panel's General page,
//! where they are pressed (DS-50), and make no notice.
//!
//! The Program says its own short messages through the same notice ([`say`]; main's one-off, 27
//! November: nothing to undo, a workspace limit, a failed save of the shortcuts), and one of them
//! may offer an action ([`NoticeAction`]: "Show" for an undo that touched a workspace no output
//! shows). The action's button stands before Dismiss and closes the notice once it has run. A
//! message is a polite live region named [`NOTICE`], so a screen reader says it when it is free; a
//! refusal stays assertive under [`TITLE`].
//!
//! The time is Content's timer (`World::after`, C-109): one wake when it runs out, nothing before.

use crate::model::Model;
use crate::toolbar;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing};
use lince_content::vocab::{ItemId, Pose, ScreenPin, Visible, layer};
use lince_content::world::{BodyHit, Builder, DeclareAt, TimerId, World};
use lince_controls::look::{self, BODY, INK};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The element's stored title, and its card's accessible name and its reason's while it says a
/// refusal.
pub const TITLE: &str = "Command refused";
/// The accessible name of the card and its text while it says a message of the Program's.
pub const NOTICE: &str = "Notice";
/// The notice's box as declared; its height then follows its lines (the root fits its card).
pub const SIZE: [f32; 2] = [480.0, 64.0];
/// Between the notice's bottom and the top of the toolbar's row.
pub const GAP: f32 = 8.0;
/// The button that closes it at once.
pub const DISMISS: &str = "Dismiss";
/// How long a reason stays: as long as a tooltip that is not anchored (TT12).
pub const SHOW_NS: u64 = 10_000_000_000;

/// Where the notice is pinned: the bottom centre of the usable rectangle, above the toolbar's row.
pub const PIN: ScreenPin = ScreenPin {
    anchor: [0.5, 1.0],
    offset: [0.0, -(toolbar::ROW_H + GAP)],
    scale: 1.0,
};

/// What a message offers beside Dismiss: its button's label and what pressing it does.
#[derive(Clone)]
pub struct NoticeAction {
    pub label: Arc<str>,
    pub run: Rc<dyn Fn(&mut World)>,
}

/// What the notice keeps apart from its rows.
pub struct RefusedState {
    /// The notice while it is there.
    pub item: Cell<Option<ItemId>>,
    /// The reason shown.
    pub reason: Signal<Arc<str>>,
    /// What the newest message offers beside Dismiss, whether it is a message of the Program's
    /// (said politely) or a refusal, and the signal marked at every message.
    action: RefCell<Option<NoticeAction>>,
    polite: Cell<bool>,
    told: Signal<u32>,
    /// The workspace it was made in.
    workspace: Cell<u8>,
    /// The time that closes it.
    timer: Cell<Option<TimerId>>,
    /// A closed notice's id, the turn it closed in and its workspace: the next notice in the same
    /// workspace takes it (the Stage never recycles a placement's row).
    free: Cell<Option<(ItemId, u64, u8)>>,
}

impl RefusedState {
    pub fn new(w: &mut World) -> RefusedState {
        RefusedState {
            item: Cell::new(None),
            reason: w.signal(Arc::from("")),
            action: RefCell::new(None),
            polite: Cell::new(false),
            told: w.signal(0),
            workspace: Cell::new(0),
            timer: Cell::new(None),
            free: Cell::new(None),
        }
    }

    /// Whether its time is running (tests).
    pub fn timed(&self) -> bool {
        let t = self.timer.take();
        self.timer.set(t);
        t.is_some()
    }
}

/// The Stage refused a command for `reason`: the notice says it (made if it is not there) and
/// goes [`SHOW_NS`] after the newest refusal.
pub fn show(w: &mut World, st: &Rc<RefusedState>, m: &Model, reason: Arc<str>) {
    tell(w, st, m, reason, None, false);
}

/// The notice says a message of the Program's, `text`, and offers `action`, if any, before
/// Dismiss; it goes [`SHOW_NS`] after the newest message, as a refusal does. A new message
/// replaces the one shown and its action: whoever wants several lines read together says them as
/// one text.
pub fn say(
    w: &mut World,
    st: &Rc<RefusedState>,
    m: &Model,
    text: Arc<str>,
    action: Option<NoticeAction>,
) {
    tell(w, st, m, text, action, true);
}

fn tell(
    w: &mut World,
    st: &Rc<RefusedState>,
    m: &Model,
    reason: Arc<str>,
    action: Option<NoticeAction>,
    polite: bool,
) {
    *st.action.borrow_mut() = action;
    st.polite.set(polite);
    let told = w.peek(st.told).unwrap_or(0).wrapping_add(1);
    w.set(st.told, told);
    if w.peek(st.reason).as_deref() != Some(&*reason) {
        w.set(st.reason, reason);
    }
    arm(w, st);
    if st.item.get().is_none() {
        open(w, st, m);
    }
}

/// Starts the notice's time again; when it runs out the notice closes, unless the keyboard is in
/// it, which gives it another round.
fn arm(w: &mut World, st: &Rc<RefusedState>) {
    if let Some(t) = st.timer.take() {
        w.cancel_timer(t);
    }
    let s = st.clone();
    let id = w.after(SHOW_NS, move |w| {
        s.timer.set(None);
        let Some(item) = s.item.get() else { return };
        if w.focus.is_some_and(|(i, _)| i == item) {
            arm(w, &s);
        } else {
            close(w, &s);
        }
    });
    st.timer.set(Some(id));
}

fn open(w: &mut World, st: &Rc<RefusedState>, m: &Model) {
    let (now, workspace) = (w.now_ns, m.notice_workspace(w));
    let item = match st.free.get() {
        Some((id, at, ws)) if at != now && ws == workspace => {
            st.free.set(None);
            id
        }
        _ => w
            .alloc_item()
            .unwrap_or_else(lince_controls::screen::next_item),
    };
    st.item.set(Some(item));
    st.workspace.set(workspace);
    w.declare(
        item,
        TITLE,
        notice(st.clone()),
        DeclareAt {
            workspace,
            pose: Pose::flat(0.0, 0.0),
            size: SIZE,
            layer: layer::TUTORIAL,
        },
    );
    w.pin(item, Some(PIN));
    w.set_visible(item, Visible::Shown(true));
    w.build_item(item);
}

/// Closes the notice (its time ran out, Dismiss): its rows go, its id serves the next one.
pub fn close(w: &mut World, st: &RefusedState) {
    if let Some(t) = st.timer.take() {
        w.cancel_timer(t);
    }
    let Some(item) = st.item.take() else { return };
    w.dismiss(item);
    w.remove_item(item);
    st.free.set(Some((item, w.now_ns, st.workspace.get())));
}

/// The notice's builder: a card with the reason and Dismiss, as tall as the reason's lines (the
/// Stage keeps its bottom where the pin puts it).
fn notice(st: Rc<RefusedState>) -> Builder {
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
            LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .pad(12.0)
                .gap(12.0)
                .align(Align::Start, Align::Centre),
            look::floating_visual(),
        );
        look::block_input(w, card);
        let reason = st.reason;
        let text = w.bound_label(
            card,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(BODY, INK),
            move |w| w.get(reason),
        );
        let named = st.clone();
        w.effect(move |w| {
            let _ = w.get(named.told);
            let (name, live) = if named.polite.get() {
                (NOTICE, Live::Polite)
            } else {
                (TITLE, Live::Assertive)
            };
            w.semantics(
                card,
                Semantics {
                    role: Role::Group,
                    name: Some(name.into()),
                    ..Default::default()
                },
            );
            w.semantics(
                text,
                Semantics {
                    role: Role::Label,
                    name: Some(name.into()),
                    live: Some(live),
                    ..Default::default()
                },
            );
        });
        let offer = w.node(
            card,
            NodeKind::Box,
            LayoutStyle::row(),
            lince_content::style::Visual::NONE,
        );
        let offered = st.clone();
        w.effect(move |w| {
            let _ = w.get(offered.told);
            let Some(NoticeAction { label, run }) = offered.action.borrow().clone() else {
                return;
            };
            let s = offered.clone();
            look::button(w, offer, &label, move |w| {
                run(w);
                close(w, &s);
            });
        });
        let s = st.clone();
        look::button(w, card, look::tr(look::Tr::Dismiss), move |w| close(w, &s));
    })
}
