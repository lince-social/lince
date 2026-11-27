//! The assignee picker of the full Record view (RV39–RV43) through the stage double. Popups are
//! placed as the Stage places them (`lince_controls::screen::place_popup`).

mod common;

use common::*;
use lince_content::bus::{Request, Row, Value};
use lince_content::harness::StageDouble;
use lince_content::rows::Role;
use lince_content::vocab::Lod;
use lince_tools_records::actions::RecordAction;
use lince_tools_records::view::ViewDef;
use lince_tools_records::{Kind, Records};
use lince_wire::ShellRequest;

const SUB: u32 = 40;
const R: u64 = 7;
const ANA: u64 = 21;
const BRUNO: u64 = 23;

/// Runs Content to rest, placing and hiding popups as the Stage does.
fn pump(d: &mut StageDouble) {
    for _ in 0..16 {
        d.pump();
        let shell: Vec<ShellRequest> = std::mem::take(&mut d.shell);
        if shell.is_empty() {
            break;
        }
        let out = [0.0, 0.0, d.output[0], d.output[1]];
        for r in shell {
            match r {
                ShellRequest::Popup { popup, anchor, slot, rect, size, side, .. } => {
                    let pos = d.items.get(&anchor).map_or([0.0, 0.0], |i| i.pos);
                    let o = d.node_origin(anchor, slot);
                    let screen = [pos[0] + o[0] + rect[0], pos[1] + o[1] + rect[1], rect[2], rect[3]];
                    let p = lince_controls::screen::place_popup(screen, size, out, side);
                    put(d, popup, p);
                    d.focus = Some(popup);
                }
                ShellRequest::ClosePopup { popup } => {
                    d.items.remove(&popup);
                    d.demand(popup, Lod::Hidden);
                    d.focus = Some(1);
                }
                _ => {}
            }
        }
    }
}

/// Places `item` at `r` (x, y, w, h), keeping what the Stage already holds for it (its nodes,
/// chunks and hit maps may arrive before its placement), as the controls' rig does.
fn put(d: &mut StageDouble, item: u32, r: [f32; 4]) {
    let known = d.items.get(&item).map(|i| (i.size, i.serial));
    match known {
        Some((size, serial)) => {
            if let Some(it) = d.items.get_mut(&item) {
                it.pos = [r[0], r[1]];
                it.level = Lod::Live;
            }
            if size != [r[2], r[3]] {
                if let Some(it) = d.items.get_mut(&item) {
                    it.size = [r[2], r[3]];
                    it.serial = serial + 1;
                }
                d.send(lince_wire::UiEvent::Configure { item, size_serial: serial + 1, size: [r[2], r[3]], px_per_logical: 1.0 });
            }
            d.demand(item, Lod::Live);
        }
        None => d.place(item, [r[0], r[1]], [r[2], r[3]], Lod::Live),
    }
}

fn milk(assignees: &str) -> Row {
    row(R, &[("head", text("Buy milk")), ("slug", text("buy-milk")), ("assignees", text(assignees))])
}

