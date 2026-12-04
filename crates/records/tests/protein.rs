//! The Protein Castle (PC) through the stage double and the test protocol: the owner's mandatory
//! Protein case (`05am` §3) as far as the editor goes — "Add a condition", the "Condition"
//! dropdown, "Kind", "Record kind", "Run this query and keep results live" — and the castle's own
//! statuses. Written with the code and never run (the owner's order of 28 November). Each test
//! names the parity lines it checks.

mod common;

use common::*;
use lince_content::bus::{Body, Envelope, Progress, Receipt, Reply, Request};
use lince_content::harness::StageDouble;
use lince_content::rows::Role;
use lince_content::text::keys::keysym;
use lince_content::vocab::Lod;
use lince_records::actions::RecordAction;
use lince_records::protein::{self, ProteinDef};
use lince_records::runs::{ProteinRows, ProteinSaved, RecordsRun};
use lince_records::{Kind, Records};
use serde_json::{Value, json};
use std::sync::Arc;

const CASTLE: u32 = 1;
const SAVED: u32 = 50;

fn pump(d: &mut StageDouble) {
    pump_popups(d, CASTLE);
    d.focus = Some(CASTLE);
}

/// A new castle from the store.
fn opened() -> (StageDouble, Records) {
    let (mut d, r) = setup();
    d.w().add_item(
        CASTLE,
        "Protein Castle",
        r.builder(Kind::Protein(ProteinDef::new(SAVED))),
    );
    d.place(CASTLE, [0.0, 0.0], protein::SIZE, Lod::Live);
    d.focus = Some(CASTLE);
    pump(&mut d);
    d.attach();
    (d, r)
}

fn status(d: &StageDouble) -> String {
    label_text(d, "status").unwrap_or_default()
}

fn draft(d: &StageDouble, r: &Records) -> Value {
    r.proteins()
        .get(&d.c.w, CASTLE)
        .expect("the castle's state")
        .draft()
}

