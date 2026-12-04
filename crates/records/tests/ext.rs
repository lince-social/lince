//! Record extensions (RX): the Extension Editor through the stage double. Each test names the
//! parity lines it checks.

mod common;

use common::*;
use lince_content::bus::{Body, Envelope, MutationOk, Receipt, Request, Row, Value};
use lince_content::harness::StageDouble;
use lince_content::rows::Role;
use lince_content::text::keys::keysym;
use lince_content::vocab::Lod;
use lince_records::actions::RecordAction;
use lince_records::ext::{self, ExtensionsDef, Scope, values_of};
use lince_records::pick;
use lince_records::schema;
use lince_records::{Kind, Records};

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
    let values = format!(
        r#"{{"attached":true,"revision":3,"writable":{writable},"fields":{{"f_store":"Corner shop","f_aisle":"c_dairy"}}}}"#
    );
    let travel = r#"{"id":502,"revision":1,"editable":false,"fields":[]}"#;
    vec![
        row(
            GROCERIES,
            &[
                ("name", text("Groceries")),
                ("schema", text(SCHEMA)),
                ("schema_values", text(&values)),
            ],
        ),
        row(
            TRAVEL,
            &[
                ("name", text("Travel")),
                ("schema", text(travel)),
                (
                    "schema_values",
                    text(r#"{"attached":false,"revision":0,"writable":true,"fields":{}}"#),
                ),
            ],
        ),
    ]
}

fn open(record: Option<u64>) -> (StageDouble, Records) {
    let (mut d, r) = setup();
    d.w().add_item(
        1,
        "Extension Editor",
        r.builder(Kind::Extensions(ExtensionsDef::editor(record, SUB, None))),
    );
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
    d.c.w
        .store
        .out
        .iter()
        .filter_map(|q| match q {
            Request::Mutate {
                id,
                record: GROCERIES,
                field,
                value: Value::Text(t),
                ..
            } if *field == common::field("schema_values") => {
                Some((*id, serde_json::from_str(t).unwrap()))
            }
            _ => None,
        })
        .collect()
}

fn status(d: &StageDouble) -> String {
    label_text(d, "status").unwrap_or_default()
}

#[test]
fn the_editor_lists_the_schemas_a_record_may_use_and_its_filter_narrows_them() {
    let (mut d, _r) = open(Some(R));
    assert_eq!(
        subscriptions(&d),
        vec![(SUB, "extensions of record 7".to_string())]
    );
    assert_eq!(status(&d), "Loading schemas and fields…");
    snapshot(&mut d, SUB, 1, rows(true));
    pump_popups(&mut d, 1);
    assert_eq!(status(&d), "", "answered: the loading line goes");
    assert!(
        d.find(
            Role::Label,
            "Choose a reusable schema. A Record can use several schemas."
        )
        .is_some()
    );
    assert!(
        d.find(Role::Button, "Edit Record values").is_some(),
        "Groceries is attached"
    );
    assert!(
        d.find(Role::Button, "Use this schema").is_some(),
        "Travel is not"
    );
    d.click(Role::TextInput, "Find schema").unwrap();
    d.text("trav");
    pump_popups(&mut d, 1);
    assert!(
        d.find(Role::Button, "Edit Record values").is_none(),
        "narrowed as it is typed"
    );
    assert!(d.find(Role::Button, "Use this schema").is_some());
    let filter = d.find(Role::TextInput, "Find schema").unwrap();
    d.w().set_field_text(filter, "zzz");
    pump_popups(&mut d, 1);
    assert_eq!(
        label_text(&d, "Schemas status").as_deref(),
        Some("No saved schemas match. Create a schema to define your fields and choices.")
    );
}

#[test]
fn a_chosen_schema_shows_a_control_per_field_with_the_records_values() {
    let (mut d, _r) = answered(true);
    choose_groceries(&mut d);
    assert_eq!(
        field_text(&d, Role::TextInput, "Store").as_deref(),
        Some("Corner shop")
    );
    assert_eq!(
        field_text(&d, Role::TextInput, "Budget").as_deref(),
        Some("")
    );
    let urgent = d
        .find(Role::CheckBox, "Urgent")
        .expect("a checkbox with its role");
    assert_eq!(
        d.c.w.rows.semantics.get(&urgent).and_then(|s| s.checked),
        Some(false)
    );
    let aisle = d.find(Role::ComboBox, "Aisle").unwrap();
    assert_eq!(d.c.w.text_of(aisle).as_deref(), Some("Aisle: Dairy"));
    let tags = d.find(Role::ComboBox, "Tags").unwrap();
    assert_eq!(d.c.w.text_of(tags).as_deref(), Some("Tags: Choose…"));
    assert!(
        d.find(Role::TextInput, "Old").is_none(),
        "an archived field without a value is not shown"
    );
    assert!(
        d.find(Role::Button, "Clear value").is_some(),
        "the store holds a value"
    );
}

