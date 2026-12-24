//! The Fiote Castle (institute/trails/design/Fiote.md): one frame, the threads on the left and one
//! page on the right. A dashboard lives with its placement; only mounted panels observe their
//! Cell, and a hidden Castle asks for nothing.
mod agent;
pub mod assistant;
mod conversation;
mod details;
mod directories;
mod faces;
mod new_thread;
mod questions;
mod settings;
mod sidebar;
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

/// A private sign-in URL goes directly to the browser on the user's click.
pub struct Browser(pub Rc<dyn Fn(&mut World, &str, Signal<Arc<str>>)>);
/// `(world, parent, castle, record, thread, left)`: thread `thread` (a uid) of Record `record`
/// alone under `parent`, resolved in the Castle's Cell; `left` runs when it is deleted there.
pub type ForThread =
    dyn Fn(&mut World, NodeIdx, ItemId, &str, &str, Rc<dyn Fn(&mut World)>) -> Option<ThreadHandle>;
/// The Program shows one thread of the Castle's Cell (Boards' single-thread view) and resolves a
/// Record's uid there.
pub struct ThreadPage {
    pub show: Rc<ForThread>,
    pub record: Rc<dyn Fn(&mut World, ItemId, &str) -> Option<RecordId>>,
}
/// Where a Fiote Castle is placed: its Fiote, its thread, the Record it came from, and whether it
/// is the compact Sand of one thread.
pub struct Place {
    pub record: String,
    pub thread: String,
    pub source: String,
    pub compact: bool,
}
/// The Program places Fiote Castles.
pub struct Placing(pub Rc<dyn Fn(&mut World, ItemId, Place)>);
/// Whether the person asked for reduced motion: Appearance's setting, read tracked.
pub struct ReducedMotion(pub Rc<dyn Fn(&mut World) -> bool>);
/// The uids of the Records placed in the workspace the person is in, from the Program: the
/// sidebar's "This workspace" filter sends them (the Cell cannot see placements).
pub struct WorkspaceRecords(pub Rc<dyn Fn(&mut World) -> Vec<String>>);
/// The most Record uids "This workspace" sends.
const WORKSPACE_MAX: usize = 10_000;
/// The picture at an absolute path on this computer (a participant's face), read once by the
/// Program; `None` when it cannot be read. Other sources are fetched as any picture.
pub struct Pictures(pub Rc<dyn Fn(&mut World, &str) -> Option<lince_content::image::ImageKey>>);

pub const PREFIX: &str = "fiote.session ";
#[cfg(unix)]
pub const MCP: &str = "fiote.mcp ";
#[cfg(unix)]
pub struct McpReply {
    pub clients: Value,
    /// Populated only in response to the person's Copy button.
    pub clipboard: Option<Arc<str>>,
}
pub const WATCH: &str = "fiote.watch ";
/// The sidebar's threads: a run that answers `fiote::config::Request::ThreadList` with this
/// query as progress, again while it lives.
pub const THREADS: &str = "fiote.threads ";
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

/// The sections of Settings.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Section {
    Providers,
    Fiotes,
    Threads,
    Voice,
    Permissions,
    #[cfg(unix)]
    Mcp,
    Advanced,
}

/// The page right of the sidebar. Settings replaces both columns.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Page {
    Conversation,
    NewThread,
    Details,
    Settings(Section),
}

/// The sidebar's query (`fiote::config::ThreadQuery`), with how the list is grouped.
#[derive(Clone, Default, PartialEq, serde::Serialize)]
struct Query {
    search: String,
    record: Option<String>,
    participant: Option<String>,
    /// Only threads whose source Record this Protein (an Area's selection) selects.
    protein: Option<String>,
    /// Only threads whose source Record is placed in the workspace the person is in: its uids.
    workspace: Option<Vec<String>>,
    open_work: bool,
    offset: usize,
    limit: usize,
    /// Recent threads under their Records' titles.
    #[serde(skip)]
    group: bool,
}

/// A participant of a thread as the Cell reports it (`fiote::config::Participant`).
#[derive(Clone, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
struct Person {
    id: String,
    name: String,
    kind: String,
    initials: String,
    tint: u8,
    activity: String,
    replying: bool,
    /// Where the picture is: an absolute path on this computer, or a source the Program fetches.
    picture: Option<String>,
    /// Why their latest reply failed and what mends it, while their activity is failed.
    failure: Option<Failure>,
    /// Messages wait for this Fiote, whatever it does now (true, or the waiting messages' ids).
    waiting: Value,
}

impl Person {
    /// Messages wait for them: their activity says so, or the Cell marks them waiting.
    fn waited_for(&self) -> bool {
        self.activity == "waiting"
            || self.waiting == true
            || self.waiting.as_array().is_some_and(|m| !m.is_empty())
    }
}

/// Why a Fiote's reply failed and what mends it (`fiote::config::Failure`).
#[derive(Clone, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
struct Failure {
    /// One sentence: "Its sign-in expired."
    reason: String,
    /// "sign-in", "choose-model" or "retry".
    repair: String,
}

