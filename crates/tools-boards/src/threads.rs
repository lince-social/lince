//! Threads (T1–T91), the core of this round: a Record's conversations as tabs, the shown thread's
//! messages in one continuous list, and a composer whose sends are shown at once.
//!
//! **Data.** Two live queries: the Record's threads ([`threads_query`], one row per thread, its
//! `head` the title) and the shown thread's messages ([`messages_query`], newest first: a window of
//! the newest 50 in full and keys for the rest; the window grows as the view nears the oldest
//! loaded message, T23 changed). A message row carries `body`, `author_name` and `message_state`
//! ("writing", "finished", "interrupted"); a streamed reply grows by text operations on its body,
//! so only its row is laid out again (`05aa` A).
//!
//! **Changed on the new core** (PARITY T): no "Older messages" button; a sent message appears at
//! once marked "sending" and a refusal returns its text to the composer with the reason; a new
//! thread's tab and a deletion are shown at once; Stop sits beside the composer while a reply is
//! written and says "stopping" at once.

use crate::kit;
use crate::outbox::{Action, Outbox, Outcome};
use lince_content::bus::{FieldId, RecordId, Request, RowKey, SubDemand, SubId};
use lince_content::list::{ListDef, RowBuilder};
use lince_content::reactive::{Memo, RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::{FieldBinding, World};
use std::rc::Rc;
use std::sync::Arc;

/// Messages fetched per page (T7).
pub const PAGE: u32 = 50;
/// Characters a message holds (T35).
pub const MESSAGE_MAX: usize = 65_536;
/// The fields of a message row.
pub const FIELDS: [&str; 3] = ["body", "author_name", "message_state"];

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

struct St {
    def: ThreadsDef,
    outbox: Rc<Outbox>,
    head: Option<FieldId>,
    body: Option<FieldId>,
    author: Option<FieldId>,
    state: Option<FieldId>,
    /// The threads shown: (row key, thread Record), without the deleted ones.
    threads: Memo<Vec<(RowKey, RecordId)>>,
    shown: Signal<Option<RecordId>>,
    /// Threads deleted here, hidden until the rows drop them.
    gone: Signal<Vec<RecordId>>,
    /// Threads created here and not yet in the rows: (action, title).
    creating: Signal<Vec<(u64, Arc<str>)>>,
    /// Messages sent and not yet in the rows: (action, thread, text).
    sending: Signal<Vec<(u64, RecordId, Arc<str>)>>,
    /// Messages deleted here, hidden until the rows drop them.
    deleted: Signal<Vec<RecordId>>,
    /// The newest messages asked for in full.
    window: Signal<u32>,
    status: Signal<Arc<str>>,
    /// The thread whose deletion the dialog asks about (T32).
    confirm: Signal<Option<RecordId>>,
    /// The message whose deletion is being confirmed (T21).
    confirm_message: Signal<Option<RecordId>>,
    /// The message being edited (T18).
    editing: Signal<Option<RecordId>>,
    /// A Stop asked for, until the reply stops (T76 changed).
    stopping: Signal<bool>,
    composer: std::cell::Cell<NodeIdx>,
}

impl St {
    fn text(&self, w: &mut World, r: RecordId, f: Option<FieldId>) -> Arc<str> {
        f.map_or_else(|| Arc::from(""), |f| w.cell(r, f).display())
    }

    /// Messages of the shown thread, oldest first: (row key, Record), without the deleted ones.
    fn messages(&self, w: &mut World) -> Vec<(RowKey, RecordId)> {
        let sub = self.def.messages;
        let keys = w.sub_keys(sub);
        let deleted = w.get(self.deleted);
        let recs = w.store.subs.get(&sub).map(|s| s.records.clone()).unwrap_or_default();
        keys.into_iter().rev().map(|k| (k, recs.get(&k).copied().unwrap_or(k))).filter(|(_, r)| !deleted.contains(r)).collect()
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

/// A Record's threads section under `parent`.
pub fn threads(w: &mut World, parent: NodeIdx, def: ThreadsDef, outbox: Rc<Outbox>) {
    let id = |n: &str| w.schema.id(n);
    let (head, body, author, state) = (id("head"), id("body"), id("author_name"), id("message_state"));
    if !w.store.subs.contains_key(&def.threads) {
        w.subscribe(def.threads, threads_query(def.record), SubDemand { live: true, window: 0..u32::MAX, fields: head.into_iter().collect::<Vec<_>>().into(), keys_only: false });
    }
    let gone = w.signal(Vec::<RecordId>::new());
    let tsub = def.threads;
    let threads = w.memo(move |w| {
        let keys = w.sub_keys(tsub);
        let g = w.get(gone);
        let recs = w.store.subs.get(&tsub).map(|s| s.records.clone()).unwrap_or_default();
        keys.into_iter().map(|k| (k, recs.get(&k).copied().unwrap_or(k))).filter(|(_, r)| !g.contains(r)).collect::<Vec<_>>()
    });
    let st = Rc::new(St {
        def,
        outbox,
        head,
        body,
        author,
        state,
        threads,
        shown: w.signal(None),
        gone,
        creating: w.signal(Vec::new()),
        sending: w.signal(Vec::new()),
        deleted: w.signal(Vec::new()),
        window: w.signal(PAGE),
        status: w.signal(Arc::from("")),
        confirm: w.signal(None),
        confirm_message: w.signal(None),
        editing: w.signal(None),
        stopping: w.signal(false),
        composer: std::cell::Cell::new(lince_content::rows::NIL),
    });
    let col = w.node(parent, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(8.0).gap(6.0), Visual { border: 1.0, border_colour: kit::ACCENT, ..Visual::NONE });
    let top = kit::row(w, col, 8.0);
    w.label(top, LayoutStyle::default().w(Sizing::Fill(1.0)), kit::text(20.0, kit::INK), "Threads");
    let s = st.clone();
    kit::button(w, top, "+", move |w| create_thread(w, &s));
    let s = st.clone();
    kit::status(w, col, move |w| w.get(s.status));
    tabs(w, col, &st);
    follow_threads(w, &st);
    page(w, col, &st);
    dialog(w, col, &st);
    receipts(w, &st);
}

/// "+": a thread "Thread N", its tab at once (T26, T27 changed).
fn create_thread(w: &mut World, st: &Rc<St>) {
    let mut titles: Vec<Arc<str>> = w.untrack(|w| w.read(st.threads)).into_iter().map(|(_, r)| st.text(w, r, st.head)).collect();
    titles.extend(w.peek(st.creating).unwrap_or_default().into_iter().map(|(_, t)| t));
    let title = next_title(&titles);
    let a = st.outbox.send(w, Action::CreateThread { record: st.def.record, title: title.clone() });
    let mut c = w.peek(st.creating).unwrap_or_default();
    c.push((a, title));
    w.set(st.creating, c);
}

/// The tabs (T4): one per thread, the shown one on the accent background, each with "×"; a tab
/// being created shows at once.
fn tabs(w: &mut World, col: NodeIdx, st: &Rc<St>) {
    let row = kit::row(w, col, 6.0);
    let s = st.clone();
    w.effect(move |w| {
        let threads = w.read(s.threads);
        let shown = w.get(s.shown);
        for (_, r) in threads {
            let tab = w.node(row, NodeKind::Box, LayoutStyle::row().gap(4.0).pad(4.0), Visual { fill: if shown == Some(r) { kit::SELECTED } else { kit::PANEL }, radius: 4.0, ..Visual::NONE });
            let s2 = s.clone();
            let s3 = s.clone();
            let t = kit::text_button(w, tab, LayoutStyle::default(), kit::text(14.0, kit::INK), move |w| {
                let t = s2.text(w, r, s2.head);
                if t.is_empty() { Arc::from("Thread") } else { t }
            }, move |w| w.set(s3.shown, Some(r)));
            w.semantics(t, Semantics { role: Role::Button, ..Default::default() });
            let s4 = s.clone();
            let x = kit::button(w, tab, "×", move |w| w.set(s4.confirm, Some(r)));
            // Named by its thread, so each "×" is found apart from the others and the dialog's.
            let title = s.text(w, r, s.head);
            w.semantics(x, Semantics { role: Role::Button, name: Some(format!("Delete {}", if title.is_empty() { "Thread" } else { &title }).into()), ..Default::default() });
        }
        for (_, title) in w.get(s.creating) {
            let tab = w.node(row, NodeKind::Box, LayoutStyle::row().pad(4.0), Visual { fill: kit::PANEL, radius: 4.0, ..Visual::NONE });
            kit::label(w, tab, 14.0, kit::MUTED, &title);
        }
    });
}

/// The shown thread: the first at the start, the first remaining when it leaves (T29); a thread
/// created here becomes the shown one when it arrives (T27). Its messages' query follows it.
fn follow_threads(w: &mut World, st: &Rc<St>) {
    let s = st.clone();
    w.effect(move |w| {
        let threads = w.read(s.threads);
        let shown = w.get(s.shown);
        if shown.is_none_or(|x| !threads.iter().any(|(_, r)| *r == x)) {
            w.set(s.shown, threads.first().map(|x| x.1));
        }
    });
    let s = st.clone();
    let asked: Rc<std::cell::RefCell<Option<(RecordId, u32)>>> = Rc::default();
    w.effect(move |w| {
        let (shown, window) = (w.get(s.shown), w.get(s.window));
        w.untrack(|w| {
            let sub = s.def.messages;
            let ids: Vec<FieldId> = [s.body, s.author, s.state].into_iter().flatten().collect();
            let demand = SubDemand { live: true, window: 0..window, fields: ids.into(), keys_only: false };
            match (shown, *asked.borrow()) {
                (Some(t), Some((a, _))) if a == t => w.store.out.push(Request::SetDemand { sub, demand }),
                (Some(t), _) => {
                    if w.store.subs.remove(&sub).is_some() {
                        w.store.out.push(Request::Unsubscribe { sub });
                    }
                    w.subscribe(sub, messages_query(t), demand);
                }
                (None, _) => {}
            }
            *asked.borrow_mut() = shown.map(|t| (t, window));
        });
    });
}

/// The shown thread's page (T5): the title's field, the messages, the composer and Stop.
fn page(w: &mut World, col: NodeIdx, st: &Rc<St>) {
    let title_slot = w.node(col, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)), Visual::NONE);
    let s = st.clone();
    w.effect(move |w| {
        let (Some(t), Some(h)) = (w.get(s.shown), s.head) else { return };
        // Renaming the shown thread, saved as typed (T28; DECISIONS B-25).
        let f = w.field(title_slot, LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0), kit::field_visual(), kit::text(14.0, kit::INK), FieldBinding::Cell { record: t, field: h }, false);
        w.semantics(f, Semantics { role: Role::TextInput, name: Some("Thread title".into()), ..Default::default() });
        if let Some(fs) = w.fields.get_mut(&f) {
            fs.field.max_chars = 256;
        }
        let save = w.bound_label(title_slot, LayoutStyle::default(), kit::text(12.0, kit::MUTED), move |w| {
            let status = w.save_status_tracked(t, h);
            let l = status.label();
            if l == "Saved" { Arc::from("") } else { Arc::from(l) }
        });
        w.semantics(save, Semantics { role: Role::Label, name: Some("Title save state".into()), ..Default::default() });
    });
    messages(w, col, st);
    composer(w, col, st);
}

