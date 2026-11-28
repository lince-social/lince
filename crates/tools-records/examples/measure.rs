//! Content time per event for the Record tools (`05ah` step 6), on the stage double: no GPU,
//! Content's time only (its handlers, turns and deferred units; the double's own work is
//! excluded). Each event is repeated; the median and the spread (max − min of the run's samples)
//! are printed, with the most computations one event ran.
//!
//! The full Record view (`05ai` §6): building the card when its Record arrives; a key typed in the
//! title (its text session); a remote change of the title; a one-line property's edit (an overlay
//! and one field write); opening and closing the accordion; a view whose body has 2,000 blocks
//! opened in "Pretty" (the blocks cut on a worker, only those near the view laid out); a key typed
//! in that body's editor in "Side by side" (the body cut again around the edit in the same turn).
//! Under the stage double jobs run inline, so the first cut of the long body into blocks — a
//! worker's in the program — is timed alone as well, and each open's steps are listed.
//!
//! The Extension Editor (RX): the editor built; its schema form opened; a key typed in a field's
//! name; a choice added; the schema saved.
//!
//! The Record Castle (RC, `05k`): the form built; a key typed in Title (its matches' query issued
//! again); 100 matches arriving; Down moving the highlight; "Create" sent; the created Record shown
//! in place of the form.
//!
//! `crates/tools-records/scripts/cargo.sh build -p lince-tools-records --profile fast --example measure`

#[path = "../tests/common/mod.rs"]
mod common;

use common::*;
use lince_content::bus::{Row, Value};
use lince_content::harness::StageDouble;
use lince_content::rows::Role;
use lince_content::vocab::Lod;
use lince_content::bus::{Body, Envelope, MutationOk, Receipt, Request};
use lince_content::text::keys::keysym;
use lince_tools_records::actions::RecordAction;
use lince_tools_records::create::CastleDef;
use lince_tools_records::ext::ExtensionsDef;
use lince_tools_records::view::ViewDef;
use lince_tools_records::{Kind, Records};

const SUB: u32 = 40;
const R: u64 = 7;

