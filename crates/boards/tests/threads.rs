//! Threads (T1–T91) through the stage double and the test protocol.

mod common;

use common::{ops, patch, row, snapshot};
use lince_content::bus::{Body, Envelope, ListOp, Request, Row, Value};
use lince_content::harness::{StageDouble, Wait};
use lince_content::rows::Role;
use lince_content::text::keys::keysym;
use lince_content::vocab::{FileGrant, FileMode, FileScope, Lod};
use lince_content::world::ShellEvent;
use lince_boards::outbox::Action;
use lince_boards::threads::drafts::SavedDraft;
use lince_boards::threads::ThreadsDef;
use lince_boards::{Boards, Kind};
use std::rc::Rc;
use std::sync::Arc;

const THREADS: u32 = 90;
const MESSAGES: u32 = 91;

fn t(s: &str) -> Value {
    Value::Text(s.into())
}

fn message(r: u64, author: &str, body: &str, state: &str) -> Row {
    row(r, &[("body", t(body)), ("author_name", t(author)), ("message_state", t(state))])
}

/// Shows a thread as the product did: a press on its tab's title editor (the editor covers the
/// tab, so the press lands on it and the keyboard there shows the thread).
fn pick_tab(d: &mut StageDouble, name: &str) {
    let tab = d.find(Role::Tab, name).unwrap();
    let r = d.node_rect(tab).unwrap();
    assert!(d.click_at([r[0] + 12.0, r[1] + r[3] * 0.5]));
}

fn count(d: &StageDouble, role: Role, name: &str) -> usize {
    d.c.access.as_ref().map_or(0, |a| a.find_all(role, name).len())
}

fn build(d: &mut StageDouble, b: &Boards) {
    let def = ThreadsDef { record: 7, threads: THREADS, messages: MESSAGES };
    d.w().add_item(1, "Threads", b.builder(Kind::Threads(def)));
    d.place(1, [0.0, 0.0], [520.0, 900.0], Lod::Live);
    d.pump();
    d.attach();
}

fn place_with(d: &mut StageDouble, b: &Boards, threads: Vec<Row>, messages: Vec<Row>) {
    build(d, b);
    snapshot(d, THREADS, 1, threads);
    d.pump();
    snapshot(d, MESSAGES, 1, messages);
    d.pump();
}

fn place(d: &mut StageDouble, b: &Boards) {
    // Newest first: 303 is the newest.
    place_with(d, b, vec![row(201, &[("head", t("Thread 1"))]), row(202, &[("head", t("Planning"))])], vec![message(303, "Bo", "Reply", "finished"), message(302, "Ana", "Second", "finished"), message(301, "Ana", "Hello", "finished")]);
}

fn field_text(d: &StageDouble, name: &str) -> String {
    let f = d.find(Role::TextInput, name).expect("the field");
    d.c.w.field_text(f).unwrap_or("").to_string()
}

/// The subscription the boards opened for `query`.
fn sub_of(d: &StageDouble, query: &str) -> Option<u32> {
    d.c.w.store.out.iter().rev().find_map(|r| match r {
        Request::Subscribe { sub, query: q, .. } if &**q == query => Some(*sub),
        _ => None,
    })
}

#[test]
fn tabs_messages_and_authors_grouped() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub: THREADS, query, .. } if &**query == "threads of record 7")));
    // T4, T29, T88: a tab per thread in a tab list; the first shows, selected.
    d.wait(Wait::Visible(Role::Tab, "Thread 1".into()), 3).unwrap();
    d.wait(Wait::Visible(Role::Tab, "Planning".into()), 3).unwrap();
    assert!(d.find(Role::TabList, "Threads").is_some());
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub: MESSAGES, query, demand } if &**query == "messages of thread 201" && demand.window == (0..50))));
    // T7, T11, T12: oldest at the top; an author shows once for consecutive messages.
    d.wait(Wait::Visible(Role::Label, "Hello".into()), 3).unwrap();
    assert_eq!(count(&d, Role::Label, "Ana"), 1);
    assert_eq!(count(&d, Role::Label, "Bo"), 1);
    let (hello, reply) = (d.find(Role::Label, "Hello").unwrap(), d.find(Role::Label, "Reply").unwrap());
    assert!(d.node_rect(hello).unwrap()[1] < d.node_rect(reply).unwrap()[1]);
    assert_eq!(d.readable(reply).verdict, Ok(()));
    // T29: another tab shows its thread.
    pick_tab(&mut d, "Planning");
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub: MESSAGES, query, .. } if &**query == "messages of thread 202")));
}

