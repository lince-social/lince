mod common;

use common::{receipt, row, setup, snapshot};
use lince_content::bus::{Request, Value};
use lince_content::harness::StageDouble;
use lince_content::rows::Role;
use lince_content::vocab::Lod;
use lince_life::actions::LifeAction;
use lince_life::karma::KarmaDef;
use lince_life::{Kind, Life};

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
    d.place(1, [0.0, 0.0], [980.0, 620.0], Lod::Live);
    d.pump();
    let rule = |id: u64, name: &str, slug: &str, state: &str, cond: &str| {
        row(
            id,
            &[
                ("name", Value::Text(name.into())),
                ("slug", Value::Text(slug.into())),
                ("revision", Value::Int(id as i64)),
                ("rule_state", Value::Text(state.into())),
                ("karma_condition", Value::Text(cond.into())),
                ("karma_threshold", Value::Text(">0".into())),
                ("karma_consequence", Value::Text("@savings".into())),
            ],
        )
    };
    snapshot(
        &mut d,
        SUB,
        1,
        vec![
            rule(
                11,
                "Weekly pay",
                "pay",
                "active",
                "@balance * freq(@weekly)",
            ),
            rule(12, "Rent", "rent", "paused", "@rent"),
            rule(13, "", "", "active", "1"),
        ],
    );
    d.pump();
    d.attach();
    (d, life)
}

fn actions(d: &StageDouble) -> Vec<(Option<u64>, LifeAction, u64)> {
    d.c.w
        .store
        .out
        .iter()
        .filter_map(|r| match r {
            Request::Action { id, record, action } => {
                LifeAction::parse(action).map(|a| (*record, a, *id))
            }
            _ => None,
        })
        .collect()
}

fn has(d: &mut StageDouble, role: Role, name: &str) -> bool {
    d.attach();
    d.find(role, name).is_some()
}

fn point(d: &mut StageDouble, name: &str) {
    d.attach();
    let n = d
        .find(Role::Button, name)
        .unwrap_or_else(|| panic!("{name}"));
    let r = d.node_rect(n).expect("its box");
    d.hover(Some([r[0] + r[2] * 0.5, r[1] + r[3] * 0.5]));
    d.pump();
    d.attach();
}

fn text_in(
    d: &StageDouble,
    n: lince_content::rows::NodeIdx,
) -> Option<lince_content::rows::NodeIdx> {
    if d.c.w.rows.text.contains_key(&n) {
        return Some(n);
    }
    d.c.w.rows.children(n).find_map(|c| text_in(d, c))
}

#[test]
fn rules_come_from_the_live_query_and_the_filter_narrows_them() {
    let (mut d, _life) = castle();
    assert!(
        d.c.w.store.out.iter().any(
            |r| matches!(r, Request::Subscribe { sub: SUB, query, .. } if &**query == "karma rules")
        ),
        "K6"
    );
    assert!(has(&mut d, Role::Button, "Select Weekly pay"));
    assert!(has(&mut d, Role::Button, "Select Rent"));
    assert!(has(&mut d, Role::Button, "Select #13"));
    assert!(
        has(&mut d, Role::Button, "Edit condition for Weekly pay"),
        "K31"
    );
    assert!(
        !has(&mut d, Role::Button, "Resume rule") && !has(&mut d, Role::Button, "Delete Rent"),
        "the actions show only on their line"
    );
    point(&mut d, "Select Rent");
    assert!(has(&mut d, Role::Button, "Resume rule") && has(&mut d, Role::Button, "Delete Rent"));
    assert!(
        !has(&mut d, Role::Button, "Pause rule"),
        "another line's actions stay hidden"
    );
    d.hover(None);
    d.pump();
    assert!(
        !has(&mut d, Role::Button, "Resume rule"),
        "they go with the pointer"
    );
    let f = d.find(Role::TextInput, "Filter rules").expect("the filter");
    d.w().set_field_text(f, "weekly");
    d.pump();
    assert!(has(&mut d, Role::Button, "Select Weekly pay"));
    assert!(!has(&mut d, Role::Button, "Select Rent"));
    d.w().set_field_text(f, "absent");
    d.pump();
    d.attach();
    let select = d.find(Role::Button, "Select all rules").unwrap();
    assert!(d.c.w.rows.semantics[&select].disabled);
    d.click(Role::Button, "Clear rule filter").unwrap();
    d.pump();
    assert!(has(&mut d, Role::Button, "Select Rent"));
    assert!(!has(&mut d, Role::Button, "Clear rule filter"));
    assert!(!d.c.w.rows.semantics[&select].disabled);
    assert_eq!(d.c.w.focus.map(|(_, node)| node), Some(f));
}

