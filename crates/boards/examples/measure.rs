//! Content time per event for the boards (`05ah` step 6), on the stage double: no GPU, Content's
//! time only (its handlers, turns and deferred units; the double's own work is excluded).
//!
//! Notifications: a new notice arriving (its toast built, the badge updated), a repeat (one
//! count patched), opening the panel over the full log of 64, and deleting a notice from it.
//! Each event is repeated; the median and the spread (max − min of the run's samples) are printed,
//! with the computations each ran.
//!
//! Assertions: a renamed target reaching its chip; an entry of two assertions becoming chips;
//! choosing the assertion that orders 1,000 Records; renumbering them all at once.
//!
//! Calendar: one Record's date moving its entry between two days; the next month (the query's
//! range and the 42 cells).
//!
//! Threads (round 3): a streamed reply growing by a word (one body patch: its last block parsed
//! and rebuilt), a keystroke in the composer (the draft kept, the mention check), a send, and a
//! mention search's 12 options arriving.
//!
//! `cargo run -p lince-boards --profile fast --features measure --example measure`

#[path = "../tests/common/mod.rs"]
mod common;

use lince_boards::assertions::editor::EditorDef;
use lince_boards::assertions::view::ViewDef;
use lince_boards::calendar::{AreaRef, CalendarDef};
use lince_boards::date::days_from_civil;
use lince_boards::notifications::NoticesDef;
use lince_boards::{Boards, Kind};
use lince_content::bus::{Body, Delta, Envelope, ListOp, Patch, Row, Value};
use lince_content::harness::StageDouble;
use lince_content::reactive::RtExt;
use lince_content::rows::Role;
use lince_content::vocab::Lod;
use smallvec::smallvec;

const SUB: u32 = 50;

fn notice(key: u64, message: &str, occurrences: i64) -> Row {
    common::row(
        key,
        &[
            ("source", Value::Text("Protein Area".into())),
            ("message", Value::Text(message.into())),
            ("occurrences", Value::Int(occurrences)),
        ],
    )
}

fn place(d: &mut StageDouble, b: &Boards) {
    let def = NoticesDef { sub: SUB };
    d.w()
        .add_item(1, "Bell", b.builder(Kind::NotificationBell(def)));
    d.w()
        .add_item(2, "Panel", b.builder(Kind::NotificationPanel(def)));
    d.w()
        .add_item(3, "Toasts", b.builder(Kind::NotificationToasts(def)));
    d.place(1, [16.0, 1024.0], [48.0, 48.0], Lod::Live);
    d.place(2, [1484.0, 12.0], [420.0, 980.0], Lod::Live);
    d.place(3, [16.0, 368.0], [376.0, 648.0], Lod::Live);
    d.pump();
}

/// Runs the queued work and returns (Content µs, computations).
fn timed(d: &mut StageDouble) -> (f64, u64) {
    let (c0, r0) = (d.content_ns, d.c.w.rt.stats.runs);
    d.pump();
    ((d.content_ns - c0) as f64 / 1e3, d.c.w.rt.stats.runs - r0)
}

/// Content's work counters: nodes built, layouts, text layouts, chunks and primitives encoded.
fn work(d: &StageDouble) -> [u64; 5] {
    let s = &d.c.w.stats;
    [
        s.nodes_built,
        s.layouts,
        s.text_layouts,
        s.chunks_encoded,
        s.prims_encoded,
    ]
}

/// The work done since `before`, per event over `events`.
fn work_line(name: &str, d: &StageDouble, before: [u64; 5], events: usize) {
    let now = work(d);
    let per = |i: usize| (now[i] - before[i]) as f64 / events.max(1) as f64;
    println!(
        "{name}: per event {:.1} nodes built, {:.1} layouts, {:.1} text layouts, {:.1} chunks and {:.1} primitives encoded",
        per(0),
        per(1),
        per(2),
        per(3),
        per(4)
    );
}

