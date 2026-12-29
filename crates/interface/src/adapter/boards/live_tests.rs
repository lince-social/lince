use std::sync::Arc;

use engine::Engine;
use engine::actions::Action;
use lince_boards::queries::Inspect;
use serde_json::{Value as J, json};

use super::{calls, ontology, threads};

struct Cell {
    runtime: tokio::runtime::Runtime,
    engine: Arc<Engine>,
    _dir: tempfile::TempDir,
}

impl Cell {
    fn new() -> Cell {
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
            Arc::new(engine)
        });
        Cell {
            runtime,
            engine,
            _dir: dir,
        }
    }

    fn act(&self, action: Action) -> engine::actions::ActionOutcome {
        self.runtime
            .block_on(self.engine.act(action, None))
            .unwrap()
    }

    fn record(&self, head: &str, slug: Option<&str>, kind: nucleus::RecordKind) -> String {
        self.act(Action::CreateRecord {
            slug: slug.map(str::to_string),
            kind,
            head: head.into(),
            body: String::new(),
            quantity: 1.0,
        })
        .created
        .unwrap()
    }

    fn block<F: std::future::Future>(&self, f: F) -> F::Output {
        self.runtime.block_on(f)
    }
}

fn find<'a>(rows: &'a [J], key: &str, value: &str) -> &'a J {
    rows.iter()
        .find(|r| r[key] == value)
        .unwrap_or_else(|| panic!("no row with {key} = {value}: {rows:?}"))
}

#[test]
fn fiote_thread_metadata_survives_working_and_checked_quantities() {
    let c = Cell::new();
    let record = c.record("Plan", None, nucleus::RecordKind::Plain);
    let thread = c
        .act(Action::CreateThread {
            target: record.clone(),
            head: "Questions".into(),
        })
        .created
        .unwrap();
    for value in [-1., 0., 1.] {
        c.act(Action::SetQuantity {
            target: thread.clone(),
            value,
        });
        let listed = c.block(threads::threads(&c.engine, &record)).unwrap();
        assert_eq!(listed.len(), usize::from(value > 0.));
        let shown = c.block(threads::thread(&c.engine, &thread)).unwrap();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0]["head"], "Questions");
        assert_eq!(shown[0]["uid"], thread);
        assert!(shown[0].get("privacy").is_some());
    }
    assert!(c.block(threads::thread(&c.engine, &record)).unwrap().is_empty());
}

