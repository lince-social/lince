//! Settings: the pages beside the Fiote sidebar (Fiote.md "Pages"). The frame draws the sidebar
//! and the way back to the thread; [`show`] draws the page of one section. Every page asks the
//! Cell for what it shows with requests of its own, so a status that arrives never rebuilds a
//! page or a field being typed in: only the part that reads what changed is drawn again.
mod advanced;
mod fiote;
mod fiotes;
#[cfg(unix)]
mod mcp;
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

pub(super) const SECTIONS: [(Section, &str); 6 + cfg!(unix) as usize] = [
    (Section::Providers, "Providers"),
    (Section::Fiotes, "Fiotes"),
    (Section::Threads, "Threads"),
    (Section::Voice, "Voice"),
    (Section::Permissions, "Permissions"),
    #[cfg(unix)]
    (Section::Mcp, "MCP"),
    (Section::Advanced, "Advanced"),
];

/// What a list's Add is called where a page going back gives it the keyboard (no row's key).
const ADD: &str = "\u{0}Add";

/// Which Providers page is open.
#[derive(Clone, PartialEq)]
enum Providers {
    List,
    Connect,
    More,
    Program,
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
    /// Only the last operation on the current provider page owns its status.
    pub(super) provider_action: Cell<u64>,
    /// Enter and a click on Connect submit the same form.
    connecting: Cell<bool>,
    /// The Fiote whose page is open on Fiotes.
    open: Signal<Option<String>>,
    /// The last Accounts answer: accounts, providers and provider diagnostics.
    pub(super) accounts: Signal<Arc<Value>>,
    model_menu: Cell<bool>,
    refreshing_models: Cell<bool>,
    catalog_note: Signal<Arc<str>>,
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
    /// The frame's navigation while it is built: "←", then one button per section.
    nav: RefCell<Vec<NodeIdx>>,
    /// The open section's button takes the keyboard once the navigation is built.
    pending: Cell<bool>,
    /// The row (or Add) that takes the keyboard when its list is shown again: the one a page
    /// going back was opened from.
    want: RefCell<Option<String>>,
    /// The row of a list that Tab reaches: the one that last had the keyboard.
    stop: RefCell<String>,
    /// The Fiote Connect a provider was opened for, from its row or its page.
    for_fiote: RefCell<Option<String>>,
    /// The Fiote whose page opens with On staged: Turn on from its row in the list.
    turn_on: RefCell<Option<String>>,
    /// The Fiote whose page opens with its Model picker open: Choose from its row in the list.
    choose_model: RefCell<Option<String>>,
}

impl State {
    pub(super) fn new(w: &mut World) -> Self {
        Self {
            providers: w.signal(Providers::List),
            provider_action: Cell::new(0),
            connecting: Cell::new(false),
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
    /// User navigation leaves validation messages with the previous form.
    /// A successful save can still carry its confirmation back to the list.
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
        // Back to a thread (its "←", or Open thread on a Fiote's page): the caret goes back to
        // its message field, where it was before Settings (Fiote.md F1: the same thread, draft
        // and focus). Ctrl+F keeps the Search it asked for.
        let panel = p.clone();
        w.on_cleanup(move |w| {
            let now = w.peek(panel.page);
            if now == Some(Page::Conversation) && panel.refocus.get() != super::Refocus::Search {
                panel.focus_composer();
            }
            // Leaving Providers (for another section or out of Settings): it opens at its list
            // next time, and Connect's way back is forgotten.
            if section == Section::Providers && now != Some(Page::Settings(Section::Providers)) {
                root(&panel, w, Section::Providers);
            }
        });
        // A section's page starts with no row waiting for the keyboard.
        p.settings.want.take();
        match section {
            Section::Providers => providers::show(p, w, page),
            Section::Fiotes => fiotes::show(p, w, page),
            Section::Threads => threads::show(p, w, page),
            Section::Voice => {
                let body = parts::scroll(w, page);
                let top = parts::head(w, body);
                parts::title(w, top, "Voice");
                super::voice::mount(p, w, top, body);
            }
            Section::Permissions => permissions::show(p, w, page),
            #[cfg(unix)]
            Section::Mcp => mcp::show(p, w, page),
            Section::Advanced => advanced::show(p, w, page),
        }
        // The keyboard was in the Castle and went with what had it (Settings was opened from
        // the sidebar or a page that is gone): it goes to the open section.
        if w.focus.is_none() && w.stage_focus == Some(p.item) {
            to_nav(p, w, section);
        }
    });
}

