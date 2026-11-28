//! The Karma Castle's rule table on the stage double (parity K, round 1): rows from the live query,
//! the filter, creating, editing several rules, pausing and deleting after a question — each change
//! shown at once and answered by its own receipt.

mod common;

use common::{receipt, row, setup, snapshot};
use lince_content::bus::{Request, Value};
use lince_content::harness::StageDouble;
use lince_content::rows::Role;
use lince_content::vocab::Lod;
use lince_tools_life::actions::LifeAction;
use lince_tools_life::karma::KarmaDef;
use lince_tools_life::{Kind, Life};

const SUB: u32 = 80;

fn castle() -> (StageDouble, Life) {
    let (mut d, life, _clock) = setup();
    d.w().add_item(1, "Karma", life.builder(Kind::Karma(KarmaDef { sub: SUB, ..Default::default() })));
    d.place(1, [0.0, 0.0], [980.0, 620.0], Lod::Live);
    d.pump();
    let rule = |id: u64, name: &str, slug: &str, state: &str, cond: &str| {
        row(id, &[
            ("name", Value::Text(name.into())),
            ("slug", Value::Text(slug.into())),
            ("revision", Value::Int(id as i64)),
            ("rule_state", Value::Text(state.into())),
            ("karma_condition", Value::Text(cond.into())),
            ("karma_threshold", Value::Text(">0".into())),
            ("karma_consequence", Value::Text("@savings".into())),
        ])
    };
    snapshot(&mut d, SUB, 1, vec![rule(11, "Weekly pay", "pay", "active", "@balance * freq(@weekly)"), rule(12, "Rent", "rent", "paused", "@rent"), rule(13, "", "", "active", "1")]);
    d.pump();
    d.attach();
    (d, life)
}

/// The Life actions sent so far, with the Record each was sent on.
fn actions(d: &StageDouble) -> Vec<(Option<u64>, LifeAction, u64)> {
    d.c.w.store.out.iter().filter_map(|r| match r {
        Request::Action { id, record, action } => LifeAction::parse(action).map(|a| (*record, a, *id)),
        _ => None,
    }).collect()
}

fn has(d: &mut StageDouble, role: Role, name: &str) -> bool {
    d.attach();
    d.find(role, name).is_some()
}

#[test]
fn rules_come_from_the_live_query_and_the_filter_narrows_them() {
    let (mut d, _life) = castle();
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub: SUB, query, .. } if &**query == "karma rules")), "K6");
    // K16: a box per rule named by its label (the name, else the slug, else the id).
    assert!(has(&mut d, Role::Button, "Select Weekly pay"));
    assert!(has(&mut d, Role::Button, "Select Rent"));
    assert!(has(&mut d, Role::Button, "Select #13"));
    assert!(has(&mut d, Role::Button, "Edit condition for Weekly pay"), "K31");
    // A paused rule offers "Resume rule" (K19–K20).
    assert!(has(&mut d, Role::Button, "Resume rule"));
    // K25: the filter keeps rules whose name, slug or fields contain the text.
    let f = d.find(Role::TextInput, "Filter rules").expect("the filter");
    d.w().set_field_text(f, "weekly");
    d.pump();
    assert!(has(&mut d, Role::Button, "Select Weekly pay"));
    assert!(!has(&mut d, Role::Button, "Select Rent"));
}

#[test]
fn creating_checks_the_slug_then_sends_the_rule_and_its_receipt_closes_the_row() {
    let (mut d, _life) = castle();
    d.click(Role::Button, "Create a rule").unwrap();
    d.pump();
    d.attach();
    let field = |d: &mut StageDouble, name: &str| d.find(Role::TextInput, name).unwrap_or_else(|| panic!("{name}"));
    for (name, text) in [("Name", "Bonus"), ("Slug", "Bonus"), ("Condition", "@sales * 0.1"), ("Threshold", ">0"), ("Consequence", "@bonus")] {
        let f = field(&mut d, name);
        d.w().set_field_text(f, text);
    }
    d.pump();
    d.click(Role::Button, "Create").unwrap();
    d.pump();
    d.attach();
    assert!(d.find(Role::Label, "status").and_then(|n| d.c.w.text_of(n)).is_some_and(|t| &*t == "Use an optional lowercase slug with letters, numbers, hyphens or dots"), "K51");
    let slug = field(&mut d, "Slug");
    d.w().set_field_text(slug, "bonus");
    d.pump();
    d.click(Role::Button, "Create").unwrap();
    d.pump();
    let sent = actions(&d);
    let (record, action, id) = sent.last().cloned().expect("the rule was sent");
    assert_eq!(record, None, "a new rule");
    assert_eq!(action, LifeAction::SaveRule { revision: None, name: "Bonus".into(), slug: "bonus".into(), condition: "@sales * 0.1".into(), threshold: ">0".into(), consequence: "@bonus".into() });
    receipt(&mut d, 2, id, None);
    d.pump();
    assert!(!has(&mut d, Role::Button, "Create"), "K53: the new row closes when it is saved");
}

