//! The previous Demeter Castle's tests, on the controller, the editor, the pages and the saved
//! state (none of them needs a World: the placement only carries fields and Cell replies to them).
use super::*;
use controller::{Effect, act, failed, reply};
use nucleus::demeter::{Bounds, FoodChoice, NutrientBound, Unit};
use serde_json::json;

fn exact(value: &str) -> nucleus::DecimalValue {
    demeter::exact(value).unwrap()
}

fn fixture() -> DemeterCastle {
    let id = nucleus::new_uid("r");
    let mut state = DemeterCastle::default();
    state.ready = true;
    state.config = Config::new("2026-10-25".into());
    state.config.days = 2;
    state.config.horizon_days = 14;
    state.config.manual.bounds.push(NutrientBound {
        nutrient: "energy_kcal".into(),
        unit: Unit::Kcal,
        bounds: Bounds {
            lower: Some(exact("100")),
            upper: None,
        },
        scope: "total".into(),
        source: "Personal target".into(),
    });
    state.config.foods.push(FoodChoice {
        food: id.clone(),
        bounds: Vec::new(),
        acquisition: Acquisition::Buy,
        volume_ml_per_g: None,
    });
    state.selected_food = Some(id.clone());
    state.tab = Tab::Foods;
    state.catalog = json!({"foods":[{"uid":id,"label":"Measured cooked food"}],"offers":[],"templates":[],"references":[],"plans":[],"vocabulary":{}}).into();
    state
}

/// The fields the current page shows, by key, with the text each starts with.
fn fields(state: &DemeterCastle) -> BTreeMap<String, String> {
    let mut fields = BTreeMap::new();
    for control in pages::page(state).controls {
        control.each(&mut |c| {
            if let Control::Field { key, value, .. } = c {
                fields.insert(key.clone(), value.clone());
            }
        });
    }
    fields
}

/// Every control of the current page, the controls of its rows included.
fn controls(state: &DemeterCastle) -> Vec<Control<Operation>> {
    let mut all = Vec::new();
    for control in pages::page(state).controls {
        control.each(&mut |c| all.push(c.clone()));
    }
    all
}

/// Types `value` into the field `name` of the current page, as the placement captures it.
fn edit(state: &mut DemeterCastle, name: &str, value: &str) -> Result<(), String> {
    let key = editor::key(state, name);
    let page = pages::page(state);
    let initial = fields(state);
    assert!(initial.contains_key(&key), "the page shows {key}");
    let mut current = initial.clone();
    current.insert(key, value.into());
    editor::capture(state, &current, &initial, &page.bounds)
}

fn value(state: &DemeterCastle, name: &str) -> String {
    let key = editor::key(state, name);
    fields(state)
        .remove(&key)
        .unwrap_or_else(|| panic!("the page shows {key}"))
}

fn run(state: &mut DemeterCastle, op: Operation) -> Vec<Effect> {
    act(state, op).unwrap()
}

fn requests(effects: &[Effect]) -> Vec<&Command> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Request(command, _) => Some(command),
            _ => None,
        })
        .collect()
}

fn tab_buttons(state: &DemeterCastle) -> Vec<(Tab, bool)> {
    pages::page(state)
        .pages
        .into_iter()
        .filter_map(|control| match control {
            Control::Button {
                op: Operation::Tab(tab),
                selected,
                ..
            } => Some((tab, selected)),
            _ => None,
        })
        .collect()
}

const TABS: [Tab; 11] = [
    Tab::Plan,
    Tab::Profile,
    Tab::Requirements,
    Tab::Foods,
    Tab::Prices,
    Tab::Stock,
    Tab::Nutrition,
    Tab::Results,
    Tab::Meals,
    Tab::Shopping,
    Tab::Production,
];
/// The Castle's four pages.
const PAGES: [Tab; 4] = [Tab::Requirements, Tab::Foods, Tab::Results, Tab::Production];

