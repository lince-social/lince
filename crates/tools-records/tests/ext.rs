//! Record extensions (RX): the Extension Editor through the stage double. Each test names the
//! parity lines it checks.

mod common;

use common::*;
use lince_content::bus::{Request, Row, Value};
use lince_content::harness::StageDouble;
use lince_content::rows::Role;
use lince_content::vocab::Lod;
use lince_tools_records::ext::{values_of, ExtensionsDef};
use lince_tools_records::{Kind, Records};

const SUB: u32 = 50;
const R: u64 = 7;
const GROCERIES: u64 = 9001;
const TRAVEL: u64 = 9002;

const SCHEMA: &str = r#"{"id":501,"revision":2,"editable":true,"fields":[
 {"id":"f_store","name":"Store","kind":"text","archived":false,"choices":[]},
 {"id":"f_budget","name":"Budget","kind":"number","archived":false,"choices":[]},
 {"id":"f_urgent","name":"Urgent","kind":"boolean","archived":false,"choices":[]},
 {"id":"f_aisle","name":"Aisle","kind":"select","archived":false,"choices":[
   {"id":"c_dairy","name":"Dairy","archived":false,"assertions":[{"predicate":"section","object":"Dairy"}]},
   {"id":"c_bakery","name":"Bakery","archived":false,"assertions":[]}]},
 {"id":"f_tags","name":"Tags","kind":"multi_select","archived":false,"choices":[
   {"id":"t_weekly","name":"Weekly","archived":false,"assertions":[]},
   {"id":"t_organic","name":"Organic","archived":true,"assertions":[]}]},
 {"id":"f_old","name":"Old","kind":"text","archived":true,"choices":[]}]}"#;

