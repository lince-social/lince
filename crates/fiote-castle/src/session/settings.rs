mod advanced;
mod fiote;
mod fiotes;
#[cfg(unix)]
mod mcp;
pub(super) mod parts;
mod permissions;
mod providers;
pub(super) mod threads;

use super::{Page, Panel, Section, Status};
use lince_content::{
    reactive::{RtExt, Signal},
    rows::{NodeIdx, NodeKind},
    style::{Align, LayoutStyle, Sizing, Visual},
    world::World,
};
use lince_controls::look;
use parts::{Reply, ask, guard, text};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    sync::Arc,
};

pub(super) const SECTIONS: [(Section, &str); 5] = [
    (Section::General, "General"),
    (Section::Providers, "AI"),
    (Section::Roles, "Roles"),
    (Section::Threads, "Threads"),
    (Section::Advanced, "Advanced"),
];

pub(super) fn parent(section: Section) -> Section {
    match section {
        Section::Voice => Section::Providers,
        Section::Fiotes => Section::General,
        section => section,
    }
}

const ADD: &str = "\u{0}Add";

#[derive(Clone, PartialEq)]
enum Providers {
    List,
    Connect,
    More,
    Program,
    Account(String),
}

#[derive(Clone, PartialEq)]
enum Leave {
    Back,
    Open(String),
}

#[derive(Clone, PartialEq)]
struct Login {
    record: String,
    attempt: String,
    url: String,
}

pub(super) struct State {
    pub(super) filter: Signal<String>,
    pub(super) roles: lince_sync::access::RoleNav,
    prepare: Cell<Option<Section>>,
    providers: Signal<Providers>,
    pub(super) provider_action: Cell<u64>,
    connecting: Cell<bool>,
    creating: Cell<bool>,
    return_to_roster: Cell<bool>,
    open: Signal<Option<String>>,
    pub(super) accounts: Signal<Arc<Value>>,
    model_menu: Cell<bool>,
    refreshing_models: Cell<bool>,
    catalog_note: Signal<Arc<str>>,
    list: Signal<Option<Arc<Status>>>,
    fiote: Signal<Option<Arc<Status>>>,
    note: Signal<Arc<str>>,
    drafts: RefCell<BTreeMap<String, fiote::Draft>>,
    edited: Signal<u64>,
    saved: Signal<Arc<str>>,
    leave: Signal<Option<Leave>>,
    login: Signal<Option<Login>>,
    polls: Signal<u64>,
    back: Cell<Option<Page>>,
    programs: Signal<Arc<Value>>,
    beside: Signal<Arc<BTreeMap<&'static str, Arc<str>>>>,
    saving: Cell<bool>,
    nav: RefCell<Vec<NodeIdx>>,
    pending: Cell<bool>,
    want: RefCell<Option<String>>,
    stop: RefCell<String>,
    for_fiote: RefCell<Option<String>>,
    turn_on: RefCell<Option<String>>,
    choose_model: RefCell<Option<String>>,
}

impl State {
    pub(super) fn manages(&self, w: &World, id: &str) -> bool {
        w.peek(self.list).flatten().is_some_and(|s| {
            parts::array(&s.visible["fiotes"])
                .iter()
                .any(|f| text(f, "record") == id)
        })
    }

    pub(super) fn reset(&self, w: &mut World) {
        self.drafts.borrow_mut().clear();
        w.set(self.filter, String::new());
        self.roles.reset(w);
        self.prepare.set(None);
        self.provider_action
            .set(self.provider_action.get().wrapping_add(1));
        self.creating.set(false);
        self.return_to_roster.set(false);
        self.connecting.set(false);
        self.saving.set(false);
        self.model_menu.set(false);
        self.refreshing_models.set(false);
        self.pending.set(false);
        self.want.take();
        self.stop.take();
        self.for_fiote.take();
        self.turn_on.take();
        self.choose_model.take();
        self.back.take();
        w.set(self.providers, Providers::List);
        w.set(self.open, None);
        w.set(self.accounts, Arc::new(Value::Null));
        w.set(self.programs, Arc::new(Value::Null));
        w.set(self.beside, Arc::default());
        w.set(self.list, None);
        w.set(self.fiote, None);
        w.set(self.note, "".into());
        w.set(self.saved, "".into());
        w.set(self.catalog_note, "".into());
        w.set(self.leave, None);
        w.set(self.login, None);
    }
    pub(super) fn new(w: &mut World) -> Self {
        Self {
            filter: w.signal(String::new()),
            roles: lince_sync::access::RoleNav::new(w),
            prepare: Cell::new(None),
            providers: w.signal(Providers::List),
            provider_action: Cell::new(0),
            connecting: Cell::new(false),
            creating: Cell::new(false),
            return_to_roster: Cell::new(false),
            open: w.signal(None),
            accounts: w.signal(Arc::new(Value::Null)),
            model_menu: Cell::new(false),
            refreshing_models: Cell::new(false),
            catalog_note: w.signal("".into()),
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
            nav: RefCell::default(),
            pending: Cell::new(false),
            want: RefCell::default(),
            stop: RefCell::default(),
            for_fiote: RefCell::default(),
            turn_on: RefCell::default(),
            choose_model: RefCell::default(),
        }
    }
    fn open_provider(&self, w: &mut World, page: Providers) {
        w.set(self.note, "".into());
        w.set(self.providers, page);
    }