#[test]
fn opening_a_new_store_placement_preserves_its_receipt() {
    let item = crate::store::native_item(&ENTRY);
    let mut state = persistence::restore(&item.settings).unwrap();
    assert_eq!(persistence::save(&state).unwrap(), item.settings);
    state.search = "typed by the user".into();
    assert_ne!(persistence::save(&state).unwrap(), item.settings);
}

#[test]
fn empty_zero_fixed_and_excluded_food_bounds_survive_the_controls() {
    let mut state = fixture();
    let food = state.selected_food.clone().unwrap();
    let upper = format!("food:{food}:day:upper");
    edit(&mut state, &upper, "0").unwrap();
    assert_eq!(
        state.config.foods[0].bounds[0].bounds.upper,
        Some(exact("0"))
    );
    assert!(state.config.foods[0].bounds[0].bounds.lower.is_none());
    edit(&mut state, &upper, "").unwrap();
    assert!(state.config.foods[0].bounds.is_empty());
    edit(&mut state, &format!("food:{food}:fixed"), "125").unwrap();
    run(&mut state, Operation::Fixed);
    let bounds = &state.config.foods[0].bounds[0].bounds;
    assert_eq!(bounds.lower, bounds.upper);
    assert_eq!(bounds.lower, Some(exact("125")));
    run(&mut state, Operation::Exclude(true));
    assert_eq!(value(&state, &upper), "0");
    run(&mut state, Operation::Exclude(false));
    assert_eq!(value(&state, &upper), "");
}

#[test]
fn drafts_are_specific_to_each_food_and_the_saved_editor_keeps_unfinished_values() {
    let mut state = fixture();
    state.tab = Tab::Prices;
    let first = state.selected_food.clone().unwrap();
    let second = nucleus::new_uid("r");
    let saved_offer = nucleus::new_uid("r");
    let other_offer = nucleus::new_uid("r");
    state
        .drafts
        .insert(format!("{first}|offer:id"), saved_offer.clone());
    state
        .drafts
        .insert(format!("{second}|offer:id"), other_offer.clone());
    state.catalog.edit()["foods"]
        .as_array_mut()
        .unwrap()
        .push(json!({"uid":second,"label":"Second food"}));
    edit(&mut state, "offer:price", "1.25").unwrap();
    run(&mut state, Operation::Select(second.clone()));
    assert_eq!(value(&state, "offer:price"), "");
    edit(&mut state, "offer:price", "8").unwrap();
    reply(&mut state, Reply::Offer,
        json!({"offer":saved_offer,"market":{"offer":{"id":saved_offer,"food":first},"vendor":"market"}})).unwrap();
    assert!(!state.drafts.contains_key(&format!("{first}|offer:id")));
    assert_eq!(
        state.drafts.get(&format!("{second}|offer:id")),
        Some(&other_offer)
    );
    assert!(state.config.offers.contains(&saved_offer));
    run(&mut state, Operation::Select(first.clone()));
    assert_eq!(value(&state, "offer:price"), "1.25");
    run(&mut state, Operation::Tab(Tab::Foods));
    let upper = format!("food:{first}:day:upper");
    assert!(edit(&mut state, &upper, "unfinished").is_err());
    assert_eq!(value(&state, &upper), "unfinished");

    let saved = persistence::save(&state).unwrap();
    let mut restored = persistence::restore(&saved).unwrap();
    assert_ne!(restored.session, state.session);
    assert!(!restored.ready);
    assert_eq!(value(&restored, &upper), "unfinished");
    run(&mut restored, Operation::Tab(Tab::Prices));
    assert_eq!(value(&restored, "offer:price"), "1.25");
}

