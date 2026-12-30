use super::{Definition, Item};
use crate::canvas::{Component, Geometry, Mutation, Request};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(crate) const CREATED: u64 = u64::MAX;

fn identity(request: &str, kind: &str, id: &str) -> Result<u128, String> {
    let digest = crate::json::sha256(&("workspace.copy.v1", request, kind, id))
        .map_err(|e| e.to_string())?;
    Ok(u128::from_be_bytes(
        digest[..16].try_into().map_err(|_| "Invalid digest.")?,
    ))
}

impl Request {
    pub fn expand_workspace(&mut self) -> Result<(), String> {
        let Request::Mutate {
            request_id,
            mutation,
            ..
        } = self
        else {
            return Ok(());
        };
        let Mutation::CreateFrom { source } = mutation else {
            return Ok(());
        };
        *mutation = Definition::parse(source)?.copy(request_id)?;
        self.validate()
    }
}

impl Definition {
    pub fn copy(&self, request_id: &str) -> Result<Mutation, String> {
        if self.layout.items.len().saturating_add(2) > crate::canvas::MAX_PLACEMENTS {
            return Err("A private copy must fit 256 atomic Canvas operations.".into());
        }
        self.validate()?;
        self.check_transfer()?;
        crate::canvas::request_identifier(request_id)?;
        let mut mutations = vec![Mutation::CreateWorkspace {
            name: self.name.clone(),
        }];
        let mut ids = BTreeMap::new();
        for item in &self.layout.items {
            let id = identity(request_id, "placement", &item.id)?;
            ids.insert(
                item.id.clone(),
                format!("placement_{}", crate::ulid_from((id >> 80) as u64, id)),
            );
        }
        let resolve = |id: &String| {
            ids.get(id)
                .cloned()
                .ok_or("Resolve all local item references before copying.")
        };
        if !self.layout.rules.valid() {
            return Err("Invalid workspace rules.".into());
        }
        if !self.layout.environment.is_empty() {
            let mut value = self.layout.environment.clone();
            if let Some(space) = &mut value.space {
                for (i, uid) in space
                    .nodes
                    .iter_mut()
                    .map(|n| &mut n.uid)
                    .chain(space.records.iter_mut().map(|r| &mut r.uid))
                    .enumerate()
                {
                    let id = identity(request_id, "space", &i.to_string())?;
                    *uid = format!("r_{}", crate::ulid_from((id >> 80) as u64, id));
                }
                space.validate()?;
            }
            mutations.push(Mutation::SetEnvironment {
                workspace: CREATED,
                value,
            });
        }
        let mut rules = self.layout.rules;
        rules.paused = true;
        mutations.push(Mutation::SetDynamics {
            workspace: CREATED,
            value: super::Dynamics {
                rules,
                physics: false,
            },
        });
        for (name, theme) in &self.layout.themes {
            mutations.push(Mutation::DefineTheme {
                workspace: CREATED,
                name: name.clone(),
                theme: Some(theme.clone()),
            });
        }
        if let Some(theme) = &self.layout.theme {
            mutations.push(Mutation::SetTheme {
                workspace: CREATED,
                value: Some(theme.clone()),
            });
        }
        for (token, value) in &self.layout.tokens {
            mutations.push(Mutation::SetToken {
                workspace: CREATED,
                placement: None,
                theme: None,
                token: token.clone(),
                value: Some(value.clone()),
            });
        }
        let mut groups = BTreeMap::<String, Vec<String>>::new();
        for item in &self.layout.items {
            let placement = resolve(&item.id)?;
            if let Some(group) = &item.group {
                let group = format!("{:032x}", identity(request_id, "group", group)?);
                groups.entry(group).or_default().push(placement.clone());
            }
            let mut metadata = item.metadata.clone();
            metadata.tokens.clone_from(&item.tokens);
            for paint in metadata.paint.values_mut() {
                paint.paused = true;
            }
            metadata.visibility.clone_from(&item.visibility);
            if let Some(super::Visibility::Reveal { trigger, .. }) = &mut metadata.visibility {
                *trigger = resolve(trigger)?;
            }
            metadata.target = item.target.as_ref().map(resolve).transpose()?;
            if let Some(member) = &mut metadata.room_member {
                member.room = resolve(&member.room)?;
                member.parent = member.parent.as_ref().map(resolve).transpose()?;
            }
            if let Some(binding) = &mut metadata.binding
                && let crate::terrain::Anchor::Item(id) = &mut binding.anchor
            {
                *id = resolve(id)?;
            }
            if !metadata.event_boundary.is_empty()
                || metadata.attachment.is_some()
                || metadata.group_pose.is_some()
            {
                return Err("Resolve control endpoints and attachments before copying.".into());
            }
            mutations.push(Mutation::AddWithMetadata {
                placement,
                workspace: CREATED,
                component: item
                    .component()
                    .map_err(|error| format!("Item {}. {error}", item.id))?,
                geometry: Geometry {
                    position: item.center,
                    size: item.size,
                },
                metadata,
            });
        }
        for (group, placements) in groups {
            mutations.push(Mutation::Group {
                placements,
                group: Some(group),
            });
        }
        if let Some(mut layout) = self.layout.tiling.clone() {
            for member in layout
                .columns
                .iter_mut()
                .flat_map(|c| &mut c.tiles)
                .flat_map(|t| &mut t.members)
            {
                *member = resolve(member)?;
            }
            mutations.push(Mutation::SetTiling {
                workspace: CREATED,
                layout: Some(layout),
            });
        }
        let batch = Mutation::Batch { mutations };
        batch.validate_operations()?;
        crate::canvas::bounded(&batch)?;
        Ok(batch)
    }
}

