//! Threads (T1–T91): a Record's conversations as tabs, the shown thread's messages in one
//! continuous list, and a composer whose sends are shown at once.
//!
//! **Data.** Two live queries: the Record's threads ([`threads_query`], one row per thread: its
//! `head` the title, its `privacy` "private" for a private conversation) and the shown thread's
//! messages ([`messages_query`], newest first: a window of the newest 50 in full and keys for the
//! rest; the window grows as the view nears the oldest loaded message, T23 changed). A message row
//! carries `body`, `author_name`, `message_state` ("writing", "finished", "interrupted"), its
//! content `parts`, an agent's `plan`, a tool call (`tool`, `transcript`), the Records it names
//! (`mentions`) and a private message's `delivery` ([`FIELDS`]); a streamed reply grows by text
//! operations on its body, so only its last block is laid out again (`05aa` A).
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`composer`] | the composer: sends, mentions, drafts, Stop |
//! | [`tools`] | the message tools panel |
//! | [`message`] | one message: body, parts, plan, tool call and transcript, edit and delete |
//! | [`mentions`], [`parts`], [`drafts`] | their models, plain data |
//!
//! **Changed from the earlier threads** (PARITY T): no "Older messages" button; a sent message appears at
//! once marked "sending" and a refusal returns its text to the composer with the reason; a new
//! thread's tab and a deletion are shown at once; Stop sits beside the composer while a reply is
//! written and says "stopping" at once; a step's status and a question's answer show at once.

mod composer;
pub mod drafts;
pub mod mentions;
mod message;
pub mod parts;
mod tools;

use crate::kit;
use crate::outbox::{Outbox, Outcome};
use lince_content::bus::{FieldId, RecordId, Request, RowKey, SubDemand, SubId};
use lince_content::list::{ListDef, RowBuilder};
use lince_content::reactive::{EventName, Memo, RtExt, ScopeId, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::World;
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The Program supplies a Fiote conversation for the selected thread. Its status is requested
/// only while the account controls or the command chooser are open.
#[expect(
    clippy::type_complexity,
    reason = "a host's callback, spelled where it is installed"
)]
pub struct AgentHost(
    pub Rc<dyn Fn(&mut World, ItemId, RecordId, RecordId) -> Option<Rc<dyn ThreadAgent>>>,
);
pub trait ThreadAgent {
    fn workspace_access(&self, _w: &mut World, _parent: NodeIdx) {}
    fn workspace_turn(&self, _w: &mut World, _stop: bool) {}
    fn watch(&self, w: &mut World);
    fn controls(&self, w: &mut World, parent: NodeIdx);
    fn commands(&self, w: &mut World) -> Vec<(String, String, String, String)>;
    fn account(&self, w: &mut World);
    /// `/connect`, and `/login` as before: where a provider is connected.
    fn connect(&self, w: &mut World) {
        self.account(w);
    }
    /// `/stop-all`: every reply, waiting run, agent session and outside access stops.
    fn stop_all(&self, _w: &mut World) {}
    /// The person is writing in this thread's message field (at most every 3 s while they type),
    /// or stopped (`false`: sent, left the field or emptied it).
    fn writing(&self, _w: &mut World, _writing: bool) {}
    /// The single-thread view's To line above the message field: who the next message addresses.
    fn recipients(&self, _w: &mut World, _parent: NodeIdx) {}
    /// The single-thread view's strip above the composer: what waits for the person's answer.
    fn asking(&self, _w: &mut World, _parent: NodeIdx) {}
    /// The single-thread view's line below the last message: who is writing or working now.
    fn activity(&self, _w: &mut World, _parent: NodeIdx) {}
    /// The single-thread view's Stop beside Send: `true` when the agent draws its own there (one
    /// reply, or the names and Stop all), and the thread's own Stop stays away.
    fn stop(&self, _w: &mut World, _parent: NodeIdx) -> bool {
        false
    }
    /// The single-thread view's face of a message's author, `size` px; none for one's own.
    fn face(&self, _w: &mut World, _parent: NodeIdx, _author: &str, _size: f32) {}
    /// When a message was written (`created_at`), in words for its author line; empty: none.
    fn when(&self, _at: &str) -> String {
        String::new()
    }
    /// The Castle knows which participant in this Cell is reading the thread.
    fn is_local_person(&self, _w: &mut World, _participant: &str) -> bool {
        false
    }
    /// "Waits for Design" under message `message` while it waits for Fiotes to answer; empty when
    /// it does not. Tracked: the line follows the agent's state.
    fn waits(&self, _w: &mut World, _message: RecordId) -> String {
        String::new()
    }
    /// The names linked with @ in the message field now: they hear this message too.
    fn mentions(&self, _w: &mut World, _names: Vec<String>) {}
    /// The agent's own entries in the message tools (a voice conversation, for one).
    fn tools(&self, _w: &mut World, _parent: NodeIdx) {}
}
/// Messages fetched per page (T7).
pub const PAGE: u32 = 50;
/// Characters a message holds (T35), and a private one (T80).
pub const MESSAGE_MAX: usize = 65_536;
pub const PRIVATE_MAX: usize = 8_000;
/// The fields of a message row.
pub const FIELDS: [&str; 11] = [
    "body",
    "created_at",
    "author_name",
    "message_state",
    "parts",
    "plan",
    "tool",
    "transcript",
    "mentions",
    "delivery",
    "delivery_error",
];
/// Transcript entries shown (T74).
pub const TRANSCRIPT: u32 = 256;
/// The operation the tutorial sees when a message is sent (T91).
pub const OP_SEND: &str = "send a message";

/// The live query of a Record's threads, oldest first (T6).
pub fn threads_query(record: RecordId) -> Arc<str> {
    crate::queries::BoardQuery::Threads { record }.to_query()
}