#[test]
fn a_sent_message_shows_at_once_and_a_refusal_returns_its_text() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    // T37, T41 changed: shown at once as "Sending…", the field empties.
    d.click(Role::TextInput, "Message").unwrap();
    d.text("New message");
    d.press(keysym::RETURN);
    d.wait(Wait::Visible(Role::Label, "New message".into()), 3).unwrap();
    d.wait(Wait::Visible(Role::Label, "Sending…".into()), 3).unwrap();
    assert_eq!(field_text(&d, "Message"), "");
    let sent = b.outbox().take();
    assert!(matches!(&sent[0].1, Action::CreateMessage { thread: 201, body } if &**body == "New message"));
    // A second while the first is pending: sends overlap (T37 changed).
    d.text("Another");
    d.press(keysym::RETURN);
    let second = b.outbox().take();
    assert_eq!(second.len(), 1);
    // The first is refused: it leaves, its text returns to the composer with the reason.
    d.text("typed");
    common::receipt(&mut d, 900, sent[0].0, Some("Thread is not attached to this Record"));
    d.pump();
    assert!(d.find(Role::Label, "New message").is_none());
    assert_eq!(field_text(&d, "Message"), "New message typed", "before what was typed meanwhile");
    d.wait(Wait::Value(Role::Label, "Message status".into(), "Not sent: Thread is not attached to this Record".into()), 3).unwrap();
    // The second is accepted and arrives as a row: "Sending…" goes; one message.
    common::receipt(&mut d, 900, second[0].0, None);
    ops(&mut d, MESSAGES, 1, 2, 4, vec![ListOp::Insert { at: 0, key: 304, row: Some(Box::new(message(304, "You", "Another", "finished"))) }]);
    d.pump();
    d.wait(Wait::Absent(Role::Label, "Sending…".into()), 3).unwrap();
    assert_eq!(count(&d, Role::Label, "Another"), 1);
    // T36: Shift+Enter breaks the line; Ctrl+Enter sends nothing.
    d.press_key(keysym::RETURN, lince_content::vocab::Mods(lince_content::vocab::Mods::SHIFT));
    d.press_key(keysym::RETURN, lince_content::vocab::Mods(lince_content::vocab::Mods::CTRL));
    assert_eq!(field_text(&d, "Message"), "New message typed\n");
    assert!(b.outbox().take().is_empty());
    // T91: a send is an operation the tutorial sees.
    assert!(d.c.w.ops.done.iter().any(|(item, op)| *item == 1 && &**op == "send a message"));
}

#[test]
fn a_new_thread_shows_at_once_and_becomes_the_shown_one() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    // T26: the lowest "Thread N" not taken.
    d.click(Role::Button, "+").unwrap();
    d.wait(Wait::Visible(Role::Label, "Thread 2".into()), 3).unwrap();
    assert!(matches!(&b.outbox().take()[0].1, Action::CreateThread { record: 7, title } if &**title == "Thread 2"));
    // T27: when it arrives it becomes the shown thread.
    ops(&mut d, THREADS, 1, 2, 3, vec![ListOp::Insert { at: 2, key: 203, row: Some(Box::new(row(203, &[("head", t("Thread 2"))]))) }]);
    d.pump();
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub: MESSAGES, query, .. } if &**query == "messages of thread 203")));
}