impl Person {
    fn fiote(&self) -> bool {
        self.kind == "fiote"
    }
}

/// What keeps a Fiote from answering, in Settings' words (Fiote.md, Fiote | Ready · Working ·
/// Off · Needs a provider): it may be Off and need a provider or a model at once.
#[derive(Clone, Copy, Default, PartialEq)]
struct Lacks {
    off: bool,
    provider: bool,
    model: bool,
}

impl Lacks {
    /// Fiote `id`'s, from a status with its dashboard (`fiotes[].dashboard`); `None` while it can
    /// answer or its dashboard is not known. `no_account`: this computer has no account.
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
    /// "a provider" or "a model": what it needs besides being On.
    fn need(self) -> Option<&'static str> {
        if self.provider {
            Some("a provider")
        } else if self.model {
            Some("a model")
        } else {
            None
        }
    }
    /// What is missing, in Settings' form: "Off · Needs a provider", "Off · Choose a model",
    /// "Off", "Needs a provider", "Needs a model".
    fn state(self) -> String {
        match (self.off, self.need()) {
            (true, Some("a provider")) => "Off · Needs a provider".into(),
            (true, Some(_)) => "Off · Choose a model".into(),
            (true, None) => "Off".into(),
            (false, Some("a model")) => "Needs a model".into(),
            (false, _) => "Needs a provider".into(),
        }
    }
    /// The state after the name that leads it: "Lince Fiote · Off · Needs a provider".
    fn said(self, name: &str) -> String {
        format!("{name} · {}", self.state())
    }
    /// Its repairs in `line`: **Connect a provider**, **Choose its model** or **Turn on** (its
    /// Fiote page, where On lives), each named for `name`. The first is the main button when
    /// `main`.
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
        // One step at a time: a provider first; its page (model, On) once one is connected.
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
        // One button to its page, which holds both its model and On.
        if self.model {
            add(w, "Choose its model", page);
        } else if self.off {
            add(w, "Turn on", page);
        }
    }
}

/// A row of the sidebar (`fiote::config::ThreadRow`).
#[derive(Clone, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
struct Row {
    thread: String,
    title: String,
    source: Option<String>,
    source_title: String,
    task: Option<String>,
    last_activity: String,
    pinned: bool,
    unread: bool,
    participants: Vec<Person>,
    words: String,
    preview: String,
    /// For a side thread, the thread it was delegated from.
    parent_thread: Option<String>,
    /// While Fiotes answer each other: the replies used and the most they may use.
    talk: Option<(u8, u8)>,
}

/// How urgent an activity is: lower first (`fiote::config::Activity`'s order).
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
/// Mentioned, asked or failed: the person is needed.
fn needs_you(activity: &str) -> bool {
    urgency(activity) <= 2
}

impl Row {
    /// What happens now in words: a failed reply says why, "Design couldn't answer. Its sign-in
    /// expired.", as the conversation does.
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
    /// "Design and Research are talking · 2 of 4" while Fiotes answer each other.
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
    /// The most urgent activity of its participants.
    fn activity(&self) -> &str {
        self.participants
            .iter()
            .map(|p| p.activity.as_str())
            .min_by_key(|a| urgency(a))
            .unwrap_or("rest")
    }
}