/// The live query of a thread's messages, newest first (T7).
pub fn messages_query(thread: RecordId) -> Arc<str> {
    crate::queries::BoardQuery::Messages { thread }.to_query()
}

/// The settings of a Record's threads section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThreadsDef {
    pub record: RecordId,
    pub threads: SubId,
    pub messages: SubId,
}

/// Field ids by name (`None` when the Program's catalogue does not name one).
#[derive(Clone, Copy)]
pub(crate) struct F {
    pub head: Option<FieldId>,
    pub slug: Option<FieldId>,
    pub privacy: Option<FieldId>,
    pub body: Option<FieldId>,
    pub author: Option<FieldId>,
    pub created: Option<FieldId>,
    pub state: Option<FieldId>,
    pub parts: Option<FieldId>,
    pub plan: Option<FieldId>,
    pub tool: Option<FieldId>,
    pub transcript: Option<FieldId>,
    pub mentions: Option<FieldId>,
    pub delivery: Option<FieldId>,
    pub delivery_error: Option<FieldId>,
}

/// A message sent and not yet in the rows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Sending {
    pub id: u64,
    pub thread: RecordId,
    pub draft: drafts::Draft,
}

/// What the section asked of the interface's picker (T47, T72).
pub(crate) enum Pick {
    Attach,
    /// Save an attachment: its bytes' fetch and where its outcome shows.
    Save {
        fetch: u64,
        status: Signal<Arc<str>>,
    },
}

/// The section's state.
pub(crate) struct St {
    pub def: ThreadsDef,
    pub item: ItemId,
    pub outbox: Rc<Outbox>,
    pub drafts: Rc<drafts::Drafts>,
    pub f: F,
    /// The threads shown: (row key, thread Record), without the deleted ones.
    pub threads: Memo<Vec<(RowKey, RecordId)>>,
    catalog: Option<lince_component_hosts::ThreadCatalog>,
    picked: Cell<bool>,
    pub shown: Signal<Option<RecordId>>,
    /// Whether the shown thread is a private conversation (T80).
    pub private: Memo<bool>,
    /// Threads deleted here, hidden until the rows drop them.
    pub gone: Signal<Vec<RecordId>>,
    /// Threads created here and not yet in the rows: (action, title).
    pub creating: Signal<Vec<(u64, Arc<str>)>>,
    pub sending: Signal<Vec<Sending>>,
    /// Messages deleted here, hidden until the rows drop them.
    pub deleted: Signal<Vec<RecordId>>,
    /// The newest messages asked for in full, and each thread's when it is not shown (T30).
    pub window: Signal<u32>,
    pub windows: RefCell<FxHashMap<RecordId, u32>>,
    pub status: Signal<Arc<str>>,
    /// The thread whose deletion the dialog asks about (T32, T75).
    pub confirm: Signal<Option<RecordId>>,
    /// The message whose deletion is being confirmed (T21).
    pub confirm_message: Signal<Option<RecordId>>,
    /// The message being edited (T18).
    pub editing: Signal<Option<RecordId>>,
    /// A Stop asked for, until the reply stops (T76 changed).
    pub stopping: Signal<bool>,
    /// Open transcripts: (tool-call message, transcript thread, its subscription) (T74).
    pub transcripts: Signal<Vec<(RecordId, RecordId, SubId)>>,
    pub composer: composer::Composer,
    agent: Signal<Option<Rc<dyn ThreadAgent>>>,
    agent_commands: Signal<bool>,
    pub pick: RefCell<Option<Pick>>,
    pub open_record: EventName,
    /// The section's scope: named events leave from it.
    pub scope: ScopeId,
    /// One thread shown alone ([`thread_view`]): no header, tabs, title save state, call bar or
    /// settings; the agent's To line, asking strip and activity line instead.
    pub single: bool,
    /// What runs when the thread shown alone is deleted from it.
    left: Option<Rc<dyn Fn(&mut World)>>,
}

impl St {
    pub fn text(&self, w: &mut World, r: RecordId, f: Option<FieldId>) -> Arc<str> {
        f.map_or_else(|| Arc::from(""), |f| w.cell(r, f).display())
    }

    pub fn ids(&self, w: &mut World, r: RecordId, f: Option<FieldId>) -> Vec<RecordId> {
        match f.map(|f| w.cell(r, f)) {
            Some(lince_content::bus::Value::Ids(v)) => v.to_vec(),
            _ => Vec::new(),
        }
    }

    /// Messages of the shown thread, oldest first: (row key, Record), without the deleted ones.
    pub fn messages(&self, w: &mut World) -> Vec<(RowKey, RecordId)> {
        let sub = self.def.messages;
        let keys = w.sub_keys(sub);
        let deleted = w.get(self.deleted);
        let recs = w
            .store
            .subs
            .get(&sub)
            .map(|s| s.records.clone())
            .unwrap_or_default();
        keys.into_iter()
            .rev()
            .map(|k| (k, recs.get(&k).copied().unwrap_or(k)))
            .filter(|(_, r)| !deleted.contains(r))
            .collect()
    }

    /// Asks every listener in the section's boundary to open `record` (T13, T61, `05e` §10).
    pub fn open(&self, w: &mut World, record: RecordId) {
        w.emit(self.scope, self.open_record, Rc::new(record));
    }
}

/// Ends a subscription if it is open. Its readers are told, so they track the signal its next
/// subscription (a re-issued query on the same id) uses.
pub(crate) fn unsubscribe(w: &mut World, sub: SubId) {
    if let Some(s) = w.store.subs.remove(&sub) {
        w.notify(s.signal);
        w.store.out.push(Request::Unsubscribe { sub });
    }
}

/// The lowest "Thread N" no thread of this Record uses (T26).
fn next_title(titles: &[Arc<str>]) -> Arc<str> {
    let mut n = 1u32;
    while titles.iter().any(|t| **t == format!("Thread {n}")) {
        n += 1;
    }
    format!("Thread {n}").into()
}

