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

fn opened() -> (StageDouble, Records) {
    opened_with(ProteinDef::new(SAVED))
}

fn opened_with(def: ProteinDef) -> (StageDouble, Records) {
    let (mut d, r) = setup();
    d.w()
        .add_item(CASTLE, "Protein Castle", r.builder(Kind::Protein(def)));
    d.place(CASTLE, [0.0, 0.0], protein::SIZE, Lod::Live);
    d.focus = Some(CASTLE);
    pump(&mut d);
    d.attach();
    (d, r)
}

fn status(d: &StageDouble) -> String {
    label_text(d, "status").unwrap_or_default()
}

fn deletions(d: &StageDouble) -> Vec<(u64, u64)> {
    d.c.w
        .store
        .out
        .iter()
        .filter_map(|r| match r {
            Request::Delete { id, record } => Some((*id, *record)),
            _ => None,
        })
        .collect()
}

fn saved_row(record: u64, name: &str, slug: &str) -> lince_content::bus::Row {
    let mut entry = row(
        record,
        &[
            ("head", text(name)),
            ("slug", text(slug)),
            (
                "body",
                text(r#"{"source":"record","where":[{"all":[{"kind_eq":"plain"}]}]}"#),
            ),
        ],
    );
    entry.key = record + 1000;
    entry
}

fn draft(d: &StageDouble, r: &Records) -> Value {
    r.proteins()
        .get(&d.c.w, CASTLE)
        .expect("the castle's state")
        .draft()
}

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
    assert!(d.find(Role::Button, protein::DELETE).is_none());
    d.click(Role::Button, protein::SAVE).expect("Save");
    pump(&mut d);
    assert_eq!(status(&d), protein::NEED_NAME, "a new Protein has no slug");
    d.click(Role::TextInput, "Slug").expect("the slug");
    d.text("everything");
    pump(&mut d);
    assert!(d.find(Role::Button, protein::DELETE).is_none());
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
    d.click(Role::Button, protein::DELETE).unwrap();
    pump(&mut d);
    d.click(Role::Button, "Delete Protein").unwrap();
    pump(&mut d);
    let (id, record) = deletions(&d)[0];
    assert_eq!(record, 9);
    receipt(&mut d, 2, id, Some("Deletion refused"));
    pump(&mut d);
    assert_eq!(status(&d), "Deletion refused");
    assert_eq!(
        field_text(&d, Role::TextInput, "Slug").as_deref(),
        Some("everything")
    );
    assert!(d.find(Role::Button, protein::DELETE).is_some());
}

#[test]
fn restored_proteins_look_up_the_saved_record_before_enabling_delete() {
    let mut def = ProteinDef::new(SAVED);
    def.slug = "restart-check".into();
    let (mut d, _) = opened_with(def);
    let (sub, query) = subscriptions(&d).pop().unwrap();
    assert!(d.c.w.store.subs[&sub].demand.live);
    assert_eq!(
        serde_json::from_str::<Value>(&query).unwrap()["where"],
        json!([{"kind_eq": "protein"}, {"quantity_gt": "0"}, {"slug_eq": "restart-check"}])
    );
    assert!(d.find(Role::Button, protein::DELETE).is_none());
    snapshot(
        &mut d,
        sub,
        1,
        vec![saved_row(32, "Restart", "restart-check")],
    );
    pump(&mut d);
    assert!(!d.c.w.store.subs.contains_key(&sub));
    d.click(Role::Button, protein::DELETE).unwrap();
    pump(&mut d);
    d.click(Role::Button, "Delete Protein").unwrap();
    pump(&mut d);
    assert_eq!(deletions(&d)[0].1, 32);
}

