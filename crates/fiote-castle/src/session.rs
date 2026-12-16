//! A Fiote dashboard lives with its placement. Only mounted panels observe their Cell.
mod agent;
pub mod assistant;
mod connections;
mod directories;
mod management;
mod questions;
mod usage;
pub mod voice;

use crate::character;
use lince_content::{
    reactive::{RtExt, Signal},
    rows::{NodeIdx, NodeKind, Role, Semantics},
    runs::RunState,
    style::{LayoutStyle, Sizing, Visual},
    vocab::ItemId,
    world::{Builder, World},
};
use lince_controls::look;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    sync::Arc,
};

/// A private sign-in URL goes directly to the browser on the user's click.
pub struct Browser(pub Rc<dyn Fn(&mut World, &str, Signal<Arc<str>>)>);
/// The Program resolves both uids inside the dashboard's Cell.
pub type ConversationTab = Rc<dyn Fn(&mut World, String)>;
pub type ConversationCatalog = Rc<dyn Fn(&mut World) -> Vec<(String, String, String, bool)>>;
pub type ConversationView =
    dyn Fn(&mut World, NodeIdx, ItemId, &str, &str, ConversationTab, ConversationCatalog);
pub struct Conversations(pub Rc<ConversationView>);
pub const PREFIX: &str = "fiote.session ";
pub const WATCH: &str = "fiote.watch ";
#[derive(serde::Deserialize, serde::Serialize)]
pub struct Watch {
    pub record: String,
    pub thread: String,
    pub full: bool,
}
pub const SPEECH: &str = "fiote.speech ";
#[derive(Clone, PartialEq)]
pub struct Status {
    pub visible: Value,
    /// A thread's MCP token is available only through its Copy control, never as a visual label.
    pub tokens: BTreeMap<String, Arc<str>>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Conversations,
    Manage,
    Agent,
    Connections,
    Questions,
    Assistant,
}
impl Page {
    fn name(self) -> &'static str {
        match self {
            Self::Conversations => "Conversations",
            Self::Manage => "Manage Fiote",
            Self::Agent => "Agent",
            Self::Connections => "Connections",
            Self::Questions => "Questions",
            Self::Assistant => "Assistant",
        }
    }
}

#[derive(Default)]
struct Edit {
    text: String,
    initial: String,
    secret: bool,
    live: Option<NodeIdx>,
}
pub struct Panel {
    item: ItemId,
    view: String,
    entry: assistant::Entry,
    entry_changed: Signal<()>,
    entry_note: Signal<Arc<str>>,
    voice: RefCell<voice::State>,
    jobs: voice::Jobs,
    voice_changed: Signal<()>,
    voice_status: Signal<Arc<str>>,
    recipient: RefCell<Option<String>>,
    record: RefCell<String>,
    thread: RefCell<String>,
    page: Signal<Page>,
    redraw: Signal<()>,
    status: Signal<Arc<str>>,
    data: RefCell<Option<Arc<Status>>>,
    drafts: RefCell<BTreeMap<String, Edit>>,
    directory_pick: RefCell<Option<(String, String, String)>>,
    directory_grants: RefCell<BTreeMap<(String, String), String>>,
    busy: Cell<bool>,
    inspecting: Cell<bool>,
    confirmed: RefCell<Option<String>>,
    connection: RefCell<Option<Value>>,
    roster_page: Cell<usize>,
    /// The Manage view's open accordions, by name (the old `ExpandedSections`).
    sections: RefCell<BTreeMap<&'static str, bool>>,
    target_changed: Signal<()>,
    conversation: Signal<()>,
    live: Cell<u64>,
    /// The subscription to the managed Fiote's Record that its Name and System prompt edit.
    profile_sub: Cell<Option<lince_content::bus::SubId>>,
}