/// A Record's threads section under `parent`, in item `item`.
pub fn threads(
    w: &mut World,
    item: ItemId,
    parent: NodeIdx,
    def: ThreadsDef,
    outbox: Rc<Outbox>,
    drafts: Rc<drafts::Drafts>,
) {
    threads_at(w, item, parent, def, outbox, drafts, None, None, None);
}

/// The same conversation view opened at a particular thread. Selection waits for the first
/// page so an unloaded query cannot replace a saved tab with the first one.
#[expect(clippy::too_many_arguments, reason = "the parts of one threads view")]
#[expect(
    clippy::type_complexity,
    reason = "a host's callback, spelled where it is installed"
)]
pub fn threads_at(
    w: &mut World,
    item: ItemId,
    parent: NodeIdx,
    def: ThreadsDef,
    outbox: Rc<Outbox>,
    drafts: Rc<drafts::Drafts>,
    initial: Option<RecordId>,
    changed: Option<Rc<dyn Fn(&mut World, RecordId)>>,
    catalog: Option<lince_component_hosts::ThreadCatalog>,
) {
    let f = fields(w);
    if !w.store.subs.contains_key(&def.threads) {
        let fields: Vec<FieldId> = [f.head, f.privacy].into_iter().flatten().collect();
        w.subscribe(
            def.threads,
            threads_query(def.record),
            SubDemand {
                live: true,
                window: 0..u32::MAX,
                fields: fields.into(),
                keys_only: false,
            },
        );
    }
    let gone = w.signal(Vec::<RecordId>::new());
    let tsub = def.threads;
    let reported = catalog.clone();
    let threads = w.memo(move |w| {
        let keys = w.sub_keys(tsub);
        let g = w.get(gone);
        let recs = w
            .store
            .subs
            .get(&tsub)
            .map(|s| s.records.clone())
            .unwrap_or_default();
        let mut list: Vec<_> = keys
            .into_iter()
            .map(|k| (k, recs.get(&k).copied().unwrap_or(k)))
            .filter(|(_, r)| !g.contains(r))
            .collect();
        if let Some(reported) = &reported {
            let tasks = reported(w);
            list.reverse();
            for t in tasks.iter().rev() {
                if g.contains(&t.thread) {
                    continue;
                }
                list.retain(|(_, r)| *r != t.thread);
                list.insert(0, (t.thread, t.thread));
            }
        }
        list
    });
    let shown = w.signal(None::<RecordId>);
    let st = section(
        w,
        Section {
            item,
            def,
            outbox,
            drafts,
            f,
            threads,
            gone,
            shown,
            catalog,
            picked: initial.is_some(),
            left: None,
        },
    );
    let col = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .pad(8.0)
            .gap(6.0),
        Visual {
            border: 1.0,
            border_colour: kit::ACCENT,
            ..Visual::NONE
        },
    );
    let top = kit::header(w, col);
    w.label(
        top,
        LayoutStyle::default(),
        kit::text(20.0, kit::INK),
        "Threads",
    );
    let s = st.clone();
    if st.catalog.is_some() {
        control(w, top, LayoutStyle::row(), "New thread", move |w| {
            create_thread(w, &s)
        });
    } else {
        control(
            w,
            top,
            LayoutStyle::row()
                .fixed(28.0, 28.0)
                .align(Align::Centre, Align::Centre),
            "+",
            move |w| create_thread(w, &s),
        );
    }
    let s = st.clone();
    kit::status(w, col, move |w| w.get(s.status));
    tabs(w, col, &st);
    follow_threads(w, &st, initial);
    if let Some(changed) = changed {
        let shown = st.shown;
        w.effect(move |w| {
            if let Some(thread) = w.get(shown) {
                w.untrack(|w| changed(w, thread));
            }
        });
    }
    page(w, col, &st);
    dialog(w, col, &st);
    receipts(w, &st);
    let s = st.clone();
    w.on_cleanup(move |w| {
        for (_, _, sub) in w.peek(s.transcripts).unwrap_or_default() {
            unsubscribe(w, sub);
        }
        unsubscribe(w, s.composer.msub);
    });
}

