pub mod assertions;
pub mod calendar;
pub mod communication;
pub mod date;
pub mod date_picker;
pub mod kit;
pub mod notifications;
pub mod ontology;
pub mod outbox;
pub mod queries;
pub mod threads;

use lince_content::bus::SubId;
use lince_content::reactive::{RtExt, ScopeId};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;

pub const FIELDS: [&str; 35] = [
    "source",
    "message",
    "occurrences",
    "last_seen",
    "predicate",
    "predicate_id",
    "target",
    "address",
    "amount",
    "unit_name",
    "role",
    "name",
    "original_name",
    "concept_id",
    "origin",
    "source_record",
    "author_name",
    "message_state",
    "visibility",
    "concept_count",
    "organ_count",
    "permanent",
    "parents",
    "linguas",
    "language",
    "preferred",
    "personal",
    "privacy",
    "parts",
    "plan",
    "tool",
    "transcript",
    "mentions",
    "delivery",
    "delivery_error",
];

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    NotificationBell(notifications::NoticesDef),
    NotificationPanel(notifications::NoticesDef),
    NotificationToasts(notifications::NoticesDef),
    AssertionView(assertions::view::ViewDef),
    AssertionEditor(assertions::editor::EditorDef),
    Calendar(calendar::CalendarDef),
    Threads(threads::ThreadsDef),
    Ontology(ontology::OntologyDef),
    CallWindow(communication::CallDef),
}

struct Shared {
    scope: ScopeId,
    notices: RefCell<FxHashMap<SubId, Rc<notifications::Log>>>,
    views: RefCell<FxHashMap<ItemId, Rc<assertions::view::State>>>,
    outbox: Rc<outbox::Outbox>,
    env: Rc<calendar::Env>,
    calendars: lince_content::view_state::PerItem<calendar::State>,
    ontologies: lince_content::view_state::PerItem<ontology::State>,
    drafts: Rc<threads::drafts::Drafts>,
    calls: Rc<communication::CallState>,
}

#[derive(Clone)]
pub struct Boards {
    shared: Rc<Shared>,
}

impl std::fmt::Debug for Boards {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Boards").finish_non_exhaustive()
    }
}

impl Boards {
    pub fn install(w: &mut World) -> Boards {
        let root = w.rt.root();
        let scope = w.new_scope_in(root);
        let outbox = Rc::new(outbox::Outbox::new());
        let utc = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| (d.as_secs() / 86_400) as i32);
        let env = w.within(scope, |w| {
            Rc::new(calendar::Env {
                today: w.signal(utc),
                areas: w.signal(Vec::new()),
            })
        });
        let drafts = Rc::new(threads::drafts::Drafts::new(w, scope));
        let calls = Rc::new(communication::CallState::new(w, scope));
        kit::follow_shown(w);
        Boards {
            shared: Rc::new(Shared {
                scope,
                notices: RefCell::new(FxHashMap::default()),
                views: RefCell::new(FxHashMap::default()),
                outbox,
                env,
                calendars: Default::default(),
                ontologies: Default::default(),
                drafts,
                calls,
            }),
        }
    }

    pub fn drafts(&self) -> Rc<threads::drafts::Drafts> {
        self.shared.drafts.clone()
    }

    pub fn notices(&self, w: &mut World, sub: SubId) -> Rc<notifications::Log> {
        if let Some(l) = self.shared.notices.borrow().get(&sub) {
            return l.clone();
        }
        let l = notifications::Log::new(w, self.shared.scope, sub);
        self.shared.notices.borrow_mut().insert(sub, l.clone());
        l
    }

    pub fn outbox(&self) -> Rc<outbox::Outbox> {
        self.shared.outbox.clone()
    }

    pub fn assertion_view(
        &self,
        w: &mut World,
        item: ItemId,
        def: &assertions::view::ViewDef,
    ) -> Rc<assertions::view::State> {
        if let Some(s) = self.shared.views.borrow().get(&item) {
            return s.clone();
        }
        let s = assertions::view::State::new(w, self.shared.scope, def);
        self.shared.views.borrow_mut().insert(item, s.clone());
        s
    }

    pub fn assertion_query(&self, w: &World, item: ItemId) -> Option<std::sync::Arc<str>> {
        let state = self.shared.views.borrow().get(&item).cloned()?;
        w.peek(state.query)
    }

    pub fn set_assertion_query(
        &self,
        w: &mut World,
        item: ItemId,
        query: std::sync::Arc<str>,
    ) -> bool {
        let Some(state) = self.shared.views.borrow().get(&item).cloned() else {
            return false;
        };
        state.take_query(w, query);
        true
    }

    pub fn set_today(&self, w: &mut World, day: i32) {
        w.set(self.shared.env.today, day);
    }

    pub fn set_areas(&self, w: &mut World, areas: Vec<calendar::AreaRef>) {
        w.set(self.shared.env.areas, areas);
    }

    pub fn calendar(
        &self,
        w: &mut World,
        item: ItemId,
        def: &calendar::CalendarDef,
    ) -> Rc<calendar::State> {
        let today = w.peek(self.shared.env.today).unwrap_or(0);
        self.shared
            .calendars
            .get_or_make(w, item, |w| calendar::State::new(w, def, today))
    }

    pub fn builder(&self, kind: Kind) -> Builder {
        let b = self.clone();
        match kind {
            Kind::NotificationBell(d) => Rc::new(move |w: &mut World, _item, root| {
                let log = b.notices(w, d.sub);
                notifications::bell(w, root, &log);
            }),
            Kind::NotificationPanel(d) => Rc::new(move |w: &mut World, item, root| {
                let log = b.notices(w, d.sub);
                notifications::panel(w, item, root, &log);
            }),
            Kind::NotificationToasts(d) => Rc::new(move |w: &mut World, item, root| {
                let log = b.notices(w, d.sub);
                notifications::toasts(w, item, root, &log);
            }),
            Kind::AssertionView(d) => Rc::new(move |w: &mut World, item, root| {
                let st = b.assertion_view(w, item, &d);
                assertions::view::view(w, item, root, &d, st, b.outbox());
            }),
            Kind::AssertionEditor(d) => Rc::new(move |w: &mut World, _item, root| {
                let col = kit::frame(w, root);
                assertions::editor::editor(w, col, d, b.outbox());
            }),
            Kind::Calendar(d) => Rc::new(move |w: &mut World, item, root| {
                let st = b.calendar(w, item, &d);
                calendar::calendar(w, root, &d, st, b.shared.env.clone());
            }),
            Kind::Threads(d) => Rc::new(move |w: &mut World, item, root| {
                threads::threads(w, item, root, d, b.outbox(), b.drafts());
            }),
            Kind::CallWindow(_) => Rc::new(move |w: &mut World, item, root| {
                communication::call_window(w, item, root, b.shared.calls.clone(), b.outbox());
            }),
            Kind::Ontology(d) => Rc::new(move |w: &mut World, item, root| {
                let st = b
                    .shared
                    .ontologies
                    .get_or_make(w, item, ontology::State::new);
                ontology::ontology(w, item, root, d, st, b.outbox());
            }),
        }
    }
}