#[test]
fn deleting_from_the_library_keeps_another_draft_and_uses_the_record_id() {
    let (mut d, r) = opened();
    let rows = || {
        vec![
            saved_row(6, "Open tasks", "open"),
            saved_row(7, "Tasks", "other"),
        ]
    };
    d.click(Role::Button, protein::SAVED).unwrap();
    pump(&mut d);
    snapshot(&mut d, SAVED, 1, rows());
    pump(&mut d);
    d.click(Role::Button, "Open tasks").unwrap();
    pump(&mut d);
    let before = draft(&d, &r);
    d.click(Role::Button, protein::SAVED).unwrap();
    pump(&mut d);
    snapshot(&mut d, SAVED, 2, rows());
    pump(&mut d);
    assert!(d.find(Role::Button, protein::DELETE).is_none());
    d.click(Role::Button, "Delete Tasks (@other)").unwrap();
    pump(&mut d);
    d.click(Role::Button, "Cancel").unwrap();
    pump(&mut d);
    assert!(deletions(&d).is_empty());
    d.click(Role::Button, "Delete Tasks (@other)").unwrap();
    pump(&mut d);
    d.click(Role::Button, "Delete Protein").unwrap();
    pump(&mut d);
    let (id, record) = deletions(&d)[0];
    assert_eq!(record, 7);
    receipt(&mut d, 3, id, None);
    snapshot(&mut d, SAVED, 4, vec![saved_row(6, "Open tasks", "open")]);
    pump(&mut d);
    assert!(d.find(Role::Button, "Delete Tasks (@other)").is_none());
    assert!(d.find(Role::Button, "Open tasks").is_some());
    d.click(Role::Button, protein::SAVED).unwrap();
    pump(&mut d);
    assert_eq!(draft(&d, &r), before);
    assert_eq!(
        field_text(&d, Role::TextInput, "Slug").as_deref(),
        Some("open")
    );
    d.click(Role::Button, protein::DELETE).unwrap();
    pump(&mut d);
    d.click(Role::Button, "Delete Protein").unwrap();
    pump(&mut d);
    let (id, record) = deletions(&d)[1];
    assert_eq!(record, 6);
    receipt(&mut d, 5, id, None);
    pump(&mut d);
    assert_eq!(status(&d), protein::DELETED);
    assert!(d.find(Role::Button, protein::DELETE).is_none());
    assert_eq!(field_text(&d, Role::TextInput, "Slug").as_deref(), Some(""));
    assert_eq!(draft(&d, &r), before);
    assert_eq!(
        r.proteins().settings(&d.c.w, CASTLE).unwrap().slug.as_ref(),
        ""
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

fn choices(d: &mut StageDouble) {
    d.w().set_ext(std::rc::Rc::new(protein::FilterChoices {
        kinds: vec!["plain", "rule", "command"],
        identity: std::rc::Rc::new(|id| Some(format!("c_{id}").into())),
    }));
}

#[test]
fn kinds_filter_as_you_type_and_combine_as_alternatives() {
    let (mut d, _) = opened();
    choices(&mut d);
    d.click(Role::Button, "Add a condition").unwrap();
    pump(&mut d);
    d.click(Role::ComboBox, "Condition").unwrap();
    pump(&mut d);
    d.click(Role::Button, "Kind").unwrap();
    pump(&mut d);
    d.click(Role::TextInput, "Record kind").unwrap();
    pump(&mut d);
    let field = d.find(Role::TextInput, "Record kind").unwrap();
    let option = d.find(Role::Button, "Plain").unwrap();
    let menu = d.c.w.rows.item[option as usize];
    assert_ne!(menu, CASTLE);
    assert!(d.node_rect(option).unwrap()[1] > d.node_rect(field).unwrap()[1]);
    d.press(keysym::ESCAPE);
    pump(&mut d);
    assert!(!d.items.contains_key(&menu));
    assert_eq!(d.c.w.focus, Some((CASTLE, field)));
    d.click(Role::TextInput, "Record kind").unwrap();
    pump(&mut d);
    d.text("lai");
    pump(&mut d);
    assert!(d.find(Role::Button, "Rule").is_none());
    d.click(Role::Button, "Plain").unwrap();
    pump(&mut d);
    assert_eq!(d.c.w.focus, Some((CASTLE, field)));
    let option = d.find(Role::Button, "Rule").unwrap();
    let [_, y, _, h] = d.node_rect(field).unwrap();
    assert!(d.node_rect(option).unwrap()[1] >= y + h);
    d.click(Role::Button, "Rule").unwrap();
    pump(&mut d);
    d.click(Role::Button, protein::RUN).unwrap();
    pump(&mut d);
    assert!(d.find(Role::List, "Record kind choices").is_none());
    assert_eq!(
        runs_sent(&d).pop().unwrap().1["where"][0]["all"],
        json!([{"any":[{"kind_eq":"plain"},{"kind_eq":"rule"}]}])
    );
}

#[test]
fn assertion_choices_are_lazy_and_keep_identities() {
    let (mut d, _) = opened();
    choices(&mut d);
    d.click(Role::Button, "Add a condition").unwrap();
    pump(&mut d);
    d.click(Role::ComboBox, "Condition").unwrap();
    pump(&mut d);
    d.click(Role::Button, "Assertion").unwrap();
    pump(&mut d);
    assert!(subscriptions(&d).is_empty());
    d.click(Role::TextInput, "Assertion").unwrap();
    pump(&mut d);
    let (sub, _) = subscriptions(&d).pop().unwrap();
    assert!(d.c.w.store.subs[&sub].demand.live);
    snapshot(
        &mut d,
        sub,
        1,
        vec![
            row(43, &[("name", text("Owner"))]),
            row(81, &[("name", text("Buyer"))]),
        ],
    );
    pump(&mut d);
    d.click(Role::Button, "Owner").unwrap();
    pump(&mut d);
    d.click(Role::Button, "Buyer").unwrap();
    pump(&mut d);
    d.click(Role::Button, protein::RUN).unwrap();
    pump(&mut d);
    assert!(!d.c.w.store.subs.contains_key(&sub));
    assert_eq!(
        runs_sent(&d).pop().unwrap().1["where"][0]["all"],
        json!([{"any":[{"concept_in":"c_43"},{"concept_in":"c_81"}]}])
    );
}

#[test]
fn alternatives_preserve_negation_and_shared_link_options_on_reload() {
    use lince_records::query;
    let mut q = query::default_query();
    q["where"][0]["all"] =
        json!([{"not":{"relation":{"kind":["one","two"],"direction":"in","other":"r"}}}]);
    let wire = query::compile(&q).unwrap();
    assert_eq!(
        wire["where"][0]["all"][0],
        json!({"all":[
            {"not":{"relation":{"kind":"one","direction":"in","other":"r"}}},
            {"not":{"relation":{"kind":"two","direction":"in","other":"r"}}}
        ]})
    );
    assert_eq!(query::shaped(wire.clone()), q);
    let mut mixed = wire;
    mixed["where"][0]["all"][0]["all"][0]["not"]["relation"]["direction"] = json!("both");
    assert_eq!(query::shaped(mixed.clone()), mixed);
}

#[test]
fn negated_kinds_exclude_every_selection_without_negating_a_group() {
    use lince_records::query;
    let mut q = query::default_query();
    q["where"] = json!([{"all":[
        {"not":{"file_origin_eq":"institute"}},
        {"not":{"kind_eq":["plain","command","rule","protein","frequency"]}}
    ]}]);
    let wire = query::compile(&q).unwrap();
    assert_eq!(
        wire["where"],
        json!([{"all":[
            {"not":{"file_origin_eq":"institute"}},
            {"all":[
                {"not":{"kind_eq":"plain"}},
                {"not":{"kind_eq":"command"}},
                {"not":{"kind_eq":"rule"}},
                {"not":{"kind_eq":"protein"}},
                {"not":{"kind_eq":"frequency"}}
            ]}
        ]}])
    );
    assert_eq!(query::shaped(wire), q);
    for group in [
        json!({"any":[{"not":{"kind_eq":"plain"}},{"not":{"kind_eq":"rule"}}]}),
        json!({"all":[{"kind_eq":"plain"},{"kind_eq":"rule"}]}),
    ] {
        q["where"] = json!([group]);
        assert_eq!(query::shaped(q.clone()), q);
    }
}

#[test]
fn orbit_link_choices_replace_the_wildcard_and_can_return_to_all_links() {
    let (mut d, r) = setup();
    choices(&mut d);
    let mut def = ProteinDef::new(SAVED);
    let mut query = lince_records::query::default_query();
    query["include"]["links"] = json!({"kinds":["*"],"depth":1,"direction":"both"});
    def.query = query.to_string().into();
    d.w()
        .add_item(CASTLE, "Protein Castle", r.builder(Kind::Protein(def)));
    d.place(CASTLE, [0., 0.], [790., 860.], Lod::Live);
    pump(&mut d);
    d.attach();
    assert!(d.find(Role::TextInput, "Link types").is_none());
    d.click(Role::Button, "Include").unwrap();
    pump(&mut d);
    assert!(subscriptions(&d).is_empty());
    d.click(Role::TextInput, "Link types").unwrap();
    pump(&mut d);
    let (sub, _) = subscriptions(&d).pop().unwrap();
    snapshot(
        &mut d,
        sub,
        1,
        vec![
            row(53, &[("name", text("Parent"))]),
            row(65, &[("name", text("Sibling"))]),
        ],
    );
    pump(&mut d);
    for title in ["Parent", "Sibling"] {
        d.click(Role::Button, title).unwrap();
        pump(&mut d);
    }
    assert_eq!(
        draft(&d, &r)["include"]["links"]["kinds"],
        json!(["c_53", "c_65"])
    );
    d.click(Role::Button, "All links").unwrap();
    pump(&mut d);
    assert_eq!(draft(&d, &r)["include"]["links"], query["include"]["links"]);
}