fn milk(body: &str) -> Row {
    row(R, &[("head", text("Buy milk")), ("slug", text("buy-milk")), ("quantity", Value::Int(-1)), ("due_date", Value::Date(20_787)), ("assignees", text(r#"[{"uid":"p_ana","head":"Ana"}]"#)), ("body", text(body))])
}

fn open(d: &mut StageDouble, r: &Records) {
    d.w().add_item(1, "Record", r.builder(Kind::RecordView(ViewDef::new(R, SUB))));
    d.place(1, [0.0, 0.0], [520.0, 640.0], Lod::Live);
    d.pump();
    d.attach();
}

/// Runs the queued work and returns (Content µs, computations).
fn timed(d: &mut StageDouble) -> (f64, u64) {
    let (c0, r0) = (d.content_ns, d.c.w.rt.stats.runs);
    d.pump();
    ((d.content_ns - c0) as f64 / 1e3, d.c.w.rt.stats.runs - r0)
}

fn stats(mut v: Vec<f64>) -> (f64, f64) {
    v.sort_by(|a, b| a.total_cmp(b));
    (v[v.len() / 2], v[v.len() - 1] - v[0])
}

fn report(name: &str, v: Vec<f64>, runs: Option<u64>) {
    let n = v.len();
    let (m, s) = stats(v);
    match runs {
        Some(r) => println!("{name}: median {m:.1} µs, spread {s:.1} µs over {n} events; at most {r} computations"),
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

fn record_view() {
    // Building the card when the Record arrives (a fresh double each time).
    let (mut build, mut build_runs) = (Vec::new(), 0);
    for _ in 0..20 {
        let (mut d, r) = setup();
        open(&mut d, &r);
        snapshot(&mut d, SUB, 1, vec![milk("# Shopping\n\nTwo litres of whole milk, and bread.\n\n- [ ] milk\n- [x] bread")]);
        let (us, runs) = timed(&mut d);
        build.push(us);
        build_runs = build_runs.max(runs);
    }
    report("record view: the card built when its Record arrives", build, Some(build_runs));

    let (mut d, r) = setup();
    open(&mut d, &r);
    snapshot(&mut d, SUB, 1, vec![milk("# Shopping\n\nTwo litres of whole milk, and bread.")]);
    d.pump();
    // A key in the title.
    d.click(Role::TextInput, "Title").expect("the title takes a click");
    let mut keys = Vec::new();
    for k in 0..60 {
        let ch = (b'a' + (k % 26) as u8) as char;
        d.type_keys(&ch.to_string());
        let c0 = d.content_ns;
        d.pump();
        keys.push((d.content_ns - c0) as f64 / 1e3);
    }
    report("record view: a key typed in the title", keys, None);
    // A remote change of the title.
    let (mut remote, mut remote_runs) = (Vec::new(), 0);
    for k in 0..60u64 {
        patch(&mut d, SUB, 1 + k, 1, R, "slug", text(&format!("milk-{k}")));
        let (us, runs) = timed(&mut d);
        remote.push(us);
        remote_runs = remote_runs.max(runs);
    }
    report("record view: a remote change of the slug", remote, Some(remote_runs));
    // A one-line property's edit and its receipt.
    let (mut edit, mut edit_runs) = (Vec::new(), 0);
    let quantity = d.find(Role::TextInput, "Quantity").unwrap();
    for k in 0..60 {
        d.w().set_field_text(quantity, &format!("-{}", k + 2));
        let (us, runs) = timed(&mut d);
        edit.push(us);
        edit_runs = edit_runs.max(runs);
        let id = mutations(&d).last().map(|m| m.0).unwrap();
        receipt(&mut d, 1000 + k as u64, id, None);
        d.pump();
    }
    report("record view: a one-line property edited (overlay and field write)", edit, Some(edit_runs));
    // The accordion.
    let (mut open_acc, mut close_acc) = (Vec::new(), Vec::new());
    for _ in 0..20 {
        open_acc.push(click(&mut d, Role::Button, "Show properties"));
        close_acc.push(click(&mut d, Role::Button, "Hide properties"));
    }
    report("record view: the accordion opened (every property in its group)", open_acc, None);
    report("record view: the accordion closed", close_acc, None);

    // A long body: 2,000 blocks.
    let mut long = String::new();
    for k in 0..2_000 {
        if k % 10 == 0 {
            long.push_str(&format!("## Section {k}\n\n"));
        } else {
            long.push_str(&format!("Paragraph {k} of the long body, with *some* text.\n\n"));
        }
    }
    let wait_blocks = |d: &mut StageDouble| {
        // The cut lands from a worker in a later turn: pump until the list exists.
        for _ in 0..400 {
            d.pump();
            if d.find(Role::Label, "Section 0").is_some() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("the long body's blocks never arrived");
    };
    let (mut cold, mut warm) = (Vec::new(), Vec::new());
    // Each open's steps of 20 µs or more, as the real loop runs them between two looks at input
    // (`05ai` §6: at most 0.5 ms each; Content's C-123 builds a long list's rows over steps).
    let steps_of = |d: &mut StageDouble| -> Vec<f64> { std::mem::take(&mut d.steps).iter().map(|n| *n as f64 / 1e3).filter(|us| *us >= 20.0).collect() };
    let (mut cold_steps, mut warm_steps): (Vec<Vec<f64>>, Vec<Vec<f64>>) = (Vec::new(), Vec::new());
    for k in 0..5u32 {
        let (mut d, r) = setup();
        open(&mut d, &r);
        snapshot(&mut d, SUB, 1, vec![milk(&long)]);
        d.steps.clear();
        let c0 = d.content_ns;
        wait_blocks(&mut d);
        d.pump();
        cold.push((d.content_ns - c0) as f64 / 1e3);
        cold_steps.push(steps_of(&mut d));
        // The same body in a second view: its words are shaped already, as in a running program.
        d.w().add_item(2 + k, "Record", r.builder(Kind::RecordView(ViewDef::new(R, SUB + 1))));
        d.place(2 + k, [600.0, 0.0], [520.0, 640.0], Lod::Live);
        d.pump();
        snapshot(&mut d, SUB + 1, 1, vec![milk(&long)]);
        d.steps.clear();
        let c0 = d.content_ns;
        for _ in 0..400 {
            d.pump();
            if d.c.w.items.get(&(2 + k)).is_some_and(|i| i.is_live()) && d.c.w.lists.len() >= 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        d.pump();
        warm.push((d.content_ns - c0) as f64 / 1e3);
        warm_steps.push(steps_of(&mut d));
    }
    // Under the stage double a job runs inline: the cut is part of the times above. In the
    // program it runs on a worker; timed alone here so Content's own part can be read.
    let mut cut = Vec::new();
    for _ in 0..5 {
        let t0 = std::time::Instant::now();
        let blocks = lince_content::markdown::parse(&long);
        cut.push(t0.elapsed().as_secs_f64() * 1e6);
        assert!(blocks.len() >= 2_000);
    }
    report("record view: a body of 2,000 blocks opened in Pretty, cold word cache (Content time, the cut included)", cold, None);
    report("record view: the same body opened in a second view, warm word cache (the cut included)", warm, None);
    report("record view: the cut of that body into blocks alone (a worker's, in the program)", cut, None);
    // The steps of each open, in order: the one that holds the cut is the worker's in the program.
    for (name, all) in [("cold", &cold_steps), ("warm", &warm_steps)] {
        for (k, steps) in all.iter().enumerate() {
            let shown: Vec<String> = steps.iter().map(|us| format!("{us:.0}")).collect();
            println!("record view: the 2,000-block body's open, {name}, run {k}: steps of 20 µs or more [{}] µs", shown.join(", "));
        }
    }
    // A key typed in a long body: 2,000 blocks again, short enough for the editor to hold (the
    // body above is longer than the 65,536 characters an editor takes, so it refuses every key),
    // and one of 200 blocks to show how the editor's cost follows the body's length.
    let body_of = |blocks: usize| {
        let mut body = String::new();
        for k in 0..blocks {
            if k % 10 == 0 {
                body.push_str(&format!("## Section {k}\n\n"));
            } else {
                body.push_str(&format!("Paragraph {k}, *some* text.\n\n"));
            }
        }
        body
    };
    let typed = body_of(2_000);
    assert!(typed.chars().count() < lince_tools_records::description::BODY_MAX);
    let small = body_of(200);
    // In "Raw" only the editor shows (nothing is cut); in "Side by side" the rendered body follows
    // each key: the body cut again around the edit in the same turn, the changed block's row made
    // again.
    let cases = [
        ("Raw", &small, "record view: a key typed in a 200-block body of 6 KB (Raw: the editor alone)"),
        ("Raw", &typed, "record view: a key typed in a 2,000-block body of 58 KB (Raw: the editor alone)"),
        ("Side by side", &typed, "record view: a key typed in a 2,000-block body of 58 KB (Side by side: the editor, the body cut again around the edit, the changed block)"),
    ];
    for (mode, body, name) in cases {
        let (mut d, r) = setup();
        open(&mut d, &r);
        snapshot(&mut d, SUB, 1, vec![milk(body)]);
        wait_blocks(&mut d);
        let _ = click(&mut d, Role::Tab, mode);
        d.pump();
        if mode != "Raw" {
            wait_blocks(&mut d);
        }
        // The keyboard in the body's editor, the caret at its start: each key edits the first block.
        let ed = d.find(Role::TextInput, "Description").expect("the body's editor");
        d.focus = Some(1);
        d.w().set_focus(Some(ed));
        d.pump();
        let before = d.c.w.field_text(ed).map(str::len).unwrap_or(0);
        let jobs = d.c.w.jobs.stats.started;
        let mut body_keys = Vec::new();
        // Where a key's time goes: the turn's dependents, its layout, its encoding; the rest is
        // the key's own handling (the edit of the text and of its session).
        let (mut dependents, mut layout, mut encoding, mut handling) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for k in 0..40 {
            let ch = (b'a' + (k % 26) as u8) as char;
            d.type_keys(&ch.to_string());
            let (c0, r0) = (d.content_ns, d.c.records.len());
            d.pump();
            let total = (d.content_ns - c0) as f64 / 1e3;
            body_keys.push(total);
            let part = |a: u64, b: u64| b.saturating_sub(a) as f64 / 1e3;
            let turns = d.c.records.get(r0..).unwrap_or(&[]);
            let (dep, lay, enc) = turns.iter().fold((0.0, 0.0, 0.0), |(a, b, c), r| (a + part(r.t_handlers, r.t_flush), b + part(r.t_flush, r.t_layout), c + part(r.t_layout, r.t_publish)));
            dependents.push(dep);
            layout.push(lay);
            encoding.push(enc);
            handling.push((total - dep - lay - enc).max(0.0));
        }
        // The keys were typed into the body, and each cut ran in its turn: no job was started.
        assert_eq!(d.c.w.field_text(ed).map(str::len), Some(before + 40), "the editor took every key");
        assert_eq!(d.c.w.jobs.stats.started, jobs, "a small edit is cut again here and now");
        report(name, body_keys, None);
        println!("    of which, medians: the key's handling {:.0} µs, dependents {:.0} µs, layout {:.0} µs, encoding {:.0} µs", stats(handling).0, stats(dependents).0, stats(layout).0, stats(encoding).0);
    }
}

const FIND: u32 = 41;

/// A castle with its form open; the keyboard stays in it.
fn castle_open(d: &mut StageDouble, r: &Records) {
    d.w().add_item(1, "Record Castle", r.builder(Kind::Castle(CastleDef { record: None, sub: SUB, find: FIND, mode: Default::default() })));
    d.place(1, [0.0, 0.0], lince_tools_records::create::SIZE, Lod::Live);
    d.focus = Some(1);
}

/// Runs the queued work, placing popups as the Stage does, and returns (Content µs, computations).
fn timed_popups(d: &mut StageDouble) -> (f64, u64) {
    let (c0, r0) = (d.content_ns, d.c.w.rt.stats.runs);
    pump_popups(d, 1);
    d.focus = Some(1);
    ((d.content_ns - c0) as f64 / 1e3, d.c.w.rt.stats.runs - r0)
}

fn matches(n: u64) -> Vec<Row> {
    (0..n).map(|k| row(100 + k, &[("head", text(&format!("Buy milk {k}"))), ("slug", text(&format!("milk-{k}")))])).collect()
}

fn castle() {
    // The form built (a fresh double each time).
    let (mut build, mut build_runs) = (Vec::new(), 0);
    for _ in 0..20 {
        let (mut d, r) = setup();
        castle_open(&mut d, &r);
        let (us, runs) = timed_popups(&mut d);
        build.push(us);
        build_runs = build_runs.max(runs);
    }
    report("record castle: the form built", build, Some(build_runs));

    let (mut d, r) = setup();
    castle_open(&mut d, &r);
    timed_popups(&mut d);
    d.attach();
    snapshot(&mut d, FIND, 1, matches(100));
    timed_popups(&mut d);
    // A key in Title: the conditions change, the query is issued again, the matches follow.
    let (mut keys, mut key_runs) = (Vec::new(), 0);
    for k in 0..60 {
        let ch = (b'a' + (k % 26) as u8) as char;
        d.type_keys(&ch.to_string());
        let (us, runs) = timed_popups(&mut d);
        keys.push(us);
        key_runs = key_runs.max(runs);
    }
    report("record castle: a key typed in Title (the matches' query issued again)", keys, Some(key_runs));
    // 100 matches arriving (the answer to the newest query).
    let (mut answers, mut answer_runs) = (Vec::new(), 0);
    for k in 0..30u64 {
        snapshot(&mut d, FIND, 2 + k, matches(100));
        let (us, runs) = timed_popups(&mut d);
        answers.push(us);
        answer_runs = answer_runs.max(runs);
    }
    report("record castle: 100 matches arriving", answers, Some(answer_runs));
    // Down moving the highlight.
    let (mut downs, mut down_runs) = (Vec::new(), 0);
    for _ in 0..60 {
        d.key(keysym::DOWN, lince_content::vocab::Mods(0), None);
        let (us, runs) = timed_popups(&mut d);
        downs.push(us);
        down_runs = down_runs.max(runs);
    }
    report("record castle: Down moving the highlight", downs, Some(down_runs));

    // "Create" sent, and the created Record shown in place (a fresh double each time).
    let (mut create, mut shown, mut shown_runs) = (Vec::new(), Vec::new(), 0);
    for k in 0..20u64 {
        let (mut d, r) = setup();
        castle_open(&mut d, &r);
        timed_popups(&mut d);
        d.attach();
        d.text("Buy milk");
        timed_popups(&mut d);
        d.key(keysym::ESCAPE, lince_content::vocab::Mods(0), None);
        timed_popups(&mut d);
        create.push(click(&mut d, Role::Button, "Create"));
        timed_popups(&mut d);
        let id = d.c.w.store.out.iter().rev().find_map(|q| if let Request::Action { id, action, .. } = q { RecordAction::parse(action).map(|_| *id) } else { None }).expect("the creation");
        d.c.bus.push_back(Envelope { stamp: 2, body: Body::Receipt(Receipt::Mutation { id, result: Ok(MutationOk { record_rev: 2, warnings: Vec::new(), created: Some(500 + k) }) }) });
        let (us, runs) = timed_popups(&mut d);
        shown.push(us);
        shown_runs = shown_runs.max(runs);
    }
    report("record castle: Create pressed (the creation sent)", create, None);
    report("record castle: the created Record shown in place of the form (its view, loading)", shown, Some(shown_runs));
}

/// The Extension Editor and its schema form (RX): the editor built; "New schema" opening the
/// form; a key typed in "Field name" (the field's button follows it); "Add choice"; "Save schema"
/// (the draft checked and sent whole).
fn extensions() {
    let (mut build, mut open, mut keys, mut adds, mut saves) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut build_runs, mut key_runs) = (0, 0);
    for _ in 0..20 {
        let (mut d, r) = setup();
        d.w().add_item(1, "Extension Editor", r.builder(Kind::Extensions(ExtensionsDef::editor(None, SUB, None))));
        d.place(1, [0.0, 0.0], lince_tools_records::ext::SIZE, Lod::Live);
        d.focus = Some(1);
        let (us, runs) = timed_popups(&mut d);
        build.push(us);
        build_runs = build_runs.max(runs);
        d.attach();
        // From the keyboard, as the tests do: the form is taller than the panel.
        let press = |d: &mut StageDouble, name: &str| -> f64 {
            let n = d.find(Role::Button, name).unwrap_or_else(|| panic!("no {name}"));
            d.w().set_focus(Some(n));
            d.key(keysym::RETURN, lince_content::vocab::Mods(0), None);
            timed_popups(d).0
        };
        open.push(press(&mut d, "New schema"));
        let name = d.find(Role::TextInput, "Field name").expect("the selected field's name");
        d.w().set_focus(Some(name));
        timed_popups(&mut d);
        for k in 0..10 {
            let ch = (b'a' + (k % 26) as u8) as char;
            d.type_keys(&ch.to_string());
            let (us, runs) = timed_popups(&mut d);
            keys.push(us);
            key_runs = key_runs.max(runs);
        }
        for _ in 0..5 {
            adds.push(press(&mut d, "Add choice"));
        }
        saves.push(press(&mut d, "Save schema"));
    }
    report("extension editor: built (no Record, no schema yet)", build, Some(build_runs));
    report("extension editor: New schema pressed (the schema form built)", open, None);
    report("extension editor: a key typed in Field name (its button follows)", keys, Some(key_runs));
    report("extension editor: Add choice pressed (one more row in the choices' list)", adds, None);
    report("extension editor: Save schema pressed (the draft checked and sent)", saves, None);
}

fn main() {
    record_view();
    castle();
    extensions();
}