    pub(super) fn begin_provider_action(&self) -> u64 {
        self.connecting.set(false);
        let next = self.provider_action.get().wrapping_add(1);
        self.provider_action.set(next);
        next
    }

    pub(super) fn note(&self) -> Signal<Arc<str>> {
        self.note
    }
}

fn actor_row(p: &Rc<Panel>, w: &mut World, root: NodeIdx, id: &str, name: &str, fiote: bool) {
    let row = look::row(w, root, look::COLUMN_GAP);
    let person = w
        .peek(p.rows)
        .unwrap_or_default()
        .iter()
        .flat_map(|r| &r.participants)
        .find(|person| person.id == id)
        .cloned();
    if let Some(person) = person {
        super::faces::of(w, row, &person, 32.);
    } else {
        super::faces::face(w, row, id, name, "", 0, fiote, 32.);
    }
    look::paragraph(w, row, look::BODY, look::INK, name);
    p.actor_link(w, row, id, name, fiote);
    look::hover_visual(
        w,
        row,
        Visual::NONE,
        Visual {
            fill: look::HOVER,
            radius: look::RADIUS,
            ..Visual::NONE
        },
    );
}

pub(super) fn actor_menu(p: &Rc<Panel>, w: &mut World, anchor: NodeIdx) {
    use lince_controls::icon::{self, Icon};
    if p.general.add_label(w) != Some("Add Actor") {
        return;
    }
    let p = p.clone();
    super::popover_at(
        w,
        anchor,
        super::PopoverAnchor::Borderless(anchor),
        look::tr_text("Add Actor"),
        [182., 96.],
        move |w, root, close| {
            let menu = w.node(
                root,
                NodeKind::Box,
                look::column_layout().gap(5.).pad(6.),
                Visual {
                    fill: look::POPOVER,
                    radius: look::RADIUS,
                    ..Visual::NONE
                },
            );
            for (glyph, label, name, fiote) in [
                (Icon::Engine, "Fiote", "New Fiote", true),
                (Icon::Person, "User", "New user", false),
            ] {
                let n = w.node(
                    menu,
                    NodeKind::Box,
                    LayoutStyle::row()
                        .w(Sizing::Fill(1.))
                        .min_h(36.)
                        .pad_xy(10., 6.)
                        .gap(9.)
                        .align(Align::Start, Align::Centre),
                    Visual::NONE,
                );
                icon::glyph(w, n, glyph, 16., look::INK);
                look::label(w, n, look::BODY, look::INK, look::tr_text(label));
                let (p, close) = (p.clone(), close.clone());
                look::make_button(w, n, Some(look::tr_text(name).into()), move |w| {
                    close(w);
                    if w.peek(p.page) != Some(Page::Settings(Section::General))
                        || p.general.add_label(w) != Some("Add Actor")
                    {
                        return;
                    }
                    w.set(p.drawer, false);
                    if fiote {
                        w.set(p.settings.open, None);
                        p.settings.creating.set(true);
                        p.open_page(w, Page::Settings(Section::Fiotes));
                    } else {
                        p.general.new_user(w);
                    }
                });
                look::menu_option(w, n, false);
            }
            menu
        },
        None,
    );
}

fn filter(p: &Panel, w: &mut World, n: NodeIdx, words: &'static str) {
    let query = p.settings.filter;
    parts::only_when(w, n, move |w| {
        let query = w.get(query);
        query
            .split_whitespace()
            .all(|s| words.contains(&s.to_lowercase()))
    });
}

