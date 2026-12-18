//! Boards' answers through the adapter's own loop and a Cell: lince-interface's path from the boards'
//! requests (the query texts, actions and field writes the boards make) to the bus messages Content
//! applies. A thread's message sent and arriving in its list with its mention linked; a calendar's
//! entry moving when its Record's date is written, and a timestamp keeping its time; an
//! attachment's bytes fetched; a notice deleted.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use engine::Engine;
use lince_boards::outbox::Action as BoardAction;
use lince_boards::queries::BoardQuery;

use super::super::rows::{Interner, days};
use super::super::{AdapterLink, RingOut};
use crate::bus::{
    Body, Envelope, FieldId, ListOp, MutationOk, Receipt, RecordId, Request, SubId, Value,
    everything,
};
use crate::fields;

struct Flow {
    runtime: tokio::runtime::Runtime,
    engine: Arc<Engine>,
    fiote: Option<Arc<cell::fiote::Host>>,
    link: AdapterLink,
    interner: Arc<Mutex<Interner>>,
    rx: rtrb::Consumer<Envelope>,
    /// Receipts and other messages not yet waited for.
    arrived: Vec<Body>,
    /// What Content holds of each subscription: rows by Record, their fields' newest values.
    held: HashMap<SubId, HashMap<RecordId, HashMap<FieldId, Value>>>,
    _dir: tempfile::TempDir,
}

impl Flow {
    fn new() -> Flow {
        Flow::open(false)
    }

    /// A Flow whose Cell has its Fiote host, as the interface's own Cell does.
    fn open(with_fiote: bool) -> Flow {
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_stack_size(32 << 20)
            .enable_all()
            .build()
            .unwrap();
        let engine = runtime.block_on(async {
            let url = format!(
                "sqlite://{}?mode=rwc",
                dir.path().join("cell.sqlite").display()
            );
            let mut engine = Engine::open(&url).await.unwrap();
            engine.file_grants =
                engine::file_grants::FileGrants::with_data_folder(dir.path().join("data/files"));
            let engine = Arc::new(engine);
            engine
                .open_edit_journal(&dir.path().join("edits"))
                .await
                .unwrap();
            engine
        });
        let fiote = with_fiote.then(|| {
            Arc::new(
                runtime
                    .block_on(cell::fiote::Host::open(
                        Arc::clone(&engine),
                        dir.path().join("fiote"),
                    ))
                    .unwrap(),
            )
        });
        let cell = cell::CellRuntime {
            engine: Arc::clone(&engine),
            store: engine.store.clone(),
            lanes: Arc::new(transport::LaneHub::new()),
            wire: Arc::new(tokio::sync::RwLock::new(None)),
            speech: None,
            commands: Default::default(),
            information: None,
            fiote: fiote.clone(),
        };
        let (tx, rx) = rtrb::RingBuffer::new(4_096);
        let interner = Arc::new(Mutex::new(Interner::default()));
        let link = super::super::start(
            runtime.handle(),
            cell,
            Box::new(RingOut::new(tx, Box::new(|| {}))),
            Arc::clone(&interner),
        );
        Flow {
            runtime,
            engine,
            fiote,
            link,
            interner,
            rx,
            arrived: Vec::new(),
            held: HashMap::new(),
            _dir: dir,
        }
    }

    fn record(&self, head: &str, slug: Option<&str>) -> (String, RecordId) {
        let action = engine::actions::Action::CreateRecord {
            slug: slug.map(str::to_string),
            kind: nucleus::RecordKind::Plain,
            head: head.into(),
            body: String::new(),
            quantity: 1.0,
        };
        let uid = self
            .runtime
            .block_on(self.engine.act(action, None))
            .unwrap()
            .created
            .unwrap();
        let id = self.interner.lock().unwrap().id(&uid);
        (uid, id)
    }

    fn send(&self, req: Request) {
        self.link.requests.send(req).unwrap();
    }

    /// One request to the Cell's Fiote host.
    fn fiote(&self, request: fiote::config::Request) -> fiote::config::Status {
        use transport::fiote::Service as _;
        let host = self.fiote.as_ref().expect("a Flow with its Fiote host");
        self.runtime.block_on(host.handle(request)).unwrap()
    }