impl Item {
    pub fn unavailable(&self) -> bool {
        self.schema != super::fields::version()
            || (super::fields::owner(&self.kind).is_none()
                && !matches!(
                    self.kind.as_str(),
                    "record"
                        | "program"
                        | "import"
                        | "area"
                        | "room"
                        | "light"
                        | "composition"
                        | "builtin"
                        | "text"
                        | "button"
                        | "managed-composition"
                        | "portal"
                        | "surface"
                        | "unavailable"
                ))
    }

    fn component(&self) -> Result<Component, String> {
        if self.unavailable()
            && self.config.is_empty()
            && self.state.is_empty()
            && self.bindings.is_empty()
            && self.target.is_none()
            && self.parts.is_none()
            && self.metadata.paint.is_empty()
            && self
                .kind
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        {
            return Ok(Component::Native {
                kind: "unavailable".into(),
                settings: BTreeMap::from([
                    ("owner".into(), json!(self.kind)),
                    ("version".into(), json!(self.schema)),
                ]),
                bindings: vec![],
            });
        }
        if self.schema != super::fields::version() || self.requires_owner {
            return Err(format!(
                "Review {} in its owner before copying. Its local setup is incomplete in this file.",
                self.id
            ));
        }
        let base = self.base()?;
        let Some(parts) = &self.parts else {
            return Ok(base);
        };
        let edits: crate::canvas::authoring::Edits =
            serde_json::from_value(parts.clone()).map_err(|e| e.to_string())?;
        if !edits.defaults.is_empty()
            || !edits.behaviors.is_empty()
            || edits.links.values().any(|link| link.enabled)
            || edits.added.values().any(|p| p.component.is_some())
            || edits
                .parts
                .values()
                .any(|p| p.native_actions_enabled.is_some() || !p.settings.is_empty())
        {
            return Err("Review control wiring and embedded components with their owner.".into());
        }
        edits.validate(&[])?;
        Ok(Component::Authored {
            base: Box::new(base),
            edits,
        })
    }