/// A roster row's second line: the old 12 px detail.
const DETAIL: f32 = 12.0;

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
fn array(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn caption(w: &mut World, body: NodeIdx, s: &str) {
    if !s.is_empty() {
        look::paragraph(w, body, look::SMALL, look::MUTED, s);
    }
}
fn operator_group(w: &mut World, parent: NodeIdx) -> NodeIdx {
    let body = look::stack(w, parent);
    w.part_key(body, "geist-authority");
    body
}
fn named(name: &str, fields: Value) -> Value {
    if fields.is_null() {
        Value::String(name.into())
    } else {
        json!({(name):fields})
    }
}

impl Panel {
    pub fn new(w: &mut World, item: ItemId, record: &str, thread: &str, view: &str) -> Rc<Self> {
        Rc::new(Self {
            item,
            view: view.into(),
            entry: Default::default(),
            entry_changed: w.signal(()),
            entry_note: w.signal("".into()),
            voice: Default::default(),
            jobs: Default::default(),
            voice_changed: w.signal(()),
            voice_status: w.signal("".into()),
            recipient: Default::default(),
            record: RefCell::new(record.into()),
            thread: RefCell::new(thread.into()),
            page: w.signal(Page::Conversations),
            redraw: w.signal(()),
            status: w.signal("".into()),
            data: Default::default(),
            drafts: Default::default(),
            directory_pick: Default::default(),
            directory_grants: Default::default(),
            busy: Cell::new(false),
            inspecting: Cell::new(false),
            confirmed: Default::default(),
            connection: Default::default(),
            roster_page: Cell::new(0),
            sections: Default::default(),
            target_changed: w.signal(()),
            conversation: w.signal(()),
            live: Cell::new(0),
            profile_sub: Cell::new(None),
        })
    }
    pub fn view_id(&self) -> &str {
        &self.view
    }
    pub fn target(&self) -> (String, String) {
        (self.record.borrow().clone(), self.thread.borrow().clone())
    }
    fn fields(&self, mut extra: Value) -> Value {
        extra["record"] = self.record.borrow().clone().into();
        extra
    }
    fn button(
        self: &Rc<Self>,
        w: &mut World,
        row: NodeIdx,
        label: &str,
        act: impl Fn(&Rc<Self>, &mut World) + 'static,
    ) {
        let p = self.clone();
        look::button(w, row, label, move |w| act(&p, w));
    }
    fn operator_button(
        self: &Rc<Self>,
        w: &mut World,
        row: NodeIdx,
        label: &str,
        act: impl Fn(&Rc<Self>, &mut World) + 'static,
    ) {
        let p = self.clone();
        let button = look::button(w, row, label, move |w| act(&p, w));
        w.part_key(button, "geist-authority");
    }
    fn call(self: &Rc<Self>, w: &mut World, name: &str, fields: Value) {
        self.request(w, PREFIX, named(name, fields));
    }
    fn browser(self: &Rc<Self>, w: &mut World, body: NodeIdx, label: &str, url: &str) {
        let url = url.to_owned();
        if let Some(browser) = w.ext::<Browser>() {
            self.operator_button(w, body, label, move |p, w| (browser.0)(w, &url, p.status));
        }
    }
    fn send_button(
        self: &Rc<Self>,
        w: &mut World,
        row: NodeIdx,
        label: &str,
        name: &'static str,
        fields: Value,
    ) {
        let protected = matches!(name, "AgentPermission" | "AgentAuthenticate" | "AgentCancelLogin"
            | "OpenTools" | "CloseTools" | "Configure" | "BrowserStart" | "BrowserPoll"
            | "BrowserCancel" | "RetryAssignment" | "Behavior")
            || name == "Connections" && fields["request"]["operation"] != "inspect";
        let send = move |p: &Rc<Self>, w: &mut World| p.call(w, name, fields.clone());
        if protected {
            self.operator_button(w, row, label, send);
        } else {
            self.button(w, row, label, send);
        }
    }
    fn confirm(
        self: &Rc<Self>,
        w: &mut World,
        row: NodeIdx,
        label: &str,
        name: &'static str,
        fields: Value,
    ) {
        let armed = self.confirmed.borrow().as_deref() == Some(label);
        let title = if armed {
            format!("Confirm {label}")
        } else {
            label.into()
        };
        let label = label.to_owned();
        self.operator_button(w, row, &title, move |p, w| {
            if armed {
                p.confirmed.take();
                p.call(w, name, fields.clone());
            } else {
                p.confirmed.replace(Some(label.clone()));
                w.notify(p.redraw.id);
            }
        });
    }
    fn inspect(self: &Rc<Self>, w: &mut World) {
        if !w.operation_allowed("inspect a Fiote") {
            return;
        }
        self.inspecting.set(true);
        let (record, thread) = self.target();
        if !thread.is_empty() {
            self.call(w, "InspectThread", json!({"thread":thread}));
        } else if record.is_empty() {
            self.call(w, "Directory", Value::Null);
        } else {
            self.call(w, "InspectDashboard", json!({"record":record}));
        }
    }
    fn request(self: &Rc<Self>, w: &mut World, prefix: &'static str, request: Value) {
        if self.busy.get() {
            return;
        }
        let target = self.target();
        let spec = format!("{prefix}{request}");
        if spec.len() > 524288 {
            w.set(self.status, "This Fiote request exceeds 512 KiB".into());
            return;
        }
        let id = w.run(Some(self.item), None, &spec);
        self.busy.set(true);
        w.set(self.status, "Waiting for Fiote…".into());
        let p = self.clone();
        w.on_run_end(id, move |w, state| {
            p.busy.set(false);
            w.forget_run(id);
            if !w.rt.signal_alive(p.status.id) {
                return;
            }
            if p.target() != target {
                p.inspect(w);
                return;
            }
            match state {
                RunState::Done(Some(reply)) if reply.get::<Arc<Status>>().is_some() => {
                    let Some(reply) = reply.get::<Arc<Status>>() else {
                        return;
                    };
                    let selected = text(&reply.visible, "record");
                    if !selected.is_empty() && *p.record.borrow() != selected {
                        p.record.replace(selected.into());
                        w.notify(p.target_changed.id);
                    }
                    p.accept(w, reply.clone());
                    w.set(p.status, "".into());
                }
                RunState::Failed(e) => w.set(p.status, e.clone()),
                _ => w.set(p.status, "Fiote request stopped".into()),
            }
        });
    }
    fn accept(self: &Rc<Self>, w: &mut World, snapshot: Arc<Status>) {
        let visible_change = self.data.borrow().as_ref().is_none_or(|old| {
            if old == &snapshot {
                return false;
            }
            if w.peek(self.page) == Some(Page::Questions) {
                return old.visible["questions"] != snapshot.visible["questions"];
            }
            true
        });
        let record = text(&snapshot.visible, "record");
        if self.inspecting.get() && !record.is_empty() && record == *self.record.borrow() {
            self.inspecting.set(false);
            w.report_operation(self.item, "inspect a Fiote");
        }
        self.spoken(
            w,
            &snapshot.visible["assistant_request"],
            text(&snapshot.visible, "assistant_reply"),
        );
        self.data.replace(Some(snapshot));
        if visible_change {
            w.notify(self.redraw.id);
        }
    }
    pub fn open_account(&self, w: &mut World) {
        w.set(self.page, Page::Connections);
    }

    /// The chooser reacts to a connected session's advertised commands for this thread only.
    pub fn commands(&self, w: &mut World) -> Vec<(String, String, String, String)> {
        w.get(self.redraw);
        let data = self.data.borrow();
        let Some(data) = data.as_ref() else {
            return vec![];
        };
        let s = &data.visible;
        let session = &s["agent_session"];
        if session["connected"] != true || text(session, "thread") != *self.thread.borrow() {
            return vec![];
        }
        let uid = text(s, "record");
        let title = array(&s["fiotes"])
            .iter()
            .find(|f| text(f, "record") == uid)
            .map_or(uid, |f| text(f, "title"));
        array(&session["state"]["commands"])
            .iter()
            .filter_map(|command| {
                let name = text(command, "name");
                if name.is_empty()
                    || name.len() > 128
                    || !name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-.:".contains(&b))
                {
                    return None;
                }
                let hint = text(&command["input"], "hint");
                let description = [text(command, "description"), hint]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                Some((
                    name.into(),
                    format!("Agent · {title}"),
                    description,
                    format!("/agent:{name}"),
                ))
            })
            .collect()
    }
    pub fn thread_controls(self: &Rc<Self>, w: &mut World, body: NodeIdx) {
        let note = self.status;
        look::status(w, body, "Fiote conversation status", move |w| w.get(note));
        let p = self.clone();
        w.effect(move |w| {
            w.get(p.redraw);
            let data = p.data.borrow().clone();
            let Some(data) = data else { return };
            let thread = p.thread.borrow().clone();
            usage::details(&p, w, body, &data.visible, &thread);
            if data.visible["agent"].is_null() {
                caption(
                    w,
                    body,
                    "Direct-model settings are available in Fiote setup.",
                );
            } else {
                agent::session(&p, w, body, &data.visible);
            }
            for (label, cmd) in [
                ("Open conversation tools", "OpenTools"),
                ("Close conversation tools", "CloseTools"),
            ] {
                p.send_button(w, body, label, cmd, p.fields(json!({"thread":thread})));
            }
            if let Some(connection) = array(&data.visible["tool_connections"])
                .iter()
                .find(|c| text(c, "thread") == thread)
            {
                caption(w, body, text(connection, "url"));
                if let Some(token) = data.tokens.get(&thread) {
                    let token = token.clone();
                    let url=text(connection,"url").to_owned();
                    let secret=token.clone();
                    p.operator_button(w,body,"Copy MCP connection",move|_,w|{
                        let config=json!({"type":"http","name":"lince","url":url,"headers":[{"name":"Authorization","value":format!("Bearer {secret}")}]});
                        w.copy_text(&config.to_string());
                    });
                    p.operator_button(w, body, "Copy private tool token", move |_, w| {
                        w.copy_text(&token)
                    });
                }
            }
        });
        questions::mount(self, w, body);
    }

    pub fn watch(self: &Rc<Self>, w: &mut World) {
        directories::listen(self, w);
        let panel = self.clone();
        w.effect(move |w| {
            let page = w.get(panel.page);
            w.get(panel.target_changed);
            let (record, thread) = panel.target();
            let query = Watch {
                record,
                thread,
                full: !matches!(page, Page::Conversations),
            };
            let Ok(query) = serde_json::to_string(&query) else {
                return;
            };
            let id = w.run(Some(panel.item), None, &format!("{WATCH}{query}"));
            let p = panel.clone();
            w.effect(move |w| {
                let state = w.run_state(id);
                w.untrack(|w| match state {
                    Some(RunState::Running(progress)) if !p.busy.get() => {
                        if let Some(status) = progress
                            .partial
                            .as_ref()
                            .and_then(|r| r.get::<Arc<Status>>())
                        {
                            p.accept(w, status.clone());
                        }
                    }
                    Some(RunState::Failed(e)) => w.set(p.status, e),
                    _ => (),
                });
            });
            w.on_cleanup(move |w| w.forget_run(id));
        });
    }

    /// Unsubmitted text survives a status change and page navigation. Passwords never enter
    /// the placement's settings or accessibility tree.
    fn input(
        self: &Rc<Self>,
        w: &mut World,
        body: NodeIdx,
        key: &str,
        label: &str,
        initial: &str,
        secret: bool,
        max: usize,
    ) -> NodeIdx {
        let mut edits = self.drafts.borrow_mut();
        let edit = edits.entry(key.to_owned()).or_default();
        if edit.text == edit.initial || edit.secret != secret {
            edit.text = initial.into();
        }
        edit.initial = initial.into();
        edit.secret = secret;
        look::label(w, body, look::SMALL, look::MUTED, label);
        let layout = LayoutStyle::default().w(Sizing::Fill(1.));
        let layout = if directories::is_field(key) {
            layout.h(Sizing::Fixed(76.))
        } else {
            layout
        };
        let n = look::input(w, body, layout, label, &edit.text, max);
        if directories::is_field(key)
            && let Some(field) = w.fields.get_mut(&n)
        {
            field.field.multiline = true;
        }
        if secret {
            if let Some(field) = w.fields.get_mut(&n) {
                field.field.secret = true;
            }
            w.semantics(
                n,
                Semantics {
                    role: Role::TextInput,
                    name: Some(label.into()),
                    secret: true,
                    ..Default::default()
                },
            );
        }
        edit.live = Some(n);
        let p = self.clone();
        let key = key.to_owned();
        w.on_cleanup(move |w| {
            if let Some(field) = p.drafts.borrow_mut().get_mut(&key)
                && field.live == Some(n)
            {
                if let Some(s) = w.field_text(n) {
                    field.text = s.into();
                }
                field.live = None;
            }
        });
        n
    }
    fn value(&self, w: &World, key: &str) -> String {
        self.drafts
            .borrow()
            .get(key)
            .map(|d| {
                d.live
                    .and_then(|n| w.field_text(n))
                    .unwrap_or(&d.text)
                    .to_owned()
            })
            .unwrap_or_default()
    }
    fn conversation_button(
        self: &Rc<Self>,
        w: &mut World,
        body: NodeIdx,
        label: &str,
        record: &str,
        thread: &str,
    ) {
        if record.is_empty() || thread.is_empty() {
            return;
        }
        let (record, thread) = (record.to_owned(), thread.to_owned());
        self.button(w, body, label, move |p, w| {
            if *p.record.borrow() != record {
                p.choose(w, &record);
            }
            p.thread.replace(thread.clone());
            w.notify(p.conversation.id);
            w.notify(p.target_changed.id);
            w.set(p.page, Page::Conversations);
        });
    }
    fn choose(self: &Rc<Self>, w: &mut World, record: &str) {
        if self.busy.get() || !w.operation_allowed("inspect a Fiote") {
            return;
        }
        self.inspecting.set(true);
        self.drafts.borrow_mut().clear();
        self.directory_pick.take();
        self.directory_grants.borrow_mut().clear();
        self.connection.take();
        self.thread.borrow_mut().clear();
        self.record.replace(record.into());
        w.notify(self.conversation.id);
        self.confirmed.take();
        self.data.take();
        w.notify(self.redraw.id);
        w.notify(self.target_changed.id);
    }
    pub fn builder(self: &Rc<Self>) -> Builder {
        let p = self.clone();
        Rc::new(move |w, _, root| {
            let outer = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fill(1.))
                    .pad(12.)
                    .gap(6.)
                    .clip(),
                look::sand_visual(),
            );
            let header = w.node(
                outer,
                NodeKind::Box,
                LayoutStyle::wrap().w(Sizing::Fill(1.)).gaps(6., 4.).align(
                    lince_content::style::Align::Start,
                    lince_content::style::Align::Centre,
                ),
                Visual::NONE,
            );
            look::heading(w, header, "Fiotes");
            let (page, toggle) = (p.page, p.page);
            let manage = look::bound_button(
                w,
                header,
                "Manage Fiote",
                move |w| {
                    if w.get(page) == Page::Conversations {
                        "Manage Fiote".into()
                    } else {
                        "Back to conversations".into()
                    }
                },
                move |w| {
                    let now = w.peek(toggle).unwrap_or(Page::Conversations);
                    w.set(
                        toggle,
                        if now == Page::Conversations {
                            Page::Manage
                        } else {
                            Page::Conversations
                        },
                    );
                },
            );
            w.effect(move |w| {
                let current = w.get(page);
                let open = current != Page::Conversations;
                w.untrack(|w| {
                    // Closing the Assistant cancels capture and discards
                    // wake examples. Ordinary navigation stays available.
                    if current == Page::Assistant {
                        w.part_key(manage, "geist-authority");
                    } else {
                        w.rows.part_keys.remove(&manage);
                    }
                    let name: Arc<str> = if open {
                        "Back to conversations".into()
                    } else {
                        "Manage Fiote".into()
                    };
                    w.semantics(
                        manage,
                        Semantics {
                            role: Role::Button,
                            name: Some(name),
                            expanded: Some(open),
                            ..Default::default()
                        },
                    );
                });
            });
            let status = p.status;
            let line = w.bound_label(
                outer,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::text(look::BODY, look::INK),
                move |w| w.get(status),
            );
            w.semantics(
                line,
                Semantics {
                    role: Role::Label,
                    name: Some("Fiote status".into()),
                    live: Some(lince_content::rows::Live::Polite),
                    ..Default::default()
                },
            );
            let split = w.node(
                outer,
                NodeKind::Box,
                LayoutStyle::row()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fill(1.))
                    .gap(12.),
                Visual::NONE,
            );
            let roster = w.node(
                split,
                NodeKind::Scroll,
                LayoutStyle {
                    padding: [0., 0., 8., 0.],
                    ..LayoutStyle::column()
                        .w(Sizing::Fill(27.))
                        .h(Sizing::Fill(1.))
                        .max_w(240.)
                        .gap(5.)
                        .scroll_y()
                },
                Visual::NONE,
            );
            let rule = w.node(
                split,
                NodeKind::Box,
                LayoutStyle::default()
                    .w(Sizing::Fixed(look::LINE))
                    .h(Sizing::Fill(1.)),
                Visual {
                    fill: look::ACCENT,
                    ..Visual::NONE
                },
            );
            let body = w.node(
                split,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(73.))
                    .h(Sizing::Fill(1.))
                    .gap(6.)
                    .scroll_y(),
                Visual::NONE,
            );
            let settings = w.node(
                outer,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fixed(0.))
                    .gap(6.)
                    .scroll_y()
                    .clip(),
                Visual::NONE,
            );
            w.effect(move |w| {
                let managing = w.get(page) != Page::Conversations;
                w.untrack(|w| {
                    let gone = LayoutStyle::default().fixed(0., 0.).clip();
                    w.set_layout(
                        split,
                        if managing {
                            gone
                        } else {
                            LayoutStyle::row()
                                .w(Sizing::Fill(1.))
                                .h(Sizing::Fill(1.))
                                .gap(12.)
                        },
                    );
                    w.set_layout(
                        settings,
                        if managing {
                            LayoutStyle::column()
                                .w(Sizing::Fill(1.))
                                .h(Sizing::Fill(1.))
                                .gap(6.)
                                .scroll_y()
                        } else {
                            LayoutStyle::column()
                                .w(Sizing::Fill(1.))
                                .h(Sizing::Fixed(0.))
                                .clip()
                        },
                    );
                    let _ = rule;
                });
            });
            let top = look::stack(w, settings);
            let show_credits = w.signal(false);
            let panel = p.clone();
            w.effect(move |w| {
                if w.get(page) == Page::Conversations {
                    return;
                }
                let p = panel.clone();
                w.untrack(|w| {
                    let tabs = look::wrap_row(w, top);
                    if w.peek(page) == Some(Page::Assistant) {
                        w.part_key(tabs, "geist-authority");
                    }
                    for page in [
                        Page::Manage,
                        Page::Agent,
                        Page::Connections,
                        Page::Questions,
                        Page::Assistant,
                    ] {
                        let signal = p.page;
                        look::button(w, tabs, page.name(), move |w| w.set(signal, page));
                    }
                    let extras = look::wrap_row(w, top);
                    p.button(w, extras, "Refresh", |p, w| p.inspect(w));
                    look::button(w, extras, "Fiote licenses and credits", move |w| {
                        let on = w.peek(show_credits).unwrap_or(false);
                        w.set(show_credits, !on);
                    });
                });
            });
            let credits = look::stack(w, settings);
            w.effect(move |w| {
                if w.get(show_credits) {
                    for &(name, author, notice) in crate::credits::ENTRIES {
                        let open = w.signal(false);
                        look::button(w, credits, &format!("{name} · {author}"), move |w| {
                            let on = w.peek(open).unwrap_or(false);
                            w.set(open, !on);
                        });
                        w.effect(move |w| {
                            if w.get(open) {
                                caption(w, credits, notice);
                            }
                        });
                    }
                }
            });
            let pages = look::stack(w, settings);
            let panel = p.clone();
            w.effect(move |w| {
                let page = w.get(panel.page);
                w.get(panel.redraw);
                w.untrack(|w| {
                    let snapshot = panel.data.borrow().clone();
                    if let Some(s) = snapshot {
                        match page {
                            Page::Conversations => panel.dashboard(w, roster, body, &s.visible),
                            Page::Manage => management::show(&panel, w, pages, &s),
                            Page::Agent => agent::show(&panel, w, pages, &s.visible),
                            Page::Connections => connections::show(&panel, w, pages, &s.visible),
                            Page::Questions | Page::Assistant => (),
                        }
                    }
                });
            });
            let panel = p.clone();
            w.effect(move |w| {
                if w.get(panel.page) != Page::Agent {
                    return;
                }
                let terminal = panel.clone();
                let login = w.memo(move |w| {
                    w.get(terminal.redraw);
                    let status = terminal.data.borrow();
                    let s = &status.as_ref()?.visible;
                    let id = s["agent_info"]["terminalLogin"].as_str()?;
                    Some((text(s, "record").to_owned(), id.to_owned()))
                });
                w.effect(move |w| {
                    if let Some((record, id)) = w.read(login) {
                        if let Some(terminal) = w.ext::<lince_component_hosts::FioteLoginTerminal>()
                        {
                            let login = operator_group(w, pages);
                            (terminal.0)(w, login, &record, &id);
                        } else {
                            caption(w, pages, "Private agent login terminal unavailable");
                        }
                    }
                });
            });
            let generation = p.live.get().wrapping_add(1);
            p.live.set(generation);
            let closed = p.clone();
            w.on_cleanup(move |_| {
                closed.live.set(closed.live.get().wrapping_add(1));
            });
            let panel = p.clone();
            w.effect(move |w| {
                let page = w.get(panel.page);
                if page == Page::Questions {
                    questions::mount(&panel, w, pages);
                }
                if page == Page::Assistant {
                    let private = operator_group(w, pages);
                    assistant::mount(&panel, w, private);
                    voice::mount(&panel, w, private);
                }
            });
            let panel = p.clone();
            w.effect(move |w| {
                let page = w.get(panel.page);
                w.get(panel.conversation);
                if page != Page::Conversations {
                    return;
                }
                let Some(view) = w.ext::<Conversations>() else {
                    return;
                };
                let (record, thread) = panel.target();
                if record.is_empty() {
                    return;
                }
                let p = panel.clone();
                let changed = Rc::new(move |w: &mut World, thread: String| {
                    if *p.thread.borrow() != thread {
                        p.thread.replace(thread);
                        w.notify(p.target_changed.id);
                    }
                });
                let source = panel.clone();
                let catalog = Rc::new(move |w: &mut World| {
                    w.get(source.redraw);
                    let data = source.data.borrow();
                    let Some(s) = data.as_ref().map(|s| &s.visible) else {
                        return Vec::new();
                    };
                    let running = array(&s["running"]);
                    let mut out: Vec<_> = array(&s["tasks"])
                        .iter()
                        .map(|t| {
                            let id = text(t, "thread");
                            (
                                id.to_owned(),
                                text(t, "task").to_owned(),
                                text(t, "title").to_owned(),
                                running.iter().any(|r| r.as_str() == Some(id)),
                            )
                        })
                        .collect();
                    for id in running.iter().filter_map(Value::as_str) {
                        if !out.iter().any(|(thread, ..)| thread == id) {
                            out.push((id.into(), String::new(), String::new(), true));
                        }
                    }
                    out.sort_by(|a, b| b.3.cmp(&a.3).then_with(|| b.0.cmp(&a.0)));
                    out
                });
                (view.0)(w, body, panel.item, &record, &thread, changed, catalog);
            });
            p.watch(w);
        })
    }

    /// The conversations: each Fiote of the roster a button (its name, and under it how it
    /// stands and its model; the chosen one in the accent), and beside them the conversation.
    fn dashboard(self: &Rc<Self>, w: &mut World, list: NodeIdx, body: NodeIdx, s: &Value) {
        let roster = array(&s["fiotes"]);
        const SIZE: usize = 20;
        let page = self
            .roster_page
            .get()
            .min(roster.len().saturating_sub(1) / SIZE);
        for f in roster.iter().skip(page * SIZE).take(SIZE) {
            let id = text(f, "record").to_owned();
            let title = text(f, "title");
            let state = &f["dashboard"];
            let selected = *self.record.borrow() == id;
            let status = if state.is_object() {
                if state["working"].as_bool() == Some(true) {
                    "Working"
                } else if state["ready"].as_bool() == Some(true) {
                    "Idle"
                } else {
                    "Needs setup"
                }
            } else if selected {
                if !array(&s["running"]).is_empty() {
                    "Working"
                } else if s["settings"]["enabled"].as_bool() == Some(false)
                    || s["requires_credential"].as_bool() == Some(true)
                        && s["has_key"].as_bool() != Some(true)
                {
                    "Needs setup"
                } else {
                    "Idle"
                }
            } else {
                ""
            };
            let model = state["model"]
                .as_str()
                .or_else(|| selected.then(|| text(&s["settings"], "model")))
                .filter(|m| !m.is_empty());
            let detail = match model {
                Some(model) if !status.is_empty() => format!("{status} · {model}"),
                Some(model) => model.to_owned(),
                None => status.to_owned(),
            };
            let panel = self.clone();
            let visual = Visual {
                fill: if selected { look::ACCENT } else { 0 },
                ..look::button_visual()
            };
            let node = w.node(
                list,
                NodeKind::Box,
                look::button_layout().w(Sizing::Fill(1.)),
                visual,
            );
            w.label(
                node,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::text(look::BODY, look::INK),
                title,
            );
            if !detail.is_empty() {
                w.label(
                    node,
                    LayoutStyle::default().w(Sizing::Fill(1.)),
                    look::text(DETAIL, look::INK),
                    &detail,
                );
            }
            look::make_button(w, node, Some(title.into()), move |w| panel.choose(w, &id));
            w.semantics(
                node,
                Semantics {
                    role: Role::Button,
                    name: Some(title.into()),
                    value: (!detail.is_empty()).then(|| detail.into()),
                    selected: Some(selected),
                    ..Default::default()
                },
            );
        }
        let row = look::wrap_row(w, list);
        for (label, index) in [
            ("Previous", page.checked_sub(1)),
            (
                "Next",
                ((page + 1) * SIZE < roster.len()).then_some(page + 1),
            ),
        ] {
            if let Some(index) = index {
                self.button(w, row, label, move |p, w| {
                    p.roster_page.set(index);
                    w.notify(p.redraw.id);
                });
            }
        }
        if !self.record.borrow().is_empty() {
            character::bubble(w, body, |w, bubble| {
                caption(w, bubble, text(s, "assistant_reply"));
                let current = self.record.borrow().clone();
                look::label(w, bubble, look::SMALL, look::INK, &current);
            });
            self.send_button(
                w,
                body,
                "Prepare conversation",
                "Prepare",
                self.fields(json!({})),
            );
        }
    }
}
