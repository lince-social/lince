//! Life's castles against a Cell in a directory of the test's own (never the owner's data): the
//! Karma rules saved, paused and deleted with the live query following; a Time Castle's schedule
//! following a Record's dates; a Simulation run on a copy of the Cell's data, and its Stop ending
//! the work; a reading that follows the data. Each test prints what it measured.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use engine::{Engine, actions::Action};
use lince_life::actions::LifeAction;
use lince_life::queries::LifeQuery;
use lince_life::runs::{LifeRun, Proposal, Reading, SimReport, SimRequest, SimStop, SimValue};

use super::super::rows::Interner;
use super::super::{AdapterLink, RingOut};
use crate::bus::{Body, Envelope, ListOp, Receipt, Reply, Request, Row, Value};
use crate::fields;

/// The backend's fixture that lets a test Cell run Karma (an Organ, its roster and keys).
#[allow(
    dead_code,
    unreachable_pub,
    reason = "this test uses the fixture's `authorize` only"
)]
mod karma {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../engine/tests/support/karma.rs"
    ));
}

struct Cell {
    runtime: tokio::runtime::Runtime,
    engine: Arc<Engine>,
    link: AdapterLink,
    interner: Arc<Mutex<Interner>>,
    rx: rtrb::Consumer<Envelope>,
    arrived: Vec<Body>,
    /// Each subscription's rows, from its snapshots and deltas.
    tables: HashMap<u32, Vec<Row>>,
    next: u64,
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
            let engine = Arc::new(engine);
            engine
                .open_edit_journal(&dir.path().join("edits"))
                .await
                .unwrap();
            karma::authorize(&engine).await;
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
        let link = super::super::start(
            runtime.handle(),
            cell,
            Box::new(RingOut::new(tx, Box::new(|| {}))),
            Arc::clone(&interner),
        );
        Cell {
            runtime,
            engine,
            link,
            interner,
            rx,
            arrived: Vec::new(),
            tables: HashMap::new(),
            next: 100,
            _dir: dir,
        }
    }

    /// A Record of the Cell, with Content's id for it.
    fn record(&self, head: &str, slug: &str, quantity: f64) -> u64 {
        let action = Action::CreateRecord {
            slug: Some(slug.into()),
            kind: nucleus::RecordKind::Plain,
            head: head.into(),
            body: String::new(),
            quantity,
        };
        let uid = self
            .runtime
            .block_on(self.engine.act(action, None))
            .unwrap()
            .created
            .unwrap();
        self.interner.lock().unwrap().id(&uid)
    }

    fn send(&self, req: Request) {
        self.link.requests.send(req).unwrap();
    }

    fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    /// A subscription's rows follow its snapshots and deltas.
    fn apply(&mut self, body: &Body) {
        match body {
            Body::Snapshot(s) => {
                self.tables.insert(s.sub, s.rows.to_vec());
                self.link.acks.set(s.sub, s.rev);
            }
            Body::Delta(d) => {
                let t = self.tables.entry(d.sub).or_default();
                for op in &d.list {
                    match op {
                        ListOp::Insert {
                            at, row: Some(row), ..
                        } => t.insert((*at as usize).min(t.len()), (**row).clone()),
                        ListOp::Remove { at } if (*at as usize) < t.len() => {
                            t.remove(*at as usize);
                        }
                        _ => {}
                    }
                }
                for p in &d.patches {
                    for row in t.iter_mut().filter(|r| r.record == p.record) {
                        match row.values.iter_mut().find(|(f, _)| *f == p.field) {
                            Some(v) => v.1 = p.value.clone(),
                            None => row.values.push((p.field, p.value.clone())),
                        }
                    }
                }
                self.link.acks.set(d.sub, d.rev);
            }
            _ => {}
        }
    }

    fn pump(&mut self) {
        while let Ok(env) = self.rx.pop() {
            self.apply(&env.body);
            self.arrived.push(env.body);
        }
    }

    /// The first message that matches, waiting up to 60 s; the others stay for later waits.
    fn wait(&mut self, what: &str, want: impl Fn(&Body) -> bool) -> Body {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            self.pump();
            if let Some(i) = self.arrived.iter().position(&want) {
                return self.arrived.remove(i);
            }
            assert!(
                Instant::now() < deadline,
                "no {what}; arrived: {:?}",
                self.arrived
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Waits until subscription `sub`'s rows satisfy `want`, and gives them.
    fn rows(&mut self, sub: u32, what: &str, want: impl Fn(&[Row]) -> bool) -> Vec<Row> {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            self.pump();
            if let Some(t) = self.tables.get(&sub)
                && want(t)
            {
                return t.clone();
            }
            assert!(
                Instant::now() < deadline,
                "no {what}; rows: {:?}",
                self.tables.get(&sub)
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Sends a Life action on `record` and waits for its acceptance.
    fn act(&mut self, record: Option<u64>, action: &LifeAction) -> Duration {
        let id = self.id();
        let t0 = Instant::now();
        self.send(Request::Action {
            id,
            record,
            action: Arc::from(action.json()),
        });
        match self.wait(
            "the action's receipt",
            |b| matches!(b, Body::Receipt(Receipt::Mutation { id: i, .. }) if *i == id),
        ) {
            Body::Receipt(Receipt::Mutation { result: Ok(_), .. }) => t0.elapsed(),
            other => panic!("{action:?} was refused: {other:?}"),
        }
    }

    /// The tasks alive on the Cell's runtime: a run's work adds to them and its end takes them away.
    fn tasks(&self) -> usize {
        self.runtime.metrics().num_alive_tasks()
    }

    /// Waits until the runtime's alive tasks satisfy `want` (up to 60 s): the events of a run's
    /// work beginning and ending, with no wait of a fixed time.
    fn tasks_until(&self, what: &str, want: impl Fn(usize) -> bool) -> usize {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let n = self.tasks();
            if want(n) {
                return n;
            }
            assert!(Instant::now() < deadline, "{what}: {n} tasks alive");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// A request the adapter refuses at once and its answer: whatever was queued before it has
    /// been through the adapter's loop.
    fn round_trip(&mut self) {
        let id = self.id();
        self.send(Request::Run {
            id,
            record: None,
            spec: Arc::from("{\"nobody\":\"reads this\"}"),
        });
        self.wait("the round trip's refusal", |b| matches!(b, Body::Receipt(Receipt::Mutation { id: i, result: Err(_) } | Receipt::Done { id: i, result: Err(_) }) if *i == id));
    }

    /// Writes a field as a Record view does.
    fn write(&mut self, record: u64, field: u32, value: Value) {
        let id = self.id();
        self.send(Request::Mutate {
            id,
            record,
            field,
            value,
            base_rev: 0,
        });
        match self.wait(
            "the write's receipt",
            |b| matches!(b, Body::Receipt(Receipt::Mutation { id: i, .. }) if *i == id),
        ) {
            Body::Receipt(Receipt::Mutation { result: Ok(_), .. }) => {}
            other => panic!("the write was refused: {other:?}"),
        }
    }
}

fn text(row: &Row, field: &str) -> String {
    let f = fields::id(field).unwrap_or_else(|| panic!("{field} is in the catalogue"));
    row.values
        .iter()
        .find(|(id, _)| *id == f)
        .map(|(_, v)| v.display().to_string())
        .unwrap_or_default()
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

#[test]
fn karma_rules_are_saved_paused_and_deleted_and_the_live_query_follows() {
    let mut c = Cell::new();
    c.record("Savings", "savings", 0.0);
    c.record("Balance", "balance", 10.0);
    let t0 = Instant::now();
    c.send(Request::Subscribe {
        sub: 1,
        query: LifeQuery::KarmaRules.to_query(),
        demand: crate::bus::everything(),
    });
    c.rows(1, "the rules' first answer", |t| t.is_empty());
    let first = t0.elapsed();
    let save = LifeAction::SaveRule {
        revision: None,
        name: "Pay".into(),
        slug: "pay".into(),
        condition: "@balance".into(),
        threshold: ">0".into(),
        consequence: "@savings".into(),
        links: Default::default(),
    };
    let saved = c.act(None, &save);
    let t1 = Instant::now();
    let rows = c.rows(1, "the saved rule", |t| t.len() == 1);
    let shown = t1.elapsed();
    let rule = &rows[0];
    assert_eq!(
        (
            text(rule, "name"),
            text(rule, "slug"),
            text(rule, "rule_state")
        ),
        ("Pay".to_string(), "pay".to_string(), "active".to_string())
    );
    assert_eq!(
        (
            text(rule, "karma_condition"),
            text(rule, "karma_threshold"),
            text(rule, "karma_consequence")
        ),
        (
            "@balance".to_string(),
            ">0".to_string(),
            "@savings".to_string()
        )
    );
    let revision: i64 = text(rule, "revision").parse().expect("a revision");
    let paused = c.act(
        Some(rule.record),
        &LifeAction::PauseRule {
            revision,
            paused: true,
        },
    );
    let rows = c.rows(1, "the paused rule", |t| {
        t.first().is_some_and(|r| text(r, "rule_state") == "paused")
    });
    let deleted = c.act(Some(rows[0].record), &LifeAction::DeleteRule);
    c.rows(1, "the rule gone", |t| t.is_empty());
    println!(
        "Karma on a Cell: rules' first answer {:.1} ms; a save accepted in {:.1} ms and shown {:.1} ms later; a pause {:.1} ms; a deletion {:.1} ms",
        ms(first),
        ms(saved),
        ms(shown),
        ms(paused),
        ms(deleted)
    );
}

#[test]
fn a_time_castles_schedule_follows_a_records_dates() {
    let mut c = Cell::new();
    let review = c.record("Review", "review", -1.0);
    let now = chrono::Utc::now();
    let at = |minutes: i64| {
        (now + chrono::Duration::minutes(minutes))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    };
    c.write(review, fields::START_DATE, Value::Text(Arc::from(at(20))));
    c.write(review, fields::DUE_DATE, Value::Text(Arc::from(at(30))));
    let (from, until) = (
        now.timestamp_millis() - 3_600_000,
        now.timestamp_millis() + 7_200_000,
    );
    let query = LifeQuery::Schedule {
        from_ms: from,
        until_ms: until,
        zone: "UTC".into(),
        order: "".into(),
        source: "".into(),
    };
    let t0 = Instant::now();
    c.send(Request::Subscribe {
        sub: 2,
        query: query.to_query(),
        demand: crate::bus::everything(),
    });
    let rows = c.rows(2, "the schedule's entry", |t| {
        t.iter().any(|r| text(r, "head") == "Review")
    });
    let answered = t0.elapsed();
    let entry = rows
        .iter()
        .find(|r| text(r, "head") == "Review")
        .expect("Review's entry");
    let (start, end): (i64, i64) = (
        text(entry, "from_ms").parse().expect("a start"),
        text(entry, "until_ms").parse().expect("an end"),
    );
    assert!(
        (start - (now.timestamp_millis() + 20 * 60_000)).abs() < 2_000 && end > start,
        "TC17: {start}–{end}"
    );
    assert_eq!(text(entry, "schedule_category"), "timed");
    assert!(
        rows.iter().any(|r| text(r, "origin") == "status"),
        "TC27: the forecast's status is a row"
    );
    let t1 = Instant::now();
    c.write(review, fields::QUANTITY, Value::Int(0));
    c.rows(2, "the schedule without Review", |t| {
        !t.iter().any(|r| text(r, "head") == "Review")
    });
    println!(
        "The schedule on a Cell: first answer {:.1} ms ({} rows); a completion gone from it {:.1} ms after the write",
        ms(answered),
        rows.len(),
        ms(t1.elapsed())
    );
}

/// The tutorial's rule (K138) and one input: the note set to −2 at once.
fn practice(span_ms: u64, evaluations: u64, wall_ms: Option<u64>) -> SimRequest {
    SimRequest {
        proposals: vec![Proposal { rule: None, revision: None, name: "Meet a practice Need".into(), slug: "practice-rule".into(), condition: "@instinct-note".into(), threshold: "<0".into(), consequence: "@instinct-note = 0".into() }],
        span_ms,
        evaluations,
        wall_ms,
        records: Vec::new(),
        inputs: r#"[{"kind":"quantity","after_ms":0,"record":"instinct-note","value":{"scale":0,"value":"-2"}}]"#.into(),
        saved_checks: None,
        copied: None,
    }
}

fn report(reply: &Reply) -> &SimReport {
    reply
        .get::<SimReport>()
        .expect("a Simulation's reply is its report")
}

#[test]
fn a_simulation_runs_on_a_copy_and_stop_ends_its_work() {
    let mut c = Cell::new();
    let note = c.record("Practice note", "instinct-note", 0.0);
    let tasks = c.tasks();
    let t0 = Instant::now();
    c.send(Request::Run {
        id: 20,
        record: None,
        spec: Arc::from(LifeRun::Simulate(practice(60_000, 100, None)).spec()),
    });
    let done = c.wait("the report", |b| {
        matches!(b, Body::Receipt(Receipt::Done { id: 20, .. }))
    });
    let ran = t0.elapsed();
    let Body::Receipt(Receipt::Done {
        result: Ok(Some(reply)),
        ..
    }) = done
    else {
        panic!("{done:?}")
    };
    let r = report(&reply);
    assert_eq!(r.stop, SimStop::End, "{r:?}");
    assert_eq!(
        r.values,
        vec![SimValue::Quantity {
            name: "Practice note".into(),
            value: Some("0".into())
        }]
    );
    assert!(
        r.current && r.failure.is_none() && r.unsupported.is_empty(),
        "{r:?}"
    );
    c.send(Request::Subscribe {
        sub: 3,
        query: LifeQuery::KarmaRules.to_query(),
        demand: crate::bus::everything(),
    });
    c.rows(3, "no rule saved", |t| t.is_empty());
    let uid = c
        .interner
        .lock()
        .unwrap()
        .uid(note)
        .map(|u| u.to_string())
        .expect("the note's uid");
    let stored = c.runtime.block_on(async {
        let query = serde_json::json!({ "source": "record", "where": [{ "uid_eq": uid }], "fields": ["uid", "quantity"], "limit": 1 });
        let protein: protein::Protein = serde_json::from_value(query).expect("a Record query");
        protein::execute(&c.engine.store, &protein).await.expect("the note's row")
    });
    let quantity = stored
        .first()
        .and_then(|r| r.get("quantity"))
        .map(|q| q.as_str().map_or_else(|| q.to_string(), str::to_string))
        .expect("its quantity");
    assert_eq!(
        quantity.parse::<f64>().ok(),
        Some(0.0),
        "K88: the run uses copied data"
    );
    c.send(Request::Run {
        id: 21,
        record: None,
        spec: Arc::from(
            LifeRun::Simulate(SimRequest {
                proposals: Vec::new(),
                ..practice(60_000, 100, None)
            })
            .spec(),
        ),
    });
    match c.wait("the refusal", |b| {
        matches!(
            b,
            Body::Receipt(Receipt::Mutation { id: 21, .. } | Receipt::Done { id: 21, .. })
        )
    }) {
        Body::Receipt(
            Receipt::Mutation {
                result: Err(why), ..
            }
            | Receipt::Done {
                result: Err(why), ..
            },
        ) => assert!(why.contains("Use 1–32 proposed Rules"), "{why}"),
        other => panic!("{other:?}"),
    }
    c.tasks_until("the earlier runs' work gone", |n| n <= tasks);
    let feedback = SimRequest {
        proposals: vec![Proposal {
            rule: None,
            revision: None,
            name: "Count".into(),
            slug: "count".into(),
            condition: "@instinct-note".into(),
            threshold: "always".into(),
            consequence: "@instinct-note += 1".into(),
        }],
        ..practice(100 * 31_536_000_000, 10_000_000, None)
    };
    c.send(Request::Run {
        id: 22,
        record: None,
        spec: Arc::from(LifeRun::Simulate(feedback).spec()),
    });
    let running = c.tasks_until("the Simulation's work under way", |n| n > tasks + 1);
    c.pump();
    assert!(
        !c.arrived.iter().any(|b| matches!(
            b,
            Body::Receipt(Receipt::Done { id: 22, .. } | Receipt::Mutation { id: 22, .. })
        )),
        "still running: {:?}",
        c.arrived
    );
    let t1 = Instant::now();
    c.send(Request::Stop { id: 22 });
    c.wait("Stopped", |b| {
        matches!(b, Body::Receipt(Receipt::Stopped { id: 22, .. }))
    });
    let answered = t1.elapsed();
    c.tasks_until("the Simulation's work ended", |n| n <= tasks);
    let ended = t1.elapsed();
    c.round_trip();
    assert!(
        !c.arrived
            .iter()
            .any(|b| matches!(b, Body::Receipt(Receipt::Done { id: 22, .. }))),
        "a stopped run's end is never reported"
    );
    println!(
        "A Simulation on a Cell: the practice run answered in {:.1} ms; Stop answered in {:.2} ms and the work ended {:.1} ms after Stop ({running} tasks while it ran, {tasks} before and after)",
        ms(ran),
        ms(answered),
        ms(ended)
    );
}

#[test]
fn a_reading_follows_the_cells_data_until_it_is_stopped() {
    let mut c = Cell::new();
    let balance = c.record("Balance", "balance", 10.0);
    let value = |b: &Body, id: u64| match b {
        Body::Progress { id: i, progress } if *i == id => progress
            .partial
            .as_ref()
            .and_then(|r| r.get::<Reading>())
            .map(|r| r.value.clone()),
        _ => None,
    };
    let tasks = c.tasks();
    let t0 = Instant::now();
    c.send(Request::Run {
        id: 30,
        record: None,
        spec: Arc::from(
            LifeRun::Reading {
                source: "@balance * 2".into(),
            }
            .spec(),
        ),
    });
    let first = c.wait("the reading", |b| value(b, 30).is_some());
    let answered = t0.elapsed();
    assert_eq!(value(&first, 30), Some(Some("20".into())));
    let t1 = Instant::now();
    c.write(balance, fields::QUANTITY, Value::Int(25));
    let next = c.wait("the new value", |b| value(b, 30).is_some());
    assert_eq!(value(&next, 30), Some(Some("50".into())));
    let followed = t1.elapsed();
    let t2 = Instant::now();
    c.write(balance, fields::QUANTITY, Value::Int(26));
    let again = c.wait("the second new value", |b| value(b, 30).is_some());
    assert_eq!(value(&again, 30), Some(Some("52".into())));
    let held = t2.elapsed();
    c.send(Request::Stop { id: 30 });
    c.wait("Stopped", |b| {
        matches!(b, Body::Receipt(Receipt::Stopped { id: 30, .. }))
    });
    c.tasks_until("the reading's work ended", |n| n <= tasks);
    c.write(balance, fields::QUANTITY, Value::Int(30));
    c.round_trip();
    assert!(
        !c.arrived.iter().any(|b| value(b, 30).is_some()),
        "a stopped reading reads nothing more"
    );
    c.send(Request::Run {
        id: 31,
        record: None,
        spec: Arc::from(
            LifeRun::Reading {
                source: "sum(@nothing-here, 30d)".into(),
            }
            .spec(),
        ),
    });
    match c.wait("the refusal", |b| {
        matches!(b, Body::Receipt(Receipt::Done { id: 31, .. }))
    }) {
        Body::Receipt(Receipt::Done {
            result: Err(why), ..
        }) => assert!(!why.is_empty()),
        other => panic!("{other:?}"),
    }
    println!(
        "A reading on a Cell: first value {:.1} ms; a change followed {:.1} ms after the write; a second change right after it {:.1} ms after its write (three at once, then one a second)",
        ms(answered),
        ms(followed),
        ms(held)
    );
}
