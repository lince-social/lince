mod common;

use common::{ops, patch, row, snapshot};
use lince_boards::outbox::Action;
use lince_boards::threads::ThreadsDef;
use lince_boards::threads::drafts::SavedDraft;
use lince_boards::{Boards, Kind};
use lince_content::bus::{Body, Envelope, ListOp, Request, Row, Value};
use lince_content::harness::{StageDouble, Wait};
use lince_content::rows::Role;
use lince_content::text::keys::keysym;
use lince_content::vocab::{FileGrant, FileMode, FileScope, Lod};
use lince_content::world::ShellEvent;
use lince_wire::{Mods, PointerKind, PointerSource, ShellRequest, UiEvent, button, hit_flags};
use std::rc::Rc;
use std::sync::Arc;

const THREADS: u32 = 90;
const MESSAGES: u32 = 91;

fn t(s: &str) -> Value {
    Value::Text(s.into())
}

fn message(r: u64, author: &str, body: &str, state: &str) -> Row {
    row(
        r,
        &[
            ("body", t(body)),
            ("author_name", t(author)),
            ("message_state", t(state)),
        ],
    )
}

fn pick_tab(d: &mut StageDouble, name: &str) {
    let tab = d.find(Role::Tab, name).unwrap();
    let r = d.node_rect(tab).unwrap();
    assert!(d.click_at([r[0] + 12.0, r[1] + r[3] * 0.5]));
}

fn count(d: &StageDouble, role: Role, name: &str) -> usize {
    d.c.access
        .as_ref()
        .map_or(0, |a| a.find_all(role, name).len())
}

fn build(d: &mut StageDouble, b: &Boards) {
    let def = ThreadsDef {
        record: 7,
        threads: THREADS,
        messages: MESSAGES,
    };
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
    place_with(
        d,
        b,
        vec![
            row(201, &[("head", t("Thread 1"))]),
            row(202, &[("head", t("Planning"))]),
        ],
        vec![
            message(303, "Bo", "Reply", "finished"),
            message(302, "Ana", "Second", "finished"),
            message(301, "Ana", "Hello", "finished"),
        ],
    );
}

fn field_text(d: &StageDouble, name: &str) -> String {
    let f = d.find(Role::TextInput, name).expect("the field");
    d.c.w.field_text(f).unwrap_or("").to_string()
}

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
    d.wait(Wait::Visible(Role::Tab, "Thread 1".into()), 3)
        .unwrap();
    d.wait(Wait::Visible(Role::Tab, "Planning".into()), 3)
        .unwrap();
    assert!(d.find(Role::TabList, "Threads").is_some());
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub: MESSAGES, query, demand } if &**query == "messages of thread 201" && demand.window == (0..50))));
    d.wait(Wait::Visible(Role::Label, "Hello".into()), 3)
        .unwrap();
    assert_eq!(count(&d, Role::Label, "Ana"), 1);
    assert_eq!(count(&d, Role::Label, "Bo"), 1);
    let (hello, reply) = (
        d.find(Role::Label, "Hello").unwrap(),
        d.find(Role::Label, "Reply").unwrap(),
    );
    assert!(d.node_rect(hello).unwrap()[1] < d.node_rect(reply).unwrap()[1]);
    assert_eq!(d.readable(reply).verdict, Ok(()));
    pick_tab(&mut d, "Planning");
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub: MESSAGES, query, .. } if &**query == "messages of thread 202")));
}

#[test]
fn a_sent_message_shows_at_once_and_a_refusal_returns_its_text() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    d.click(Role::TextInput, "Message").unwrap();
    d.text("New message");
    d.press(keysym::RETURN);
    d.wait(Wait::Visible(Role::Label, "New message".into()), 3)
        .unwrap();
    d.wait(Wait::Visible(Role::Label, "Sending…".into()), 3)
        .unwrap();
    assert_eq!(field_text(&d, "Message"), "");
    let sent = b.outbox().take();
    assert!(
        matches!(&sent[0].1, Action::CreateMessage { thread: 201, body } if &**body == "New message")
    );
    d.text("Another");
    d.press(keysym::RETURN);
    let second = b.outbox().take();
    assert_eq!(second.len(), 1);
    d.text("typed");
    common::receipt(
        &mut d,
        900,
        sent[0].0,
        Some("Thread is not attached to this Record"),
    );
    d.pump();
    assert!(d.find(Role::Label, "New message").is_none());
    assert_eq!(
        field_text(&d, "Message"),
        "New message typed",
        "before what was typed meanwhile"
    );
    d.wait(
        Wait::Value(
            Role::Label,
            "Message status".into(),
            "Not sent: Thread is not attached to this Record".into(),
        ),
        3,
    )
    .unwrap();
    common::receipt(&mut d, 900, second[0].0, None);
    ops(
        &mut d,
        MESSAGES,
        1,
        2,
        4,
        vec![ListOp::Insert {
            at: 0,
            key: 304,
            row: Some(Box::new(message(304, "You", "Another", "finished"))),
        }],
    );
    d.pump();
    d.wait(Wait::Absent(Role::Label, "Sending…".into()), 3)
        .unwrap();
    assert_eq!(count(&d, Role::Label, "Another"), 1);
    d.press_key(
        keysym::RETURN,
        lince_content::vocab::Mods(lince_content::vocab::Mods::SHIFT),
    );
    d.press_key(
        keysym::RETURN,
        lince_content::vocab::Mods(lince_content::vocab::Mods::CTRL),
    );
    assert_eq!(field_text(&d, "Message"), "New message typed\n");
    assert!(b.outbox().take().is_empty());
    assert!(
        d.c.w
            .ops
            .done
            .iter()
            .any(|(item, op)| *item == 1 && &**op == "send a message")
    );
}

#[test]
fn a_new_thread_shows_at_once_and_becomes_the_shown_one() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    d.click(Role::Button, "+").unwrap();
    d.wait(Wait::Visible(Role::Label, "Thread 2".into()), 3)
        .unwrap();
    assert!(
        matches!(&b.outbox().take()[0].1, Action::CreateThread { record: 7, title } if &**title == "Thread 2")
    );
    ops(
        &mut d,
        THREADS,
        1,
        2,
        3,
        vec![ListOp::Insert {
            at: 2,
            key: 203,
            row: Some(Box::new(row(203, &[("head", t("Thread 2"))]))),
        }],
    );
    d.pump();
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub: MESSAGES, query, .. } if &**query == "messages of thread 203")));
}

fn question(d: &mut StageDouble) {
    let q = d
        .find(Role::Dialog, "Delete this thread?")
        .expect("the deletion question");
    let item = d.c.w.rows.item[q as usize];
    d.place(item, [0.0, 0.0], [1280.0, 800.0], Lod::Live);
    d.pump();
    d.wait(Wait::Visible(Role::Label, "Delete this thread?".into()), 3)
        .unwrap();
}