/// What a new thread starts from, kept while the person goes elsewhere.
#[derive(Clone, Default, PartialEq)]
struct Fresh {
    text: String,
    /// The Record it goes in; empty for the Fiote's own threads.
    source: Option<String>,
    /// The Fiotes and people who answer, unless `automatic`; none: no Fiote answers.
    to: Vec<String>,
    automatic: bool,
    /// To was filled in from the person's defaults (Settings → Threads) for this draft.
    ready: bool,
    /// One choice per Fiote: `fiote::config::ThreadChoice`.
    choices: BTreeMap<String, Value>,
    /// Only for this draft. Remembering the last model must never copy this
    /// setting into a different thread.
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
    recipient_menu: Rc<Cell<Option<ItemId>>>,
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
    missed_update: Cell<bool>,
    inspecting: Cell<bool>,
    target_changed: Signal<()>,
    conversation: Signal<()>,
    live: Cell<u64>,
    /// The subscription to the managed Fiote's Record that its Name and System prompt edit.
    profile_sub: Cell<Option<lince_content::bus::SubId>>,
    /// The shown thread's Record (uid); empty for the Fiote's own threads.
    source: RefCell<String>,
    /// The Record the Castle was opened from: where a new thread goes by default.
    origin: RefCell<String>,
    /// The sidebar's threads and how many match its query.
    rows: Signal<Rc<Vec<Row>>>,
    total: Signal<usize>,
    /// The Proteins the filters offer, as the list's answer names them: (id, title).
    proteins: Signal<Rc<Vec<(String, String)>>>,
    /// The sidebar's list has had its first answer: until then it says it is loading.
    listed: Signal<bool>,
    /// Pin or Unpin sent and not yet in the list: the rows show it already.
    pins: RefCell<BTreeMap<String, bool>>,
    query: Signal<Query>,
    /// The person's Fiote defaults (Settings → Threads), saved with the placement.
    defaults: Signal<Value>,
    /// This computer's accounts (`Status::accounts`), asked when a page needs them.
    accounts: Signal<Rc<Value>>,
    /// Every Fiote's dashboard (`fiotes[].dashboard`: ready, its model) while New thread is open.
    dashboards: Signal<Option<Arc<Status>>>,
    /// The compact Sand of one thread: no sidebar.
    compact: Cell<bool>,
    /// Below 680 px the sidebar is a drawer over the page.
    drawer: Signal<bool>,
    /// Where "←" in Settings returns, and the Settings section last open.
    before: Cell<Page>,
    section: Cell<Section>,
    fresh: RefCell<Fresh>,
    /// A new thread's first message, sent once its thread is shown.
    first: RefCell<Option<(String, String)>>,
    /// The shown thread's view.
    handle: RefCell<Option<ThreadHandle>>,
    /// Faces moving now (at most eight).
    moving: Cell<u32>,
    /// Put the caret in the message field when the conversation is next shown.
    focus: Cell<bool>,
    /// The thread last marked read, while its row still says unread.
    marking: RefCell<String>,
    /// The names linked with @ in the shown thread's message field now.
    mentioned: Signal<Vec<String>>,
    /// The workspace access controls of the shown thread, from the Program.
    access: RefCell<Option<Rc<dyn Fn(&mut World, NodeIdx)>>>,
    /// The local person's id, as the Cell reports it: their own messages have no face.
    me: Signal<String>,
    /// The thread whose row holds the list's place in the Tab order; arrows move it.
    cursor: Signal<String>,
    /// The threads' rows built now, and the row to take the keyboard once it is built.
    built: RefCell<BTreeMap<String, NodeIdx>>,
    want_row: RefCell<Option<String>>,
    /// The sidebar's Search and New thread's message field while they are built.
    search: Cell<NodeIdx>,
    message: Cell<NodeIdx>,
    /// The shown thread's title as its header last showed it: Settings' way back names it while
    /// its row is not listed yet.
    title: RefCell<String>,
    /// The button that opened the drawer: it takes the keyboard back when the drawer closes.
    drawer_button: Cell<NodeIdx>,
    /// What takes the keyboard once its page is built again.
    refocus: Cell<Refocus>,
    /// What the Settings pages keep while the Castle is open (drafts, the accounts, the open
    /// Fiote).
    settings: settings::State,
}

/// What takes the keyboard once its page is built again.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Refocus {
    Nothing,
    /// The sidebar's Search (Ctrl+F from Settings).
    Search,
    /// The conversation's "…" (Escape from Thread details, which it opened).
    Menu,
}

/// The sidebar's width.
const SIDEBAR: f32 = 240.0;
/// Below this width the sidebar is a drawer.
const NARROW: f32 = 680.0;
/// Text that says less: the Sand background thirteen fifteenths of the way to Ink, so it keeps
/// 4.5:1 on the sidebar and on a row under the pointer in every preset (Comfy Pink's is the
/// lowest: `faces::tests`).
const SECONDARY: u32 = look::mixed(
    lince_controls::theme::Token::SandBackground,
    lince_controls::theme::Token::Ink,
    13,
);
/// The sidebar's ground, a little off the page's.
const SIDE: u32 = look::mixed(
    lince_controls::theme::Token::SandBackground,
    lince_controls::theme::Token::Ink,
    1,
);
/// A row or a button without an edge under the pointer: one step past the sidebar toward Ink,
/// never the accent (Fiote.md: never fill a row with accent behind text).
const HOVER: u32 = look::mixed(
    lince_controls::theme::Token::SandBackground,
    lince_controls::theme::Token::Ink,
    2,
);
/// A thread row under the pointer: the page's own ground, one step from the sidebar's, so the
/// row's secondary words keep their page contrast (Comfy Pink's would fall under 4.5:1 on a
/// darker fill). Never the accent.
const ROW_HOVER: u32 = look::SAND_FILL;
/// A field's edge at rest, one strength everywhere: Settings' (the ground nine fifteenths of the
/// way to Ink, 3:1 on the page in every preset). The accent marks only the selected row's bar,
/// the keyboard's focus ring and the page's main button.
const QUIET_EDGE: u32 = settings::parts::EDGE;
/// A popover's edge: the hairline around it on the page.
const POPOVER_EDGE: u32 = look::mixed(
    lince_controls::theme::Token::SandBackground,
    lince_controls::theme::Token::Ink,
    3,
);
/// Send with nothing to send: a neutral ground under its secondary arrow.
const IDLE_SEND: u32 = look::mixed(
    lince_controls::theme::Token::SandBackground,
    lince_controls::theme::Token::Ink,
    3,
);
/// A field's edge on the sidebar, one step stronger than [`QUIET_EDGE`]: the sidebar's ground is
/// a step toward Ink, and the edge keeps 3:1 on it (Comfy Pink's would not).
const SIDE_EDGE: u32 = look::mixed(
    lince_controls::theme::Token::SandBackground,
    lince_controls::theme::Token::Ink,
    10,
);

