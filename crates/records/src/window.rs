use crate::actions::RecordAction;
use crate::create;
use crate::kit;
use crate::view::{self, ViewDef, ViewStore};
use lince_content::bus::{RecordId, SubId};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::store::ReceiptState;
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::view_state::PerItem;
use lince_content::vocab::{ItemId, WindowId};
use lince_content::world::{Builder, World};
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

pub const WINDOW_RECORD: &str = "window-record";

pub const HEADING: &str = "Application metadata · read only";
pub const AVAILABLE: &str = "available";
pub const CLOSED: &str = "closed or unavailable";
pub const CREATING: &str = "Creating window Record…";
pub const RETRY: &str = "Retry Record creation";
pub const UNTITLED: &str = "Window";
pub const FACT_BYTES: usize = 1_024;
pub const SAVED_BYTES: usize = 4_096;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowInfo {
    pub title: Arc<str>,
    pub app_id: Option<Arc<str>>,
}

#[derive(Default)]
pub struct Windows {
    shown: RefCell<FxHashMap<WindowId, WindowInfo>>,
    read: RefCell<FxHashMap<WindowId, Signal<Option<WindowInfo>>>>,
}

impl Windows {
    fn store(w: &mut World) -> Rc<Windows> {
        if let Some(s) = w.ext::<Windows>() {
            return s;
        }
        let s = Rc::new(Windows::default());
        w.set_ext(s.clone());
        s
    }

    pub fn of(w: &mut World, window: WindowId) -> Signal<Option<WindowInfo>> {
        let store = Windows::store(w);
        if let Some(s) = store.read.borrow().get(&window) {
            return *s;
        }
        let now = store.shown.borrow().get(&window).cloned();
        let root = w.rt.root();
        let s = w.within(root, |w| w.signal(now));
        store.read.borrow_mut().insert(window, s);
        s
    }

    pub fn set(w: &mut World, list: &[(WindowId, Arc<str>)]) {
        let store = Windows::store(w);
        let next: FxHashMap<WindowId, WindowInfo> = {
            let shown = store.shown.borrow();
            list.iter()
                .map(|(id, title)| {
                    (
                        *id,
                        WindowInfo {
                            title: title.clone(),
                            app_id: shown.get(id).and_then(|i| i.app_id.clone()),
                        },
                    )
                })
                .collect()
        };
        let readers: Vec<(WindowId, Signal<Option<WindowInfo>>)> = store
            .read
            .borrow()
            .iter()
            .map(|(id, s)| (*id, *s))
            .collect();
        for (id, signal) in readers {
            let now = next.get(&id).cloned();
            if w.peek(signal).is_none_or(|was| was != now) {
                w.set(signal, now);
            }
        }
        *store.shown.borrow_mut() = next;
    }