/// One thread of `def.record` alone under `parent`: its messages and composer, without the
/// threads' header, tabs, title save state, call bar or "Fiote conversation settings". The host
/// draws its own header from the handle; the agent ([`AgentHost`]) gives the To line, the strip
/// that asks and the activity line. Deleting the thread from it runs `left`.
#[expect(clippy::too_many_arguments, reason = "the parts of one threads view")]
pub fn thread_view(
    w: &mut World,
    item: ItemId,
    parent: NodeIdx,
    def: ThreadsDef,
    outbox: Rc<Outbox>,
    drafts: Rc<drafts::Drafts>,
    thread: RecordId,
    left: Rc<dyn Fn(&mut World)>,
) -> lince_component_hosts::ThreadHandle {
    let f = fields(w);
    // The Record's threads keep the shown thread's title and privacy in the store, for the
    // host's title field.
    if !w.store.subs.contains_key(&def.threads) {
        let fields: Vec<FieldId> = [f.head, f.privacy].into_iter().flatten().collect();
        w.subscribe(
            def.threads,
            threads_query(def.record),
            SubDemand {
                live: true,
                window: 0..u32::MAX,
                fields: fields.into(),
                keys_only: false,
            },
        );
    }
    let gone = w.signal(Vec::<RecordId>::new());
    let threads = w.memo(move |w| {
        if w.get(gone).contains(&thread) {
            Vec::new()
        } else {
            vec![(thread, thread)]
        }
    });
    let shown = w.signal(Some(thread));
    let st = section(
        w,
        Section {
            item,
            def,
            outbox,
            drafts,
            f,
            threads,
            gone,
            shown,
            catalog: None,
            picked: true,
            left: Some(left),
        },
    );
    // No gaps of its own: a part that is empty (a status, the strip, a mention's links) takes no
    // room, so nothing stands blank under the composer; the parts space themselves.
    let col = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let s = st.clone();
    let status = kit::status(w, col, move |w| w.get(s.status));
    let said = st.status;
    composer::single::collapse(w, status, move |w| w.get(said).is_empty());
    follow_messages(w, &st);
    page(w, col, &st);
    dialog(w, col, &st);
    receipts(w, &st);
    let s = st.clone();
    w.on_cleanup(move |w| {
        if let Some(agent) = w.peek(s.agent).flatten() {
            agent.writing(w, false);
        }
        for (_, _, sub) in w.peek(s.transcripts).unwrap_or_default() {
            unsubscribe(w, sub);
        }
        unsubscribe(w, s.composer.msub);
    });
    let (s1, s2, s3, s4, s5) = (st.clone(), st.clone(), st.clone(), st.clone(), st.clone());
    lince_component_hosts::ThreadHandle {
        thread,
        delete: Rc::new(move |w: &mut World| w.set(s1.confirm, Some(thread))),
        submit: Rc::new(move |w: &mut World, text: &str| {
            kit::set_field_text(w, s2.composer.field.get(), text);
            composer::send(w, &s2);
        }),
        focus: Rc::new(move |w: &mut World| {
            let field = s3.composer.field.get();
            if w.rows.is_live(field) {
                w.focus_field(field);
            }
        }),
        open: Rc::new(move |w: &mut World, record| s4.open(w, record)),
        call: Rc::new(move |w: &mut World, parent| {
            crate::communication::call_bar(w, parent, thread)
        }),
        live_call: Rc::new(move |w: &mut World, parent| {
            crate::communication::call_line(w, parent, thread)
        }),
        draft: Rc::new(move |w: &mut World, text: &str| {
            let field = s5.composer.field.get();
            let Some(original) = w.field_text(field).map(str::to_owned) else {
                return;
            };
            let separator = if original.is_empty() || original.ends_with('\n') {
                ""
            } else {
                "\n\n"
            };
            kit::set_field_text(w, field, &format!("{original}{separator}{text}"));
            if w.rows.is_live(field) {
                w.set_focus(Some(field));
            }
        }),
    }
}

/// Field ids by name, from the Program's catalogue.
fn fields(w: &World) -> F {
    let id = |n: &str| w.schema.id(n);
    F {
        head: id("head"),
        slug: id("slug"),
        privacy: id("privacy"),
        body: id("body"),
        author: id("author_name"),
        created: id("created_at"),
        state: id("message_state"),
        parts: id("parts"),
        plan: id("plan"),
        tool: id("tool"),
        transcript: id("transcript"),
        mentions: id("mentions"),
        delivery: id("delivery"),
        delivery_error: id("delivery_error"),
    }
}

/// What a threads view starts from.
struct Section {
    item: ItemId,
    def: ThreadsDef,
    outbox: Rc<Outbox>,
    drafts: Rc<drafts::Drafts>,
    f: F,
    threads: Memo<Vec<(RowKey, RecordId)>>,
    gone: Signal<Vec<RecordId>>,
    shown: Signal<Option<RecordId>>,
    catalog: Option<lince_component_hosts::ThreadCatalog>,
    picked: bool,
    left: Option<Rc<dyn Fn(&mut World)>>,
}

/// The section's state, in the scope it is built in.
fn section(w: &mut World, s: Section) -> Rc<St> {
    let Section {
        item,
        def,
        outbox,
        drafts,
        f,
        threads,
        gone,
        shown,
        catalog,
        picked,
        left,
    } = s;
    let privacy = f.privacy;
    let private = w.memo(move |w| match (w.get(shown), privacy) {
        (Some(t), Some(p)) => &*w.cell(t, p).display() == "private",
        _ => false,
    });
    Rc::new(St {
        picked: Cell::new(picked),
        catalog,
        agent: w.signal(None),
        agent_commands: w.signal(false),
        def,
        item,
        outbox,
        drafts,
        f,
        threads,
        shown,
        private,
        gone,
        creating: w.signal(Vec::new()),
        sending: w.signal(Vec::new()),
        deleted: w.signal(Vec::new()),
        window: w.signal(PAGE),
        windows: RefCell::new(FxHashMap::default()),
        status: w.signal(Arc::from("")),
        confirm: w.signal(None),
        confirm_message: w.signal(None),
        editing: w.signal(None),
        stopping: w.signal(false),
        transcripts: w.signal(Vec::new()),
        composer: composer::Composer::new(w),
        pick: RefCell::new(None),
        open_record: w.rt.event_name(crate::assertions::view::OPEN_RECORD),
        scope: w.current_scope(),
        single: left.is_some(),
        left,
    })
}

/// "+": a thread "Thread N", its tab at once (T26, T27 changed).
fn create_thread(w: &mut World, st: &Rc<St>) {
    let mut titles: Vec<Arc<str>> = w
        .untrack(|w| w.read(st.threads))
        .into_iter()
        .map(|(_, r)| st.text(w, r, st.f.head))
        .collect();
    titles.extend(
        w.peek(st.creating)
            .unwrap_or_default()
            .into_iter()
            .map(|(_, t)| t),
    );
    let title = next_title(&titles);
    let a = st.outbox.send(
        w,
        crate::outbox::Action::CreateThread {
            record: st.def.record,
            title: title.clone(),
        },
    );
    let mut c = w.peek(st.creating).unwrap_or_default();
    c.push((a, title));
    w.set(st.creating, c);
}