fn general(p: &Rc<Panel>, w: &mut World, page: NodeIdx) {
    let panel = lince_sync::Panel::new(w, p.item, lince_sync::Page::Organs);
    fiotes::dashboard(p, w);
    panel
        .show_preparation
        .set(p.settings.prepare.take() == Some(Section::General));
    let (agents, profiles) = (p.clone(), p.clone());
    let users = p.clone();
    let actors = lince_sync::organ::Actors {
        gallery: Some(Rc::new(move |w, body, id, people| {
            super::iris::people(&users, w, body, id, people)
        })),
        fiotes: Some(Rc::new(move |w, root, organ, local, actors| {
            let fiotes = actors
                .iter()
                .filter(|a| a["fiote"] == true && a["organ"] == organ)
                .map(|a| (text(a, "id").to_owned(), text(a, "name").to_owned()))
                .collect::<Vec<_>>();
            let list = parts::section(w, root, "Fiotes");
            if local {
                let p = agents.clone();
                super::plain(w, list, look::tr_text("Manage Fiotes"), move |w| {
                    w.set(p.settings.open, None);
                    p.open_page(w, Page::Settings(Section::Fiotes));
                });
            }
            let (p, organ) = (agents.clone(), organ.to_owned());
            w.effect(move |w| {
                let data = w.get(p.settings.list);
                let rows = w.get(p.rows);
                let query = w.get(p.general.actor_search).trim().to_lowercase();
                let matches = |id: &str, name: &str| {
                    name.to_lowercase().contains(&query) || id.to_lowercase().contains(&query)
                };
                w.untrack(|w| {
                    let mut shown = std::collections::BTreeSet::new();
                    if local && let Some(data) = data {
                        for f in parts::array(&data.visible["fiotes"]) {
                            let id = text(f, "record");
                            if matches(id, text(f, "title")) && shown.insert(id.to_owned()) {
                                actor_row(&p, w, list, id, text(f, "title"), true);
                            }
                        }
                    }
                    for (id, name) in &fiotes {
                        if matches(id, name) && shown.insert(id.clone()) {
                            actor_row(&p, w, list, id, name, local);
                        }
                    }
                    for row in rows.iter().filter(|r| r.organ == organ) {
                        if let Some(person) = row
                            .participants
                            .iter()
                            .find(|person| person.fiote() && person.id == row.actor)
                            && matches(&person.id, &person.name)
                            && shown.insert(person.id.clone())
                        {
                            actor_row(&p, w, list, &person.id, &person.name, local);
                        }
                    }
                    if shown.is_empty() {
                        parts::note(w, list, look::tr_text("No visible Fiotes"));
                    }
                })
            });
        })),
        profile: Some(Rc::new(move |w, root, id, name, link| {
            if link {
                actor_row(&profiles, w, root, id, name, false)
            } else {
                let top = look::row(w, root, look::COLUMN_GAP);
                let person = w
                    .peek(profiles.rows)
                    .unwrap_or_default()
                    .iter()
                    .flat_map(|r| &r.participants)
                    .find(|person| person.id == id)
                    .cloned();
                let image = if let Some(person) = person {
                    super::faces::of(w, top, &person, 48.)
                } else {
                    super::faces::face(w, top, id, name, "", 0, false, 48.)
                };
                super::iris::profile(&profiles, w, image, id, name, false);
                parts::title(w, top, name);
                actor_record(&profiles, w, root, id, false);
            }
        })),
    };
    let body = w.node(
        page,
        NodeKind::Box,
        look::column_layout()
            .pad(look::PANEL_PAD)
            .h(Sizing::Fill(1.)),
        Visual::NONE,
    );
    lince_sync::organ::general(&panel, w, body, p.general, actors);
}

