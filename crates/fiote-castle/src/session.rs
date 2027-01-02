mod agent;
pub mod assistant;
mod conversation;
mod details;
mod directories;
mod faces;
pub mod iris;
mod meter;
mod new_thread;
mod participants;
mod questions;
mod quota;
mod settings;
mod sidebar;
mod status_bar;
mod strip;
mod usage;
pub mod voice;

use lince_component_hosts::ThreadHandle;
use lince_content::{
    bus::RecordId,
    reactive::{RtExt, Signal},
    rows::{NodeIdx, NodeKind, Role, Semantics},
    runs::RunState,
    style::{Align, LayoutStyle, Sizing, Visual},
    vocab::ItemId,
    world::{Builder, World},
};
use lince_controls::look;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::Arc,
};

pub struct MessageReferences(pub fn(&str) -> BTreeSet<String>);
pub struct Browser(pub Rc<dyn Fn(&mut World, &str, Signal<Arc<str>>)>);
pub type ForThread =
    dyn Fn(&mut World, NodeIdx, ItemId, &str, &str, Rc<dyn Fn(&mut World)>) -> Option<ThreadHandle>;
pub struct ThreadPage {
    pub show: Rc<ForThread>,
    pub record: Rc<dyn Fn(&mut World, ItemId, &str) -> Option<RecordId>>,
}
pub struct Place {
    pub record: String,
    pub thread: String,
    pub source: String,
    pub compact: bool,
}
#[derive(Clone)]
pub struct Companion {
    pub fiote: String,
    pub name: String,
    pub thread: String,
    pub source: String,
}
pub struct Manifest(pub Rc<dyn Fn(&mut World, ItemId, Companion)>);
pub struct Placing(pub Rc<dyn Fn(&mut World, ItemId, Place)>);
pub struct ReducedMotion(pub Rc<dyn Fn(&mut World) -> bool>);
pub struct WorkspaceRecords(pub Rc<dyn Fn(&mut World) -> Vec<String>>);
const WORKSPACE_MAX: usize = 10_000;
pub struct Pictures(pub Rc<dyn Fn(&mut World, &str) -> Option<lince_content::image::ImageKey>>);

pub const PREFIX: &str = "fiote.session ";
#[cfg(unix)]
pub const MCP: &str = "fiote.mcp ";
#[cfg(unix)]
pub struct McpReply {
    pub clients: Value,
    pub clipboard: Option<Arc<str>>,
}
pub const HISTORY: &str = "fiote.plan_history ";
pub const BRANCHES: &str = "fiote.branches ";
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Branches {
    pub fiote: String,
    pub thread: String,
    pub directory: String,
    pub current: String,
    pub switch: Option<String>,
}

pub const STREAM: &str = "fiote.stream ";
type Replies = Vec<(String, Arc<str>, Option<u64>, String)>;
pub type ReadReplies = Arc<dyn Fn() -> Replies + Send + Sync>;
pub const WATCH: &str = "fiote.watch ";
pub struct MissingTarget {
    pub record_missing: bool,
}
const MISSING_FIOTE: &str = "The previous Fiote is unavailable. Choose a Fiote to continue.";
const MISSING_THREAD: &str =
    "The previous thread is unavailable. Choose a thread or start a new one.";