#[test]
fn column_help_has_a_click_target_and_switches_without_losing_selected_rules() {
    let (mut d, _) = castle();
    d.click(Role::Button, "Select Rent").unwrap();
    d.pump();
    for label in [
        "Select all rules",
        "Select Rent",
        "About Condition",
        "About Threshold",
        "About Consequence",
    ] {
        let n = d.find(Role::Button, label).unwrap();
        let [_, _, width, height] = d.node_rect(n).unwrap();
        assert!(width >= 24. && height >= 24., "{label} {width} × {height}");
    }
    for (name, prefix) in [
        ("About Condition", "The condition"),
        ("About Threshold", "The threshold"),
        ("About Consequence", "The consequence"),
    ] {
        d.click(Role::Button, name).unwrap();
        d.pump();
        let help = d.find(Role::Label, "Rule column help").unwrap();
        assert!(d.c.w.rows.text[&help].text.starts_with(prefix));
        d.attach();
        let [_, _, width, height] = d.node_rect(help).unwrap();
        assert!(width <= 640. && height >= 40., "{name} {width} × {height}");
    }
    d.resize(1, [360., 620.]);
    d.pump();
    d.attach();
    let help = d.find(Role::Label, "Rule column help").unwrap();
    let [_, _, width, height] = d.node_rect(help).unwrap();
    assert!(width <= 336. && height >= 56., "{width} × {height}");
    d.resize(1, [980., 620.]);
    d.pump();
    d.attach();
    d.click(Role::Button, "About Consequence").unwrap();
    d.pump();
    assert!(!has(&mut d, Role::Label, "Rule column help"));
    assert!(has(&mut d, Role::Button, "Delete selected"));
}

#[test]
fn creating_checks_the_slug_then_sends_the_rule_and_its_receipt_closes_the_row() {
    let (mut d, _life) = castle();
    d.click(Role::Button, "Create a rule").unwrap();
    d.pump();
    d.attach();
    let field = |d: &mut StageDouble, name: &str| {
        d.find(Role::TextInput, name)
            .unwrap_or_else(|| panic!("{name}"))
    };
    for (name, text) in [
        ("Name", "Bonus"),
        ("Slug", "Bonus"),
        ("Condition", "@sales * 0.1"),
        ("Threshold", ">0"),
        ("Consequence", "@bonus"),
    ] {
        let f = field(&mut d, name);
        d.w().set_field_text(f, text);
    }
    d.pump();
    d.click(Role::Button, "Create").unwrap();
    d.pump();
    d.attach();
    assert!(
        d.find(Role::Label, "status")
            .and_then(|n| d.c.w.text_of(n))
            .is_some_and(
                |t| &*t == "Use an optional lowercase slug with letters, numbers, hyphens or dots"
            ),
        "K51"
    );
    let slug = field(&mut d, "Slug");
    d.w().set_field_text(slug, "bonus");
    d.pump();
    d.click(Role::Button, "Create").unwrap();
    d.pump();
    let sent = actions(&d);
    let (record, action, id) = sent.last().cloned().expect("the rule was sent");
    assert_eq!(record, None, "a new rule");
    assert_eq!(
        action,
        LifeAction::SaveRule {
            revision: None,
            name: "Bonus".into(),
            slug: "bonus".into(),
            condition: "@sales * 0.1".into(),
            threshold: ">0".into(),
            consequence: "@bonus".into(),
            links: Default::default()
        }
    );
    receipt(&mut d, 2, id, None);
    d.pump();
    assert!(
        !has(&mut d, Role::Button, "Create"),
        "K53: the new row closes when it is saved"
    );
}

