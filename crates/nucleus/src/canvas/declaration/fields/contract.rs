use super::{api, automatic, field, keys, owner, version};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Section {
    Config,
    State,
    Binding,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Adapter {
    Native,
    OwnerManaged,
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Write {
    Configure,
    SetSetting,
    OwnerOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Projection {
    Scalar,
    Structured,
    Protein,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Reset {
    SettingDefault,
    OmitWhenConfiguring,
    OwnerOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Export {
    Value,
    NamedInput,
    Disarmed,
    Excluded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Effect {
    Presentation,
    ReadRecords,
    LocalResource,
    MatchWindow,
    Behavior,
    OwnerManaged,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub section: Section,
    pub projection: Projection,
    pub setting: api::Setting,
    pub setting_key: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_integers: Vec<i64>,
    pub reset: Reset,
    pub template: Export,
    pub effect: Effect,
    pub canvas_write: Write,
    pub file_write: bool,
    pub reviewed_copy: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    pub version: u32,
    pub adapter: Adapter,
    pub fields: BTreeMap<String, Field>,
    pub place: bool,
    pub configure: bool,
    pub compose: bool,
    pub owner_only_by_default: bool,
    pub read: String,
    pub change_event: String,
}

pub fn section(key: &str) -> Section {
    match key {
        "state"
        | "practice.progress"
        | "sand.areas"
        | "calendar.month"
        | "calendar.year"
        | "calendar.start"
        | "calendar.end"
        | "calendar.setting-end"
        | "page" => Section::State,
        "todo.protein" | "kanban.query" | "assertions.query" | "query" | "asset" | "app_id"
        | "link.url" | "calendar.area" => Section::Binding,
        _ => Section::Config,
    }
}

pub fn projection(key: &str) -> Projection {
    match key {
        "state" | "configuration" | "sand.areas" | "calendar.area" => Projection::Structured,
        "todo.protein" | "kanban.query" | "assertions.query" | "query" => Projection::Protein,
        _ => Projection::Scalar,
    }
}

pub fn reviewed_copy(kind: &str) -> bool {
    matches!(
        kind,
        "square"
            | "lynx"
            | "practice"
            | "ailuros-workbench"
            | "geist"
            | "text-sand"
            | "editable-sand"
            | "note"
            | "todo"
            | "document"
            | "explorer"
            | "calendar"
            | "boards--calendar"
            | "recorder"
            | "drawing"
            | "simulation"
            | "kanban"
            | "instinct"
            | "import"
            | "area"
            | "program"
            | "room"
            | "light"
    )
}

impl api::Descriptor {
    pub fn contract(&self) -> Contract {
        let adapter = match self.kind.as_str() {
            "unavailable" => Adapter::Missing,
            kind if owner(kind).is_some() || reviewed_copy(kind) => Adapter::Native,
            _ => Adapter::OwnerManaged,
        };
        let fields = self
            .settings
            .iter()
            .map(|(key, setting)| {
                let name = field(key);
                let known = owner(&self.kind)
                    .is_some_and(|kind| keys(kind).contains(&key.as_str()))
                    || matches!(
                        (self.kind.as_str(), key.as_str()),
                        ("area", "activate" | "configuration")
                            | ("program", "app_id")
                            | ("import", "asset" | "splat")
                    );
                let file_write = known && automatic(&self.kind, name).is_some();
                let copy = known
                    && reviewed_copy(&self.kind)
                    && !matches!(key.as_str(), "sand.event" | "sand.toggles" | "activate");
                let canvas_write = if !self.configurable || !known {
                    Write::OwnerOnly
                } else if matches!(
                    setting,
                    api::Setting::Boolean { .. }
                        | api::Setting::Number { .. }
                        | api::Setting::Integer { .. }
                        | api::Setting::Choice { .. }
                ) {
                    Write::SetSetting
                } else {
                    Write::Configure
                };
                let reset = match key.as_str() {
                    _ if canvas_write == Write::OwnerOnly => Reset::OwnerOnly,
                    "asset" | "splat" | "activate" | "configuration" => Reset::OwnerOnly,
                    "calendar.year" | "calendar.month" | "calendar.start" | "calendar.end"
                    | "calendar.area" | "todo.protein" | "kanban.query" | "query"
                    | "assertions.query" | "state" | "ide.sidebar" => Reset::OmitWhenConfiguring,
                    _ => Reset::SettingDefault,
                };
                let template = match (self.kind.as_str(), key.as_str()) {
                    ("import", _) | (_, "calendar.area") => Export::Excluded,
                    _ if !copy => Export::Excluded,
                    (_, "app_id" | "todo.protein" | "kanban.query") => Export::NamedInput,
                    ("kanban", "state") | ("area", "configuration") => Export::Disarmed,
                    _ => Export::Value,
                };
                let effect = match key.as_str() {
                    _ if !known => Effect::OwnerManaged,
                    "app_id" => Effect::MatchWindow,
                    "todo.protein" | "kanban.query" | "calendar.area" | "query"
                    | "assertions.query" => Effect::ReadRecords,
                    "asset" | "splat" | "ide.autosave" | "link.url" | "explorer.ignored" => {
                        Effect::LocalResource
                    }
                    "activate" | "configuration" | "sand.event" | "sand.toggles"
                    | "castle.physics" => Effect::Behavior,
                    "state" if self.kind == "kanban" => Effect::Behavior,
                    "state" if matches!(self.kind.as_str(), "recorder" | "simulation") => {
                        Effect::LocalResource
                    }
                    _ => Effect::Presentation,
                };
                (
                    name.to_owned(),
                    Field {
                        section: section(key),
                        projection: projection(key),
                        setting: setting.clone(),
                        setting_key: key.clone(),
                        allowed_integers: if known && key == "ide.autosave" {
                            vec![0, 2, 5]
                        } else {
                            vec![]
                        },
                        reset,
                        template,
                        effect,
                        canvas_write,
                        file_write,
                        reviewed_copy: copy,
                    },
                )
            })
            .collect();
        Contract {
            version: version(),
            adapter,
            fields,
            place: self.placeable,
            configure: self.configurable,
            compose: self.composable,
            owner_only_by_default: true,
            read: "authorized-canvas-inspect".into(),
            change_event: "canvas-receipt".into(),
        }
    }
}

impl api::Response {
    pub fn registry(components: &[api::Descriptor]) -> Result<Self, String> {
        let answer = Self::Registry {
            components: components.to_vec(),
            contracts: components
                .iter()
                .map(|d| (d.kind.clone(), d.contract()))
                .collect(),
        };
        api::bounded(&answer)?;
        Ok(answer)
    }
}