pub const THREADS: &str = "fiote.threads ";
#[derive(serde::Deserialize, serde::Serialize)]
pub struct Watch {
    pub record: String,
    pub participant: String,
    pub thread: String,
    pub full: bool,
}
pub const SPEECH: &str = "fiote.speech ";
#[derive(Clone, PartialEq)]
pub struct Status {
    pub visible: Value,
    pub tokens: BTreeMap<String, Arc<str>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Section {
    General,
    Roles,
    Providers,
    Fiotes,
    Threads,
    Voice,
    Advanced,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Page {
    Conversation,
    NewThread,
    Details,
    Settings(Section),
}

#[derive(Clone, Default, PartialEq, serde::Serialize)]
struct Query {
    search: String,
    record: Option<String>,
    participant: Option<String>,
    protein: Option<String>,
    workspace: Option<Vec<String>>,
    open_work: bool,
    offset: usize,
    limit: usize,
}

#[derive(Clone, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
struct Person {
    id: String,
    organ: String,
    name: String,
    kind: String,
    initials: String,
    tint: u8,
    activity: String,
    replying: bool,
    picture: Option<String>,
    failure: Option<Failure>,
    waiting: Value,
}

impl Person {
    fn waited_for(&self) -> bool {
        self.activity == "waiting"
            || self.waiting == true
            || self.waiting.as_array().is_some_and(|m| !m.is_empty())
    }
}

#[derive(Clone, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
struct Failure {
    reason: String,
    repair: String,
}

impl Person {
    fn fiote(&self) -> bool {
        self.kind == "fiote"
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Lacks {
    off: bool,
    provider: bool,
    model: bool,
}

impl Lacks {
    fn of(s: &Value, id: &str, no_account: bool) -> Option<Lacks> {
        let f = array(&s["fiotes"])
            .iter()
            .find(|f| text(f, "record") == id)?;
        let d = &f["dashboard"];
        if d.is_null() || d["ready"] == true {
            return None;
        }
        let off = d["enabled"] == false;
        let model = !no_account && text(d, "model").is_empty();
        Some(Lacks {
            off,
            provider: no_account || (!off && !model),
            model,
        })
    }
    fn need(self) -> Option<&'static str> {
        if self.provider {
            Some("a provider")
        } else if self.model {
            Some("a model")
        } else {
            None
        }
    }
    fn state(self) -> String {
        match (self.off, self.need()) {
            (true, Some("a provider")) => "Off · Needs a provider".into(),
            (true, Some(_)) => "Off · Choose a model".into(),
            (true, None) => "Off".into(),
            (false, Some("a model")) => "Needs a model".into(),
            (false, _) => "Needs a provider".into(),
        }
    }
    fn repairs(
        self,
        p: &Rc<Panel>,
        w: &mut World,
        line: NodeIdx,
        id: &str,
        name: &str,
        main: bool,
    ) {
        let mut first = main;
        let mut add = |w: &mut World, label: &str, f: Rc<dyn Fn(&mut World)>| {
            let b = if first {
                main_button(w, line, label, move |w| f(w))
            } else {
                plain(w, line, label, move |w| f(w))
            };
            first = false;
            w.part_key(b, "geist-authority");
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    name: Some(format!("{label} for {name}").into()),
                    ..Default::default()
                },
            );
        };
        if self.provider {
            let (q, record) = (p.clone(), id.to_owned());
            add(
                w,
                "Connect a provider",
                Rc::new(move |w: &mut World| settings::connect_for(&q, w, &record)),
            );
            return;
        }
        let (q, record) = (p.clone(), id.to_owned());
        let page: Rc<dyn Fn(&mut World)> =
            Rc::new(move |w: &mut World| settings::open_fiote(&q, w, &record));
        if self.model {
            add(w, "Choose its model", page);
        } else if self.off {
            add(w, "Turn on", page);
        }
    }
}

#[derive(Clone, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
struct Row {
    organ: String,
    organ_name: String,
    actor: String,
    actor_name: String,
    thread: String,
    title: String,
    quantity: String,
    running: bool,
    source: Option<String>,
    source_title: String,
    task: Option<String>,
    last_activity: String,
    pinned: bool,
    unread: bool,
    participants: Vec<Person>,
    words: String,
    preview: String,
    parent_thread: Option<String>,
    talk: Option<(u8, u8)>,
}

fn urgency(activity: &str) -> u8 {
    match activity {
        "mentioned" => 0,
        "asked" => 1,
        "failed" => 2,
        "working" => 3,
        "writing" => 4,
        "waiting" => 5,
        "stopped" => 6,
        _ => 7,
    }
}
fn needs_you(activity: &str) -> bool {
    urgency(activity) <= 2
}

impl Row {
    fn said(&self) -> String {
        let failed = self
            .participants
            .iter()
            .filter(|p| p.activity == "failed")
            .find_map(|p| p.failure.as_ref().map(|f| (p, f.reason.trim())))
            .filter(|(_, reason)| !reason.is_empty());
        match failed {
            Some((p, reason)) if self.words == format!("{} couldn't answer", p.name) => {
                format!("{} couldn't answer. {reason}", p.name)
            }
            _ => self.words.clone(),
        }
    }
    fn talking(&self) -> Option<String> {
        let (used, limit) = self.talk?;
        let names: Vec<&str> = self
            .participants
            .iter()
            .filter(|p| p.fiote())
            .map(|p| p.name.as_str())
            .collect();
        let who = match names.as_slice() {
            [] => "Fiotes".to_owned(),
            [one] => (*one).to_owned(),
            [a, b] => format!("{a} and {b}"),
            [a, rest @ ..] => format!("{a} and {} others", rest.len()),
        };
        Some(format!("{who} are talking · {used} of {limit}"))
    }
    fn activity(&self) -> &str {
        self.participants
            .iter()
            .map(|p| p.activity.as_str())
            .min_by_key(|a| urgency(a))
            .unwrap_or("rest")
    }
}

#[derive(Clone, Default, PartialEq)]
struct Fresh {
    files: Vec<lince_component_hosts::ThreadFile>,
    title: String,
    text: String,
    source: Option<String>,
    missing_source: bool,
    to: Vec<String>,
    mentioned: BTreeSet<String>,
    automatic: bool,
    ready: bool,
    focused_fiote: String,
    folders: BTreeMap<String, String>,
    choices: BTreeMap<String, Value>,
    chat_only: BTreeSet<String>,
}

#[derive(Default)]
struct Edit {
    text: String,
    initial: String,
    secret: bool,
    live: Option<NodeIdx>,
}
pub struct Panel {
    studio: Rc<iris::Studio>,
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
    inspected_fiote: Signal<String>,
    blocked: Signal<Option<(String, String)>>,
    people_open: Signal<bool>,
    people_button: Cell<NodeIdx>,
    directory: Signal<Rc<Vec<Person>>>,
    record: RefCell<String>,
    thread: RefCell<String>,
    page: Signal<Page>,
    redraw: Signal<()>,
    status: Signal<Arc<str>>,
    data: RefCell<Option<Arc<Status>>>,
    data_thread: RefCell<String>,
    replies: Signal<Rc<Replies>>,
    drafts: RefCell<BTreeMap<String, Edit>>,
    directory_pick: RefCell<Option<(String, String, String)>>,
    directory_grants: RefCell<BTreeMap<(String, String), String>>,
    busy: Cell<bool>,
    missed_update: Cell<bool>,
    inspecting: Cell<bool>,
    target_changed: Signal<()>,
    conversation: Signal<()>,
    live: Cell<u64>,
    profile_sub: Cell<Option<lince_content::bus::SubId>>,
    source: RefCell<String>,
    origin: RefCell<String>,
    rows: Signal<Rc<Vec<Row>>>,
    total: Signal<usize>,
    proteins: Signal<Rc<Vec<(String, String)>>>,
    listed: Signal<bool>,
    pins: RefCell<BTreeMap<String, bool>>,
    collapsed_threads: Signal<BTreeSet<sidebar::GroupPath>>,
    query: Signal<Query>,
    defaults: Signal<Value>,
    accounts: Signal<Rc<Value>>,
    dashboards: Signal<Option<Arc<Status>>>,
    compact: Cell<bool>,
    drawer: Signal<bool>,
    before: Cell<Page>,
    section: Cell<Section>,
    fresh: RefCell<Fresh>,
    starting: Rc<Cell<bool>>,
    created: RefCell<Option<(Value, String, String)>>,
    generation: Signal<u64>,
    preferences: RefCell<Value>,
    overlay: Cell<Option<NodeIdx>>,
    first: RefCell<Option<(String, String, Vec<lince_component_hosts::ThreadFile>)>>,
    handle: RefCell<Option<ThreadHandle>>,
    moving: Cell<u32>,
    focus: Cell<bool>,
    marking: RefCell<String>,
    mentioned: Signal<Vec<String>>,
    access: RefCell<Option<Rc<dyn Fn(&mut World, NodeIdx)>>>,
    me: Signal<String>,
    cursor: Signal<String>,
    built: RefCell<BTreeMap<String, NodeIdx>>,
    want_row: RefCell<Option<String>>,
    search: Cell<NodeIdx>,
    message: Cell<NodeIdx>,
    title: RefCell<String>,
    drawer_button: Cell<NodeIdx>,
    refocus: Cell<Refocus>,
    general: lince_sync::organ::Nav,
    settings: settings::State,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Refocus {
    Nothing,
    Search,
    Menu,
    OpenMenu([f32; 2]),
}

const SIDEBAR: f32 = 240.0;
const NARROW: f32 = 680.0;
const SECONDARY: u32 = look::MUTED;
const SIDE: u32 = look::SURFACE;
const HOVER: u32 = look::HOVER;
const ROW_HOVER: u32 = look::HOVER;
const QUIET_EDGE: u32 = look::CONTROL_EDGE;
const POPOVER_EDGE: u32 = look::OPTION_HOVER;
const SIDE_EDGE: u32 = QUIET_EDGE;
const CONTROL: u32 = look::CONTROL_FILL;

fn follow_height(w: &mut World, node: NodeIdx, layout: LayoutStyle) {
    w.effect(move |w| {
        w.track_theme();
        w.set_layout(node, layout.min_h(settings::parts::value_height(w, node)));
    });
}

fn line_slot(w: &mut World, parent: NodeIdx, size: f32) -> NodeIdx {
    let layout = LayoutStyle::column().w(Sizing::Fill(1.)).clip();
    let slot = w.node(parent, NodeKind::Box, layout, Visual::NONE);
    let item = w.rows.item[slot as usize];
    w.effect(move |w| {
        w.track_theme();
        let height = size * w.theme_of(item).font() * look::LINE_HEIGHT;
        w.set_layout(slot, layout.h(Sizing::Fixed(height.ceil())));
    });
    slot
}
const CAPTION_W: f32 = 24.;
const FIELD_PAD: [f32; 4] = [10., 6., 10., 6.];
const fn field_look() -> Visual {
    look::CONTROL
}
fn popover_look() -> Visual {
    Visual {
        fill: look::POPOVER,
        border: look::LINE,
        border_colour: POPOVER_EDGE,
        radius: look::RADIUS,
        shadow: None,
    }
}
fn quiet_combo(w: &mut World, toggle: NodeIdx) {
    w.set_visual(toggle, field_look());
    follow_height(w, toggle, settings::parts::value_box(w, toggle));
}
fn holder(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle {
            dir: lince_content::style::Dir::Free,
            ..LayoutStyle::default().w(Sizing::Fill(1.))
        },
        Visual::NONE,
    )
}
fn placeholder(
    w: &mut World,
    holder: NodeIdx,
    field: NodeIdx,
    said: &str,
    style: lince_content::style::TextStyle,
    padding: [f32; 4],
) {
    let said: Arc<str> = said.into();
    let hint = w.bound_label(
        holder,
        LayoutStyle {
            padding,
            ..LayoutStyle::default().w(Sizing::Fill(1.)).clip()
        },
        lince_content::style::TextStyle {
            colour: settings::parts::PLACEHOLDER,
            ..style
        },
        move |w| {
            if w.field_value(field).is_none_or(|(t, _)| t.is_empty()) {
                said.clone()
            } else {
                Arc::from("")
            }
        },
    );
    w.set_visual(
        hint,
        Visual {
            border: look::EDGE,
            ..Visual::NONE
        },
    );
}
fn icon_plain(
    w: &mut World,
    parent: NodeIdx,
    icon: lince_controls::icon::Icon,
    name: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .fixed(30., 30.)
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    lince_controls::icon::glyph(w, b, icon, 17., look::MUTED);
    pressable(w, b, name, f);
    b
}
fn captioned(w: &mut World, parent: NodeIdx, caption: &str) -> NodeIdx {
    let line = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .gap(8.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    caption_left(w, line, caption);
    line
}
fn caption_left(w: &mut World, line: NodeIdx, caption: &str) {
    w.label(
        line,
        LayoutStyle {
            min: [CAPTION_W, 0.],
            ..LayoutStyle::default()
        },
        look::text(look::SMALL, SECONDARY),
        caption,
    );
}
fn picker_marker(w: &mut World, line: NodeIdx) {
    lince_controls::icon::chevron(w, line, true, SECONDARY);
}
fn open_full(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .fixed(30., 30.)
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    let window = w.node(
        b,
        NodeKind::Box,
        LayoutStyle::column().fixed(16., 14.),
        Visual {
            fill: 0,
            border: 1.5,
            border_colour: look::INK,
            radius: 2.,
            shadow: None,
        },
    );
    w.node(
        window,
        NodeKind::Box,
        LayoutStyle::default()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fixed(4.)),
        Visual {
            fill: look::INK,
            ..Visual::NONE
        },
    );
    pressable(w, b, name, f);
    b
}
fn more_button(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .fixed(30., 30.)
            .gap(3.)
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    for _ in 0..3 {
        w.node(
            b,
            NodeKind::Box,
            LayoutStyle::default().fixed(2., 2.),
            Visual {
                fill: look::MUTED,
                radius: 1.,
                ..Visual::NONE
            },
        );
    }
    pressable(w, b, name, f);
    b
}
fn send_icon(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    ready: impl Fn(&mut World) -> bool + 'static,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .fixed(30., 30.)
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    look::make_button(w, b, Some(name.into()), f);
    look::send_arrow(w, b, ready);
    look::tip(w, b, &format!("{name} · Enter"), false);
    b
}
fn words(
    w: &mut World,
    parent: NodeIdx,
    layout: LayoutStyle,
    style: lince_content::style::TextStyle,
    s: &str,
) -> NodeIdx {
    let n = w.label(parent, layout, style, s);
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some(s.into()),
            ..Default::default()
        },
    );
    n
}
fn pressable(w: &mut World, b: NodeIdx, name: &str, f: impl Fn(&mut World) + 'static) {
    look::make_button(w, b, Some(name.into()), f);
    look::tip(w, b, name, false);
    look::hover_visual(
        w,
        b,
        Visual::NONE,
        Visual {
            fill: HOVER,
            radius: look::RADIUS,
            ..Visual::NONE
        },
    );
}
fn main_button(
    w: &mut World,
    parent: NodeIdx,
    s: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    settings::parts::action(w, parent, s, f)
}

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
fn option_button(
    w: &mut World,
    parent: NodeIdx,
    label: &str,
    select: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let option = plain(w, parent, label, select);
    w.set_layout(option, look::button_layout().w(Sizing::Fill(1.)));
    look::menu_option(w, option, true);
    option
}

fn plain(w: &mut World, parent: NodeIdx, s: &str, f: impl Fn(&mut World) + 'static) -> NodeIdx {
    let n = w.label(
        parent,
        look::button_layout(),
        look::text(look::BODY, look::INK),
        s,
    );
    look::make_button(w, n, Some(s.into()), f);
    look::hover_visual(
        w,
        n,
        Visual::NONE,
        Visual {
            fill: HOVER,
            radius: look::RADIUS,
            ..Visual::NONE
        },
    );
    n
}

#[derive(Clone)]
struct ModelOffer {
    account: String,
    service: String,
    model: String,
    name: String,
    levels: Vec<String>,
    fast: bool,
}

impl ModelOffer {
    fn title(&self) -> String {
        format!("{} · {}", self.name, self.service)
    }
}

#[derive(Clone, PartialEq)]
struct ThreadModel {
    account: String,
    model: String,
    reasoning: Option<String>,
    fast: bool,
    overridden: bool,
}

