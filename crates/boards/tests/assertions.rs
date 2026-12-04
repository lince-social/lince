//! The assertion editor (E1–E48) and the assertion view (A1–A45) through the stage double and the
//! test protocol. Assertion rows and completions are fed as the backend's query answers; actions
//! go through the boards' outbox, whose receipts the tests give (DECISIONS C1, C2).

mod common;

use common::{patch, row, snapshot};
use lince_boards::assertions::editor::EditorDef;
use lince_boards::assertions::view::{
    EDIT_QUERY, MOVED, MULTIPLE, NO_CHOICES, OPEN_RECORD, ViewDef,
};
use lince_boards::outbox::Action;
use lince_boards::{Boards, Kind};
use lince_content::bus::{Request, Row, Value};
use lince_content::harness::{StageDouble, Wait};
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, Role};
use lince_content::text::keys::keysym;
use lince_content::vocab::Lod;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const RECORD: u64 = 7;
const ROWS: u32 = 60;
const COMPLETE: u32 = 61;
const VIEW: u32 = 70;

fn t(s: &str) -> Value {
    Value::Text(s.into())
}

fn assertion(
    key: u64,
    predicate: &str,
    id: &str,
    target: Option<&str>,
    amount: Option<&str>,
) -> Row {
    let mut v = vec![
        ("predicate", t(predicate)),
        ("predicate_id", t(id)),
        ("role", t("ordinary")),
    ];
    if let Some(x) = target {
        v.push(("target", t(x)));
    }
    if let Some(q) = amount {
        v.push(("amount", t(q)));
    }
    row(key, &v)
}

fn count(d: &StageDouble, role: Role, name: &str) -> usize {
    d.c.access
        .as_ref()
        .map_or(0, |a| a.find_all(role, name).len())
}

fn field_text(d: &StageDouble, role: Role, name: &str) -> String {
    let n = d.find(role, name).expect("the field");
    d.c.w.field_text(n).unwrap_or_default().to_string()
}

fn editor(d: &mut StageDouble, b: &Boards, editable: bool) {
    let def = EditorDef {
        record: RECORD,
        sub: ROWS,
        completion: COMPLETE,
        editable,
    };
    d.w()
        .add_item(1, "Assertions", b.builder(Kind::AssertionEditor(def)));
    d.place(1, [0.0, 0.0], [520.0, 600.0], Lod::Live);
    d.pump();
    d.attach();
    snapshot(
        d,
        ROWS,
        1,
        vec![
            assertion(101, "planned", "c_1", None, None),
            assertion(102, "depends-on", "c_2", Some("project"), None),
        ],
    );
    d.pump();
}

/// Types `s` into the input through the input-method commit path and presses Enter.
fn enter(d: &mut StageDouble, s: &str) {
    d.click(Role::TextInput, "Assertions").unwrap();
    d.text(s);
    d.press(keysym::RETURN);
}

fn last_action(b: &Boards) -> (u64, Action) {
    b.outbox().pending().last().cloned().expect("an action")
}

#[test]
fn chips_show_the_records_assertions_and_follow_renames_in_place() {
    let (mut d, b) = common::setup();
    editor(&mut d, &b, true);
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub: ROWS, query, .. } if &**query == "assertions of record 7")));
    d.wait(Wait::Visible(Role::Label, "Assertions".into()), 3)
        .unwrap();
    d.wait(Wait::Visible(Role::Label, "#planned".into()), 3)
        .unwrap();
    d.wait(Wait::Visible(Role::Label, "#depends-on @project".into()), 3)
        .unwrap();
    assert_eq!(count(&d, Role::Button, "Remove this assertion"), 2);
    let chip = d.find(Role::Label, "#depends-on @project").unwrap();
    assert_eq!(d.readable(chip).verdict, Ok(()));
    patch(&mut d, ROWS, 1, 2, 102, "target", t("projet"));
    let runs = common::runs(&mut d);
    assert_eq!(
        d.find(Role::Label, "#depends-on @projet"),
        Some(chip),
        "the same chip, its text updated"
    );
    assert!(
        runs <= 2,
        "a renamed target ran {runs} computations: the chip's text, nothing else"
    );
}