/// The messages (T7–T25): one continuous list with measured heights, oldest at the top, kept
/// at its end as new content arrives when it was at its end; the window of full rows grows as
/// the view nears the oldest loaded message.
fn messages(w: &mut World, col: NodeIdx, st: &Rc<St>) {
    let s = st.clone();
    let rows = w.memo(move |w| {
        let mut v: Vec<(Option<RecordId>, Option<u64>)> = s.messages(w).into_iter().map(|(_, r)| (Some(r), None)).collect();
        let shown = w.get(s.shown);
        v.extend(w.get(s.sending).into_iter().filter(|x| Some(x.1) == shown).map(|x| (None, Some(x.0))));
        v
    });
    let s = st.clone();
    let build: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index: Signal<u32>| message_row(w, list, index, rows, &s));
    let estimate = |_: u32| 64.0;
    let list = w.list(col, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)), Visual { fill: kit::SURFACE, radius: 4.0, ..Visual::NONE }, ListDef { count: 0, row_h: 64.0, estimate: Some(&estimate) }, build);
    w.semantics(list, Semantics { role: Role::List, name: Some("Messages".into()), ..Default::default() });
    w.list_stick_end(list, true);
    w.effect(move |w| {
        let n = w.read(rows).len() as u32;
        w.set_list_count(list, n);
    });
}