#[test]
fn late_save_replies_preserve_newer_edits_and_a_new_plan_starts_a_new_session() {
    let mut state = fixture();
    let food = state.selected_food.clone().unwrap();
    let config = state.config.clone();
    let version = state.edit_version;
    let upper = format!("food:{food}:day:upper");
    edit(&mut state, &upper, "95").unwrap();
    let plan = nucleus::new_uid("r");
    reply(
        &mut state,
        Reply::Save(true, version),
        json!({"plan":plan,"saved":{"revision":1,"config":config}}),
    )
    .unwrap()
    .iter()
    .for_each(|effect| {
        assert!(
            !matches!(effect, Effect::Request(..)),
            "an earlier edit's save solves nothing"
        )
    });
    assert_eq!(value(&state, &upper), "95");
    assert!(state.changed);
    assert_eq!(state.plan.as_deref(), Some(plan.as_str()));
    assert_eq!(state.revision, 1);

    let session = state.session.clone();
    run(&mut state, Operation::New);
    assert_ne!(state.session, session);
    assert!(state.plan.is_none());
    let mut state = fixture();
    state.plan = Some(plan.clone());
    state.revision = 3;
    let before = state.config.clone();
    let version = state.edit_version;
    assert!(
        reply(
            &mut state,
            Reply::Save(false, version),
            json!({"plan":plan,"saved":{"revision":2,"config":Config::new("2027-01-01".into())}})
        )
        .unwrap()
        .is_empty()
    );
    assert_eq!(state.config, before);
}

#[test]
fn every_part_of_a_page_opens_its_page_of_the_four() {
    let mut state = fixture();
    for tab in TABS {
        run(&mut state, Operation::Tab(tab));
        assert_eq!(state.tab, tab.page());
        let buttons = tab_buttons(&state);
        assert_eq!(
            buttons.iter().map(|(tab, _)| *tab).collect::<Vec<_>>(),
            PAGES
        );
        assert_eq!(
            buttons
                .iter()
                .filter(|(_, selected)| *selected)
                .map(|(tab, _)| *tab)
                .collect::<Vec<_>>(),
            [tab.page()]
        );
        for (key, _) in fields(&state) {
            assert!(key.len() <= 256);
        }
    }
    state.tab = Tab::Shopping;
    assert_eq!(
        tab_buttons(&state)
            .iter()
            .find(|(_, selected)| *selected)
            .map(|(tab, _)| *tab),
        Some(Tab::Results)
    );
    let actions = pages::actions();
    assert!(actions.iter().any(|c| matches!(
        c,
        Control::Button {
            op: Operation::Save(true),
            ..
        }
    )));
    assert!(actions.iter().any(|c| matches!(
        c,
        Control::Button {
            op: Operation::Sources,
            ..
        }
    )));
}

#[test]
fn pages_that_read_the_cell_ask_for_their_data_when_opened() {
    let mut state = fixture();
    let food = state.selected_food.clone().unwrap();
    let effects = run(&mut state, Operation::Tab(Tab::Nutrition));
    assert!(matches!(requests(&effects)[..], [Command::FoodComposition { food: f }] if *f == food));
    assert!(
        reply(
            &mut state,
            Reply::Composition(nucleus::new_uid("r")),
            json!({"composition":{"basis_g":100}})
        )
        .unwrap()
        .is_empty()
    );
    assert!(state.composition.is_none());
    reply(
        &mut state,
        Reply::Composition(food),
        json!({"composition":{"basis_g":100,"nutrients":{"protein_g":"2"}}}),
    )
    .unwrap();
    assert!(state.composition.is_some());
    run(&mut state, Operation::ExpandComposition);
    assert!(state.composition_expanded);

    assert!(requests(&run(&mut state, Operation::Tab(Tab::Shopping))).is_empty());
    let plan = nucleus::new_uid("r");
    state.plan = Some(plan.clone());
    let effects = run(&mut state, Operation::Tab(Tab::Shopping));
    assert!(matches!(requests(&effects)[..], [Command::Shopping { plan: p }] if *p == plan));
}