#[test]
fn several_rules_edited_save_at_once_and_a_refusal_keeps_its_draft() {
    let (mut d, _life) = castle();
    d.click(Role::Button, "Edit condition for Weekly pay")
        .unwrap();
    d.pump();
    d.attach();
    let ed = d
        .find(Role::TextInput, "Edit")
        .expect("an editor over the cell");
    d.w().set_field_text(ed, "@balance * 2");
    d.pump();
    d.click(Role::Button, "Edit threshold for Rent").unwrap();
    d.pump();
    d.attach();
    let ed = d.find(Role::TextInput, "Edit").expect("the second editor");
    d.w().set_field_text(ed, ">=10");
    d.pump();
    d.click(Role::Button, "Save").unwrap();
    d.pump();
    let sent = actions(&d);
    assert_eq!(sent.len(), 2, "K32 changed: both edits leave at once");
    let pay = sent
        .iter()
        .find(|s| s.0 == Some(11))
        .expect("Weekly pay's save");
    assert!(
        matches!(&pay.1, LifeAction::SaveRule { revision: Some(11), condition, .. } if &**condition == "@balance * 2"),
        "{:?}",
        pay.1
    );
    let rent = sent.iter().find(|s| s.0 == Some(12)).expect("Rent's save");
    receipt(&mut d, 2, pay.2, None);
    receipt(
        &mut d,
        3,
        rent.2,
        Some("conflict: Rule changed. Refresh before saving."),
    );
    d.pump();
    d.attach();
    assert!(has(&mut d, Role::Button, "Save"), "Rent's draft stays open");
    assert!(
        d.find(Role::Label, "status")
            .and_then(|n| d.c.w.text_of(n))
            .is_some_and(|t| t.contains("Rule changed")),
        "K54: with the reason"
    );
}

#[test]
fn changing_the_selection_invalidates_a_pending_batch_deletion() {
    let (mut d, _life) = castle();
    d.click(Role::Button, "Select Weekly pay").unwrap();
    d.click(Role::Button, "Select #13").unwrap();
    d.pump();
    d.attach();
    d.click(Role::Button, "Delete selected").unwrap();
    d.pump();
    d.attach();
    d.click(Role::Button, "Select #13").unwrap();
    d.pump();
    d.attach();
    d.click(Role::Button, "Delete").unwrap();
    d.pump();
    assert!(actions(&d).iter().all(|a| a.1 != LifeAction::DeleteRule));
    assert!(has(&mut d, Role::Button, "Select Weekly pay"));
    assert!(has(&mut d, Role::Button, "Select #13"));
}