impl ThreadModel {
    fn resolve(accounts: &Value, roster: &[Value], fiote: &str, choice: &Value) -> Self {
        let own = roster
            .iter()
            .find(|f| text(f, "record") == fiote)
            .map_or(&Value::Null, |f| &f["dashboard"]);
        let account = text(choice, "account");
        let model = text(choice, "model");
        let overridden = !model.is_empty()
            || !account.is_empty()
            || choice["reasoning"].is_string()
            || choice["fast"] == true;
        let settings = if overridden { choice } else { own };
        let account = if account.is_empty() {
            array(accounts)
                .iter()
                .find(|a| array(&a["used_by"]).iter().any(|id| id == fiote))
                .map_or("", |a| text(a, "id"))
        } else {
            account
        };
        Self {
            account: account.to_owned(),
            model: if model.is_empty() {
                text(own, "model").to_owned()
            } else {
                model.to_owned()
            },
            reasoning: settings["reasoning"].as_str().map(str::to_owned),
            fast: settings["fast"] == true,
            overridden,
        }
    }

    fn index(&self, offers: &[ModelOffer]) -> Option<usize> {
        offers
            .iter()
            .position(|o| o.account == self.account && o.model == self.model)
    }

    fn placeholder(&self) -> &'static str {
        if self.overridden || !self.model.is_empty() {
            "Choose a model"
        } else {
            "Its model"
        }
    }
}

fn model_offers(accounts: &Value) -> Rc<[ModelOffer]> {
    let mut out = Vec::new();
    for a in array(accounts) {
        if matches!(
            text(a, "state"),
            "found" | "pending" | "sign-in-again" | "plan-unavailable"
        ) {
            continue;
        }
        let label = settings::account_label(a);
        let favorites = array(&a["favorites"]);
        let mut models: Vec<_> = array(&a["models"]).iter().collect();
        for id in array(&a["manual_models"]).iter().filter_map(Value::as_str) {
            out.push(ModelOffer {
                account: text(a, "id").to_owned(),
                service: format!("{label} · unverified"),
                model: id.into(),
                name: id.into(),
                levels: Vec::new(),
                fast: false,
            });
        }
        let manual = text(a, "default_model");
        if models.is_empty()
            && text(a, "route") == "model"
            && !manual.is_empty()
            && !array(&a["manual_models"]).iter().any(|id| id == manual)
        {
            out.push(ModelOffer {
                account: text(a, "id").to_owned(),
                service: label,
                model: manual.to_owned(),
                name: manual.to_owned(),
                levels: Vec::new(),
                fast: false,
            });
            continue;
        }
        models.sort_by_key(|m| !favorites.iter().any(|f| f == &m["id"]));
        for m in models {
            let model = text(m, "id").to_owned();
            let name = match text(m, "name") {
                "" => &model,
                name => name,
            };
            out.push(ModelOffer {
                account: text(a, "id").to_owned(),
                service: label.clone(),
                name: name.to_owned(),
                levels: array(&m["reasoning"])
                    .iter()
                    .filter_map(|r| r.as_str().map(str::to_owned))
                    .collect(),
                fast: m["fast"] == true,
                model,
            });
        }
    }
    out.into()
}

fn model_choices(
    offers: &[ModelOffer],
    account: &str,
    model: &str,
) -> Vec<settings::parts::Choice> {
    offers
        .iter()
        .map(|offer| settings::parts::Choice {
            key: format!("{}\n{}", offer.account, offer.model),
            name: offer.title(),
            detail: offer.model.clone(),
            current: offer.account == account && offer.model == model,
        })
        .collect()
}

fn model_caption(model: &str, service: &str) -> Arc<str> {
    let address = service
        .strip_prefix("Custom endpoint · ")
        .unwrap_or(service);
    format!("{model} · {address}").into()
}

fn thread_model_picker(
    panel: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    selected: &ThreadModel,
    offers: &Rc<[ModelOffer]>,
    choose: impl Fn(&mut World, &ModelOffer) + 'static,
) {
    let current = selected.index(offers).and_then(|i| offers.get(i));
    let shown = current.map_or_else(
        || selected.placeholder().into(),
        |o| model_caption(&o.name, &o.service),
    );
    let (account, model) = (selected.account.to_owned(), selected.model.to_owned());
    let accounts = panel.settings.accounts;
    let combo = settings::parts::model_picker(
        panel,
        w,
        parent,
        &format!("Model for {name}"),
        move |_| shown.clone(),
        Rc::new(move |w| {
            model_choices(
                &model_offers(&w.get(accounts)["accounts"]),
                &account,
                &model,
            )
        }),
        Rc::new(move |w, choice| {
            let options = model_offers(&w.get(accounts)["accounts"]);
            if let Some((account, model)) = choice.key.split_once('\n')
                && let Some(offer) = options
                    .iter()
                    .find(|o| o.account == account && o.model == model)
            {
                choose(w, offer);
            }
        }),
    );
    if let Some(offer) = current {
        let scope = if selected.overridden {
            "Thread override"
        } else {
            "Fiote default"
        };
        look::tip(w, combo, &format!("{scope} · {}", offer.title()), false);
    }
}

fn uses_model(accounts: &Value, fiote: &str) -> bool {
    array(accounts).iter().any(|account| {
        text(account, "route") == "model" && array(&account["used_by"]).iter().any(|id| id == fiote)
    })
}

fn chat_only_button(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    on: bool,
    toggle: impl Fn(&mut World) + 'static,
) {
    let n = settings::parts::switch_as(
        w,
        parent,
        &format!("{} {name}", look::tr(look::Tr::FioteChatOnlyFor)),
        Some(look::tr(look::Tr::FioteChatOnly)),
        move |_| on,
        toggle,
    );
    look::tip(w, n, look::tr(look::Tr::FioteChatOnlyHelp), false);
}

fn workspace_scope(grant: &lince_component_hosts::FioteGrant) -> &'static str {
    if grant.relation_only {
        "can change the selected graph’s Protein"
    } else if grant.shares_view {
        "can edit sketches and see the shared view"
    } else {
        "can edit sketches"
    }
}