/// One message (T11–T21): the author when it changes from the message above, the body (an
/// editor while "Edit" is on), "Edit", "Delete" with its confirmation, and its state.
fn message_row(w: &mut World, list: NodeIdx, index: Signal<u32>, rows: Memo<Vec<(Option<RecordId>, Option<u64>)>>, st: &Rc<St>) -> NodeIdx {
    let row = w.owner_node(list, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).pad(6.0).gap(4.0), Visual::NONE);
    let s = st.clone();
    w.effect(move |w| {
        let all = w.read(rows);
        let i = w.get(index) as usize;
        let Some(&(rec, pending)) = all.get(i) else { return };
        // A row in view beyond the newest messages asked for in full asks for the next page
        // (T23 changed): rows come into view by being built or rebound.
        let confirmed = all.iter().filter(|x| x.0.is_some()).count();
        if rec.is_some() && i < confirmed {
            let from_newest = (confirmed - 1 - i) as u32;
            let window = w.untrack(|w| w.peek(s.window).unwrap_or(PAGE));
            if from_newest >= window {
                w.set(s.window, (from_newest / PAGE + 1) * PAGE);
            }
        }
        match (rec, pending) {
            (Some(r), _) => {
                let name = s.text(w, r, s.author);
                let above = i.checked_sub(1).and_then(|j| all[j].0).map(|p| s.text(w, p, s.author));
                if above.as_deref() != Some(&*name) {
                    let n = if name.is_empty() { Arc::from("Unknown author") } else { name };
                    kit::label(w, row, 14.0, kit::INK, &n);
                }
                let editing = w.get(s.editing) == Some(r);
                if let (true, Some(b)) = (editing, s.body) {
                    let f = w.field(row, LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0), kit::field_visual(), kit::text(16.0, kit::INK), FieldBinding::Cell { record: r, field: b }, true);
                    w.semantics(f, Semantics { role: Role::TextInput, name: Some("Message text".into()), ..Default::default() });
                    w.set_focus(Some(f));
                } else {
                    let s2 = s.clone();
                    let body = w.bound_label(row, LayoutStyle::default().w(Sizing::Fill(1.0)), kit::text(15.0, kit::INK), move |w| s2.text(w, r, s2.body));
                    w.semantics(body, Semantics { role: Role::Label, ..Default::default() });
                }
                let bar = kit::row(w, row, 8.0);
                let s3 = s.clone();
                let e = kit::button(w, bar, "Edit", move |w| {
                    let cur = w.peek(s3.editing).flatten();
                    w.set(s3.editing, if cur == Some(r) { None } else { Some(r) });
                });
                w.semantics(e, Semantics { role: Role::Button, name: Some("Edit message".into()), ..Default::default() });
                let s4 = s.clone();
                let d = kit::button(w, bar, "Delete", move |w| w.set(s4.confirm_message, Some(r)));
                w.semantics(d, Semantics { role: Role::Button, name: Some("Delete message".into()), ..Default::default() });
                if w.get(s.confirm_message) == Some(r) {
                    kit::label(w, row, 13.0, kit::INK, "Delete this message Record?");
                    let c = kit::row(w, row, 8.0);
                    let s5 = s.clone();
                    kit::button(w, c, "Delete Record", move |w| {
                        let mut d = w.peek(s5.deleted).unwrap_or_default();
                        d.push(r);
                        w.set(s5.deleted, d);
                        w.set(s5.confirm_message, None);
                        w.delete_record(r);
                    });
                    let s6 = s.clone();
                    kit::button(w, c, "Cancel", move |w| w.set(s6.confirm_message, None));
                }
                let state = s.text(w, r, s.state);
                if &*state == "interrupted" {
                    kit::label(w, row, 12.0, kit::MUTED, "Interrupted");
                }
            }
            (None, Some(a)) => {
                let text = w.get(s.sending).into_iter().find(|x| x.0 == a).map_or_else(|| Arc::from(""), |x| x.2);
                let body = w.label(row, LayoutStyle::default().w(Sizing::Fill(1.0)), kit::text(15.0, kit::INK), &text);
                w.semantics(body, Semantics { role: Role::Label, ..Default::default() });
                kit::label(w, row, 12.0, kit::MUTED, "Sending…");
            }
            _ => {}
        }
    });
    w.semantics(row, Semantics { role: Role::ListItem, ..Default::default() });
    row
}