/// The deletion question: its own element, modal over the output (T32, as the product's), which
/// the Stage would place; placed here by hand.
fn question(d: &mut StageDouble) {
    let q = d.find(Role::Dialog, "Delete this thread?").expect("the deletion question");
    let item = d.c.w.rows.item[q as usize];
    d.place(item, [0.0, 0.0], [1280.0, 800.0], Lod::Live);
    d.pump();
    d.wait(Wait::Visible(Role::Label, "Delete this thread?".into()), 3).unwrap();
}

#[test]
fn deleting_a_thread_or_a_message_is_shown_at_once() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    // T32, T33 changed: the question, then the tab leaves at once.
    d.click(Role::Button, "Delete Planning").unwrap();
    question(&mut d);
    // Over the output that shows the threads: declared in the workspace of their element (1).
    let q = d.c.w.rows.item[d.find(Role::Dialog, "Delete this thread?").unwrap() as usize];
    assert!(d.shell.iter().any(|r| matches!(r, lince_wire::ShellRequest::DeclareBeside { item, beside: 1, .. } if *item == q)), "declared beside the threads' element");
    d.wait(Wait::Focused(Role::Button, "Cancel".into()), 3).unwrap();
    d.click(Role::Button, "Delete thread").unwrap();
    assert!(d.find(Role::Tab, "Planning").is_none(), "its tab left at once");
    assert!(d.find(Role::Button, "Delete Thread 1").is_some(), "the other stays");
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Delete { .. })));
    // T21, T22 changed: a message's inline confirmation; it leaves at once.
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    d.click(Role::Button, "Delete message").unwrap();
    d.wait(Wait::Visible(Role::Label, "Delete this message Record?".into()), 3).unwrap();
    d.click(Role::Button, "Delete Record").unwrap();
    assert_eq!(count(&d, Role::Button, "Delete message"), 2);
}

#[test]
fn edit_opens_an_editor_on_the_body_and_stop_shows_while_a_reply_is_written() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    // T18: "Edit" puts the body in an editor holding the keyboard.
    d.click(Role::Button, "Edit message").unwrap();
    d.wait(Wait::Focused(Role::TextInput, "Message text".into()), 3).unwrap();
    // T43, T76 changed: a reply being written shows Stop beside the composer.
    ops(&mut d, MESSAGES, 1, 2, 4, vec![ListOp::Insert { at: 0, key: 305, row: Some(Box::new(message(305, "Fiote", "Thinking", "writing"))) }]);
    d.pump();
    d.click(Role::Button, "Stop").unwrap();
    d.wait(Wait::Visible(Role::Button, "Stop".into()), 3).unwrap();
    assert_eq!(d.c.w.text_of(d.find(Role::Button, "Stop").unwrap()).as_deref(), Some("Stopping…"));
    assert!(matches!(b.outbox().take().last().map(|x| x.1.clone()), Some(Action::Stop { thread: 201 })));
    // The reply streams its text and ends interrupted: Stop goes, the reply says so.
    patch(&mut d, MESSAGES, 2, 4, 305, "message_state", t("interrupted"));
    d.pump();
    d.wait(Wait::Absent(Role::Button, "Stop".into()), 3).unwrap();
    d.wait(Wait::Visible(Role::Label, "Interrupted".into()), 3).unwrap();
}

#[test]
fn older_messages_are_asked_for_as_the_view_reaches_them() {
    let (mut d, b) = common::setup();
    build(&mut d, &b);
    snapshot(&mut d, THREADS, 1, vec![row(201, &[("head", t("Thread 1"))])]);
    d.pump();
    // 120 messages: keys for all, the newest 50 in full (T7, T23 changed).
    let keys: Vec<u64> = (0..120u64).map(|k| 1000 + 119 - k).collect();
    let rows: Vec<Row> = keys.iter().take(50).map(|&k| message(k, "Ana", &format!("Message {k}"), "finished")).collect();
    d.c.bus.push_back(Envelope { stamp: 1, body: Body::Snapshot(Box::new(lince_content::bus::Snapshot { sub: MESSAGES, rev: 1, total: 120, keys: Arc::from(keys), window: 0..50, rows: Arc::from(rows) })) });
    d.pump();
    // The list opens at the newest; scrolled to the top, the oldest rows come into view and ask
    // for the next pages: no "Older messages" button.
    assert!(d.find(Role::Button, "Older messages").is_none());
    let list = d.find(Role::List, "Messages").unwrap();
    let r = d.node_rect(list).unwrap();
    d.wheel([r[0] + 20.0, r[1] + 20.0], -1.0e6);
    d.pump();
    let widened = d.c.w.store.out.iter().any(|q| matches!(q, Request::SetDemand { sub: MESSAGES, demand } if demand.window.end > 50));
    assert!(widened, "the window grew as the view reached older messages");
}