#[test]
fn pausing_and_deleting_ask_first_and_deletions_show_at_once() {
    let (mut d, _life) = castle();
    point(&mut d, "Select Weekly pay");
    d.click(Role::Button, "Pause rule").unwrap();
    d.pump();
    d.attach();
    assert!(
        d.c.w
            .rows
            .semantics
            .iter()
            .any(|(n, s)| s.role == Role::Label
                && d.c.w.rows.is_live(*n)
                && d.c
                    .w
                    .text_of(*n)
                    .is_some_and(|t| t.starts_with("Pause ") && t.ends_with('?'))),
        "the question"
    );
    d.click(Role::Button, "Pause").unwrap();
    d.pump();
    assert!(
        actions(&d)
            .iter()
            .any(|a| matches!(a.1, LifeAction::PauseRule { paused: true, .. }))
    );
    d.click(Role::Button, "Select Weekly pay").unwrap();
    d.click(Role::Button, "Select #13").unwrap();
    d.pump();
    d.attach();
    d.click(Role::Button, "Delete selected").unwrap();
    d.pump();
    d.attach();
    assert!(
        d.c.w
            .rows
            .semantics
            .iter()
            .any(|(n, s)| s.role == Role::Label
                && d.c.w.rows.is_live(*n)
                && d.c.w.text_of(*n).as_deref() == Some("Delete 2 selected rules?"))
    );
    d.click(Role::Button, "Delete").unwrap();
    d.pump();
    let deletes: Vec<_> = actions(&d)
        .into_iter()
        .filter(|a| a.1 == LifeAction::DeleteRule)
        .collect();
    assert_eq!(deletes.len(), 2);
    assert!(
        !has(&mut d, Role::Button, "Select Weekly pay") && !has(&mut d, Role::Button, "Select #13"),
        "hidden at once"
    );
    let pay = deletes
        .iter()
        .find(|a| a.0 == Some(11))
        .expect("Weekly pay's deletion");
    receipt(
        &mut d,
        2,
        pay.2,
        Some(
            "conflict: Cancel the scheduled change to stop its remaining work. Its Rule and outcomes are kept in history.",
        ),
    );
    d.pump();
    assert!(
        has(&mut d, Role::Button, "Select Weekly pay"),
        "back after the refusal"
    );
}

#[test]
fn a_lesson_opens_the_history_of_the_rule_paused() {
    let (mut d, life) = castle();
    assert!(
        !life.karma_open_paused_history(d.w(), 1),
        "nothing paused here yet"
    );
    point(&mut d, "Select Weekly pay");
    d.click(Role::Button, "Pause rule").unwrap();
    d.pump();
    d.attach();
    d.click(Role::Button, "Pause").unwrap();
    d.pump();
    let pause = actions(&d)
        .into_iter()
        .find(|a| matches!(a.1, LifeAction::PauseRule { paused: true, .. }))
        .expect("the pause");
    assert!(
        !life.karma_open_paused_history(d.w(), 1),
        "not before the Cell confirms it"
    );
    receipt(&mut d, 2, pause.2, None);
    d.pump();
    assert!(life.karma_open_paused_history(d.w(), 1));
    d.pump();
    assert!(
        has(&mut d, Role::Group, "Rule history"),
        "the history shows below the rules"
    );
    assert!(has(&mut d, Role::Button, "Close history"));
    assert!(life.karma_open_paused_history(d.w(), 1));
    d.pump();
    assert!(has(&mut d, Role::Group, "Rule history"));
}

#[test]
fn tokens_are_accented_and_typing_re_makes_no_cell() {
    let (mut d, _life) = castle();
    let cell = d
        .find(Role::Button, "Edit condition for Weekly pay")
        .expect("the condition's cell");
    let label = text_in(&d, cell).expect("the cell's text");
    let spans =
        d.c.w
            .rows
            .text
            .get(&label)
            .and_then(|t| t.spans.clone())
            .expect("colour spans");
    let text = "@balance * freq(@weekly)";
    let accented: Vec<&str> = spans.iter().map(|(r, _)| &text[r.clone()]).collect();
    assert_eq!(accented, ["@balance", "@weekly"]);
    assert!(
        spans
            .iter()
            .all(|(_, colour)| *colour == lince_controls::look::ACCENT)
    );
    d.click(Role::Button, "Edit condition for Weekly pay")
        .unwrap();
    d.pump();
    d.attach();
    let ed = d.find(Role::TextInput, "Edit").expect("the editor");
    let rows0 = d.c.w.rows.live.iter().filter(|l| **l).count();
    d.w().set_field_text(ed, "@balance * 2");
    let ran = common::runs(&mut d);
    d.attach();
    assert_eq!(d.find(Role::TextInput, "Edit"), Some(ed), "the same editor");
    assert_eq!(
        d.c.w.rows.live.iter().filter(|l| **l).count(),
        rows0,
        "no row was made or disposed"
    );
    assert!(ran <= 12, "a keystroke ran {ran} computations");
    assert_eq!(
        d.c.w.focus.map(|f| f.1),
        Some(ed),
        "the keyboard stays in the editor"
    );
    d.click(Role::Button, "Edit threshold for Weekly pay")
        .unwrap();
    d.pump();
    d.attach();
    let cell = d
        .find(Role::Button, "Edit condition for Weekly pay")
        .expect("the condition's cell");
    let label = text_in(&d, cell).expect("its text again");
    assert_eq!(
        d.c.w.text_of(label).as_deref(),
        Some("@balance * 2"),
        "K32: the edited text"
    );
}