#[test]
fn several_rules_edited_save_at_once_and_a_refusal_keeps_its_draft() {
    let (mut d, _life) = castle();
    d.click(Role::Button, "Edit condition for Weekly pay").unwrap();
    d.pump();
    d.attach();
    let ed = d.find(Role::TextInput, "Edit").expect("an editor over the cell");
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
    let pay = sent.iter().find(|s| s.0 == Some(11)).expect("Weekly pay's save");
    assert!(matches!(&pay.1, LifeAction::SaveRule { revision: Some(11), condition, .. } if &**condition == "@balance * 2"), "{:?}", pay.1);
    let rent = sent.iter().find(|s| s.0 == Some(12)).expect("Rent's save");
    receipt(&mut d, 2, pay.2, None);
    receipt(&mut d, 3, rent.2, Some("conflict: Rule changed. Refresh before saving."));
    d.pump();
    d.attach();
    assert!(has(&mut d, Role::Button, "Save"), "Rent's draft stays open");
    assert!(d.find(Role::Label, "status").and_then(|n| d.c.w.text_of(n)).is_some_and(|t| t.contains("Rule changed")), "K54: with the reason");
}

#[test]
fn pausing_and_deleting_ask_first_and_deletions_show_at_once() {
    let (mut d, _life) = castle();
    // K60, K64.
    d.click(Role::Button, "Pause rule").unwrap();
    d.pump();
    d.attach();
    assert!(d.c.w.rows.semantics.iter().any(|(n, s)| s.role == Role::Label && d.c.w.rows.is_live(*n) && d.c.w.text_of(*n).is_some_and(|t| t.starts_with("Pause ") && t.ends_with('?'))), "the question");
    d.click(Role::Button, "Pause").unwrap();
    d.pump();
    assert!(actions(&d).iter().any(|a| matches!(a.1, LifeAction::PauseRule { paused: true, .. })));
    // K62, K66 changed: two selected rules deleted together, each hidden at once.
    d.click(Role::Button, "Select Weekly pay").unwrap();
    d.click(Role::Button, "Select #13").unwrap();
    d.pump();
    d.attach();
    d.click(Role::Button, "Delete selected").unwrap();
    d.pump();
    d.attach();
    assert!(d.c.w.rows.semantics.iter().any(|(n, s)| s.role == Role::Label && d.c.w.rows.is_live(*n) && d.c.w.text_of(*n).as_deref() == Some("Delete 2 selected rules?")));
    d.click(Role::Button, "Delete").unwrap();
    d.pump();
    let deletes: Vec<_> = actions(&d).into_iter().filter(|a| a.1 == LifeAction::DeleteRule).collect();
    assert_eq!(deletes.len(), 2);
    assert!(!has(&mut d, Role::Button, "Select Weekly pay") && !has(&mut d, Role::Button, "Select #13"), "hidden at once");
    // A refusal brings one back with its reason.
    let pay = deletes.iter().find(|a| a.0 == Some(11)).expect("Weekly pay's deletion");
    receipt(&mut d, 2, pay.2, Some("conflict: Cancel the scheduled change to stop its remaining work. Its Rule and outcomes are kept in history."));
    d.pump();
    assert!(has(&mut d, Role::Button, "Select Weekly pay"), "back after the refusal");
}

#[test]
fn tokens_are_accented_and_typing_re_makes_no_cell() {
    let (mut d, _life) = castle();
    // K18: each "@name" token of a field is in the accent colour, as spans of the cell's one label.
    let cell = d.find(Role::Button, "Edit condition for Weekly pay").expect("the condition's cell");
    let label = d.c.w.rows.children(cell).next().expect("the cell's text");
    let spans = d.c.w.rows.text.get(&label).and_then(|t| t.spans.clone()).expect("colour spans");
    let text = "@balance * freq(@weekly)";
    let accented: Vec<&str> = spans.iter().map(|(r, _)| &text[r.clone()]).collect();
    assert_eq!(accented, ["@balance", "@weekly"]);
    assert!(spans.iter().all(|(_, colour)| *colour == lince_controls::look::ACCENT));
    // K31: the editor opens over the cell; typing keeps that editor (its caret and the keyboard)
    // and re-makes no cell: one memo per visible row and the draft's own readers run.
    d.click(Role::Button, "Edit condition for Weekly pay").unwrap();
    d.pump();
    d.attach();
    let ed = d.find(Role::TextInput, "Edit").expect("the editor");
    let rows0 = d.c.w.rows.live.iter().filter(|l| **l).count();
    d.w().set_field_text(ed, "@balance * 2");
    let ran = common::runs(&mut d);
    d.attach();
    assert_eq!(d.find(Role::TextInput, "Edit"), Some(ed), "the same editor");
    assert_eq!(d.c.w.rows.live.iter().filter(|l| **l).count(), rows0, "no row was made or disposed");
    assert!(ran <= 10, "a keystroke ran {ran} computations");
    assert_eq!(d.c.w.focus.map(|f| f.1), Some(ed), "the keyboard stays in the editor");
    // The other cells of the edited rule show its draft; the editor closes when another opens.
    d.click(Role::Button, "Edit threshold for Weekly pay").unwrap();
    d.pump();
    d.attach();
    let cell = d.find(Role::Button, "Edit condition for Weekly pay").expect("the condition's cell");
    let label = d.c.w.rows.children(cell).next().expect("its text again");
    assert_eq!(d.c.w.text_of(label).as_deref(), Some("@balance * 2"), "K32: the edited text");
}
