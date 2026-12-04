//! The assignee picker of the full Record view (RV39–RV43) through the stage double. Popups are
//! placed as the Stage places them (`lince_controls::screen::place_popup`).

mod common;

use common::*;
use lince_content::bus::{Request, Row, Value};
use lince_content::harness::StageDouble;
use lince_content::rows::Role;
use lince_content::text::keys::keysym;
use lince_content::vocab::{Lod, Mods};
use lince_records::actions::RecordAction;
use lince_records::view::ViewDef;
use lince_records::{Kind, Records};

const SUB: u32 = 40;
const R: u64 = 7;
const ANA: u64 = 21;
const BRUNO: u64 = 23;

/// Runs Content to rest, placing and hiding popups as the Stage does.
fn pump(d: &mut StageDouble) {
    pump_popups(d, 1);
}

fn milk(assignees: &str) -> Row {
    row(
        R,
        &[
            ("head", text("Buy milk")),
            ("slug", text("buy-milk")),
            ("assignees", text(assignees)),
        ],
    )
}

/// A view of "Buy milk" assigned to Ana, answered.
fn shown() -> (StageDouble, Records) {
    let (mut d, r) = setup();
    d.w().add_item(
        1,
        "Record",
        r.builder(Kind::RecordView(ViewDef::new(R, SUB))),
    );
    d.place(1, [0.0, 0.0], [520.0, 640.0], Lod::Live);
    d.focus = Some(1);
    pump(&mut d);
    d.attach();
    snapshot(
        &mut d,
        SUB,
        1,
        vec![milk(&format!(r#"[{{"id":{ANA},"head":"Ana"}}]"#))],
    );
    pump(&mut d);
    (d, r)
}

fn people_sub(d: &StageDouble) -> u32 {
    subscriptions(d)
        .iter()
        .rev()
        .find(|(_, q)| q.starts_with("people matching:"))
        .map(|(s, _)| *s)
        .expect("the picker's query")
}

fn button_text(d: &StageDouble) -> String {
    let b = d.find(Role::ComboBox, "Assignees").expect("the button");
    d.c.w.text_of(b).map(|t| t.to_string()).unwrap_or_default()
}

fn open_picker(d: &mut StageDouble) -> u32 {
    d.click(Role::ComboBox, "Assignees").unwrap();
    pump(d);
    let sub = people_sub(d);
    snapshot(
        d,
        sub,
        1,
        vec![
            row(ANA, &[("head", text("Ana"))]),
            row(BRUNO, &[("head", text("Bruno"))]),
        ],
    );
    pump(d);
    sub
}

fn actions(d: &StageDouble) -> Vec<(u64, RecordAction)> {
    d.c.w
        .store
        .out
        .iter()
        .filter_map(|r| {
            if let Request::Action { id, action, .. } = r {
                RecordAction::parse(action).map(|a| (*id, a))
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn the_button_names_who_is_assigned() {
    let (d, _r) = shown();
    assert_eq!(button_text(&d), "Ana ▾");
    let (mut d, r) = setup();
    d.w().add_item(
        1,
        "Record",
        r.builder(Kind::RecordView(ViewDef::new(R, SUB))),
    );
    d.place(1, [0.0, 0.0], [520.0, 640.0], Lod::Live);
    pump(&mut d);
    d.attach();
    snapshot(
        &mut d,
        SUB,
        1,
        vec![milk(&format!(
            r#"[{{"id":{ANA},"head":"Ana"}},{{"id":{BRUNO},"head":" "}}]"#
        ))],
    );
    pump(&mut d);
    assert_eq!(button_text(&d), "Ana, Unnamed person ▾");
}

#[test]
fn the_picker_takes_the_keyboard_and_lists_the_people_its_filter_matches() {
    let (mut d, _r) = shown();
    d.click(Role::ComboBox, "Assignees").unwrap();
    pump(&mut d);
    let b = d.find(Role::ComboBox, "Assignees").unwrap();
    assert_eq!(
        d.c.w.rows.semantics.get(&b).and_then(|s| s.expanded),
        Some(true)
    );
    let filter = d
        .find(Role::TextInput, "Filter people")
        .expect("the filter");
    assert_eq!(
        d.c.w.focus.map(|f| f.1),
        Some(filter),
        "the filter takes the keyboard"
    );
    assert_eq!(
        label_text(&d, "People status").as_deref(),
        Some("Loading people…")
    );
    let sub = people_sub(&d);
    assert!(d.c.w.store.out.iter().any(|q| matches!(q, Request::Subscribe { sub: s, demand, .. } if *s == sub && demand.window == (0..100))), "at most 100 people at once");
    snapshot(
        &mut d,
        sub,
        1,
        vec![
            row(ANA, &[("head", text("Ana"))]),
            row(BRUNO, &[("head", text("Bruno"))]),
        ],
    );
    pump(&mut d);
    assert!(d.find(Role::Button, "[x] Ana").is_some(), "assigned");
    assert!(d.find(Role::Button, "[ ] Bruno").is_some(), "not assigned");
    d.text("bru");
    pump(&mut d);
    assert!(
        subscriptions(&d)
            .iter()
            .any(|(s, q)| *s == sub && q == "people matching: bru"),
        "re-issued for the filter"
    );
    snapshot(&mut d, sub, 2, vec![]);
    pump(&mut d);
    assert_eq!(
        label_text(&d, "People status").as_deref(),
        Some("No matching people")
    );
}

#[test]
fn a_press_assigns_at_once_and_a_refusal_shows_in_the_picker() {
    let (mut d, _r) = shown();
    open_picker(&mut d);
    d.click(Role::Button, "[ ] Bruno").unwrap();
    pump(&mut d);
    let a = actions(&d);
    assert_eq!(
        a.last().map(|a| a.1.clone()),
        Some(RecordAction::Assign {
            record: R,
            person: BRUNO,
            on: true
        })
    );
    assert!(d.find(Role::Button, "[x] Bruno").is_some(), "shown at once");
    d.click(Role::Button, "[x] Bruno").unwrap();
    pump(&mut d);
    assert_eq!(actions(&d).len(), 1);
    receipt(
        &mut d,
        2,
        a[0].0,
        Some("Assignment meaning unavailable; inspect feature meanings"),
    );
    pump(&mut d);
    assert!(
        d.find(Role::Button, "[ ] Bruno").is_some(),
        "back as the Record has it"
    );
    assert_eq!(
        label_text(&d, "Assignees message").as_deref(),
        Some("Assignment meaning unavailable; inspect feature meanings")
    );
    d.click(Role::Button, "[x] Ana").unwrap();
    pump(&mut d);
    let id = actions(&d).last().unwrap().0;
    receipt(&mut d, 3, id, None);
    pump(&mut d);
    assert!(d.find(Role::Button, "[ ] Ana").is_some());
    patch(&mut d, SUB, 1, 1, R, "assignees", text("[]"));
    pump(&mut d);
    assert!(d.find(Role::Button, "[ ] Ana").is_some());
    assert_eq!(button_text(&d), "Assignees ▾");
}

#[test]
fn enter_takes_the_first_person_and_the_filter_empties() {
    let (mut d, _r) = shown();
    let sub = open_picker(&mut d);
    d.text("a");
    pump(&mut d);
    snapshot(&mut d, sub, 2, vec![row(ANA, &[("head", text("Ana"))])]);
    pump(&mut d);
    d.press(lince_content::text::keys::keysym::RETURN);
    pump(&mut d);
    assert_eq!(
        actions(&d).last().map(|a| a.1.clone()),
        Some(RecordAction::Assign {
            record: R,
            person: ANA,
            on: false
        }),
        "the first person: Ana, assigned, so unassigned"
    );
    assert_eq!(
        field_text(&d, Role::TextInput, "Filter people").as_deref(),
        Some("")
    );
    let filter = d.find(Role::TextInput, "Filter people").unwrap();
    assert_eq!(
        d.c.w.focus.map(|f| f.1),
        Some(filter),
        "the filter keeps the keyboard"
    );
}

#[test]
fn escape_closes_the_picker_and_gives_the_keyboard_back_to_its_button() {
    let (mut d, _r) = shown();
    open_picker(&mut d);
    d.press(lince_content::text::keys::keysym::ESCAPE);
    pump(&mut d);
    assert!(d.find(Role::TextInput, "Filter people").is_none(), "closed");
    let b = d.find(Role::ComboBox, "Assignees").unwrap();
    assert_eq!(
        d.c.w.focus.map(|f| f.1),
        Some(b),
        "the keyboard is back on the button"
    );
    assert_eq!(
        d.c.w.rows.semantics.get(&b).and_then(|s| s.expanded),
        Some(false)
    );
    open_picker(&mut d);
    d.click(Role::ComboBox, "Assignees").unwrap();
    pump(&mut d);
    assert!(d.find(Role::TextInput, "Filter people").is_none());
    let _ = Value::None;
}

#[test]
fn ctrl_z_on_the_button_takes_back_the_last_confirmed_change_and_a_redo_makes_it_again() {
    let (mut d, _r) = shown();
    let both = format!(r#"[{{"id":{ANA},"head":"Ana"}},{{"id":{BRUNO},"head":"Bruno"}}]"#);
    let (undo, redo) = (Mods(Mods::CTRL), Mods(Mods::CTRL | Mods::SHIFT));
    let assign = |on: bool| RecordAction::Assign {
        record: R,
        person: BRUNO,
        on,
    };
    let b = d.find(Role::ComboBox, "Assignees").unwrap();
    d.w().set_focus(Some(b));
    d.press_key(keysym::LOWER_Z, undo);
    pump(&mut d);
    assert!(actions(&d).is_empty());
    open_picker(&mut d);
    d.click(Role::Button, "[ ] Bruno").unwrap();
    pump(&mut d);
    let a = actions(&d);
    assert_eq!(a.last().map(|a| a.1.clone()), Some(assign(true)));
    receipt(&mut d, 2, a[0].0, None);
    patch(&mut d, SUB, 1, 1, R, "assignees", text(&both));
    pump(&mut d);
    d.press(keysym::ESCAPE);
    pump(&mut d);
    assert!(
        d.find(Role::TextInput, "Filter people").is_none(),
        "closed from a row"
    );
    assert_eq!(
        d.c.w.focus.map(|f| f.1),
        Some(b),
        "the keyboard is on the button"
    );
    d.press_key(keysym::LOWER_Z, undo);
    pump(&mut d);
    d.press_key(keysym::LOWER_Z, undo);
    pump(&mut d);
    let a = actions(&d);
    assert_eq!(
        (a.len(), a[1].1.clone()),
        (2, assign(false)),
        "undone as one new change"
    );
    receipt(&mut d, 3, a[1].0, Some("You may not change assignments"));
    pump(&mut d);
    assert_eq!(
        label_text(&d, "Assignment message").as_deref(),
        Some("You may not change assignments")
    );
    d.press_key(keysym::LOWER_Z, undo);
    pump(&mut d);
    let a = actions(&d);
    assert_eq!(
        (a.len(), a[2].1.clone()),
        (3, assign(false)),
        "the refused undo kept its step"
    );
    receipt(&mut d, 4, a[2].0, None);
    patch(
        &mut d,
        SUB,
        2,
        1,
        R,
        "assignees",
        text(&format!(r#"[{{"id":{ANA},"head":"Ana"}}]"#)),
    );
    pump(&mut d);
    assert_eq!(button_text(&d), "Ana ▾");
    d.press_key(keysym::UPPER_Z, redo);
    pump(&mut d);
    let a = actions(&d);
    assert_eq!(
        (a.len(), a[3].1.clone()),
        (4, assign(true)),
        "redone as a new change"
    );
    receipt(&mut d, 5, a[3].0, None);
    patch(&mut d, SUB, 3, 1, R, "assignees", text(&both));
    pump(&mut d);
    d.press_key(keysym::LOWER_Y, undo);
    pump(&mut d);
    assert_eq!(actions(&d).len(), 4, "nothing left to redo");
}