fn readings_asked(d: &StageDouble) -> Vec<(u64, Option<u64>, String)> {
    d.c.w
        .store
        .out
        .iter()
        .filter_map(|r| match r {
            Request::Run { id, record, spec } => match lince_life::runs::LifeRun::parse(spec) {
                Some(lince_life::runs::LifeRun::Reading { source }) => {
                    Some((*id, *record, source.to_string()))
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn label(d: &mut StageDouble, name: &str) -> Option<String> {
    d.attach();
    d.find(Role::Label, name)
        .and_then(|n| d.c.w.text_of(n))
        .map(|t| t.to_string())
}

#[test]
fn pointing_at_a_field_shows_its_readings_and_they_follow_until_the_pointer_leaves() {
    use lince_content::bus::{Body, Envelope, Progress, Receipt, Reply};
    use lince_life::runs::Reading;
    let (mut d, _life) = castle();
    let cell = d
        .find(Role::Button, "Edit condition for Weekly pay")
        .expect("the condition's cell");
    let r = d.node_rect(cell).expect("its box");
    let over = [r[0] + r[2] * 0.5, r[1] + r[3] * 0.5];
    d.hover(Some(over));
    d.hover(None);
    d.w().run_timers(u64::MAX);
    d.pump();
    assert!(readings_asked(&d).is_empty(), "a pass starts no reading");
    d.hover(Some(over));
    assert!(readings_asked(&d).is_empty(), "not before the dwell");
    d.w().run_timers(u64::MAX);
    d.pump();
    let asked = readings_asked(&d);
    assert_eq!(
        asked
            .iter()
            .map(|a| (a.1, a.2.as_str()))
            .collect::<Vec<_>>(),
        [(Some(11), "freq(@weekly)")]
    );
    let named: Vec<(u64, Option<u64>, lince_life::runs::Ask)> =
        d.c.w
            .store
            .out
            .iter()
            .filter_map(|r| match r {
                Request::Run { id, record, spec } => match lince_life::runs::LifeRun::parse(spec) {
                    Some(lince_life::runs::LifeRun::Ask(a))
                        if &*a.what == lince_life::karma::hint::NAMES =>
                    {
                        Some((*id, *record, a))
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect();
    assert_eq!(
        named.len(),
        1,
        "one question names every token of the field"
    );
    assert_eq!(
        (named[0].1, named[0].2.follow, named[0].2.form.clone()),
        (
            Some(11),
            true,
            serde_json::json!({"field": 0, "tokens": ["@balance", "@weekly"]})
        ),
        "K49: asked on the rule"
    );
    assert_eq!(
        label(&mut d, "What @balance names").as_deref(),
        Some("@balance: Loading reading…"),
        "K45"
    );
    assert_eq!(
        label(&mut d, "Reading of freq(@weekly)").as_deref(),
        Some("Loading reading…")
    );
    let names = serde_json::json!({"names": [{"kind": "record", "head": "Balance", "quantity": "40"}, {"kind": "frequency", "status": "paused"}]});
    d.c.bus.push_back(Envelope {
        stamp: 4,
        body: Body::Progress {
            id: named[0].0,
            progress: Progress {
                partial: Some(Reply::new(lince_life::runs::Answer(names))),
                ..Progress::default()
            },
        },
    });
    d.pump();
    assert_eq!(
        label(&mut d, "What @balance names").as_deref(),
        Some("@balance: Balance · Current quantity: 40")
    );
    assert_eq!(
        label(&mut d, "What @weekly names").as_deref(),
        Some("@weekly: Frequency: paused · no scheduled beat")
    );
    let value = |d: &mut StageDouble, id: u64, v: Option<&str>| {
        d.c.bus.push_back(Envelope {
            stamp: 5,
            body: Body::Progress {
                id,
                progress: Progress {
                    partial: Some(Reply::new(Reading {
                        value: v.map(Into::into),
                    })),
                    ..Progress::default()
                },
            },
        });
        common::runs(d)
    };
    let ran = value(&mut d, asked[0].0, Some("1"));
    assert!(ran <= 2, "a value ran {ran} computations");
    assert_eq!(
        label(&mut d, "Reading of freq(@weekly)").as_deref(),
        Some("freq(@weekly): 1")
    );
    value(&mut d, asked[0].0, None);
    assert_eq!(
        label(&mut d, "Reading of freq(@weekly)").as_deref(),
        Some("freq(@weekly): No reading")
    );
    d.c.bus.push_back(Envelope {
        stamp: 6,
        body: Body::Receipt(Receipt::Done {
            id: asked[0].0,
            result: Err("forbidden: Record unavailable or not readable".into()),
        }),
    });
    d.pump();
    assert_eq!(
        label(&mut d, "Reading of freq(@weekly)").as_deref(),
        Some("freq(@weekly): Record unavailable or not readable")
    );
    d.hover(None);
    let stops: Vec<u64> =
        d.c.w
            .store
            .out
            .iter()
            .filter_map(|r| {
                if let Request::Stop { id } = r {
                    Some(*id)
                } else {
                    None
                }
            })
            .collect();
    assert_eq!(
        stops,
        vec![named[0].0],
        "the names' question is stopped; the refused reading had ended"
    );
    assert_eq!(
        label(&mut d, "What @balance names"),
        None,
        "the hint is gone"
    );
    assert_eq!(d.w().run_state(named[0].0), None);
    let cell = d
        .find(Role::Button, "Edit threshold for Weekly pay")
        .expect("the threshold's cell");
    let r = d.node_rect(cell).expect("its box");
    d.hover(Some([r[0] + r[2] * 0.5, r[1] + r[3] * 0.5]));
    d.w().run_timers(u64::MAX);
    d.pump();
    assert_eq!(readings_asked(&d).len(), 1, "nothing new");
}

#[test]
fn filtered_batch_commands_only_change_visible_rules_and_report_hidden_selection() {
    let (mut d, _) = castle();
    d.click(Role::Button, "Select Rent").unwrap();
    let f = d.find(Role::TextInput, "Filter rules").unwrap();
    d.w().set_field_text(f, "weekly");
    d.pump();
    assert!(!has(&mut d, Role::Button, "Delete selected"));
    let summary = d.find(Role::Label, "Rule summary").unwrap();
    assert!(
        d.c.w
            .text_of(summary)
            .unwrap()
            .contains("1 selected outside this filter")
    );
    d.click(Role::Button, "Select all rules").unwrap();
    d.pump();
    assert!(has(&mut d, Role::Button, "Delete selected"));
    assert!(
        d.c.w
            .text_of(summary)
            .unwrap()
            .contains("1 selected · 1 selected outside")
    );
    d.click(Role::Button, "Select all rules").unwrap();
    d.pump();
    assert!(!has(&mut d, Role::Button, "Delete selected"));
    d.click(Role::Button, "Clear rule filter").unwrap();
    d.pump();
    assert!(d.c.w.text_of(summary).unwrap().ends_with("1 selected"));
    assert!(actions(&d).is_empty());
}