fn stats(mut v: Vec<f64>) -> (f64, f64) {
    v.sort_by(|a, b| a.total_cmp(b));
    (v[v.len() / 2], v[v.len() - 1] - v[0])
}

fn report(name: &str, v: Vec<f64>, runs: Option<u64>) {
    let n = v.len();
    let (m, s) = stats(v);
    match runs {
        Some(r) => println!(
            "{name}: median {m:.1} µs, spread {s:.1} µs over {n} events; at most {r} computations"
        ),
        None => println!("{name}: median {m:.1} µs, spread {s:.1} µs over {n} events"),
    }
}

fn click(d: &mut StageDouble, role: Role, name: &str) -> f64 {
    let n = d.find(role, name).unwrap_or_else(|| panic!("no {name}"));
    let r = d.node_rect(n).unwrap();
    let c0 = d.content_ns;
    d.click_at([r[0] + r[2] * 0.5, r[1] + r[3] * 0.5]);
    (d.content_ns - c0) as f64 / 1e3
}

fn assertions() {
    let t = |s: &str| Value::Text(s.into());
    let (mut d, b) = common::setup();
    let def = EditorDef {
        record: 7,
        sub: 60,
        completion: 61,
        editable: true,
    };
    d.w()
        .add_item(1, "Assertions", b.builder(Kind::AssertionEditor(def)));
    d.place(1, [0.0, 0.0], [520.0, 700.0], Lod::Live);
    d.pump();
    d.attach();
    let rows: Vec<Row> = (0..20u64)
        .map(|k| {
            common::row(
                100 + k,
                &[
                    ("predicate", t("depends-on")),
                    ("predicate_id", t("c_2")),
                    ("target", t(&format!("project-{k}"))),
                    ("role", t("ordinary")),
                ],
            )
        })
        .collect();
    common::snapshot(&mut d, 60, 1, rows);
    d.pump();
    let (mut rename, mut runs_rename, mut entry) = (Vec::new(), 0, Vec::new());
    for k in 0..40u64 {
        common::patch(
            &mut d,
            60,
            1 + k,
            20,
            105,
            "target",
            t(&format!("renamed-{k}")),
        );
        let (us, r) = timed(&mut d);
        rename.push(us);
        runs_rename = runs_rename.max(r);
    }
    for k in 0..20 {
        let input = d.find(Role::TextInput, "Assertions").unwrap();
        d.w()
            .set_field_text(input, &format!("#cost: {k}.5 @kg, #planned"));
        d.w().set_focus(Some(input));
        d.focus = Some(1);
        let c0 = d.content_ns;
        d.press(lince_content::text::keys::keysym::RETURN);
        entry.push((d.content_ns - c0) as f64 / 1e3);
    }
    report(
        "assertion editor: a renamed target (one patch)",
        rename,
        Some(runs_rename),
    );
    report(
        "assertion editor: an entry of two assertions becoming chips",
        entry,
        None,
    );
    let (mut choose, mut renumber) = (Vec::new(), Vec::new());
    for _ in 0..5 {
        let (mut d, b) = common::setup();
        let def = ViewDef {
            sub: 70,
            query: "Assertion list".into(),
            chosen: None,
        };
        d.w()
            .add_item(2, "Assertion Castle", b.builder(Kind::AssertionView(def)));
        d.place(2, [0.0, 0.0], [900.0, 680.0], Lod::Live);
        d.pump();
        d.attach();
        let rows: Vec<Row> = (1..=1000u64).map(|r| common::row(r, &[("head", t(&format!("Record {r}"))), ("assertions", t(&format!(r#"[{{"uid":"a_{r}","role":"ordinary","predicate":"rank","predicate_uid":"c_10","object":null,"uri":null,"quantity":"{}","unit":null}}]"#, 1000 - r)))])).collect();
        common::snapshot(&mut d, 70, 1, rows);
        d.pump();
        click(&mut d, Role::Button, "Choose assertion");
        choose.push(click(&mut d, Role::Button, "#rank"));
        renumber.push(click(&mut d, Role::Button, "Renumber 1000 Records"));
    }
    report(
        "assertion view: choosing the assertion that orders 1,000 Records",
        choose,
        None,
    );
    report(
        "assertion view: renumbering 1,000 Records at once",
        renumber,
        None,
    );
}

fn calendar() {
    let (mut d, b) = common::setup();
    let nov = |k: u32| days_from_civil(2026, 11, k);
    b.set_today(d.w(), nov(24));
    let area = AreaRef {
        name: "Tasks".into(),
        query: "tasks".into(),
    };
    b.set_areas(d.w(), vec![area.clone()]);
    let mut def = CalendarDef::new(80);
    def.area = Some(area);
    d.w()
        .add_item(1, "Calendar", b.builder(Kind::Calendar(def)));
    d.place(1, [0.0, 0.0], [840.0, 680.0], Lod::Live);
    d.pump();
    d.attach();
    let rows: Vec<Row> = (1..=200u64)
        .map(|r| {
            common::row(
                r,
                &[
                    ("head", Value::Text(format!("Task {r}").into())),
                    ("due_date", Value::Date(nov(1 + (r % 30) as u32))),
                ],
            )
        })
        .collect();
    common::snapshot(&mut d, 80, 1, rows);
    d.pump();
    let (mut moved, mut runs_moved) = (Vec::new(), 0);
    for k in 0..40u64 {
        common::patch(
            &mut d,
            80,
            1 + k,
            200,
            7,
            "due_date",
            Value::Date(nov(1 + (k % 28) as u32)),
        );
        let (us, r) = timed(&mut d);
        moved.push(us);
        runs_moved = runs_moved.max(r);
    }
    let mut next = Vec::new();
    for _ in 0..12 {
        next.push(click(&mut d, Role::Button, "Next month"));
    }
    report(
        "calendar: one Record's date moving its entry (200 Records in the month)",
        moved,
        Some(runs_moved),
    );
    report("calendar: the next month (range, 42 cells)", next, None);
}

fn threads() {
    use lince_boards::threads::ThreadsDef;
    let t = |s: &str| Value::Text(s.into());
    let (mut d, b) = common::setup();
    d.w().add_item(
        1,
        "Threads",
        b.builder(Kind::Threads(ThreadsDef {
            record: 7,
            threads: 90,
            messages: 91,
        })),
    );
    d.place(1, [0.0, 0.0], [520.0, 900.0], Lod::Live);
    d.pump();
    d.attach();
    common::snapshot(
        &mut d,
        90,
        1,
        vec![common::row(201, &[("head", t("Thread 1"))])],
    );
    d.pump();
    let msgs: Vec<Row> = (0..40u64)
        .map(|i| {
            common::row(
                1040 - i,
                &[
                    (
                        "body",
                        t(&format!(
                            "Message **{i}** with a [link](https://example.org) and `code`."
                        )),
                    ),
                    ("author_name", t(if i % 3 == 0 { "Ana" } else { "Bo" })),
                    ("message_state", t("finished")),
                ],
            )
        })
        .collect();
    common::snapshot(&mut d, 91, 1, msgs);
    d.pump();
    let mut rev = 1u64;
    d.c.bus.push_back(Envelope {
        stamp: rev + 1,
        body: Body::Delta(Box::new(Delta {
            sub: 91,
            base: rev,
            rev: rev + 1,
            total: 41,
            list: smallvec![ListOp::Insert {
                at: 0,
                key: 2000,
                row: Some(Box::new(common::row(
                    2000,
                    &[
                        ("body", t("Let me look.")),
                        ("author_name", t("Fiote")),
                        ("message_state", t("writing"))
                    ]
                )))
            }],
            patches: smallvec![],
        })),
    });
    rev += 1;
    d.pump();
    let mut body = String::from("Let me look.\n\nFirst, the **plan**: three steps.\n\nThen");
    let (mut grow, mut runs_grow) = (Vec::new(), 0);
    let before = work(&d);
    for k in 0..60 {
        body.push_str(&format!(" word{k}"));
        let p = Patch {
            record: 2000,
            rev: rev + 1,
            field: common::field("body"),
            value: Value::Text(body.as_str().into()),
        };
        d.c.bus.push_back(Envelope {
            stamp: rev + 1,
            body: Body::Delta(Box::new(Delta {
                sub: 91,
                base: rev,
                rev: rev + 1,
                total: 41,
                list: smallvec![],
                patches: smallvec![p],
            })),
        });
        rev += 1;
        let (us, r) = timed(&mut d);
        grow.push(us);
        runs_grow = runs_grow.max(r);
    }
    report(
        "threads: a streamed reply growing by a word (one body patch)",
        grow,
        Some(runs_grow),
    );
    work_line(
        "threads: a streamed reply growing by a word",
        &d,
        before,
        60,
    );
    click(&mut d, Role::TextInput, "Message");
    let (mut keys, mut runs_keys) = (Vec::new(), 0);
    for _ in 0..60 {
        let (c0, r0) = (d.content_ns, d.c.w.rt.stats.runs);
        d.text("a");
        keys.push((d.content_ns - c0) as f64 / 1e3);
        runs_keys = runs_keys.max(d.c.w.rt.stats.runs - r0);
    }
    report(
        "threads: a keystroke in the composer (draft kept, mention check)",
        keys,
        Some(runs_keys),
    );
    let mut sends = Vec::new();
    for i in 0..20 {
        d.text(&format!(" message {i}"));
        let c0 = d.content_ns;
        d.press(lince_content::text::keys::keysym::RETURN);
        sends.push((d.content_ns - c0) as f64 / 1e3);
    }
    report(
        "threads: a send (shown at once, field and draft emptied)",
        sends,
        None,
    );
    let mut options = Vec::new();
    for i in 0..20u64 {
        d.text(&format!(" @an{i}"));
        let sub = d.c.w.store.out.iter().rev().find_map(|r| match r {
            lince_content::bus::Request::Subscribe { sub, query, .. }
                if query.starts_with("mention records: ") =>
            {
                Some(*sub)
            }
            _ => None,
        });
        let rows: Vec<Row> = (0..12u64)
            .map(|k| {
                common::row(
                    3000 + i * 20 + k,
                    &[
                        ("slug", t(&format!("ana{k}"))),
                        ("head", t(&format!("Ana {k}"))),
                    ],
                )
            })
            .collect();
        common::snapshot(&mut d, sub.expect("a mention search"), 1, rows);
        let (us, _) = timed(&mut d);
        options.push(us);
        d.press(lince_content::text::keys::keysym::ESCAPE);
    }
    report(
        "threads: a mention search's 12 options arriving",
        options,
        None,
    );
}

fn main() {
    threads();
    assertions();
    calendar();
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    d.attach();
    common::snapshot(
        &mut d,
        SUB,
        1,
        (0..63u64)
            .map(|i| notice(1000 + i, &format!("Restored problem {i}"), 1))
            .collect(),
    );
    d.pump();
    let mut rev = 1u64;
    let (mut arrive, mut repeat, mut runs_arrive, mut runs_repeat) = (Vec::new(), Vec::new(), 0, 0);
    for k in 0..40u64 {
        let key = 5000 + k;
        d.c.bus.push_back(Envelope {
            stamp: rev + 1,
            body: Body::Delta(Box::new(Delta {
                sub: SUB,
                base: rev,
                rev: rev + 1,
                total: 63,
                list: smallvec![
                    ListOp::Remove { at: 0 },
                    ListOp::Insert {
                        at: 62,
                        key,
                        row: Some(Box::new(notice(key, &format!("New problem {k}"), 1)))
                    }
                ],
                patches: smallvec![],
            })),
        });
        rev += 1;
        let (t, r) = timed(&mut d);
        arrive.push(t);
        runs_arrive = runs_arrive.max(r);
        let p = Patch {
            record: key,
            rev: rev + 1,
            field: common::field("occurrences"),
            value: Value::Int(2),
        };
        d.c.bus.push_back(Envelope {
            stamp: rev + 1,
            body: Body::Delta(Box::new(Delta {
                sub: SUB,
                base: rev,
                rev: rev + 1,
                total: 63,
                list: smallvec![],
                patches: smallvec![p],
            })),
        });
        rev += 1;
        let (t, r) = timed(&mut d);
        repeat.push(t);
        runs_repeat = runs_repeat.max(r);
    }
    let (mut open, mut delete) = (Vec::new(), Vec::new());
    let (mut opened, mut deleted) = ([0u64; 5], [0u64; 5]);
    for _ in 0..20 {
        let bell = d
            .find(Role::Button, "Notifications (63)")
            .or_else(|| d.find(Role::Button, "Notifications (62)"))
            .expect("the bell");
        let r = d.node_rect(bell).unwrap();
        let (c0, w0) = (d.content_ns, work(&d));
        d.click_at([r[0] + r[2] * 0.5, r[1] + r[3] * 0.5]);
        open.push((d.content_ns - c0) as f64 / 1e3);
        let w1 = work(&d);
        (0..5).for_each(|i| opened[i] += w1[i] - w0[i]);
        let all =
            d.c.access
                .as_ref()
                .map(|a| a.find_all(Role::Button, "Delete notification"))
                .unwrap_or_default();
        let del = all
            .into_iter()
            .filter(|n| d.visible(*n))
            .min_by(|a, b| d.node_rect(*a).unwrap()[1].total_cmp(&d.node_rect(*b).unwrap()[1]))
            .expect("a card");
        let r = d.node_rect(del).unwrap();
        let (c0, w0) = (d.content_ns, work(&d));
        d.click_at([r[0] + r[2] * 0.5, r[1] + r[3] * 0.5]);
        delete.push((d.content_ns - c0) as f64 / 1e3);
        let w1 = work(&d);
        (0..5).for_each(|i| deleted[i] += w1[i] - w0[i]);
        let gone =
            d.c.w
                .store
                .out
                .iter()
                .rev()
                .find_map(|q| {
                    if let lince_content::bus::Request::Delete { record, .. } = q {
                        Some(*record)
                    } else {
                        None
                    }
                })
                .unwrap();
        let Some(at) = d.c.w.store.subs[&SUB]
            .keys
            .iter()
            .position(|k| *k == gone)
            .map(|i| i as u32)
        else {
            let log = b.notices(d.w(), SUB);
            d.w().set(log.panel_open, false);
            d.pump();
            continue;
        };
        let key = 9000 + rev;
        d.c.bus.push_back(Envelope {
            stamp: rev + 1,
            body: Body::Delta(Box::new(Delta {
                sub: SUB,
                base: rev,
                rev: rev + 1,
                total: 63,
                list: smallvec![
                    ListOp::Remove { at },
                    ListOp::Insert {
                        at: 62,
                        key,
                        row: Some(Box::new(notice(key, "Replacement", 1)))
                    }
                ],
                patches: smallvec![],
            })),
        });
        rev += 1;
        d.pump();
        let log = b.notices(d.w(), SUB);
        d.w().set(log.panel_open, false);
        d.pump();
    }
    report(
        "notifications: a new notice (toast, badge, eviction)",
        arrive,
        Some(runs_arrive),
    );
    report(
        "notifications: a repeat (one count patch)",
        repeat,
        Some(runs_repeat),
    );
    let n = open.len();
    report(
        "notifications: opening the panel over 63 notices",
        open,
        None,
    );
    report(
        "notifications: deleting a notice from the panel",
        delete,
        None,
    );
    println!(
        "notifications: opening the panel: per event {:?} (nodes built, layouts, text layouts, chunks, primitives)",
        opened.map(|x| x / n as u64)
    );
    println!(
        "notifications: deleting a notice: per event {:?} (nodes built, layouts, text layouts, chunks, primitives)",
        deleted.map(|x| x / n as u64)
    );
}