#[test]
fn applying_shows_the_values_at_once_and_a_refusal_keeps_the_draft() {
    let (mut d, _r) = answered(true);
    choose_groceries(&mut d);
    let store = d.find(Role::TextInput, "Store").unwrap();
    d.w().set_field_text(store, "Market");
    pump_popups(&mut d, 1);
    d.click(Role::CheckBox, "Urgent").unwrap();
    pump_popups(&mut d, 1);
    assert!(
        values_sent(&d).is_empty(),
        "values are a draft until applied"
    );
    d.click(Role::Button, "Apply values and assertions")
        .unwrap();
    pump_popups(&mut d, 1);
    let sent = values_sent(&d);
    assert_eq!(sent.len(), 1);
    let (id, v) = &sent[0];
    assert_eq!(v["fields"]["f_store"], "Market");
    assert_eq!(v["fields"]["f_urgent"], true);
    assert_eq!(
        v["fields"]["f_aisle"], "c_dairy",
        "values the draft does not name are kept"
    );
    assert_eq!(v["remove"], false);
    let shown = values_of(&d.c.w.store.peek(GROCERIES, common::field("schema_values"))).unwrap();
    assert_eq!(
        shown.fields.get("f_store").and_then(|s| s.as_str()),
        Some("Market"),
        "shown at once"
    );
    assert!(
        d.find(Role::Button, "Apply values and assertions")
            .is_some(),
        "the panel stays usable"
    );
    receipt(
        &mut d,
        2,
        *id,
        Some("These fields changed. Reload them before saving your draft"),
    );
    pump_popups(&mut d, 1);
    assert_eq!(
        status(&d),
        "These fields changed. Reload them before saving your draft"
    );
    assert_eq!(
        field_text(&d, Role::TextInput, "Store").as_deref(),
        Some("Market"),
        "the draft is kept"
    );
    let shown = values_of(&d.c.w.store.peek(GROCERIES, common::field("schema_values"))).unwrap();
    assert_eq!(
        shown.fields.get("f_store").and_then(|s| s.as_str()),
        Some("Corner shop"),
        "the earlier values are back"
    );
}

#[test]
fn an_accepted_change_can_be_undone_and_a_draft_discarded() {
    let (mut d, _r) = answered(true);
    choose_groceries(&mut d);
    let store = d.find(Role::TextInput, "Store").unwrap();
    d.w().set_field_text(store, "Market");
    pump_popups(&mut d, 1);
    d.click(Role::Button, "Apply values and assertions")
        .unwrap();
    pump_popups(&mut d, 1);
    let id = values_sent(&d)[0].0;
    receipt(&mut d, 2, id, None);
    pump_popups(&mut d, 1);
    assert_eq!(status(&d), "Saved values and preset assertions");
    d.click(Role::Button, "Undo last change").unwrap();
    pump_popups(&mut d, 1);
    let undo = &values_sent(&d)[1].1;
    assert_eq!(
        undo["fields"]["f_store"], "Corner shop",
        "the values before the change"
    );
    assert_eq!(undo["remove"], false, "the schema was attached before");
    let id = values_sent(&d)[1].0;
    receipt(&mut d, 3, id, None);
    pump_popups(&mut d, 1);
    let store = d.find(Role::TextInput, "Store").unwrap();
    d.w().set_field_text(store, "Bakery on the corner");
    pump_popups(&mut d, 1);
    d.click(Role::Button, "Discard draft").unwrap();
    pump_popups(&mut d, 1);
    assert_eq!(status(&d), "Draft discarded");
    assert_eq!(
        field_text(&d, Role::TextInput, "Store").as_deref(),
        Some("Corner shop"),
        "the Record's value again (the undo was accepted)"
    );
}