/// A picker's marker and its size in px: the font's full triangle (its ▾ is a few px across at
/// any size), 8–9 px wide.
const MARKER: f32 = 12.;
const MARKER_GLYPH: &str = "▼";
/// Every one-line field's and picker's height in the item of node `at`: Search, In, To and the
/// message, Settings' one height for its preset ([`settings::parts::value_height`]).
fn follow_height(w: &mut World, node: NodeIdx, layout: LayoutStyle) {
    // Theme changes rescale padding in place. The line height is computed
    // separately and must follow them too, even for an already open thread.
    w.effect(move |w| {
        w.track_theme();
        w.set_layout(node, layout.min_h(settings::parts::value_height(w, node)));
    });
}

/// Clip a label to a single line at the current scale. A clip applies to
/// descendants, so it belongs on the label's parent.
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
/// A picker's caption's width at its left ("In", "To"), so their fields start together.
const CAPTION_W: f32 = 24.;
/// A field's padding, as Settings' ([`settings::parts::field_layout`]): 10 at the sides, 6 above
/// and below.
const FIELD_PAD: [f32; 4] = [10., 6., 10., 6.];
/// A field in Fiote: the quiet hairline and the controls' roundness, as Settings' fields.
fn field_look() -> Visual {
    Visual {
        fill: 0,
        border: look::EDGE,
        border_colour: QUIET_EDGE,
        radius: look::RADIUS,
        shadow: None,
    }
}
/// A popover in Fiote: the page's own ground in every preset (Surface is another colour in some,
/// Moss's brown), a hairline and the controls' roundness.
fn popover_look() -> Visual {
    Visual {
        fill: look::SAND_FILL,
        border: look::LINE,
        border_colour: POPOVER_EDGE,
        radius: look::RADIUS,
        shadow: None,
    }
}
/// A combo in Fiote's look: a field's quiet edge, its ▾ in secondary ink, large enough to read
/// as the way to open it.
fn quiet_combo(w: &mut World, toggle: NodeIdx) {
    w.set_visual(toggle, field_look());
    // set_layout applies the theme once, including the gap between text and marker.
    follow_height(w, toggle, settings::parts::value_box(w, toggle));
    if let Some(marker) = w.rows.children(toggle).last() {
        let scope = w.styles.scope_of(w.rows.item[toggle as usize]);
        let style = w
            .styles
            .intern_text_in(scope, look::text(MARKER, SECONDARY));
        w.set_text_style(marker, style);
        w.set_text(marker, Arc::from(MARKER_GLYPH));
    }
}
/// A free box holds a field or its scroll area under the placeholder.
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
/// Field `field`'s placeholder, `said` in secondary ink where its text starts, while it is empty.
/// The words share the field's padding and edge width. A press reaches the
/// field even when its viewport sits between it and the holder.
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
/// An icon-only button with no edge: `icon` in Ink, 18 px in a 30 px square, named and
/// tooltipped `name`, a neutral tint under the pointer.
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
    lince_controls::icon::glyph(w, b, icon, 18., look::INK);
    pressable(w, b, name, f);
    b
}
/// A picker's line: `caption` at its left, outside the field ([`caption_left`]), then the field;
/// returns the line.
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
/// "In", "To": a picker's caption at its left, as wide for each so their fields line up.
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
/// The **To** picker in New thread and in a conversation alike, "To" outside it as In's caption:
/// the field's quiet edge and height, a tint under the pointer, its marker at the end
/// ([`picker_marker`]). Its content is centred with no padding above and below, so its 20 px
/// faces never make it taller than [`follow_height`]. Returns the picker.
fn picker_line(w: &mut World, parent: NodeIdx) -> NodeIdx {
    let row = captioned(w, parent, "To");
    let layout = LayoutStyle::row()
        .w(Sizing::Fill(1.))
        .gap(6.)
        .pad_xy(FIELD_PAD[0], 0.)
        .align(Align::Start, Align::Centre);
    let line = w.node(row, NodeKind::Box, layout, field_look());
    follow_height(w, line, layout);
    look::hover_visual(
        w,
        line,
        field_look(),
        Visual {
            fill: HOVER,
            ..field_look()
        },
    );
    line
}
/// A picker's ▾, last in `line`.
fn picker_marker(w: &mut World, line: NodeIdx) {
    w.label(
        line,
        LayoutStyle::default(),
        look::text(MARKER, SECONDARY),
        MARKER_GLYPH,
    );
}
/// ⤢, open in full: a window's outline with its title bar, 16 px in a 30 px square with no edge
/// (the icon set's arrows out of a box read as leaving).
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
/// "…": three dots in the middle of a 30 px square, with no edge.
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
            LayoutStyle::default().fixed(4., 4.),
            Visual {
                fill: look::INK,
                radius: 2.,
                ..Visual::NONE
            },
        );
    }
    pressable(w, b, name, f);
    b
}
/// Send: "↑" on the accent in a 30 px circle, the page's one main button, named `name`; muted
/// while `ready` (tracked) says there is nothing to send.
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
    // The accent with something to send; else a muted circle that reads as idle.
    let ready = w.memo(ready);
    w.effect(move |w| {
        let on = w.read(ready);
        w.set_visual(
            b,
            Visual {
                fill: if on { look::ACCENT } else { IDLE_SEND },
                radius: 15.,
                ..Visual::NONE
            },
        );
        w.untrack(|w| {
            w.label(
                b,
                LayoutStyle::default(),
                lince_content::style::TextStyle {
                    line_height: 1.,
                    ..look::text(look::SECTION, if on { look::SURFACE } else { SECONDARY })
                },
                "↑",
            );
        });
    });
    look::make_button(w, b, Some(name.into()), f);
    look::tip(w, b, &format!("{name} · Enter"), false);
    b
}
/// Words a person reads, as a label that a screen reader and the case driver read too: named by
/// the words themselves.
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
/// Box `b` as a button named and tooltipped `name`, tinted under the pointer.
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
/// The page's one main button: the accent edge (Fiote.md, Look).
fn main_button(
    w: &mut World,
    parent: NodeIdx,
    s: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    look::button(w, parent, s, f)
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
/// A button with no edge (edges are for fields, popovers and the main button): 14 px Ink, at
/// least 30 high, a neutral tint while the pointer is over it.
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

/// A model an account offers here.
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

/// What will answer now. Keep this separate from the saved thread choice:
/// reading the Fiote's defaults or changing Chat only must never pin them.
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

    /// Different endpoints can list the very same model. Never suggest that
    /// switching accounts happened just because one disappeared from a list.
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

/// New thread, Thread details and the Fiote editor all show the same
/// accounts, with each account's starred models first.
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
        // With no catalog the Cell exposes a default only for an ID the
        // person entered. Offer it in all three pickers, without inventing
        // reasoning or speed options the service never advertised.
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

/// Keep the address that distinguishes two accounts with the same model in
/// view. The full service name stays in the menu, search and tooltip.
fn model_caption(model: &str, service: &str) -> Arc<str> {
    let address = service
        .strip_prefix("Custom endpoint · ")
        .unwrap_or(service);
    format!("{model} · {address}").into()
}

/// Use the same searchable rows as Settings. A long account address can
/// wrap there without running into the next choice. The closed field stays
/// one line with a tooltip and the complete accessible value.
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
        look::tip(w, combo, &offer.title(), false);
    }
}