fn title(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    let n = w.label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(look::TITLE, look::INK),
        s,
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some(s.into()),
            ..Default::default()
        },
    );
    n
}
fn scroll_page(w: &mut World, parent: NodeIdx) -> (NodeIdx, NodeIdx) {
    let scroll = w.node(
        parent,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .pad(16.)
            .scroll_y(),
        Visual::NONE,
    );
    let body = w.node(
        scroll,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .max_w(720.)
            .gap(16.),
        Visual::NONE,
    );
    (scroll, body)
}
fn first_words(s: &str) -> String {
    let mut out = String::new();
    for word in s.split_whitespace() {
        let more = out.chars().count() + usize::from(!out.is_empty()) + word.chars().count();
        if more > 60 {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    if out.is_empty() {
        out = s.trim().chars().take(60).collect();
    }
    out
}
fn first_focusable(w: &World, root: NodeIdx) -> Option<NodeIdx> {
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if n != root && w.rows.handlers.get(&n).is_some_and(|h| h.focusable) {
            return Some(n);
        }
        let mut children: Vec<NodeIdx> = w.rows.children(n).collect();
        children.reverse();
        stack.extend(children);
    }
    None
}
fn keys(p: &Rc<Panel>, w: &mut World, root: NodeIdx) {
    use lince_content::vocab::Mods;
    let panel = p.clone();
    let h = w.rows.handlers.entry(root).or_default();
    let old = h.key_mods.take();
    h.key_mods = Some(Rc::new(
        move |w: &mut World, n: NodeIdx, ks: u32, mods: Mods, repeat: bool| {
            old.as_ref().is_some_and(|o| o(w, n, ks, mods, repeat)) || panel.shortcut(w, ks, mods)
        },
    ));
    let given: Rc<RefCell<BTreeMap<NodeIdx, usize>>> = Rc::default();
    let panel = p.clone();
    w.effect(move |w| {
        let Some(n) = w.focus_tracked() else { return };
        w.untrack(|w| {
            if w.rows.item.get(n as usize) != Some(&panel.item) || !w.fields.contains_key(&n) {
                return;
            }
            let h = w.rows.handlers.entry(n).or_default();
            let now = h
                .key_mods
                .as_ref()
                .map(|f| Rc::as_ptr(f) as *const () as usize);
            if now.is_some() && given.borrow().get(&n).copied() == now {
                return;
            }
            let old = h.key_mods.take();
            let p = panel.clone();
            let f: lince_content::rows::KeyModsHandler = Rc::new(
                move |w: &mut World, node: NodeIdx, ks: u32, mods: Mods, repeat: bool| {
                    old.as_ref().is_some_and(|o| o(w, node, ks, mods, repeat))
                        || p.shortcut(w, ks, mods)
                },
            );
            given
                .borrow_mut()
                .insert(n, Rc::as_ptr(&f) as *const () as usize);
            h.key_mods = Some(f);
        });
    });
}
fn bare(mods: lince_content::vocab::Mods) -> bool {
    use lince_content::vocab::Mods;
    mods.0 & (Mods::SHIFT | Mods::CTRL | Mods::ALT | Mods::SUPER) == 0
}
#[derive(Clone, Copy)]
enum PopoverAnchor {
    Control(NodeIdx),
    Borderless(NodeIdx),
    Point([f32; 2]),
}

fn popover(
    w: &mut World,
    anchor: NodeIdx,
    title: &str,
    size: [f32; 2],
    build: impl Fn(&mut World, NodeIdx, &Rc<dyn Fn(&mut World)>) -> NodeIdx + 'static,
    closed: Option<Rc<dyn Fn(&mut World)>>,
) -> Option<ItemId> {
    popover_at(
        w,
        anchor,
        PopoverAnchor::Control(anchor),
        title,
        size,
        build,
        closed,
    )
}
fn popover_at(
    w: &mut World,
    anchor: NodeIdx,
    at: PopoverAnchor,
    title: &str,
    size: [f32; 2],
    build: impl Fn(&mut World, NodeIdx, &Rc<dyn Fn(&mut World)>) -> NodeIdx + 'static,
    closed: Option<Rc<dyn Fn(&mut World)>>,
) -> Option<ItemId> {
    use lince_content::{
        text::keys::keysym,
        vocab::{Mods, PopupSide, layer},
    };
    use lince_controls::popup::{self, PopupDef};
    let open: Rc<Cell<Option<ItemId>>> = Rc::default();
    let id = open.clone();
    let close: Rc<dyn Fn(&mut World)> = Rc::new(move |w: &mut World| {
        if let Some(popup) = id.get() {
            popup::close(w, popup);
        }
    });
    let owner = w.rows.item[anchor as usize];
    let builder: Builder = Rc::new(move |w: &mut World, item, root| {
        let col = build(w, root, &close);
        w.keep_tab(item, true);
        w.on_cleanup(move |w| w.keep_tab(item, false));
        let theme = w.theme_of(owner);
        let ground = Visual {
            fill: theme.colour(look::POPOVER),
            border_colour: theme.colour(POPOVER_EDGE),
            border: if matches!(at, PopoverAnchor::Borderless(_)) {
                0.
            } else {
                look::LINE
            },
            ..popover_look()
        };
        w.set_visual(col, ground);
        popup::escape_closes(w, col, close.clone());
        let dismiss = close.clone();
        w.rows.handlers.entry(root).or_default().key_mods = Some(Rc::new(
            move |w: &mut World, _: NodeIdx, ks: u32, mods: Mods, _: bool| {
                let by: isize = match ks {
                    keysym::ESCAPE if bare(mods) => {
                        dismiss(w);
                        return true;
                    }
                    keysym::DOWN if bare(mods) => 1,
                    keysym::UP if bare(mods) => -1,
                    keysym::HOME | keysym::END if bare(mods) => 0,
                    _ => return false,
                };
                let order = w.focus_order(item);
                if order.is_empty() {
                    return true;
                }
                let at = w
                    .focus
                    .filter(|(i, _)| *i == item)
                    .and_then(|(_, n)| order.iter().position(|x| *x == n));
                let next = match ks {
                    keysym::HOME => 0,
                    keysym::END => order.len() - 1,
                    _ => at.map_or(0, |i| {
                        (i as isize + by).rem_euclid(order.len() as isize) as usize
                    }),
                };
                w.set_focus(Some(order[next]));
                w.reveal_after_layout(order[next]);
                true
            },
        ));
        if let Some(first) = first_focusable(w, col) {
            w.set_focus(Some(first));
        } else {
            w.set_focus(Some(col));
            w.effect(move |w| {
                if w.focus_tracked() == Some(col)
                    && let Some(first) = first_focusable(w, col)
                {
                    w.set_focus(Some(first));
                }
            });
        }
    });
    let shown = open.clone();
    let on_close: popup::OnClose = Rc::new(move |w: &mut World| {
        if let Some(f) = &closed {
            f(w);
        }
        let inside = match w.focus {
            Some((i, n)) => Some(i) == shown.get() || !w.rows.is_live(n),
            None => true,
        };
        if inside && w.rows.is_live(anchor) {
            w.set_focus(Some(anchor));
        }
    });
    let def = PopupDef {
        title: title.into(),
        size,
        side: PopupSide::Below,
        layer: layer::MENU,
    };
    let popup = match at {
        PopoverAnchor::Control(node) | PopoverAnchor::Borderless(node) => {
            popup::open(w, node, def, builder, Some(on_close))
        }
        PopoverAnchor::Point(point) => {
            let root = w.items.get(&owner)?.root;
            popup::open_at(w, root, Some(point), def, builder, Some(on_close))
        }
    };
    open.set(popup);
    popup
}
fn end<const N: usize>(
    w: &mut World,
    parent: NodeIdx,
    side: f32,
    widths: [f32; N],
    make: impl FnOnce(&mut World, NodeIdx) -> NodeIdx,
) -> (NodeIdx, [NodeIdx; N]) {
    let slot = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle {
            dir: lince_content::style::Dir::Free,
            ..LayoutStyle::default().fixed(side, side)
        },
        Visual::NONE,
    );
    let control = make(w, slot);
    let at = widths.map(|width| {
        w.node(
            slot,
            NodeKind::Box,
            LayoutStyle {
                free_pos: [side - width, side],
                ..LayoutStyle::default().fixed(width, 0.)
            },
            Visual::NONE,
        )
    });
    (control, at)
}
fn arrows(w: &mut World, controls: &[NodeIdx]) {
    use lince_content::{text::keys::keysym, vocab::Mods};
    let all: Rc<[NodeIdx]> = Rc::from(controls);
    for (i, n) in controls.iter().enumerate() {
        let all = all.clone();
        w.rows.handlers.entry(*n).or_default().key_mods = Some(Rc::new(
            move |w: &mut World, _: NodeIdx, ks: u32, mods: Mods, _: bool| {
                let to = match ks {
                    keysym::DOWN if bare(mods) => (i + 1) % all.len(),
                    keysym::UP if bare(mods) => (i + all.len() - 1) % all.len(),
                    _ => return false,
                };
                w.set_focus(Some(all[to]));
                true
            },
        ));
    }
}
fn under(w: &World, mut n: NodeIdx, root: NodeIdx) -> bool {
    loop {
        if n == root {
            return true;
        }
        let Some(&parent) = w.rows.parent.get(n as usize) else {
            return false;
        };
        if parent == n || !w.rows.is_live(parent) {
            return false;
        }
        n = parent;
    }
}