/// A control of the threads, as the product's: a bordered button, 7 × 5 px padding, at least 30 px
/// tall, a 14 px label; `l` gives its size and alignment.
pub(crate) fn control(
    w: &mut World,
    parent: NodeIdx,
    l: LayoutStyle,
    s: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle {
            min: [
                l.min[0],
                l.min[1].max(30.0).min(match l.size[1] {
                    Sizing::Fixed(h) => h,
                    _ => f32::INFINITY,
                }),
            ],
            align: [l.align[0], Align::Centre],
            ..kit::pad_xy(l, 7.0, 5.0)
        },
        kit::button_visual(),
    );
    w.label(b, LayoutStyle::default(), kit::text(14.0, kit::INK), s);
    lince_controls::look::make_button(w, b, Some(s.into()), f);
    b
}

/// A borderless control (the composer's "↑", a message's "Edit" and "Delete").
pub(crate) fn bare_control(
    w: &mut World,
    parent: NodeIdx,
    l: LayoutStyle,
    size: f32,
    s: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(parent, NodeKind::Box, l, Visual::NONE);
    w.label(b, LayoutStyle::default(), kit::text(size, kit::INK), s);
    lince_controls::look::make_button(w, b, Some(s.into()), f);
    b
}

/// The tabs (T4, T88), as the product's: a row of tabs 6 px apart, each 32 px tall on the accent
/// when shown and on the panel background otherwise, holding the thread's title as an editor
/// (renaming it, T28; the keyboard in it shows its thread) and its "×"; a tab being created shows
/// at once. A Fiote's dashboard lists its conversations as buttons, at most 112 px of them.
fn tabs(w: &mut World, col: NodeIdx, st: &Rc<St>) {
    let row = if st.catalog.is_some() {
        let mut layout = LayoutStyle::column().w(Sizing::Fill(1.)).scroll_y().gap(6.);
        layout.max[1] = 112.;
        w.node(col, NodeKind::Scroll, layout, Visual::NONE)
    } else {
        w.node(
            col,
            NodeKind::Box,
            LayoutStyle::wrap().w(Sizing::Fill(1.0)).gaps(6.0, 6.0),
            Visual::NONE,
        )
    };
    w.semantics(
        row,
        Semantics {
            role: Role::TabList,
            name: Some("Threads".into()),
            ..Default::default()
        },
    );
    let s = st.clone();
    w.effect(move |w| {
        let threads = w.read(s.threads);
        let catalog = s.catalog.as_ref().map(|c| c(w)).unwrap_or_default();
        if s.catalog.is_some() && threads.is_empty() {
            kit::label(
                w,
                row,
                14.,
                kit::INK,
                "No conversations yet. Start a thread to message this Fiote.",
            );
        }
        for (_, r) in threads {
            let metadata = catalog.iter().find(|t| t.thread == r).cloned();
            let tab = w.node(
                row,
                NodeKind::Box,
                LayoutStyle::row()
                    .h(Sizing::Fixed(32.0))
                    .align(Align::Start, Align::Centre),
                Visual::NONE,
            );
            let s3 = s.clone();
            let pick = move |w: &mut World| {
                s3.picked.set(true);
                w.set(s3.shown, Some(r));
            };
            match (s.catalog.is_some(), s.f.head) {
                (false, Some(h)) => {
                    let f = w.field(
                        tab,
                        LayoutStyle {
                            min: [80.0, 0.0],
                            max: [200.0, f32::INFINITY],
                            ..LayoutStyle::default().h(Sizing::Fixed(32.0)).pad(4.0)
                        },
                        kit::field_visual(),
                        kit::text(14.0, kit::INK),
                        lince_content::world::FieldBinding::Cell {
                            record: r,
                            field: h,
                        },
                        false,
                    );
                    w.semantics(
                        f,
                        Semantics {
                            role: Role::TextInput,
                            name: Some("Thread title".into()),
                            ..Default::default()
                        },
                    );
                    if let Some(fs) = w.fields.get_mut(&f) {
                        fs.field.max_chars = 256;
                    }
                    let s4 = s.clone();
                    w.effect(move |w| {
                        if w.focus_tracked() == Some(f)
                            && w.untrack(|w| w.peek(s4.shown).flatten()) != Some(r)
                        {
                            w.untrack(|w| {
                                s4.picked.set(true);
                                w.set(s4.shown, Some(r));
                            });
                        }
                    });
                    w.on_click(
                        tab,
                        lince_content::rows::Action::Fn(Rc::new(move |w: &mut World, _| pick(w))),
                    );
                }
                _ => {
                    let s2 = s.clone();
                    let tab_size = LayoutStyle {
                        max: [210., 32.],
                        ..Default::default()
                    };
                    let t = kit::text_button(
                        w,
                        tab,
                        tab_size,
                        kit::text(14.0, kit::INK),
                        move |w| {
                            let t = s2.text(w, r, s2.f.head);
                            let name = metadata
                                .as_ref()
                                .map(|m| m.title.as_str())
                                .filter(|s| !s.is_empty())
                                .unwrap_or(if t.is_empty() { "Thread" } else { &t });
                            if metadata.as_ref().is_some_and(|m| m.working) {
                                format!("{name} · Working").into()
                            } else {
                                name.into()
                            }
                        },
                        pick,
                    );
                    let shown = s.shown;
                    w.effect(move |w| {
                        let selected = w.get(shown) == Some(r);
                        w.semantics(
                            t,
                            Semantics {
                                role: Role::Tab,
                                selected: Some(selected),
                                ..Default::default()
                            },
                        );
                    });
                }
            }
            let s4 = s.clone();
            let x = control(
                w,
                tab,
                LayoutStyle::row()
                    .fixed(28.0, 32.0)
                    .align(Align::Centre, Align::Centre),
                "×",
                move |w| w.set(s4.confirm, Some(r)),
            );
            let s5 = s.clone();
            let editor_tab = s.catalog.is_none();
            w.effect(move |w| {
                let selected = w.get(s5.shown) == Some(r);
                w.set_visual(
                    tab,
                    Visual {
                        fill: if selected {
                            kit::ACCENT
                        } else {
                            kit::BACKGROUND
                        },
                        ..Visual::NONE
                    },
                );
                let title = s5.text(w, r, s5.f.head);
                let title: &str = if title.is_empty() { "Thread" } else { &title };
                w.semantics(
                    x,
                    Semantics {
                        role: Role::Button,
                        name: Some(format!("Delete {title}").into()),
                        ..Default::default()
                    },
                );
                if editor_tab {
                    w.semantics(
                        tab,
                        Semantics {
                            role: Role::Tab,
                            name: Some(title.into()),
                            selected: Some(selected),
                            ..Default::default()
                        },
                    );
                }
            });
        }
        for (_, title) in w.get(s.creating) {
            let tab = w.node(
                row,
                NodeKind::Box,
                LayoutStyle::row()
                    .h(Sizing::Fixed(32.0))
                    .pad(4.0)
                    .align(Align::Start, Align::Centre),
                Visual {
                    fill: kit::BACKGROUND,
                    ..Visual::NONE
                },
            );
            kit::label(w, tab, 14.0, kit::INK, &title);
        }
    });
}

