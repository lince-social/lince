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
        self.validate()?;
        crate::canvas::request_identifier(request_id)?;
        if self.layout.tiling.is_some() || !self.layout.background.is_empty() {
            return Err(
                "Copying a tiled workspace or a custom canvas background needs layout support."
                    .into(),
            );
        }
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
                component: item.component()?,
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
        let batch = Mutation::Batch { mutations };
        batch.validate_operations()?;
        crate::canvas::bounded(&batch)?;
        Ok(batch)
    }
}

impl Item {
    fn component(&self) -> Result<Component, String> {
        use crate::component::ComponentState;
        let native = |kind: &str, settings| Component::Native {
            kind: kind.into(),
            settings,
            bindings: self.bindings.clone(),
        };
        if self.parts.is_some() {
            return Err("Copying part edits needs a component owner.".into());
        }
        let (allowed, state): (&[&str], &[&str]) = match self.kind.as_str() {
            "record" => (&["mode"], &[]),
            "text" => (&[], &["text"]),
            "note" | "text-sand" | "editable-sand" | "square" => {
                (&["name", "hover", "event", "toggles"], &["text", "areas"])
            }
            "boards--calendar" | "calendar" => (&["year", "month", "zone"], &[]),
            "todo" => (&["show-ids"], &[]),
            "document" => (&["zoom"], &[]),
            "explorer" => (&["grid", "ignored"], &[]),
            "program" => (&["app_id", "restore"], &[]),
            _ => (&[], &[]),
        };
        if self.config.keys().any(|k| !allowed.contains(&k.as_str()))
            || self.state.keys().any(|k| !state.contains(&k.as_str()))
            || self.state.len() > 1
            || self.config.get("restore").is_some_and(|v| v != "match")
            || self.kind == "text" && !self.bindings.is_empty()
        {
            return Err("Resolve unknown settings or bindings before copying.".into());
        }
        let mut settings = BTreeMap::new();
        match self.kind.as_str() {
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
            "boards--calendar" | "calendar" | "todo" | "explorer" | "document" => {
                let (kind, prefix) = match self.kind.as_str() {
                    "boards--calendar" | "calendar" => ("boards--calendar", "calendar"),
                    kind => (kind, kind),
                };
                for (key, value) in &self.config {
                    if !matches!(
                        (prefix, key.as_str()),
                        ("calendar", "year" | "month" | "zone")
                            | ("todo", "show-ids")
                            | ("document", "zoom")
                            | ("explorer", "grid" | "ignored")
                    ) {
                        return Err("Resolve workspace inputs locally before copying.".into());
                    }
                    settings.insert(format!("{prefix}.{key}"), value.clone());
                }
                return Ok(native(kind, settings));
            }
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