#[test]
fn a_choice_menu_picks_one_or_toggles_many_and_previews_presets() {
    let (mut d, _r) = answered(true);
    choose_groceries(&mut d);
    d.click(Role::ComboBox, "Aisle").unwrap();
    pump_popups(&mut d, 1);
    assert!(d.find(Role::Button, "✓ Dairy").is_some());
    d.click(Role::Button, "○ Bakery").unwrap();
    pump_popups(&mut d, 1);
    assert!(
        d.find(Role::Button, "✓ Dairy").is_none(),
        "a single choice closes its menu"
    );
    let aisle = d.find(Role::ComboBox, "Aisle").unwrap();
    assert_eq!(d.c.w.text_of(aisle).as_deref(), Some("Aisle: Bakery"));
    assert!(
        d.find(
            Role::Label,
            "Preset assertion preview · Manual assertions are preserved."
        )
        .is_some()
    );
    assert!(
        d.find(
            Role::Label,
            "Remove if created by this selection: #section → Dairy"
        )
        .is_some()
    );
    d.click(Role::ComboBox, "Tags").unwrap();
    pump_popups(&mut d, 1);
    assert!(
        d.find(Role::Button, "○ Organic (archived)").is_none(),
        "an archived choice only while chosen"
    );
    d.click(Role::Button, "○ Weekly").unwrap();
    pump_popups(&mut d, 1);
    assert!(
        d.find(Role::Button, "✓ Weekly").is_some(),
        "a multiple choice keeps its menu open"
    );
    let tags = d.find(Role::ComboBox, "Tags").unwrap();
    assert_eq!(d.c.w.text_of(tags).as_deref(), Some("Tags: Weekly"));
}

#[test]
fn hiding_and_read_only_schemas() {
    let (mut d, _r) = answered(true);
    choose_groceries(&mut d);
    d.click(
        Role::Button,
        "Hide schema and remove its managed assertions",
    )
    .unwrap();
    pump_popups(&mut d, 1);
    let (id, v) = values_sent(&d)[0].clone();
    assert_eq!(v["remove"], true);
    receipt(&mut d, 2, id, None);
    pump_popups(&mut d, 1);
    assert_eq!(
        status(&d),
        "Hidden values are kept. Manual assertions remain."
    );
    let (mut d, _r) = answered(false);
    choose_groceries(&mut d);
    assert!(d.find(Role::Label, "Read only").is_some());
    assert!(
        d.find(Role::Button, "Apply values and assertions")
            .is_none()
    );
    assert_eq!(
        label_text(&d, "Store").as_deref(),
        Some("Store: Corner shop")
    );
}

#[test]
fn without_a_record_the_schemas_are_listed_and_values_are_read_only() {
    let (d, _r) = open(None);
    assert_eq!(
        subscriptions(&d),
        vec![(SUB, "extension schemas".to_string())]
    );
    assert_eq!(label_text(&d, "Record hint").as_deref(), Some(""));
}

#[test]
fn the_chosen_schema_is_saved_with_the_editor() {
    let (mut d, r) = answered(true);
    choose_groceries(&mut d);
    assert_eq!(
        r.settings(&d.c.w, 1),
        Some(Kind::Extensions(ExtensionsDef::editor(
            Some(R),
            SUB,
            Some(501)
        )))
    );
    d.click(Role::Button, "Choose schema or field").unwrap();
    pump_popups(&mut d, 1);
    assert!(
        d.find(Role::TextInput, "Find schema").is_some(),
        "back to the list"
    );
}

/// Activates the named control from the keyboard: the form is taller than the panel, so a
/// control may be scrolled out of the reach of a press.
fn activate(d: &mut StageDouble, role: Role, name: &str) {
    let n = d
        .find(role, name)
        .unwrap_or_else(|| panic!("no {role:?} named {name:?}"));
    d.focus = Some(1);
    d.w().set_focus(Some(n));
    d.press(keysym::RETURN);
    pump_popups(d, 1);
}

/// Sets the text of the named field, as typing would.
fn fill(d: &mut StageDouble, name: &str, text: &str) {
    let n = d
        .find(Role::TextInput, name)
        .unwrap_or_else(|| panic!("no field named {name:?}"));
    d.w().set_field_text(n, text);
    pump_popups(d, 1);
}

/// Chooses `choice` in the dropdown named `name`.
fn choose(d: &mut StageDouble, name: &str, choice: &str) {
    activate(d, Role::ComboBox, name);
    d.click(Role::Button, choice)
        .unwrap_or_else(|e| panic!("{choice}: {e}"));
    pump_popups(d, 1);
}

