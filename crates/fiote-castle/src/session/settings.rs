//! Settings: the pages beside the Fiote sidebar (Fiote.md "Pages"). The frame draws the sidebar
//! and the way back to the thread; [`show`] draws the page of one section. Every page asks the
//! Cell for what it shows with requests of its own, so a status that arrives never rebuilds a
//! page or a field being typed in: only the part that reads what changed is drawn again.
mod advanced;
mod fiote;
mod fiotes;
pub(super) mod parts;
mod permissions;
mod providers;
mod threads;

use super::{Page, Panel, Section, Status};
use lince_content::{
    reactive::{RtExt, Signal},
    rows::{NodeIdx, NodeKind},
    style::{Align, LayoutStyle, Sizing, Visual},
    world::World,
};
use parts::{Reply, ask, guard, text};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    sync::Arc,
};

pub(super) const SECTIONS: [(Section, &str); 6] = [
    (Section::Providers, "Providers"),
    (Section::Fiotes, "Fiotes"),
    (Section::Threads, "Threads"),
    (Section::Voice, "Voice"),
    (Section::Permissions, "Permissions"),
    (Section::Advanced, "Advanced"),
];

/// Which Providers page is open.
#[derive(Clone, PartialEq)]
enum Providers {
    List,
    Connect,
    Account(String),
}

/// Where the person wanted to go when the open Fiote had unsaved changes.
#[derive(Clone, PartialEq)]
enum Leave {
    Back,
    Open(String),
}

/// What the settings pages keep while the Castle is open.
pub(super) struct State {
    providers: Signal<Providers>,
    /// The Fiote whose page is open on Fiotes.
    open: Signal<Option<String>>,
    /// The last Accounts answer: accounts, providers and provider diagnostics.
    accounts: Signal<Arc<Value>>,
    /// Every Fiote and its dashboard.
    list: Signal<Option<Arc<Status>>>,
    /// Everything the open Fiote's page shows.
    fiote: Signal<Option<Arc<Status>>>,
    /// What the last action said.
    note: Signal<Arc<str>>,
    /// One staged draft per Fiote.
    drafts: RefCell<BTreeMap<String, fiote::Draft>>,
    /// Bumped when a draft changes: the save bar and the leave question read it.
    edited: Signal<u64>,
    /// The open Fiote's save state: Saving…, Saved, or Not saved with the reason.
    saved: Signal<Arc<str>>,
    leave: Signal<Option<Leave>>,
    /// A browser sign-in under way: the Fiote it is for and the link to finish it.
    login: Signal<Option<(String, String)>>,
    polls: Signal<u64>,
    /// Where connecting from an empty Fiote returns.
    back: Cell<Option<Page>>,
    /// The agent programs found on this computer.
    programs: Signal<Arc<Value>>,
    /// What the last save of the open Fiote said about when each field applies, by field.
    beside: Signal<Arc<BTreeMap<&'static str, Arc<str>>>>,
    saving: Cell<bool>,
}

impl State {
    pub(super) fn new(w: &mut World) -> Self {
        Self {
            providers: w.signal(Providers::List),
            open: w.signal(None),
            accounts: w.signal(Arc::new(Value::Null)),
            list: w.signal(None),
            fiote: w.signal(None),
            note: w.signal("".into()),
            drafts: RefCell::default(),
            edited: w.signal(0),
            saved: w.signal("".into()),
            leave: w.signal(None),
            login: w.signal(None),
            polls: w.signal(0),
            back: Cell::new(None),
            programs: w.signal(Arc::new(Value::Null)),
            beside: w.signal(Arc::new(BTreeMap::new())),
            saving: Cell::new(false),
        }
    }
    /// The line that says what the last settings action did.
    pub(super) fn note(&self) -> Signal<Arc<str>> {
        self.note
    }
}