impl Panel {
    pub fn new(w: &mut World, item: ItemId, record: &str, thread: &str, view: &str) -> Rc<Self> {
        let defaults = w.signal(Value::Null);
        Rc::new(Self {
            studio: iris::Studio::new(w, item),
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
            inspected_fiote: w.signal(String::new()),
            blocked: w.signal(None),
            people_open: w.signal(false),
            people_button: Cell::new(lince_content::rows::NIL),
            directory: w.signal(Rc::default()),
            record: RefCell::new(record.into()),
            thread: RefCell::new(thread.into()),
            page: w.signal(if thread.is_empty() {
                Page::NewThread
            } else {
                Page::Conversation
            }),
            redraw: w.signal(()),
            status: w.signal("".into()),
            data: Default::default(),
            data_thread: RefCell::new(thread.into()),
            replies: w.signal(Rc::default()),
            drafts: Default::default(),
            directory_pick: Default::default(),
            directory_grants: Default::default(),
            busy: Cell::new(false),
            missed_update: Cell::new(false),
            inspecting: Cell::new(false),
            target_changed: w.signal(()),
            conversation: w.signal(()),
            live: Cell::new(0),
            profile_sub: Cell::new(None),
            source: Default::default(),
            origin: Default::default(),
            rows: w.signal(Rc::new(Vec::new())),
            total: w.signal(0),
            proteins: w.signal(Rc::new(Vec::new())),
            listed: w.signal(false),
            pins: Default::default(),
            collapsed_threads: w.signal(BTreeSet::new()),
            query: w.signal(Query::default()),
            defaults,
            general: lince_sync::organ::Nav::new(w, defaults),
            accounts: w.signal(Rc::new(Value::Null)),
            dashboards: w.signal(None),
            compact: Cell::new(false),
            drawer: w.signal(false),
            before: Cell::new(Page::NewThread),
            section: Cell::new(Section::General),
            starting: Default::default(),
            created: Default::default(),
            generation: w.signal(0),
            preferences: Default::default(),
            overlay: Default::default(),
            fresh: Default::default(),
            first: Default::default(),
            handle: Default::default(),
            moving: Cell::new(0),
            focus: Cell::new(false),
            marking: Default::default(),
            mentioned: w.signal(Vec::new()),
            access: Default::default(),
            me: w.signal(String::new()),
            cursor: w.signal(String::new()),
            built: Default::default(),
            want_row: Default::default(),
            search: Cell::new(lince_content::rows::NIL),
            message: Cell::new(lince_content::rows::NIL),
            title: RefCell::default(),
            drawer_button: Cell::new(lince_content::rows::NIL),
            refocus: Cell::new(Refocus::Nothing),
            settings: settings::State::new(w),
        })
    }
    pub fn view_id(&self) -> &str {
        &self.view
    }
    pub fn target(&self) -> (String, String) {
        (self.record.borrow().clone(), self.thread.borrow().clone())
    }
    pub fn kept(&self, w: &World) -> (String, String, bool, String) {
        let mut defaults = w.peek(self.defaults).unwrap_or(Value::Null);
        if let Some(me) = w.peek(self.me).filter(|id| !id.is_empty()) {
            let mut by_actor = self.preferences.borrow().clone();
            by_actor[&me] = defaults;
            defaults = json!({"actor":me, "preferences":by_actor});
        }
        (
            self.origin.borrow().clone(),
            self.source.borrow().clone(),
            self.compact.get(),
            if defaults.is_null() {
                String::new()
            } else {
                defaults.to_string()
            },
        )
    }
    pub fn restore(
        &self,
        w: &mut World,
        origin: &str,
        source: &str,
        compact: bool,
        defaults: &str,
    ) {
        self.origin.replace(origin.into());
        self.source.replace(source.into());
        self.compact.set(compact);
        if let Ok(value) = serde_json::from_str::<Value>(defaults) {
            if let Some(actor) = value["actor"]
                .as_str()
                .filter(|_| value["preferences"].is_object())
            {
                self.preferences.replace(value["preferences"].clone());
                w.set(self.me, actor.to_owned());
                w.set(self.defaults, value["preferences"][actor].clone());
            } else {
                w.set(self.defaults, value);
            }
        }
        self.sync_routing(w);
    }
    pub fn connect_provider(self: &Rc<Self>, w: &mut World) {
        settings::connect(self, w);
    }
    pub fn workspace_controls(&self, controls: Rc<dyn Fn(&mut World, NodeIdx)>) {
        self.access.replace(Some(controls));
    }
    pub fn mentions(&self, w: &mut World, names: Vec<String>) {
        w.set(self.mentioned, names);
    }
    pub fn message_tools(self: &Rc<Self>, w: &mut World, parent: NodeIdx) {
        self.operator_button(w, parent, "Voice conversation", |p, w| {
            p.start_conversation(w)
        });
    }
    pub fn waits(&self, w: &mut World, message: &str) -> String {
        w.get(self.redraw);
        let data = self.data.borrow().clone();
        let Some(s) = data else {
            return String::new();
        };
        let people = array(&s.visible["participants"]);
        let mut names: Vec<&str> = Vec::new();
        for entry in array(&s.visible["waiting"]) {
            if message.is_empty() || text(entry, "message") != message {
                continue;
            }
            let id = text(entry, "fiote");
            let name = people
                .iter()
                .find(|p| text(p, "id") == id)
                .map(|p| text(p, "name"))
                .filter(|n| !n.is_empty())
                .unwrap_or(id);
            if !name.is_empty() && !names.contains(&name) {
                names.push(name);
            }
        }
        if names.is_empty() {
            String::new()
        } else {
            format!("Waits for {}", names.join(", "))
        }
    }
    pub fn when(&self, at: &str) -> String {
        let utc = chrono::DateTime::parse_from_rfc3339(at)
            .map(|t| t.with_timezone(&chrono::Utc))
            .or_else(|_| {
                chrono::NaiveDateTime::parse_from_str(at, "%Y-%m-%d %H:%M:%S%.f")
                    .map(|t| t.and_utc())
            });
        let Ok(t) = utc else {
            return String::new();
        };
        let t = t.with_timezone(&chrono::Local);
        if t.date_naive() == chrono::Local::now().date_naive() {
            t.format("%H:%M").to_string()
        } else {
            t.format("%-d %b %H:%M").to_string()
        }
    }
    pub fn open_new(self: &Rc<Self>, w: &mut World) {
        let origin = self.origin.borrow().clone();
        {
            let mut fresh = self.fresh.borrow_mut();
            fresh.source = (!origin.is_empty()).then_some(origin);
            fresh.missing_source = false;
        }
        self.open_page(w, Page::NewThread);
    }
    pub fn focus_composer(&self) {
        self.focus.set(true);
    }
    fn shortcut(self: &Rc<Self>, w: &mut World, ks: u32, mods: lince_content::vocab::Mods) -> bool {
        use lince_content::{text::keys::keysym, vocab::Mods};
        if w.peek(self.studio.open) == Some(true) {
            return self.studio.shortcut(w, ks, mods);
        }
        let ctrl = mods.has(Mods::CTRL)
            && !mods.has(Mods::SHIFT)
            && !mods.has(Mods::ALT)
            && !mods.has(Mods::SUPER);
        let page = w.peek(self.page).unwrap_or(Page::NewThread);
        match ks {
            0x66 | 0x46 if ctrl => self.find(w, page),
            0x6e | 0x4e if ctrl => {
                let field = self.message.get();
                if page != Page::NewThread {
                    self.open_new(w);
                } else if w.rows.is_live(field) {
                    w.set(self.drawer, false);
                    w.focus_field(field);
                }
                true
            }
            keysym::ESCAPE if bare(mods) => {
                if w.peek(self.people_open) == Some(true) {
                    participants::close(self, w);
                    return true;
                }
                if let Page::Settings(section) = page
                    && !w.peek(self.drawer).unwrap_or(false)
                {
                    return settings::escape(self, w, section);
                }
                if page != Page::Details || w.peek(self.drawer).unwrap_or(false) {
                    return false;
                }
                self.refocus.set(Refocus::Menu);
                self.open_page(w, Page::Conversation);
                true
            }
            _ => false,
        }
    }
    fn find(self: &Rc<Self>, w: &mut World, page: Page) -> bool {
        if self.compact.get() {
            return false;
        }
        let narrow = w.item_size(self.item)[0] < NARROW;
        if let Page::Settings(_) = page {
            let before = match self.before.get() {
                Page::Settings(_) => Page::NewThread,
                page => page,
            };
            self.refocus.set(Refocus::Search);
            self.open_page(w, before);
            if narrow {
                w.set(self.drawer, true);
            }
            return true;
        }
        let search = self.search.get();
        if !w.rows.is_live(search) {
            return false;
        }
        if narrow && !w.peek(self.drawer).unwrap_or(false) {
            w.set(self.drawer, true);
            return true;
        }
        w.set_focus(Some(search));
        true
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
        plain(w, row, label, move |w| act(&p, w));
    }
    fn operator_button(
        self: &Rc<Self>,
        w: &mut World,
        row: NodeIdx,
        label: &str,
        act: impl Fn(&Rc<Self>, &mut World) + 'static,
    ) {
        let p = self.clone();
        let button = settings::parts::action(w, row, label, move |w| act(&p, w));
        w.part_key(button, "geist-authority");
    }
    fn call(self: &Rc<Self>, w: &mut World, name: &str, fields: Value) {
        self.request(w, PREFIX, named(name, fields));
    }
    fn quiet(
        self: &Rc<Self>,
        w: &mut World,
        name: &str,
        fields: Value,
        done: impl FnOnce(&Rc<Self>, &mut World, Option<&Value>) + 'static,
    ) {
        let spec = format!("{PREFIX}{}", named(name, fields));
        if spec.len() > 524288 {
            w.set(self.status, "This Fiote request exceeds 512 KiB".into());
            done(self, w, None);
            return;
        }
        let id = w.run(Some(self.item), None, &spec);
        let p = self.clone();
        let generation = w.peek(self.generation);
        w.on_run_end(id, move |w, state| {
            w.forget_run(id);
            if !w.rt.signal_alive(p.status.id) || generation != w.peek(p.generation) {
                return;
            }
            let reply = match state {
                RunState::Done(Some(reply)) => reply.get::<Arc<Status>>().cloned(),
                RunState::Failed(e) => {
                    w.set(p.status, e.clone());
                    None
                }
                _ => None,
            };
            done(&p, w, reply.as_ref().map(|s| &s.visible));
        });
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
        let protected = matches!(
            name,
            "AgentPermission"
                | "AgentAuthenticate"
                | "AgentCancelLogin"
                | "OpenTools"
                | "CloseTools"
                | "Configure"
                | "BrowserStart"
                | "BrowserPoll"
                | "BrowserCancel"
                | "RetryAssignment"
                | "Behavior"
                | "ContextSettings"
        ) || name == "Connections" && fields["request"]["operation"] != "inspect";
        let send = move |p: &Rc<Self>, w: &mut World| p.call(w, name, fields.clone());
        if protected {
            self.operator_button(w, row, label, send);
        } else {
            self.button(w, row, label, send);
        }
    }
    fn inspect(self: &Rc<Self>, w: &mut World) {
        if !w.operation_allowed("inspect a Fiote") {
            return;
        }
        self.inspecting.set(true);
        let (record, thread) = self.target();
        if !thread.is_empty() {
            let selected = w.peek(self.inspected_fiote).unwrap_or_default();
            if selected.is_empty() {
                self.call(w, "InspectThread", json!({"thread":thread}));
            } else {
                self.call(
                    w,
                    "InspectParticipant",
                    json!({"thread":thread,"record":selected}),
                );
            }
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
            if p.missed_update.replace(false) {
                w.notify(p.target_changed.id);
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
                    if w.peek(p.inspected_fiote)
                        .is_some_and(|id| !id.is_empty() && id != selected)
                    {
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
        let changed_thread = *self.data_thread.borrow() != *self.thread.borrow();
        if changed_thread {
            self.data_thread
                .borrow_mut()
                .clone_from(&self.thread.borrow());
        }
        let visible_change = changed_thread
            || self
                .data
                .borrow()
                .as_ref()
                .is_none_or(|old| old != &snapshot);
        if !self.thread.borrow().is_empty()
            && let Some(recipients) = snapshot.visible["recipients"].as_array()
        {
            let selected = w.peek(self.inspected_fiote).unwrap_or_default();
            let intake = text(&snapshot.visible["intake"], "record");
            let target = if recipients.iter().any(|r| r["id"] == "automatic") && !intake.is_empty()
            {
                intake
            } else if recipients.iter().any(|r| text(r, "id") == selected) {
                &selected
            } else {
                ""
            };
            if target != selected {
                w.set(self.inspected_fiote, target.to_owned());
                w.set(self.blocked, None);
            }
        }
        let record = text(&snapshot.visible, "record");
        if self.inspecting.get() && (record.is_empty() || record == *self.record.borrow()) {
            self.inspecting.set(false);
            w.report_operation(self.item, "inspect a Fiote");
        }
        if !record.is_empty() && !self.thread.borrow().is_empty() && *self.record.borrow() != record
        {
            self.record.replace(record.into());
        }
        self.know_me(w, &snapshot.visible);
        faces::know_fiotes(w, &snapshot.visible);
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
    fn shown(&self, w: &mut World) -> lince_content::reactive::Memo<bool> {
        let item = self.item;
        w.memo(move |w| w.item_demand(item).0 == lince_content::vocab::Lod::Live)
    }
    fn know_me(&self, w: &mut World, s: &Value) {
        let me = text(s, "me");
        let old = w.peek(self.me).unwrap_or_default();
        if me.is_empty() || old == me {
            return;
        }
        w.set(self.me, me.to_owned());
        if let Some(h) = w.ext::<iris::Hub>() {
            if !old.is_empty() {
                self.studio.close(w);
                h.reset(w)
            }
            h.load(w, self.item, "");
        }
        if old.is_empty() {
            return;
        }
        let generation = w.peek(self.generation).unwrap_or_default();
        w.set(self.generation, generation.wrapping_add(1));
        self.preferences.borrow_mut()[&old] = w.peek(self.defaults).unwrap_or_default();
        w.set(self.defaults, self.preferences.borrow()[me].clone());
        self.leave_voice(w);
        self.general.reset(w);
        self.settings.reset(w);
        self.first.take();
        self.fresh.take();
        self.created.take();
        self.starting.set(false);
        self.drafts.borrow_mut().clear();
        self.pins.borrow_mut().clear();
        self.directory_grants.borrow_mut().clear();
        self.directory_pick.take();
        self.thread.take();
        self.record.take();
        self.source.take();
        self.origin.take();
        self.data.take();
        self.before.set(Page::NewThread);
        self.section.set(Section::General);
        w.set(self.query, Query::default());
        w.set(self.collapsed_threads, BTreeSet::new());
        w.set(self.status, "".into());
        w.set(self.cursor, String::new());
        w.set(self.mentioned, Vec::new());
        w.set(self.blocked, None);
        w.set(self.inspected_fiote, String::new());
        w.set(self.rows, Rc::default());
        w.set(self.drawer, false);
        w.set(self.page, Page::NewThread);
        w.set(self.dashboards, None);
        w.set(self.accounts, Rc::new(Value::Null));
        w.notify(self.target_changed.id);
        w.notify(self.redraw.id);
        self.sync_routing(w);
    }
    pub fn is_local_person(&self, w: &mut World, participant: &str) -> bool {
        !participant.is_empty() && w.get(self.me) == participant
    }
    pub fn return_to(self: &Rc<Self>, w: &mut World, source: &str, thread: &str) {
        self.open_thread(w, source, thread);
    }
    pub fn open_voice(self: &Rc<Self>, w: &mut World) {
        self.open_page(w, Page::Settings(Section::Voice));
    }

    pub fn open_general(self: &Rc<Self>, w: &mut World) {
        self.general.home(w);
        self.open_page(w, Page::Settings(Section::General));
    }
    pub fn open_roles(self: &Rc<Self>, w: &mut World) {
        self.open_page(w, Page::Settings(Section::Roles));
    }
    pub fn open_actor(self: &Rc<Self>, w: &mut World, id: &str, fiote: bool) {
        if id.is_empty() || id == "automatic" {
            return;
        }
        let agent = self.settings.manages(w, id)
            || self.data.borrow().as_ref().map_or(fiote, |s| {
                array(&s.visible["fiotes"])
                    .iter()
                    .any(|f| text(f, "record") == id)
            });
        if agent {
            settings::open_fiote(self, w, id)
        } else {
            self.general.user(w, id);
            self.open_page(w, Page::Settings(Section::General));
        }
    }
    fn actor_name(self: &Rc<Self>, w: &mut World, node: NodeIdx, actor: &Person) {
        if actor.id.is_empty() || actor.id == "automatic" || actor.kind == "unavailable" {
            return;
        }
        let (p, id, fiote) = (self.clone(), actor.id.clone(), actor.fiote());
        w.on_click(
            node,
            lince_content::rows::Action::Fn(Rc::new(move |w, _| p.open_actor(w, &id, fiote))),
        );
    }

    fn actor_link(
        self: &Rc<Self>,
        w: &mut World,
        node: NodeIdx,
        id: &str,
        name: &str,
        fiote: bool,
    ) {
        if id.is_empty() || id == "automatic" {
            return;
        }
        let (p, id) = (self.clone(), id.to_owned());
        look::make_button(
            w,
            node,
            Some(format!("Open profile for {name}").into()),
            move |w| p.open_actor(w, &id, fiote),
        );
    }

    pub fn open_account(self: &Rc<Self>, w: &mut World) {
        self.open_page(w, Page::Settings(Section::Providers));
    }
    fn open_page(self: &Rc<Self>, w: &mut World, page: Page) {
        let now = w.peek(self.page).unwrap_or(Page::NewThread);
        w.set(self.blocked, None);
        let page = match page {
            Page::Conversation | Page::Details if self.thread.borrow().is_empty() => {
                Page::NewThread
            }
            other => other,
        };
        if let Page::Settings(section) = page {
            self.section.set(section);
            if !matches!(now, Page::Settings(_)) {
                self.before.set(now);
            }
        }
        if page == Page::NewThread && now != page {
            w.set(self.dashboards, None);
            w.set(self.accounts, Rc::new(Value::Null));
        }
        w.set(self.drawer, false);
        w.set(self.page, page);
    }
    fn open_thread(self: &Rc<Self>, w: &mut World, source: &str, thread: &str) {
        if matches!(
            w.peek(self.status).as_deref(),
            Some(MISSING_THREAD | MISSING_FIOTE)
        ) {
            w.set(self.status, "".into());
        }
        self.source.replace(source.into());
        if *self.thread.borrow() != thread {
            self.thread.replace(thread.into());
            w.set(self.inspected_fiote, String::new());
            w.notify(self.target_changed.id);
        }
        w.notify(self.conversation.id);
        w.set(self.cursor, thread.to_owned());
        if w.peek(self.drawer).unwrap_or(false) {
            self.focus.set(true);
        }
        self.open_page(w, Page::Conversation);
        self.mark(w, thread, None);
    }
    fn mark(self: &Rc<Self>, w: &mut World, thread: &str, pinned: Option<bool>) {
        if thread.is_empty() {
            return;
        }
        if pinned.is_none() {
            self.marking.replace(thread.into());
        }
        let was = w
            .peek(self.rows)
            .unwrap_or_default()
            .iter()
            .find(|r| r.thread == thread)
            .map(|r| r.pinned);
        if let Some(pinned) = pinned {
            self.pins.borrow_mut().insert(thread.to_owned(), pinned);
            self.pin_rows(w, thread, pinned);
        }
        let id = thread.to_owned();
        self.quiet(
            w,
            "ThreadMark",
            json!({"thread":thread,"pinned":pinned,"read":true}),
            move |p, w, reply| {
                let Some(pinned) = pinned else { return };
                if reply.is_some() {
                    w.set(p.status, if pinned { "Pinned" } else { "Unpinned" }.into());
                    return;
                }
                if p.pins.borrow_mut().remove(&id).is_some()
                    && let Some(was) = was
                {
                    p.pin_rows(w, &id, was);
                }
            },
        );
    }
    fn pin_rows(&self, w: &mut World, thread: &str, pinned: bool) {
        let rows = w.peek(self.rows).unwrap_or_default();
        if !rows
            .iter()
            .any(|r| r.thread == thread && r.pinned != pinned)
        {
            return;
        }
        let rows: Vec<Row> = rows
            .iter()
            .map(|r| {
                let mut r = r.clone();
                if r.thread == thread {
                    r.pinned = pinned;
                }
                r
            })
            .collect();
        w.set(self.rows, Rc::new(rows));
    }
    fn interrupt_workspace(&self, w: &mut World, target: Option<(&str, &str)>) {
        if w.cell_source(self.item).is_none()
            && let Some(grants) = w.ext::<lince_component_hosts::FioteGrants>()
        {
            (grants.stop)(w, target);
        }
    }
    pub fn stop_all(self: &Rc<Self>, w: &mut World) {
        self.interrupt_workspace(w, None);
        self.quiet(w, "StopAll", Value::Null, |p, w, reply| {
            if reply.is_some() {
                w.set(
                    p.status,
                    "Stopped every Fiote reply and outside access".into(),
                );
            }
        });
    }
    fn ask_accounts(self: &Rc<Self>, w: &mut World) {
        self.quiet(w, "Accounts", Value::Null, |p, w, reply| {
            if let Some(s) = reply {
                settings::update_accounts(p, w, &s["accounts"]);
            }
        });
    }
    pub fn writing(self: &Rc<Self>, w: &mut World, writing: bool) {
        let shown = w.peek(self.defaults).unwrap_or(Value::Null)["writing"] != false;
        let thread = self.thread.borrow().clone();
        if !shown || thread.is_empty() {
            return;
        }
        self.quiet(
            w,
            "Writing",
            json!({"thread":thread,"writing":writing}),
            |_, _, _| (),
        );
    }
    pub fn asking(
        self: &Rc<Self>,
        w: &mut World,
        parent: NodeIdx,
        access: impl FnOnce(&mut World, NodeIdx),
    ) {
        strip::mount(self, w, parent, access);
    }
    pub fn activity_line(self: &Rc<Self>, w: &mut World, parent: NodeIdx) {
        conversation::activity(self, w, parent);
    }
    pub fn stop_button(self: &Rc<Self>, w: &mut World, parent: NodeIdx) {
        conversation::stop(self, w, parent);
    }
    pub fn author_link(self: &Rc<Self>, w: &mut World, node: NodeIdx, id: &str, name: &str) {
        self.actor_link(w, node, id, name, false);
    }
    pub fn author_face(
        self: &Rc<Self>,
        w: &mut World,
        parent: NodeIdx,
        id: &str,
        author: &str,
        size: f32,
    ) {
        faces::author(self, w, parent, id, author, size);
    }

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
            w.untrack(|w| details::outside(&p, w, body, &data, &thread));
        });
    }

    fn missing(
        self: &Rc<Self>,
        w: &mut World,
        record: &str,
        thread: &str,
        missing: &MissingTarget,
    ) {
        if *self.thread.borrow() != thread {
            return;
        }
        let lost_record =
            missing.record_missing && !record.is_empty() && *self.record.borrow() == record;
        if lost_record {
            self.record.borrow_mut().clear();
            self.directory_pick.take();
            self.directory_grants.borrow_mut().clear();
        }
        let note = if !thread.is_empty() {
            self.thread.borrow_mut().clear();
            w.set(self.inspected_fiote, String::new());
            self.source.borrow_mut().clear();
            self.marking.borrow_mut().clear();
            w.set(self.cursor, String::new());
            self.before.set(Page::NewThread);
            if matches!(w.peek(self.page), Some(Page::Conversation | Page::Details)) {
                self.open_page(w, Page::NewThread);
            }
            MISSING_THREAD
        } else if lost_record {
            MISSING_FIOTE
        } else {
            return;
        };
        self.inspecting.set(false);
        self.data.take();
        w.set(self.dashboards, None);
        w.notify(self.redraw.id);
        w.notify(self.target_changed.id);
        w.set(self.status, note.into());
    }

    pub fn preview(&self, w: &mut World, uid: &str) -> Option<Arc<str>> {
        w.get(self.replies)
            .iter()
            .find(|(id, ..)| id == uid)
            .map(|(_, text, ..)| text.clone())
    }

    fn watch_text(self: &Rc<Self>, w: &mut World, shown: lince_content::reactive::Memo<bool>) {
        let p = self.clone();
        w.effect(move |w| {
            w.get(p.target_changed);
            let thread = p.thread.borrow().clone();
            let replies = p.replies;
            if !w.read(shown)
                || thread.is_empty()
                || w.get(p.page) != Page::Conversation
                || w.cell_source(p.item).is_some()
            {
                return;
            }
            let id = w.run(Some(p.item), None, &format!("{STREAM}{thread}"));
            w.effect(move |w| {
                if let Some(RunState::Running(progress)) = w.run_state(id)
                    && let Some(read) = progress
                        .partial
                        .as_ref()
                        .and_then(|r| r.get::<ReadReplies>())
                {
                    w.set(replies, Rc::new(read()));
                }
            });
            w.on_cleanup(move |w| {
                w.forget_run(id);
                if w.rt.signal_alive(replies.id) {
                    w.set(replies, Rc::default());
                }
            });
        });
    }

    pub fn watch(self: &Rc<Self>, w: &mut World) {
        directories::listen(self, w);
        settings::poll(self, w);
        let panel = self.clone();
        let full =
            w.memo(move |w| !matches!(w.get(panel.page), Page::Conversation | Page::NewThread));
        let shown = self.shown(w);
        self.watch_text(w, shown);
        let panel = self.clone();
        w.effect(move |w| {
            let full = w.read(full);
            w.get(panel.target_changed);
            if !w.read(shown) {
                return;
            }
            let (record, thread) = panel.target();
            let query = Watch {
                record: record.clone(),
                participant: w.get(panel.inspected_fiote),
                thread: thread.clone(),
                full,
            };
            let Ok(query) = serde_json::to_string(&query) else {
                return;
            };
            let id = w.run(Some(panel.item), None, &format!("{WATCH}{query}"));
            let p = panel.clone();
            w.effect(move |w| {
                let state = w.run_state(id);
                w.untrack(|w| match state {
                    Some(RunState::Running(progress)) => {
                        if let Some(status) = progress
                            .partial
                            .as_ref()
                            .and_then(|r| r.get::<Arc<Status>>())
                            && *p.thread.borrow() == thread
                        {
                            if p.busy.get() {
                                p.missed_update.set(true);
                            } else {
                                p.accept(w, status.clone());
                            }
                        }
                    }
                    Some(RunState::Done(Some(reply))) => {
                        if let Some(missing) = reply.get::<MissingTarget>() {
                            p.missing(w, &record, &thread, missing);
                        }
                    }
                    Some(RunState::Failed(e)) => w.set(p.status, e),
                    _ => (),
                });
            });
            w.on_cleanup(move |w| w.forget_run(id));
        });
    }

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
        w.set_visual(n, field_look());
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
    fn choose(self: &Rc<Self>, w: &mut World, record: &str) {
        if self.busy.get() || !w.operation_allowed("inspect a Fiote") {
            return;
        }
        self.inspecting.set(true);
        self.drafts.borrow_mut().clear();
        self.directory_pick.take();
        self.directory_grants.borrow_mut().clear();
        self.thread.borrow_mut().clear();
        w.set(self.inspected_fiote, String::new());
        self.record.replace(record.into());
        w.notify(self.conversation.id);
        self.data.take();
        w.notify(self.redraw.id);
        w.notify(self.target_changed.id);
    }
    pub fn builder(self: &Rc<Self>) -> Builder {
        let p = self.clone();
        Rc::new(move |w, _, root| {
            let layers = w.node(
                root,
                NodeKind::Box,
                LayoutStyle {
                    dir: lince_content::style::Dir::Free,
                    ..LayoutStyle::default()
                        .w(Sizing::Fill(1.))
                        .h(Sizing::Fill(1.))
                        .clip()
                },
                Visual::NONE,
            );
            p.overlay.set(Some(layers));
            let frame = w.node(
                layers,
                NodeKind::Box,
                LayoutStyle::row()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fill(1.))
                    .clip(),
                Visual {
                    radius: 0.,
                    ..look::sand_visual()
                },
            );
            let side_layout = LayoutStyle::column()
                .w(Sizing::Fixed(SIDEBAR))
                .h(Sizing::Fill(1.))
                .pad(8.)
                .gap(8.)
                .clip();
            let main_layout = LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .clip();
            let gone = LayoutStyle::default().fixed(0., 0.).clip();
            let side = w.node(
                frame,
                NodeKind::Box,
                side_layout,
                Visual {
                    fill: SIDE,
                    ..Visual::NONE
                },
            );
            let separator = w.node(
                frame,
                NodeKind::Box,
                LayoutStyle::default(),
                Visual {
                    fill: look::DIVIDER,
                    ..Visual::NONE
                },
            );
            let main = w.node(frame, NodeKind::Box, main_layout, Visual::NONE);
            keys(&p, w, root);
            let item = p.item;
            let compact = p.compact.get();
            let opened = p.people_open;
            let narrow = w.memo(move |w| {
                compact || w.item_size(item)[0] < if w.get(opened) { NARROW + 276. } else { NARROW }
            });
            let in_settings = {
                let page = p.page;
                w.memo(move |w| matches!(w.get(page), Page::Settings(_)))
            };
            let drawer = p.drawer;
            w.effect(move |w| {
                let narrow = w.read(narrow);
                let open = w.get(drawer);
                w.untrack(|w| {
                    let shown = match (narrow, open) {
                        (true, true) => (side_layout.w(Sizing::Fill(1.)), gone),
                        (true, false) => (gone, main_layout),
                        _ => (side_layout, main_layout),
                    };
                    w.set_layout(
                        separator,
                        if narrow {
                            gone
                        } else {
                            LayoutStyle::default()
                                .w(Sizing::Fixed(look::LINE))
                                .h(Sizing::Fill(1.))
                        },
                    );
                    w.set_layout(side, shown.0);
                    w.set_layout(main, shown.1);
                });
            });
            let panel = p.clone();
            w.effect(move |w| {
                if !(w.read(narrow) && w.get(drawer)) {
                    return;
                }
                w.untrack(|w| {
                    let opener = panel.drawer_button.get();
                    lince_controls::popup::escape_closes(
                        w,
                        side,
                        Rc::new(move |w: &mut World| {
                            w.set(drawer, false);
                            if w.rows.is_live(opener) {
                                w.set_focus(Some(opener));
                            }
                        }),
                    );
                    if let Some(first) = first_focusable(w, side) {
                        w.set_focus(Some(first));
                    }
                });
            });
            let panel = p.clone();
            w.effect(move |w| {
                w.get(panel.generation);
                let settings = w.read(in_settings);
                w.untrack(|w| {
                    if settings {
                        sidebar::sections(&panel, w, side);
                    } else if !compact {
                        sidebar::threads(&panel, w, side);
                    }
                });
            });
            let body = w.node(
                main,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fill(1.))
                    .clip(),
                Visual::NONE,
            );
            let status = p.status;
            let line = w.bound_label(
                main,
                LayoutStyle::default().w(Sizing::Fill(1.)).pad_xy(16., 4.),
                look::text(look::SMALL, SECONDARY),
                move |w| w.get(status),
            );
            w.effect(move |w| {
                let empty = w.get(status).is_empty();
                w.untrack(|w| {
                    let shown = LayoutStyle::default().w(Sizing::Fill(1.)).pad_xy(16., 4.);
                    let gone = LayoutStyle::default()
                        .w(Sizing::Fill(1.))
                        .h(Sizing::Fixed(0.))
                        .clip();
                    w.set_layout(line, if empty { gone } else { shown });
                });
            });
            w.semantics(
                line,
                Semantics {
                    role: Role::Label,
                    name: Some("Fiote status".into()),
                    live: Some(lince_content::rows::Live::Polite),
                    ..Default::default()
                },
            );
            let panel = p.clone();
            w.effect(move |w| {
                w.get(panel.generation);
                let page = w.get(panel.page);
                if page == Page::Conversation {
                    w.get(panel.conversation);
                }
                w.untrack(|w| match page {
                    Page::Conversation => conversation::show(&panel, w, body, narrow),
                    Page::NewThread => new_thread::show(&panel, w, body, narrow),
                    Page::Details => details::show(&panel, w, body),
                    Page::Settings(section) => {
                        let shown = panel.data.borrow().clone().unwrap_or_else(|| {
                            Arc::new(Status {
                                visible: Value::Null,
                                tokens: BTreeMap::new(),
                            })
                        });
                        let page = sidebar::drawer_bar(&panel, w, body, narrow);
                        settings::show(&panel, w, page, section, &shown);
                    }
                });
            });
            p.studio.mount(w, layers, frame);
            let generation = p.live.get().wrapping_add(1);
            p.live.set(generation);
            let closed = p.clone();
            w.on_cleanup(move |_| {
                closed.live.set(closed.live.get().wrapping_add(1));
            });
            p.watch(w);
        })
    }
}