#[test]
fn an_entry_becomes_chips_at_once_and_a_refusal_returns_only_what_it_refused() {
    let (mut d, b) = common::setup();
    editor(&mut d, &b, true);
    enter(&mut d, "#cost: 12.5 @kg, #unknown");
    d.wait(Wait::Visible(Role::Label, "#cost: 12.5 @kg".into()), 3)
        .unwrap();
    d.wait(Wait::Visible(Role::Label, "#unknown".into()), 3)
        .unwrap();
    assert_eq!(field_text(&d, Role::TextInput, "Assertions"), "");
    let sent = b.outbox().take();
    assert_eq!(sent.len(), 2);
    assert!(
        matches!(&sent[0].1, Action::Assert { record: RECORD, concept, amount: Some(q), unit: Some(u), .. } if &**concept == "cost" && &**q == "12.5" && &**u == "kg"),
        "the exact amount, as typed: {:?}",
        sent[0].1
    );
    common::receipt(&mut d, 900, sent[0].0, None);
    common::ops(
        &mut d,
        ROWS,
        1,
        2,
        3,
        vec![lince_content::bus::ListOp::Insert {
            at: 0,
            key: 103,
            row: Some(Box::new(assertion(103, "cost", "c_3", None, Some("12.5")))),
        }],
    );
    d.pump();
    assert_eq!(
        count(&d, Role::Label, "#cost: 12.5"),
        1,
        "the row's chip (its unit name is the row's)"
    );
    common::receipt(&mut d, 900, sent[1].0, Some("Unknown assertion"));
    d.pump();
    d.wait(Wait::Absent(Role::Label, "#unknown".into()), 3)
        .unwrap();
    assert_eq!(field_text(&d, Role::TextInput, "Assertions"), "#unknown");
    d.wait(
        Wait::Value(Role::Label, "notice".into(), "Unknown assertion".into()),
        3,
    )
    .unwrap();
    enter(&mut d, ", #a, #b");
    assert_eq!(
        b.outbox().pending().len(),
        3,
        "#unknown, #a and #b all sent"
    );
}

#[test]
fn syntax_errors_keep_the_text_and_name_the_problem() {
    let (mut d, b) = common::setup();
    editor(&mut d, &b, true);
    enter(&mut d, "#cost:");
    d.wait(
        Wait::Value(
            Role::Label,
            "notice".into(),
            "Enter a quantity after :".into(),
        ),
        3,
    )
    .unwrap();
    assert_eq!(field_text(&d, Role::TextInput, "Assertions"), "#cost:");
    assert!(b.outbox().pending().is_empty(), "nothing sent");
    let input = d.find(Role::TextInput, "Assertions").unwrap();
    d.w().set_field_text(input, "");
    d.press(keysym::RETURN);
    assert!(b.outbox().pending().is_empty());
}

#[test]
fn removing_is_shown_at_once_and_a_refusal_brings_the_chip_back() {
    let (mut d, b) = common::setup();
    editor(&mut d, &b, true);
    d.click(Role::Button, "Remove this assertion").unwrap();
    assert_eq!(count(&d, Role::Button, "Remove this assertion"), 1);
    let (id, a) = last_action(&b);
    let removed = match a {
        Action::Retract {
            record: RECORD,
            assertion,
        } => assertion,
        other => panic!("{other:?}"),
    };
    assert!(removed == 101 || removed == 102);
    common::receipt(&mut d, 900, id, Some("This assertion is not writable"));
    d.pump();
    assert_eq!(count(&d, Role::Button, "Remove this assertion"), 2);
    d.wait(
        Wait::Value(
            Role::Label,
            "notice".into(),
            "This assertion is not writable".into(),
        ),
        3,
    )
    .unwrap();
}