fn rows(writable: bool) -> Vec<Row> {
    let values = format!(r#"{{"attached":true,"revision":3,"writable":{writable},"fields":{{"f_store":"Corner shop","f_aisle":"c_dairy"}}}}"#);
    let travel = r#"{"id":502,"revision":1,"editable":false,"fields":[]}"#;
    vec![
        row(GROCERIES, &[("name", text("Groceries")), ("schema", text(SCHEMA)), ("schema_values", text(&values))]),
        row(TRAVEL, &[("name", text("Travel")), ("schema", text(travel)), ("schema_values", text(r#"{"attached":false,"revision":0,"writable":true,"fields":{}}"#))]),
    ]
}

fn open(record: Option<u64>) -> (StageDouble, Records) {
    let (mut d, r) = setup();
    d.w().add_item(1, "Extension Editor", r.builder(Kind::Extensions(ExtensionsDef { record, sub: SUB, schema: None })));
    d.place(1, [0.0, 0.0], [660.0, 640.0], Lod::Live);
    d.focus = Some(1);
    pump_popups(&mut d, 1);
    d.attach();
    (d, r)
}

fn answered(writable: bool) -> (StageDouble, Records) {
    let (mut d, r) = open(Some(R));
    snapshot(&mut d, SUB, 1, rows(writable));
    pump_popups(&mut d, 1);
    (d, r)
}

fn choose_groceries(d: &mut StageDouble) {
    d.click(Role::Button, "Edit Record values").unwrap();
    pump_popups(d, 1);
}

fn values_sent(d: &StageDouble) -> Vec<(u64, serde_json::Value)> {
    d.c.w.store.out.iter().filter_map(|q| match q {
        Request::Mutate { id, record: GROCERIES, field, value: Value::Text(t), .. } if *field == common::field("schema_values") => Some((*id, serde_json::from_str(t).unwrap())),
        _ => None,
    }).collect()
}

fn status(d: &StageDouble) -> String {
    label_text(d, "status").unwrap_or_default()
}

#[test]
fn the_editor_lists_the_schemas_a_record_may_use_and_its_filter_narrows_them() {
    // RX11 changed, RX23 changed, RX24, RX25 changed, RX26
    let (mut d, _r) = open(Some(R));
    assert_eq!(subscriptions(&d), vec![(SUB, "extensions of record 7".to_string())]);
    assert_eq!(status(&d), "Loading schemas and fields…");
    snapshot(&mut d, SUB, 1, rows(true));
    pump_popups(&mut d, 1);
    assert_eq!(status(&d), "", "answered: the loading line goes");
    assert!(d.find(Role::Label, "Choose a reusable schema. A Record can use several schemas.").is_some());
    assert!(d.find(Role::Button, "Edit Record values").is_some(), "Groceries is attached");
    assert!(d.find(Role::Button, "Use this schema").is_some(), "Travel is not");
    d.click(Role::TextInput, "Find schema").unwrap();
    d.text("trav");
    pump_popups(&mut d, 1);
    assert!(d.find(Role::Button, "Edit Record values").is_none(), "narrowed as it is typed");
    assert!(d.find(Role::Button, "Use this schema").is_some());
    let filter = d.find(Role::TextInput, "Find schema").unwrap();
    d.w().set_field_text(filter, "zzz");
    pump_popups(&mut d, 1);
    assert_eq!(label_text(&d, "Schemas status").as_deref(), Some("No saved schemas match. Create a schema to define your fields and choices."));
}

#[test]
fn a_chosen_schema_shows_a_control_per_field_with_the_records_values() {
    // RX31, RX33, RX34 changed, RX35, RX39
    let (mut d, _r) = answered(true);
    choose_groceries(&mut d);
    assert_eq!(field_text(&d, Role::TextInput, "Store").as_deref(), Some("Corner shop"));
    assert_eq!(field_text(&d, Role::TextInput, "Budget").as_deref(), Some(""));
    let urgent = d.find(Role::CheckBox, "Urgent").expect("a checkbox with its role");
    assert_eq!(d.c.w.rows.semantics.get(&urgent).and_then(|s| s.checked), Some(false));
    let aisle = d.find(Role::ComboBox, "Aisle").unwrap();
    assert_eq!(d.c.w.text_of(aisle).as_deref(), Some("Aisle: Dairy"));
    let tags = d.find(Role::ComboBox, "Tags").unwrap();
    assert_eq!(d.c.w.text_of(tags).as_deref(), Some("Tags: Choose…"));
    assert!(d.find(Role::TextInput, "Old").is_none(), "an archived field without a value is not shown");
    assert!(d.find(Role::Button, "Clear value").is_some(), "the store holds a value");
}

#[test]
fn applying_shows_the_values_at_once_and_a_refusal_keeps_the_draft() {
    // RX40, RX45, RX46 changed, RX50 changed, RX52
    let (mut d, _r) = answered(true);
    choose_groceries(&mut d);
    let store = d.find(Role::TextInput, "Store").unwrap();
    d.w().set_field_text(store, "Market");
    pump_popups(&mut d, 1);
    d.click(Role::CheckBox, "Urgent").unwrap();
    pump_popups(&mut d, 1);
    assert!(values_sent(&d).is_empty(), "values are a draft until applied");
    d.click(Role::Button, "Apply values and assertions").unwrap();
    pump_popups(&mut d, 1);
    let sent = values_sent(&d);
    assert_eq!(sent.len(), 1);
    let (id, v) = &sent[0];
    assert_eq!(v["fields"]["f_store"], "Market");
    assert_eq!(v["fields"]["f_urgent"], true);
    assert_eq!(v["fields"]["f_aisle"], "c_dairy", "values the draft does not name are kept");
    assert_eq!(v["remove"], false);
    let shown = values_of(&d.c.w.store.peek(GROCERIES, common::field("schema_values"))).unwrap();
    assert_eq!(shown.fields.get("f_store").and_then(|s| s.as_str()), Some("Market"), "shown at once");
    assert!(d.find(Role::Button, "Apply values and assertions").is_some(), "the panel stays usable");
    receipt(&mut d, 2, *id, Some("These fields changed. Reload them before saving your draft"));
    pump_popups(&mut d, 1);
    assert_eq!(status(&d), "These fields changed. Reload them before saving your draft");
    assert_eq!(field_text(&d, Role::TextInput, "Store").as_deref(), Some("Market"), "the draft is kept");
    let shown = values_of(&d.c.w.store.peek(GROCERIES, common::field("schema_values"))).unwrap();
    assert_eq!(shown.fields.get("f_store").and_then(|s| s.as_str()), Some("Corner shop"), "the earlier values are back");
}

#[test]
fn an_accepted_change_can_be_undone_and_a_draft_discarded() {
    // RX45, RX47, RX48
    let (mut d, _r) = answered(true);
    choose_groceries(&mut d);
    let store = d.find(Role::TextInput, "Store").unwrap();
    d.w().set_field_text(store, "Market");
    pump_popups(&mut d, 1);
    d.click(Role::Button, "Apply values and assertions").unwrap();
    pump_popups(&mut d, 1);
    let id = values_sent(&d)[0].0;
    receipt(&mut d, 2, id, None);
    pump_popups(&mut d, 1);
    assert_eq!(status(&d), "Saved values and preset assertions");
    d.click(Role::Button, "Undo last change").unwrap();
    pump_popups(&mut d, 1);
    let undo = &values_sent(&d)[1].1;
    assert_eq!(undo["fields"]["f_store"], "Corner shop", "the values before the change");
    assert_eq!(undo["remove"], false, "the schema was attached before");
    // A draft discarded.
    let id = values_sent(&d)[1].0;
    receipt(&mut d, 3, id, None);
    pump_popups(&mut d, 1);
    let store = d.find(Role::TextInput, "Store").unwrap();
    d.w().set_field_text(store, "Bakery on the corner");
    pump_popups(&mut d, 1);
    d.click(Role::Button, "Discard draft").unwrap();
    pump_popups(&mut d, 1);
    assert_eq!(status(&d), "Draft discarded");
    assert_eq!(field_text(&d, Role::TextInput, "Store").as_deref(), Some("Corner shop"), "the Record's value again (the undo was accepted)");
}

#[test]
fn a_choice_menu_picks_one_or_toggles_many_and_previews_presets() {
    // RX36 changed, RX37, RX42
    let (mut d, _r) = answered(true);
    choose_groceries(&mut d);
    d.click(Role::ComboBox, "Aisle").unwrap();
    pump_popups(&mut d, 1);
    assert!(d.find(Role::Button, "✓ Dairy").is_some());
    d.click(Role::Button, "○ Bakery").unwrap();
    pump_popups(&mut d, 1);
    assert!(d.find(Role::Button, "✓ Dairy").is_none(), "a single choice closes its menu");
    let aisle = d.find(Role::ComboBox, "Aisle").unwrap();
    assert_eq!(d.c.w.text_of(aisle).as_deref(), Some("Aisle: Bakery"));
    assert!(d.find(Role::Label, "Preset assertion preview · Manual assertions are preserved.").is_some());
    assert!(d.find(Role::Label, "Remove if created by this selection: #section → Dairy").is_some());
    d.click(Role::ComboBox, "Tags").unwrap();
    pump_popups(&mut d, 1);
    assert!(d.find(Role::Button, "○ Organic (archived)").is_none(), "an archived choice only while chosen");
    d.click(Role::Button, "○ Weekly").unwrap();
    pump_popups(&mut d, 1);
    assert!(d.find(Role::Button, "✓ Weekly").is_some(), "a multiple choice keeps its menu open");
    let tags = d.find(Role::ComboBox, "Tags").unwrap();
    assert_eq!(d.c.w.text_of(tags).as_deref(), Some("Tags: Weekly"));
}

#[test]
fn hiding_and_read_only_schemas() {
    // RX41, RX49
    let (mut d, _r) = answered(true);
    choose_groceries(&mut d);
    d.click(Role::Button, "Hide schema and remove its managed assertions").unwrap();
    pump_popups(&mut d, 1);
    let (id, v) = values_sent(&d)[0].clone();
    assert_eq!(v["remove"], true);
    receipt(&mut d, 2, id, None);
    pump_popups(&mut d, 1);
    assert_eq!(status(&d), "Hidden values are kept. Manual assertions remain.");
    let (mut d, _r) = answered(false);
    choose_groceries(&mut d);
    assert!(d.find(Role::Label, "Read only").is_some());
    assert!(d.find(Role::Button, "Apply values and assertions").is_none());
    assert_eq!(label_text(&d, "Store").as_deref(), Some("Store: Corner shop"));
}

#[test]
fn without_a_record_the_schemas_are_listed_and_values_are_read_only() {
    // RX22
    let (d, _r) = open(None);
    assert_eq!(subscriptions(&d), vec![(SUB, "extension schemas".to_string())]);
    assert!(d.find(Role::Label, "Open a Record to enter values. Schemas are reusable across Records.").is_some());
}

#[test]
fn the_chosen_schema_is_saved_with_the_editor() {
    // RX73
    let (mut d, r) = answered(true);
    choose_groceries(&mut d);
    assert_eq!(r.settings(&d.c.w, 1), Some(Kind::Extensions(ExtensionsDef { record: Some(R), sub: SUB, schema: Some(501) })));
    d.click(Role::Button, "Choose schema or field").unwrap();
    pump_popups(&mut d, 1);
    assert!(d.find(Role::TextInput, "Find schema").is_some(), "back to the list");
}
