//! The Karma Castle's panels on the stage double (parity K, round 4): the execution line, commands,
//! scheduled changes, a rule's history and an editor's suggestions — live lists, questions and
//! changes answered by their own receipts. Written in round 4 and not yet run (the owner's order
//! of 28 November).

mod common;

use common::{receipt, row, setup, snapshot};
use lince_content::bus::{Body, Envelope, Progress, Receipt, Reply, Request, Value};
use lince_content::harness::StageDouble;
use lince_content::rows::Role;
use lince_content::vocab::Lod;
use lince_life::actions::LifeAction;
use lince_life::karma::{self, KarmaDef};
use lince_life::runs::{Answer, Ask, LifeRun};
use lince_life::{Kind, Life};
use serde_json::json;

const SUB: u32 = 80;

fn castle() -> (StageDouble, Life) {
    let (mut d, life, _clock) = setup();
    d.w().add_item(
        1,
        "Karma",
        life.builder(Kind::Karma(KarmaDef {
            sub: SUB,
            ..Default::default()
        })),
    );
    d.place(1, [0.0, 0.0], karma::SIZE, Lod::Live);
    d.pump();
    let rule = row(
        11,
        &[
            ("name", Value::Text("Weekly pay".into())),
            ("slug", Value::Text("pay".into())),
            ("revision", Value::Int(11)),
            ("rule_state", Value::Text("active".into())),
            (
                "karma_condition",
                Value::Text("@balance * freq(@weekly)".into()),
            ),
            ("karma_threshold", Value::Text(">0".into())),
            ("karma_consequence", Value::Text("@savings".into())),
            (
                "karma_links",
                Value::Text(r#"[["kf_c",2],["kf_t",2],["kf_q",2]]"#.into()),
            ),
        ],
    );
    snapshot(&mut d, SUB, 1, vec![rule]);
    d.pump();
    d.attach();
    (d, life)
}

/// The subscription a live list was opened with.
fn list_sub(d: &StageDouble, what: &str) -> u32 {
    let query = format!("life rows {what}: ");
    d.c.w
        .store
        .out
        .iter()
        .rev()
        .find_map(|r| match r {
            Request::Subscribe { sub, query: q, .. } if **q == *query => Some(*sub),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{what} was asked for"))
}

fn data_row(id: u64, values: &[(&str, Value)], data: serde_json::Value) -> lince_content::bus::Row {
    let mut v: Vec<(&str, Value)> = values.to_vec();
    v.push(("life_data", Value::Text(data.to_string().into())));
    row(id, &v)
}

fn changes(d: &StageDouble) -> Vec<(Option<u64>, String, serde_json::Value, u64)> {
    d.c.w
        .store
        .out
        .iter()
        .filter_map(|r| match r {
            Request::Action { id, record, action } => match LifeAction::parse(action) {
                Some(LifeAction::Do { what, form }) => Some((*record, what.to_string(), form, *id)),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn asks(d: &StageDouble, what: &str) -> Vec<(u64, Option<u64>, Ask)> {
    d.c.w
        .store
        .out
        .iter()
        .filter_map(|r| match r {
            Request::Run { id, record, spec } => match LifeRun::parse(spec) {
                Some(LifeRun::Ask(a)) if &*a.what == what => Some((*id, *record, a)),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// Clicks a control in the panels' area, which scrolls (K4): the wheel over it brings the control
/// into view first, down and then back up.
fn click_scrolled(d: &mut StageDouble, role: Role, name: &str) {
    let below = [490.0, karma::SIZE[1] * 0.5];
    let mut last = String::new();
    for dy in std::iter::repeat_n(96.0, 30).chain(std::iter::repeat_n(-96.0, 60)) {
        d.attach();
        match d.click(role, name) {
            Ok(_) => return,
            Err(e) => last = e.to_string(),
        }
        d.wheel(below, dy);
        d.pump();
    }
    let rect = d.find(role, name).and_then(|n| d.node_rect(n));
    panic!("{name:?} never came into view ({last}; at {rect:?})");
}

fn text(d: &mut StageDouble, role: Role, name: &str) -> Option<String> {
    d.attach();
    d.find(role, name)
        .and_then(|n| d.c.w.text_of(n))
        .map(|t| t.to_string())
}

#[test]
fn the_execution_line_is_a_live_row() {
    let (mut d, _life) = castle();
    assert_eq!(
        text(&mut d, Role::Label, "Karma execution").as_deref(),
        Some("Checking Karma execution…"),
        "K3"
    );
    let sub = list_sub(&d, karma::EXECUTION);
    snapshot(
        &mut d,
        sub,
        1,
        vec![data_row(
            900,
            &[],
            json!({"executing": false, "reason": "Karma is stopped on this Cell"}),
        )],
    );
    d.pump();
    assert_eq!(
        text(&mut d, Role::Label, "Karma execution").as_deref(),
        Some(
            "Karma is not running: Karma is stopped on this Cell. Check My devices and Karma authority."
        ),
        "K8"
    );
}

#[test]
fn commands_are_listed_run_and_saved_by_their_own_receipts() {
    let (mut d, _life) = castle();
    d.click(Role::Button, "Commands").unwrap();
    d.pump();
    let sub = list_sub(&d, karma::commands::COMMANDS);
    let command = json!({"uid": "r_c", "shell": true, "script": "printf '7\\n'", "arguments": [], "host": null, "unlimited": false, "sample": "7", "history": [{"at": "2030-01-01T00:00:00Z", "status": "completed", "text": "7", "stderr": ""}]});
    snapshot(
        &mut d,
        sub,
        1,
        vec![data_row(
            31,
            &[
                ("slug", Value::Text("practice-number".into())),
                ("head", Value::Text("A fixed practice number".into())),
                ("revision", Value::Int(2)),
            ],
            command,
        )],
    );
    d.pump();
    assert_eq!(
        text(&mut d, Role::Label, "@practice-number · saved value 7").as_deref(),
        Some("@practice-number · saved value 7"),
        "K100"
    );
    d.click(Role::Button, "Run numeric test").unwrap();
    d.pump();
    let (record, what, form, id) = changes(&d).last().cloned().expect("the run was sent");
    assert_eq!(
        (record, what.as_str(), form["numeric"].as_bool()),
        (Some(31), karma::commands::RUN, Some(true))
    );
    receipt(&mut d, 2, id, None);
    d.pump();
    assert_eq!(
        text(&mut d, Role::Label, "status").as_deref(),
        Some("Command accepted"),
        "K105 changed"
    );
    d.click(Role::Button, "Edit command").unwrap();
    d.pump();
    d.attach();
    let name = d.find(Role::TextInput, "Name").expect("the command's name");
    assert_eq!(d.c.w.field_text(name), Some("A fixed practice number"));
    click_scrolled(&mut d, Role::Button, "Save command");
    d.pump();
    let (record, what, form, id) = changes(&d).last().cloned().expect("the save was sent");
    assert_eq!((record, what.as_str()), (Some(31), karma::commands::SAVE));
    assert_eq!(
        (
            form["revision"].as_i64(),
            form["slug"].as_str(),
            form["shell"].as_bool(),
            form["unlimited"].as_bool()
        ),
        (Some(2), Some("practice-number"), Some(true), Some(false))
    );
    receipt(
        &mut d,
        3,
        id,
        Some("conflict: Command changed; refresh before saving"),
    );
    d.pump();
    assert_eq!(
        text(&mut d, Role::Label, "status").as_deref(),
        Some("Command changed; refresh before saving"),
        "K142 changed"
    );
    d.attach();
    assert!(
        d.find(Role::Button, "Save command").is_some(),
        "a refused save keeps the editor"
    );
}

#[test]
fn scheduled_changes_are_listed_and_cancelled_at_their_revision() {
    let (mut d, _life) = castle();
    d.click(Role::Button, "Scheduled changes").unwrap();
    d.pump();
    let sub = list_sub(&d, karma::schedules::SCHEDULES);
    let schedule = json!({"cancelled": false, "boundaries": [{"uid": "b_1", "purpose": "start", "at": "2030-01-01T09:00:00+00:00", "status": "failed", "reason": "no price", "rule": "11", "retry": true}], "edit_error": "Schedule boundaries are unavailable"});
    let fresh = json!({"new": {"uid": null, "revision": null, "name": "Scheduled change", "range": false, "dates": [{"kind": "After", "value": "1d", "timezone": "UTC", "tzdb": {"version": "2026a"}, "gap": "pause", "fold": "first"}, {"kind": "After", "value": "2d", "timezone": "UTC", "tzdb": {"version": "2026a"}, "gap": "pause", "fold": "first"}], "consequences": ["@room = -1", "@room = 0"]}, "templates": []});
    snapshot(
        &mut d,
        sub,
        1,
        vec![
            data_row(
                41,
                &[
                    ("name", Value::Text("Winter".into())),
                    ("revision", Value::Int(4)),
                ],
                schedule,
            ),
            data_row(42, &[], fresh),
        ],
    );
    d.pump();
    assert_eq!(
        text(&mut d, Role::Label, "Winter · revision 4").as_deref(),
        Some("Winter · revision 4"),
        "K72"
    );
    assert_eq!(
        text(
            &mut d,
            Role::Label,
            "start · 2030-01-01T09:00:00+00:00 · failed · no price"
        )
        .as_deref(),
        Some("start · 2030-01-01T09:00:00+00:00 · failed · no price"),
        "K73"
    );
    d.click(Role::Button, "Retry original occurrence").unwrap();
    d.pump();
    let (record, what, form, _) = changes(&d).last().cloned().expect("the retry was sent");
    assert_eq!(
        (
            record,
            what.as_str(),
            form["revision"].as_i64(),
            form["boundary"].as_str()
        ),
        (Some(41), karma::schedules::RETRY, Some(4), Some("b_1")),
        "K84"
    );
    d.click(Role::Button, "Cancel future changes").unwrap();
    d.pump();
    let (record, what, form, _) = changes(&d)
        .last()
        .cloned()
        .expect("the cancellation was sent");
    assert_eq!(
        (record, what.as_str(), form["revision"].as_i64()),
        (Some(41), karma::schedules::CANCEL, Some(4)),
        "K83"
    );
    d.click(Role::Button, "One change").unwrap();
    d.pump();
    d.attach();
    let name = d
        .find(Role::TextInput, "Schedule name")
        .expect("the schedule's name");
    d.w().set_field_text(name, "Summer");
    d.pump();
    click_scrolled(&mut d, Role::Button, "Save schedule");
    d.pump();
    let (record, what, form, _) = changes(&d).last().cloned().expect("the schedule was sent");
    assert_eq!(
        (
            record,
            what.as_str(),
            form["name"].as_str(),
            form["range"].as_bool()
        ),
        (None, karma::schedules::SAVE, Some("Summer"), Some(false))
    );
    assert_eq!(
        form["dates"][0],
        json!({"kind": "After", "value": "1d", "timezone": "UTC", "tzdb": {"version": "2026a"}, "gap": "pause", "fold": "first"}),
        "the Cell's time-zone rules pass back as given"
    );
    click_scrolled(&mut d, Role::Button, "Open Rule");
    d.pump();
    d.attach();
    let ed = d.find(Role::TextInput, "Edit").expect("the rule's editor");
    assert_eq!(d.c.w.field_text(ed), Some("@savings"));
}

#[test]
#[ignore = "the old castle's lines have no \"History\": where a rule's history opens is on the parity plan's review list"]
fn a_rules_history_is_asked_while_its_panel_is_open() {
    let (mut d, _life) = castle();
    d.click(Role::Button, "History of Weekly pay").unwrap();
    d.pump();
    let asked = asks(&d, karma::history::HISTORY);
    assert_eq!(asked.len(), 1);
    assert_eq!(
        (
            asked[0].1,
            asked[0].2.follow,
            asked[0].2.form["limit"].as_u64()
        ),
        (Some(11), true, Some(u64::from(karma::history::LIMIT))),
        "K68 changed: on the rule, following the data"
    );
    d.attach();
    assert!(d.find(Role::Label, "Reading Rule history…").is_some());
    let answer =
        json!({"applications": [["2030-01-01 · revision 3 · blocked", "Condition: @stock * 2"]]});
    d.c.bus.push_back(Envelope {
        stamp: 3,
        body: Body::Progress {
            id: asked[0].0,
            progress: Progress {
                partial: Some(Reply::new(Answer(answer))),
                ..Progress::default()
            },
        },
    });
    d.pump();
    d.attach();
    assert!(
        d.find(Role::Label, "2030-01-01 · revision 3 · blocked")
            .is_some()
            && d.find(Role::Label, "Condition: @stock * 2").is_some()
    );
    d.click(Role::Button, "Close history").unwrap();
    d.pump();
    assert!(
        d.c.w
            .store
            .out
            .iter()
            .any(|r| matches!(r, Request::Stop { id } if *id == asked[0].0)),
        "nothing is asked once it closes"
    );
}

#[test]
fn an_editors_suggestions_are_asked_for_the_text_before_the_caret_and_enter_applies_one() {
    let (mut d, _life) = castle();
    d.click(Role::Button, "Create a rule").unwrap();
    d.pump();
    d.attach();
    let condition = d
        .find(Role::TextInput, "Condition")
        .expect("the new rule's condition");
    d.focus = Some(1);
    d.w().set_focus(Some(condition));
    d.text("@bal");
    let asked = asks(&d, karma::suggest::SUGGEST);
    let last = asked.last().expect("suggestions were asked");
    assert_eq!(
        (last.2.form["kind"].as_u64(), last.2.form["text"].as_str()),
        (Some(0), Some("@bal")),
        "K36 changed"
    );
    let answer = json!({"entries": [{"label": "Link · @balance * 2", "text": "@balance * 2", "link": ["kf_x", 5]}, {"label": "@balance · 12", "text": "@balance"}]});
    d.c.bus.push_back(Envelope {
        stamp: 3,
        body: Body::Receipt(Receipt::Done {
            id: last.0,
            result: Ok(Some(Reply::new(Answer(answer)))),
        }),
    });
    d.pump();
    for r in std::mem::take(&mut d.shell) {
        if let lince_wire::ShellRequest::Popup { popup, size, .. } = r {
            match d.items.get_mut(&popup) {
                Some(it) => {
                    (it.pos, it.size, it.level) = ([0.0, karma::SIZE[1] + 8.0], size, Lod::Live)
                }
                None => d.place(popup, [0.0, karma::SIZE[1] + 8.0], size, Lod::Live),
            }
        }
    }
    d.pump();
    d.attach();
    assert!(
        d.find(Role::Button, "Link · @balance * 2").is_some()
            && d.find(Role::Button, "@balance · 12").is_some(),
        "K37–K38"
    );
    d.click(Role::Button, "@balance · 12").unwrap();
    d.pump();
    assert_eq!(d.c.w.field_text(condition), Some("@balance"));
    assert_eq!(d.c.w.focus.map(|f| f.1), Some(condition));
}