/// Only the native model connection can withhold tools from a reply.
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

fn workspace_scope(shares_view: bool) -> &'static str {
    if shares_view {
        "can edit sketches and see the shared view"
    } else {
        "can edit sketches"
    }
}

/// A page's heading, 20 px.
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
/// A page under the frame: one scroll area, its column at most 720 wide.
fn scroll_page(w: &mut World, parent: NodeIdx) -> NodeIdx {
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
    w.node(
        scroll,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .max_w(720.)
            .gap(16.),
        Visual::NONE,
    )
}
/// The first words of `s`, cut at a word, at most 60 characters: a new thread's title.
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
/// The first control under `root` that takes the keyboard, depth first.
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
/// The Castle's own keys ([`Panel::shortcut`]) wherever the keyboard is inside it: on its root,
/// for what a focused control leaves, and on each of its text fields once it takes the keyboard,
/// after the field's own keys (a text field never leaves a key to the root).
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
    // The handler each field carries now, by address: a field is given the keys once.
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
/// No Shift, Ctrl, Alt or logo key held (the lock keys may be on).
fn bare(mods: lince_content::vocab::Mods) -> bool {
    use lince_content::vocab::Mods;
    mods.0 & (Mods::SHIFT | Mods::CTRL | Mods::ALT | Mods::SUPER) == 0
}
/// The recipient list stays open for multiple selections. A second click on
/// its own anchor or Escape there must dismiss it even before rows take focus.
fn recipient_toggle(
    p: &Panel,
    w: &mut World,
    line: NodeIdx,
    show: impl Fn(&mut World, lince_controls::popup::OnClose) -> Option<ItemId> + 'static,
) {
    use lince_content::text::keys::keysym;
    use lince_controls::popup;
    let shown = p.recipient_menu.clone();
    let slot = shown.clone();
    let expanded = move |w: &mut World, open: bool| {
        if let Some(sem) = w.rows.semantics.get_mut(&line) {
            sem.expanded = Some(open);
            w.sem_dirty.insert(line);
        }
    };
    look::make_button(w, line, Some("To".into()), move |w| {
        if let Some(item) = slot.take() {
            popup::close(w, item);
            return;
        }
        let closed = slot.clone();
        let popup = show(
            w,
            Rc::new(move |w| {
                closed.set(None);
                expanded(w, false);
            }),
        );
        slot.set(popup);
        expanded(w, popup.is_some());
    });
    let slot = shown.clone();
    look::on_key(w, line, move |w, _, key, _| {
        if key == keysym::ESCAPE
            && let Some(item) = slot.take()
        {
            popup::close(w, item);
            return true;
        }
        false
    });
    w.on_cleanup(move |w| {
        if let Some(item) = shown.take() {
            popup::close(w, item);
        }
    });
}