#[test]
fn deleting_a_thread_or_a_message_is_shown_at_once() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    d.send(lince_wire::UiEvent::WorkspaceActive {
        output: 1,
        workspace: 7,
    });
    d.pump();
    d.click(Role::Button, "Delete Planning").unwrap();
    question(&mut d);
    let q = d.c.w.rows.item[d.find(Role::Dialog, "Delete this thread?").unwrap() as usize];
    assert!(d.shell.iter().any(|r| matches!(
        r,
        lince_wire::ShellRequest::DeclareBeside {
            item,
            beside: 1,
            workspace: 7,
            ..
        } if *item == q
    )));
    d.wait(Wait::Focused(Role::Button, "Cancel".into()), 3)
        .unwrap();
    d.click(Role::Button, "Delete thread").unwrap();
    assert!(
        d.find(Role::Tab, "Planning").is_none(),
        "its tab left at once"
    );
    assert!(
        d.find(Role::Button, "Delete Thread 1").is_some(),
        "the other stays"
    );
    assert!(
        d.c.w
            .store
            .out
            .iter()
            .any(|r| matches!(r, Request::Delete { .. }))
    );
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    d.click(Role::Button, "Delete message").unwrap();
    d.wait(
        Wait::Visible(Role::Label, "Delete this message Record?".into()),
        3,
    )
    .unwrap();
    d.click(Role::Button, "Delete Record").unwrap();
    assert_eq!(count(&d, Role::Button, "Delete message"), 2);
}

#[test]
fn edit_opens_an_editor_on_the_body_and_stop_shows_while_a_reply_is_written() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    d.click(Role::Button, "Edit message").unwrap();
    d.wait(Wait::Focused(Role::TextInput, "Message text".into()), 3)
        .unwrap();
    ops(
        &mut d,
        MESSAGES,
        1,
        2,
        4,
        vec![ListOp::Insert {
            at: 0,
            key: 305,
            row: Some(Box::new(message(305, "Fiote", "Thinking", "writing"))),
        }],
    );
    d.pump();
    d.click(Role::Button, "Stop").unwrap();
    d.wait(Wait::Visible(Role::Button, "Stop".into()), 3)
        .unwrap();
    assert_eq!(
        d.c.w
            .text_of(d.find(Role::Button, "Stop").unwrap())
            .as_deref(),
        Some("Stopping…")
    );
    assert!(matches!(
        b.outbox().take().last().map(|x| x.1.clone()),
        Some(Action::Stop { thread: 201 })
    ));
    patch(
        &mut d,
        MESSAGES,
        2,
        4,
        305,
        "message_state",
        t("interrupted"),
    );
    d.pump();
    d.wait(Wait::Absent(Role::Button, "Stop".into()), 3)
        .unwrap();
    d.wait(Wait::Visible(Role::Label, "Interrupted".into()), 3)
        .unwrap();
}

#[test]
fn older_messages_are_asked_for_as_the_view_reaches_them() {
    let (mut d, b) = common::setup();
    build(&mut d, &b);
    snapshot(
        &mut d,
        THREADS,
        1,
        vec![row(201, &[("head", t("Thread 1"))])],
    );
    d.pump();
    let keys: Vec<u64> = (0..120u64).map(|k| 1000 + 119 - k).collect();
    let rows: Vec<Row> = keys
        .iter()
        .take(50)
        .map(|&k| message(k, "Ana", &format!("Message {k}"), "finished"))
        .collect();
    d.c.bus.push_back(Envelope {
        stamp: 1,
        body: Body::Snapshot(Box::new(lince_content::bus::Snapshot {
            sub: MESSAGES,
            rev: 1,
            total: 120,
            keys: Arc::from(keys),
            window: 0..50,
            rows: Arc::from(rows),
        })),
    });
    d.pump();
    assert!(d.find(Role::Button, "Older messages").is_none());
    let list = d.find(Role::List, "Messages").unwrap();
    let r = d.node_rect(list).unwrap();
    d.wheel([r[0] + 20.0, r[1] + 20.0], -1.0e6);
    d.pump();
    let widened = d.c.w.store.out.iter().any(
        |q| matches!(q, Request::SetDemand { sub: MESSAGES, demand } if demand.window.end > 50),
    );
    assert!(
        widened,
        "the window grew as the view reached older messages"
    );
}

#[test]
fn mentions_search_take_and_send_as_links() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    d.click(Role::TextInput, "Message").unwrap();
    d.text("Hi @an");
    let sub = sub_of(&d, "mention records: an").expect("a mention search");
    d.wait(
        Wait::Value(
            Role::Label,
            "Record search".into(),
            "Searching Records…".into(),
        ),
        3,
    )
    .unwrap();
    snapshot(
        &mut d,
        sub,
        1,
        vec![
            row(40, &[("slug", t("ana")), ("head", t("Ana Lima"))]),
            row(41, &[("head", t("Andre"))]),
        ],
    );
    d.pump();
    d.wait(Wait::Visible(Role::Button, "@ana · Ana Lima".into()), 3)
        .unwrap();
    d.wait(Wait::Visible(Role::Button, "@41 · Andre".into()), 3)
        .unwrap();
    assert_eq!(
        d.c.w
            .text_of(d.find(Role::Button, "@ana · Ana Lima").unwrap())
            .as_deref(),
        Some("› @ana · Ana Lima")
    );
    d.press(keysym::DOWN);
    d.press(keysym::DOWN);
    assert_eq!(
        d.c.w
            .text_of(d.find(Role::Button, "@ana · Ana Lima").unwrap())
            .as_deref(),
        Some("› @ana · Ana Lima"),
        "wrapped back to the first"
    );
    d.press(keysym::RETURN);
    assert_eq!(field_text(&d, "Message"), "Hi @ana ");
    assert!(b.outbox().take().is_empty());
    d.wait(Wait::Absent(Role::List, "Record picker".into()), 3)
        .unwrap();
    d.wait(Wait::Focused(Role::TextInput, "Message".into()), 3)
        .unwrap();
    d.wait(Wait::Visible(Role::Button, "Open @ana".into()), 3)
        .unwrap();
    d.text("and @b");
    assert!(sub_of(&d, "mention records: b").is_some());
    d.press(keysym::ESCAPE);
    d.wait(Wait::Absent(Role::List, "Record picker".into()), 3)
        .unwrap();
    d.text("o");
    assert!(
        sub_of(&d, "mention records: bo").is_some(),
        "a changed word asks again"
    );
    d.press(keysym::ESCAPE);
    d.text("!");
    d.press(keysym::RETURN);
    let sent = b.outbox().take();
    assert!(
        matches!(&sent[0].1, Action::PostMessage { thread: 201, body, mentions, parts, literal: false } if &**body == "Hi @ana and @bo!" && mentions == &vec![(3, 7, 40)] && parts.is_empty()),
        "{:?}",
        sent[0].1
    );
    d.click(Role::TextInput, "Message").unwrap();
    d.text("@x");
    let sub = sub_of(&d, "mention records: x").unwrap();
    d.c.bus.push_back(Envelope {
        stamp: 5,
        body: Body::Closed {
            sub,
            reason: "this board query is not answered yet".into(),
        },
    });
    d.pump();
    d.wait(
        Wait::Value(
            Role::Label,
            "Record search".into(),
            "Record search is disconnected.".into(),
        ),
        3,
    )
    .unwrap();
}