fn actor_record(p: &Rc<Panel>, w: &mut World, root: NodeIdx, id: &str, fiote: bool) {
    let label = look::paragraph(w, root, look::SMALL, look::MUTED, id);
    look::copyable_output(w, label);
    lince_sync::access::record(w, p.item, root, id, fiote);
    let list = parts::section(w, root, "Threads");
    let (item, panel, actor) = (p.item, p.clone(), id.to_owned());
    let offset = w.signal(0usize);
    w.effect(move |w| {
        let at = w.get(offset);
        let query = json!({"participant":actor,"offset":at,"limit":20});
        let run = w.run(Some(item), None, &format!("{}{query}", super::THREADS));
        let p = panel.clone();
        w.effect(move |w| {
            if let Some(lince_content::runs::RunState::Running(progress)) = w.run_state(run)
                && let Some(status) = progress
                    .partial
                    .as_ref()
                    .and_then(|r| r.get::<Arc<Status>>())
            {
                let data = &status.visible["thread_list"];
                let rows = parts::array(&data["rows"]);
                let total = data["total"].as_u64().unwrap_or_default() as usize;
                w.untrack(|w| {
                    if rows.is_empty() {
                        parts::note(w, list, look::tr_text("No visible threads"));
                    }
                    for row in rows {
                        let (p, source, thread) = (
                            p.clone(),
                            text(row, "source").to_owned(),
                            text(row, "thread").to_owned(),
                        );
                        let name = text(row, "title");
                        super::plain(
                            w,
                            list,
                            if name.is_empty() {
                                "Untitled thread"
                            } else {
                                name
                            },
                            move |w| p.open_thread(w, &source, &thread),
                        );
                    }
                    if at > 0 {
                        super::plain(w, list, "Previous threads", move |w| {
                            w.set(offset, at.saturating_sub(20))
                        });
                    }
                    if at + 20 < total {
                        super::plain(w, list, "More threads", move |w| w.set(offset, at + 20));
                    }
                });
            }
        });
        w.on_cleanup(move |w| w.forget_run(run));
    });
}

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
        guard(w, page);
        let panel = p.clone();
        w.on_cleanup(move |w| {
            let now = w.peek(panel.page);
            if now == Some(Page::Conversation) && panel.refocus.get() != super::Refocus::Search {
                panel.focus_composer();
            }
            if section == Section::Providers && now != Some(Page::Settings(Section::Providers)) {
                root(&panel, w, Section::Providers);
            }
        });
        p.settings.want.take();
        w.set(p.settings.filter, String::new());
        match section {
            Section::General => general(p, w, page),
            Section::Roles => {
                w.set_layout(
                    page,
                    look::column_layout().h(Sizing::Fill(1.)).pad(10.).gap(4.),
                );
                let panel = p.clone();
                lince_sync::access::roles(
                    w,
                    page,
                    p.item,
                    p.settings.roles,
                    p.settings.prepare.take() == Some(Section::Roles),
                    Rc::new(move |w, id, organ, fiote| {
                        if organ {
                            panel.general.details(w, id);
                            panel.open_page(w, Page::Settings(Section::General));
                        } else {
                            panel.open_actor(w, id, fiote);
                        }
                    }),
                );
            }
            Section::Fiotes => fiotes::show(p, w, page),
            Section::Threads => threads::show(p, w, page),
            Section::Providers | Section::Voice => {
                let body = parts::scroll(w, page);
                let providers = look::column(w, body, look::PANEL_GAP);
                filter(
                    p,
                    w,
                    providers,
                    "ai providers accounts keys endpoint model connect sign in programs",
                );
                providers::show(p, w, providers);
                #[cfg(unix)]
                {
                    let mcp = look::column(w, body, look::PANEL_GAP);
                    filter(
                        p,
                        w,
                        mcp,
                        "mcp clients agent server connections pairing tools",
                    );
                    mcp::show(p, w, mcp);
                }
                let voice = look::column(w, body, look::PANEL_GAP);
                filter(
                    p,
                    w,
                    voice,
                    "voice microphone audio speech dictation wake sound downloads spoken replies",
                );
                let top = parts::head(w, voice);
                parts::title(w, top, "Voice");
                super::voice::mount(p, w, top, voice);
                if section == Section::Voice {
                    w.reveal_after_layout(top);
                }
            }
            Section::Advanced => {
                let body = parts::scroll(w, page);
                let grants = look::column(w, body, look::PANEL_GAP);
                filter(
                    p,
                    w,
                    grants,
                    "permissions approvals grants revoke access tools commands connections",
                );
                permissions::show(p, w, grants);
                advanced::show(p, w, body);
            }
        }
        if w.focus.is_none() && w.stage_focus == Some(p.item) {
            to_nav(p, w, section);
        }
    });
}

pub(super) fn keep_nav(p: &Rc<Panel>, w: &mut World, buttons: &[NodeIdx]) {
    p.settings.nav.replace(buttons.to_vec());
    let panel = p.clone();
    w.on_cleanup(move |_| {
        panel.settings.nav.borrow_mut().clear();
    });
    let lost = w.focus.is_none() && w.stage_focus == Some(p.item);
    if p.settings.pending.take() || lost {
        to_nav(p, w, p.section.get());
    }
}

fn to_nav(p: &Panel, w: &mut World, section: Section) -> bool {
    if p.compact.get() || w.item_size(p.item)[0] < super::NARROW {
        let opener = p.drawer_button.get();
        if !w.rows.is_live(opener) {
            return false;
        }
        w.set_focus(Some(opener));
        return true;
    }
    let nav = p.settings.nav.borrow().clone();
    let Some(&back) = nav.first() else {
        p.settings.pending.set(true);
        return true;
    };
    let own = SECTIONS
        .iter()
        .position(|(s, _)| *s == parent(section))
        .and_then(|i| nav.get(i + 1))
        .copied();
    let focus = w.focus.map(|f| f.1);
    let to = match own {
        Some(n) if focus != Some(n) && focus != Some(back) => n,
        _ => back,
    };
    if !w.rows.is_live(to) {
        return false;
    }
    w.set_focus(Some(to));
    true
}

