//! The adapter against a Cell: titles and bodies saved as document updates through the edit
//! journal with both receipts, the Cell's own changes reaching Content's text, Boards' actions,
//! and fetches.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use engine::{Engine, actions::Action};
use lince_content::text::session::TextOp;
use transport::text_replica::{TextField, TextReplica};

use super::rows::Interner;
use super::{AdapterLink, RingOut};
use crate::bus::{Body, Envelope, MutationOk, Receipt, RemoteOp, Request, Value};
use crate::fields;

struct Harness {
    runtime: tokio::runtime::Runtime,
    engine: Arc<Engine>,
    link: AdapterLink,
    interner: Arc<Mutex<Interner>>,
    rx: rtrb::Consumer<Envelope>,
    arrived: Vec<Body>,
    dir: tempfile::TempDir,
}

impl Harness {
    fn new() -> Harness {
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_stack_size(32 << 20).enable_all().build().unwrap();
        let engine = runtime.block_on(async {
            let url = format!("sqlite://{}?mode=rwc", dir.path().join("cell.sqlite").display());
            let engine = Arc::new(Engine::open(&url).await.unwrap());
            engine.open_edit_journal(&dir.path().join("edits")).await.unwrap();
            engine
        });
        let cell = cell::CellRuntime {
            engine: Arc::clone(&engine),
            store: engine.store.clone(),
            lanes: Arc::new(transport::LaneHub::new()),
            wire: Arc::new(tokio::sync::RwLock::new(None)),
            speech: None,
            commands: Default::default(),
            information: None,
            fiote: None,
        };
        let (tx, rx) = rtrb::RingBuffer::new(4_096);
        let interner = Arc::new(Mutex::new(Interner::default()));
        let link = super::start(runtime.handle(), cell, Box::new(RingOut::new(tx, Box::new(|| {}))), Arc::clone(&interner));
        Harness { runtime, engine, link, interner, rx, arrived: Vec::new(), dir }
    }

    fn record(&self, head: &str, body: &str) -> (String, u64) {
        let action = Action::CreateRecord { slug: None, kind: nucleus::RecordKind::Plain, head: head.into(), body: body.into(), quantity: 0.0 };
        let uid = self.runtime.block_on(self.engine.act(action, None)).unwrap().created.unwrap();
        let id = self.interner.lock().unwrap().id(&uid);
        (uid, id)
    }

    fn send(&self, req: Request) {
        self.link.requests.send(req).unwrap();
    }

    fn type_text(&self, record: u64, field: u32, ops: &[(u64, u32, u32, &str)]) {
        let ops: Vec<TextOp> = ops.iter().map(|(seq, at, delete, insert)| TextOp { seq: *seq, at: *at, delete: *delete, insert: Arc::from(*insert) }).collect();
        let from = ops[0].seq;
        self.send(Request::TextOps { record, field, from, ops: Arc::from(ops) });
    }