#[test]
fn a_threads_messages_carry_their_parts_links_plan_and_tool_call() {
    let c = Cell::new();
    let record = c.record("Plan", None, nucleus::RecordKind::Plain);
    let ana = c.record("Ana Lima", Some("ana"), nucleus::RecordKind::Plain);
    let thread = c
        .act(Action::CreateThread {
            target: record.clone(),
            head: "Questions".into(),
        })
        .created
        .unwrap();
    let transcript = c
        .act(Action::CreateThread {
            target: record.clone(),
            head: "Tool output".into(),
        })
        .created
        .unwrap();
    let body = threads::post_body("Hi @ana", &[(3, 7, 99)], |r| (r == 99).then(|| ana.clone()));
    let parts = threads::message_parts(vec![
        json!({ "kind": "text", "text": "Notes" }),
        json!({ "kind": "reference", "name": "Ana", "uri": format!("record:{ana}") }),
        json!({ "kind": "steps", "steps": [{ "content": "Draft", "status": "pending", "priority": "medium" }] }),
        json!({ "kind": "attachment", "name": "a.txt", "mime_type": "text/plain", "data": "aGVsbG8=" }),
    ])
    .unwrap();
    let message = c
        .act(Action::CreateMessage {
            thread: thread.clone(),
            body,
            content: parts,
            author: None,
            state: nucleus::MessageState::Finished,
            parent: None,
            references: Vec::new(),
        })
        .created
        .unwrap();
    let pool = &c.engine.store.pool;
    c.block(store::records::set_extension(pool, &message, "lince.tool-call", &json!({ "id": "t1", "thread": transcript, "status": "done", "has_diff": true, "preview": "1 file" }))).unwrap();
    c.block(store::records::set_extension(pool, &message, "lince.message-progress", &json!({ "source": "agent", "state": "working", "steps": [{ "content": "Read", "status": "completed", "priority": "high" }], "history": [] }))).unwrap();

    let listed = c.block(threads::threads(&c.engine, &record)).unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(
        find(&listed, "head", "Questions")["privacy"],
        J::Null,
        "not a private conversation"
    );
    let rows = c.block(threads::messages(&c.engine, &thread)).unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row["body"], format!("Hi [@ana](record:{ana})"));
    assert_eq!(row["message_state"], "finished");
    assert!(
        row["author_name"].as_str().is_some_and(|n| !n.is_empty()),
        "the local Organ's name: {row}"
    );
    assert_eq!(
        row["mentions"],
        json!([ana, ana]),
        "the body's link, then the reference part's"
    );
    let stored: J = serde_json::from_str(row["parts"].as_str().unwrap()).unwrap();
    assert_eq!(stored.as_array().unwrap().len(), 4);
    assert_eq!(stored[3]["bytes"], 5, "an attachment is stored by its size");
    assert_eq!(
        lince_boards::threads::parts::parse_stored(row["parts"].as_str().unwrap()).map(|p| p.len()),
        Some(4),
        "the board reads them"
    );
    let plan: J = serde_json::from_str(row["plan"].as_str().unwrap()).unwrap();
    assert_eq!(plan["state"], "working");
    let tool: J = serde_json::from_str(row["tool"].as_str().unwrap()).unwrap();
    assert_eq!(
        (tool["status"].as_str(), tool["has_diff"].as_bool()),
        (Some("done"), Some(true))
    );
    assert_eq!(row["transcript"], json!([transcript]));

    assert_eq!(
        &*c.block(threads::attachment_bytes(
            &c.engine,
            message.clone(),
            3,
            1024
        ))
        .unwrap(),
        b"hello"
    );
    assert!(
        c.block(threads::attachment_bytes(&c.engine, message.clone(), 3, 2))
            .is_err(),
        "more than asked for"
    );
    assert!(
        c.block(threads::attachment_bytes(
            &c.engine,
            message.clone(),
            0,
            1024
        ))
        .is_err(),
        "a text part is not an attachment"
    );

    let changed = lince_boards::threads::parts::with_step_state(
        row["parts"].as_str().unwrap(),
        2,
        0,
        lince_boards::threads::parts::StepState::Completed,
    )
    .unwrap();
    let fds = threads::content_extension(&changed).unwrap();
    c.act(Action::SetExtension {
        target: message.clone(),
        namespace: "lince.message-content".into(),
        fds,
    });
    let rows = c.block(threads::messages(&c.engine, &thread)).unwrap();
    let stored: J = serde_json::from_str(rows[0]["parts"].as_str().unwrap()).unwrap();
    assert_eq!(stored[2]["steps"][0]["status"], "completed");
}

#[test]
fn the_mention_search_ranks_the_exact_short_name_first() {
    let c = Cell::new();
    c.record("Anabel", Some("anabel"), nucleus::RecordKind::Plain);
    let ana = c.record("Ana Lima", Some("ana"), nucleus::RecordKind::Plain);
    c.record("Banana bread", None, nucleus::RecordKind::Plain);
    let rows = c
        .block(threads::mention_candidates(&c.engine, "ANA"))
        .unwrap();
    assert_eq!(rows[0]["uid"], ana);
    assert_eq!(rows[1]["slug"], "anabel");
    assert!(
        rows.iter().any(|r| r["head"] == "Banana bread"),
        "a title match"
    );
}

