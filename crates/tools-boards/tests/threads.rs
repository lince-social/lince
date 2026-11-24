//! Threads (T1–T91, the core of this round) through the stage double and the test protocol.

mod common;

use common::{ops, patch, row, snapshot};
use lince_content::bus::{ListOp, Request, Row, Value};
use lince_content::harness::{StageDouble, Wait};
use lince_content::rows::Role;
use lince_content::text::keys::keysym;
use lince_content::vocab::Lod;
use lince_tools_boards::outbox::Action;
use lince_tools_boards::threads::ThreadsDef;
use lince_tools_boards::{Boards, Kind};

const THREADS: u32 = 90;
const MESSAGES: u32 = 91;

fn t(s: &str) -> Value {
    Value::Text(s.into())
}

fn message(r: u64, author: &str, body: &str, state: &str) -> Row {
    row(r, &[("body", t(body)), ("author_name", t(author)), ("message_state", t(state))])
}

fn count(d: &StageDouble, role: Role, name: &str) -> usize {
    d.c.access.as_ref().map_or(0, |a| a.find_all(role, name).len())
}

fn place(d: &mut StageDouble, b: &Boards) {
    let def = ThreadsDef { record: 7, threads: THREADS, messages: MESSAGES };
    d.w().add_item(1, "Threads", b.builder(Kind::Threads(def)));
    d.place(1, [0.0, 0.0], [520.0, 640.0], Lod::Live);
    d.pump();
    d.attach();
    snapshot(d, THREADS, 1, vec![row(201, &[("head", t("Thread 1"))]), row(202, &[("head", t("Planning"))])]);
    d.pump();
    // Newest first: 303 is the newest.
    snapshot(d, MESSAGES, 1, vec![message(303, "Bo", "Reply", "finished"), message(302, "Ana", "Second", "finished"), message(301, "Ana", "Hello", "finished")]);
    d.pump();
}

#[test]
fn tabs_messages_and_authors_grouped() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub: THREADS, query, .. } if &**query == "threads of record 7")));
    // T4, T29: a tab per thread; the first shows; its messages' query, the newest 50 in full.
    d.wait(Wait::Visible(Role::Button, "Thread 1".into()), 3).unwrap();
    d.wait(Wait::Visible(Role::Button, "Planning".into()), 3).unwrap();
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub: MESSAGES, query, demand } if &**query == "messages of thread 201" && demand.window == (0..50))));
    // T7, T11, T12: oldest at the top; an author shows once for consecutive messages.
    d.wait(Wait::Visible(Role::Label, "Hello".into()), 3).unwrap();
    assert_eq!(count(&d, Role::Label, "Ana"), 1);
    assert_eq!(count(&d, Role::Label, "Bo"), 1);
    let (hello, reply) = (d.find(Role::Label, "Hello").unwrap(), d.find(Role::Label, "Reply").unwrap());
    assert!(d.node_rect(hello).unwrap()[1] < d.node_rect(reply).unwrap()[1]);
    assert_eq!(d.readable(reply).verdict, Ok(()));
    // T29: another tab shows its thread.
    d.click(Role::Button, "Planning").unwrap();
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
    let sent = b.outbox().take();
    assert!(matches!(&sent[0].1, Action::CreateMessage { thread: 201, body } if &**body == "New message"));
    // A second while the first is pending: sends overlap (T37 changed).
    d.text("Another");
    d.press(keysym::RETURN);
    let second = b.outbox().take();
    assert_eq!(second.len(), 1);
    // The first is refused: it leaves, its text returns to the composer with the reason.
    common::receipt(&mut d, 900, sent[0].0, Some("Thread is not attached to this Record"));
    d.pump();
    assert!(d.find(Role::Label, "New message").is_none());
    let f = d.find(Role::TextInput, "Message").unwrap();
    assert_eq!(d.c.w.field_text(f), Some("New message"));
    d.wait(Wait::Value(Role::Label, "status".into(), "Not sent: Thread is not attached to this Record".into()), 3).unwrap();
    // The second is accepted and arrives as a row: "Sending…" goes; one message.
    common::receipt(&mut d, 900, second[0].0, None);
    ops(&mut d, MESSAGES, 1, 2, 4, vec![ListOp::Insert { at: 0, key: 304, row: Some(Box::new(message(304, "You", "Another", "finished"))) }]);
    d.pump();
    d.wait(Wait::Absent(Role::Label, "Sending…".into()), 3).unwrap();
    assert_eq!(count(&d, Role::Label, "Another"), 1);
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

#[test]
fn deleting_a_thread_or_a_message_is_shown_at_once() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    // T32, T33 changed: the question, then the tab leaves at once.
    d.click(Role::Button, "Delete Planning").unwrap();
    d.wait(Wait::Visible(Role::Label, "Delete this thread?".into()), 3).unwrap();
    d.wait(Wait::Focused(Role::Button, "Cancel".into()), 3).unwrap();
    d.click(Role::Button, "Delete thread").unwrap();
    assert!(d.find(Role::Button, "Planning").is_none(), "its tab left at once");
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
    let def = ThreadsDef { record: 7, threads: THREADS, messages: MESSAGES };
    d.w().add_item(1, "Threads", b.builder(Kind::Threads(def)));
    d.place(1, [0.0, 0.0], [520.0, 640.0], Lod::Live);
    d.pump();
    d.attach();
    snapshot(&mut d, THREADS, 1, vec![row(201, &[("head", t("Thread 1"))])]);
    d.pump();
    // 120 messages: keys for all, the newest 50 in full (T7, T23 changed).
    let keys: Vec<u64> = (0..120u64).map(|k| 1000 + 119 - k).collect();
    let rows: Vec<Row> = keys.iter().take(50).map(|&k| message(k, "Ana", &format!("Message {k}"), "finished")).collect();
    d.c.bus.push_back(lince_content::bus::Envelope { stamp: 1, body: lince_content::bus::Body::Snapshot(Box::new(lince_content::bus::Snapshot { sub: MESSAGES, rev: 1, total: 120, keys: std::sync::Arc::from(keys), window: 0..50, rows: std::sync::Arc::from(rows) })) });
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