/// The runs asked for so far: (id, query).
fn runs_sent(d: &StageDouble) -> Vec<(u64, Value)> {
    d.c.w
        .store
        .out
        .iter()
        .filter_map(|r| match r {
            Request::Run { id, spec, .. } => match RecordsRun::parse(spec) {
                Some(RecordsRun::Protein { query }) => {
                    Some((*id, serde_json::from_str(&query).expect("json")))
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// The run reports `rows` for `query` (`loaded`: with its result).
fn report(d: &mut StageDouble, stamp: u64, id: u64, query: &Value, loaded: bool, rows: Vec<Value>) {
    let columns: std::collections::BTreeSet<String> = rows
        .iter()
        .flat_map(|r| r.as_object().into_iter().flat_map(|o| o.keys().cloned()))
        .collect();
    let partial = Reply::new(ProteinRows {
        query: query.to_string().into(),
        loaded,
        columns: columns.iter().map(|c| Arc::from(c.as_str())).collect(),
        rows: Arc::new(rows),
    });
    d.c.bus.push_back(Envelope {
        stamp,
        body: Body::Progress {
            id,
            progress: Progress {
                partial: Some(partial),
                ..Default::default()
            },
        },
    });
}

#[test]
fn the_mandatory_case_drives_the_editor_by_pointer_and_keyboard() {
    let (mut d, r) = opened();
    assert_eq!(status(&d), protein::DRAFT, "PC5: nothing runs until Run");
    d.click(Role::Button, "Add a condition")
        .expect("the button is laid out");
    pump(&mut d);
    let condition = d
        .find(Role::ComboBox, "Condition")
        .expect("a control named Condition");
    assert!(
        d.find(Role::Label, "Text contains").is_some(),
        "its caption is shaped"
    );
    assert_eq!(
        draft(&d, &r)["where"][0]["all"],
        json!([{"text_contains": ""}])
    );
    d.click(Role::ComboBox, "Condition").expect("the dropdown");
    pump(&mut d);
    assert!(
        d.find(Role::Button, "Kind").is_some() && d.find(Role::Button, "Text contains").is_some(),
        "the choices exist while the menu is open"
    );
    d.press(keysym::TAB);
    d.press(keysym::TAB);
    pump(&mut d);
    assert_eq!(d.c.w.focus.map(|f| f.1), d.find(Role::Button, "Kind"));
    d.press(keysym::ESCAPE);
    pump(&mut d);
    assert!(d.find(Role::Button, "Kind").is_none(), "the menu is gone");
    assert_eq!(
        d.c.w.focus.map(|f| f.1),
        Some(condition),
        "the keyboard is back on Condition"
    );
    assert_eq!(
        draft(&d, &r)["where"][0]["all"],
        json!([{"text_contains": ""}]),
        "nothing was chosen"
    );
    d.press(keysym::RETURN);
    pump(&mut d);
    d.press(keysym::TAB);
    d.press(keysym::TAB);
    d.press(keysym::RETURN);
    pump(&mut d);
    assert_eq!(draft(&d, &r)["where"][0]["all"], json!([{"kind_eq": ""}]));
    let again = d
        .find(Role::ComboBox, "Condition")
        .expect("the dropdown, built again");
    assert_eq!(
        d.c.w.focus.map(|f| f.1),
        Some(again),
        "PC12 changed: the keyboard stays on the control used"
    );
    assert_eq!(
        status(&d),
        "Complete every condition before running or saving",
        "PC10: the draft's first problem"
    );
    d.click(Role::TextInput, "Record kind")
        .expect("the value field");
    d.text("plain");
    pump(&mut d);
    assert_eq!(
        draft(&d, &r)["where"][0]["all"],
        json!([{"kind_eq": "plain"}])
    );
    assert_eq!(status(&d), protein::DRAFT_CHANGED);
    d.click(Role::Button, protein::RUN).expect("Run");
    pump(&mut d);
    assert_eq!(status(&d), protein::RESOLVING);
    let (id, sent) = runs_sent(&d).pop().expect("a run");
    assert_eq!(sent["where"][0]["all"], json!([{"kind_eq": "plain"}]));
    report(&mut d, 1, id, &sent, false, Vec::new());
    pump(&mut d);
    assert_eq!(status(&d), protein::LOADING);
    report(
        &mut d,
        2,
        id,
        &sent,
        true,
        vec![json!({"uid": "r_visible", "kind": "plain", "head": "Visible filter fixture"})],
    );
    pump(&mut d);
    assert_eq!(status(&d), protein::LIVE);
    assert_eq!(label_text(&d, "Rows").as_deref(), Some("1 rows"));
    assert!(d.find(Role::Label, "Row 1").is_some() && d.find(Role::Label, "Row 2").is_none());
    d.click(Role::TextInput, "Record kind")
        .expect("the value field");
    d.text("s");
    pump(&mut d);
    assert_eq!(status(&d), protein::DRAFT_CHANGED);
    report(
        &mut d,
        3,
        id,
        &sent,
        true,
        vec![
            json!({"uid": "r_visible", "kind": "plain", "head": "Visible filter fixture, renamed"}),
        ],
    );
    pump(&mut d);
    assert_eq!(status(&d), protein::PREVIOUS);
    d.click(Role::Button, protein::STOP).expect("Stop");
    pump(&mut d);
    assert_eq!(status(&d), protein::STOPPED);
    assert_eq!(
        label_text(&d, "Rows").as_deref(),
        Some("1 rows"),
        "the last results stay"
    );
    assert!(
        d.c.w
            .store
            .out
            .iter()
            .any(|r| matches!(r, Request::Stop { id: i } if *i == id)),
        "the run is ended"
    );
}

#[test]
fn an_invalid_draft_is_named_and_a_refused_run_shows_the_backends_reason() {
    let (mut d, _r) = opened();
    d.click(Role::Button, "Add a condition")
        .expect("the button");
    pump(&mut d);
    d.click(Role::Button, protein::RUN).expect("Run");
    pump(&mut d);
    assert_eq!(
        status(&d),
        "Complete every condition before running or saving"
    );
    assert!(runs_sent(&d).is_empty(), "an invalid draft is not sent");
    d.click(Role::TextInput, "Property value")
        .expect("the value field");
    d.text("tea");
    pump(&mut d);
    d.click(Role::Button, protein::RUN).expect("Run");
    pump(&mut d);
    let (id, _) = runs_sent(&d).pop().expect("a run");
    d.c.bus.push_back(Envelope {
        stamp: 1,
        body: Body::Receipt(Receipt::Done {
            id,
            result: Err(Arc::from("Choose a saved Concept identity for `tea`")),
        }),
    });
    pump(&mut d);
    assert_eq!(status(&d), "Choose a saved Concept identity for `tea`");
}

#[test]
fn saving_needs_a_name_and_a_slug_and_takes_the_backends_answer() {
    let (mut d, r) = opened();
    d.click(Role::Button, protein::SAVE).expect("Save");
    pump(&mut d);
    assert_eq!(status(&d), protein::NEED_NAME, "a new Protein has no slug");
    d.click(Role::TextInput, "Slug").expect("the slug");
    d.text("everything");
    pump(&mut d);
    d.click(Role::Button, protein::SAVE).expect("Save");
    pump(&mut d);
    assert_eq!(status(&d), protein::SAVING);
    let (id, action) =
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
            .next_back()
            .expect("the save");
    let RecordAction::SaveProtein { slug, name, query } = action else {
        panic!("{action:?}")
    };
    assert_eq!((&*slug, &*name), ("everything", "Protein"));
    let saved = Reply::new(ProteinSaved {
        query,
        record: Some(9),
        warnings: vec!["slug was normalised".into()],
    });
    d.c.bus.push_back(Envelope {
        stamp: 1,
        body: Body::Receipt(Receipt::Done {
            id,
            result: Ok(Some(saved)),
        }),
    });
    pump(&mut d);
    assert_eq!(status(&d), "Saved · slug was normalised");
    assert_eq!(
        r.proteins().settings(&d.c.w, CASTLE).map(|s| s.slug),
        Some(Arc::from("everything")),
        "PC79: saved as typed"
    );
}

#[test]
fn a_source_resets_the_query_and_offers_its_own_parts() {
    let (mut d, r) = opened();
    assert!(
        d.find(Role::Label, "Sorting").is_some()
            && d.find(Role::Label, "Fields").is_some()
            && d.find(Role::Label, "Limit").is_some()
    );
    d.click(Role::ComboBox, "Changing source resets query options")
        .expect("the source");
    pump(&mut d);
    let popup = d
        .items
        .iter()
        .find(|(id, _)| **id != CASTLE)
        .map(|(_, it)| [it.pos[0] + it.size[0] * 0.5, it.pos[1] + it.size[1] * 0.5])
        .expect("the sources' popup");
    for _ in 0..30 {
        if d.click(Role::Button, "Timeline").is_ok() {
            break;
        }
        d.wheel(popup, 96.0);
        pump(&mut d);
    }
    pump(&mut d);
    let q = draft(&d, &r);
    assert_eq!(
        (q["source"].clone(), q["limit"].clone()),
        (json!("timeline"), Value::Null)
    );
    assert!(
        d.find(Role::Label, "Sorting").is_none()
            && d.find(Role::Label, "Fields").is_none()
            && d.find(Role::Label, "Limit").is_none()
    );
    assert!(
        d.find(Role::Label, "Aggregate").is_some(),
        "a Timeline aggregates"
    );
}

#[test]
fn a_castle_opened_on_a_selector_hands_its_record_query_back() {
    let (mut d, r) = setup();
    let got = std::rc::Rc::new(std::cell::RefCell::new(None::<Value>));
    let g = got.clone();
    r.proteins().accept(
        CASTLE,
        protein::Accept {
            label: "Use this selector in the policy".into(),
            apply: std::rc::Rc::new(move |_, q: &Value| *g.borrow_mut() = Some(q.clone())),
        },
    );
    let mut def = ProteinDef::new(SAVED);
    def.name = "Authority selector".into();
    def.query = json!({"source": "record", "where": [{"kind_eq": "plain"}]})
        .to_string()
        .into();
    d.w()
        .add_item(CASTLE, "Protein Castle", r.builder(Kind::Protein(def)));
    d.place(CASTLE, [0.0, 0.0], protein::SIZE, Lod::Live);
    d.focus = Some(CASTLE);
    pump(&mut d);
    d.attach();
    d.click(Role::Button, "Use this selector in the policy")
        .expect("the Program's control");
    pump(&mut d);
    let q = got.borrow().clone().expect("the query handed back");
    assert_eq!(
        (q["source"].clone(), q["where"].clone()),
        (json!("record"), json!([{"all": [{"kind_eq": "plain"}]}]))
    );
}