#[test]
fn drafts_follow_their_thread_and_survive_a_rebuild_and_a_restart() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    d.click(Role::TextInput, "Message").unwrap();
    d.text("first draft");
    pick_tab(&mut d, "Planning");
    assert_eq!(field_text(&d, "Message"), "");
    d.click(Role::TextInput, "Message").unwrap();
    d.text("second");
    pick_tab(&mut d, "Thread 1");
    assert_eq!(field_text(&d, "Message"), "first draft");
    let saved = b.drafts().saved();
    assert_eq!(
        saved
            .iter()
            .map(|s| (s.thread, &*s.text))
            .collect::<Vec<_>>(),
        [(201, "first draft"), (202, "second")]
    );
    d.w().release_item(1);
    d.pump();
    d.w().build_item(1);
    d.pump();
    d.attach();
    d.wait(Wait::Visible(Role::TextInput, "Message".into()), 3)
        .unwrap();
    d.click(Role::TextInput, "Message").unwrap();
    d.press(keysym::RETURN);
    assert!(!b.drafts().saved().iter().any(|s| s.thread == 201));
    let (mut d2, b2) = common::setup();
    let refused = b2.drafts().restore(
        d2.w(),
        vec![
            SavedDraft {
                thread: 201,
                text: "restored".into(),
                mentions: vec![],
                parts: vec![],
            },
            SavedDraft {
                thread: 9,
                text: "x".repeat(70_000).into(),
                mentions: vec![],
                parts: vec![],
            },
        ],
    );
    assert_eq!(refused, ["Saved draft text exceeds its size limit."]);
    place(&mut d2, &b2);
    assert_eq!(field_text(&d2, "Message"), "restored");
}