/// Draws the page of `section` under `parent` (which should not scroll: the page scrolls its
/// own body and keeps its save bar in view). Nothing read here subscribes the caller.
pub(super) fn show(p: &Rc<Panel>, w: &mut World, parent: NodeIdx, section: Section, _s: &Status) {
    w.untrack(|w| {
        let page = w.node(
            parent,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .align(Align::Stretch, Align::Start),
            Visual::NONE,
        );
        // Every page here changes accounts, keys, settings, recipients, permissions or
        // microphones: the whole page is the operator's.
        guard(w, page);
        poll(p, w);
        match section {
            Section::Providers => providers::show(p, w, page),
            Section::Fiotes => fiotes::show(p, w, page),
            Section::Threads => threads::show(p, w, page),
            Section::Voice => {
                let body = parts::scroll(w, page);
                parts::title(w, body, "Voice");
                super::voice::mount(p, w, body);
            }
            Section::Permissions => permissions::show(p, w, page),
            Section::Advanced => advanced::show(p, w, page),
        }
    });
}

/// Whether the open Fiote has changes that are not saved.
pub(super) fn unsaved(p: &Panel, w: &mut World) -> bool {
    let open = w.peek(p.settings.open).flatten();
    open.is_some_and(|record| {
        p.settings
            .drafts
            .borrow()
            .get(&record)
            .is_some_and(|d| !d.changes().is_empty())
    })
}

/// Opens Connect a provider; once connected it returns to the page it was opened from.
pub(super) fn connect(p: &Rc<Panel>, w: &mut World) {
    let from = w.peek(p.page);
    if from.is_some_and(|page| !matches!(page, Page::Settings(Section::Providers))) {
        p.settings.back.set(from);
    }
    w.set(p.settings.providers, Providers::Connect);
    p.open_page(w, Page::Settings(Section::Providers));
}

/// Opens one Fiote's page.
pub(super) fn open_fiote(p: &Rc<Panel>, w: &mut World, record: &str) {
    if unsaved(p, w) && w.peek(p.settings.open).flatten().as_deref() != Some(record) {
        w.set(p.settings.leave, Some(Leave::Open(record.into())));
        return;
    }
    w.set(p.settings.open, Some(record.to_owned()));
    p.open_page(w, Page::Settings(Section::Fiotes));
}

/// Opens thread `thread` of Fiote `record` in the conversation.
fn open_thread(p: &Rc<Panel>, w: &mut World, record: &str, thread: &str) {
    if !record.is_empty() && *p.record.borrow() != record {
        p.choose(w, record);
    }
    p.open_thread(w, "", thread);
}

/// The Fiote that provider actions are for: the one in use, else the first one listed.
fn target(p: &Panel, w: &mut World) -> String {
    let record = p.record.borrow().clone();
    if !record.is_empty() {
        return record;
    }
    w.peek(p.settings.list)
        .flatten()
        .map(|s| text(&s.visible, "record").to_owned())
        .unwrap_or_default()
}

/// The stored settings of `record`, as far as this panel knows them.
fn settings_of(p: &Panel, w: &mut World, record: &str) -> Value {
    let known = [p.data.borrow().clone(), w.peek(p.settings.fiote).flatten()];
    known
        .into_iter()
        .flatten()
        .find(|s| text(&s.visible, "record") == record && s.visible["settings"].is_object())
        .map(|s| s.visible["settings"].clone())
        .unwrap_or_else(
            || json!({"enabled":false,"provider":"","model":"","endpoint":"","directory":""}),
        )
}

/// What an account is called: its provider's name.
fn account_label(a: &Value) -> &str {
    [
        text(a, "provider_label"),
        text(a, "provider"),
        text(a, "id"),
    ]
    .into_iter()
    .find(|s| !s.is_empty())
    .unwrap_or("")
}

/// The names of Fiotes, by record.
fn names(p: &Panel, w: &mut World) -> BTreeMap<String, String> {
    let mut names = BTreeMap::new();
    let known = [w.peek(p.settings.list).flatten(), p.data.borrow().clone()];
    for status in known.into_iter().flatten() {
        for f in parts::array(&status.visible["fiotes"]) {
            names
                .entry(text(f, "record").to_owned())
                .or_insert_with(|| text(f, "title").to_owned());
        }
    }
    names
}

