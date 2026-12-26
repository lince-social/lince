mod board;
mod selection;
use super::*;
use serde_json::json;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Input {
    Record,
    Protein,
    Application,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Declaration {
    #[serde(rename = "type")]
    kind: Input,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    select: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Slot {
    input: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Slots {
    inputs: BTreeMap<String, Input>,
    selections: BTreeMap<String, String>,
    targets: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Template {
    definition: Definition,
    slots: Slots,
}

impl Input {
    fn for_kind(kind: &str) -> Option<(Self, &'static str)> {
        match kind {
            "record" => Some((Self::Record, "record")),
            "todo" => Some((Self::Protein, "protein")),
            "kanban" => Some((Self::Protein, "query")),
            "program" => Some((Self::Application, "app_id")),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Record => "record",
            Self::Protein => "protein",
            Self::Application => "application",
        }
    }

    fn assign(self, item: &mut Item, value: &str) -> Result<(), String> {
        let (kind, key) = Self::for_kind(&item.kind).ok_or("Unknown input destination.")?;
        if self != kind || item.config.contains_key(key) || !item.bindings.is_empty() {
            return Err("Conflicting workspace input.".into());
        }
        match self {
            Self::Application if !application_id(value) => {
                return Err("Choose an application ID without a path or command.".into());
            }
            Self::Application => (),
            Self::Record | Self::Protein if !crate::valid_uid(value, "r") => {
                return Err("Choose a local Record UID for this input.".into());
            }
            Self::Record | Self::Protein => item.bindings.push(value.into()),
        }
        if self != Self::Record {
            item.config.insert(key.into(), json!(value));
        }
        Ok(())
    }
}

impl Slots {
    pub(super) fn declarations(&mut self, fields: &mut Value) -> Result<(), String> {
        let Some(raw) = fields.as_object_mut().and_then(|m| m.remove("inputs")) else {
            return Ok(());
        };
        let declarations: BTreeMap<String, Declaration> =
            serde_json::from_value(raw).map_err(error)?;
        if declarations.is_empty() || declarations.len() > 64 {
            return Err("Declare between 1 and 64 named workspace inputs.".into());
        }
        for (name, declaration) in declarations {
            if name.is_empty()
                || name.len() > 64
                || !name.starts_with(|c: char| c.is_ascii_alphabetic())
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            {
                return Err("Choose a short name for each workspace input.".into());
            }
            if let Some(source) = declaration.select {
                if declaration.kind != Input::Record
                    || source.trim().is_empty()
                    || source.len() > 512
                    || self.selections.len() >= 8
                {
                    return Err(
                        "Use up to eight Record selections of at most 512 bytes each.".into(),
                    );
                }
                self.selections.insert(name.clone(), source);
            }
            self.inputs.insert(name, declaration.kind);
        }
        Ok(())
    }

    pub(super) fn extract(&mut self, fields: &mut Value) -> Result<(), String> {
        for item in fields
            .get_mut("items")
            .and_then(Value::as_array_mut)
            .ok_or("Expected workspace items.")?
        {
            if !item["bindings"].is_object() {
                continue;
            }
            let (kind, key) = Input::for_kind(item["kind"].as_str().unwrap_or_default())
                .ok_or("This component does not accept named inputs.")?;
            let id = item["id"]
                .as_str()
                .ok_or("Expected an item ID.")?
                .to_owned();
            if item["config"].get(key).is_some()
                || item["bindings"].as_object().is_none_or(|m| m.len() != 1)
            {
                return Err("Declare one input without a local binding or default.".into());
            }
            let slot: Slot =
                serde_json::from_value(item["bindings"][kind.label()].take()).map_err(error)?;
            if self.inputs.get(&slot.input) != Some(&kind)
                || self.targets.insert(id, slot.input).is_some()
            {
                return Err("Unknown, incompatible or repeated workspace input.".into());
            }
            item["bindings"] = json!([]);
        }
        Ok(())
    }

    pub(super) fn insert(&self, fields: &mut Value, root: bool) -> Result<(), String> {
        if root && !self.inputs.is_empty() {
            let declarations = self
                .inputs
                .iter()
                .map(|(key, &kind)| {
                    (
                        key,
                        Declaration {
                            kind,
                            select: self.selections.get(key).cloned(),
                        },
                    )
                })
                .collect::<BTreeMap<_, _>>();
            fields["inputs"] = serde_json::to_value(declarations).map_err(error)?;
        }
        for item in fields
            .get_mut("items")
            .and_then(Value::as_array_mut)
            .ok_or("Expected workspace items.")?
        {
            if let Some(slot) = item["id"].as_str().and_then(|id| self.targets.get(id)) {
                let kind = self.inputs[slot];
                item["bindings"] = json!({(kind.label()): { "input": slot }});
            }
        }
        Ok(())
    }
}

impl Template {
    pub fn read(
        root: String,
        load: impl FnMut(&str) -> Result<String, String>,
    ) -> Result<(Project, Self), String> {
        let mut slots = Slots::default();
        let (project, definition) = Project::decode(root, load, Some(&mut slots))?;
        project.check_transfer(&definition)?;
        let used = slots.targets.values().collect::<BTreeSet<_>>();
        if used.len() != slots.inputs.len() {
            return Err("Every workspace input must have a destination.".into());
        }
        let template = Self { definition, slots };
        if !template.slots.inputs.is_empty() {
            template.validate_portable()?;
        }
        Ok((project, template))
    }

    pub fn inputs(&self) -> &BTreeMap<String, Input> {
        &self.slots.inputs
    }

    pub fn name(&self) -> &str {
        &self.definition.name
    }

    pub fn destinations<'a>(&'a self, input: &'a str) -> impl Iterator<Item = &'a str> {
        self.slots
            .targets
            .iter()
            .filter_map(move |(id, name)| (name == input).then_some(id.as_str()))
    }

    pub fn bind(&self, values: &BTreeMap<String, String>) -> Result<Definition, String> {
        if !self.slots.inputs.keys().eq(values.keys()) {
            return Err("Resolve exactly the declared workspace inputs.".into());
        }
        let mut definition = self.definition.clone();
        for item in &mut definition.layout.items {
            if let Some(name) = self.slots.targets.get(&item.id) {
                self.slots.inputs[name].assign(item, &values[name])?;
            }
        }
        definition.validate()?;
        Ok(definition)
    }

    pub fn render(&self, split: bool) -> Result<Project, String> {
        let project = Project::encode(
            &self.definition,
            split || Project::requires_split(&self.definition)?,
            Some(&self.slots),
        )?;
        let (loaded, template) = Self::read(project.root.clone(), |name| {
            project
                .parts
                .get(name)
                .cloned()
                .ok_or_else(|| "Missing template part.".into())
        })?;
        if template != *self || loaded != project {
            return Err("The template did not round-trip through Lingua.".into());
        }
        Ok(project)
    }
}

impl Template {
    pub fn export(source: &Definition) -> Result<Self, String> {
        let mut template = Self::rebind(source)?;
        template.definition.uid = crate::new_uid("r");
        template.definition.slug =
            format!("template-{}", template.definition.uid[2..].to_lowercase());
        Ok(template)
    }

    pub fn rebind(source: &Definition) -> Result<Self, String> {
        source.check_transfer()?;
        source.copy(&crate::new_uid("request"))?;
        let mut definition = source.clone();
        definition.layout.rules.paused = true;
        definition.layout.physics = false;
        let mut slots = Slots::default();
        let mut names = BTreeMap::new();
        for item in &mut definition.layout.items {
            for paint in item.metadata.paint.values_mut() {
                paint.paused = true;
            }
            if item.kind == "kanban"
                && let Some(data) = item.state.get_mut("data")
            {
                board::prepare(data)?;
            }
            if let Some((kind, key)) = Input::for_kind(&item.kind) {
                let raw = match kind {
                    Input::Record => item
                        .bindings
                        .first()
                        .ok_or("Choose a Record before export.")?
                        .clone(),
                    Input::Protein | Input::Application => item
                        .config
                        .remove(key)
                        .map(|value| value.to_string())
                        .unwrap_or_default(),
                };
                item.bindings.clear();
                let name = names.entry((kind.label(), raw)).or_insert_with(|| {
                    let name = format!("{}-{}", kind.label(), slots.inputs.len() + 1);
                    slots.inputs.insert(name.clone(), kind);
                    name
                });
                slots.targets.insert(item.id.clone(), name.clone());
            }
            if item.kind == "area" {
                item.config.insert("activate".into(), json!(false));
            }
        }
        let template = Self { definition, slots };
        template.validate_portable()?;
        Ok(template)
    }

    fn validate_portable(&self) -> Result<(), String> {
        use crate::canvas::appearance::Texture;
        if self.slots.inputs.len() > 64 {
            return Err("A portable workspace accepts at most 64 named inputs.".into());
        }
        for item in &self.definition.layout.items {
            if !item.bindings.is_empty()
                || item.requires_owner
                || item.unavailable()
                || Input::for_kind(&item.kind).is_some()
                    && !self.slots.targets.contains_key(&item.id)
                || item
                    .metadata
                    .material
                    .as_ref()
                    .is_some_and(|m| matches!(m.texture, Texture::Asset { .. }))
                || item.kind == "import"
                || matches!(item.kind.as_str(), "calendar" | "boards--calendar")
                    && item.config.contains_key("area")
                || item.kind == "kanban"
                    && item
                        .state
                        .get("data")
                        .is_some_and(|data| !board::portable(data))
                || item.kind == "area"
                    && item
                        .config
                        .get("configuration")
                        .and_then(Value::as_object)
                        .is_none_or(|cfg| {
                            cfg.keys().any(|k| {
                                !matches!(
                                    k.as_str(),
                                    "shape"
                                        | "reach"
                                        | "depth"
                                        | "right_edge_outside"
                                        | "name"
                                        | "force"
                                        | "target"
                                        | "sort"
                                        | "scale"
                                        | "immunity"
                                )
                            })
                        })
            {
                return Err(format!(
                    "Resolve local resources and behavior in {} before exporting or using a template.",
                    item.id
                ));
            }
            if let Some(areas) = item.state.get("areas")
                && areas.as_array().is_none_or(|a| {
                    a.iter().any(|area| {
                        area.as_object().is_none_or(|fields| {
                            fields.keys().any(|key| {
                                !matches!(
                                    key.as_str(),
                                    "editable" | "rect" | "wrap" | "overflow" | "text" | "size"
                                )
                            })
                        })
                    })
                })
            {
                return Err("Unsupported text area in template.".into());
            }
        }
        Ok(())
    }

    pub fn setup_request(&self, canvas: &str) -> Result<String, String> {
        if self.slots.inputs.is_empty() {
            return Ok(crate::new_uid("request"));
        }
        let digest = crate::json::sha256(&("workspace.setup.v1", canvas, &self.definition.uid))
            .map_err(error)?;
        let bits = u128::from_be_bytes(digest[..16].try_into().map_err(error)?);
        Ok(format!(
            "request_{}",
            crate::ulid_from((bits >> 80) as u64, bits)
        ))
    }
}
