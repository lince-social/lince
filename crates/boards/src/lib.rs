//! Lists and boards built on the content core (`05q`, package E, group 4): the calendar, threads,
//! communication, notifications, the assertion view and editor, and the ontology. The Todo and
//! the Kanban are in `lince-components`. Each component depends on `lince-content` only (`05x`).
//!
//! How each component works follows the design: a component is rows, bindings, handlers and requests (`05ah` step 2). It never runs every frame,
//! never knows where it is on the canvas, never keeps its own copy of a Record, never calls the
//! backend and waits, and owns nothing that outlives its scope. View state that must survive an
//! item being released and rebuilt lives in [`Boards`], outside every item.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`kit`] | the shared look and controls; keyed children |
//! | [`date`] | civil dates as day counts |
//! | [`notifications`] | the bell, the panel and the toasts over the backend's notice log |
//! | [`assertions`] | the assertion view ("Assertion Castle") and the assertion editor |
//! | [`outbox`] | backend actions Content cannot carry yet, and their receipts (interim) |
//! | [`calendar`] | the calendar: a month of day cells over a Protein Area's dated Records |
//! | [`threads`] | a Record's conversations: tabs, messages, the composer |
//! | [`queries`] | the queries the boards subscribe to: the typed contract with the Program |
//! | [`ontology`] | Vocabularies, concepts and their tree, assertions, terms, Record history |
//! | [`communication`] | the call bar and the call window, without media |
//! | [`date_picker`] | the month popup of a Record's date fields |
//!
//! The Program installs the boards once ([`Boards::install`]) and gives each native item the
//! builder of its kind ([`Boards::builder`]).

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

/// Fields the boards read beyond the Program's Record fields, by name: the Program's catalogue must
/// name them (`05x`: Content never hard-codes an id).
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

/// What a native item of the boards is.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// The bell of the canvas corner controls, with its badge (N1–N5).
    NotificationBell(notifications::NoticesDef),
    /// The notifications panel (N6–N20).
    NotificationPanel(notifications::NoticesDef),
    /// The toast stack (N21–N33).
    NotificationToasts(notifications::NoticesDef),
    /// The assertion view, "Assertion Castle" (A1–A45).
    AssertionView(assertions::view::ViewDef),
    /// The assertion editor of one Record (E1–E48).
    AssertionEditor(assertions::editor::EditorDef),
    /// The calendar (C1–C80).
    Calendar(calendar::CalendarDef),
    /// A Record's threads (T1–T91).
    Threads(threads::ThreadsDef),
    /// The ontology (O1–O83).
    Ontology(ontology::OntologyDef),
    /// The call window, one for the interface (M9–M20, M46–M50; media parts wait for the core).
    CallWindow(communication::CallDef),
}

struct Shared {
    /// Owns the view state that outlives items.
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

/// The installed boards and the view state they keep apart from their rows.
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
    /// Installs the boards into Content's state. The Program's field catalogue (`World::schema`)
    /// should name [`FIELDS`] before the first board is built.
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

    /// Every thread's unsent message (T84): the Program saves [`threads::drafts::Drafts::saved`]
    /// beside the workspace when [`threads::drafts::Drafts::revision`] moves, and gives them back
    /// at start with [`threads::drafts::Drafts::restore`].
    pub fn drafts(&self) -> Rc<threads::drafts::Drafts> {
        self.shared.drafts.clone()
    }

    /// The notice log of subscription `sub`, opened on first use; the bell, the panel and the
    /// toasts of one session share it.
    pub fn notices(&self, w: &mut World, sub: SubId) -> Rc<notifications::Log> {
        if let Some(l) = self.shared.notices.borrow().get(&sub) {
            return l.clone();
        }
        let l = notifications::Log::new(w, self.shared.scope, sub);
        self.shared.notices.borrow_mut().insert(sub, l.clone());
        l
    }

    /// The backend actions the boards sent and their receipts (interim, DECISIONS C2).
    pub fn outbox(&self) -> Rc<outbox::Outbox> {
        self.shared.outbox.clone()
    }

    /// The view state of an assertion view, kept apart from its rows (A41: the chosen assertion is
    /// saved with the workspace).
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

    /// The assertion view `item` takes `query` as its Protein (the Protein Castle's editor ran it
    /// for the view, "query-run"); false when `item` is no assertion view built so far.
    /// The Protein the assertion view of `item` lists now, when `item` is a declared one: the
    /// Protein Castle's editor opened on the view starts from it (its subscription has no owner
    /// for the castle to find).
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

    /// The local date, as days since 1970-01-01: the Program sets it at start and at local
    /// midnight (the calendar's "•" moves, C7).
    pub fn set_today(&self, w: &mut World, day: i32) {
        w.set(self.shared.env.today, day);
    }

    /// The Protein Areas of the canvas and workspace a calendar can link (C54), from the Program.
    pub fn set_areas(&self, w: &mut World, areas: Vec<calendar::AreaRef>) {
        w.set(self.shared.env.areas, areas);
    }

    /// A calendar's view state (its settings to save: [`calendar::State::saved`]).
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

    /// The builder of an item of `kind`.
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