fn tool_click(d: &mut StageDouble, role: Role, name: &str) {
    for dy in [
        0.0, 40.0, 40.0, 40.0, 40.0, 40.0, 40.0, 40.0, 40.0, 40.0, 40.0, 40.0, 40.0, -600.0, 40.0,
        40.0, 40.0, 40.0, 40.0, 40.0,
    ] {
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
    d.click(Role::Button, "Message tools").unwrap();
    d.wait(Wait::Visible(Role::Button, "Attach files".into()), 3)
        .unwrap();
    d.click(Role::TextInput, "Resource URL or Record UID")
        .unwrap();
    d.text("r_abc");
    d.click(Role::Button, "Add reference").unwrap();
    d.wait(
        Wait::Visible(Role::Label, "r_abc · reference: record:r_abc".into()),
        3,
    )
    .unwrap();
    tool_click(&mut d, Role::TextInput, "Step list · one step per line");
    d.text("Draft\nReview");
    tool_click(&mut d, Role::Button, "Add step list");
    d.wait(Wait::Visible(Role::Label, "Draft\nReview".into()), 3)
        .unwrap();
    tool_click(&mut d, Role::Button, "Question form");
    tool_click(&mut d, Role::TextInput, "Question");
    d.text("Which size?");
    tool_click(&mut d, Role::Button, "Add required field");
    d.wait(Wait::Visible(Role::Label, "Field · Text".into()), 3)
        .unwrap();
    tool_click(&mut d, Role::Button, "Add question to draft");
    d.wait(
        Wait::Visible(Role::Label, "Question for me: Which size?".into()),
        3,
    )
    .unwrap();
    tool_click(&mut d, Role::Button, "Remove 2");
    d.wait(Wait::Absent(Role::Label, "Draft\nReview".into()), 3)
        .unwrap();
    tool_click(&mut d, Role::Button, "Commands");
    tool_click(&mut d, Role::Button, "connect · Lince");
    assert_eq!(field_text(&d, "Message"), "/connect ");
    tool_click(&mut d, Role::Button, "Literal text");
    d.wait(Wait::Visible(Role::Button, "Literal text".into()), 3)
        .unwrap();
    assert_eq!(
        d.c.w
            .text_of(d.find(Role::Button, "Literal text").unwrap())
            .as_deref(),
        Some("Literal text: on")
    );
    d.click(Role::TextInput, "Message").unwrap();
    d.text("go");
    d.press(keysym::RETURN);
    let sent = b.outbox().take();
    let Action::PostMessage {
        parts,
        literal,
        body,
        ..
    } = &sent.last().unwrap().1
    else {
        panic!("a post: {sent:?}")
    };
    assert!(*literal && body.is_empty());
    let kinds: Vec<&str> = parts.iter().map(|p| p["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["text", "reference", "question"]);
    assert_eq!(parts[0]["text"], "/connect go");
    let (mut d, b) = common::setup();
    place_with(
        &mut d,
        &b,
        vec![row(201, &[("head", t("Ana")), ("privacy", t("private"))])],
        vec![message(301, "Ana", "Hi", "finished")],
    );
    d.click(Role::Button, "Message tools").unwrap();
    d.wait(Wait::Visible(Role::Button, "Attach files".into()), 3)
        .unwrap();
    assert!(
        d.find(Role::Button, "Add reference").is_none()
            && d.find(Role::Button, "Commands").is_none()
    );
}

fn grant_notes(d: &mut StageDouble) -> u64 {
    d.w().shell_event(&ShellEvent::FileGranted {
        item: 1,
        grants: vec![FileGrant {
            source: "file:00ff".into(),
            name: "notes.txt".into(),
            mode: FileMode::Read,
            scope: FileScope::File,
        }],
    });
    d.pump();
    let id = d.c.w.store.out.iter().find_map(|r| match r {
        Request::Fetch { id, source, .. } if &**source == "file:00ff" => Some(*id),
        _ => None,
    });
    id.expect("the granted file is read")
}

#[test]
fn fiote_shows_the_attached_file_after_its_tools_close() {
    let (mut d, _boards, _) = single_thread("Example");
    let send = d.find(Role::Button, "Send message").unwrap();
    let before = d.node_rect(send).unwrap();
    let add = d.find(Role::Button, "Add to message").unwrap();
    let field = d.find(Role::TextInput, "Message").unwrap();
    let [x, y, width, height] = d.node_rect(field).unwrap();
    let [left, top, w, h] = d.node_rect(add).unwrap();
    assert!(left >= x + width - 1. && left + w <= before[0]);
    assert!(top < y + height && top + h > y && before[1] < top + h && before[1] + before[3] > top);
    d.w().set_file_picker(Rc::new(|_, _| Some(77)));
    d.click(Role::Button, "Add to message").unwrap();
    d.click(Role::Button, "Attach files").unwrap();
    d.click(Role::Button, "Add to message").unwrap();
    assert!(d.find(Role::Button, "Attach files").is_none());
    let id = grant_notes(&mut d);
    d.c.bus.push_back(Envelope {
        stamp: 2,
        body: Body::Fetched {
            id,
            result: Ok(Arc::from(&b"hello"[..])),
        },
    });
    d.pump();
    let name = "notes.txt · text/plain · 5 bytes";
    d.wait(Wait::Visible(Role::Label, name.into()), 3).unwrap();
    let file = d.find(Role::Label, name).unwrap();
    let field = d.find(Role::TextInput, "Message").unwrap();
    assert!(d.node_rect(file).unwrap()[1] < d.node_rect(field).unwrap()[1]);
    assert_eq!(d.node_rect(send).unwrap(), before);
    d.click(Role::Button, "Remove 1").unwrap();
    assert!(d.find(Role::Label, name).is_none());
    assert!(d.find(Role::TextInput, "Message").is_some());
}

#[test]
fn files_are_attached_through_the_interfaces_picker() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    d.w().set_file_picker(Rc::new(|_, _| Some(77)));
    d.click(Role::Button, "Message tools").unwrap();
    d.click(Role::Button, "Attach files").unwrap();
    let id = grant_notes(&mut d);
    d.click(Role::TextInput, "Message").unwrap();
    d.text("see file");
    d.press(keysym::RETURN);
    d.wait(
        Wait::Value(
            Role::Label,
            "Message status".into(),
            "Wait for the selected files to finish loading.".into(),
        ),
        3,
    )
    .unwrap();
    d.c.bus.push_back(Envelope {
        stamp: 2,
        body: Body::Fetched {
            id,
            result: Ok(Arc::from(&b"hello"[..])),
        },
    });
    d.pump();
    d.wait(
        Wait::Visible(Role::Label, "notes.txt · text/plain · 5 bytes".into()),
        3,
    )
    .unwrap();
    d.click(Role::Button, "Convert this attachment to text")
        .unwrap();
    d.wait(
        Wait::Visible(Role::Label, "File snapshot: notes.txt\nhello".into()),
        3,
    )
    .unwrap();
    d.click(Role::TextInput, "Message").unwrap();
    d.press(keysym::RETURN);
    let sent = b.outbox().take();
    assert!(
        matches!(&sent.last().unwrap().1, Action::PostMessage { parts, .. } if parts[0]["kind"] == "text")
    );
}

#[test]
fn a_message_shows_its_links_parts_plan_and_tool_transcript() {
    let (mut d, b) = common::setup();
    let parts = r#"[{"kind":"reference","name":"Plan","uri":"record:r_1"},{"kind":"steps","steps":[{"content":"Draft","status":"pending","priority":"medium"}]},{"kind":"attachment","name":"notes.txt","mime_type":"text/plain","bytes":5,"sha256":"00","chunks":1},{"kind":"question","question":{"prompt":"Ready?","responder":"r_p","schema":{"type":"object","properties":{"ok":{"type":"boolean","title":"Ready"}},"required":[]},"state":"pending","answers":null,"expires_ms":null}}]"#;
    let rich = row(
        310,
        &[
            ("body", t("See [@ana](record:r_a) **now**")),
            ("author_name", t("Bo")),
            ("message_state", t("finished")),
            ("parts", t(parts)),
            ("mentions", Value::Ids(Arc::from([40u64, 41]))),
            (
                "plan",
                t(
                    r#"{"state":"running","steps":[{"content":"Draft","status":"in_progress","priority":"high"}]}"#,
                ),
            ),
        ],
    );
    let call = row(
        311,
        &[
            ("body", t("")),
            ("author_name", t("Fiote")),
            ("message_state", t("finished")),
            ("tool", t(r#"{"status":"done","preview":"ls"}"#)),
            ("transcript", Value::Ids(Arc::from([500u64]))),
        ],
    );
    place_with(
        &mut d,
        &b,
        vec![row(201, &[("head", t("Thread 1"))])],
        vec![call, rich],
    );
    d.wait(Wait::Visible(Role::Button, "Open @ana".into()), 3)
        .unwrap();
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
    assert_eq!(
        *heard.borrow(),
        [40, 41],
        "body links first, then the parts' references"
    );
    d.wait(
        Wait::Visible(Role::Label, "Agent plan · running · read-only".into()),
        3,
    )
    .unwrap();
    d.wait(
        Wait::Visible(Role::Label, "[InProgress] Draft (High)".into()),
        3,
    )
    .unwrap();
    d.click(Role::Button, "Change status of Draft").unwrap();
    d.wait(
        Wait::Visible(Role::Label, "Draft · InProgress · Medium".into()),
        3,
    )
    .unwrap();
    assert!(d.c.w.store.out.iter().any(|r| matches!(
        r,
        Request::Mutate {
            record: 310,
            field: 59,
            ..
        }
    )));
    d.wait(Wait::Visible(Role::Label, "For r_p · pending".into()), 3)
        .unwrap();
    d.click(Role::Button, "Decline").unwrap();
    d.wait(Wait::Visible(Role::Label, "For r_p · declined".into()), 3)
        .unwrap();
    d.wait(
        Wait::Visible(Role::Label, "notes.txt · text/plain · 5 bytes".into()),
        3,
    )
    .unwrap();
    d.click(Role::Button, "Preview / play").unwrap();
    let id = d.c.w.store.out.iter().find_map(|r| match r {
        Request::Fetch { id, source, .. } if &**source == "message-attachment:310:2" => Some(*id),
        _ => None,
    });
    d.c.bus.push_back(Envelope {
        stamp: 3,
        body: Body::Fetched {
            id: id.expect("the preview asks for the bytes"),
            result: Ok(Arc::from(&b"hello"[..])),
        },
    });
    d.pump();
    d.wait(Wait::Visible(Role::Label, "Attachment text".into()), 3)
        .unwrap();
    d.wait(Wait::Visible(Role::Label, "done\nls".into()), 3)
        .unwrap();
    d.click(Role::Button, "Show / hide tool transcript")
        .unwrap();
    let sub = sub_of(&d, "messages of thread 500").expect("the transcript's query");
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub: s, demand, .. } if *s == sub && demand.window == (0..256))));
    d.wait(
        Wait::Value(
            Role::Label,
            "Transcript status".into(),
            "Loading transcript…".into(),
        ),
        3,
    )
    .unwrap();
    snapshot(
        &mut d,
        sub,
        1,
        vec![
            row(601, &[("body", t("second entry"))]),
            row(600, &[("body", t("first entry"))]),
        ],
    );
    d.pump();
    d.wait(Wait::Visible(Role::Label, "first entry".into()), 3)
        .unwrap();
    let entry = d.find(Role::Label, "first entry").unwrap();
    let hear = d.c.w.rows.handlers[&entry].held.clone().unwrap();
    use lince_content::held::Held;
    hear(d.w(), entry, Held::Begin { point: [0., 2.] });
    hear(d.w(), entry, Held::End { released: true });
    d.press_key(u32::from('c'), Mods(Mods::CTRL));
    assert_eq!(
        &*d.c.w.selections[&(d.c.w.next_selection - 1)],
        "first entry"
    );
    d.click(Role::Button, "Delete transcript thread").unwrap();
    question(&mut d);
}