/// Every schema save sent: (mutation, schema, revision, definition).
fn schema_saves(d: &StageDouble) -> Vec<(u64, Option<u64>, u64, serde_json::Value)> {
    d.c.w
        .store
        .out
        .iter()
        .filter_map(|q| match q {
            Request::Action { id, action, .. } => match RecordAction::parse(action) {
                Some(RecordAction::SaveSchema {
                    schema,
                    revision,
                    definition,
                }) => Some((
                    *id,
                    schema,
                    revision,
                    serde_json::from_str(&definition).expect("a definition"),
                )),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn new_schema_opens_the_form_and_saves_the_schema_whole() {
    let (mut d, r) = answered(true);
    activate(&mut d, Role::Button, "New schema");
    assert_eq!(
        field_text(&d, Role::TextInput, "Schema name").as_deref(),
        Some(schema::NEW_SCHEMA)
    );
    assert_eq!(
        d.c.w.focus.map(|f| f.1),
        d.find(Role::TextInput, "Schema name"),
        "the keyboard goes to the name"
    );
    assert!(
        d.find(Role::Button, "Single choice").is_some(),
        "one field, named after its type"
    );
    assert_eq!(
        field_text(&d, Role::TextInput, "Field name").as_deref(),
        Some("Single choice"),
        "it is selected"
    );
    assert_eq!(
        label_text(&d, "Field type shown").as_deref(),
        Some("Type: Single choice")
    );
    assert!(
        d.find(Role::Button, "New choice · 0 assertions").is_some(),
        "holding one choice"
    );
    fill(&mut d, "Schema name", "Task");
    let field_name = d.find(Role::TextInput, "Field name").unwrap();
    fill(&mut d, "Field name", "State");
    assert!(d.find(Role::Button, "State").is_some());
    assert_eq!(
        d.find(Role::TextInput, "Field name"),
        Some(field_name),
        "the field's part kept its rows"
    );
    choose(&mut d, "Add field", "Checkbox");
    assert_eq!(
        field_text(&d, Role::TextInput, "Field name").as_deref(),
        Some("Checkbox")
    );
    assert!(d.find(Role::Button, "Add choice").is_none());
    choose(&mut d, "Field type", "Multiple choices");
    assert_eq!(
        label_text(&d, "Field type shown").as_deref(),
        Some("Type: Multiple choices")
    );
    assert!(d.find(Role::Button, "New choice · 0 assertions").is_some());
    choose(&mut d, "Field type", "Checkbox");
    assert!(
        d.find(Role::Button, "Add choice").is_none(),
        "a type without choices drops them"
    );
    activate(&mut d, Role::Button, "State");
    activate(&mut d, Role::Button, "New choice · 0 assertions");
    fill(&mut d, "Choice label", "Open");
    assert!(d.find(Role::Button, "Open · 0 assertions").is_some());
    activate(&mut d, Role::Button, "Add preset assertion");
    fill(&mut d, "Assertion concept", "needs");
    fill(&mut d, "Object Record (optional)", " Dairy ");
    fill(&mut d, "Quantity (optional)", "2");
    assert!(d.find(Role::Button, "Open · 1 assertions").is_some());
    activate(&mut d, Role::Button, "Save schema");
    let saves = schema_saves(&d);
    assert_eq!(saves.len(), 1);
    assert_eq!((saves[0].1, saves[0].2), (None, 0), "a new schema");
    let def = &saves[0].3;
    assert_eq!(
        (def["name"].clone(), def["fields"].as_array().map(Vec::len)),
        (serde_json::json!("Task"), Some(2))
    );
    let state = &def["fields"][0];
    assert_eq!(
        (
            state["name"].clone(),
            state["kind"].clone(),
            state["archived"].clone()
        ),
        (
            serde_json::json!("State"),
            serde_json::json!("select"),
            serde_json::json!(false)
        )
    );
    assert!(
        state["id"]
            .as_str()
            .is_some_and(|id| id.starts_with("field_")),
        "an identity of its own"
    );
    assert_eq!(state["choices"][0]["name"], "Open");
    assert_eq!(
        state["choices"][0]["assertions"],
        serde_json::json!([{ "predicate": "needs", "object": "Dairy", "quantity": "2", "unit": null }]),
        "names as typed, trimmed: the backend resolves them"
    );
    assert_eq!(
        (
            def["fields"][1]["kind"].clone(),
            def["fields"][1]["choices"].clone()
        ),
        (serde_json::json!("boolean"), serde_json::json!([]))
    );
    assert_eq!(status(&d), "Saving…");
    activate(&mut d, Role::Button, "Save schema");
    assert_eq!(schema_saves(&d).len(), 1);
    d.c.bus.push_back(Envelope {
        stamp: 2,
        body: Body::Receipt(Receipt::Mutation {
            id: saves[0].0,
            result: Ok(MutationOk {
                record_rev: 2,
                warnings: Vec::new(),
                created: Some(777),
            }),
        }),
    });
    pump_popups(&mut d, 1);
    assert_eq!(status(&d), schema::SAVED);
    assert!(
        d.find(Role::TextInput, "Schema name").is_none(),
        "the form closed"
    );
    assert_eq!(
        r.settings(d.w(), 1),
        Some(Kind::Extensions(ExtensionsDef::editor(
            Some(R),
            SUB,
            Some(777)
        ))),
        "the saved schema is the chosen one"
    );
    assert!(
        d.find(Role::Label, "Loading schemas and fields…").is_some(),
        "until its row arrives"
    );
}

#[test]
fn edit_schema_keeps_identities_and_saved_types_and_a_refusal_keeps_the_draft() {
    let (mut d, _r) = answered(true);
    activate(&mut d, Role::Button, "Edit schema");
    assert_eq!(
        field_text(&d, Role::TextInput, "Schema name").as_deref(),
        Some("Groceries")
    );
    for name in [
        "Store",
        "Budget",
        "Urgent",
        "Aisle",
        "Tags",
        "Old (archived)",
    ] {
        assert!(d.find(Role::Button, name).is_some(), "{name} is listed");
    }
    assert!(d.find(Role::ComboBox, "Field type").is_none());
    assert!(d.find(Role::Label, schema::FIXED_TYPE).is_some());
    activate(&mut d, Role::Button, "Back");
    assert!(d.find(Role::TextInput, "Schema name").is_none());
    activate(&mut d, Role::Button, "Edit schema");
    activate(&mut d, Role::Button, "Archive field");
    assert!(d.find(Role::Button, "Store (archived)").is_some());
    assert!(
        d.find(Role::Button, "Restore field").is_some(),
        "the button now restores it"
    );
    activate(&mut d, Role::Button, "Move field down");
    activate(&mut d, Role::Button, "Aisle");
    activate(&mut d, Role::Button, "Dairy · 1 assertions");
    assert_eq!(
        field_text(&d, Role::TextInput, "Assertion concept").as_deref(),
        Some("section")
    );
    fill(&mut d, "Choice label", "Dairy and eggs");
    activate(&mut d, Role::Button, "Back");
    assert_eq!(status(&d), schema::UNSAVED);
    assert!(d.find(Role::TextInput, "Schema name").is_some());
    activate(&mut d, Role::Button, "Save schema");
    let saves = schema_saves(&d);
    assert_eq!(
        (saves.len(), saves[0].1, saves[0].2),
        (1, Some(501), 2),
        "the saved schema, at the revision read"
    );
    let def = &saves[0].3;
    let ids: Vec<&str> = def["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .filter_map(|f| f["id"].as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "f_budget", "f_store", "f_urgent", "f_aisle", "f_tags", "f_old"
        ],
        "moved, every identity kept"
    );
    assert_eq!(
        (
            def["fields"][1]["archived"].clone(),
            def["fields"][1]["kind"].clone()
        ),
        (serde_json::json!(true), serde_json::json!("text"))
    );
    let aisle = &def["fields"][3];
    assert_eq!(
        (
            aisle["choices"][0]["id"].clone(),
            aisle["choices"][0]["name"].clone()
        ),
        (
            serde_json::json!("c_dairy"),
            serde_json::json!("Dairy and eggs")
        ),
        "renamed, its identity kept"
    );
    assert_eq!(
        aisle["choices"][0]["assertions"],
        serde_json::json!([{ "predicate": "section", "object": "Dairy", "quantity": null, "unit": null }])
    );
    receipt(
        &mut d,
        2,
        saves[0].0,
        Some("The schema changed. Reload it before saving your draft"),
    );
    pump_popups(&mut d, 1);
    assert_eq!(
        status(&d),
        "The schema changed. Reload it before saving your draft"
    );
    assert_eq!(
        field_text(&d, Role::TextInput, "Choice label").as_deref(),
        Some("Dairy and eggs")
    );
    activate(&mut d, Role::Button, "Discard draft");
    assert_eq!(status(&d), "Draft discarded");
    assert!(d.find(Role::TextInput, "Schema name").is_none());
    assert!(
        d.find(Role::Button, "Edit Record values").is_some(),
        "the list again"
    );
}

#[test]
fn a_schema_is_checked_before_it_is_sent_and_a_values_draft_keeps_the_form_closed() {
    let (mut d, _r) = answered(true);
    activate(&mut d, Role::Button, "New schema");
    fill(&mut d, "Schema name", "   ");
    activate(&mut d, Role::Button, "Save schema");
    assert_eq!(status(&d), "Give the schema a name and 1–64 fields");
    assert!(schema_saves(&d).is_empty(), "refused before sending");
    fill(&mut d, "Schema name", "Task");
    activate(&mut d, Role::Button, "New choice · 0 assertions");
    activate(&mut d, Role::Button, "Add preset assertion");
    activate(&mut d, Role::Button, "Save schema");
    assert_eq!(
        status(&d),
        "Invalid preset assertion",
        "a preset needs its concept"
    );
    activate(&mut d, Role::Button, "Remove preset");
    assert!(d.find(Role::TextInput, "Assertion concept").is_none());
    activate(&mut d, Role::Button, "Discard draft");
    choose_groceries(&mut d);
    fill(&mut d, "Store", "Market");
    activate(&mut d, Role::Button, "New schema");
    assert_eq!(status(&d), schema::UNSAVED);
    assert!(d.find(Role::TextInput, "Schema name").is_none());
}

const MILK: u64 = 31;
const BREAD: u64 = 32;

/// The newest subscription whose query starts with `prefix`: (sub, query).
fn asked(d: &StageDouble, prefix: &str) -> Option<(u32, String)> {
    subscriptions(d)
        .into_iter()
        .rev()
        .find(|(_, q)| q.starts_with(prefix))
}

#[test]
fn browse_records_picks_the_editors_record_from_a_list_that_narrows_as_it_is_typed() {
    let (mut d, r) = open(None);
    snapshot(&mut d, SUB, 1, vec![]);
    pump_popups(&mut d, 1);
    assert_eq!(
        label_text(&d, "Record hint").as_deref(),
        Some(""),
        "no schema chosen: no hint"
    );
    d.click(Role::Button, "Browse Records").unwrap();
    pump_popups(&mut d, 1);
    let filter = d
        .find(Role::TextInput, "Find by name")
        .expect("the picker's filter");
    assert_eq!(
        d.c.w.focus.map(|f| f.1),
        Some(filter),
        "the filter takes the keyboard"
    );
    let (sub, q) = asked(&d, "pick records:").expect("the picker's query");
    assert_eq!(q, "pick records: ");
    assert_eq!(
        label_text(&d, "Results status").as_deref(),
        Some(pick::LOADING)
    );
    snapshot(
        &mut d,
        sub,
        1,
        vec![
            row(MILK, &[("head", text("Buy milk")), ("slug", text("milk"))]),
            row(BREAD, &[("slug", text("bread"))]),
        ],
    );
    pump_popups(&mut d, 1);
    assert!(d.find(Role::Button, "Buy milk").is_some());
    assert!(
        d.find(Role::Button, "@bread").is_some(),
        "a Record without a title is listed by its slug"
    );
    d.text("mil");
    pump_popups(&mut d, 1);
    assert_eq!(
        asked(&d, "pick records:").map(|(_, q)| q).as_deref(),
        Some("pick records: mil"),
        "re-issued as it is typed"
    );
    assert!(
        d.find(Role::Button, "Buy milk").is_some(),
        "the results stay until the newer answer lands"
    );
    d.click(Role::Button, "Buy milk").unwrap();
    pump_popups(&mut d, 1);
    assert!(
        d.find(Role::TextInput, "Find by name").is_none(),
        "the picker closed"
    );
    assert_eq!(
        asked(&d, "extension").map(|(_, q)| q).as_deref(),
        Some("extensions of record 31")
    );
    assert_eq!(
        label_text(&d, "Record").as_deref(),
        Some("Record: Buy milk"),
        "under the name it was picked by"
    );
    assert_eq!(label_text(&d, "Record hint").as_deref(), Some(""));
    assert_eq!(
        r.settings(d.w(), 1),
        Some(Kind::Extensions(ExtensionsDef::editor(
            Some(MILK),
            SUB,
            None
        ))),
        "saved with the editor"
    );
    let b = d.find(Role::Button, "Browse Records").unwrap();
    assert_eq!(
        d.c.w.focus.map(|f| f.1),
        Some(b),
        "the keyboard is back on its button"
    );
}

#[test]
fn open_record_finds_a_typed_reference_and_a_draft_keeps_the_record() {
    let (mut d, _r) = answered(true);
    let reference = d
        .find(Role::TextInput, "Record reference (optional)")
        .unwrap();
    d.w().set_field_text(reference, "  @milk ");
    activate(&mut d, Role::Button, "Open Record");
    let (sub, q) = asked(&d, "record reference:").expect("the lookup");
    assert_eq!(q, "record reference: @milk");
    snapshot(
        &mut d,
        sub,
        1,
        vec![row(
            MILK,
            &[("head", text("Buy milk")), ("slug", text("milk"))],
        )],
    );
    pump_popups(&mut d, 1);
    assert_eq!(
        asked(&d, "extension").map(|(_, q)| q).as_deref(),
        Some("extensions of record 31")
    );
    assert_eq!(
        label_text(&d, "Record").as_deref(),
        Some("Record: Buy milk")
    );
    assert!(
        d.c.w
            .store
            .out
            .iter()
            .any(|q| matches!(q, Request::Unsubscribe { sub: s } if *s == sub)),
        "the lookup ends with its answer"
    );
    d.w().set_field_text(reference, "nobody");
    activate(&mut d, Role::Button, "Open Record");
    let (sub, _) = asked(&d, "record reference:").expect("the lookup");
    snapshot(&mut d, sub, 1, vec![]);
    pump_popups(&mut d, 1);
    assert_eq!(status(&d), "This Record is unavailable");
    assert_eq!(
        asked(&d, "extension").map(|(_, q)| q).as_deref(),
        Some("extensions of record 31"),
        "the Record stays"
    );
    d.w()
        .set_field_text(reference, &"x".repeat(ext::REFERENCE_BYTES + 1));
    activate(&mut d, Role::Button, "Open Record");
    assert_eq!(
        status(&d),
        "Choose a Record from the list or enter its reference"
    );
    d.w().set_field_text(reference, "");
    activate(&mut d, Role::Button, "Open Record");
    assert_eq!(
        asked(&d, "extension").map(|(_, q)| q).as_deref(),
        Some("extension schemas"),
        "blank: no Record"
    );
    assert_eq!(
        label_text(&d, "Record hint").as_deref(),
        Some(""),
        "no schema chosen: no hint"
    );
}

#[test]
fn a_draft_of_values_keeps_the_editors_record() {
    let (mut d, _r) = answered(true);
    choose_groceries(&mut d);
    fill(&mut d, "Store", "Market");
    let reference = d
        .find(Role::TextInput, "Record reference (optional)")
        .unwrap();
    d.w().set_field_text(reference, "@milk");
    activate(&mut d, Role::Button, "Open Record");
    assert_eq!(
        status(&d),
        "Apply or discard your draft before changing Records"
    );
    assert!(
        asked(&d, "record reference:").is_none(),
        "nothing is looked up"
    );
    activate(&mut d, Role::Button, "Browse Records");
    let (sub, _) = asked(&d, "pick records:").expect("the picker's query");
    snapshot(
        &mut d,
        sub,
        1,
        vec![row(MILK, &[("head", text("Buy milk"))])],
    );
    pump_popups(&mut d, 1);
    d.click(Role::Button, "Buy milk").unwrap();
    pump_popups(&mut d, 1);
    assert_eq!(status(&d), "Save or discard your draft first");
    assert_eq!(
        asked(&d, "extension").map(|(_, q)| q).as_deref(),
        Some("extensions of record 7"),
        "the Record stays"
    );
}

#[test]
fn a_presets_pickers_fill_its_parts_with_what_was_picked() {
    let (mut d, _r) = answered(true);
    activate(&mut d, Role::Button, "New schema");
    activate(&mut d, Role::Button, "New choice · 0 assertions");
    activate(&mut d, Role::Button, "Add preset assertion");
    activate(&mut d, Role::Button, "Choose assertion concept");
    let (sub, q) = asked(&d, "pick concepts:").expect("the picker's query");
    assert_eq!(q, "pick concepts: ");
    snapshot(
        &mut d,
        sub,
        1,
        vec![
            row(71, &[("name", text("needs"))]),
            row(72, &[("name", text("section"))]),
        ],
    );
    pump_popups(&mut d, 1);
    d.press(keysym::RETURN);
    pump_popups(&mut d, 1);
    assert_eq!(
        field_text(&d, Role::TextInput, "Assertion concept").as_deref(),
        Some("needs"),
        "shown by its name"
    );
    activate(&mut d, Role::Button, "Choose object Record");
    let (sub, _) = asked(&d, "pick records:").expect("the picker's query");
    snapshot(
        &mut d,
        sub,
        1,
        vec![row(MILK, &[("head", text("Buy milk"))])],
    );
    pump_popups(&mut d, 1);
    d.click(Role::Button, "Buy milk").unwrap();
    pump_popups(&mut d, 1);
    assert_eq!(
        field_text(&d, Role::TextInput, "Object Record (optional)").as_deref(),
        Some("Buy milk")
    );
    fill(&mut d, "Unit concept (optional)", "litre");
    fill(&mut d, "Quantity (optional)", "2");
    activate(&mut d, Role::Button, "Save schema");
    let saves = schema_saves(&d);
    assert_eq!(saves.len(), 1, "{}", status(&d));
    let preset = &saves[0].3["fields"][0]["choices"][0]["assertions"][0];
    assert_eq!(
        preset,
        &serde_json::json!({ "predicate": { "id": 71 }, "object": { "id": 31 }, "quantity": "2", "unit": "litre" }),
        "picked parts by what was picked, a typed one as text"
    );
}

/// A Dropdown Sand on "Buy milk", answered.
fn dropdown(schema: Option<u64>, field: Option<&str>) -> (StageDouble, Records) {
    let (mut d, r) = setup();
    let scope = Scope::Dropdown {
        field: field.map(std::sync::Arc::from),
    };
    d.w().add_item(
        1,
        "Dropdown Sand",
        r.builder(Kind::Extensions(ExtensionsDef {
            record: Some(R),
            sub: SUB,
            schema,
            scope,
        })),
    );
    d.place(1, [0.0, 0.0], [660.0, 640.0], Lod::Live);
    d.focus = Some(1);
    pump_popups(&mut d, 1);
    d.attach();
    snapshot(&mut d, SUB, 1, rows(true));
    pump_popups(&mut d, 1);
    (d, r)
}

#[test]
fn a_dropdown_sand_offers_choice_fields_and_shows_only_the_one_chosen() {
    let (mut d, r) = dropdown(None, None);
    assert!(d.find(Role::Label, "Dropdown Sand").is_some());
    assert!(d.find(Role::Button, "Aisle · Single choice").is_some());
    assert!(d.find(Role::Button, "Tags · Multiple choices").is_some());
    assert!(
        d.find(Role::Button, "Store · Text").is_none(),
        "only choice fields"
    );
    assert!(
        d.find(Role::Button, "Use this schema").is_none()
            && d.find(Role::Button, "Edit Record values").is_none()
    );
    d.click(Role::Button, "Aisle · Single choice").unwrap();
    pump_popups(&mut d, 1);
    assert!(d.find(Role::ComboBox, "Aisle").is_some());
    assert!(d.find(Role::TextInput, "Store").is_none() && d.find(Role::ComboBox, "Tags").is_none());
    assert!(
        d.find(Role::Button, "Apply values and assertions")
            .is_some()
    );
    let saved = ExtensionsDef {
        record: Some(R),
        sub: SUB,
        schema: Some(501),
        scope: Scope::Dropdown {
            field: Some("f_aisle".into()),
        },
    };
    assert_eq!(
        r.settings(d.w(), 1),
        Some(Kind::Extensions(saved)),
        "its schema and its field are saved"
    );
    activate(&mut d, Role::Button, "Choose schema or field");
    assert!(d.find(Role::Button, "Tags · Multiple choices").is_some());
    assert!(d.find(Role::ComboBox, "Aisle").is_none());
    let (d, _r) = dropdown(Some(501), Some("f_gone"));
    assert!(d.find(Role::Label, "Field unavailable").is_some());
    assert!(d.find(Role::ComboBox, "Aisle").is_none());
}
