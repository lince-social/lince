use super::*;

fn file_grant(s: &str) -> bool {
    s.split("file:").skip(1).any(|v| {
        v.as_bytes()
            .get(..32)
            .is_some_and(|prefix| prefix.iter().all(u8::is_ascii_hexdigit))
    })
}

pub(in crate::canvas::declaration) fn private(value: &Value) -> bool {
    match value {
        Value::String(text) => file_grant(text),
        Value::Array(items) => items.iter().any(private),
        Value::Object(fields) => fields.iter().any(|(key, value)| {
            matches!(
                key.to_ascii_lowercase().as_str(),
                "grant"
                    | "grants"
                    | "file_grant"
                    | "file-grant"
                    | "credentials"
                    | "credential"
                    | "password"
                    | "passphrase"
                    | "command"
                    | "commands"
                    | "startup"
                    | "private_key"
                    | "access_token"
                    | "refresh_token"
                    | "authorization"
                    | "session_token"
                    | "permissions"
            ) || file_grant(key)
                || private(value)
        }),
        _ => false,
    }
}

fn state_allowed(item: &Item, key: &str, value: &Value) -> bool {
    match (item.kind.as_str(), key) {
        ("text" | "note" | "editable-sand" | "text-sand" | "square", "text")
        | ("button", "label") => value.is_string(),
        ("composition" | "builtin", "data") => {
            serde_json::from_value::<crate::component::ComponentState>(value.clone()).is_ok_and(
                |state| passive_bindings(&state).is_ok_and(|bindings| bindings == item.bindings),
            )
        }
        ("kanban", "data") => fields::board_fields(value, false).is_ok(),
        ("simulation", "data") => fields::simulation(value),
        ("drawing", "data") => {
            value.as_object().is_some_and(|o| o.is_empty())
                || serde_json::from_value::<crate::drawing::Drawing>(value.clone())
                    .is_ok_and(|drawing| drawing.validate().is_ok())
        }
        ("recorder", "data") => value.as_object().is_some_and(|settings| {
            settings.iter().all(|(name, value)| match name.as_str() {
                "name" => value.as_str().is_some_and(|s| s.chars().count() <= 180),
                "selected" => value.as_str().is_some_and(|s| s.is_empty() || recording(s)),
                "effects" => value
                    .as_object()
                    .is_some_and(|effects| effects.keys().all(|s| recording(s))),
                _ => false,
            })
        }),
        _ => fields::key(&item.kind, key)
            .is_some_and(|key| fields::section(key) == fields::Section::State),
    }
}

fn recording(path: &str) -> bool {
    path.strip_prefix("recordings/").is_some_and(|name| {
        (5..=180).contains(&name.len())
            && name.ends_with(".wav")
            && !name.starts_with('.')
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    })
}

impl Definition {
    pub fn check_transfer(&self) -> Result<(), String> {
        if let Some(space) = &self.layout.environment.space
            && (space.nodes.iter().any(|n| file_grant(&n.name))
                || space.destinations.iter().any(|d| file_grant(&d.name))
                || space.records.iter().any(|n| file_grant(&n.title) || file_grant(&n.text)))
        {
            return Err("Remove file grants from the spatial environment before copying.".into());
        }
        if file_grant(&self.name) || file_grant(&self.description) {
            return Err("Remove file grants from the workspace header before copying.".into());
        }
        for item in &self.layout.items {
            if item.schema != fields::version()
                && (!item.config.is_empty() || !item.state.is_empty() || item.parts.is_some())
                || item.config.iter().any(|(key, value)| {
                    let known = match item.kind.as_str() {
                        "record" => {
                            key == "mode"
                                && serde_json::from_value::<crate::component::RecordMode>(
                                    value.clone(),
                                )
                                .is_ok()
                        }
                        "program" => match key.as_str() {
                            "app_id" => value.as_str().is_some_and(application_id),
                            "restore" => value == "match",
                            _ => false,
                        },
                        "area" => match key.as_str() {
                            "activate" => value.is_boolean(),
                            "configuration" => fields::area_fields(value, false).is_ok(),
                            _ => false,
                        },
                        "portal" => {
                            key == "workspace"
                                && value.as_str().is_some_and(|v| crate::valid_uid(v, "r"))
                        }
                        "import" => match key.as_str() {
                            "asset" => value.as_str().is_some_and(|s| {
                                s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
                            }),
                            "splat" => value.is_boolean(),
                            _ => false,
                        },
                        "shader" => key == "slug",
                        "protein" => matches!(key.as_str(), "name" | "slug" | "query"),
                        "media" => key == "url",
                        "assertion" => key == "query",
                        "ide" => matches!(key.as_str(), "ignored" | "autosave" | "sidebar"),
                        kind => fields::key(kind, key).is_some(),
                    };
                    !known || private(value)
                })
                || item
                    .state
                    .iter()
                    .any(|(key, value)| !state_allowed(item, key, value) || private(value))
                || item.parts.as_ref().is_some_and(private)
            {
                return Err(format!(
                    "Resolve private or unsupported fields in {} before copying.",
                    item.id
                ));
            }
        }
        Ok(())
    }
}

impl Project {
    pub fn check_transfer(&self, definition: &Definition) -> Result<(), String> {
        definition.check_transfer()?;
        if std::iter::once(&self.root)
            .chain(self.parts.values())
            .any(|s| file_grant(s))
        {
            return Err("Remove file grants from all workspace files before copying.".into());
        }
        Ok(())
    }
}