#[test]
fn private_conversations_name_authors_hide_edit_and_show_delivery() {
    let (mut d, b) = common::setup();
    let m = row(
        301,
        &[
            ("body", t("Hi")),
            ("author_name", t("")),
            ("message_state", t("finished")),
            ("delivery", t("The recipient saved this Message")),
        ],
    );
    place_with(
        &mut d,
        &b,
        vec![row(201, &[("head", t("Ana")), ("privacy", t("private"))])],
        vec![m],
    );
    d.wait(
        Wait::Visible(Role::Label, "Anonymous participant".into()),
        3,
    )
    .unwrap();
    assert!(d.find(Role::Button, "Edit message").is_none());
    d.click(Role::Button, "Review private delivery").unwrap();
    d.wait(
        Wait::Visible(Role::Label, "The recipient saved this Message".into()),
        3,
    )
    .unwrap();
    d.click(Role::TextInput, "Message").unwrap();
    d.text("@an");
    assert!(sub_of(&d, "mention records: an").is_none());
    d.click(Role::Button, "Delete message").unwrap();
    d.wait(Wait::Visible(Role::Label, "Delete this retained Message on your devices? This cannot erase the other person's copy.".into()), 3).unwrap();
}

fn labels_with(d: &StageDouble, needle: &str) -> Vec<String> {
    d.c.w
        .rows
        .text
        .values()
        .map(|t| t.text.to_string())
        .filter(|t| t.contains(needle))
        .collect()
}

#[test]
fn a_streamed_reply_grows_in_place_and_is_made_again_only_when_it_must() {
    let (mut d, b) = common::setup();
    place_with(
        &mut d,
        &b,
        vec![row(201, &[("head", t("Thread 1"))])],
        vec![message(
            305,
            "Fiote",
            "Let me look.\n\nThe answer",
            "writing",
        )],
    );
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
    let built = d.c.w.stats.nodes_built;
    grow(&mut d, "Let me look.\n\nThe answer is", None);
    grow(&mut d, "Let me look.\n\nThe answer is **forty-two**", None);
    assert_eq!(
        d.c.w.stats.nodes_built, built,
        "the growing block is updated in place"
    );
    assert_eq!(labels_with(&d, "The answer"), ["The answer is forty-two"]);
    assert_eq!(
        labels_with(&d, "Let me look"),
        ["Let me look."],
        "the first block stays"
    );
    grow(
        &mut d,
        "Let me look.\n\nThe answer is **forty-two**\n\nWhy",
        None,
    );
    assert_eq!(labels_with(&d, "The answer"), ["The answer is forty-two"]);
    assert_eq!(labels_with(&d, "Why"), ["Why"]);
    grow(
        &mut d,
        "Let me look.\n\nThe answer is **forty-two**\n\n# Why",
        None,
    );
    assert_eq!(labels_with(&d, "Why"), ["Why"]);
    let built = d.c.w.stats.nodes_built;
    grow(
        &mut d,
        "Let me look.\n\nThe answer is **forty-two**\n\n# Why",
        Some("finished"),
    );
    assert!(
        d.c.w.stats.nodes_built > built,
        "made again outside its own chunk once finished"
    );
    assert_eq!(labels_with(&d, "Let me look"), ["Let me look."]);
}

#[derive(Default)]
struct Asked {
    blocked: std::cell::Cell<bool>,
    stops: std::cell::Cell<u32>,
    connects: std::cell::Cell<u32>,
    writing: std::cell::Cell<u32>,
}

struct FakeAgent(Rc<Asked>);

impl lince_boards::threads::ThreadAgent for FakeAgent {
    fn allow_send(
        &self,
        _: &mut lince_content::world::World,
        _: &str,
        _: &[lince_boards::threads::mentions::Link],
    ) -> bool {
        !self.0.blocked.get()
    }
    fn watch(&self, _: &mut lince_content::world::World) {}
    fn controls(&self, _: &mut lince_content::world::World, _: lince_content::rows::NodeIdx) {}
    fn commands(
        &self,
        _: &mut lince_content::world::World,
    ) -> Vec<(String, String, String, String)> {
        Vec::new()
    }
    fn account(&self, _: &mut lince_content::world::World) {
        self.0.connects.set(self.0.connects.get() + 1);
    }
    fn stop_all(&self, _: &mut lince_content::world::World) {
        self.0.stops.set(self.0.stops.get() + 1);
    }
    fn writing(&self, _: &mut lince_content::world::World, writing: bool) {
        if writing {
            self.0.writing.set(self.0.writing.get() + 1);
        }
    }
    fn when(&self, at: &str) -> String {
        format!("at {at}")
    }
    fn tools(&self, w: &mut lince_content::world::World, parent: lince_content::rows::NodeIdx) {
        lince_boards::kit::button(w, parent, "Voice conversation", |_| ());
    }
}

fn with_agent(d: &mut StageDouble) -> Rc<Asked> {
    let asked = Rc::new(Asked::default());
    d.w().set_ext(asked.clone());
    let agent = asked.clone();
    d.w().set_ext(Rc::new(lince_boards::threads::AgentHost(Rc::new(
        move |_, _, _, _| -> Option<Rc<dyn lince_boards::threads::ThreadAgent>> {
            Some(Rc::new(FakeAgent(agent.clone())))
        },
    ))));
    asked
}

#[test]
fn stop_all_and_connect_go_to_the_agent_and_post_nothing() {
    let (mut d, b) = common::setup();
    let asked = with_agent(&mut d);
    place(&mut d, &b);
    d.click(Role::TextInput, "Message").unwrap();
    d.text("/stop-all");
    d.press(keysym::RETURN);
    assert_eq!(asked.stops.get(), 1);
    assert!(asked.writing.get() >= 1, "typing tells the agent once");
    assert_eq!(field_text(&d, "Message"), "");
    for command in ["/connect", "/login"] {
        d.click(Role::TextInput, "Message").unwrap();
        d.text(command);
        d.press(keysym::RETURN);
    }
    assert_eq!(asked.connects.get(), 2, "/login is still /connect");
    assert!(
        !b.outbox().take().iter().any(|(_, a)| matches!(
            a,
            Action::PostMessage { .. } | Action::CreateMessage { .. }
        )),
        "a command posts no message"
    );
}

