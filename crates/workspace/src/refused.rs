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

pub const TITLE: &str = "Command refused";
pub const NOTICE: &str = "Notice";
pub const SIZE: [f32; 2] = [480.0, 64.0];
pub const GAP: f32 = 8.0;
pub const DISMISS: &str = "Dismiss";
pub const SHOW_NS: u64 = 10_000_000_000;

pub const PIN: ScreenPin = ScreenPin {
    anchor: [0.5, 1.0],
    offset: [0.0, -(toolbar::ROW_H + GAP)],
    scale: 1.0,
};

#[derive(Clone)]
pub struct NoticeAction {
    pub label: Arc<str>,
    pub run: Rc<dyn Fn(&mut World)>,
}

pub struct RefusedState {
    pub item: Cell<Option<ItemId>>,
    pub reason: Signal<Arc<str>>,
    action: RefCell<Option<NoticeAction>>,
    polite: Cell<bool>,
    told: Signal<u32>,
    workspace: Cell<u8>,
    timer: Cell<Option<TimerId>>,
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

    pub fn timed(&self) -> bool {
        let t = self.timer.take();
        self.timer.set(t);
        t.is_some()
    }
}

pub fn show(w: &mut World, st: &Rc<RefusedState>, m: &Model, reason: Arc<str>) {
    tell(w, st, m, reason, None, false);
}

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

pub fn close(w: &mut World, st: &RefusedState) {
    if let Some(t) = st.timer.take() {
        w.cancel_timer(t);
    }
    let Some(item) = st.item.take() else { return };
    w.dismiss(item);
    w.remove_item(item);
    st.free.set(Some((item, w.now_ns, st.workspace.get())));
}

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