/// The frame's navigation was built: "←", then the sections' buttons in [`SECTIONS`] order.
/// The open section's takes the keyboard when the page asked for it first, or when the
/// keyboard was in the Castle and went with the sidebar (Settings was opened from it).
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

/// Gives the keyboard to `section`'s button in the navigation, and from there to "←". In a
/// narrow Castle the navigation is a drawer: to the button that opens it.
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
        .position(|(s, _)| *s == section)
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

/// Escape on a Settings page (the Castle's own keys): a sub-page goes back, the keyboard on the
/// row or Add that opened it; a section's page gives the keyboard to its section in the
/// navigation, and from there to "←".
pub(super) fn escape(p: &Rc<Panel>, w: &mut World, section: Section) -> bool {
    let st = &p.settings;
    match section {
        Section::Providers => {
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
    p.settings.for_fiote.replace(None);
    open_connect(p, w);
}

/// A failed reply may have used a per-thread override. A removed account
/// leaves the list open so the person never signs into the wrong service.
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

/// Opens Connect a provider for Fiote `record`: what it connects goes to that Fiote, which it
/// turns on, and then the page it was opened from shows again.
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

/// The Fiote that provider actions are for: the one Connect was opened for, else the one in
/// use, else the one the Cell names first (a fresh Cell has Lince Fiote).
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
            [named, first].into_iter().find(|r| !r.is_empty()).map(str::to_owned)
        })
        .unwrap_or_default()
}

/// Returns `section` to its first page: Providers to its list, with Connect's way back
/// forgotten; Fiotes to its list, asking first when a Fiote's page has unsaved changes. The
/// sidebar calls it when the person selects a section.
pub(super) fn root(p: &Rc<Panel>, w: &mut World, section: Section) {
    match section {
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

/// What an account is called: its provider's name, in plain words.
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

/// A service's name as people write it: the Cell names some by their code ("BedrockApi").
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
    // A code name: its words apart, "Api" as "API".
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

/// An account action returns the current accounts, including who uses each
/// one. Keep the editor and thread pickers in sync without losing the list
/// of available providers or its diagnostics.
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

/// An installed agent or an external tools connection cannot supply a model catalog.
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

/// Model menus read the saved list immediately. Refresh only old catalogs
/// on open, and never start ACP programs or send an inference request.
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
                    // A slow or offline service must not delay results from another.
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
                    // Re-read once after all accounts finish rather than letting one late
                    // response replace another account's newer catalog.
                    refresh(&panel, w);
                }
            },
        );
    }
}

/// Asks for every account again.
pub(super) fn refresh(p: &Rc<Panel>, w: &mut World) {
    let (accounts, shared) = (p.settings.accounts, p.accounts);
    let panel = p.clone();
    let note = p.settings.note;
    ask(p, w, "Accounts", Value::Null, move |w, reply| match reply {
        Ok(s) => {
            // New thread and thread details read the frame's copy.
            // Replacing those rows during a search would destroy its anchor.
            if !panel.settings.model_menu.get() {
                w.set(shared, Rc::new(s.visible["accounts"].clone()));
            }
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
pub(super) fn poll(p: &Rc<Panel>, w: &mut World) {
    let panel = p.clone();
    w.effect(move |w| {
        let login = w.get(panel.settings.login);
        w.get(panel.settings.polls);
        let Some((record, url)) = login else { return };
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
                move |w, reply| {
                    // A cancelled attempt or an answer to an older poll must never
                    // clear a later sign-in, even if it uses the same Fiote.
                    if w.peek(login).flatten() != Some((record, url)) {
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

/// After connecting: back to the page Connect was opened from, or to the providers.
fn connected(p: &Rc<Panel>, w: &mut World) {
    p.settings.for_fiote.replace(None);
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