#[test]
fn mentions_search_take_and_send_as_links() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    d.click(Role::TextInput, "Message").unwrap();
    // T56, T57: "@" and a word ask a search of at most 12 Records.
    d.text("Hi @an");
    let sub = sub_of(&d, "mention records: an").expect("a mention search");
    d.wait(Wait::Value(Role::Label, "Record search".into(), "Searching Records…".into()), 3).unwrap();
    snapshot(&mut d, sub, 1, vec![row(40, &[("slug", t("ana")), ("head", t("Ana Lima"))]), row(41, &[("head", t("Andre"))])]);
    d.pump();
    // T58: "@{short name, else id} · {title}", the first selected.
    d.wait(Wait::Visible(Role::Button, "@ana · Ana Lima".into()), 3).unwrap();
    d.wait(Wait::Visible(Role::Button, "@41 · Andre".into()), 3).unwrap();
    assert_eq!(d.c.w.text_of(d.find(Role::Button, "@ana · Ana Lima").unwrap()).as_deref(), Some("› @ana · Ana Lima"));
    // T59: Down and Up wrap.
    d.press(keysym::DOWN);
    d.press(keysym::DOWN);
    assert_eq!(d.c.w.text_of(d.find(Role::Button, "@ana · Ana Lima").unwrap()).as_deref(), Some("› @ana · Ana Lima"), "wrapped back to the first");
    // T60: Enter takes it: "@ana " in place of the word, nothing sent, the field keeps the keyboard.
    d.press(keysym::RETURN);
    assert_eq!(field_text(&d, "Message"), "Hi @ana ");
    assert!(b.outbox().take().is_empty());
    d.wait(Wait::Absent(Role::List, "Record picker".into()), 3).unwrap();
    d.wait(Wait::Focused(Role::TextInput, "Message".into()), 3).unwrap();
    // T61: the mention is a link under the field.
    d.wait(Wait::Visible(Role::Button, "Open @ana".into()), 3).unwrap();
    // T59: Escape closes the picker for that text; typing on opens it again.
    d.text("and @b");
    assert!(sub_of(&d, "mention records: b").is_some());
    d.press(keysym::ESCAPE);
    d.wait(Wait::Absent(Role::List, "Record picker".into()), 3).unwrap();
    d.text("o");
    assert!(sub_of(&d, "mention records: bo").is_some(), "a changed word asks again");
    d.press(keysym::ESCAPE);
    d.text("!");
    // T62: the mention goes as a Record link the adapter writes.
    d.press(keysym::RETURN);
    let sent = b.outbox().take();
    assert!(matches!(&sent[0].1, Action::PostMessage { thread: 201, body, mentions, parts, literal: false } if &**body == "Hi @ana and @bo!" && mentions == &vec![(3, 7, 40)] && parts.is_empty()), "{:?}", sent[0].1);
    // A closed search says so.
    d.click(Role::TextInput, "Message").unwrap();
    d.text("@x");
    let sub = sub_of(&d, "mention records: x").unwrap();
    d.c.bus.push_back(Envelope { stamp: 5, body: Body::Closed { sub, reason: "this board query is not answered yet".into() } });
    d.pump();
    d.wait(Wait::Value(Role::Label, "Record search".into(), "Record search is disconnected.".into()), 3).unwrap();
}

