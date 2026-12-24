//! Demeter meal planning on a local Cell. The placement owns the editor and its pending replies.
mod catalog;
mod controller;
mod editor;
mod navigation;
mod pages;
mod persistence;
mod placement;
#[cfg(test)]
mod tests;
mod transport;

use engine::demeter::{Command, Config};
use lince_spaces::demeter::Control;
use nucleus::demeter::{self, Acquisition, Profile, ReferenceGroup, Requirements};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};

pub(crate) use pages::CREDITS;
pub(crate) use persistence::{KEY as STATE_KEY, import as import_state};
pub(crate) use placement::declare;
pub(crate) use transport::run;
pub(crate) const KIND: &str = "spaces.demeter";
pub(crate) const ENTRY: crate::store::Entry = crate::store::Entry {
    kind: KIND,
    name: "Demeter Castle",
    description: "Plan daily nutrition, compare local prices and schedule food production.",
    size: [720., 820.],
    group: lince_workspace::model::StoreGroup::Castles,
};

/// Persist the initial editor with the placement. Otherwise opening it
/// adds a setting that looks like a manual edit to the workspace receipt.
pub(crate) fn starting_settings() -> crate::saving::Settings {
    persistence::save(&DemeterCastle::default()).expect("a fresh Demeter editor is valid")
}

/// The page the Castle shows. The Castle has four (Requirements, Foods / prices, Results,
/// Acquire / grow); the other names are parts of them, kept so a saved editor still opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tab {
    #[default]
    Plan,
    Profile,
    Requirements,
    Foods,
    Prices,
    Stock,
    Nutrition,
    Results,
    Meals,
    Shopping,
    Production,
}