fn single_thread(body: &str) -> (StageDouble, Boards, Rc<std::cell::Cell<bool>>) {
    let (mut d, b) = common::setup();
    with_agent(&mut d);
    let (outbox, drafts) = (b.outbox(), b.drafts());
    let left = Rc::new(std::cell::Cell::new(false));
    let gone = left.clone();
    d.w().add_item(
        1,
        "Thread",
        Rc::new(move |w, item, root| {
            let def = ThreadsDef {
                record: 7,
                threads: THREADS,
                messages: MESSAGES,
            };
            let gone = gone.clone();
            lince_boards::threads::thread_view(
                w,
                item,
                root,
                def,
                outbox.clone(),
                drafts.clone(),
                201,
                Rc::new(move |_| gone.set(true)),
            );
        }),
    );
    d.place(1, [0.0, 0.0], [520.0, 900.0], Lod::Live);
    d.pump();
    d.attach();
    assert_eq!(sub_of(&d, "details of thread 201"), Some(THREADS));
    snapshot(
        &mut d,
        THREADS,
        1,
        vec![row(201, &[("head", t("Thread 1"))])],
    );
    d.pump();
    snapshot(
        &mut d,
        MESSAGES,
        1,
        vec![row(
            301,
            &[
                ("body", t(body)),
                ("author_name", t("Ana")),
                ("message_state", t("finished")),
                ("created_at", t("2026-12-17T14:05:00Z")),
            ],
        )],
    );
    d.pump();
    (d, b, left)
}

fn message_menu(d: &mut StageDouble, label: &str) {
    let n = d.find(Role::Label, label).unwrap();
    let [x, y, ..] = d.node_rect(n).unwrap();
    let (item, node, bind_gen, local, flags) = d.hit([x + 2., y + 2.]).unwrap();
    assert_ne!(flags & hit_flags::CONTEXT, 0);
    d.send(UiEvent::Pointer {
        seq: 900,
        source: PointerSource::Mouse,
        item,
        node,
        bind_gen,
        kind: PointerKind::Context,
        local,
        mods: Mods(0),
        pen: None,
        time: 0,
    });
    d.pump();
    let (popup, size) = std::mem::take(&mut d.shell)
        .into_iter()
        .find_map(|r| {
            if let ShellRequest::Popup {
                popup, size, rect, ..
            } = r
            {
                assert_eq!(&rect[2..], &[1., 1.]);
                Some((popup, size))
            } else {
                None
            }
        })
        .expect("context click should open a menu at the pointer");
    d.place(popup, [250., 120.], size, Lod::Live);
    d.w().hit_dirty.insert(popup);
    d.pump();
}

#[test]
fn message_actions_require_a_menu_and_delete_still_asks() {
    let (mut d, _boards, _) = single_thread("A message");
    let n = d.find(Role::Label, "A message").unwrap();
    let [x, y, ..] = d.node_rect(n).unwrap();
    d.hover(Some([x + 2., y + 2.]));
    d.pump();
    for name in ["Copy message", "Edit message", "Delete message"] {
        assert!(d.find(Role::Button, name).is_none());
    }
    message_menu(&mut d, "A message");
    d.press(keysym::ESCAPE);
    assert!(d.find(Role::Button, "Delete message").is_none());
    message_menu(&mut d, "A message");
    d.click(Role::Button, "Delete message").unwrap();
    assert!(d.find(Role::Button, "Delete Record").is_some());
    assert!(d.find(Role::Button, "Copy message").is_none());
    d.click(Role::Button, "Cancel").unwrap();
    message_menu(&mut d, "A message");
    d.click(Role::Button, "Edit message").unwrap();
    assert!(d.find(Role::TextInput, "Message text").is_some());
}

#[test]
fn copy_from_a_fiote_message_keeps_markdown_or_just_the_chosen_snippet() {
    let source = "Example\n\n```python\ndef add(a, b):\n    return a + b\n```";
    let (mut d, _boards, _) = single_thread(source);
    assert!(d.find(Role::Button, "Copy message").is_none());
    message_menu(&mut d, "Example");
    d.click(Role::Button, "Copy code").unwrap();
    let selection = |d: &StageDouble| d.c.w.selections[&(d.c.w.next_selection - 1)].clone();
    assert_eq!(&*selection(&d), "def add(a, b):\n    return a + b");
    message_menu(&mut d, "Example");
    d.click(Role::Button, "Copy message").unwrap();
    assert_eq!(&*selection(&d), source);

    let changed = format!("{source}\n\n```sh\necho café\n```");
    patch(&mut d, MESSAGES, 1, 1, 301, "body", t(&changed));
    d.pump();
    message_menu(&mut d, "Example");
    d.click(Role::Button, "Copy code 2").unwrap();
    assert_eq!(&*selection(&d), "echo café");
    let mut row = d.find(Role::Label, "Example").unwrap();
    while !d
        .c
        .w
        .rows
        .semantics
        .get(&row)
        .is_some_and(|s| s.role == Role::ListItem)
    {
        row = d.c.w.rows.parent[row as usize];
    }
    d.w().set_focus(Some(row));
    d.pump();
    d.press_key(
        u32::from('c'),
        lince_content::vocab::Mods(lince_content::vocab::Mods::CTRL),
    );
    assert_eq!(&*selection(&d), changed);
    assert!(d.find(Role::TextInput, "Message text").is_none());

    d.shell.clear();
    d.press_key(0xffc7, Mods(Mods::SHIFT | Mods::NUM_LOCK));
    assert!(
        d.shell
            .iter()
            .any(|r| matches!(r, ShellRequest::Popup { .. }))
    );
}

#[test]
fn dragging_over_rendered_paragraphs_copies_the_selected_unicode_text() {
    let source = "Alpha café ✅\n\nBravo 🚀\n\nCharlie";
    let (mut d, _boards, _) = single_thread(source);
    let a = d.find(Role::Label, "Alpha café ✅").unwrap();
    let b = d.find(Role::Label, "Bravo 🚀").unwrap();
    let [x, y, ..] = d.node_rect(a).unwrap();
    let [u, v, width, ..] = d.node_rect(b).unwrap();
    let (item, node, bind_gen, local, _) = d.hit([x + 0.1, y + 3.]).unwrap();
    assert_eq!(node.0, a);
    let pointer = |d: &mut StageDouble, kind, local| {
        d.send(UiEvent::Pointer {
            seq: 900,
            source: PointerSource::Mouse,
            item,
            node,
            bind_gen,
            kind,
            local,
            mods: Mods(Mods::NUM_LOCK),
            pen: None,
            time: 0,
        });
        d.pump();
    };
    let press = PointerKind::Press {
        button: button::LEFT,
        clicks: 1,
    };
    let release = PointerKind::Release {
        button: button::LEFT,
    };
    pointer(&mut d, press, local);
    pointer(&mut d, PointerKind::Motion, [x, y + 3.]);
    pointer(&mut d, PointerKind::Motion, [u + width, v + 3.]);
    pointer(&mut d, release, [u + width, v + 3.]);
    for mask in [
        0,
        Mods::NUM_LOCK,
        Mods::CAPS_LOCK,
        Mods::NUM_LOCK | Mods::CAPS_LOCK,
    ] {
        let before = d.c.w.next_selection;
        d.press_key(u32::from('c'), Mods(Mods::CTRL | mask));
        assert_eq!(d.c.w.next_selection, before + 1);
        assert_eq!(&*d.c.w.selections[&before], "Alpha café ✅\nBravo 🚀");
    }
    pointer(&mut d, press, local);
    pointer(&mut d, release, local);
    d.press_key(u32::from('c'), Mods(Mods::CTRL));
    assert_eq!(&*d.c.w.selections[&(d.c.w.next_selection - 1)], source);
}