    fn base(&self) -> Result<Component, String> {
        use crate::component::ComponentState;
        let native = |kind: &str, settings| Component::Native {
            kind: kind.into(),
            settings,
            bindings: self.bindings.clone(),
        };
        let allowed: &[&str] = match self.kind.as_str() {
            "record" => &["mode"],
            "program" => &["app_id", "restore"],
            "import" => &["asset", "splat"],
            "area" => &["activate", "configuration"],
            _ => &[],
        };
        let state: &[&str] = match self.kind.as_str() {
            "text" => &["text"],
            "note" | "text-sand" | "editable-sand" | "square" => &["text", "areas"],
            "calendar" | "boards--calendar" => &["month", "year", "start", "end", "setting-end"],
            "instinct" => &["page"],
            "drawing" | "simulation" | "recorder" | "kanban" | "builtin" | "composition" => {
                &["data"]
            }
            _ => &[],
        };
        if self.config.keys().any(|k| {
            !allowed.contains(&k.as_str())
                && super::fields::key(&self.kind, k)
                    .is_none_or(|key| matches!(key, "state" | "sand.areas"))
        }) || self.state.keys().any(|k| !state.contains(&k.as_str()))
            || self.state.len() > 1
                && !matches!(self.kind.as_str(), "calendar" | "boards--calendar")
            || self.config.get("restore").is_some_and(|v| v != "match")
            || self.kind == "text" && !self.bindings.is_empty()
        {
            return Err("Resolve unknown settings or bindings before copying.".into());
        }
        let mut settings = BTreeMap::new();
        match self.kind.as_str() {
            "composition" | "builtin" => {
                let state: ComponentState = serde_json::from_value(
                    self.state
                        .get("data")
                        .cloned()
                        .ok_or("Review this component in its owner before copying.")?,
                )
                .map_err(|e| e.to_string())?;
                if (self.kind == "composition")
                    != matches!(state, ComponentState::Composition { .. })
                    || matches!(
                        state,
                        ComponentState::Text { .. } | ComponentState::Record { .. }
                    )
                {
                    return Err("The component type does not match its state.".into());
                }
                let records = super::passive_bindings(&state)?;
                if records != self.bindings {
                    return Err("Review every Record referenced by this component.".into());
                }
                return Ok(Component::Builtin { state });
            }
            "area" if self.bindings.is_empty() => {
                let config = self
                    .config
                    .get("configuration")
                    .filter(|v| v.is_object())
                    .ok_or("Expected Area geometry and settings.")?;
                let mut config = super::fields::area_fields(config, false)?;
                if ["area.changes.enter", "area.changes.leave", "area.changes.off"]
                    .iter()
                    .any(|key| config.get(*key).is_some())
                {
                    config["area.changes.off"] = json!(true);
                }
                settings.insert("configuration".into(), json!(config.to_string()));
                settings.insert("activate".into(), json!(false));
            }
            "record" if self.bindings.len() == 1 => {
                let mode = self
                    .config
                    .get("mode")
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()
                    .map_err(|e| e.to_string())?
                    .unwrap_or_default();
                return Ok(Component::Builtin {
                    state: ComponentState::Record {
                        record: self.bindings[0].clone(),
                        mode,
                        start_call: None,
                    },
                });
            }
            "text" => {
                return Ok(Component::Builtin {
                    state: ComponentState::Text {
                        text: self
                            .state
                            .get("text")
                            .and_then(Value::as_str)
                            .ok_or("Text needs words.")?
                            .into(),
                    },
                });
            }
            "note" | "text-sand" | "editable-sand" | "square" => {
                let areas = if let Some(text) = self.state.get("text").and_then(Value::as_str) {
                    Some(
                        json!([{"editable":matches!(self.kind.as_str(),"note"|"editable-sand"),"text":text}]),
                    )
                } else {
                    self.state.get("areas").cloned()
                };
                if let Some(areas) = areas {
                    if !areas.is_array() {
                        return Err("Expected text areas.".into());
                    }
                    settings.insert("sand.areas".into(), json!(areas.to_string()));
                }
                for (key, value) in &self.config {
                    match (key.as_str(), value) {
                        ("name" | "hover", _) => {
                            settings.insert(format!("sand.{key}"), value.clone());
                        }
                        ("event" | "toggles", Value::String(s)) if s.is_empty() => {}
                        _ => return Err("Resolve any external controls before copying.".into()),
                    }
                }
                return Ok(native(
                    if self.kind == "note" {
                        "editable-sand"
                    } else {
                        &self.kind
                    },
                    settings,
                ));
            }
            kind if super::fields::owner(kind).is_some() && super::fields::reviewed_copy(kind) => {
                let owner = super::fields::owner(kind).ok_or("Unknown component owner.")?;
                for (name, value) in self.config.iter().chain(&self.state) {
                    let key =
                        super::fields::key(kind, name).ok_or("Unknown configuration field.")?;
                    let wire = if kind == "kanban" && key == "state" {
                        super::fields::for_canvas(key, &super::fields::board_fields(value, false)?)?
                    } else {
                        super::fields::for_canvas(key, value)?
                    };
                    if matches!(key, "kanban.query" | "todo.protein")
                        && !value.is_object()
                        && value != ""
                    {
                        let raw = wire.as_str().ok_or("Choose a saved Protein query.")?;
                        if !crate::valid_uid(raw, "r")
                            || !self.bindings.iter().any(|uid| uid == raw)
                        {
                            return Err(
                                "Include the saved Protein in the reviewed bindings.".into()
                            );
                        }
                    }
                    settings.insert(key.to_owned(), wire);
                }
                return Ok(native(&super::fields::slug(owner), settings));
            }
            "import" => settings.clone_from(&self.config),
            "light" | "room" => {}
            "program" => {
                let app = self
                    .config
                    .get("app_id")
                    .and_then(Value::as_str)
                    .filter(|app| super::application_id(app))
                    .ok_or("Choose an application id before copying.")?;
                settings.insert("app_id".into(), json!(app));
            }
            _ => {
                return Err(format!(
                    "The {} component needs its owner's setup before copying.",
                    self.kind
                ));
            }
        }
        Ok(native(&self.kind, settings))
    }
}