#[test]
fn drafts_follow_their_thread_and_survive_a_rebuild_and_a_restart() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    d.click(Role::TextInput, "Message").unwrap();
    d.text("first draft");
    // T30: another thread has its own draft.
    pick_tab(&mut d, "Planning");
    assert_eq!(field_text(&d, "Message"), "");
    d.click(Role::TextInput, "Message").unwrap();
    d.text("second");
    pick_tab(&mut d, "Thread 1");
    assert_eq!(field_text(&d, "Message"), "first draft");
    // T84: both kept for the Program to save.
    let saved = b.drafts().saved();
    assert_eq!(saved.iter().map(|s| (s.thread, &*s.text)).collect::<Vec<_>>(), [(201, "first draft"), (202, "second")]);
    // The section released and built again finds its draft.
    d.w().release_item(1);
    d.pump();
    d.w().build_item(1);
    d.pump();
    d.attach();
    d.wait(Wait::Visible(Role::TextInput, "Message".into()), 3).unwrap();
    // Sending clears it.
    d.click(Role::TextInput, "Message").unwrap();
    d.press(keysym::RETURN);
    assert!(!b.drafts().saved().iter().any(|s| s.thread == 201));
    // After a restart the saved drafts come back (T84).
    let (mut d2, b2) = common::setup();
    let refused = b2.drafts().restore(d2.w(), vec![SavedDraft { thread: 201, text: "restored".into(), mentions: vec![], parts: vec![] }, SavedDraft { thread: 9, text: "x".repeat(70_000).into(), mentions: vec![], parts: vec![] }]);
    assert_eq!(refused, ["Saved draft text exceeds its size limit."]);
    place(&mut d2, &b2);
    assert_eq!(field_text(&d2, "Message"), "restored");
}

/// Clicks a control of the tools panel, scrolling the panel (it scrolls past 300 px, T45) until
/// the control can be pressed.
fn tool_click(d: &mut StageDouble, role: Role, name: &str) {
    for dy in [0.0, 40.0, 40.0, 40.0, 40.0, 40.0, 40.0, 40.0, 40.0, 40.0, 40.0, 40.0, 40.0, -600.0, 40.0, 40.0, 40.0, 40.0, 40.0, 40.0] {
        if dy != 0.0 {
            let panel = d.find(Role::Group, "Message tools").expect("the panel");
            let r = d.node_rect(panel).expect("its box");
            d.wheel([r[0] + 20.0, r[1] + 20.0], dy);
            d.pump();
        }
        if d.click(role, name).is_ok() {
            return;
        }
    }
    panic!("{name:?} cannot be pressed");
}

