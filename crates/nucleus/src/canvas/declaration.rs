mod copy;
pub(super) use copy::CREATED;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Geometry, Metadata, Mutation, Request,
    style::{Style, Theme, Tokens},
};

pub const NAMESPACE: &str = "lince.workspace";
pub const PART_NAMESPACE: &str = "lince.workspace.part";
pub const MAX_SOURCE: usize = 4 << 20;

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    pub paused: bool,
    pub max_pending: u8,
    pub max_repeats: u8,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            paused: false,
            max_pending: 64,
            max_repeats: 4,
        }
    }
}

impl Rules {
    pub fn valid(self) -> bool {
        (1..=64).contains(&self.max_pending) && (2..=16).contains(&self.max_repeats)
    }
}

#[derive(
    Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, schemars::JsonSchema,
)]
#[serde(deny_unknown_fields)]
pub struct Dynamics {
    pub physics: bool,
    pub rules: Rules,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Definition {
    pub uid: String,
    pub slug: String,
    pub name: String,
    pub description: String,
    pub layout: Layout,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub version: u32,
    pub physics: bool,
    #[serde(default)]
    pub rules: Rules,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub themes: BTreeMap<String, Theme>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tokens: Tokens,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub background: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tiling: Option<Value>,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub enum Visibility {
    EditMode,
    OnDemand,
    Reveal { trigger: String, hide_ms: u32 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub id: String,
    pub kind: String,
    pub center: [f64; 2],
    pub size: [f64; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub config: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub state: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bindings: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tokens: Tokens,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parts: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<Visibility>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub metadata: Metadata,
}

pub fn application_id(app: &str) -> bool {
    !app.is_empty()
        && app.len() <= 255
        && app
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

fn is_default(metadata: &Metadata) -> bool {
    metadata == &Metadata::default()
}

fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn map_keys(value: &mut Value, encode: bool) -> Result<(), String> {
    match value {
        Value::Array(items) => {
            for item in items {
                map_keys(item, encode)?;
            }
        }
        Value::Object(map) => {
            for (mut key, mut field) in std::mem::take(map) {
                map_keys(&mut field, encode)?;
                if encode {
                    let valid = key.len() <= 200
                        && key
                            .as_bytes()
                            .first()
                            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
                        && key
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
                    if !valid || key.starts_with("_key_") {
                        let encoded = key
                            .as_bytes()
                            .iter()
                            .map(|b| format!("{b:02x}"))
                            .collect::<String>();
                        key = format!("_key_{encoded}");
                    }
                } else if let Some(raw) = key.strip_prefix("_key_") {
                    if raw.len() % 2 != 0 || !raw.is_ascii() {
                        return Err("Invalid escaped key.".into());
                    }
                    let bytes = (0..raw.len())
                        .step_by(2)
                        .map(|i| u8::from_str_radix(&raw[i..i + 2], 16))
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(error)?;
                    key = String::from_utf8(bytes).map_err(error)?;
                }
                if map.insert(key, field).is_some() {
                    return Err("Duplicate workspace field.".into());
                }
            }
        }
        _ => {}
    }
    Ok(())
}

impl Definition {
    pub fn validate(&self) -> Result<(), String> {
        super::validation::workspace_name(&self.name)?;
        if !crate::valid_uid(&self.uid, "r")
            || !crate::valid_slug(&self.slug)
            || self.layout.version != 1
            || !self.layout.rules.valid()
            || self.layout.items.len() > 4096
            || !(Style {
                themes: self.layout.themes.clone(),
                theme: self.layout.theme.clone(),
                tokens: self.layout.tokens.clone(),
            })
            .valid()
        {
            return Err("Invalid workspace identity, version, size or style.".into());
        }
        let mut ids = BTreeSet::new();
        for item in &self.layout.items {
            if item.id.len() > 80
                || item.id.is_empty()
                || !item
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            {
                return Err("Choose a stable workspace item name.".into());
            }
            if !ids.insert(&item.id)
                || item.kind.is_empty()
                || item.kind.len() > 128
                || !item.metadata.validate()
                || !item.metadata.tokens.is_empty()
                || item.metadata.target.is_some()
                || item.metadata.visibility.is_some()
                || !super::style::valid_tokens(&item.tokens)
                || item.bindings.len() > 256
                || item.bindings.iter().any(|id| !crate::valid_uid(id, "r"))
            {
                return Err("Invalid or duplicate workspace item.".into());
            }
            Geometry {
                position: item.center,
                size: item.size,
            }
            .validate()?;
        }
        for item in &self.layout.items {
            if let Some(Visibility::Reveal { trigger, .. }) = &item.visibility
                && (trigger == &item.id || !ids.contains(trigger))
            {
                return Err("Unresolved reveal trigger.".into());
            }
            if item
                .target
                .as_ref()
                .is_some_and(|target| !ids.contains(target) || target == &item.id)
            {
                return Err("Unresolved local control target.".into());
            }
        }
        Ok(())
    }

    pub fn parse(source: &str) -> Result<Self, String> {
        if source.len() > MAX_SOURCE {
            return Err("Workspace source exceeds 4 MiB.".into());
        }
        let document = lingua::parse(source).map_err(error)?;
        let mut projected = lingua::project(&document).map_err(error)?;
        if !projected.imports.is_empty()
            || !projected.rules.is_empty()
            || !projected.frequencies.is_empty()
            || projected.records.len() != 1
            || projected.extensions.len() != 1
        {
            return Err("Use one local header and one workspace Extension.".into());
        }
        let record = projected.records.remove(0);
        let mut extension = projected.extensions.remove(0);
        if record.slug.as_ref() != Some(&extension.target_slug)
            || extension.namespace != NAMESPACE
            || !record.assertions.is_empty()
            || record.quantity != Some(("0".into(), None))
        {
            return Err("Invalid workspace header or Extension target.".into());
        }
        map_keys(&mut extension.fields, false)?;
        let definition = Self {
            uid: record.uid,
            slug: extension.target_slug,
            name: record.head,
            description: record.body,
            layout: serde_json::from_value(extension.fields).map_err(error)?,
        };
        definition.validate()?;
        Ok(definition)
    }

    pub fn render(&self) -> Result<String, String> {
        self.validate()?;
        let header = lingua::ProjectedRecord {
            uid: self.uid.clone(),
            slug: Some(self.slug.clone()),
            head: self.name.clone(),
            body: self.description.clone(),
            quantity: Some(("0".into(), None)),
            assertions: vec![],
        };
        let mut fields = serde_json::to_value(&self.layout).map_err(error)?;
        map_keys(&mut fields, true)?;
        let mut source = lingua::render_record(&header).map_err(error)?;
        source.push('\n');
        source.push_str(&lingua::extension::render(&self.slug, NAMESPACE, &fields).map_err(error)?);
        if Self::parse(&source)? != *self {
            return Err("The workspace did not round-trip through Lingua.".into());
        }
        Ok(source)
    }

    pub fn external_edit(
        &self,
        current: &Self,
        incoming: &Self,
        workspace: u64,
        revision: u64,
    ) -> Result<Option<Request>, String> {
        incoming.validate()?;
        if self.uid != incoming.uid || self.uid != current.uid || self.slug != incoming.slug {
            return Err("The workspace source has a different identity.".into());
        }
        let mut accepted = self.clone();
        let mut mutations = Vec::new();
        accepted.description.clone_from(&incoming.description);
        if changed(&self.name, &current.name, &incoming.name)? {
            mutations.push(Mutation::RenameWorkspace {
                workspace,
                name: incoming.name.clone(),
            });
        }
        accepted.name.clone_from(&incoming.name);
        let (base, live, file) = (&self.layout, &current.layout, &incoming.layout);
        let physics = changed(&base.physics, &live.physics, &file.physics)?;
        let rules = changed(&base.rules, &live.rules, &file.rules)?;
        if physics || rules {
            if physics && file.physics
                || rules
                    && (live.rules.paused && !file.rules.paused
                        || file.rules.max_pending > live.rules.max_pending
                        || file.rules.max_repeats > live.rules.max_repeats)
            {
                return Err(
                    "Enable physics or expand rule execution from the workspace controls.".into(),
                );
            }
            mutations.push(Mutation::SetDynamics {
                workspace,
                value: Dynamics {
                    physics: if physics { file.physics } else { live.physics },
                    rules: if rules { file.rules } else { live.rules },
                },
            });
        }
        accepted.layout.physics = file.physics;
        accepted.layout.rules = file.rules;
        if changed(&base.theme, &live.theme, &file.theme)? {
            mutations.push(Mutation::SetTheme {
                workspace,
                value: file.theme.clone(),
            });
        }
        accepted.layout.theme.clone_from(&file.theme);
        for (name, theme) in &file.themes {
            if base.themes.get(name) == Some(theme) {
                continue;
            }
            if changed(&base.themes.get(name), &live.themes.get(name), &Some(theme))? {
                mutations.push(Mutation::DefineTheme {
                    workspace,
                    name: name.clone(),
                    theme: Some(theme.clone()),
                });
            }
            accepted.layout.themes.insert(name.clone(), theme.clone());
        }
        token_changes(
            &mut mutations,
            workspace,
            None,
            &base.tokens,
            &live.tokens,
            &file.tokens,
        )?;
        accepted.layout.tokens.clone_from(&file.tokens);
        let live_items: BTreeMap<_, _> = live.items.iter().map(|i| (&i.id, i)).collect();
        for (old, new) in accepted.layout.items.iter_mut().zip(&file.items) {
            if old == new {
                continue;
            }
            if old.id != new.id || old.kind != new.kind {
                return Err("Changing workspace membership requires review.".into());
            }
            let item = live_items
                .get(&old.id)
                .ok_or("An edited item was removed.")?;
            if item.kind != old.kind {
                return Err("The component changed since the last checkpoint.".into());
            }
            let placement = old.id.clone();
            if changed(&old.center, &item.center, &new.center)? {
                mutations.push(Mutation::Move {
                    placement: placement.clone(),
                    workspace,
                    position: new.center,
                });
            }
            if changed(&old.size, &item.size, &new.size)? {
                mutations.push(Mutation::Resize {
                    placement: placement.clone(),
                    size: new.size,
                });
            }
            old.center = new.center;
            old.size = new.size;
            token_changes(
                &mut mutations,
                workspace,
                Some(&placement),
                &old.tokens,
                &item.tokens,
                &new.tokens,
            )?;
            old.tokens.clone_from(&new.tokens);
            for (key, value) in &new.config {
                if old.config.get(key) == Some(value) {
                    continue;
                }
                if !matches!(
                    (item.kind.as_str(), key.as_str()),
                    ("todo", "show-ids")
                        | ("boards--calendar", "year" | "month")
                        | ("document", "zoom")
                        | ("explorer", "grid" | "ignored")
                        | ("square", "hover")
                ) {
                    return Err("This component change requires review.".into());
                }
                if changed(&old.config.get(key), &item.config.get(key), &Some(value))? {
                    mutations.push(Mutation::SetSetting {
                        placement: placement.clone(),
                        key: format!(
                            "{}.{key}",
                            match item.kind.as_str() {
                                "boards--calendar" => "calendar",
                                "square" => "sand",
                                k => k,
                            }
                        ),
                        value: value.clone(),
                    });
                }
                old.config.insert(key.clone(), value.clone());
            }
        }
        if accepted != *incoming {
            return Err(
                "This edit needs review. The file and live workspace were both preserved.".into(),
            );
        }
        if mutations.is_empty() {
            return Ok(None);
        }
        let request = Request::Mutate {
            request_id: crate::new_uid("request"),
            expected_revision: revision,
            mutation: Mutation::Batch { mutations },
        };
        request.validate()?;
        Ok(Some(request))
    }
}

fn changed<T: PartialEq>(old: &T, live: &T, file: &T) -> Result<bool, String> {
    if old == file || live == file {
        return Ok(false);
    }
    if old != live {
        return Err("The same workspace field changed since inspection.".into());
    }
    Ok(true)
}

pub fn token_changes(
    out: &mut Vec<Mutation>,
    workspace: u64,
    placement: Option<&str>,
    base: &Tokens,
    current: &Tokens,
    file: &Tokens,
) -> Result<(), String> {
    for key in base.keys().chain(file.keys()).collect::<BTreeSet<_>>() {
        if changed(&base.get(key), &current.get(key), &file.get(key))? {
            out.push(Mutation::SetToken {
                workspace,
                placement: placement.map(str::to_owned),
                theme: None,
                token: key.clone(),
                value: file.get(key).cloned(),
            });
        }
    }
    Ok(())
}