    fn act(&self, id: u64, action: &BoardAction) {
        self.send(Request::Action {
            id,
            record: action.record(),
            action: Arc::from(action.json()),
        });
    }

    /// Takes what arrived: results into what Content holds, the rest kept for waits.
    fn take(&mut self) {
        while let Ok(env) = self.rx.pop() {
            match env.body {
                Body::Snapshot(s) => {
                    self.link.acks.set(s.sub, s.rev);
                    let rows = self.held.entry(s.sub).or_default();
                    rows.clear();
                    for r in s.rows.iter() {
                        rows.insert(r.record, r.values.iter().cloned().collect());
                    }
                }
                Body::Delta(d) => {
                    self.link.acks.set(d.sub, d.rev);
                    let rows = self.held.entry(d.sub).or_default();
                    for op in &d.list {
                        if let ListOp::Insert { row: Some(r), .. } = op {
                            rows.insert(r.record, r.values.iter().cloned().collect());
                        }
                    }
                    for p in &d.patches {
                        rows.entry(p.record)
                            .or_default()
                            .insert(p.field, p.value.clone());
                    }
                }
                other => self.arrived.push(other),
            }
        }
    }

    /// Waits up to 20 s until what Content holds of `sub` passes `check`.
    fn until(
        &mut self,
        what: &str,
        sub: SubId,
        check: impl Fn(&HashMap<RecordId, HashMap<FieldId, Value>>) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.take();
            if self.held.get(&sub).is_some_and(&check) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "{what}: held {:?}; arrived {:?}",
                self.held.get(&sub),
                self.arrived
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The first message that matches, waiting up to 20 s.
    fn wait(&mut self, what: &str, want: impl Fn(&Body) -> bool) -> Body {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.take();
            if let Some(i) = self.arrived.iter().position(&want) {
                return self.arrived.remove(i);
            }
            assert!(
                Instant::now() < deadline,
                "no {what}; arrived: {:?}",
                self.arrived
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn accepted(&mut self, id: u64) -> MutationOk {
        match self.wait(
            "a final receipt",
            |b| matches!(b, Body::Receipt(Receipt::Mutation { id: i, .. }) if *i == id),
        ) {
            Body::Receipt(Receipt::Mutation { result: Ok(ok), .. }) => ok,
            other => panic!("{id} was refused: {other:?}"),
        }
    }
}

fn field(name: &str) -> FieldId {
    fields::id(name).unwrap_or_else(|| panic!("{name} is in the catalogue"))
}

#[test]
fn a_message_sent_arrives_in_its_thread_with_its_mention_linked() {
    let mut f = Flow::new();
    let (_, record) = f.record("Plan", None);
    let (ana_uid, ana) = f.record("Ana Lima", Some("ana"));
    f.act(
        1,
        &BoardAction::CreateThread {
            record,
            title: Arc::from("Questions"),
        },
    );
    let thread = f.accepted(1).created.expect("the thread it made");
    f.send(Request::Subscribe {
        sub: 1,
        query: BoardQuery::Messages { thread }.to_query(),
        demand: everything(),
    });
    f.until("the empty list", 1, HashMap::is_empty);
    let send = BoardAction::PostMessage {
        thread,
        body: Arc::from("Hi @ana"),
        mentions: vec![(3, 7, ana)],
        parts: vec![
            serde_json::json!({ "kind": "attachment", "name": "a.txt", "mime_type": "text/plain", "data": "aGVsbG8=" }),
        ],
        literal: false,
    };
    f.act(2, &send);
    let message = f.accepted(2).created.expect("the message it made");
    let (body, mentions) = (field("body"), field("mentions"));
    let linked = Value::Text(Arc::from(format!("Hi [@ana](record:{ana_uid})")));
    f.until("the message with its link", 1, |rows| {
        rows.get(&message).is_some_and(|r| {
            r.get(&body) == Some(&linked) && r.get(&mentions) == Some(&Value::Ids(Arc::from([ana])))
        })
    });
    f.send(Request::Fetch {
        id: 9,
        source: Arc::from(format!("message-attachment:{message}:0")),
        max_bytes: 1024,
    });
    match f.wait("the attachment", |b| {
        matches!(b, Body::Fetched { id: 9, .. })
    }) {
        Body::Fetched {
            result: Ok(bytes), ..
        } => assert_eq!(&*bytes, b"hello"),
        other => panic!("{other:?}"),
    }
}

/// A person's message in a thread reaches the Fiote host, as the Cell's local session hands it
/// over: here the one Fiote it addresses is off, and the message is kept with that warning.
#[test]
fn a_message_sent_in_a_fiote_thread_reaches_the_fiote_host() {
    let mut f = Flow::open(true);
    let design = f
        .fiote(fiote::config::Request::Create {
            head: "Design".into(),
        })
        .record;
    f.fiote(fiote::config::Request::Configure {
        record: design.clone(),
        settings: fiote::config::Settings {
            enabled: false,
            provider: fiote::config::ProviderKind("openai".into()),
            auth_method: "none".into(),
            model: "test-model".into(),
            endpoint: "http://127.0.0.1:1/v1/".into(),
            ..Default::default()
        },
        api_key: None,
    });
    let thread = f
        .fiote(fiote::config::Request::NewThread {
            source: None,
            title: "Plans".into(),
            recipients: vec![fiote::config::Recipient {
                id: design.clone(),
                mode: fiote::config::RecipientMode::Always,
            }],
            choices: Vec::new(),
        })
        .opened_thread
        .expect("the thread it made");
    let thread = f.interner.lock().unwrap().id(&thread);
    f.act(
        1,
        &BoardAction::PostMessage {
            thread,
            body: Arc::from("Hello"),
            mentions: Vec::new(),
            parts: Vec::new(),
            literal: false,
        },
    );
    let sent = f.accepted(1);
    assert!(sent.created.is_some());
    assert_eq!(
        sent.warnings,
        vec![Arc::<str>::from("Design is off and will not answer.")]
    );
}

#[test]
fn a_calendar_entry_moves_when_its_records_date_is_written() {
    let mut f = Flow::new();
    let (uid, record) = f.record("Dentist", None);
    let day = |d: &str| days(d).unwrap();
    f.send(Request::Mutate {
        id: 1,
        record,
        field: fields::START_DATE,
        value: Value::Date(day("2026-11-10")),
        base_rev: 0,
    });
    f.accepted(1);
    let month = BoardQuery::Calendar {
        from: day("2026-11-01"),
        until: day("2026-12-01"),
        zone: Arc::from("UTC"),
        area: Arc::from(r#"{"source":"record"}"#),
    };
    f.send(Request::Subscribe {
        sub: 2,
        query: month.to_query(),
        demand: everything(),
    });
    let at = |d: i32| {
        move |rows: &HashMap<RecordId, HashMap<FieldId, Value>>| {
            rows.get(&record).and_then(|r| r.get(&fields::START_DATE)) == Some(&Value::Date(d))
        }
    };
    f.until("the entry on the 10th", 2, at(day("2026-11-10")));
    f.send(Request::Mutate {
        id: 2,
        record,
        field: fields::START_DATE,
        value: Value::Date(day("2026-11-20")),
        base_rev: 0,
    });
    f.accepted(2);
    f.until("the entry on the 20th", 2, at(day("2026-11-20")));
    use engine::record_change::{Mutation, Request as Change, WorkField};
    let stamp = engine::actions::Action::ChangeRecord {
        request: Change {
            id: nucleus::new_uid("op"),
            record_uid: uid.clone(),
            mutation: Mutation::Work {
                field: WorkField::Start,
                value: serde_json::json!("2026-11-20T09:15:00-03:00"),
            },
        },
    };
    f.runtime.block_on(f.engine.act(stamp, None)).unwrap();
    f.send(Request::Mutate {
        id: 3,
        record,
        field: fields::START_DATE,
        value: Value::Date(day("2026-11-25")),
        base_rev: 0,
    });
    f.accepted(3);
    let work = f
        .runtime
        .block_on(store::records::get_extension(
            &f.engine.store.pool,
            &uid,
            "work",
        ))
        .unwrap()
        .unwrap();
    assert_eq!(work["start"], "2026-11-25T09:15:00-03:00");
    f.until("the entry on the 25th", 2, at(day("2026-11-25")));
}

#[test]
fn a_notice_deleted_leaves_the_log() {
    let mut f = Flow::new();
    let text = format!("boards flow notice {}", nucleus::new_uid("n"));
    utils::diagnostics::Diagnostics::global().report("boards-test", &text);
    f.send(Request::Subscribe {
        sub: 3,
        query: BoardQuery::Notices.to_query(),
        demand: everything(),
    });
    let message = field("message");
    let wanted = Value::Text(Arc::from(text.as_str()));
    f.until("the notice", 3, |rows| {
        rows.values().any(|r| r.get(&message) == Some(&wanted))
    });
    let notice = *f.held[&3]
        .iter()
        .find(|(_, r)| r.get(&message) == Some(&wanted))
        .unwrap()
        .0;
    f.send(Request::Delete {
        id: 4,
        record: notice,
    });
    f.accepted(4);
    let (_, all) = utils::diagnostics::Diagnostics::global().snapshot();
    assert!(
        !all.iter().any(|n| n.message == text),
        "dismissed from the log"
    );
}

/// Send → row and date write → calendar patch through the adapter's loop and a Cell: the time from a
/// board's request to the bus message Content applies. A measurement:
/// `cargo test -p lince-interface --features measure --lib -- adapter::boards::flow_tests::measure --ignored --nocapture`.
#[cfg(feature = "measure")]
#[test]
#[ignore = "a measurement (`--features measure`)"]
fn measure_a_send_and_a_date_move_end_to_end() {
    let mut f = Flow::new();
    let (_, record) = f.record("Plan", None);
    f.act(
        1,
        &BoardAction::CreateThread {
            record,
            title: Arc::from("Questions"),
        },
    );
    let thread = f.accepted(1).created.expect("the thread");
    f.send(Request::Subscribe {
        sub: 1,
        query: BoardQuery::Messages { thread }.to_query(),
        demand: everything(),
    });
    f.until("the empty list", 1, HashMap::is_empty);
    let day = |d: &str| days(d).unwrap();
    let month = BoardQuery::Calendar {
        from: day("2026-11-01"),
        until: day("2026-12-01"),
        zone: Arc::from("UTC"),
        area: Arc::from(r#"{"source":"record"}"#),
    };
    f.send(Request::Mutate {
        id: 2,
        record,
        field: fields::START_DATE,
        value: Value::Date(day("2026-11-01")),
        base_rev: 0,
    });
    f.accepted(2);
    f.send(Request::Subscribe {
        sub: 2,
        query: month.to_query(),
        demand: everything(),
    });
    f.until("the entry", 2, |rows| rows.contains_key(&record));
    let (mut sends, mut moves) = (Vec::new(), Vec::new());
    for k in 0..40u64 {
        let t0 = Instant::now();
        f.act(
            10 + k,
            &BoardAction::PostMessage {
                thread,
                body: Arc::from(format!("Message {k}")),
                mentions: Vec::new(),
                parts: Vec::new(),
                literal: false,
            },
        );
        let n = k as usize + 1;
        f.until("the message", 1, |rows| rows.len() == n);
        sends.push(t0.elapsed().as_secs_f64() * 1e3);
        let to = day("2026-11-02") + (k % 27) as i32;
        let t0 = Instant::now();
        f.send(Request::Mutate {
            id: 100 + k,
            record,
            field: fields::START_DATE,
            value: Value::Date(to),
            base_rev: 0,
        });
        f.until("the entry moved", 2, |rows| {
            rows.get(&record).and_then(|r| r.get(&fields::START_DATE)) == Some(&Value::Date(to))
        });
        moves.push(t0.elapsed().as_secs_f64() * 1e3);
    }
    let summary = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        let at = |q: f64| v[((v.len() as f64 - 1.0) * q).round() as usize];
        format!(
            "p50 {:.2} ms, p95 {:.2} ms, max {:.2} ms",
            at(0.5),
            at(0.95),
            at(1.0)
        )
    };
    eprintln!("a send to its row in the message list: {}", summary(sends));
    eprintln!("a date written to the calendar's patch: {}", summary(moves));
}