pub(super) fn escape(p: &Rc<Panel>, w: &mut World, section: Section) -> bool {
    let st = &p.settings;
    match section {
        Section::General if p.general.escape(w) => return true,
        Section::Providers | Section::Voice => {
            let opener = match w.peek(st.providers) {
                Some(Providers::Account(id)) => Some(id),
                Some(Providers::Connect) => Some(ADD.to_owned()),
                Some(Providers::More) => {
                    providers::back_to_connect(p, w);
                    return true;
                }
                Some(Providers::Program) => {
                    providers::back_to_more(p, w);
                    return true;
                }
                _ => None,
            };
            if let Some(key) = opener {
                st.want.replace(Some(key));
                st.open_provider(w, Providers::List);
                return true;
            }
        }
        Section::Fiotes if w.peek(st.open).flatten().is_some() => {
            fiote::escape(p, w);
            return true;
        }
        _ => (),
    }
    to_nav(p, w, section)
}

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

pub(super) fn connect(p: &Rc<Panel>, w: &mut World) {
    p.settings.for_fiote.replace(None);
    open_connect(p, w);
}

fn reply_account(accounts: &Value, choices: &Value, fiote: &str) -> Option<String> {
    let choice = parts::array(choices)
        .iter()
        .find(|c| text(c, "fiote") == fiote)
        .unwrap_or(&Value::Null);
    let selected = super::ThreadModel::resolve(accounts, &[], fiote, choice);
    parts::array(accounts)
        .iter()
        .find(|a| !selected.account.is_empty() && text(a, "id") == selected.account)
        .map(|_| selected.account.to_owned())
}

#[test]
fn the_repair_opens_the_account_that_answered_in_this_thread() {
    let accounts = json!([{"id":"personal","used_by":["design"]},{"id":"team","used_by":[]}]);
    let choices = json!([{"fiote":"design","account":"team","model":"same-name"}]);
    assert_eq!(
        reply_account(&accounts, &choices, "design").as_deref(),
        Some("team")
    );
    assert_eq!(
        reply_account(&accounts, &Value::Null, "design").as_deref(),
        Some("personal")
    );
    assert_eq!(
        reply_account(&json!([accounts[0]]), &choices, "design"),
        None
    );
}

pub(super) fn open_account_of(p: &Rc<Panel>, w: &mut World, fiote: &str) {
    let accounts = w.peek(p.accounts).unwrap_or_default();
    let account = {
        let data = p.data.borrow();
        let choices = data
            .as_ref()
            .map_or(&Value::Null, |s| &s.visible["thread_choices"]);
        reply_account(&accounts, choices, fiote)
    };
    let from = w.peek(p.page);
    if from.is_some_and(|page| !matches!(page, Page::Settings(Section::Providers))) {
        p.settings.back.set(from);
    }
    w.set(
        p.settings.providers,
        account.map_or(Providers::List, Providers::Account),
    );
    p.open_page(w, Page::Settings(Section::Providers));
}

pub(super) fn connect_for(p: &Rc<Panel>, w: &mut World, record: &str) {
    p.settings
        .for_fiote
        .replace((!record.is_empty()).then(|| record.to_owned()));
    open_connect(p, w);
}

fn open_connect(p: &Rc<Panel>, w: &mut World) {
    let from = w.peek(p.page);
    if from.is_some_and(|page| !matches!(page, Page::Settings(Section::Providers))) {
        p.settings.back.set(from);
    }
    p.settings.open_provider(w, Providers::Connect);
    p.open_page(w, Page::Settings(Section::Providers));
}

pub(super) fn open_fiote(p: &Rc<Panel>, w: &mut World, record: &str) {
    if unsaved(p, w) && w.peek(p.settings.open).flatten().as_deref() != Some(record) {
        w.set(p.settings.leave, Some(Leave::Open(record.into())));
        return;
    }
    if w.peek(p.page) != Some(Page::Settings(Section::Fiotes)) {
        p.settings.return_to_roster.set(false);
    } else if w.peek(p.settings.open).flatten().is_none() {
        p.settings.return_to_roster.set(true);
    }
    w.set(p.settings.open, Some(record.to_owned()));
    p.open_page(w, Page::Settings(Section::Fiotes));
}

fn open_thread(p: &Rc<Panel>, w: &mut World, record: &str, thread: &str) {
    if !record.is_empty() && *p.record.borrow() != record {
        p.choose(w, record);
    }
    p.open_thread(w, "", thread);
}

