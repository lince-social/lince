use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type Tokens = BTreeMap<String, String>;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Style {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub themes: BTreeMap<String, Theme>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tokens: Tokens,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    pub scheme: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tokens: Tokens,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Paint {
    pub input: String,
    pub choices: Vec<String>,
    pub ttl_ms: u32,
    pub paused: bool,
}

impl Paint {
    pub fn valid(&self, property: &str) -> bool {
        matches!(property, "SandBackground" | "SandBorder")
            && !self.input.is_empty()
            && self.input.len() <= 64
            && self.input.as_bytes()[0].is_ascii_alphabetic()
            && self
                .input
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            && (100..=300_000).contains(&self.ttl_ms)
            && (1..=16).contains(&self.choices.len())
            && self.choices.iter().enumerate().all(|(i, value)| {
                value.len() == 7
                    && value.starts_with('#')
                    && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
                    && !self.choices[..i]
                        .iter()
                        .any(|v| value.eq_ignore_ascii_case(v))
            })
    }
}

pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 80
        && name.trim() == name
        && !name.chars().any(char::is_control)
}

pub(super) fn valid_tokens(tokens: &Tokens) -> bool {
    tokens.len() <= 64 && tokens.iter().all(|(k, v)| valid_name(k) && valid_name(v))
}

impl Theme {
    pub(super) fn valid(&self) -> bool {
        valid_name(&self.scheme) && valid_tokens(&self.tokens)
    }
}

impl Style {
    pub fn valid(&self) -> bool {
        self.themes.len() <= 32
            && self
                .themes
                .iter()
                .all(|(key, theme)| valid_name(key) && theme.valid())
            && self
                .theme
                .as_ref()
                .is_none_or(|key| self.themes.contains_key(key))
            && valid_tokens(&self.tokens)
    }
}

impl super::Snapshot {
    pub(super) fn style_mut(&mut self, workspace: u64) -> Result<&mut Style, String> {
        self.workspaces
            .iter_mut()
            .find(|space| space.id == workspace)
            .map(|space| &mut space.style)
            .ok_or_else(|| "The workspace no longer exists.".into())
    }
}