/// The composer (T34–T41): the field "Message" and "Send message"; Stop while a reply is being
/// written.
fn composer(w: &mut World, col: NodeIdx, st: &Rc<St>) {
    let row = kit::row(w, col, 6.0);
    let f = kit::input(w, row, "Message", MESSAGE_MAX);
    st.composer.set(f);
    let s = st.clone();
    kit::on_submit(w, f, move |w| send(w, &s));
    let s = st.clone();
    let b = kit::button(w, row, "↑", move |w| send(w, &s));
    w.semantics(b, Semantics { role: Role::Button, name: Some("Send message".into()), ..Default::default() });
    let slot = w.node(row, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
    let s = st.clone();
    w.effect(move |w| {
        let msgs = s.messages(w);
        let writing = msgs.iter().any(|&(_, r)| &*s.text(w, r, s.state) == "writing");
        if !writing {
            if w.untrack(|w| w.peek(s.stopping).unwrap_or(false)) {
                w.set(s.stopping, false);
            }
            return;
        }
        let s2 = s.clone();
        kit::bound_button(w, slot, "Stop", move |w| if w.get(s2.stopping) { Arc::from("Stopping…") } else { Arc::from("Stop") }, {
            let s3 = s.clone();
            move |w| {
                if let Some(t) = w.peek(s3.shown).flatten() {
                    s3.outbox.send(w, Action::Stop { thread: t });
                    w.set(s3.stopping, true);
                }
            }
        });
    });
}

/// Send (T37–T41 changed): the message shows at once as "Sending…" and the field empties; a
/// blank message is not sent.
fn send(w: &mut World, st: &Rc<St>) {
    let f = st.composer.get();
    let text = kit::field_text(w, f);
    let Some(thread) = w.peek(st.shown).flatten() else { return };
    if text.is_empty() {
        return;
    }
    let a = st.outbox.send(w, Action::CreateMessage { thread, body: text.as_str().into() });
    let mut v = w.peek(st.sending).unwrap_or_default();
    v.push((a, thread, text.as_str().into()));
    w.set(st.sending, v);
    kit::set_field_text(w, f, "");
    w.set(st.status, Arc::from(""));
}

/// Receipts: a sent message stays "Sending…" until its row arrives; a refusal returns its text
/// to the composer, before anything typed meanwhile, with "Not sent: {reason}". A created thread
/// waits for its row and becomes the shown thread; a refused one leaves with its reason.
fn receipts(w: &mut World, st: &Rc<St>) {
    let s = st.clone();
    w.effect(move |w| {
        let sending = w.get(s.sending);
        let mut keep = Vec::new();
        for (a, t, text) in sending.iter().cloned() {
            let arrived = s.messages(w).iter().any(|&(_, r)| s.text(w, r, s.body) == text);
            match s.outbox.outcome(w, a) {
                Some(Outcome::Refused(m)) => {
                    let f = s.composer.get();
                    let typed = kit::field_text(w, f);
                    let back = if typed.is_empty() { text.to_string() } else { format!("{text} {typed}") };
                    w.untrack(|w| kit::set_field_text(w, f, &back));
                    w.set(s.status, Arc::from(format!("Not sent: {m}")));
                }
                Some(Outcome::Accepted(_)) if arrived => {}
                None if arrived => {}
                _ => keep.push((a, t, text)),
            }
        }
        if keep.len() != sending.len() {
            w.set(s.sending, keep);
        }
        let creating = w.get(s.creating);
        let threads = w.read(s.threads);
        let mut still = Vec::new();
        for (a, title) in creating.iter().cloned() {
            let found = threads.iter().find(|&&(_, r)| s.text(w, r, s.head) == title).map(|x| x.1);
            match (s.outbox.outcome(w, a), found) {
                (Some(Outcome::Refused(m)), _) => {
                    w.set(s.status, m);
                }
                (_, Some(r)) => {
                    w.set(s.shown, Some(r));
                    w.untrack(|w| w.set_focus(Some(s.composer.get())));
                }
                _ => still.push((a, title)),
            }
        }
        if still.len() != creating.len() {
            w.set(s.creating, still);
        }
    });
}

/// The deletion question of a thread (T32, T33 changed): "Delete thread" removes it at once.
fn dialog(w: &mut World, col: NodeIdx, st: &Rc<St>) {
    let slot = w.node(col, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)), Visual::NONE);
    let s = st.clone();
    w.effect(move |w| {
        let Some(t) = w.get(s.confirm) else { return };
        let b = w.node(slot, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).pad(10.0).gap(6.0), Visual { fill: kit::PANEL, border: 1.0, border_colour: kit::ACCENT, radius: 6.0, shadow: None });
        kit::label(w, b, 15.0, kit::INK, "Delete this thread?");
        kit::label(w, b, 13.0, kit::INK, "This removes the thread and its conversation from this Record.");
        let r = kit::row(w, b, 8.0);
        let s2 = s.clone();
        let cancel = kit::button(w, r, "Cancel", move |w| w.set(s2.confirm, None));
        let s3 = s.clone();
        kit::button(w, r, "Delete thread", move |w| {
            let mut g = w.peek(s3.gone).unwrap_or_default();
            g.push(t);
            w.set(s3.gone, g);
            w.set(s3.confirm, None);
            w.delete_record(t);
        });
        let s4 = s.clone();
        w.rows.handlers.entry(cancel).or_default().key = Some(Rc::new(move |w: &mut World, _n, ks, _r| {
            if ks == lince_content::text::keys::keysym::ESCAPE {
                w.set(s4.confirm, None);
                true
            } else {
                false
            }
        }));
        w.set_focus(Some(cancel));
    });
}