#[test]
fn a_date_written_to_a_timestamp_keeps_its_time_and_offset() {
    use engine::record_change::{Mutation, Request, WorkField};
    let c = Cell::new();
    let record = c.record("Trip", None, nucleus::RecordKind::Plain);
    let work = |value: &str| Action::ChangeRecord {
        request: Request {
            id: nucleus::new_uid("op"),
            record_uid: record.clone(),
            mutation: Mutation::Work {
                field: WorkField::Start,
                value: J::String(value.into()),
            },
        },
    };
    c.act(work("2026-11-24T10:30:00-03:00"));
    let stored = c
        .block(store::records::get_extension(
            &c.engine.store.pool,
            &record,
            "work",
        ))
        .unwrap()
        .unwrap();
    let written = threads::keep_time(
        stored["start"].as_str(),
        &super::super::rows::date(super::super::rows::days("2026-11-27").unwrap()),
    );
    assert_eq!(written, "2026-11-27T10:30:00-03:00");
    c.act(work(&written));
    let rows = c.block(super::run(&c.engine, json!({ "source": "record", "where": [{ "uid_eq": record }], "fields": ["uid", "start_date"] }))).unwrap();
    assert_eq!(rows[0]["start_date"], "2026-11-27T10:30:00-03:00");
}

#[test]
fn the_call_windows_membership_lists_persons_and_no_calls_yet() {
    let c = Cell::new();
    let record = c.record("Plan", None, nucleus::RecordKind::Plain);
    let thread = c
        .act(Action::CreateThread {
            target: record,
            head: "Talk".into(),
        })
        .created
        .unwrap();
    c.record("Bo Silva", None, nucleus::RecordKind::Person);
    let rows = c.block(calls::membership(&c.engine, &thread)).unwrap();
    let bo = find(&rows, "name", "Bo Silva");
    assert_eq!(
        (bo["kind"].as_str(), bo["personal"].as_bool()),
        (Some("person"), Some(false))
    );
    assert!(
        calls::person_of(bo["uid"].as_str().unwrap()).is_some_and(|(root, _)| root == thread),
        "the row names the group's root"
    );
    assert!(
        c.block(calls::calls(&c.engine, &thread))
            .unwrap()
            .is_empty(),
        "no network, no finished call"
    );
}

