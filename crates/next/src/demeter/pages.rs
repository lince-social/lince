//! Native Content presentation of the saved plan and its current Cell replies.
use super::{DemeterCastle, Operation, Page, Tab, catalog, editor};
use nucleus::demeter::{self, Acquisition, Period, ReferenceGroup, Unit};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

mod planning;
mod food;
mod outcomes;
mod shopping;
mod production;

pub(crate) const CREDITS: &[(&str, &str, &str)] = &[
    ("microlp", "Alexey Zatelepin and Specy", include_str!("../../licenses/demeter/microlp-Apache-2.0.txt")),
    ("sprs", "Vincent Barrielle and contributors", include_str!("../../licenses/demeter/sprs-MIT.txt")),
];

pub(super) fn page(state: &DemeterCastle) -> Page {
    let mut view = Page::default();
    view.button("Pages", Operation::ToggleSidebar);
    let tabs = [
        (Tab::Plan, "Plan"),
        (Tab::Profile, "Profile Record"),
        (Tab::Requirements, "Nutrient targets"),
        (Tab::Foods, "Food limits"),
        (Tab::Prices, "Prices"),
        (Tab::Stock, "Pantry"),
        (Tab::Nutrition, "Food composition"),
        (Tab::Results, "Optimization"),
        (Tab::Meals, "Meal portions"),
        (Tab::Shopping, "Shopping"),
        (Tab::Production, "Production"),
    ];
    for (tab, title) in tabs {
        if !state.sidebar_collapsed {
            view.choice(title, Operation::Tab(tab), state.tab == tab);
        }
    }
    if let Some((_, title)) = tabs.iter().find(|(tab, _)| *tab == state.tab) {
        view.label(*title);
    }
    if matches!(state.tab, Tab::Plan | Tab::Profile | Tab::Requirements | Tab::Foods | Tab::Prices
        | Tab::Stock | Tab::Meals | Tab::Production) {
        view.button("Save plan", Operation::Save(false));
    }
    match state.tab {
        Tab::Plan => planning::plan(&mut view, state),
        Tab::Profile => planning::profile(&mut view, state),
        Tab::Requirements => planning::requirements(&mut view, state),
        Tab::Foods => food::foods(&mut view, state),
        Tab::Prices => food::prices(&mut view, state),
        Tab::Stock => food::pantry(&mut view, state),
        Tab::Nutrition => food::composition(&mut view, state),
        Tab::Results => outcomes::results(&mut view, state),
        Tab::Meals => outcomes::meals(&mut view, state),
        Tab::Shopping => shopping::shopping(&mut view, state),
        Tab::Production => production::production(&mut view, state),
    }
    view
}

fn field(view: &mut Page, state: &DemeterCastle, name: &str, caption: &str, initial: impl ToString) {
    let key = editor::key(state, name);
    let text = state.drafts.get(&key).cloned().unwrap_or_else(|| initial.to_string());
    view.field(key, caption, text);
}

fn credits(view: &mut Page, state: &DemeterCastle) {
    view.choice("Licenses", Operation::ToggleCredits, state.credits_open);
    if state.credits_open {
        for &(name, author, license) in CREDITS {
            view.label(format!("{name} — {author}"));
            for line in license.lines() {
                view.label(line);
            }
        }
    }
}

fn number(value: Option<nucleus::DecimalValue>) -> String {
    value.map(|v| v.to_string()).unwrap_or_default()
}
fn unit(value: Unit) -> &'static str {
    match value {
        Unit::G => "g",
        Unit::Mg => "mg",
        Unit::Ug => "ug",
        Unit::Kcal => "kcal",
        Unit::Kj => "kJ",
    }
}
fn food_label<'a>(state: &'a DemeterCastle, uid: &'a str) -> &'a str {
    state
        .catalog
        .find(catalog::Rows::Foods, uid)
        .and_then(|v| v["label"].as_str())
        .unwrap_or(uid)
}