/// The shown thread: the first at the start, the first remaining when it leaves (T29); a thread
/// created here becomes the shown one when it arrives (T27). Its messages' query follows it, with
/// the window it had (T30).
fn follow_threads(w: &mut World, st: &Rc<St>, initial: Option<RecordId>) {
    let mut initial = initial;
    let mut running = None;
    let s = st.clone();
    w.effect(move |w| {
        let threads = w.read(s.threads);
        let shown = w.get(s.shown);
        if !threads.is_empty()
            && let Some(thread) = initial.take()
            && threads.iter().any(|(_, r)| *r == thread)
        {
            w.set(s.shown, Some(thread));
            return;
        }
        if let Some(catalog) = &s.catalog {
            let working = catalog(w).into_iter().find(|t| t.working).map(|t| t.thread);
            if working != running
                && !s.picked.get()
                && let Some(t) = working
            {
                running = working;
                w.set(s.shown, Some(t));
                return;
            }
            running = working;
        }
        if shown.is_none_or(|x| !threads.iter().any(|(_, r)| *r == x)) {
            w.set(s.shown, threads.first().map(|x| x.1));
        }
    });
    follow_messages(w, st);
}

/// The shown thread's messages' query follows it, with the window it had (T30).
fn follow_messages(w: &mut World, st: &Rc<St>) {
    let s = st.clone();
    let asked: Rc<Cell<Option<RecordId>>> = Rc::default();
    w.effect(move |w| {
        let (shown, window) = (w.get(s.shown), w.get(s.window));
        w.untrack(|w| {
            let sub = s.def.messages;
            let ids: Vec<FieldId> = [
                s.f.body,
                s.f.author,
                s.f.created,
                s.f.state,
                s.f.parts,
                s.f.plan,
                s.f.tool,
                s.f.transcript,
                s.f.mentions,
                s.f.delivery,
                s.f.delivery_error,
            ]
            .into_iter()
            .flatten()
            .collect();
            match (shown, asked.get()) {
                (Some(t), Some(a)) if a == t => {
                    s.windows.borrow_mut().insert(t, window);
                    w.store.out.push(Request::SetDemand {
                        sub,
                        demand: SubDemand {
                            live: true,
                            window: 0..window,
                            fields: ids.into(),
                            keys_only: false,
                        },
                    });
                }
                (Some(t), _) => {
                    let win = s.windows.borrow().get(&t).copied().unwrap_or(PAGE);
                    if win != window {
                        w.set(s.window, win);
                    }
                    unsubscribe(w, sub);
                    w.subscribe(
                        sub,
                        messages_query(t),
                        SubDemand {
                            live: true,
                            window: 0..win,
                            fields: ids.into(),
                            keys_only: false,
                        },
                    );
                }
                (None, _) => {}
            }
            asked.set(shown);
        });
    });
}

/// The shown thread's page (T5): the title's field, the messages, the composer. A thread shown
/// alone has its host's header instead of the title's save state, call bar and settings.
fn page(w: &mut World, col: NodeIdx, st: &Rc<St>) {
    if st.single {
        if let Some(host) = w.ext::<AgentHost>() {
            let s = st.clone();
            w.effect(move |w| {
                let thread = w.get(s.shown);
                let provider =
                    thread.and_then(|thread| (host.0)(w, s.item, s.def.record, thread));
                w.set_always(s.agent, provider.clone());
                let Some(provider) = provider else { return };
                let commands = s.agent_commands;
                w.effect(move |w| {
                    if w.get(commands) {
                        provider.watch(w);
                    }
                });
            });
        }
        messages(w, col, st);
        composer::composer(w, col, st);
        return;
    }
    let title_slot = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let s = st.clone();
    w.effect(move |w| {
        let (Some(t), Some(h)) = (w.get(s.shown), s.f.head) else {
            return;
        };
        let save = w.bound_label(
            title_slot,
            LayoutStyle::default(),
            kit::text(12.0, kit::INK),
            move |w| {
                let status = w.save_status_tracked(t, h);
                let l = status.label();
                if l == "Saved" {
                    Arc::from("")
                } else {
                    Arc::from(l)
                }
            },
        );
        w.semantics(
            save,
            Semantics {
                role: Role::Label,
                name: Some("Title save state".into()),
                ..Default::default()
            },
        );
    });
    let bar = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let s = st.clone();
    w.effect(move |w| {
        if let Some(t) = w.get(s.shown) {
            crate::communication::call_bar(w, bar, t);
            if let Some(catalog) = &s.catalog {
                let row = kit::row(w, bar, 4.);
                let open = s.clone();
                kit::button(w, row, "Open thread Record", move |w| open.open(w, t));
                if let Some(task) = catalog(w)
                    .iter()
                    .find(|m| m.thread == t)
                    .and_then(|m| m.task)
                {
                    let open = s.clone();
                    kit::button(w, row, "Open task Record", move |w| open.open(w, task));
                }
            }
        }
    });
    if let Some(host) = w.ext::<AgentHost>() {
        let s = st.clone();
        w.effect(move |w| {
            let thread = w.get(s.shown);
            let provider = thread.and_then(|thread| (host.0)(w, s.item, s.def.record, thread));
            w.set_always(s.agent, provider.clone());
            let Some(provider) = provider else { return };
            provider.workspace_access(w, col);
            let open = w.signal(false);
            kit::button(w, bar, "Fiote conversation settings", move |w| {
                let active = w.peek(open).unwrap_or(false);
                w.set(open, !active);
            });
            let view = provider.clone();
            let commands = s.agent_commands;
            w.effect(move |w| {
                let settings = w.get(open);
                let chooser = w.get(commands);
                if settings || chooser {
                    view.watch(w);
                }
            });
            w.effect(move |w| {
                if w.get(open) {
                    provider.controls(w, bar);
                }
            });
        });
    }
    messages(w, col, st);
    composer::composer(w, col, st);
}