#[test]
fn completion_follows_the_word_at_the_caret() {
    let (mut d, b) = common::setup();
    editor(&mut d, &b, true);
    d.click(Role::TextInput, "Assertions").unwrap();
    d.text("#dep");
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub: COMPLETE, query, demand } if &**query == "complete concepts: dep" && demand.window == (0..12))));
    snapshot(
        &mut d,
        COMPLETE,
        1,
        vec![
            row(
                900,
                &[
                    ("name", t("depends-on")),
                    ("original_name", t("depends-on")),
                    ("concept_id", t("c_2")),
                ],
            ),
            row(
                901,
                &[
                    ("name", t("deputy")),
                    ("original_name", t("deputado")),
                    ("concept_id", t("c_9")),
                ],
            ),
        ],
    );
    d.pump();
    d.wait(
        Wait::Visible(Role::Button, "#depends-on · depends-on · c_2".into()),
        3,
    )
    .unwrap();
    d.wait(
        Wait::Visible(Role::Button, "#deputy · deputado · c_9".into()),
        3,
    )
    .unwrap();
    d.press(keysym::DOWN);
    d.press(keysym::UP);
    d.press(keysym::RETURN);
    assert_eq!(
        field_text(&d, Role::TextInput, "Assertions"),
        "#depends-on ^c_2 ",
        "the suggestion and a space"
    );
    d.wait(
        Wait::Absent(Role::Button, "#deputy · deputado · c_9".into()),
        3,
    )
    .unwrap();
    assert!(
        b.outbox().pending().is_empty(),
        "taking a completion sends nothing"
    );
    d.text("@pro");
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub: COMPLETE, query, .. } if &**query == "complete records: pro")));
    snapshot(
        &mut d,
        COMPLETE,
        2,
        vec![row(
            910,
            &[("slug", t("project")), ("head", t("The project"))],
        )],
    );
    d.pump();
    d.wait(
        Wait::Visible(Role::Button, "@project · The project".into()),
        3,
    )
    .unwrap();
    d.press(keysym::ESCAPE);
    d.wait(
        Wait::Absent(Role::Button, "@project · The project".into()),
        3,
    )
    .unwrap();
    d.text("j");
    d.pump();
    snapshot(
        &mut d,
        COMPLETE,
        3,
        vec![row(
            910,
            &[("slug", t("project")), ("head", t("The project"))],
        )],
    );
    d.pump();
    d.press(keysym::TAB);
    assert_eq!(
        field_text(&d, Role::TextInput, "Assertions"),
        "#depends-on ^c_2 @project "
    );
    d.press(keysym::RETURN);
    assert!(
        matches!(last_action(&b).1, Action::Assert { pinned: Some(p), target: Some(t), .. } if &*p == "c_2" && &*t == "project")
    );
}

#[test]
fn a_read_only_editor_lists_its_assertions() {
    let (mut d, b) = common::setup();
    editor(&mut d, &b, false);
    d.wait(
        Wait::Value(
            Role::Label,
            "Assertions".into(),
            "#planned\n#depends-on → project".into(),
        ),
        3,
    )
    .unwrap();
    assert!(d.find(Role::TextInput, "Assertions").is_none());
}

fn rec(r: u64, head: &str, assertions: &str) -> Row {
    row(r, &[("head", t(head)), ("assertions", t(assertions))])
}

fn rank(q: &str) -> String {
    format!(
        r#"[{{"uid":"a_{q}","role":"ordinary","predicate":"rank","predicate_uid":"c_10","object":null,"uri":null,"quantity":"{q}","unit":null}},{{"uid":"a_t","role":"ordinary","predicate":"likes","predicate_uid":"c_11","object":"r_9","uri":null,"quantity":null,"unit":null}}]"#
    )
}