#[test]
fn the_tools_add_references_steps_questions_and_commands() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    // T45: "+" opens the panel; its expanded state is exposed.
    d.click(Role::Button, "Message tools").unwrap();
    d.wait(Wait::Visible(Role::Button, "Attach files".into()), 3).unwrap();
    // T51: a Record id becomes a record: reference.
    d.click(Role::TextInput, "Resource URL or Record UID").unwrap();
    d.text("r_abc");
    d.click(Role::Button, "Add reference").unwrap();
    d.wait(Wait::Visible(Role::Label, "r_abc · reference: record:r_abc".into()), 3).unwrap();
    // T66: each non-blank line a step.
    tool_click(&mut d, Role::TextInput, "Step list · one step per line");
    d.text("Draft\nReview");
    tool_click(&mut d, Role::Button, "Add step list");
    d.wait(Wait::Visible(Role::Label, "Draft\nReview".into()), 3).unwrap();
    // T68: a question for "me" with one required field.
    tool_click(&mut d, Role::Button, "Question form");
    tool_click(&mut d, Role::TextInput, "Question");
    d.text("Which size?");
    tool_click(&mut d, Role::Button, "Add required field");
    d.wait(Wait::Visible(Role::Label, "Field · Text".into()), 3).unwrap();
    tool_click(&mut d, Role::Button, "Add question to draft");
    d.wait(Wait::Visible(Role::Label, "Question for me: Which size?".into()), 3).unwrap();
    // T53: "Remove" takes an item away.
    tool_click(&mut d, Role::Button, "Remove 2");
    d.wait(Wait::Absent(Role::Label, "Draft\nReview".into()), 3).unwrap();
    // T63, T64: a command goes in front of the text.
    tool_click(&mut d, Role::Button, "Commands");
    tool_click(&mut d, Role::Button, "login · Lince");
    assert_eq!(field_text(&d, "Message"), "/login ");
    // T65: literal text sends the text as a plain text part.
    tool_click(&mut d, Role::Button, "Literal text");
    d.wait(Wait::Visible(Role::Button, "Literal text".into()), 3).unwrap();
    assert_eq!(d.c.w.text_of(d.find(Role::Button, "Literal text").unwrap()).as_deref(), Some("Literal text: on"));
    d.click(Role::TextInput, "Message").unwrap();
    d.text("go");
    d.press(keysym::RETURN);
    let sent = b.outbox().take();
    let Action::PostMessage { parts, literal, body, .. } = &sent.last().unwrap().1 else { panic!("a post: {sent:?}") };
    assert!(*literal && body.is_empty());
    let kinds: Vec<&str> = parts.iter().map(|p| p["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["text", "reference", "question"]);
    assert_eq!(parts[0]["text"], "/login go");
    // A private conversation offers attaching only (T54).
    let (mut d, b) = common::setup();
    place_with(&mut d, &b, vec![row(201, &[("head", t("Ana")), ("privacy", t("private"))])], vec![message(301, "Ana", "Hi", "finished")]);
    d.click(Role::Button, "Message tools").unwrap();
    d.wait(Wait::Visible(Role::Button, "Attach files".into()), 3).unwrap();
    assert!(d.find(Role::Button, "Add reference").is_none() && d.find(Role::Button, "Commands").is_none());
}

#[test]
fn files_are_attached_through_the_interfaces_picker() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    // A picker that opens (the workspace components install one in the Program).
    d.w().set_file_picker(Rc::new(|_, _| Some(77)));
    d.click(Role::Button, "Message tools").unwrap();
    d.click(Role::Button, "Attach files").unwrap();
    d.w().shell_event(&ShellEvent::FileGranted { item: 1, grants: vec![FileGrant { source: "file:00ff".into(), name: "notes.txt".into(), mode: FileMode::Read, scope: FileScope::File }] });
    d.pump();
    let id = d.c.w.store.out.iter().find_map(|r| match r {
        Request::Fetch { id, source, .. } if &**source == "file:00ff" => Some(*id),
        _ => None,
    });
    let id = id.expect("the granted file is read");
    // T39: sending waits for the files to load.
    d.click(Role::TextInput, "Message").unwrap();
    d.text("see file");
    d.press(keysym::RETURN);
    d.wait(Wait::Value(Role::Label, "Message status".into(), "Wait for the selected files to finish loading.".into()), 3).unwrap();
    d.c.bus.push_back(Envelope { stamp: 2, body: Body::Fetched { id, result: Ok(Arc::from(&b"hello"[..])) } });
    d.pump();
    d.wait(Wait::Visible(Role::Label, "notes.txt · text/plain · 5 bytes".into()), 3).unwrap();
    // T53: a text attachment becomes text.
    d.click(Role::Button, "Convert this attachment to text").unwrap();
    d.wait(Wait::Visible(Role::Label, "File snapshot: notes.txt\nhello".into()), 3).unwrap();
    d.click(Role::TextInput, "Message").unwrap();
    d.press(keysym::RETURN);
    let sent = b.outbox().take();
    assert!(matches!(&sent.last().unwrap().1, Action::PostMessage { parts, .. } if parts[0]["kind"] == "text"));
}

