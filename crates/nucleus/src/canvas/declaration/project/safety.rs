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

impl Definition {
    pub fn check_transfer(&self) -> Result<(), String> {
        if file_grant(&self.name) || file_grant(&self.description) {
            return Err("Remove file grants from the workspace header before copying.".into());
        }
        for item in &self.layout.items {
            if item.config.iter().any(|(key, value)| {
                let known = match item.kind.as_str() {
                    "record" => key == "mode",
                    "program" => match key.as_str() {
                        "app_id" => value.as_str().is_some_and(application_id),
                        "restore" => value == "match",
                        _ => false,
                    },
                    "area" => matches!(key.as_str(), "activate" | "configuration"),
                    "portal" => {
                        key == "workspace"
                            && value.as_str().is_some_and(|v| crate::valid_uid(v, "r"))
                    }
                    "import" => matches!(key.as_str(), "asset" | "splat"),
                    "shader" => key == "slug",
                    "protein" => matches!(key.as_str(), "name" | "slug" | "query"),
                    "media" => key == "url",
                    "assertion" => key == "query",
                    "ide" => matches!(key.as_str(), "ignored" | "autosave" | "sidebar"),
                    kind => fields::key(kind, key).is_some(),
                };
                !known || private(value)
            }) || item.state.iter().any(|(key, value)| {
                (!matches!(key.as_str(), "text" | "label" | "areas" | "data")
                    && !fields::key(&item.kind, key)
                        .is_some_and(|key| fields::section(key) == fields::Section::State))
                    || private(value)
            }) || item.parts.as_ref().is_some_and(private)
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