/// Steps of one native workspace reply share a disclosure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    Message(RecordId),
    Steps { ids: Rc<[RecordId]>, retries: usize },
    Sending(u64),
}

impl Row {
    fn messages(&self) -> usize {
        match self {
            Self::Message(_) => 1,
            Self::Steps { ids, .. } => ids.len(),
            Self::Sending(_) => 0,
        }
    }
}

/// Read back from a confirmed workspace change. A rejected attempt stays
/// visible on its own until its matching retry succeeds in this run of steps.
#[derive(Default)]
struct StepRun {
    reply: String,
    retries: rustc_hash::FxHashSet<String>,
}

impl StepRun {
    fn preceding(&mut self, step: &str) -> Option<(String, bool)> {
        let v: serde_json::Value = serde_json::from_str(step).ok()?;
        if let Some(id) = v["workspace_recheck"].as_str() {
            return self.retries.remove(id).then(|| (self.reply.clone(), true));
        }
        let reply = v["workspace_reply"].as_str()?;
        if self.reply != reply {
            self.retries.clear();
            self.reply = reply.to_owned();
        }
        if let Some(ids) = v["workspace_retries"].as_array() {
            for id in ids.iter().filter_map(serde_json::Value::as_str) {
                self.retries.insert(id.to_owned());
            }
        }
        Some((reply.to_owned(), false))
    }
}

/// Waiting, an unresolved failure, a diff or another speaker breaks the
/// group. Every step keeps its own Record, status, actions and transcript.
fn group_steps(messages: &[(RecordId, Option<String>, bool)]) -> Vec<Row> {
    messages
        .chunk_by(|a, b| a.1.is_some() && a.1 == b.1)
        .map(|group| match group {
            [(id, ..)] => Row::Message(*id),
            group => Row::Steps {
                ids: group.iter().map(|(id, ..)| *id).collect(),
                retries: group.iter().filter(|(_, _, retried)| *retried).count(),
            },
        })
        .collect()
}

/// The messages (T7–T25): one continuous list with measured heights, oldest at the top, kept
/// at its end as new content arrives when it was at its end; the window of full rows grows as
/// the view nears the oldest loaded message.
fn messages(w: &mut World, col: NodeIdx, st: &Rc<St>) {
    let s = st.clone();
    let rows = w.memo(move |w| {
        let visible = s
            .messages(w)
            .into_iter()
            // Fiote opens a reply before it knows whether the first thing
            // shown will be speech or a tool. Don't draw an empty author
            // above the tool, especially when two Fiotes answer together.
            .filter(|&(_, r)| {
                let f = s.f;
                !s.single
                    || &*s.text(w, r, f.state) != "writing"
                    || [f.body, f.parts, f.plan, f.tool, f.delivery]
                        .into_iter()
                        .any(|field| !s.text(w, r, field).is_empty())
            })
            .map(|(_, r)| r);
        let mut v = if s.single {
            let visible: Vec<_> = visible.collect();
            let mut run = StepRun::default();
            let mut keyed: Vec<_> = visible
                .into_iter()
                .rev()
                .map(|r| {
                    let step = s.text(w, r, s.f.tool);
                    if !step.is_empty()
                        && let Some((reply, retried)) = run.preceding(&step)
                    {
                        (r, Some(reply), retried)
                    } else {
                        run.retries.clear();
                        (r, None, false)
                    }
                })
                .collect();
            keyed.reverse();
            group_steps(&keyed)
        } else {
            visible.map(Row::Message).collect()
        };
        let shown = w.get(s.shown);
        v.extend(
            w.get(s.sending)
                .into_iter()
                .filter(|x| Some(x.thread) == shown)
                .map(|x| Row::Sending(x.id)),
        );
        v
    });
    let s = st.clone();
    let build: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index: Signal<u32>| {
        message::row(w, list, index, rows, &s)
    });
    let estimate = |_: u32| 64.0;
    let list = w.list(
        col,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0)),
        Visual::NONE,
        ListDef {
            count: 0,
            row_h: 64.0,
            estimate: Some(&estimate),
        },
        build,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("Messages".into()),
            ..Default::default()
        },
    );
    w.list_stick_end(list, true);
    if !st.single {
        w.effect(move |w| {
            let n = w.read(rows).len() as u32;
            w.set_list_count(list, n);
        });
        return;
    }
    let line = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let s = st.clone();
    w.effect(move |w| {
        if let Some(agent) = w.get(s.agent) {
            agent.activity(w, line);
        }
    });
    let newer = w.signal(false);
    let count = Cell::new(0u32);
    w.effect(move |w| {
        let n = w.read(rows).len() as u32;
        let before = count.replace(n);
        let end = w.untrack(|w| at_end(w, list));
        w.set_list_count(list, n);
        if end {
            w.set(newer, false);
        } else if before > 0 && n > before {
            w.set(newer, true);
        }
    });
    let slot = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.0))
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    w.effect(move |w| {
        if !w.get(newer) {
            return;
        }
        control(w, slot, LayoutStyle::row(), "New reply ↓", move |w| {
            let n = w.untrack(|w| w.read(rows)).len() as u32;
            if n > 0 {
                w.list_scroll_to(list, n - 1);
            }
            w.set(newer, false);
        });
    });
}