/// A popover for control `anchor`, built by `build` under its root (given the way to close it;
/// it returns what it built). Its first control takes the keyboard, Up and Down move between its
/// controls, and Escape closes it; closing gives the keyboard back to `anchor` unless the person
/// went elsewhere. `closed` runs when it closes, whatever closed it.
fn popover(
    w: &mut World,
    anchor: NodeIdx,
    title: &str,
    size: [f32; 2],
    build: impl Fn(&mut World, NodeIdx, &Rc<dyn Fn(&mut World)>) -> NodeIdx + 'static,
    closed: Option<Rc<dyn Fn(&mut World)>>,
) -> Option<ItemId> {
    popover_at(w, anchor, anchor, title, size, build, closed)
}
/// A popover for control `anchor` placed under node `at`, its left edge at `at`'s: [`end`] makes
/// one whose right edge is a control's right edge, so it opens inside the Castle.
fn popover_at(
    w: &mut World,
    anchor: NodeIdx,
    at: NodeIdx,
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
        // Opaque, in the Castle's own colours: the popup's item has the shared theme, whose
        // grounds may differ from the page it covers or let it show through.
        let theme = w.theme_of(owner);
        let ground = Visual {
            fill: theme.colour(look::SAND_FILL),
            border_colour: theme.colour(POPOVER_EDGE),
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
        // Reactive lists can build their buttons after the popup itself.
        // Give Escape a target immediately, then focus the first available row.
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
    let popup = popup::open(
        w,
        at,
        PopupDef {
            title: title.into(),
            size,
            side: PopupSide::Below,
            layer: layer::MENU,
        },
        builder,
        Some(on_close),
    );
    open.set(popup);
    popup
}
/// Wraps a control `side` px square, built by `make` in what it is given, with an unseen node
/// for each of `widths`, that wide, whose right edge is the control's and whose top is its
/// bottom: a popover [`popover_at`] one of them opens leftward from the control's right edge,
/// inside the Castle.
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
/// Up and Down move between `controls`, in their order.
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
/// Whether node `n` is `root` or lies under it.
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
            recipient_menu: Default::default(),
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
            query: w.signal(Query::default()),
            defaults: w.signal(Value::Null),
            accounts: w.signal(Rc::new(Value::Null)),
            dashboards: w.signal(None),
            compact: Cell::new(false),
            drawer: w.signal(false),
            before: Cell::new(Page::NewThread),
            section: Cell::new(Section::Providers),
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
    /// The default Record for new threads and the parent of the current
    /// thread may both differ from the Fiote selected in Settings.
    pub fn kept(&self, w: &World) -> (String, String, bool, String) {
        let defaults = w.peek(self.defaults).unwrap_or(Value::Null);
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
    /// Restore the parent before the title field subscribes to its threads.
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
            w.set(self.defaults, value);
        }
        self.sync_routing(w);
    }
    /// `/connect` at the point of need: Connect a provider, then back to the page it came from.
    pub fn connect_provider(self: &Rc<Self>, w: &mut World) {
        settings::connect(self, w);
    }
    /// Draws the shown thread's workspace access controls (share the sketch view, stop sharing,
    /// revoke): the strip asks with them and the mark under the title opens them.
    pub fn workspace_controls(&self, controls: Rc<dyn Fn(&mut World, NodeIdx)>) {
        self.access.replace(Some(controls));
    }
    /// The names linked with @ in the shown thread's message field: the To line adds them.
    pub fn mentions(&self, w: &mut World, names: Vec<String>) {
        w.set(self.mentioned, names);
    }
    /// The Castle's entries in a thread's message tools: a voice conversation.
    pub fn message_tools(self: &Rc<Self>, w: &mut World, parent: NodeIdx) {
        // The microphone is the person's own.
        self.operator_button(w, parent, "Voice conversation", |p, w| {
            p.start_conversation(w)
        });
    }
    /// "Waits for Design" under message `message` (its uid) while it waits for Fiotes
    /// (`status.waiting`: one entry per message and Fiote); empty when it does not. Tracked.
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
    /// When a message was written (RFC 3339), for its author line: the time today, else the
    /// day and time.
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
    /// The Castle opens at New thread for the Record it came from.
    pub fn open_new(self: &Rc<Self>, w: &mut World) {
        let origin = self.origin.borrow().clone();
        self.fresh.borrow_mut().source = (!origin.is_empty()).then_some(origin);
        self.open_page(w, Page::NewThread);
    }
    /// The caret goes to the message field when the conversation is next shown.
    pub fn focus_composer(&self) {
        self.focus.set(true);
    }
    /// The Castle's own keys while the keyboard is inside it, after the focused control's own:
    /// Ctrl+F goes to Search and Ctrl+N to New thread (no command of the Program uses either),
    /// and Escape closes Thread details, giving the keyboard back to the "…" that opened it, and
    /// goes back on a Settings page ([`settings::escape`]).
    fn shortcut(self: &Rc<Self>, w: &mut World, ks: u32, mods: lince_content::vocab::Mods) -> bool {
        use lince_content::{text::keys::keysym, vocab::Mods};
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
                    // Its message field takes the keyboard when it is built.
                    self.open_new(w);
                } else if w.rows.is_live(field) {
                    w.set(self.drawer, false);
                    w.focus_field(field);
                }
                true
            }
            keysym::ESCAPE if bare(mods) => {
                if let Some(menu) = self.recipient_menu.take() {
                    lince_controls::popup::close(w, menu);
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
    /// The keyboard to Search: back from Settings first, or out of the drawer.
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
            // The drawer gives its first control, Search, the keyboard.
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
    /// A secondary button: no edge until the pointer is over it (Fiote.md, Look).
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
    /// A secondary button that only the person at this computer may press.
    fn operator_button(
        self: &Rc<Self>,
        w: &mut World,
        row: NodeIdx,
        label: &str,
        act: impl Fn(&Rc<Self>, &mut World) + 'static,
    ) {
        let p = self.clone();
        let button = plain(w, row, label, move |w| act(&p, w));
        w.part_key(button, "geist-authority");
    }
    fn call(self: &Rc<Self>, w: &mut World, name: &str, fields: Value) {
        self.request(w, PREFIX, named(name, fields));
    }
    /// A request whose reply is a part of the status (a mark, a new thread, the accounts): it
    /// never replaces what the pages show; `done` takes the reply's visible status, or `None`
    /// when it failed (the status line says why) or stopped.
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
            return;
        }
        let id = w.run(Some(self.item), None, &spec);
        let p = self.clone();
        w.on_run_end(id, move |w, state| {
            w.forget_run(id);
            if !w.rt.signal_alive(p.status.id) {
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
            // A permission can arrive after this command read its response. Read the
            // latest status again if we skipped a watch update during the command.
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
                    p.accept(w, reply.clone());
                    w.set(p.status, "".into());
                }
                RunState::Failed(e) => w.set(p.status, e.clone()),
                _ => w.set(p.status, "Fiote request stopped".into()),
            }
        });
    }
    fn accept(self: &Rc<Self>, w: &mut World, snapshot: Arc<Status>) {
        let visible_change = self
            .data
            .borrow()
            .as_ref()
            .is_none_or(|old| old != &snapshot);
        let record = text(&snapshot.visible, "record");
        // A thread no Fiote answers reports no record: its inspection is done all the same.
        if self.inspecting.get() && (record.is_empty() || record == *self.record.borrow()) {
            self.inspecting.set(false);
            w.report_operation(self.item, "inspect a Fiote");
        }
        // A thread's status names the Fiote it belongs to: what the thread's controls act for.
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
    /// Whether the Castle is shown in full now (its item is live), tracked: a hidden Castle asks
    /// the Cell for nothing and moves nothing. A memo, so zooming alone wakes nobody.
    fn shown(&self, w: &mut World) -> lince_content::reactive::Memo<bool> {
        let item = self.item;
        w.memo(move |w| w.item_demand(item).0 == lince_content::vocab::Lod::Live)
    }
    /// The local person's id from a status (`me`), when it names one.
    fn know_me(&self, w: &mut World, s: &Value) {
        let me = text(s, "me");
        if !me.is_empty() && w.peek(self.me).as_deref() != Some(me) {
            w.set(self.me, me.to_owned());
        }
    }
    /// Match the question's responder in this Cell, even when people share a name.
    pub fn is_local_person(&self, w: &mut World, participant: &str) -> bool {
        !participant.is_empty() && w.get(self.me) == participant
    }
    /// Settings → Providers: `/connect`, `/login` and a Record's account entry.
    pub fn open_account(self: &Rc<Self>, w: &mut World) {
        self.open_page(w, Page::Settings(Section::Providers));
    }
    /// Shows `page`; Settings remembers what it replaced, for its "←".
    fn open_page(self: &Rc<Self>, w: &mut World, page: Page) {
        let now = w.peek(self.page).unwrap_or(Page::NewThread);
        if let Page::Settings(section) = page {
            self.section.set(section);
            if !matches!(now, Page::Settings(_)) {
                self.before.set(now);
            }
        }
        if page == Page::NewThread && now != page {
            // Setup can change the speaker, including to a standalone agent
            // without an account. Wait for fresh status on return. Rebuilding
            // the same draft (for example, to translate it) keeps its controls.
            w.set(self.dashboards, None);
            w.set(self.accounts, Rc::new(Value::Null));
        }
        w.set(self.drawer, false);
        w.set(self.page, page);
    }
    /// Shows thread `thread` of Record `source` (empty: the Fiote's own) and marks it read.
    fn open_thread(self: &Rc<Self>, w: &mut World, source: &str, thread: &str) {
        self.source.replace(source.into());
        if *self.thread.borrow() != thread {
            self.thread.replace(thread.into());
            w.notify(self.target_changed.id);
        }
        w.notify(self.conversation.id);
        w.set(self.cursor, thread.to_owned());
        // Chosen in the drawer, which closes: the caret goes to the message field.
        if w.peek(self.drawer).unwrap_or(false) {
            self.focus.set(true);
        }
        self.open_page(w, Page::Conversation);
        self.mark(w, thread, None);
    }
    /// Marks thread `thread` read, and pins or unpins it.
    fn mark(self: &Rc<Self>, w: &mut World, thread: &str, pinned: Option<bool>) {
        if thread.is_empty() {
            return;
        }
        if pinned.is_none() {
            self.marking.replace(thread.into());
        }
        // Pin and Unpin show at once: the row moves, and the menu reads it, before the list's
        // next answer.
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
                // Not saved: the row says what it was.
                if p.pins.borrow_mut().remove(&id).is_some()
                    && let Some(was) = was
                {
                    p.pin_rows(w, &id, was);
                }
            },
        );
    }
    /// Shows thread `thread` pinned or not in the sidebar's rows.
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
    /// The desktop may still have a decision pending or an edit queued.
    fn interrupt_workspace(&self, w: &mut World, target: Option<(&str, &str)>) {
        if w.cell_source(self.item).is_none()
            && let Some(grants) = w.ext::<lince_component_hosts::FioteGrants>()
        {
            (grants.stop)(w, target);
        }
    }
    /// `/stop-all`: every Fiote reply, waiting run and outside access stops.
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
    /// Asks this computer's accounts for a page that offers their models.
    fn ask_accounts(self: &Rc<Self>, w: &mut World) {
        self.quiet(w, "Accounts", Value::Null, |p, w, reply| {
            if let Some(s) = reply {
                settings::update_accounts(p, w, &s["accounts"]);
            }
        });
    }
    /// The person writes in the shown thread, or stopped; nothing when their defaults say others
    /// do not see it.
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
    /// The strip above the shown thread's composer: what waits for the person, one at a time.
    /// `access` draws the workspace access the thread asked for, when it asked.
    pub fn asking(
        self: &Rc<Self>,
        w: &mut World,
        parent: NodeIdx,
        access: impl FnOnce(&mut World, NodeIdx),
    ) {
        strip::mount(self, w, parent, access);
    }
    /// The line under the last message: who is writing or working.
    pub fn activity_line(self: &Rc<Self>, w: &mut World, parent: NodeIdx) {
        conversation::activity(self, w, parent);
    }
    /// Stop beside Send while a Fiote replies: one reply stops at once, several open their names
    /// and Stop all.
    pub fn stop_button(self: &Rc<Self>, w: &mut World, parent: NodeIdx) {
        conversation::stop(self, w, parent);
    }
    /// A message author's face in the shown thread, `size` px.
    pub fn author_face(self: &Rc<Self>, w: &mut World, parent: NodeIdx, author: &str, size: f32) {
        faces::author(self, w, parent, author, size);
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
    /// The shown thread's outside access and its account-private details (Thread details).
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

    pub fn watch(self: &Rc<Self>, w: &mut World) {
        directories::listen(self, w);
        // A sign-in started in Settings finishes even if the person returns to chat.
        settings::poll(self, w);
        let panel = self.clone();
        let full = w.memo(move |w| {
            !matches!(
                w.get(panel.page),
                Page::Conversation | Page::NewThread
            )
        });
        let shown = self.shown(w);
        let panel = self.clone();
        w.effect(move |w| {
            let full = w.read(full);
            w.get(panel.target_changed);
            // Hidden, the Castle asks for nothing; shown again, it reads once more.
            if !w.read(shown) {
                return;
            }
            let (record, thread) = panel.target();
            let query = Watch {
                record,
                thread,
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
                        {
                            if p.busy.get() {
                                p.missed_update.set(true);
                            } else {
                                p.accept(w, status.clone());
                            }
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
        self.record.replace(record.into());
        w.notify(self.conversation.id);
        self.data.take();
        w.notify(self.redraw.id);
        w.notify(self.target_changed.id);
    }
    /// The frame: the sidebar (threads, or Settings' sections) and the page beside it. Below
    /// 680 px, and in the compact Sand, the sidebar is a drawer over the page.
    pub fn builder(self: &Rc<Self>) -> Builder {
        let p = self.clone();
        Rc::new(move |w, _, root| {
            let frame = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::row()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fill(1.))
                    .clip(),
                // Square, as the Castle's own frame around it: rounded corners would show it.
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
            let main = w.node(frame, NodeKind::Box, main_layout, Visual::NONE);
            keys(&p, w, root);
            let item = p.item;
            let compact = p.compact.get();
            let narrow = w.memo(move |w| compact || w.item_size(item)[0] < NARROW);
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
                    w.set_layout(side, shown.0);
                    w.set_layout(main, shown.1);
                });
            });
            // The drawer covers the page and takes the keyboard; Escape gives it back.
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
            // Empty, the status line takes no room under the composer.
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
                        let page = if w.read(narrow) {
                            sidebar::drawer_bar(&panel, w, body, "Sections")
                        } else {
                            body
                        };
                        settings::show(&panel, w, page, section, &shown);
                    }
                });
            });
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

/// Exercise the real controls, text shaping, layout and hit testing without a Cell.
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