    /// The first message that matches, waiting up to 20 s; the others stay for later waits.
    fn wait(&mut self, what: &str, want: impl Fn(&Body) -> bool) -> Body {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            while let Ok(env) = self.rx.pop() {
                self.arrived.push(env.body);
            }
            if let Some(i) = self.arrived.iter().position(&want) {
                return self.arrived.remove(i);
            }
            assert!(Instant::now() < deadline, "no {what}; arrived: {:?}", self.arrived);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn synced(&mut self, record: u64, field: u32, through: u64) {
        self.wait("journaled", |b| matches!(b, Body::Receipt(Receipt::Journaled { record: r, field: f, through: t }) if *r == record && *f == field && *t == through));
        self.wait("synced", |b| matches!(b, Body::Receipt(Receipt::Synced { record: r, field: f, through: t }) if *r == record && *f == field && *t == through));
    }

    fn accepted(&mut self, id: u64) -> MutationOk {
        match self.wait("a final receipt", |b| matches!(b, Body::Receipt(Receipt::Mutation { id: i, .. }) if *i == id)) {
            Body::Receipt(Receipt::Mutation { result: Ok(ok), .. }) => ok,
            other => panic!("mutation {id} was refused: {other:?}"),
        }
    }

    /// The Record's head and body as the Cell's document holds them.
    fn texts(&self, uid: &str) -> (String, String) {
        self.runtime.block_on(self.engine.doc_text(uid)).unwrap()
    }
}

#[test]
fn titles_and_bodies_are_saved_as_document_updates_with_both_receipts() {
    let mut h = Harness::new();
    let (uid, id) = h.record("Buy milk", "");
    h.type_text(id, fields::HEAD, &[(1, 4, 0, "oat ")]);
    h.synced(id, fields::HEAD, 1);
    assert_eq!(h.texts(&uid).0, "Buy oat milk");

    // A body typed in two batches, with characters of several bytes.
    h.type_text(id, fields::BODY, &[(1, 0, 0, "café")]);
    h.type_text(id, fields::BODY, &[(2, 5, 0, " ☕"), (3, 0, 1, "C")]);
    h.wait("the body synced", |b| matches!(b, Body::Receipt(Receipt::Synced { field: fields::BODY, through: 3, .. })));
    assert_eq!(h.texts(&uid).1, "Café ☕");

    // A whole-field write: saved locally, then applied.
    h.send(Request::Mutate { id: 7, record: id, field: fields::HEAD, value: Value::Text(Arc::from("Buy bread")), base_rev: 0 });
    h.wait("saved locally", |b| matches!(b, Body::Receipt(Receipt::MutationJournaled { id: 7 })));
    h.accepted(7);
    assert_eq!(h.texts(&uid).0, "Buy bread");

    let s = &h.link.stats;
    let load = |a: &std::sync::atomic::AtomicU64| a.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(load(&s.docs_joined), 1, "one document, joined once");
    assert!(load(&s.text_updates) >= 3 && load(&s.text_updates) <= 4, "an update per flush: {}", load(&s.text_updates));
    assert_eq!(load(&s.edit_errors), 0);
}

#[test]
fn the_cells_changes_reach_contents_text_and_typing_merges_with_them() {
    let mut h = Harness::new();
    let (uid, id) = h.record("ab", "");
    h.type_text(id, fields::HEAD, &[(1, 2, 0, "c")]);
    h.synced(id, fields::HEAD, 1);
    assert_eq!(h.texts(&uid).0, "abc");

    // Another writer changes the title (the Cell's own text action, as an assistant's edit).
    let action = Action::EditRecordText { target: uid.clone(), head: Some("Xabc".into()), body: None };
    h.runtime.block_on(h.engine.act(action, None)).unwrap();
    let remote = h.wait("the remote operation", |b| matches!(b, Body::TextOps { record, field: fields::HEAD, .. } if *record == id));
    let Body::TextOps { ops, .. } = remote else { unreachable!() };
    assert_eq!(&*ops, &[RemoteOp { at: 0, delete: 0, insert: Arc::from("X") }]);

    // Content applied it and types at its end; the Cell holds both.
    h.type_text(id, fields::HEAD, &[(2, 4, 0, "d")]);
    h.synced(id, fields::HEAD, 2);
    assert_eq!(h.texts(&uid).0, "Xabcd");
}

#[test]
fn operations_made_on_a_text_the_replica_moved_past_are_rebased() {
    let h = Harness::new();
    let (uid, _) = h.record("one two", "");
    let (snapshot, version) = h.runtime.block_on(h.engine.collab_state(&uid)).unwrap();
    let mut replica = TextReplica::from_snapshot(&snapshot).unwrap();
    // The Cell's text moves on and the replica merges the change; Content has not seen it.
    let action = Action::EditRecordText { target: uid.clone(), head: Some("zero one two".into()), body: None };
    h.runtime.block_on(h.engine.act(action, None)).unwrap();
    let (update, _) = h.runtime.block_on(h.engine.collab_since(&uid, &version)).unwrap().expect("a change");
    replica.import(&update).unwrap();
    // Content appends "!" to the text it holds.
    let ops = [TextOp { seq: 1, at: 7, delete: 0, insert: Arc::from("!") }];
    let remote = super::text::apply_ops(&mut replica, TextField::Head, "one two", &ops).unwrap();
    assert_eq!(replica.text(TextField::Head), "zero one two!");
    // Content is sent the change it had not seen, placed in the text it now holds.
    let mut content = String::from("one two!");
    for op in &remote {
        content.replace_range(op.at as usize..(op.at + op.delete) as usize, &op.insert);
    }
    assert_eq!(content, "zero one two!");
}

#[test]
fn boards_actions_create_threads_and_messages_and_name_what_they_made() {
    let mut h = Harness::new();
    let (_uid, id) = h.record("Plan", "");
    let thread = lince_tools_boards::outbox::Action::CreateThread { record: id, title: Arc::from("Questions") };
    h.send(Request::Action { id: 1, record: Some(id), action: Arc::from(thread.json()) });
    let made = h.accepted(1).created.expect("the thread it made");
    let message = lince_tools_boards::outbox::Action::CreateMessage { thread: made, body: Arc::from("First \"one\"") };
    h.send(Request::Action { id: 2, record: Some(made), action: Arc::from(message.json()) });
    assert!(h.accepted(2).created.is_some(), "the message it made");
    h.send(Request::Action { id: 3, record: None, action: Arc::from(r#"{"unknown":{}}"#) });
    let refused = h.wait("a refusal", |b| matches!(b, Body::Receipt(Receipt::Mutation { id: 3, result: Err(_) })));
    assert!(matches!(refused, Body::Receipt(Receipt::Mutation { result: Err(_), .. })));
}

#[test]
fn fetches_answer_with_the_bytes_within_the_limit_and_inside_lince_files() {
    let mut h = Harness::new();
    // The engine reads `files/` under Lince's data directory; this test points it at its own.
    let data = h.dir.path().join("data");
    std::fs::create_dir_all(data.join("files")).unwrap();
    std::fs::write(data.join("files/photo.png"), b"\x89PNG....").unwrap();
    if utils::config::set_lince_data_dir_override(data.clone()).is_err() && utils::config::lince_data_dir().as_deref() != Some(data.as_path()) {
        eprintln!("skipped: another test set Lince's data directory");
        return;
    }
    h.send(Request::Fetch { id: 1, source: Arc::from("files/photo.png"), max_bytes: 64 << 20 });
    match h.wait("the bytes", |b| matches!(b, Body::Fetched { id: 1, .. })) {
        Body::Fetched { result: Ok(bytes), .. } => assert_eq!(&*bytes, b"\x89PNG...."),
        other => panic!("{other:?}"),
    }
    h.send(Request::Fetch { id: 2, source: Arc::from("files/photo.png"), max_bytes: 4 });
    assert!(matches!(h.wait("a refusal", |b| matches!(b, Body::Fetched { id: 2, .. })), Body::Fetched { result: Err(_), .. }), "over the limit");
    h.send(Request::Fetch { id: 3, source: Arc::from("files/../cell.sqlite"), max_bytes: 64 << 20 });
    assert!(matches!(h.wait("a refusal", |b| matches!(b, Body::Fetched { id: 3, .. })), Body::Fetched { result: Err(_), .. }), "outside the files");
}

/// Keystroke to journaled (saved locally) and to applied, through `Mutation::Text`, typing one
/// character at a time into the middle of a 100 KB body. A measurement, run under the measuring
/// lock: `cargo test -p lince-next --bin lince-next -- adapter::live_tests::keystroke --ignored
/// --nocapture`.
#[test]
#[ignore = "a measurement: run under the measuring lock"]
fn keystroke_cost_through_document_updates() {
    let mut h = Harness::new();
    let body: String = (0..2_000).map(|i| format!("Line {i:05} of a long body that is typed into.....\n")).collect();
    assert!(body.len() >= 100_000);
    let (uid, id) = h.record("Long", &body);
    let middle = (body.len() / 2) as u32;
    // The first keystroke joins the document.
    h.type_text(id, fields::BODY, &[(1, middle, 0, "x")]);
    h.synced(id, fields::BODY, 1);
    let fine = |h: &mut Harness, seq: u64, synced: bool| loop {
        while let Ok(env) = h.rx.pop() {
            h.arrived.push(env.body);
        }
        let hit = h.arrived.iter().position(|b| match b {
            Body::Receipt(Receipt::Journaled { field: fields::BODY, through, .. }) => !synced && *through == seq,
            Body::Receipt(Receipt::Synced { field: fields::BODY, through, .. }) => synced && *through == seq,
            _ => false,
        });
        if let Some(i) = hit {
            h.arrived.remove(i);
            return;
        }
        std::thread::sleep(Duration::from_micros(50));
    };
    let (mut journaled, mut applied) = (Vec::new(), Vec::new());
    let keystrokes = 120u64;
    for k in 0..keystrokes {
        let seq = k + 2;
        let t0 = Instant::now();
        h.type_text(id, fields::BODY, &[(seq, middle + 1 + k as u32, 0, "y")]);
        fine(&mut h, seq, false);
        journaled.push(t0.elapsed().as_secs_f64() * 1e3);
        fine(&mut h, seq, true);
        applied.push(t0.elapsed().as_secs_f64() * 1e3);
    }
    let summary = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        let at = |q: f64| v[((v.len() as f64 - 1.0) * q).round() as usize];
        format!("p50 {:.2} ms, p95 {:.2} ms, max {:.2} ms", at(0.5), at(0.95), at(1.0))
    };
    eprintln!("keystroke to journaled: {}", summary(journaled));
    eprintln!("keystroke to applied:   {}", summary(applied));
    let s = &h.link.stats;
    let load = |a: &std::sync::atomic::AtomicU64| a.load(std::sync::atomic::Ordering::Relaxed);
    eprintln!("updates sent {}, operations {}, documents joined {}", load(&s.text_updates), load(&s.text_ops), load(&s.docs_joined));
    assert_eq!(h.texts(&uid).1.len(), body.len() + 1 + keystrokes as usize);
}
