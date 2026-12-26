use super::{api, automatic, field, owner, version};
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

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub section: Section,
    pub projection: Projection,
    pub setting: api::Setting,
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
    pub reset: String,
}

pub fn section(key: &str) -> Section {
    match key {
        "state" | "sand.areas" | "calendar.month" | "calendar.year" | "page" => Section::State,
        "todo.protein" | "kanban.query" | "assertions.query" | "query" | "asset" | "app_id"
        | "link.url" => Section::Binding,
        _ => Section::Config,
    }
}

pub fn projection(key: &str) -> Projection {
    match key {
        "state" | "configuration" | "sand.areas" => Projection::Structured,
        "todo.protein" | "kanban.query" | "assertions.query" | "query" => Projection::Protein,
        _ => Projection::Scalar,
    }
}

pub fn reviewed_copy(kind: &str) -> bool {
    matches!(
        kind,
        "square"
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
                let file_write = automatic(&self.kind, name).is_some();
                let canvas_write = if !self.configurable {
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
                (
                    name.to_owned(),
                    Field {
                        section: section(key),
                        projection: projection(key),
                        setting: setting.clone(),
                        canvas_write,
                        file_write,
                        reviewed_copy: reviewed_copy(&self.kind)
                            && !matches!(key.as_str(), "sand.event" | "sand.toggles" | "activate"),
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
            reset: "apply-setting-default".into(),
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