/// A view of "Buy milk" assigned to Ana, answered.
fn shown() -> (StageDouble, Records) {
    let (mut d, r) = setup();
    d.w().add_item(1, "Record", r.builder(Kind::RecordView(ViewDef::new(R, SUB))));
    d.place(1, [0.0, 0.0], [520.0, 640.0], Lod::Live);
    d.focus = Some(1);
    pump(&mut d);
    d.attach();
    snapshot(&mut d, SUB, 1, vec![milk(&format!(r#"[{{"id":{ANA},"head":"Ana"}}]"#))]);
    pump(&mut d);
    (d, r)
}

fn people_sub(d: &StageDouble) -> u32 {
    subscriptions(d).iter().rev().find(|(_, q)| q.starts_with("people matching:")).map(|(s, _)| *s).expect("the picker's query")
}

fn button_text(d: &StageDouble) -> String {
    let b = d.find(Role::ComboBox, "Assignees").expect("the button");
    d.c.w.text_of(b).map(|t| t.to_string()).unwrap_or_default()
}

fn open_picker(d: &mut StageDouble) -> u32 {
    d.click(Role::ComboBox, "Assignees").unwrap();
    pump(d);
    let sub = people_sub(d);
    snapshot(d, sub, 1, vec![row(ANA, &[("head", text("Ana"))]), row(BRUNO, &[("head", text("Bruno"))])]);
    pump(d);
    sub
}

fn actions(d: &StageDouble) -> Vec<(u64, RecordAction)> {
    d.c.w.store.out.iter().filter_map(|r| if let Request::Action { id, action, .. } = r { RecordAction::parse(action).map(|a| (*id, a)) } else { None }).collect()
}

#[test]
fn the_button_names_who_is_assigned() {
    // RV39, RV41 ("Unnamed person")
    let (d, _r) = shown();
    assert_eq!(button_text(&d), "Ana ▾");
    let (mut d, r) = setup();
    d.w().add_item(1, "Record", r.builder(Kind::RecordView(ViewDef::new(R, SUB))));
    d.place(1, [0.0, 0.0], [520.0, 640.0], Lod::Live);
    pump(&mut d);
    d.attach();
    snapshot(&mut d, SUB, 1, vec![milk(&format!(r#"[{{"id":{ANA},"head":"Ana"}},{{"id":{BRUNO},"head":" "}}]"#))]);
    pump(&mut d);
    assert_eq!(button_text(&d), "Ana, Unnamed person ▾");
}

#[test]
fn the_picker_takes_the_keyboard_and_lists_the_people_its_filter_matches() {
    // RV40, RV41 changed (a windowed query re-issued as the filter changes)
    let (mut d, _r) = shown();
    d.click(Role::ComboBox, "Assignees").unwrap();
    pump(&mut d);
    let b = d.find(Role::ComboBox, "Assignees").unwrap();
    assert_eq!(d.c.w.rows.semantics.get(&b).and_then(|s| s.expanded), Some(true));
    let filter = d.find(Role::TextInput, "Filter people").expect("the filter");
    assert_eq!(d.c.w.focus.map(|f| f.1), Some(filter), "the filter takes the keyboard");
    assert_eq!(label_text(&d, "People status").as_deref(), Some("Loading people…"));
    let sub = people_sub(&d);
    assert!(d.c.w.store.out.iter().any(|q| matches!(q, Request::Subscribe { sub: s, demand, .. } if *s == sub && demand.window == (0..100))), "at most 100 people at once");
    snapshot(&mut d, sub, 1, vec![row(ANA, &[("head", text("Ana"))]), row(BRUNO, &[("head", text("Bruno"))])]);
    pump(&mut d);
    assert!(d.find(Role::Button, "[x] Ana").is_some(), "assigned");
    assert!(d.find(Role::Button, "[ ] Bruno").is_some(), "not assigned");
    d.text("bru");
    pump(&mut d);
    assert!(subscriptions(&d).iter().any(|(s, q)| *s == sub && q == "people matching: bru"), "re-issued for the filter");
    snapshot(&mut d, sub, 2, vec![]);
    pump(&mut d);
    assert_eq!(label_text(&d, "People status").as_deref(), Some("No matching people"));
}

#[test]
fn a_press_assigns_at_once_and_a_refusal_shows_in_the_picker() {
    // RV42, `05f` §8
    let (mut d, _r) = shown();
    open_picker(&mut d);
    d.click(Role::Button, "[ ] Bruno").unwrap();
    pump(&mut d);
    let a = actions(&d);
    assert_eq!(a.last().map(|a| a.1.clone()), Some(RecordAction::Assign { record: R, person: BRUNO, on: true }));
    assert!(d.find(Role::Button, "[x] Bruno").is_some(), "shown at once");
    // One change per person at a time.
    d.click(Role::Button, "[x] Bruno").unwrap();
    pump(&mut d);
    assert_eq!(actions(&d).len(), 1);
    receipt(&mut d, 2, a[0].0, Some("Assignment meaning unavailable; inspect feature meanings"));
    pump(&mut d);
    assert!(d.find(Role::Button, "[ ] Bruno").is_some(), "back as the Record has it");
    assert_eq!(label_text(&d, "Assignees message").as_deref(), Some("Assignment meaning unavailable; inspect feature meanings"));
    // Unassigning Ana, accepted: the row keeps its state until the Record shows it.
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
    // RV42
    let (mut d, _r) = shown();
    let sub = open_picker(&mut d);
    d.text("a");
    pump(&mut d);
    snapshot(&mut d, sub, 2, vec![row(ANA, &[("head", text("Ana"))])]);
    pump(&mut d);
    d.press(lince_content::text::keys::keysym::RETURN);
    pump(&mut d);
    assert_eq!(actions(&d).last().map(|a| a.1.clone()), Some(RecordAction::Assign { record: R, person: ANA, on: false }), "the first person: Ana, assigned, so unassigned");
    assert_eq!(field_text(&d, Role::TextInput, "Filter people").as_deref(), Some(""));
    let filter = d.find(Role::TextInput, "Filter people").unwrap();
    assert_eq!(d.c.w.focus.map(|f| f.1), Some(filter), "the filter keeps the keyboard");
}

#[test]
fn escape_closes_the_picker_and_gives_the_keyboard_back_to_its_button() {
    // RV43
    let (mut d, _r) = shown();
    open_picker(&mut d);
    d.press(lince_content::text::keys::keysym::ESCAPE);
    pump(&mut d);
    assert!(d.find(Role::TextInput, "Filter people").is_none(), "closed");
    let b = d.find(Role::ComboBox, "Assignees").unwrap();
    assert_eq!(d.c.w.focus.map(|f| f.1), Some(b), "the keyboard is back on the button");
    assert_eq!(d.c.w.rows.semantics.get(&b).and_then(|s| s.expanded), Some(false));
    // Pressing the button again closes it too.
    open_picker(&mut d);
    d.click(Role::ComboBox, "Assignees").unwrap();
    pump(&mut d);
    assert!(d.find(Role::TextInput, "Filter people").is_none());
    let _ = Value::None;
}