fn view(d: &mut StageDouble, b: &Boards) {
    let def = ViewDef {
        sub: VIEW,
        query: Arc::from("Assertion list"),
        chosen: None,
    };
    d.w()
        .add_item(2, "Assertion Castle", b.builder(Kind::AssertionView(def)));
    d.place(2, [0.0, 0.0], [900.0, 680.0], Lod::Live);
    d.pump();
    d.attach();
}

fn row_order(d: &StageDouble, titles: &[&str]) -> Vec<String> {
    let mut v: Vec<(f32, String)> = titles
        .iter()
        .filter_map(|s| {
            d.find(Role::Button, s)
                .and_then(|n| d.node_rect(n))
                .map(|r| (r[1], s.to_string()))
        })
        .collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v.into_iter().map(|x| x.1).collect()
}

fn topmost(d: &StageDouble, role: Role, name: &str) -> NodeIdx {
    let all =
        d.c.access
            .as_ref()
            .map(|a| a.find_all(role, name))
            .unwrap_or_default();
    all.into_iter()
        .filter(|n| d.visible(*n))
        .min_by(|a, b| d.node_rect(*a).unwrap()[1].total_cmp(&d.node_rect(*b).unwrap()[1]))
        .expect("visible")
}

#[test]
fn the_view_orders_by_the_chosen_assertion_and_renumbers_at_once() {
    let (mut d, b) = common::setup();
    view(&mut d, &b);
    d.wait(Wait::Visible(Role::Label, "Assertion Castle".into()), 3)
        .unwrap();
    d.wait(Wait::Visible(Role::Button, "Protein".into()), 3)
        .unwrap();
    d.wait(Wait::Visible(Role::Button, "Choose assertion".into()), 3)
        .unwrap();
    d.wait(
        Wait::Value(
            Role::Label,
            "status".into(),
            "Connecting · 0 Records".into(),
        ),
        3,
    )
    .unwrap();
    snapshot(
        &mut d,
        VIEW,
        1,
        vec![
            rec(1, "Alpha", &rank("3")),
            rec(2, "Beta", &rank("1")),
            rec(3, "Gamma", "[]"),
            rec(4, "Delta", &rank("2.0")),
        ],
    );
    d.pump();
    assert_eq!(
        row_order(&d, &["Alpha", "Beta", "Gamma", "Delta"]),
        ["Alpha", "Beta", "Gamma", "Delta"]
    );
    d.wait(
        Wait::Value(Role::Label, "status".into(), "Live · 4 Records".into()),
        3,
    )
    .unwrap();
    d.click(Role::Button, "Choose assertion").unwrap();
    d.wait(Wait::Visible(Role::Button, "#rank".into()), 3)
        .unwrap();
    assert!(d.find(Role::Button, "#likes").is_none());
    d.click(Role::Button, "#rank").unwrap();
    let chooser = d.find(Role::Button, "Choose assertion").unwrap();
    assert_eq!(d.c.w.text_of(chooser).as_deref(), Some("#rank ▾"));
    assert_eq!(
        row_order(&d, &["Alpha", "Beta", "Gamma", "Delta"]),
        ["Beta", "Delta", "Alpha", "Gamma"]
    );
    d.wait(Wait::Visible(Role::Label, "#rank: 2.0".into()), 3)
        .unwrap();
    d.wait(Wait::Visible(Role::Label, "#rank: —".into()), 3)
        .unwrap();
    let gamma = d.find(Role::Button, "Gamma").unwrap();
    d.w().set_focus(Some(gamma));
    d.press_key(
        keysym::UP,
        lince_content::vocab::Mods(lince_content::vocab::Mods::ALT),
    );
    assert_eq!(
        row_order(&d, &["Alpha", "Beta", "Gamma", "Delta"]),
        ["Beta", "Delta", "Gamma", "Alpha"]
    );
    d.wait(Wait::Value(Role::Label, "status".into(), MOVED.into()), 3)
        .unwrap();
    d.click(Role::Button, "Renumber 4 Records").unwrap();
    let sent = b.outbox().take();
    let numbers: Vec<(u64, u32)> = sent
        .iter()
        .map(|(_, a)| match a {
            Action::Number {
                record,
                concept,
                position,
            } if &**concept == "c_10" => (*record, *position),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(numbers, [(2, 1), (4, 2), (3, 3), (1, 4)]);
    d.wait(Wait::Visible(Role::Label, "#rank: 3".into()), 3)
        .unwrap();
    assert_eq!(
        count(&d, Role::Label, "#rank: —"),
        0,
        "Gamma shows its number before the backend answers"
    );
    common::receipt(
        &mut d,
        900,
        sent[3].0,
        Some("This assertion is not writable"),
    );
    d.pump();
    d.wait(
        Wait::Visible(Role::Label, "This assertion is not writable".into()),
        3,
    )
    .unwrap();
    d.wait(
        Wait::Value(
            Role::Label,
            "status".into(),
            "3 of 4 renumbered · 1 refused".into(),
        ),
        3,
    )
    .unwrap();
}

#[test]
fn ordering_refusals_and_an_empty_chooser_are_named() {
    let (mut d, b) = common::setup();
    view(&mut d, &b);
    snapshot(&mut d, VIEW, 1, vec![rec(1, "Alpha", "[]")]);
    d.pump();
    d.click(Role::Button, "Choose assertion").unwrap();
    d.wait(Wait::Visible(Role::Label, NO_CHOICES.into()), 3)
        .unwrap();
    let two = r#"[{"uid":"a_1","role":"ordinary","predicate":"rank","predicate_uid":"c_10","object":null,"uri":null,"quantity":"1","unit":null},{"uid":"a_2","role":"ordinary","predicate":"rank","predicate_uid":"c_10","object":null,"uri":null,"quantity":"2","unit":null}]"#;
    patch(&mut d, VIEW, 1, 1, 1, "assertions", t(two));
    d.pump();
    d.click(Role::Button, "#rank").unwrap();
    d.wait(
        Wait::Value(Role::Label, "status".into(), MULTIPLE.into()),
        3,
    )
    .unwrap();
    assert!(
        d.find(Role::Button, "Renumber 1 Records").is_none(),
        "Renumber is hidden"
    );
}

#[test]
fn titles_open_records_and_protein_edits_the_query_through_events() {
    let (mut d, b) = common::setup();
    view(&mut d, &b);
    let opened: Rc<RefCell<Vec<u64>>> = Rc::default();
    let edited: Rc<RefCell<Vec<u32>>> = Rc::default();
    let (o2, e2) = (opened.clone(), edited.clone());
    let (or, eq) = (
        d.w().rt.event_name(OPEN_RECORD),
        d.w().rt.event_name(EDIT_QUERY),
    );
    d.w().listen(or, move |_, m| {
        o2.borrow_mut()
            .extend(m.payload.downcast_ref::<u64>().copied())
    });
    d.w().listen(eq, move |_, m| {
        e2.borrow_mut()
            .extend(m.payload.downcast_ref::<u32>().copied())
    });
    snapshot(
        &mut d,
        VIEW,
        1,
        vec![rec(1, "Alpha", "[]"), rec(2, "Beta", "[]")],
    );
    d.pump();
    d.click(Role::Button, "Beta").unwrap();
    assert_eq!(*opened.borrow(), [2]);
    d.click(Role::Button, "Protein").unwrap();
    assert_eq!(*edited.borrow(), [2]);
}

#[test]
fn a_thousand_records_are_one_list_of_the_rows_in_view() {
    let (mut d, b) = common::setup();
    view(&mut d, &b);
    snapshot(
        &mut d,
        VIEW,
        1,
        (1..=1000u64)
            .map(|r| rec(r, &format!("Record {r}"), "[]"))
            .collect(),
    );
    d.pump();
    d.wait(
        Wait::Value(Role::Label, "status".into(), "Live · 1000 Records".into()),
        3,
    )
    .unwrap();
    let built = count(&d, Role::Label, "↕");
    assert!(
        built > 5 && built < 120,
        "only the rows near the view exist: {built}"
    );
    let first = topmost(&d, Role::Button, "Record 1");
    assert!(d.visible(first));
}

/// Moves the keyboard from the input to the last chip's "×" (Shift+Tab), where Ctrl+Z works.
fn focus_last_chip(d: &mut StageDouble) {
    d.click(Role::TextInput, "Assertions").unwrap();
    d.press_key(
        keysym::TAB,
        lince_content::vocab::Mods(lince_content::vocab::Mods::SHIFT),
    );
}

fn ctrl_z(d: &mut StageDouble, shift: bool) {
    let m = lince_content::vocab::Mods::CTRL
        | if shift {
            lince_content::vocab::Mods::SHIFT
        } else {
            0
        };
    d.press_key(keysym::LOWER_Z, lince_content::vocab::Mods(m));
}

#[test]
fn undo_and_redo_follow_confirmed_adds_and_removes() {
    let (mut d, b) = common::setup();
    editor(&mut d, &b, true);
    enter(&mut d, "#urgent");
    let (add, _) = last_action(&b);
    common::receipt(&mut d, 900, add, None);
    common::ops(
        &mut d,
        ROWS,
        1,
        2,
        3,
        vec![lince_content::bus::ListOp::Insert {
            at: 2,
            key: 103,
            row: Some(Box::new(assertion(103, "urgent", "c_3", None, None))),
        }],
    );
    d.pump();
    d.wait(Wait::Visible(Role::Label, "#urgent".into()), 3)
        .unwrap();
    focus_last_chip(&mut d);
    ctrl_z(&mut d, false);
    let (undo, a) = last_action(&b);
    assert!(
        matches!(
            a,
            Action::Retract {
                record: RECORD,
                assertion: 103
            }
        ),
        "{a:?}"
    );
    d.attach();
    d.wait(Wait::Absent(Role::Label, "#urgent".into()), 3)
        .unwrap();
    common::receipt(&mut d, 901, undo, Some("This assertion is not writable"));
    d.pump();
    d.wait(Wait::Visible(Role::Label, "#urgent".into()), 3)
        .unwrap();
    d.wait(
        Wait::Value(
            Role::Label,
            "notice".into(),
            "This assertion is not writable".into(),
        ),
        3,
    )
    .unwrap();
    focus_last_chip(&mut d);
    ctrl_z(&mut d, false);
    let (undo, a) = last_action(&b);
    assert!(
        matches!(a, Action::Retract { assertion: 103, .. }),
        "the kept step undoes again: {a:?}"
    );
    common::receipt(&mut d, 902, undo, None);
    common::ops(
        &mut d,
        ROWS,
        2,
        3,
        2,
        vec![lince_content::bus::ListOp::Remove { at: 2 }],
    );
    d.pump();
    focus_last_chip(&mut d);
    ctrl_z(&mut d, true);
    assert!(
        matches!(last_action(&b).1, Action::Assert { record: RECORD, ref concept, pinned: None, .. } if &**concept == "urgent"),
        "{:?}",
        last_action(&b).1
    );
    d.wait(Wait::Visible(Role::Label, "#urgent".into()), 3)
        .unwrap();
    let (redo, _) = last_action(&b);
    common::receipt(&mut d, 903, redo, None);
    common::ops(
        &mut d,
        ROWS,
        3,
        4,
        3,
        vec![lince_content::bus::ListOp::Insert {
            at: 2,
            key: 104,
            row: Some(Box::new(assertion(104, "urgent", "c_3", None, None))),
        }],
    );
    d.pump();
    d.click(Role::Button, "Remove this assertion").unwrap();
    let (removal, a) = last_action(&b);
    let Action::Retract {
        assertion: gone, ..
    } = a
    else {
        panic!("{a:?}")
    };
    common::receipt(&mut d, 904, removal, None);
    let at = [101u64, 102, 104].iter().position(|k| *k == gone).unwrap() as u32;
    common::ops(
        &mut d,
        ROWS,
        4,
        5,
        2,
        vec![lince_content::bus::ListOp::Remove { at }],
    );
    d.pump();
    focus_last_chip(&mut d);
    ctrl_z(&mut d, false);
    assert!(
        matches!(
            last_action(&b).1,
            Action::Assert {
                pinned: Some(_),
                ..
            }
        ),
        "the removed row's exact concept: {:?}",
        last_action(&b).1
    );
}

#[test]
fn a_draft_keeps_its_chips_until_its_host_takes_them() {
    use lince_boards::assertions::editor::{Draft, draft};
    let (mut d, b) = common::setup();
    let held: Rc<RefCell<Option<Rc<Draft>>>> = Rc::default();
    let h = held.clone();
    d.w().add_item(
        1,
        "Create",
        Rc::new(move |w: &mut lince_content::world::World, _, root| {
            *h.borrow_mut() = Some(draft(w, root));
        }),
    );
    d.place(1, [0.0, 0.0], [520.0, 600.0], Lod::Live);
    d.pump();
    d.attach();
    let dr = held.borrow().clone().expect("built");
    enter(&mut d, "#planned, #cost: 2");
    d.wait(Wait::Visible(Role::Label, "#planned".into()), 3)
        .unwrap();
    d.wait(Wait::Visible(Role::Label, "#cost: 2".into()), 3)
        .unwrap();
    assert!(b.outbox().pending().is_empty(), "a draft sends nothing");
    d.text("#more");
    let taken = dr.take(d.w()).expect("parses");
    assert_eq!(
        taken.iter().map(|e| e.concept.as_str()).collect::<Vec<_>>(),
        ["planned", "cost", "more"]
    );
    let input = d.find(Role::TextInput, "Assertions").unwrap();
    d.w().set_field_text(input, "#cost:");
    assert_eq!(
        dr.take(d.w()).map(|_| ()),
        Err(Arc::from("Enter a quantity after :")),
        "a syntax error blocks"
    );
    d.w().set_field_text(input, "");
    d.click(Role::Button, "Remove this assertion").unwrap();
    assert_eq!(dr.entries(d.w()).len(), 1);
    let many: Vec<String> = (0..40).map(|i| format!("#c{i}")).collect();
    enter(&mut d, &many.join(", "));
    d.wait(
        Wait::Value(
            Role::Label,
            "notice".into(),
            "Add at most 40 assertions".into(),
        ),
        3,
    )
    .unwrap();
    dr.set_disabled(d.w(), true);
    d.pump();
    let before = field_text(&d, Role::TextInput, "Assertions");
    d.press(keysym::RETURN);
    assert_eq!(field_text(&d, Role::TextInput, "Assertions"), before);
    assert_eq!(dr.entries(d.w()).len(), 1, "nothing added while disabled");
    dr.set_disabled(d.w(), false);
    dr.clear(d.w());
    d.pump();
    assert!(dr.entries(d.w()).is_empty());
}

#[test]
fn a_hosted_editor_opens_its_own_queries_and_ends_them() {
    let (mut d, b) = common::setup();
    let outbox = b.outbox();
    d.w().add_item(
        1,
        "Card",
        Rc::new(move |w: &mut lince_content::world::World, _, root| {
            lince_boards::assertions::editor::hosted(w, root, RECORD, true, outbox.clone());
        }),
    );
    d.place(1, [0.0, 0.0], [520.0, 600.0], Lod::Live);
    d.pump();
    let sub = d.c.w.store.out.iter().find_map(|r| match r {
        Request::Subscribe { sub, query, .. } if &**query == "assertions of record 7" => Some(*sub),
        _ => None,
    });
    let sub = sub.expect("its own assertion query");
    d.w().remove_item(1);
    d.pump();
    assert!(
        d.c.w
            .store
            .out
            .iter()
            .any(|r| matches!(r, Request::Unsubscribe { sub: s } if *s == sub)),
        "ended with its host"
    );
}