#[test]
fn a_blocked_send_preserves_the_message_until_an_explicit_retry() {
    let (mut d, b, _) = single_thread("Hello");
    d.wait(Wait::Visible(Role::Label, "Hello".into()), 3)
        .unwrap();
    let asked = d.w().ext::<Asked>().unwrap();
    asked.blocked.set(true);
    d.click(Role::TextInput, "Message").unwrap();
    d.text("Keep this reply");
    d.press(keysym::RETURN);
    assert_eq!(field_text(&d, "Message"), "Keep this reply");
    asked.blocked.set(false);
    assert!(
        !b.outbox()
            .take()
            .iter()
            .any(|(_, a)| matches!(a, Action::CreateMessage { .. } | Action::PostMessage { .. }))
    );
    d.press(keysym::RETURN);
    assert_eq!(b.outbox().take().iter().filter(|(_,a)|matches!(a,Action::CreateMessage{thread:201,body} if &**body=="Keep this reply")).count(),1);
}

#[test]
fn one_thread_alone_has_no_tabs_and_its_composer_sends() {
    let (mut d, b, left) = single_thread("Hello");
    d.wait(Wait::Visible(Role::Label, "Hello".into()), 3)
        .unwrap();
    assert!(d.find(Role::Button, "Edit message").is_none());
    assert!(d.find(Role::Button, "Delete message").is_none());
    d.wait(
        Wait::Visible(Role::Label, "at 2026-12-17T14:05:00Z".into()),
        3,
    )
    .unwrap();
    d.click(Role::Button, "Add to message").unwrap();
    d.wait(Wait::Visible(Role::Button, "Voice conversation".into()), 3)
        .unwrap();
    d.click(Role::Button, "Add to message").unwrap();
    assert!(d.find(Role::TabList, "Threads").is_none());
    assert!(d.find(Role::Tab, "Thread 1").is_none());
    assert!(d.find(Role::Button, "New thread").is_none());
    assert!(d.find(Role::Button, "Fiote conversation settings").is_none());
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub: MESSAGES, query, .. } if &**query == "messages of thread 201")));
    d.click(Role::TextInput, "Message").unwrap();
    d.text("Hi");
    d.press(keysym::RETURN);
    let sent = b.outbox().take();
    assert!(
        matches!(&sent.last().unwrap().1, Action::CreateMessage { thread: 201, body } if &**body == "Hi"),
        "{sent:?}"
    );
    assert!(!left.get());
}

fn turn_part(id: u64, body: &str, state: &str, info: serde_json::Value) -> Row {
    let mut fields = vec![
        ("body", t(body)),
        ("author_name", t("Fiote")),
        ("message_state", t(state)),
        ("tool", t(&info.to_string())),
    ];
    if info["reply"] != true {
        fields.push(("transcript", Value::Ids(Arc::from([id + 500]))));
    }
    row(id, &fields)
}

fn assert_vertical_order(d: &StageDouble, nodes: &[(Role, &str)]) {
    let mut bottom = f32::NEG_INFINITY;
    for &(role, name) in nodes {
        let node = d
            .find(role, name)
            .unwrap_or_else(|| panic!("missing {name}"));
        let [_, y, _, height] = d.node_rect(node).unwrap();
        assert!(
            height > 0. && y + 0.5 >= bottom,
            "{name} at {y} with height {height} should follow the previous row ending at {bottom}"
        );
        bottom = y + height;
    }
}

#[test]
fn fiote_expanded_workspace_steps_stay_before_later_activity_and_the_answer() {
    use serde_json::json;
    for mixed in [false, true] {
        let (mut d, _boards, _) = single_thread("Make a card");
        let update = "Checking the result";
        let reply = "Your project card is ready.";
        let (text, offset) = if mixed {
            (format!("{update}\n\n{reply}"), update.len())
        } else {
            (reply.to_owned(), 0)
        };
        let step = |id, name| {
            turn_part(
                id,
                name,
                "finished",
                json!({"turn":"t","status":"completed","workspace_reply":"t","on_canvas":"1 editable note"}),
            )
        };
        let mut rows = vec![
            step(304, "Update the sketch"),
            step(303, "Check the workspace"),
            turn_part(
                302,
                &text,
                "finished",
                json!({"turn":"t","reply":true,"native":true,"offset":offset}),
            ),
            message(301, "Ana", "Make a card", "finished"),
        ];
        if mixed {
            rows.insert(
                0,
                turn_part(
                    305,
                    "run_command",
                    "finished",
                    json!({"turn":"t","status":"completed","before":offset}),
                ),
            );
        }
        snapshot(&mut d, MESSAGES, 2, rows);
        d.pump();
        if mixed {
            d.click(Role::Button, "Show Fiote activity").unwrap();
            d.click(Role::Button, "Show 1 tool call").unwrap();
        }
        let mut order = vec![
            (Role::Label, "Make a card"),
            (Role::Button, "Hide 2 steps"),
            (Role::Label, "Check the workspace"),
            (Role::Label, "Update the sketch"),
        ];
        if mixed {
            order.extend([
                (Role::Label, update),
                (Role::Button, "Hide 1 tool call"),
                (Role::Label, "Run a command"),
            ]);
        }
        order.push((Role::Label, reply));
        for _ in 0..2 {
            assert!(d.find(Role::Label, "Check the workspace").is_none());
            d.click(Role::Button, "Show 2 steps").unwrap();
            assert_vertical_order(&d, &order);
            d.click(Role::Button, "Hide 2 steps").unwrap();
        }
    }
}