#[test]
fn the_ontologys_terms_definitions_writes_and_publications() {
    use nucleus::vocabulary::Command as V;
    let c = Cell::new();
    let pool = &c.engine.store.pool;
    let organ = c
        .block(store::cells::local(pool))
        .unwrap()
        .unwrap()
        .organ_uid;
    let vocabulary = c
        .act(Action::Vocabulary {
            request: V::CreateVocabulary {
                name: "Cooking".into(),
                organ,
            },
        })
        .created
        .unwrap();
    let meaning = |name: &str| V::CreateConcept {
        vocabulary: vocabulary.clone(),
        name: name.into(),
        language: "en".into(),
        definition: format!("To {name}."),
        derived_from: None,
    };
    let braise = c
        .act(Action::Vocabulary {
            request: meaning("braise"),
        })
        .created
        .unwrap();
    let stew = c
        .act(Action::Vocabulary {
            request: meaning("stew"),
        })
        .created
        .unwrap();
    let terms = c.block(ontology::terms(&c.engine, &braise)).unwrap();
    let term = find(&terms, "name", "braise")["uid"]
        .as_str()
        .unwrap()
        .to_string();
    for (uid, field, value) in [
        (term.as_str(), "name", json!("braising")),
        (stew.as_str(), "parents", json!([braise])),
    ] {
        for action in c
            .block(ontology::write(&c.engine, uid, field, &value))
            .expect("the ontology's row")
            .unwrap()
        {
            c.act(action);
        }
    }
    assert!(
        c.block(ontology::terms(&c.engine, &braise))
            .unwrap()
            .iter()
            .any(|t| t["name"] == "braising")
    );
    let concepts = c.block(super::all_concepts(&c.engine)).unwrap();
    assert_eq!(find(&concepts, "uid", &stew)["parents"], json!([braise]));
    assert!(
        c.block(ontology::write(&c.engine, "r_x", "name", &json!("x")))
            .is_none(),
        "a Record is not the ontology's"
    );
    assert_eq!(
        c.block(ontology::definitions(&c.engine, &braise)).unwrap()[0]["definition"],
        "To braise."
    );
    let revision = c
        .block(store::linguas::get(pool, &vocabulary))
        .unwrap()
        .unwrap()
        .revision;
    let publication = c
        .act(Action::Vocabulary {
            request: V::Publish {
                vocabulary: vocabulary.clone(),
                expected_revision: revision,
            },
        })
        .created
        .unwrap();
    let listed = c
        .block(ontology::publications(&c.engine, &vocabulary))
        .unwrap();
    assert_eq!(
        (listed[0]["uid"].as_str(), listed[0]["visibility"].as_str()),
        (Some(publication.as_str()), Some("active"))
    );
    let inspected = c
        .block(ontology::inspect(
            &c.engine,
            &Inspect::Publication { publication: 0 },
            Some(&publication),
        ))
        .unwrap();
    assert_eq!(find(&inspected, "kind", "publication")["name"], "Cooking");
    assert_eq!(
        inspected.iter().filter(|r| r["kind"] == "meaning").count(),
        2
    );
    let export = c
        .block(ontology::inspect(
            &c.engine,
            &Inspect::Export { lingua: 0 },
            Some(&vocabulary),
        ))
        .unwrap();
    let package = export[0]["body"].as_str().unwrap().to_string();
    let preview = c
        .block(ontology::inspect(
            &c.engine,
            &Inspect::Translations {
                package: package.into(),
            },
            None,
        ))
        .unwrap();
    assert_eq!(find(&preview, "kind", "translations")["concept_count"], 2);
    c.act(Action::Vocabulary {
        request: V::Withdraw { publication },
    });
    assert_eq!(
        c.block(ontology::publications(&c.engine, &vocabulary))
            .unwrap()[0]["visibility"],
        "withdrawn"
    );
    assert_eq!(
        c.block(ontology::inspect(
            &c.engine,
            &Inspect::Meaning { concept: 0 },
            Some(&braise)
        ))
        .unwrap()[0]["kind"],
        "origin"
    );
    assert_eq!(
        c.block(ontology::inspect(&c.engine, &Inspect::Terminology, None))
            .unwrap()[0]["kind"],
        "context"
    );
    assert_eq!(
        c.block(ontology::inspect(
            &c.engine,
            &Inspect::Feature {
                feature: "thread".into()
            },
            None
        ))
        .unwrap()[0]["name"],
        "thread"
    );
    let review = c
        .block(ontology::inspect(
            &c.engine,
            &Inspect::FeaturePreview {
                feature: "thread".into(),
                concept: 0,
                enabled: true,
                write: false,
            },
            Some(&braise),
        ))
        .unwrap();
    assert_eq!(review[0]["kind"], "preview");
}

#[test]
fn history_head_search_and_the_knowledge_sources() {
    let c = Cell::new();
    let notes = c.record("Kitchen notes", None, nucleus::RecordKind::Plain);
    let history = c.block(ontology::history(&c.engine, &notes)).unwrap();
    assert_eq!(history[0]["head"], "Kitchen notes");
    assert_eq!(history[0]["amount"], "1");
    assert_eq!(
        c.block(ontology::head_search(&c.engine, "KITCHEN"))
            .unwrap()[0]["uid"],
        notes
    );
    let sources = c.block(ontology::knowledge_sources(&c.engine)).unwrap();
    assert_eq!(
        find(&sources, "name", "Example knowledge collection")["preferred"],
        true
    );
    let found = c
        .block(ontology::knowledge_search(
            &c.engine,
            "reading",
            &[Arc::from("Example knowledge collection")],
        ))
        .unwrap();
    assert_eq!(find(&found, "kind", "source")["permanent"], true);
    let result = find(&found, "kind", "result");
    assert_eq!(
        (result["source"].as_str(), result["concept_id"].as_str()),
        (Some("test"), Some("reading"))
    );
    let item = c
        .block(ontology::knowledge_item(&c.engine, "test", "reading"))
        .unwrap();
    assert_eq!(find(&item, "kind", "item")["name"], "Temperature reading");
    assert!(item.iter().any(|r| r["kind"] == "claim"));
}