/// Asks for every account again.
fn refresh(p: &Rc<Panel>, w: &mut World) {
    let (accounts, shared) = (p.settings.accounts, p.accounts);
    let note = p.settings.note;
    ask(p, w, "Accounts", Value::Null, move |w, reply| match reply {
        Ok(s) => {
            // New thread and thread details read the frame's copy.
            w.set(shared, Rc::new(s.visible["accounts"].clone()));
            w.set(accounts, Arc::new(s.visible.clone()));
        }
        Err(e) => {
            // The list says what it knows: nothing yet, with the reason above it.
            if w.peek(accounts).is_some_and(|a| a.is_null()) {
                w.set(accounts, Arc::new(json!({"accounts":[]})));
            }
            w.set(note, e);
        }
    });
}

/// Says what a request answered: the Cell's saved line when it has one.
fn said(w: &mut World, note: Signal<Arc<str>>, reply: &Reply, done: &str) {
    let line: Arc<str> = match reply {
        Ok(s) => match text(&s.visible, "saved") {
            "" => done.into(),
            saved => saved.into(),
        },
        Err(e) => e.clone(),
    };
    w.set(note, line);
}

/// While a browser sign-in is under way, asks every three seconds whether it finished.
fn poll(p: &Rc<Panel>, w: &mut World) {
    let panel = p.clone();
    w.effect(move |w| {
        let login = w.get(panel.settings.login);
        w.get(panel.settings.polls);
        let Some((record, _)) = login else { return };
        let p = panel.clone();
        let timer = w.after(3_000_000_000, move |w| {
            let st = &p.settings;
            if !w.rt.signal_alive(st.login.id) {
                return;
            }
            let (login, polls, note) = (st.login, st.polls, st.note);
            let panel = p.clone();
            ask(
                &p,
                w,
                "BrowserPoll",
                json!({"record":record}),
                move |w, reply| match &reply {
                    Ok(s) if s.visible["login_pending"] == true => {
                        let n = w.peek(polls).unwrap_or_default();
                        w.set(polls, n.wrapping_add(1));
                        return;
                    }
                    Ok(_) => {
                        w.set(login, None);
                        said(w, note, &reply, "Signed in.");
                        refresh(&panel, w);
                        connected(&panel, w);
                    }
                    Err(_) => {
                        w.set(login, None);
                        said(w, note, &reply, "");
                        refresh(&panel, w);
                    }
                },
            );
        });
        w.on_cleanup(move |w| w.cancel_timer(timer));
    });
}

/// After connecting: back to the page Connect was opened from, or to the providers.
fn connected(p: &Rc<Panel>, w: &mut World) {
    w.set(p.settings.providers, Providers::List);
    if let Some(page) = p.settings.back.take() {
        p.open_page(w, page);
    }
}

/// Saves a connection profile for `record` and selects it.
pub(super) fn profile(p: &Rc<Panel>, w: &mut World, record: &str, profile: Value) {
    let note = p.settings.note;
    if record.is_empty() {
        w.set(note, "Add a Fiote first, then connect it.".into());
        return;
    }
    let id = profile["id"].clone();
    let (panel, owner) = (p.clone(), record.to_owned());
    ask(
        p,
        w,
        "Connections",
        json!({"record":record,"request":{"operation":"save","profile":profile}}),
        move |w, reply| {
            if let Err(e) = reply {
                w.set(note, e);
                return;
            }
            let p = panel.clone();
            ask(
                &panel,
                w,
                "Connections",
                json!({"record":owner,"request":{"operation":"select","id":id,"api_key":null}}),
                move |w, reply| {
                    said(w, note, &reply, "Connected.");
                    refresh(&p, w);
                    if reply.is_ok() {
                        connected(&p, w);
                    }
                },
            );
        },
    );
}