#[test]
fn a_missing_saved_thread_recovers_the_panel_without_dropping_a_live_fiote_or_a_draft() {
    use lince_content::bus::{Body, Envelope, Receipt, Reply, Request};
    for record_missing in [true, false] {
        let mounted = Rc::new(std::cell::OnceCell::new());
        let host = mounted.clone();
        let mut stage = test_stage(
            [880., 660.],
            Rc::new(move |w, item, root| {
                let p = Panel::new(w, item, "saved", "old-thread", "view");
                p.restore(w, "", "old-source", false, "");
                p.fresh.borrow_mut().text = "Draft in progress".into();
                (p.builder())(w, item, root);
                assert!(host.set(p).is_ok());
            }),
        );
        let panel = mounted.get().unwrap();
        let query = |w: &World| {
            w.store
                .out
                .iter()
                .rev()
                .find_map(|request| {
                    let Request::Run { id, spec, .. } = request else {
                        return None;
                    };
                    let query: Watch = serde_json::from_str(spec.strip_prefix(WATCH)?).ok()?;
                    Some((*id, query))
                })
                .unwrap()
        };
        stage.pump();
        let (id, saved) = query(stage.w());
        assert_eq!(saved.thread, "old-thread");
        assert_eq!(saved.record, "saved");
        assert!(saved.participant.is_empty());
        stage.w().apply_envelope(&Envelope {
            stamp: 1,
            body: Body::Receipt(Receipt::Done {
                id,
                result: Ok(Some(Reply::new(MissingTarget { record_missing }))),
            }),
        });
        stage.pump();
        let expected = if record_missing { "" } else { "saved" };
        assert_eq!(panel.target(), (expected.to_owned(), String::new()));
        assert_eq!(panel.kept(stage.w()).1, "");
        assert_eq!(stage.w().peek(panel.page), Some(Page::NewThread));
        assert_eq!(
            stage.w().field_text(panel.message.get()),
            Some("Draft in progress")
        );
        assert_eq!(
            stage.w().peek(panel.status).as_deref(),
            Some(MISSING_THREAD)
        );
        assert!(stage.find(Role::Button, "Settings").is_some());
        assert_eq!(query(stage.w()).1.thread, "");
        panel.open_thread(stage.w(), "current-source", "current-thread");
        panel.missing(
            stage.w(),
            "saved",
            "old-thread",
            &MissingTarget {
                record_missing: true,
            },
        );
        assert_eq!(panel.target().1, "current-thread");
    }
}