    pub fn set_app(w: &mut World, window: WindowId, app_id: Arc<str>) {
        let store = Windows::store(w);
        let now = {
            let mut shown = store.shown.borrow_mut();
            let Some(info) = shown.get_mut(&window) else {
                return;
            };
            info.app_id = Some(app_id);
            info.clone()
        };
        let signal = store.read.borrow().get(&window).copied();
        if let Some(signal) = signal {
            w.set(signal, Some(now));
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WindowDef {
    pub record: Option<RecordId>,
    pub sub: SubId,
    pub window: Option<WindowId>,
    pub title: Arc<str>,
    pub app_id: Arc<str>,
    pub identity: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Creation {
    Pending,
    Failed(Arc<str>),
}

struct WindowState {
    record: Signal<Option<RecordId>>,
    creation: Signal<Creation>,
    sent: Cell<bool>,
    seen: RefCell<(Arc<str>, Arc<str>)>,
    identity: Arc<str>,
}

#[derive(Default)]
pub struct WindowStore {
    items: PerItem<WindowState>,
    defs: RefCell<FxHashMap<ItemId, WindowDef>>,
}

impl WindowStore {
    fn state(&self, w: &mut World, item: ItemId, def: &WindowDef) -> Rc<WindowState> {
        self.defs.borrow_mut().insert(item, def.clone());
        let (record, seen, identity) = (
            def.record,
            (def.title.clone(), def.app_id.clone()),
            def.identity.clone(),
        );
        self.items.get_or_make(w, item, |w| WindowState {
            record: w.signal(record),
            creation: w.signal(Creation::Pending),
            sent: Cell::new(false),
            seen: RefCell::new(seen),
            identity,
        })
    }

    pub fn settings(&self, w: &World, item: ItemId) -> Option<WindowDef> {
        let def = self.defs.borrow().get(&item).cloned()?;
        match self.items.get(w, item) {
            Some(s) => {
                let (title, app_id) = s.seen.borrow().clone();
                Some(WindowDef {
                    record: w.peek(s.record).flatten().or(def.record),
                    title,
                    app_id,
                    ..def
                })
            }
            None => Some(def),
        }
    }

    pub fn window(&self, item: ItemId) -> Option<WindowId> {
        self.defs.borrow().get(&item).and_then(|d| d.window)
    }

    pub fn forget(&self, w: &mut World, item: ItemId) {
        self.items.forget(w, item);
        self.defs.borrow_mut().remove(&item);
    }
}

fn cut(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn facts(live: Option<&WindowInfo>, saved: &(Arc<str>, Arc<str>)) -> [String; 3] {
    let title = live.map_or(&*saved.0, |i| &*i.title);
    let app = live.and_then(|i| i.app_id.as_deref()).unwrap_or(&saved.1);
    [
        format!("Title: {}", cut(title, FACT_BYTES)),
        format!("App ID: {}", cut(app, FACT_BYTES)),
        format!(
            "Window: {}",
            if live.is_some() { AVAILABLE } else { CLOSED }
        ),
    ]
}

fn header(w: &mut World, parent: NodeIdx, st: &Rc<WindowState>, window: Option<WindowId>) {
    let box_ = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    w.semantics(
        box_,
        Semantics {
            role: Role::Group,
            name: Some("Application metadata".into()),
            ..Default::default()
        },
    );
    kit::label(w, box_, kit::BODY, kit::INK, HEADING);
    let live = window.map(|id| Windows::of(w, id));
    if let Some(live) = live {
        let s = st.clone();
        w.effect(move |w| {
            if let Some(info) = w.get(live) {
                let mut seen = s.seen.borrow_mut();
                seen.0 = Arc::from(cut(&info.title, SAVED_BYTES));
                if let Some(app) = &info.app_id {
                    seen.1 = Arc::from(cut(app, SAVED_BYTES));
                }
            }
        });
    }
    for (i, name) in ["Title", "App ID", "Window"].into_iter().enumerate() {
        let s = st.clone();
        kit::value_label(
            w,
            box_,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            14.0,
            kit::INK,
            name,
            move |w| {
                let info = live.and_then(|l| w.get(l));
                let [title, app, state] = facts(info.as_ref(), &s.seen.borrow());
                Arc::from([title, app, state][i].as_str())
            },
        );
    }
}

fn create(w: &mut World, st: &Rc<WindowState>) {
    if st.sent.replace(true) {
        return;
    }
    w.set(st.creation, Creation::Pending);
    let title = st.seen.borrow().0.clone();
    let head: Arc<str> = if title.trim().is_empty() {
        Arc::from(UNTITLED)
    } else {
        title
    };
    let action = RecordAction::Create {
        identity: st.identity.clone(),
        head,
        body: Arc::from(""),
        slug: None,
        quantity: None,
        start: None,
        due: None,
        estimate: None,
        assertions: Vec::new(),
        assignees: Vec::new(),
        logs: Vec::new(),
    };
    let id = w.action(None, &action.json());
    let s = st.clone();
    w.on_receipt(id, move |w, result| {
        s.sent.set(false);
        match result {
            Ok(()) => match w.untrack(|w| w.receipt(id)) {
                Some(ReceiptState::Accepted {
                    created: Some(record),
                    ..
                }) => w.set(s.record, Some(record)),
                _ => w.set(s.creation, Creation::Failed(Arc::from(create::NO_RECORD))),
            },
            Err(reason) => w.set(
                s.creation,
                Creation::Failed(Arc::from(cut(&reason, FACT_BYTES))),
            ),
        }
    });
}

fn waiting(w: &mut World, root: NodeIdx, st: &Rc<WindowState>) {
    let col = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .pad(12.0)
            .gap(6.0),
        Visual::NONE,
    );
    let creation = st.creation;
    let status = w.bound_label(
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        kit::text(kit::SMALL, kit::MUTED),
        move |w| match w.get(creation) {
            Creation::Pending => Arc::from(CREATING),
            Creation::Failed(why) => why,
        },
    );
    w.semantics(
        status,
        Semantics {
            role: Role::Label,
            name: Some("status".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    let holder = kit::row(w, col, 8.0);
    let s = st.clone();
    w.effect(move |w| {
        if !matches!(w.get(creation), Creation::Failed(_)) {
            return;
        }
        let s2 = s.clone();
        w.untrack(|w| {
            kit::button(w, holder, RETRY, move |w| create(w, &s2));
        });
    });
}

pub fn view(def: WindowDef, store: Rc<WindowStore>, views: Rc<ViewStore>) -> Builder {
    Rc::new(move |w: &mut World, item, root| {
        let st = store.state(w, item, &def);
        let (sub, window) = (def.sub, def.window);
        w.set_layout(
            root,
            LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit),
        );
        header(w, root, &st, window);
        if w.peek(st.record).flatten().is_none() && w.peek(st.creation) == Some(Creation::Pending) {
            create(w, &st);
        }
        let views = views.clone();
        let s = st.clone();
        w.effect(move |w| {
            let record = w.get(s.record);
            w.untrack(|w| match record {
                Some(r) => view::view(ViewDef::new(r, sub), views.clone())(w, item, root),
                None => waiting(w, root, &s),
            });
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_shows_the_live_window_or_what_was_saved() {
        let saved = (
            Arc::<str>::from("Old title"),
            Arc::<str>::from("org.example.App"),
        );
        let live = WindowInfo {
            title: "Inbox — Mail".into(),
            app_id: None,
        };
        assert_eq!(
            facts(Some(&live), &saved),
            [
                "Title: Inbox — Mail".to_string(),
                "App ID: org.example.App".to_string(),
                "Window: available".to_string()
            ],
            "an app id not yet known: the saved one"
        );
        let named = WindowInfo {
            title: "Inbox".into(),
            app_id: Some("mail".into()),
        };
        assert_eq!(facts(Some(&named), &saved)[1], "App ID: mail");
        assert_eq!(
            facts(None, &saved),
            [
                "Title: Old title".to_string(),
                "App ID: org.example.App".to_string(),
                "Window: closed or unavailable".to_string()
            ]
        );
        let long = WindowInfo {
            title: Arc::from("é".repeat(600).as_str()),
            app_id: None,
        };
        let title = &facts(Some(&long), &saved)[0];
        assert_eq!(title.len(), "Title: ".len() + 1_024);
        assert_eq!(cut("éé", 3), "é");
    }
}