#[test]
fn failed_requests_leave_editor_values_available_for_retry() {
    let mut state = fixture();
    run(&mut state, Operation::Tab(Tab::Prices));
    edit(&mut state, "offer:price", "7.50").unwrap();
    failed(&mut state, &Reply::Offer);
    assert_eq!(value(&state, "offer:price"), "7.50");
    state.running = true;
    failed(&mut state, &Reply::Poll);
    assert!(!state.running);
}

#[test]
fn live_shopping_makes_a_supermarket_plan_and_saves_it() {
    let mut state = fixture();
    let effects = run(&mut state, Operation::AutoShopping(true));
    assert!(state.config.auto_shopping && state.config.buy_all);
    assert_eq!(state.config.horizon_days, state.config.days);
    assert!(state.config.validate().is_ok());
    assert!(
        matches!(&effects[..], [Effect::Request(Command::Save { config, .. }, Reply::Save(false, _))] if config.auto_shopping)
    );
    run(&mut state, Operation::Tab(Tab::Plan));
    edit(&mut state, "days", "5").unwrap();
    assert_eq!(state.config.horizon_days, 5);
    run(&mut state, Operation::AutoShopping(false));
    assert!(!state.config.auto_shopping);
}

#[test]
fn a_shopping_reminder_needs_a_saved_unchanged_plan_and_a_local_time() {
    let mut state = fixture();
    assert!(act(&mut state, Operation::ShoppingReminder).is_err());
    let plan = nucleus::new_uid("r");
    state.plan = Some(plan.clone());
    state.changed = true;
    assert!(act(&mut state, Operation::ShoppingReminder).is_err());
    state.changed = false;
    state
        .drafts
        .insert("shopping:date".into(), "2099-03-01".into());
    state.drafts.insert("shopping:time".into(), "25:00".into());
    assert!(act(&mut state, Operation::ShoppingReminder).is_err());
    state.drafts.insert("shopping:time".into(), "09:30".into());
    let effects = run(&mut state, Operation::ShoppingReminder);
    let sent = requests(&effects);
    let [Command::ShoppingReminder { plan: p, first_at }] = sent[..] else {
        panic!("one reminder request")
    };
    assert_eq!(p, &plan);
    let first = chrono::DateTime::parse_from_rfc3339(first_at)
        .unwrap()
        .with_timezone(&chrono::Local);
    assert_eq!(
        first.format("%Y-%m-%d %H:%M").to_string(),
        "2099-03-01 09:30"
    );
    editor::retain_auxiliary(&mut state.drafts);
    assert!(
        state.drafts.contains_key("shopping:date") && state.drafts.contains_key("shopping:time")
    );
}

#[test]
fn the_shopping_list_belongs_to_its_plan_and_items_are_checked_off() {
    let mut state = fixture();
    assert!(act(&mut state, Operation::OpenShoppingProtein).is_err());
    let plan = nucleus::new_uid("r");
    state.plan = Some(plan.clone());
    let need = nucleus::new_uid("r");
    let list = json!({"plan":plan,"query":null,"rows":[{"uid":need,"head":"Buy rice","quantity":"-300","extension":{"task":{"on":"2026-10-25"}}}],"reminder":null});
    assert!(
        reply(
            &mut state,
            Reply::Shopping,
            json!({"plan":nucleus::new_uid("r"),"rows":[]})
        )
        .unwrap()
        .is_empty()
    );
    assert!(state.shopping.is_none());
    reply(&mut state, Reply::Shopping, list).unwrap();
    assert!(state.shopping.is_some());
    state.tab = Tab::Shopping;
    let page = controls(&state);
    assert!(
        page.iter()
            .any(|c| matches!(c, Control::Label(text) if text.starts_with("Buy rice — 300 g")))
    );
    assert!(page.iter().any(
        |c| matches!(c, Control::Button { op: Operation::CompleteShopping(n), .. } if *n == need)
    ));
    let effects = run(&mut state, Operation::CompleteShopping(need.clone()));
    assert!(
        matches!(&effects[..], [Effect::Request(Command::CompleteShopping { plan: p, need: n }, Reply::Shopping)] if *p == plan && *n == need)
    );
}