#[test]
fn a_message_shows_its_links_parts_plan_and_tool_transcript() {
    let (mut d, b) = common::setup();
    let parts = r#"[{"kind":"reference","name":"Plan","uri":"record:r_1"},{"kind":"steps","steps":[{"content":"Draft","status":"pending","priority":"medium"}]},{"kind":"attachment","name":"notes.txt","mime_type":"text/plain","bytes":5,"sha256":"00","chunks":1},{"kind":"question","question":{"prompt":"Ready?","responder":"r_p","schema":{"type":"object","properties":{"ok":{"type":"boolean","title":"Ready"}},"required":[]},"state":"pending","answers":null,"expires_ms":null}}]"#;
    let rich = row(310, &[
        ("body", t("See [@ana](record:r_a) **now**")),
        ("author_name", t("Bo")),
        ("message_state", t("finished")),
        ("parts", t(parts)),
        ("mentions", Value::Ids(Arc::from([40u64, 41]))),
        ("plan", t(r#"{"state":"running","steps":[{"content":"Draft","status":"in_progress","priority":"high"}]}"#)),
    ]);
    let call = row(311, &[("body", t("")), ("author_name", t("Fiote")), ("message_state", t("finished")), ("tool", t(r#"{"status":"done","preview":"ls"}"#)), ("transcript", Value::Ids(Arc::from([500u64])))]);
    place_with(&mut d, &b, vec![row(201, &[("head", t("Thread 1"))])], vec![call, rich]);
    // T13: Markdown, and the body's Record link as "Open {text}".
    d.wait(Wait::Visible(Role::Button, "Open @ana".into()), 3).unwrap();
    let heard: Rc<std::cell::RefCell<Vec<u64>>> = Rc::default();
    let h = heard.clone();
    let name = d.c.w.rt.event_name("open-record");
    lince_content::reactive::RtExt::listen(d.w(), name, move |_, m| {
        if let Some(r) = m.payload.downcast_ref::<u64>() {
            h.borrow_mut().push(*r);
        }
    });
    d.click(Role::Button, "Open @ana").unwrap();
    d.click(Role::Button, "Open Record Plan").unwrap();
    d.pump();
    assert_eq!(*heard.borrow(), [40, 41], "body links first, then the parts' references");
    // T14: the plan.
    d.wait(Wait::Visible(Role::Label, "Agent plan · running · read-only".into()), 3).unwrap();
    d.wait(Wait::Visible(Role::Label, "[InProgress] Draft (High)".into()), 3).unwrap();
    // T67 changed: "Change status" shows the new state at once, as a write of the parts field.
    d.click(Role::Button, "Change status of Draft").unwrap();
    d.wait(Wait::Visible(Role::Label, "Draft · InProgress · Medium".into()), 3).unwrap();
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Mutate { record: 310, field: 59, .. })));
    // T69: a pending question's form; "Decline" writes its state at once.
    d.wait(Wait::Visible(Role::Label, "For r_p · pending".into()), 3).unwrap();
    d.click(Role::Button, "Decline").unwrap();
    d.wait(Wait::Visible(Role::Label, "For r_p · declined".into()), 3).unwrap();
    // T70–T72: an attachment's card; its preview reads the bytes by demand.
    d.wait(Wait::Visible(Role::Label, "notes.txt · text/plain · 5 bytes".into()), 3).unwrap();
    d.click(Role::Button, "Preview / play").unwrap();
    let id = d.c.w.store.out.iter().find_map(|r| match r {
        Request::Fetch { id, source, .. } if &**source == "message-attachment:310:2" => Some(*id),
        _ => None,
    });
    d.c.bus.push_back(Envelope { stamp: 3, body: Body::Fetched { id: id.expect("the preview asks for the bytes"), result: Ok(Arc::from(&b"hello"[..])) } });
    d.pump();
    d.wait(Wait::Visible(Role::Label, "Attachment text".into()), 3).unwrap();
    // T73, T74: the tool call's status and preview; its transcript, opened, is a query.
    d.wait(Wait::Visible(Role::Label, "done\nls".into()), 3).unwrap();
    d.click(Role::Button, "Show / hide tool transcript").unwrap();
    let sub = sub_of(&d, "messages of thread 500").expect("the transcript's query");
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub: s, demand, .. } if *s == sub && demand.window == (0..256))));
    d.wait(Wait::Value(Role::Label, "Transcript status".into(), "Loading transcript…".into()), 3).unwrap();
    snapshot(&mut d, sub, 1, vec![row(601, &[("body", t("second entry"))]), row(600, &[("body", t("first entry"))])]);
    d.pump();
    d.wait(Wait::Visible(Role::Label, "first entry".into()), 3).unwrap();
    // T75: deleting the transcript's thread asks first.
    d.click(Role::Button, "Delete transcript thread").unwrap();
    question(&mut d);
}