fn target(p: &Panel, w: &mut World) -> String {
    if let Some(record) = p.settings.for_fiote.borrow().clone() {
        return record;
    }
    let record = p.record.borrow().clone();
    if !record.is_empty() {
        return record;
    }
    let known = [w.peek(p.settings.list).flatten(), p.data.borrow().clone()];
    known
        .iter()
        .flatten()
        .find_map(|s| {
            let named = text(&s.visible, "record");
            let first = parts::array(&s.visible["fiotes"])
                .first()
                .map_or("", |f| text(f, "record"));
            [named, first]
                .into_iter()
                .find(|r| !r.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_default()
}

pub(super) fn root(p: &Rc<Panel>, w: &mut World, section: Section) {
    match section {
        Section::General => p.general.home(w),
        Section::Providers => {
            p.settings.back.set(None);
            p.settings.for_fiote.replace(None);
            if w.peek(p.settings.providers) != Some(Providers::List) {
                p.settings.open_provider(w, Providers::List);
            }
        }
        Section::Fiotes if w.peek(p.settings.open).flatten().is_some() => fiote::escape(p, w),
        _ => (),
    }
}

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

pub(super) fn account_label(a: &Value) -> String {
    let label = service(
        [
            text(a, "provider_label"),
            text(a, "provider"),
            text(a, "id"),
        ]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or(""),
    );
    let nickname = text(a, "nickname");
    if text(a, "provider") == "chatgpt" {
        let mut parts = vec!["ChatGPT", nickname, text(a, "hint")];
        parts.retain(|s| !s.is_empty());
        return parts.join(" · ");
    }
    if nickname.is_empty() {
        label
    } else {
        format!("{label} · {nickname}")
    }
}

fn service(label: &str) -> String {
    const NAMES: [(&str, &str); 26] = [
        ("aihubmix", "AIHubMix"),
        ("aliyun", "Alibaba Cloud"),
        ("anthropic", "Anthropic"),
        ("baidu", "Baidu"),
        ("bedrockapi", "Amazon Bedrock"),
        ("bigmodel", "Zhipu BigModel"),
        ("cohere", "Cohere"),
        ("deepseek", "DeepSeek"),
        ("fireworks", "Fireworks AI"),
        ("gemini", "Google Gemini"),
        ("githubcopilot", "GitHub Copilot"),
        ("groq", "Groq"),
        ("mimo", "Xiaomi MiMo"),
        ("minimax", "MiniMax"),
        ("moonshot", "Moonshot AI"),
        ("nebius", "Nebius"),
        ("ollama", "Ollama"),
        ("ollamacloud", "Ollama Cloud"),
        ("openai", "OpenAI"),
        ("openairesp", "OpenAI Responses"),
        ("opencodego", "OpenCode Go"),
        ("openrouter", "OpenRouter"),
        ("together", "Together AI"),
        ("vertex", "Google Vertex AI"),
        ("xai", "xAI"),
        ("zai", "Z.ai"),
    ];
    let label = label.trim_end_matches(" · native Fiote");
    let key: String = label
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if let Some((_, name)) = NAMES.iter().find(|(k, _)| *k == key) {
        return (*name).to_owned();
    }
    if label.contains(' ') || !label.chars().any(|c| c.is_ascii_lowercase()) {
        return label.to_owned();
    }
    let mut out = String::new();
    let mut last_lower = false;
    for c in label.chars() {
        if c.is_ascii_uppercase() && last_lower {
            out.push(' ');
        }
        last_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        out.push(c);
    }
    out.split(' ')
        .map(|word| if word == "Api" { "API" } else { word })
        .collect::<Vec<_>>()
        .join(" ")
}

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

pub(super) fn update_accounts(p: &Panel, w: &mut World, rows: &Value) {
    if !rows.is_array() {
        return;
    }
    let mut all = w.peek(p.settings.accounts).unwrap_or_default();
    Arc::make_mut(&mut all)["accounts"] = rows.clone();
    w.set(p.settings.accounts, all);
    if !p.settings.model_menu.get() {
        w.set(p.accounts, Rc::new(rows.clone()));
    }
}

fn can_refresh_models(account: &Value) -> bool {
    text(account, "route") == "model"
        && matches!(text(account, "state"), "ready" | "answered" | "unreachable")
}

fn empty_models(accounts: &[Value], had_choices: bool) -> &'static str {
    let mut models = accounts.iter().filter(|a| text(a, "route") == "model");
    let needs_sign_in = models
        .clone()
        .any(|a| matches!(text(a, "state"), "sign-in-again" | "pending"));
    if had_choices && needs_sign_in {
        "No match. Some accounts need sign-in in Providers."
    } else if had_choices {
        "No matching model. Refresh or add an ID in Providers."
    } else if accounts.iter().any(can_refresh_models) {
        "No catalog yet. Refresh or enter an ID in Providers."
    } else if needs_sign_in {
        "Finish sign-in in Providers."
    } else if models.any(|a| text(a, "state") == "plan-unavailable") {
        "Plan unavailable. Check your account in Providers."
    } else {
        "Connect an account in Providers."
    }
}

#[test]
fn model_search_distinguishes_expired_accounts_from_missing_matches() {
    let agent = json!({"route":"harness","state":"ready"});
    let expired = json!({"route":"model","state":"sign-in-again","models":[{"id":"old"}]});
    let ready = json!({"route":"model","state":"ready"});
    assert_eq!(
        empty_models(std::slice::from_ref(&agent), false),
        "Connect an account in Providers."
    );
    assert_eq!(
        empty_models(&[agent, expired.clone()], false),
        "Finish sign-in in Providers."
    );
    assert_eq!(
        empty_models(&[expired.clone(), ready.clone()], true),
        "No match. Some accounts need sign-in in Providers."
    );
    assert_eq!(
        empty_models(&[expired, ready.clone()], false),
        "No catalog yet. Refresh or enter an ID in Providers."
    );
    assert_eq!(
        empty_models(&[ready], true),
        "No matching model. Refresh or add an ID in Providers."
    );
    assert_eq!(
        empty_models(
            &[json!({"route":"model","state":"plan-unavailable"})],
            false
        ),
        "Plan unavailable. Check your account in Providers."
    );
}

fn refresh_models(p: &Rc<Panel>, w: &mut World, force: bool) {
    if p.settings.refreshing_models.get() {
        return;
    }
    let accounts = w.peek(p.settings.accounts).unwrap_or_default();
    let now = chrono::Utc::now();
    let ids: Vec<String> = parts::array(&accounts["accounts"])
        .iter()
        .filter(|a| can_refresh_models(a))
        .filter(|a| {
            force
                || chrono::DateTime::parse_from_rfc3339(text(a, "catalog_at")).map_or(true, |at| {
                    now.signed_duration_since(at) >= chrono::Duration::minutes(15)
                })
        })
        .map(|a| text(a, "id").to_owned())
        .collect();
    let note = p.settings.catalog_note;
    if ids.is_empty() {
        w.set(
            note,
            if force {
                "No connected account to refresh."
            } else {
                ""
            }
            .into(),
        );
        return;
    }
    p.settings.refreshing_models.set(true);
    w.set(note, "Refreshing models…".into());
    let remaining = Rc::new(Cell::new(ids.len()));
    let failed = Rc::new(Cell::new(false));
    for id in ids {
        let (panel, remaining, failed) = (p.clone(), remaining.clone(), failed.clone());
        ask(
            p,
            w,
            "RefreshModels",
            json!({"account":id}),
            move |w, reply| {
                if !w.rt.signal_alive(note.id) {
                    return;
                }
                let refreshed = reply.as_ref().ok().and_then(|s| {
                    parts::array(&s.visible["accounts"])
                        .iter()
                        .find(|a| text(a, "id") == id)
                });
                if let Some(account) = refreshed {
                    if account["catalog_stale"] == true
                        || matches!(text(account, "state"), "unreachable" | "sign-in-again")
                    {
                        failed.set(true);
                    }
                    if panel.settings.model_menu.get() {
                        let signal = panel.settings.accounts;
                        let mut all = w.peek(signal).unwrap_or_default();
                        if let Some(previous) = Arc::make_mut(&mut all)["accounts"]
                            .as_array_mut()
                            .and_then(|rows| rows.iter_mut().find(|a| text(a, "id") == id))
                        {
                            *previous = account.clone();
                            w.set(signal, all);
                        }
                    }
                } else {
                    failed.set(true);
                }
                remaining.set(remaining.get() - 1);
                if remaining.get() == 0 {
                    panel.settings.refreshing_models.set(false);
                    w.set(
                        note,
                        if failed.get() {
                            "Some lists could not refresh. See Providers."
                        } else {
                            "Models refreshed."
                        }
                        .into(),
                    );
                    refresh(&panel, w);
                }
            },
        );
    }
}

pub(super) fn refresh(p: &Rc<Panel>, w: &mut World) {
    let (accounts, shared) = (p.settings.accounts, p.accounts);
    let panel = p.clone();
    let note = p.settings.note;
    ask(p, w, "Accounts", Value::Null, move |w, reply| match reply {
        Ok(s) => {
            if !panel.settings.model_menu.get() {
                w.set(shared, Rc::new(s.visible["accounts"].clone()));
            }
            w.set(accounts, Arc::new(s.visible.clone()));
        }
        Err(e) => {
            if w.peek(accounts).is_some_and(|a| a.is_null()) {
                w.set(accounts, Arc::new(json!({"accounts":[]})));
            }
            w.set(note, e);
        }
    });
}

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

pub(super) fn folder_label(status: &Value) -> String {
    let folder = &status["working_directory"];
    let path = text(folder, "effective");
    let source = text(folder, "source");
    if path.is_empty() || source.is_empty() || source == text(status, "record") {
        return path.to_owned();
    }
    match parts::array(&status["fiotes"])
        .iter()
        .find(|fiote| text(fiote, "record") == source)
        .map(|fiote| text(fiote, "title").trim())
        .filter(|title| !title.is_empty() && *title != source)
    {
        Some(name) => format!("{path} · from {name}"),
        None => format!("{path} · inherited"),
    }
}

#[test]
fn working_folders_only_name_other_fiotes() {
    let mut status = json!({
        "record":"r_child",
        "working_directory":{"effective":"/project","source":"r_child"},
        "fiotes":[{"record":"r_parent","title":"Design"}]
    });
    assert_eq!(folder_label(&status), "/project");
    status["working_directory"]["source"] = "r_parent".into();
    assert_eq!(folder_label(&status), "/project · from Design");
    status["fiotes"][0]["title"] = "r_parent".into();
    assert_eq!(folder_label(&status), "/project · inherited");
    status["fiotes"] = Value::Null;
    assert_eq!(folder_label(&status), "/project · inherited");
}

pub(super) fn folder_permissions(
    p: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    record: &str,
    thread: Option<&str>,
    directory: &str,
    scope: &str,
    settings: bool,
) {
    let current = match scope {
        "bypass" => {
            "Commands can also read visible sibling folders. Writes stay in this project. Network disabled."
        }
        "unrestricted" => "Unrestricted commands have full access to your computer and network.",
        _ => {
            "Commands use only the chosen folder, system tools and private temporary storage. Network disabled."
        }
    };
    parts::note(w, parent, current);
    parts::note(
        w,
        parent,
        "Exceptions take effect immediately until you change the folder or restart the Cell.",
    );
    let note = if settings { p.settings.note } else { p.status };
    let change = |w: &mut World, level: &str, label: &str| {
        let row = parts::buttons(w, parent);
        let panel = p.clone();
        let fields = json!({"record":record,"thread":thread,"directory":directory,"scope":level,"confirmed":level != "folder"});
        let send = move |w: &mut World| {
            ask(
                &panel,
                w,
                "ProjectAccess",
                fields.clone(),
                move |w, reply| {
                    said(w, note, &reply, "Folder permissions updated.");
                },
            );
        };
        let button = if level == "folder" {
            parts::action(w, row, label, send)
        } else {
            parts::confirm(w, row, label, send)
        };
        guard(w, button);
    };
    if matches!(scope, "bypass" | "unrestricted") {
        change(w, "folder", "Restrict to folder");
    }
    if scope != "bypass" {
        change(w, "bypass", "Read sibling folders");
        parts::note(
            w,
            parent,
            "Read visible folders under the same private parent. Shared and system roots are excluded. No outside writes or network.",
        );
    }
    if scope != "unrestricted" {
        change(w, "unrestricted", "Unrestricted access");
        look::paragraph(
            w,
            parent,
            look::BODY,
            look::WARNING,
            "Danger. Commands can read credentials, change or delete any file you can access and send data over the network.",
        );
    }
}

pub(super) fn poll(p: &Rc<Panel>, w: &mut World) {
    let panel = p.clone();
    w.effect(move |w| {
        let login = w.get(panel.settings.login);
        w.get(panel.settings.polls);
        let Some(pending) = login else { return };
        let p = panel.clone();
        let timer = w.after(3_000_000_000, move |w| {
            let st = &p.settings;
            if !w.rt.signal_alive(st.login.id)
                || w.peek(st.login).flatten().as_ref() != Some(&pending)
            {
                return;
            }
            let (login, polls, note) = (st.login, st.polls, st.note);
            let panel = p.clone();
            ask(
                &p,
                w,
                "BrowserPoll",
                json!({"record":pending.record,"attempt":pending.attempt}),
                move |w, reply| {
                    if w.peek(login).flatten() != Some(pending) {
                        return;
                    }
                    match &reply {
                        Ok(s) if s.visible["login_pending"] == true => {
                            let n = w.peek(polls).unwrap_or_default();
                            w.set(polls, n.wrapping_add(1));
                            return;
                        }
                        Ok(_) => {
                            w.set(login, None);
                            said(w, note, &reply, "Signed in.");
                            refresh(&panel, w);
                            if w.peek(panel.page) == Some(Page::Settings(Section::Providers)) {
                                connected(&panel, w);
                            }
                        }
                        Err(_) => {
                            w.set(login, None);
                            said(w, note, &reply, "");
                            refresh(&panel, w);
                        }
                    }
                },
            );
        });
        w.on_cleanup(move |w| w.cancel_timer(timer));
    });
}

fn connected(p: &Rc<Panel>, w: &mut World) {
    p.settings.for_fiote.replace(None);
    w.set(p.settings.providers, Providers::List);
    if let Some(page) = p.settings.back.take() {
        p.open_page(w, page);
    }
}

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