/// Whether list `list` shows its last rows.
fn at_end(w: &mut World, list: NodeIdx) -> bool {
    let offset = w.lists.get(&list).map_or(0.0, |l| l.offset);
    let view = w.rows.lbox[list as usize].h;
    let total = lince_content::list::content_size(w, list)[1];
    offset + view >= total - 24.0
}

/// Receipts: a sent message stays "Sending…" until its row arrives; a refusal returns its text
/// and attached items to the composer, before anything typed meanwhile, with "Not sent: {reason}".
/// A created thread waits for its row and becomes the shown thread; a refused one leaves with
/// its reason.
fn receipts(w: &mut World, st: &Rc<St>) {
    let s = st.clone();
    w.effect(move |w| {
        let sending = w.get(s.sending);
        let mut keep = Vec::new();
        for x in sending.iter() {
            let outcome = s.outbox.outcome(w, x.id);
            let listed = s.messages(w);
            // The Record it made, once listed; by its words only when the answer named none (a
            // picked @-mention is stored as a link, so the words differ).
            let arrived = match &outcome {
                Some(Outcome::Accepted(Some(id))) => listed.iter().any(|&(_, r)| r == *id),
                _ => {
                    let text = x.draft.text.trim();
                    listed.iter().any(|&(_, r)| {
                        s.text(w, r, s.f.body).trim() == text
                            || (!text.is_empty() && s.text(w, r, s.f.body).contains(text))
                    })
                }
            };
            match outcome {
                Some(Outcome::Refused(m)) => w.untrack(|w| composer::returned(w, &s, x, &m)),
                Some(Outcome::Accepted(_)) if arrived => {}
                None if arrived => {}
                _ => keep.push(x.clone()),
            }
        }
        if keep.len() != sending.len() {
            w.set(s.sending, keep);
        }
        let creating = w.get(s.creating);
        let threads = w.read(s.threads);
        let mut still = Vec::new();
        for (a, title) in creating.iter().cloned() {
            let found = threads
                .iter()
                .find(|&&(_, r)| s.text(w, r, s.f.head) == title)
                .map(|x| x.1);
            match (s.outbox.outcome(w, a), found) {
                (Some(Outcome::Refused(m)), _) => {
                    w.set(s.status, m);
                }
                (_, Some(r)) => {
                    w.set(s.shown, Some(r));
                    w.untrack(|w| w.set_focus(Some(s.composer.field.get())));
                }
                _ => still.push((a, title)),
            }
        }
        if still.len() != creating.len() {
            w.set(s.creating, still);
        }
    });
}

/// The deletion question of a thread (T32, T33 changed; a transcript's thread too, T75): "Delete
/// thread" removes it at once.
fn dialog(w: &mut World, _col: NodeIdx, st: &Rc<St>) {
    let open: Rc<std::cell::Cell<Option<lince_content::vocab::ItemId>>> =
        Rc::new(std::cell::Cell::new(None));
    let s = st.clone();
    let shown = open.clone();
    w.effect(move |w| {
        let asked = w.get(s.confirm);
        w.untrack(|w| {
            if let Some(item) = shown.take() {
                kit::close_dialog(w, item);
            }
            let Some(t) = asked else { return };
            let s = s.clone();
            let about = s.item;
            shown.set(kit::dialog(w, "Delete this thread?", about, move |w, b| {
                question(w, b, &s, t)
            }));
        });
    });
    w.on_cleanup(move |w| {
        if let Some(item) = open.take() {
            kit::close_dialog(w, item);
        }
    });
}

/// The deletion question's rows in card `b`, for thread `t`.
fn question(w: &mut World, b: NodeIdx, st: &Rc<St>, t: RecordId) {
    let s = st.clone();
    {
        kit::label(w, b, 22.0, kit::INK, "Delete this thread?");
        kit::label(
            w,
            b,
            14.0,
            kit::INK,
            "This removes the thread and its conversation from this Record.",
        );
        let r = b;
        let s2 = s.clone();
        let cancel = control(
            w,
            r,
            LayoutStyle::row().w(Sizing::Fill(1.0)),
            kit::tr(kit::Tr::Cancel),
            move |w| w.set(s2.confirm, None),
        );
        let s3 = s.clone();
        control(
            w,
            r,
            LayoutStyle::row().w(Sizing::Fill(1.0)),
            "Delete thread",
            move |w| {
                let mut g = w.peek(s3.gone).unwrap_or_default();
                g.push(t);
                w.set(s3.gone, g);
                w.set(s3.confirm, None);
                let open = w.peek(s3.transcripts).unwrap_or_default();
                if open.iter().any(|x| x.1 == t) {
                    for x in open.iter().filter(|x| x.1 == t) {
                        unsubscribe(w, x.2);
                    }
                    w.set(
                        s3.transcripts,
                        open.into_iter().filter(|x| x.1 != t).collect(),
                    );
                }
                w.delete_record(t);
                if let Some(left) = &s3.left {
                    left(w);
                }
            },
        );
        let s4 = s.clone();
        w.rows.handlers.entry(cancel).or_default().key =
            Some(Rc::new(move |w: &mut World, _n, ks, _r| {
                if ks == lince_content::text::keys::keysym::ESCAPE {
                    w.set(s4.confirm, None);
                    true
                } else {
                    false
                }
            }));
        w.set_focus(Some(cancel));
    }
}