#[test]
fn private_conversations_name_authors_hide_edit_and_show_delivery() {
    let (mut d, b) = common::setup();
    let m = row(301, &[("body", t("Hi")), ("author_name", t("")), ("message_state", t("finished")), ("delivery", t("The recipient saved this Message"))]);
    place_with(&mut d, &b, vec![row(201, &[("head", t("Ana")), ("privacy", t("private"))])], vec![m]);
    // T81: an unnamed author is an anonymous participant; T16: no "Edit".
    d.wait(Wait::Visible(Role::Label, "Anonymous participant".into()), 3).unwrap();
    assert!(d.find(Role::Button, "Edit message").is_none());
    // T82: the delivery stage.
    d.click(Role::Button, "Review private delivery").unwrap();
    d.wait(Wait::Visible(Role::Label, "The recipient saved this Message".into()), 3).unwrap();
    // T80: no mentions in a private conversation.
    d.click(Role::TextInput, "Message").unwrap();
    d.text("@an");
    assert!(sub_of(&d, "mention records: an").is_none());
    // T21: the private wording of the deletion question.
    d.click(Role::Button, "Delete message").unwrap();
    d.wait(Wait::Visible(Role::Label, "Delete this retained Message on your devices? This cannot erase the other person's copy.".into()), 3).unwrap();
}

/// The visible texts of the labels of item 1 that contain `needle`.
fn labels_with(d: &StageDouble, needle: &str) -> Vec<String> {
    d.c.w.rows.text.values().map(|t| t.text.to_string()).filter(|t| t.contains(needle)).collect()
}

#[test]
fn a_streamed_reply_grows_in_place_and_is_made_again_only_when_it_must() {
    let (mut d, b) = common::setup();
    place_with(&mut d, &b, vec![row(201, &[("head", t("Thread 1"))])], vec![message(305, "Fiote", "Let me look.\n\nThe answer", "writing")]);
    let mut rev = 1;
    let mut grow = |d: &mut StageDouble, body: &str, state: Option<&str>| {
        patch(d, MESSAGES, rev, 1, 305, "body", t(body));
        rev += 1;
        if let Some(s) = state {
            patch(d, MESSAGES, rev, 1, 305, "message_state", t(s));
            rev += 1;
        }
        d.pump();
    };
    // `05aa`, C-128: a word more updates the open last block in place: nothing is made.
    let built = d.c.w.stats.nodes_built;
    grow(&mut d, "Let me look.\n\nThe answer is", None);
    grow(&mut d, "Let me look.\n\nThe answer is **forty-two**", None);
    assert_eq!(d.c.w.stats.nodes_built, built, "the growing block is updated in place");
    assert_eq!(labels_with(&d, "The answer"), ["The answer is forty-two"]);
    assert_eq!(labels_with(&d, "Let me look"), ["Let me look."], "the first block stays");
    // A new paragraph: the old last block gets a row of its own, the new one takes the tail's.
    grow(&mut d, "Let me look.\n\nThe answer is **forty-two**\n\nWhy", None);
    assert_eq!(labels_with(&d, "The answer"), ["The answer is forty-two"]);
    assert_eq!(labels_with(&d, "Why"), ["Why"]);
    // Another kind of block, then the writing's end: the last block is made again each time.
    grow(&mut d, "Let me look.\n\nThe answer is **forty-two**\n\n# Why", None);
    assert_eq!(labels_with(&d, "Why"), ["Why"]);
    let built = d.c.w.stats.nodes_built;
    grow(&mut d, "Let me look.\n\nThe answer is **forty-two**\n\n# Why", Some("finished"));
    assert!(d.c.w.stats.nodes_built > built, "made again outside its own chunk once finished");
    assert_eq!(labels_with(&d, "Let me look"), ["Let me look."]);
}