#[cfg(test)]
fn test_stage(size: [f32; 2], build: Builder) -> lince_content::harness::StageDouble {
    use lince_content::{
        harness::{StageDouble, headless_content},
        text::{FontDb, face_from_bytes},
        vocab::Lod,
    };
    let mut fonts = FontDb::default();
    let lato = include_bytes!("../../../institute/assets/fonts/Lato/Lato-Regular.ttf");
    fonts.push(face_from_bytes(Arc::new(lato.to_vec()), 0).unwrap());
    let (content, block) = headless_content(Arc::new(fonts)).unwrap();
    let mut stage = StageDouble::new(content, block, [1280., 800.]);
    stage.w().add_item(1, "Fiote", build);
    stage.place(1, [0., 0.], size, Lod::Live);
    stage.attach();
    stage
}

#[test]
fn xeno_keeps_a_draft_through_context_and_organ_navigation() {
    use lince_content::bus::{Body, Envelope, Progress, Reply, Request};
    use lince_sync::{Data, Host, Page as SyncPage, Request as SyncRequest};
    let calls = Rc::new(RefCell::new(Vec::new()));
    let record = calls.clone();
    let mut stage = test_stage(
        [880., 660.],
        Rc::new(move |w, item, root| {
            let record = record.clone();
            w.set_ext(Rc::new(Host(Rc::new(move |w, item, req| {
                let id = w.run(Some(item), None, "Xeno fixture");
                if let SyncRequest::Watch(page) = req {
                    record.borrow_mut().push((page, id))
                }
                Ok(id)
            }))));
            let p = Panel::new(w, item, "", "", "view");
            p.fresh.borrow_mut().text = "Keep my draft".into();
            (p.builder())(w, item, root);
        }),
    );
    let message = stage.find(Role::TextInput, "Message").unwrap();
    let meter = stage.find(Role::Button, "Inspect context").unwrap();
    let timeline = stage.find(Role::Group, "Conversation").unwrap();
    assert!(stage.node_rect(timeline).unwrap()[3] > 100.);
    assert!(stage.node_rect(meter).unwrap()[1] < stage.node_rect(message).unwrap()[1]);
    stage.click(Role::Button, "Inspect context").unwrap();
    let close = stage.find(Role::Button, "Close context").unwrap();
    let top = stage.w().rows.parent[close as usize];
    let dialog = stage.w().rows.parent[top as usize];
    let rect = stage.node_rect(dialog).unwrap();
    for (actual, expected) in rect.into_iter().zip([176., 132., 528., 396.]) {
        assert!((actual - expected).abs() < 1., "{rect:?}");
    }
    stage.click(Role::Button, "Close context").unwrap();
    stage.click(Role::Button, "Settings").unwrap();
    for (page, v) in [
        (
            SyncPage::Organs,
            json!({"organs":[{"uid":"mine","slug":"local-organ","head":"Local"},{"uid":"away","head":"Outside"}],"nearby":[{"node_id":"123","name":"Peer"}]}),
        ),
        (
            SyncPage::Access,
            json!([{"kind":"permission_catalog","local":true,"user_create":true},{"kind":"user","id":"a","name":"Ana","organ":"mine"},{"kind":"user","id":"remote","name":"Rosa","organ":"away","fiote":true},{"kind":"role","id":"1","name":"Owner"}]),
        ),
    ] {
        let id = calls
            .borrow()
            .iter()
            .rev()
            .find(|(which, _)| *which == page)
            .unwrap()
            .1;
        stage.w().apply_envelope(&Envelope {
            stamp: 1,
            body: Body::Progress {
                id,
                progress: Progress {
                    partial: Some(Reply::new(Data(Arc::new(v)))),
                    ..Default::default()
                },
            },
        });
        stage.pump();
    }
    for label in [
        "General",
        "AI",
        "Roles",
        "Threads",
        "Advanced",
        "Add Organ",
        "Lince",
        "Outside",
        "Peer",
    ] {
        assert!(stage.find(Role::Button, label).is_some(), "{label}");
    }
    let search = stage.find(Role::TextInput, "Search Organs").unwrap();
    stage.w().set_field_text(search, "peer");
    stage.pump();
    assert!(stage.find(Role::Button, "Lince").is_none());
    assert!(stage.find(Role::Button, "Peer").is_some());
    stage.w().set_field_text(search, "");
    stage.pump();
    stage.click(Role::Button, "Outside").unwrap();
    assert!(stage.find(Role::Button, "Add Actor").is_none());
    stage.click(Role::Button, "Open profile for Rosa").unwrap();
    assert!(stage.find(Role::Button, "Save assigned Roles").is_some());
    assert!(stage.find(Role::TextInput, "Password").is_none());
    assert!(stage.find(Role::Button, "Add Actor").is_none());
    stage.click(Role::Button, "General").unwrap();
    stage.click(Role::Button, "Lince").unwrap();
    assert!(stage.find(Role::Button, "Open profile for Ana").is_some());
    stage.click(Role::Button, "Add Actor").unwrap();
    let popup = *lince_controls::popup::open_popups().last().unwrap();
    stage.place(
        popup,
        [920., 40.],
        [200., 130.],
        lince_content::vocab::Lod::Live,
    );
    stage.pump();
    let user = stage.find(Role::Button, "New user").unwrap();
    let menu = stage.w().rows.parent[user as usize];
    for node in [user, menu] {
        let world = stage.w();
        assert_eq!(world.styles.v(world.rows.vstyle[node as usize]).border, 0.);
    }
    stage.click(Role::Button, "New user").unwrap();
    let description = stage.find(Role::TextInput, "Description").unwrap();
    stage.w().set_field_text(description, "Keep this profile");
    for width in [360., 880.] {
        stage.resize(1, [width, 660.]);
        stage.pump();
        assert_eq!(
            stage.find(Role::Button, "Sections").is_some(),
            width < NARROW
        );
        assert_eq!(stage.w().field_text(description), Some("Keep this profile"));
    }
    assert!(
        stage
            .find(
                Role::TextInput,
                "Record UID for effective authority preview"
            )
            .is_none()
    );
    stage.click(Role::Button, "General").unwrap();
    stage.click(Role::Button, "Lince").unwrap();
    stage.click(Role::Button, "Open profile for Ana").unwrap();
    assert!(stage.find(Role::Button, "Trust and evidence").is_some());
    assert!(stage.find(Role::Button, "Record and assertions").is_some());
    stage.click(Role::Button, "← New thread").unwrap();
    let input = stage.find(Role::TextInput, "Message").unwrap();
    assert_eq!(stage.w().field_text(input), Some("Keep my draft"));
    assert!(
        !stage
            .w()
            .store
            .out
            .iter()
            .any(|req| matches!(req,Request::Run{spec,..} if spec.contains("\"NewThread\"")))
    );
}