#[test]
fn a_linked_profile_fills_the_measurements_unless_newer_edits_arrived() {
    let mut state = fixture();
    let record = nucleus::new_uid("r");
    let profile = Profile {
        age: 41,
        group: ReferenceGroup::Female,
        weight_kg: exact("62"),
        height_cm: exact("166"),
        activity_factor: exact("1.5"),
        energy_override_kcal: None,
    };
    state.tab = Tab::Profile;
    state.drafts.insert("profile-record".into(), record.clone());
    let effects = run(&mut state, Operation::ProfileRecord(false));
    let version = state.edit_version;
    assert!(
        matches!(&effects[..], [Effect::Request(Command::ProfileRecord { record: Some(r), profile: None }, Reply::ProfileRecord(v))] if *r == record && *v == version)
    );
    let data = json!({"record":record,"profile":profile});
    let mut late = state.clone();
    late.edit_version += 1;
    reply(&mut late, Reply::ProfileRecord(version), data.clone()).unwrap();
    assert!(late.config.profile_record.is_none());
    reply(&mut state, Reply::ProfileRecord(version), data).unwrap();
    assert_eq!(
        state.config.profile_record.as_deref(),
        Some(record.as_str())
    );
    assert_eq!(state.config.profile.as_ref().map(|p| p.age), Some(41));
    assert!(!state.drafts.contains_key("profile-record") && state.changed);
    let effects = run(&mut state, Operation::ProfileRecord(true));
    assert!(
        matches!(&effects[..], [Effect::Request(Command::ProfileRecord { record: Some(r), profile: Some(p) }, _)] if *r == record && p.age == 41)
    );
    run(&mut state, Operation::UnlinkProfile);
    assert!(state.config.profile_record.is_none());
    state.config.profile_record = Some(record);
    run(&mut state, Operation::Profile(false));
    assert!(state.config.profile_record.is_none() && state.config.profile.is_none());
}

#[test]
fn meal_shares_are_named_whole_percentages_adding_to_a_hundred() {
    let mut state = fixture();
    run(&mut state, Operation::Tab(Tab::Meals));
    edit(&mut state, "meals", "Lunch=60, Dinner=40").unwrap();
    assert_eq!(
        state
            .config
            .meals
            .iter()
            .map(|m| (m.name.as_str(), m.percent))
            .collect::<Vec<_>>(),
        [("Lunch", 60), ("Dinner", 40)]
    );
    assert!(edit(&mut state, "meals", "Lunch=50").is_err());
    assert!(edit(&mut state, "meals", "Lunch").is_err());
    assert_eq!(state.config.meals.len(), 2);
    edit(&mut state, "meals", "").unwrap();
    assert!(state.config.meals.is_empty());
    run(&mut state, Operation::MealDay(1));
    assert_eq!(state.meal_day, 0);
}

#[test]
fn the_previous_interfaces_saved_editor_is_carried_by_the_import() {
    let mut old = serde_json::to_value(fixture()).unwrap();
    old["session"] = json!("demeter-editor-old");
    old["tab"] = json!("Requirements");
    let plan = nucleus::new_uid("r");
    old["plan"] = json!(plan);
    let text = import_state(&old).unwrap();
    let state = persistence::restore(&[(
        STATE_KEY.into(),
        lince_scene::Value::Text(text.as_str().into()),
    )])
    .unwrap();
    assert_eq!(state.plan.as_deref(), Some(plan.as_str()));
    assert_eq!(state.tab, Tab::Requirements);
    assert_ne!(state.session, "demeter-editor-old");
    old["budget_ms"] = json!(60_000);
    assert!(import_state(&old).is_err());
    assert!(import_state(&json!({"plan":"not a Record"})).is_err());
}
