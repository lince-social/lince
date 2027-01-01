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
        let link = super::start(
            runtime.handle(),
            cell,
            Box::new(RingOut::new(tx, Box::new(|| {}))),
            Arc::clone(&interner),
        );
        Harness {
            runtime,
            engine,
            link,
            interner,
            rx,
            arrived: Vec::new(),
            dir,
        }
    }

    fn record(&self, head: &str, body: &str) -> (String, u64) {
        let action = Action::CreateRecord {
            slug: None,
            kind: nucleus::RecordKind::Plain,
            head: head.into(),
            body: body.into(),
            quantity: 0.0,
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

    fn type_text(&self, record: u64, field: u32, ops: &[(u64, u32, u32, &str)]) {
        let ops: Vec<TextOp> = ops
            .iter()
            .map(|(seq, at, delete, insert)| TextOp {
                seq: *seq,
                at: *at,
                delete: *delete,
                insert: Arc::from(*insert),
            })
            .collect();
        let from = ops[0].seq;
        self.send(Request::TextOps {
            base: None,
            record,
            field,
            from,
            ops: Arc::from(ops),
        });
    }

    fn wait(&mut self, what: &str, want: impl Fn(&Body) -> bool) -> Body {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            while let Ok(env) = self.rx.pop() {
                self.arrived.push(env.body);
            }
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

    fn synced(&mut self, record: u64, field: u32, through: u64) {
        self.wait("journaled", |b| matches!(b, Body::Receipt(Receipt::Journaled { record: r, field: f, through: t }) if *r == record && *f == field && *t == through));
        self.wait("synced", |b| matches!(b, Body::Receipt(Receipt::Synced { record: r, field: f, through: t }) if *r == record && *f == field && *t == through));
    }

    fn accepted(&mut self, id: u64) -> MutationOk {
        match self.wait(
            "a final receipt",
            |b| matches!(b, Body::Receipt(Receipt::Mutation { id: i, .. }) if *i == id),
        ) {
            Body::Receipt(Receipt::Mutation { result: Ok(ok), .. }) => ok,
            other => panic!("mutation {id} was refused: {other:?}"),
        }
    }

    fn texts(&self, uid: &str) -> (String, String) {
        self.runtime.block_on(self.engine.doc_text(uid)).unwrap()
    }
}

fn selection_result(
    h: &mut Harness,
    id: u64,
    change: super::selection::Request,
) -> super::selection::Changed {
    h.send(Request::Action {
        id,
        record: None,
        action: change.encode().into(),
    });
    let Body::Receipt(Receipt::Done { result, .. }) = h.wait(
        "Record selection edit",
        |body| matches!(body,Body::Receipt(Receipt::Done{id:got,..}) if *got==id),
    ) else {
        unreachable!()
    };
    result
        .unwrap()
        .unwrap()
        .get::<super::selection::Changed>()
        .unwrap()
        .clone()
}

fn selection_change(
    h: &mut Harness,
    id: u64,
    change: super::selection::Request,
) -> super::selection::Changed {
    let changed = selection_result(h, id, change);
    assert_eq!(changed.failed, 0, "{:?}", changed.error);
    changed
}

#[test]
fn record_selection_deduplicates_changes_and_replays_a_whole_batch() {
    use super::selection::Request as Edit;
    let mut h = Harness::new();
    let (a, first) = h.record("A", "");
    let (b, second) = h.record("B", "");
    let quantity = |h: &Harness, uid: &str| {
        h.runtime
            .block_on(store::records::get(&h.engine.store.pool, uid))
            .unwrap()
            .map(|r| r.quantity.canonical())
    };
    let changed = selection_change(
        &mut h,
        101,
        Edit::Quantity(vec![first, second, first], "-186.5".into()),
    );
    assert_eq!(changed.count, 2);
    assert_eq!(quantity(&h, &a).as_deref(), Some("-186.5"));
    assert_eq!(quantity(&h, &a), quantity(&h, &b));
    let undo = selection_change(&mut h, 102, Edit::Replay(changed.ticket.unwrap()));
    assert_eq!(undo.count, 2);
    assert_eq!(quantity(&h, &a).unwrap().parse::<f64>().unwrap(), 0.);
    assert_eq!(quantity(&h, &a), quantity(&h, &b));
    let unchanged = selection_change(
        &mut h,
        106,
        Edit::Quantity(vec![first, second], "0.00".into()),
    );
    assert_eq!(unchanged.count, 0);
    assert!(unchanged.ticket.is_none());
    let redo = selection_change(&mut h, 103, Edit::Replay(undo.ticket.unwrap()));
    assert_eq!(redo.count, 2);
    assert_eq!(quantity(&h, &a).as_deref(), Some("-186.5"));
    let deleted = selection_change(&mut h, 104, Edit::Delete(vec![first, second]));
    assert_eq!(deleted.deleted.len(), 2);
    assert!(deleted.deleted.iter().any(|r| r.uid == a));
    assert!(deleted.deleted.iter().any(|r| r.uid == b));
    assert_eq!(quantity(&h, &b), None);
    let restored = selection_change(&mut h, 105, Edit::Replay(deleted.ticket.unwrap()));
    assert_eq!(restored.count, 2);
    assert!(restored.deleted.is_empty());
    assert_eq!(quantity(&h, &a).as_deref(), Some("-186.5"));
    assert_eq!(quantity(&h, &a), quantity(&h, &b));
    let redone = selection_change(&mut h, 107, Edit::Replay(restored.ticket.unwrap()));
    assert_eq!(redone.deleted.len(), 2);
    assert_eq!(quantity(&h, &a), None);
    assert_eq!(quantity(&h, &b), None);
}

#[test]
fn record_selection_links_and_cuts_only_the_requested_direction() {
    use super::selection::{Preset, Request as Edit};
    let mut h = Harness::new();
    let (_, first) = h.record("Left", "");
    let (_, second) = h.record("Right", "");
    let (_, third) = h.record("Other", "");
    let create = |action| {
        h.runtime
            .block_on(h.engine.act(action, None))
            .unwrap()
            .created
            .unwrap()
    };
    let lingua = create(Action::CreateLingua {
        name: "Graph".into(),
        visibility: "private".into(),
    });
    let predicate = create(Action::CreateConcept {
        lingua,
        name: "depends-on".into(),
        parents: vec![],
    });
    let add = |records, target| Edit::Apply {
        records,
        target,
        preset: Preset {
            concept: "depends-on".into(),
            pinned: Some(predicate.clone()),
            ..Default::default()
        },
        remove: false,
    };
    let made = selection_change(&mut h, 201, add(vec![first, third, second], Some(second)));
    assert_eq!(made.count, 2);
    let duplicate = selection_change(&mut h, 202, add(vec![first], Some(second)));
    assert!(duplicate.ticket.is_none());
    selection_change(&mut h, 203, add(vec![second], Some(first)));
    let inspect = || Edit::Cross {
        pairs: vec![(first, second)],
        cut_single: false,
    };
    let links = selection_change(&mut h, 204, inspect()).links.unwrap();
    assert_eq!(links.len(), 2);
    let cut = selection_change(&mut h, 205, Edit::Cut(vec![links[0].clone()]));
    let remaining = selection_change(&mut h, 206, inspect()).links.unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, links[1].id);
    let cut_one = selection_change(
        &mut h,
        215,
        Edit::Cross {
            pairs: vec![(first, second)],
            cut_single: true,
        },
    );
    assert_eq!(cut_one.count, 1);
    assert!(
        selection_change(&mut h, 216, inspect())
            .links
            .unwrap()
            .is_empty()
    );
    selection_change(&mut h, 217, Edit::Replay(cut_one.ticket.unwrap()));
    selection_change(&mut h, 207, Edit::Replay(cut.ticket.unwrap()));
    assert_eq!(
        selection_change(&mut h, 208, inspect())
            .links
            .unwrap()
            .len(),
        2
    );
    let mut changed_link = add(vec![first], Some(second));
    if let Edit::Apply { preset, .. } = &mut changed_link {
        preset.amount = Some("5".into());
    }
    let declined = selection_result(&mut h, 209, changed_link);
    assert_eq!((declined.count, declined.failed), (0, 1));
    assert!(declined.ticket.is_none());
    assert!(
        selection_change(&mut h, 210, add(vec![first], Some(second)))
            .ticket
            .is_none()
    );
    let applied = selection_change(&mut h, 211, add(vec![first, third, first], None));
    assert_eq!(applied.count, 2);
    let mut remove = add(vec![first, third], None);
    if let Edit::Apply { remove, .. } = &mut remove {
        *remove = true;
    }
    let removed = selection_change(&mut h, 212, remove);
    assert_eq!(removed.count, 2);
    assert_eq!(
        selection_change(&mut h, 213, Edit::Replay(removed.ticket.unwrap())).count,
        2
    );
    assert_eq!(
        selection_change(&mut h, 214, inspect())
            .links
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn titles_and_bodies_are_saved_as_document_updates_with_both_receipts() {
    let mut h = Harness::new();
    let (uid, id) = h.record("Buy milk", "");
    h.type_text(id, fields::HEAD, &[(1, 4, 0, "oat ")]);
    h.synced(id, fields::HEAD, 1);
    assert_eq!(h.texts(&uid).0, "Buy oat milk");

    h.type_text(id, fields::BODY, &[(1, 0, 0, "café")]);
    h.type_text(id, fields::BODY, &[(2, 5, 0, " ☕"), (3, 0, 1, "C")]);
    h.wait("the body synced", |b| {
        matches!(
            b,
            Body::Receipt(Receipt::Synced {
                field: fields::BODY,
                through: 3,
                ..
            })
        )
    });
    assert_eq!(h.texts(&uid).1, "Café ☕");

    h.send(Request::Mutate {
        id: 7,
        record: id,
        field: fields::HEAD,
        value: Value::Text(Arc::from("Buy bread")),
        base_rev: 0,
    });
    h.wait("saved locally", |b| {
        matches!(b, Body::Receipt(Receipt::MutationJournaled { id: 7 }))
    });
    h.accepted(7);
    assert_eq!(h.texts(&uid).0, "Buy bread");

    let s = &h.link.stats;
    let load = |a: &std::sync::atomic::AtomicU64| a.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(load(&s.docs_joined), 1, "one document, joined once");
    assert!(
        load(&s.text_updates) >= 3 && load(&s.text_updates) <= 4,
        "an update per flush: {}",
        load(&s.text_updates)
    );
    assert_eq!(load(&s.edit_errors), 0);
}

#[test]
fn the_cells_changes_reach_contents_text_and_typing_merges_with_them() {
    let mut h = Harness::new();
    let (uid, id) = h.record("ab", "");
    h.type_text(id, fields::HEAD, &[(1, 2, 0, "c")]);
    h.synced(id, fields::HEAD, 1);
    assert_eq!(h.texts(&uid).0, "abc");

    let action = Action::EditRecordText {
        target: uid.clone(),
        head: Some("Xabc".into()),
        body: None,
    };
    h.runtime.block_on(h.engine.act(action, None)).unwrap();
    let remote = h.wait(
        "the remote operation",
        |b| matches!(b, Body::TextOps { record, field: fields::HEAD, .. } if *record == id),
    );
    let Body::TextOps { ops, .. } = remote else {
        unreachable!()
    };
    assert_eq!(
        &*ops,
        &[RemoteOp {
            at: 0,
            delete: 0,
            insert: Arc::from("X")
        }]
    );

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
    let action = Action::EditRecordText {
        target: uid.clone(),
        head: Some("zero one two".into()),
        body: None,
    };
    h.runtime.block_on(h.engine.act(action, None)).unwrap();
    let (update, _) = h
        .runtime
        .block_on(h.engine.collab_since(&uid, &version))
        .unwrap()
        .expect("a change");
    replica.import(&update).unwrap();
    let ops = [TextOp {
        seq: 1,
        at: 7,
        delete: 0,
        insert: Arc::from("!"),
    }];
    let remote = super::text::apply_ops(&mut replica, TextField::Head, "one two", &ops).unwrap();
    assert_eq!(replica.text(TextField::Head), "zero one two!");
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
    let thread = lince_boards::outbox::Action::CreateThread {
        record: id,
        title: Arc::from("Questions"),
    };
    h.send(Request::Action {
        id: 1,
        record: Some(id),
        action: Arc::from(thread.json()),
    });
    let made = h.accepted(1).created.expect("the thread it made");
    let message = lince_boards::outbox::Action::CreateMessage {
        thread: made,
        body: Arc::from("First \"one\""),
    };
    h.send(Request::Action {
        id: 2,
        record: Some(made),
        action: Arc::from(message.json()),
    });
    assert!(h.accepted(2).created.is_some(), "the message it made");
    h.send(Request::Action {
        id: 3,
        record: None,
        action: Arc::from(r#"{"unknown":{}}"#),
    });
    let refused = h.wait("a refusal", |b| {
        matches!(
            b,
            Body::Receipt(Receipt::Mutation {
                id: 3,
                result: Err(_)
            })
        )
    });
    assert!(matches!(
        refused,
        Body::Receipt(Receipt::Mutation { result: Err(_), .. })
    ));
}

#[test]
fn a_composition_is_saved_into_the_organ_as_a_sand_record_and_other_kinds_are_refused() {
    let mut h = Harness::new();
    let body = r#"{"format":"lince.custom_component","composition":{"name":"Day counter","parts":[{"id":"count","size":[200,24],"component":{"kind":"text","text":"Days"}}]}}"#;
    let save = lince_components::organ::create_action("Day counter", body);
    h.send(Request::Action {
        id: 1,
        record: None,
        action: Arc::from(save),
    });
    let made = h
        .accepted(1)
        .created
        .expect("the receipt names the Record it made");
    let uid = h
        .interner
        .lock()
        .unwrap()
        .uid(made)
        .cloned()
        .expect("an interned uid");
    let record = h
        .runtime
        .block_on(store::records::get(&h.engine.store.pool, &uid))
        .unwrap()
        .expect("the Record");
    assert_eq!(record.kind, "sand");
    assert_eq!(record.head, "Day counter");
    assert!(record.body.contains("\"Day counter\""), "{}", record.body);
    h.send(Request::Action {
        id: 2,
        record: None,
        action: Arc::from(
            r#"{"action":"create-record","kind":"plain","head":"Milk","body":"oat"}"#,
        ),
    });
    assert!(h.accepted(2).created.is_some());
    let refused = [
        r#"{"action":"create-record","kind":"rule","head":"x"}"#.to_string(),
        r#"{"action":"create-record","kind":"sand","head":"x","slug":"admin"}"#.to_string(),
        lince_components::organ::create_action("Another name", body),
        lince_components::organ::create_action("Broken", "{\"format\":\"lince.custom_component\"}"),
    ];
    for (n, action) in refused.iter().enumerate() {
        let id = 10 + n as u64;
        h.send(Request::Action {
            id,
            record: None,
            action: Arc::from(action.as_str()),
        });
        let answer = h.wait(
            "a refusal",
            |b| matches!(b, Body::Receipt(Receipt::Mutation { id: i, .. }) if *i == id),
        );
        assert!(
            matches!(
                answer,
                Body::Receipt(Receipt::Mutation { result: Err(_), .. })
            ),
            "{action}: {answer:?}"
        );
    }
}

#[test]
fn this_organs_packages_are_listed_and_inspected_by_their_row() {
    let mut h = Harness::new();
    let body = r#"{"format":"lince.custom_component","composition":{"name":"Day counter","parts":[{"id":"count","size":[200,24],"component":{"kind":"text","text":"Days"}}]}}"#;
    h.send(Request::Action {
        id: 1,
        record: None,
        action: Arc::from(lince_components::organ::create_action("Day counter", body)),
    });
    let made = h.accepted(1).created.expect("the Sand Record");
    let uid = h
        .interner
        .lock()
        .unwrap()
        .uid(made)
        .cloned()
        .expect("an interned uid")
        .to_string();
    let key = h.dir.path().join("organ.key");
    h.runtime.block_on(async {
        let organ = store::organs::local(&h.engine.store.pool)
            .await
            .unwrap()
            .expect("the local Organ");
        h.engine
            .set_organ_signer(
                engine::trust::Signer::load_or_create(&key, &organ.uid, "organ-key").unwrap(),
            )
            .await
            .unwrap();
        let licenses = vec![nucleus::sand_package::License {
            name: "MIT".into(),
            text: "Permission is granted.".into(),
        }];
        let request = nucleus::sand_package::Command::Save {
            record: uid.clone(),
            kind: nucleus::sand_package::Kind::Sand,
            licenses,
            credits: vec!["Ana".into()],
        };
        h.engine
            .act(Action::SandPackage { request }, None)
            .await
            .expect("packaged");
    });
    let field = |row: &crate::bus::Row, name: &str| {
        row.values
            .iter()
            .find(|(f, _)| Some(*f) == fields::id(name))
            .map(|(_, v)| v.clone())
    };
    h.send(Request::Subscribe {
        sub: 5,
        query: Arc::from(r#"{"source":"sand-packages","organ":null,"offset":0}"#),
        demand: crate::bus::everything(),
    });
    let Body::Snapshot(catalogue) = h.wait(
        "the catalogue",
        |b| matches!(b, Body::Snapshot(s) if s.sub == 5),
    ) else {
        unreachable!()
    };
    assert_eq!(catalogue.rows.len(), 1, "{catalogue:?}");
    let row = &catalogue.rows[0];
    assert_eq!(
        field(row, "name"),
        Some(Value::Text(Arc::from("Day counter")))
    );
    assert_eq!(field(row, "kind"), Some(Value::Text(Arc::from("sand"))));
    assert_eq!(field(row, "version"), Some(Value::Int(1)));
    let package = row.record;
    h.send(Request::Subscribe {
        sub: 6,
        query: Arc::from(format!(
            r#"{{"source":"sand-package","package":{package}}}"#
        )),
        demand: crate::bus::everything(),
    });
    let Body::Snapshot(inspected) = h.wait(
        "the package",
        |b| matches!(b, Body::Snapshot(s) if s.sub == 6),
    ) else {
        unreachable!()
    };
    assert_eq!(inspected.rows.len(), 1);
    let text = |name: &str| match field(&inspected.rows[0], name) {
        Some(Value::Text(t)) => t.to_string(),
        other => panic!("{name}: {other:?}"),
    };
    assert!(
        text("licenses").contains("\"MIT\"") && text("licenses").contains("Permission is granted.")
    );
    assert_eq!(text("credits"), r#"["Ana"]"#);
    assert!(text("payload").contains("Day counter"));
    h.send(Request::Action {
        id: 2,
        record: None,
        action: Arc::from(format!(
            r#"{{"action":"sand-package","operation":"receive","package":{package}}}"#
        )),
    });
    assert!(matches!(
        h.wait("a refusal", |b| matches!(
            b,
            Body::Receipt(Receipt::Mutation { id: 2, .. })
        )),
        Body::Receipt(Receipt::Mutation { result: Err(_), .. })
    ));
    h.send(Request::Subscribe {
        sub: 7,
        query: Arc::from(r#"{"source":"sand-package","package":12345}"#),
        demand: crate::bus::everything(),
    });
    h.wait("closed", |b| matches!(b, Body::Closed { sub: 7, .. }));
}

#[test]
fn the_ontologys_linguas_and_concepts_are_answered_and_follow_its_actions() {
    let mut h = Harness::new();
    let field = |row: &crate::bus::Row, name: &str| {
        row.values
            .iter()
            .find(|(f, _)| Some(*f) == fields::id(name))
            .map(|(_, v)| v.clone())
    };
    let create = lince_boards::outbox::Action::CreateLingua {
        name: Arc::from("Cooking"),
        organ: None,
    };
    h.send(Request::Action {
        id: 1,
        record: None,
        action: Arc::from(create.json()),
    });
    h.accepted(1);
    h.send(Request::Subscribe {
        sub: 1,
        query: lince_boards::queries::BoardQuery::Linguas.to_query(),
        demand: crate::bus::everything(),
    });
    let Body::Snapshot(linguas) = h.wait(
        "the Linguas",
        |b| matches!(b, Body::Snapshot(s) if s.sub == 1),
    ) else {
        unreachable!()
    };
    let cooking = linguas
        .rows
        .iter()
        .find(|r| field(r, "name") == Some(Value::Text(Arc::from("Cooking"))))
        .expect("the new Lingua")
        .clone();
    assert_eq!(field(&cooking, "concept_count"), Some(Value::Int(0)));
    assert_eq!(field(&cooking, "permanent"), Some(Value::Bool(false)));
    assert!(field(&cooking, "visibility").is_some() && field(&cooking, "organ_count").is_some());
    h.send(Request::Subscribe {
        sub: 2,
        query: lince_boards::queries::BoardQuery::Concepts.to_query(),
        demand: crate::bus::everything(),
    });
    h.wait(
        "the concepts",
        |b| matches!(b, Body::Snapshot(s) if s.sub == 2),
    );
    let concept = lince_boards::outbox::Action::CreateConcept {
        lingua: cooking.record,
        name: Arc::from("braise"),
    };
    h.send(Request::Action {
        id: 2,
        record: None,
        action: Arc::from(concept.json()),
    });
    h.accepted(2);
    let deadline = Instant::now() + Duration::from_secs(20);
    let braise = loop {
        while let Ok(env) = h.rx.pop() {
            h.arrived.push(env.body);
        }
        let found = h.arrived.iter().find_map(|b| match b {
            Body::Snapshot(s) if s.sub == 2 => s
                .rows
                .iter()
                .find(|r| field(r, "name") == Some(Value::Text(Arc::from("braise"))))
                .cloned(),
            Body::Delta(d) if d.sub == 2 => d.list.iter().find_map(|op| match op {
                crate::bus::ListOp::Insert { row: Some(r), .. }
                    if field(&**r, "name") == Some(Value::Text(Arc::from("braise"))) =>
                {
                    Some((**r).clone())
                }
                _ => None,
            }),
            _ => None,
        });
        if let Some(row) = found {
            break row;
        }
        assert!(
            Instant::now() < deadline,
            "no row for the new concept: {:?}",
            h.arrived
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(
        field(&braise, "linguas"),
        Some(Value::Ids(Arc::from([cooking.record])))
    );
}

#[test]
fn records_made_by_a_kanbans_plus_reach_the_columns_already_open() {
    let mut h = Harness::new();
    let column = |quantity: i64| {
        let mut q: serde_json::Value =
            serde_json::from_str(&crate::component_settings::kanban_query()).unwrap();
        q["where"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({ "quantity_eq": quantity.to_string() }));
        Arc::<str>::from(q.to_string())
    };
    h.send(Request::Subscribe {
        sub: 1,
        query: crate::component_settings::kanban_query(),
        demand: crate::bus::everything(),
    });
    h.send(Request::Subscribe {
        sub: 2,
        query: column(-2),
        demand: crate::bus::everything(),
    });
    h.send(Request::Subscribe {
        sub: 3,
        query: column(-3),
        demand: crate::bus::everything(),
    });
    for sub in 1..=3 {
        if let Body::Snapshot(s) = h.wait(
            "a column's first answer",
            |b| matches!(b, Body::Snapshot(s) if s.sub == sub),
        ) {
            h.link.acks.set(sub, s.rev);
        }
    }
    let create = |id: u64, quantity: i64, concept: &str| Request::Create {
        id,
        values: vec![
            (fields::QUANTITY, Value::Int(quantity)),
            (fields::CONCEPT, Value::Text(Arc::from(concept))),
            (fields::CONCEPT, Value::Text(Arc::from("task"))),
        ],
    };
    h.send(create(11, -3, "wip"));
    h.send(create(12, -3, "wip"));
    h.send(create(13, -2, "next"));
    for id in 11..=13 {
        h.accepted(id);
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut totals = [0u32; 4];
    loop {
        while let Ok(env) = h.rx.pop() {
            h.arrived.push(env.body);
        }
        for body in std::mem::take(&mut h.arrived) {
            match &body {
                Body::Snapshot(s) if (1..=3).contains(&s.sub) => totals[s.sub as usize] = s.total,
                Body::Delta(d) if (1..=3).contains(&d.sub) => totals[d.sub as usize] = d.total,
                _ => {}
            }
            match &body {
                Body::Delta(d) => h.link.acks.set(d.sub, d.rev),
                Body::Snapshot(s) => h.link.acks.set(s.sub, s.rev),
                _ => {}
            }
        }
        if totals[1..] == [3, 1, 2] {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the board, Next and WIP hold {:?}, not [3, 1, 2]",
            &totals[1..]
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn files_are_saved_whole_only_over_the_bytes_they_were_opened_with() {
    let mut h = Harness::new();
    let files = h.dir.path().join("data/files");
    let save = |h: &mut Harness, id: u64, target: &str, bytes: &[u8], expect: Option<u64>| {
        h.send(Request::SaveFile {
            id,
            target: Arc::from(target),
            bytes: Arc::from(bytes),
            expect,
        });
        match h.wait(
            "a save's answer",
            |b| matches!(b, Body::Receipt(Receipt::Saved { id: i, .. }) if *i == id),
        ) {
            Body::Receipt(Receipt::Saved { outcome, .. }) => outcome,
            other => panic!("{other:?}"),
        }
    };
    use crate::bus::{SaveOutcome, file_stamp};
    assert_eq!(
        save(&mut h, 1, "files/notes.md", b"one", None),
        SaveOutcome::Accepted {
            hash: file_stamp(b"one")
        }
    );
    assert!(
        matches!(
            save(&mut h, 2, "files/notes.md", b"again", None),
            SaveOutcome::Changed(_)
        ),
        "created only once"
    );
    assert!(matches!(
        save(
            &mut h,
            3,
            "files/notes.md",
            b"two",
            Some(file_stamp(b"stale"))
        ),
        SaveOutcome::Changed(_)
    ));
    assert_eq!(
        save(
            &mut h,
            4,
            "files/notes.md",
            b"two",
            Some(file_stamp(b"one"))
        ),
        SaveOutcome::Accepted {
            hash: file_stamp(b"two")
        }
    );
    assert!(matches!(
        save(&mut h, 5, "files/../escape", b"x", None),
        SaveOutcome::Refused(_)
    ));
    assert!(matches!(
        save(&mut h, 6, "/etc/hostname", b"x", None),
        SaveOutcome::Refused(_)
    ));
    assert_eq!(std::fs::read(files.join("notes.md")).unwrap(), b"two");
    assert!(!h.dir.path().join("data/escape").exists());
    std::fs::write(files.join("draft.md"), b"draft written elsewhere").unwrap();
    h.send(Request::Fetch {
        id: 7,
        source: Arc::from("files/draft.md"),
        max_bytes: 64 << 20,
    });
    let opened = match h.wait("the bytes", |b| matches!(b, Body::Fetched { id: 7, .. })) {
        Body::Fetched {
            result: Ok(bytes), ..
        } => bytes,
        other => panic!("{other:?}"),
    };
    let mut edited = opened.to_vec();
    edited.extend_from_slice(b", then edited");
    assert_eq!(
        save(
            &mut h,
            8,
            "files/draft.md",
            &edited,
            Some(file_stamp(&opened))
        ),
        SaveOutcome::Accepted {
            hash: file_stamp(&edited)
        }
    );
    assert_eq!(
        save(
            &mut h,
            9,
            "files/draft.md",
            b"from the old text",
            Some(file_stamp(&opened))
        ),
        SaveOutcome::Changed(Arc::from("The file changed on disk since it was opened"))
    );
    assert_eq!(std::fs::read(files.join("draft.md")).unwrap(), edited);
}

#[test]
fn fetches_answer_with_the_bytes_within_the_limit_and_inside_lince_files() {
    let mut h = Harness::new();
    let data = h.dir.path().join("data");
    std::fs::create_dir_all(data.join("files")).unwrap();
    std::fs::write(data.join("files/photo.png"), b"\x89PNG....").unwrap();
    if utils::config::set_lince_data_dir_override(data.clone()).is_err()
        && utils::config::lince_data_dir().as_deref() != Some(data.as_path())
    {
        eprintln!("skipped: another test set Lince's data directory");
        return;
    }
    h.send(Request::Fetch {
        id: 1,
        source: Arc::from("files/photo.png"),
        max_bytes: 64 << 20,
    });
    match h.wait("the bytes", |b| matches!(b, Body::Fetched { id: 1, .. })) {
        Body::Fetched {
            result: Ok(bytes), ..
        } => assert_eq!(&*bytes, b"\x89PNG...."),
        other => panic!("{other:?}"),
    }
    h.send(Request::Fetch {
        id: 2,
        source: Arc::from("files/photo.png"),
        max_bytes: 4,
    });
    assert!(
        matches!(
            h.wait("a refusal", |b| matches!(b, Body::Fetched { id: 2, .. })),
            Body::Fetched { result: Err(_), .. }
        ),
        "over the limit"
    );
    h.send(Request::Fetch {
        id: 3,
        source: Arc::from("files/../cell.sqlite"),
        max_bytes: 64 << 20,
    });
    assert!(
        matches!(
            h.wait("a refusal", |b| matches!(b, Body::Fetched { id: 3, .. })),
            Body::Fetched { result: Err(_), .. }
        ),
        "outside the files"
    );
}

#[cfg(feature = "measure")]
#[test]
#[ignore = "a measurement (`--features measure`)"]
fn keystroke_cost_through_document_updates() {
    let mut h = Harness::new();
    let body: String = (0..2_000)
        .map(|i| format!("Line {i:05} of a long body that is typed into.....\n"))
        .collect();
    assert!(body.len() >= 100_000);
    let (uid, id) = h.record("Long", &body);
    let middle = (body.len() / 2) as u32;
    h.type_text(id, fields::BODY, &[(1, middle, 0, "x")]);
    h.synced(id, fields::BODY, 1);
    let fine = |h: &mut Harness, seq: u64, synced: bool| loop {
        while let Ok(env) = h.rx.pop() {
            h.arrived.push(env.body);
        }
        let hit = h.arrived.iter().position(|b| match b {
            Body::Receipt(Receipt::Journaled {
                field: fields::BODY,
                through,
                ..
            }) => !synced && *through == seq,
            Body::Receipt(Receipt::Synced {
                field: fields::BODY,
                through,
                ..
            }) => synced && *through == seq,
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
        format!(
            "p50 {:.2} ms, p95 {:.2} ms, max {:.2} ms",
            at(0.5),
            at(0.95),
            at(1.0)
        )
    };
    eprintln!("keystroke to journaled: {}", summary(journaled));
    eprintln!("keystroke to applied:   {}", summary(applied));
    let s = &h.link.stats;
    let load = |a: &std::sync::atomic::AtomicU64| a.load(std::sync::atomic::Ordering::Relaxed);
    eprintln!(
        "updates sent {}, operations {}, documents joined {}",
        load(&s.text_updates),
        load(&s.text_ops),
        load(&s.docs_joined)
    );
    assert_eq!(h.texts(&uid).1.len(), body.len() + 1 + keystrokes as usize);
}