#[test]
fn fiote_activity_collapses_on_completion_and_transcripts_load_only_on_demand() {
    use serde_json::json;
    let (mut d, _boards, _) = single_thread("Please check");
    let first = "Checking café";
    let second = format!("{first}\n\nReading results");
    let body = format!("{second}\n\nAll good");
    let part = |id, name, end| {
        turn_part(
            id,
            name,
            "finished",
            json!({"turn":"t1","status":"completed","before":end,"preview":"Private command output"}),
        )
    };
    snapshot(
        &mut d,
        MESSAGES,
        2,
        vec![
            part(305, "run_command", second.len()),
            part(304, "Read a skill", first.len()),
            part(303, "read_file", first.len()),
            turn_part(
                302,
                &body,
                "writing",
                json!({"turn":"t1","reply":true,"native":true,"offset":second.len()}),
            ),
            message(301, "Ana", "Please check", "finished"),
        ],
    );
    d.pump();
    d.wait(Wait::Visible(Role::Button, "Hide Fiote activity".into()), 5)
        .unwrap();
    for label in ["Please check", first, "Reading results", "All good"] {
        assert!(d.find(Role::Label, label).is_some(), "{label}");
    }
    assert!(d.find(Role::Label, "Read a skill").is_none());
    assert!(d.find(Role::Label, "Private command output").is_none());
    let position = |role, name: &str| d.node_rect(d.find(role, name).unwrap()).unwrap()[1];
    assert!(position(Role::Label, first) < position(Role::Button, "Show 2 tool calls"));
    assert!(position(Role::Button, "Show 2 tool calls") < position(Role::Label, "Reading results"));
    assert!(position(Role::Label, "Reading results") < position(Role::Button, "Show 1 tool call"));
    assert!(position(Role::Button, "Show 1 tool call") < position(Role::Label, "All good"));
    patch(&mut d, MESSAGES, 2, 5, 302, "message_state", t("finished"));
    d.pump();
    d.wait(Wait::Visible(Role::Button, "Show Fiote activity".into()), 5)
        .unwrap();
    assert!(d.find(Role::Label, first).is_none());
    assert!(d.find(Role::Label, "Reading results").is_none());
    assert!(d.find(Role::Label, "All good").is_some());
    assert!(d.find(Role::Label, "Please check").is_some());
    d.click(Role::Button, "Show Fiote activity").unwrap();
    d.click(Role::Button, "Show 1 tool call").unwrap();
    assert!(d.find(Role::Label, "Run a command").is_some());
    assert!(d.find(Role::Label, "Private command output").is_none());
    assert!(sub_of(&d, "messages of thread 805").is_none());
    d.click(Role::Button, "Show / hide tool transcript")
        .unwrap();
    assert!(sub_of(&d, "messages of thread 805").is_some());
    assert_vertical_order(
        &d,
        &[
            (Role::Button, "Hide 1 tool call"),
            (Role::Label, "Run a command"),
            (Role::Label, "Private command output"),
            (Role::Label, "All good"),
        ],
    );
    d.click(Role::Button, "Show / hide tool transcript")
        .unwrap();
    assert!(d.find(Role::Label, "Private command output").is_none());
    d.click(Role::Button, "Hide Fiote activity").unwrap();
    message_menu(&mut d, "All good");
    d.click(Role::Button, "Copy message").unwrap();
    assert_eq!(&*d.c.w.selections[&(d.c.w.next_selection - 1)], "All good");
}

#[test]
fn only_linked_agent_updates_collapse_and_interruption_remains_visible() {
    use serde_json::json;
    let (mut d, _boards, _) = single_thread("Please check");
    snapshot(
        &mut d,
        MESSAGES,
        2,
        vec![
            turn_part(
                307,
                "Separate reply",
                "finished",
                json!({"turn":"two","reply":true}),
            ),
            turn_part(
                306,
                "Stopped by you.",
                "interrupted",
                json!({"turn":"one","reply":true}),
            ),
            message(305, "Ana", "A correction", "finished"),
            turn_part(
                304,
                "Test failed",
                "finished",
                json!({"turn":"one","status":"failed","preview":"Output"}),
            ),
            turn_part(
                303,
                "Waiting for results",
                "finished",
                json!({"turn":"one","reply":true}),
            ),
            turn_part(
                302,
                "Trying a fix",
                "finished",
                json!({"turn":"one","reply":true}),
            ),
            message(301, "Ana", "Please check", "finished"),
        ],
    );
    d.pump();
    d.wait(Wait::Visible(Role::Button, "Show Fiote activity".into()), 5)
        .unwrap();
    for label in [
        "A correction",
        "Please check",
        "Stopped by you.",
        "Separate reply",
        "Failed",
    ] {
        assert!(d.find(Role::Label, label).is_some(), "{label}");
    }
    let position = |label: &str| d.node_rect(d.find(Role::Label, label).unwrap()).unwrap()[1];
    assert!(position("A correction") < position("Stopped by you."));
    assert!(position("Stopped by you.") < position("Separate reply"));
    for label in ["Trying a fix", "Waiting for results", "Output"] {
        assert!(d.find(Role::Label, label).is_none(), "{label}");
    }
    d.click(Role::Button, "Show Fiote activity").unwrap();
    assert!(d.find(Role::Label, "Trying a fix").is_some());
    assert!(d.find(Role::Label, "Waiting for results").is_some());
}

#[test]
fn marked_commentary_without_a_tool_keeps_the_final_answer_first_class() {
    use serde_json::json;
    let (mut d, _boards, _) = single_thread("Please check");
    snapshot(
        &mut d,
        MESSAGES,
        2,
        vec![
            turn_part(
                302,
                "Café\nReading\nAll good",
                "finished",
                json!({"turn":"one","reply":true,"native":true,"comments":[5,13]}),
            ),
            message(301, "Ana", "Please check", "finished"),
        ],
    );
    d.pump();
    assert!(d.find(Role::Label, "Café").is_none());
    assert!(d.find(Role::Label, "Reading").is_none());
    assert!(d.find(Role::Label, "All good").is_some());
    d.click(Role::Button, "Show Fiote activity").unwrap();
    let position = |label: &str| d.node_rect(d.find(Role::Label, label).unwrap()).unwrap()[1];
    assert!(position("Café") < position("Reading"));
    assert!(position("Reading") < position("All good"));
    assert!(d.find(Role::Button, "Show 1 tool call").is_none());
    message_menu(&mut d, "All good");
    d.click(Role::Button, "Copy message").unwrap();
    assert_eq!(&*d.c.w.selections[&(d.c.w.next_selection - 1)], "All good");
}

#[test]
fn agent_calls_before_any_text_stay_above_the_first_update() {
    use serde_json::json;
    let (mut d, _boards, _) = single_thread("Please check");
    let part = |id, before| {
        turn_part(
            id,
            "Read a file",
            "finished",
            json!({"turn":"one","status":"completed","before_reply":before}),
        )
    };
    snapshot(
        &mut d,
        MESSAGES,
        2,
        vec![
            turn_part(
                306,
                "All good",
                "finished",
                json!({"turn":"one","reply":true}),
            ),
            part(305, false),
            part(304, true),
            part(303, true),
            turn_part(
                302,
                "First update",
                "finished",
                json!({"turn":"one","reply":true}),
            ),
            message(301, "Ana", "Please check", "finished"),
        ],
    );
    d.pump();
    d.click(Role::Button, "Show Fiote activity").unwrap();
    let position = |role, name: &str| d.node_rect(d.find(role, name).unwrap()).unwrap()[1];
    assert!(position(Role::Button, "Show 2 tool calls") < position(Role::Label, "First update"));
    assert!(position(Role::Label, "First update") < position(Role::Button, "Show 1 tool call"));
    assert!(position(Role::Button, "Show 1 tool call") < position(Role::Label, "All good"));
}

#[test]
fn long_turn_requests_the_missing_root_even_when_its_tools_fit_in_one_row() {
    use serde_json::json;
    let (mut d, _boards, _) = single_thread("Please check");
    snapshot(
        &mut d,
        MESSAGES,
        2,
        vec![turn_part(
            390,
            "Read a file",
            "finished",
            json!({"turn":"old","status":"completed","root_window":85}),
        )],
    );
    d.pump();
    assert!(
        d.c.w
            .store
            .out
            .iter()
            .any(|r| matches!(r,Request::SetDemand {sub:MESSAGES,demand} if demand.window.end>=85))
    );
}