impl Tab {
    /// The page this one is part of.
    fn page(self) -> Tab {
        match self {
            Tab::Plan | Tab::Profile | Tab::Requirements => Tab::Requirements,
            Tab::Foods | Tab::Prices | Tab::Stock | Tab::Nutrition => Tab::Foods,
            Tab::Results | Tab::Meals | Tab::Shopping => Tab::Results,
            Tab::Production => Tab::Production,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct DemeterCastle {
    #[serde(skip)]
    ready: bool,
    #[serde(skip)]
    running: bool,
    pub plan: Option<String>,
    pub revision: u64,
    pub config: Config,
    pub tab: Tab,
    #[serde(skip)]
    composition: Option<Arc<Value>>,
    #[serde(skip)]
    composition_expanded: bool,
    #[serde(skip)]
    shopping: Option<Arc<Value>>,
    #[serde(skip)]
    meal_day: usize,
    pub selected_food: Option<String>,
    pub search: String,
    pub drafts: BTreeMap<String, String>,
    pub run: Option<String>,
    pub run_revision: Option<u64>,
    pub budget_ms: u64,
    pub changed: bool,
    pub stale: bool,
    pub edit_version: u64,
    #[serde(skip, default = "persistence::fresh_session")]
    pub session: String,
    pub missing_page: u16,
    pub task_page: u16,
    #[serde(skip)]
    pub managed_tasks: Arc<Vec<Value>>,
    #[serde(skip)]
    pub catalog: catalog::Catalog,
    #[serde(skip)]
    pub result: Option<Arc<demeter::Outcome>>,
    #[serde(skip)]
    pub projection: Option<Arc<demeter::production::Projection>>,
}

impl Default for DemeterCastle {
    fn default() -> Self {
        let mut config = Config::new(chrono::Local::now().date_naive().to_string());
        config.profile = Some(Profile {
            age: 30,
            group: ReferenceGroup::Male,
            weight_kg: demeter::exact("70").unwrap(),
            height_cm: demeter::exact("175").unwrap(),
            activity_factor: demeter::exact("1.4").unwrap(),
            energy_override_kcal: None,
        });
        Self {
            ready: false,
            running: false,
            plan: None,
            revision: 0,
            config,
            tab: Tab::Requirements,
            composition: None,
            composition_expanded: false,
            shopping: None,
            meal_day: 0,
            selected_food: None,
            search: String::new(),
            drafts: BTreeMap::new(),
            run: None,
            run_revision: None,
            budget_ms: 5000,
            changed: true,
            stale: true,
            edit_version: 0,
            session: nucleus::new_uid("demeter-editor"),
            missing_page: 0,
            task_page: 0,
            managed_tasks: Default::default(),
            catalog: Default::default(),
            result: None,
            projection: None,
        }
    }
}

impl DemeterCastle {
    fn editor_valid(&self) -> bool {
        self.budget_ms <= 30_000
            && self
                .plan
                .as_ref()
                .is_none_or(|v| nucleus::valid_uid(v, "r"))
            && self.run.as_ref().is_none_or(|v| nucleus::valid_uid(v, "r"))
            && self.selected_food.as_ref().is_none_or(|v| v.len() <= 128)
            && self.search.len() <= 256
            && self.drafts.len() <= 4096
            && self
                .drafts
                .iter()
                .all(|(k, v)| k.len() <= 256 && v.len() <= 4096)
            && self
                .drafts
                .iter()
                .map(|(k, v)| k.len() + v.len())
                .sum::<usize>()
                <= 1_000_000
    }
}

#[derive(Clone, PartialEq)]
enum Operation {
    New,
    Refresh,
    Open(String),
    Tab(Tab),
    OpenShoppingRule(String),
    MealDay(i8),
    ExpandComposition,
    ProfileRecord(bool),
    UnlinkProfile,
    AutoShopping(bool),
    ShoppingReminder,
    CompleteShopping(String),
    OpenShoppingProtein,
    Search,
    Select(String),
    Remove(String),
    Save(bool),
    Vocabulary,
    Profile(bool),
    Group(ReferenceGroup),
    ResetOverrides,
    ToggleNutrient(String),
    RemoveShare(String),
    AddNutrient,
    Fixed,
    SaveOffer,
    UseOffer(String),
    AddStock,
    RemoveStock(String),
    Acquire(Acquisition),
    Exclude(bool),
    Template(String),
    ConfirmProduction,
    Fallback,
    AddForecast,
    RemoveForecast(String),
    AddResource,
    RemoveResource(String),
    SupermarketAll(bool),
    MissingPage(i16),
    TaskPage(i16),
    Preview,
    Accept,
    Cancel,
    Sources,
    Reference(String),
}

#[derive(Clone)]
enum Reply {
    Catalog,
    Composition(String),
    ProfileRecord(u64),
    Shopping,
    ShoppingReminder,
    Inspect(String),
    Save(bool, u64),
    Vocabulary,
    Offer,
    Start(u64),
    Poll,
    Project,
    Accept,
}

/// What the Castle shows: its four pages' buttons and the page.
#[derive(Default)]
struct Page {
    pages: Vec<Control<Operation>>,
    controls: Vec<Control<Operation>>,
    bounds: Requirements,
}

impl Page {
    /// Controls side by side, added by `f`.
    fn row(&mut self, f: impl FnOnce(&mut Page)) {
        let mut row = Page::default();
        f(&mut row);
        if !row.controls.is_empty() {
            self.controls.push(Control::Row(row.controls));
        }
    }
    fn label(&mut self, text: impl Into<String>) {
        self.controls.push(Control::Label(text.into()));
    }
    fn button(&mut self, text: impl Into<String>, op: Operation) {
        self.choice(text, op, false);
    }
    fn choice(&mut self, text: impl Into<String>, op: Operation, selected: bool) {
        self.controls.push(Control::Button {
            text: text.into(),
            op,
            selected,
        });
    }
    fn field(
        &mut self,
        key: impl Into<String>,
        caption: impl Into<String>,
        initial: impl ToString,
    ) {
        self.controls.push(Control::Field {
            key: key.into(),
            caption: caption.into(),
            value: initial.to_string(),
        });
    }
}