#[test]
fn xeno_isolates_identity_preferences_and_drops_the_previous_draft() {
    let mounted = Rc::new(std::cell::OnceCell::new());
    let holder = mounted.clone();
    let mut stage = test_stage(
        [840., 620.],
        Rc::new(move |w, item, root| {
            let panel = Panel::new(w, item, "", "", "view");
            panel.know_me(w, &json!({"me":"first"}));
            w.set(panel.defaults, json!({"organ_pins":{"mine":false}}));
            (panel.builder())(w, item, root);
            assert!(holder.set(panel).is_ok());
        }),
    );
    let panel = mounted.get().unwrap();
    let field = stage.find(Role::TextInput, "Message").unwrap();
    stage.w().set_field_text(field, "Private");
    stage.click(Role::Button, "Inspect context").unwrap();
    panel.know_me(stage.w(), &json!({"me":"second"}));
    stage.pump();
    assert!(stage.find(Role::Button, "Close context").is_none());
    let next = stage.find(Role::TextInput, "Message").unwrap();
    assert_eq!(stage.w().field_text(next), Some(""));
    assert!(stage.w().peek(panel.defaults).unwrap().is_null());
    panel.know_me(stage.w(), &json!({"me":"first"}));
    stage.pump();
    assert_eq!(
        stage.w().peek(panel.defaults).unwrap()["organ_pins"]["mine"],
        false
    );
}
