//! Native Content presentation of the saved plan and its current Cell replies.
use super::{Control, DemeterCastle, Operation, Page, Tab, catalog, editor};
use nucleus::demeter::{self, Acquisition, Period, ReferenceGroup, Unit};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

mod food;
mod outcomes;
mod planning;
mod production;
mod shopping;

pub(crate) const CREDITS: &[(&str, &str, &str)] = &[
    (
        "microlp",
        "Alexey Zatelepin and Specy",
        include_str!("../../licenses/demeter/microlp-Apache-2.0.txt"),
    ),
    (
        "sprs",
        "Vincent Barrielle and contributors",
        include_str!("../../licenses/demeter/sprs-MIT.txt"),
    ),
];

/// The plan's actions, under every page.
pub(super) fn actions() -> Vec<Control<Operation>> {
    [
        ("Save", Operation::Save(false)),
        ("Save and solve", Operation::Save(true)),
        ("Refresh", Operation::Refresh),
        ("Meal preparation sources", Operation::Sources),
    ]
    .into_iter()
    .map(|(text, op)| Control::Button {
        text: text.into(),
        op,
        selected: false,
    })
    .collect()
}

pub(super) fn page(state: &DemeterCastle) -> Page {
    let mut view = Page::default();
    for (tab, title) in [
        (Tab::Requirements, "Requirements"),
        (Tab::Foods, "Foods / prices"),
        (Tab::Results, "Results"),
        (Tab::Production, "Acquire / grow"),
    ] {
        view.pages.push(Control::Button {
            text: title.into(),
            op: Operation::Tab(tab),
            selected: state.tab.page() == tab,
        });
    }
    view.row(|r| {
        r.button("New plan", Operation::New);
        if let Some(plans) = state.catalog["plans"].as_array() {
            for p in plans {
                if let (Some(id), Some(name)) = (p["uid"].as_str(), p["name"].as_str()) {
                    r.choice(
                        name,
                        Operation::Open(id.into()),
                        state.plan.as_deref() == Some(id),
                    );
                }
            }
        }
    });
    if state.changed {
        view.label("Unsaved edits. Save and solve before accepting tasks.");
    } else if state.stale {
        view.label("The previous result is stale. Solve the current inputs.");
    }
    match state.tab.page() {
        Tab::Foods => food::foods(&mut view, state),
        Tab::Results => {
            outcomes::results(&mut view, state);
            outcomes::meals(&mut view, state);
            shopping::shopping(&mut view, state);
        }
        Tab::Production => production::production(&mut view, state),
        _ => planning::requirements(&mut view, state),
    }
    view
}

fn field(
    view: &mut Page,
    state: &DemeterCastle,
    name: &str,
    caption: &str,
    initial: impl ToString,
) {
    let key = editor::key(state, name);
    let text = state
        .drafts
        .get(&key)
        .cloned()
        .unwrap_or_else(|| initial.to_string());
    view.field(key, caption, text);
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
