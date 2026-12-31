use std::{fmt, path::PathBuf};

use serde::{Deserialize, Serialize};
use url::Url;
use zeroize::Zeroize;

use crate::runtime::MAX_CONTEXT_BYTES;

const MIN_CONTEXT_BYTES: usize = 8 * 1024;
const MAX_ACCOUNT_BYTES: usize = 160;
const MAX_MODEL_BYTES: usize = 256;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret([redacted])")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProviderKind(pub String);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Settings {
    pub enabled: bool,
    pub provider: ProviderKind,
    #[serde(default)]
    pub auth_method: String,
    pub model: String,
    pub endpoint: String,
    pub directory: PathBuf,
    #[serde(default)]
    pub account: String,
    #[serde(default)]
    pub reasoning: Option<String>,
    #[serde(default)]
    pub fast: bool,
    #[serde(default)]
    pub context_budget_bytes: Option<usize>,
}

pub fn valid_effort(level: &str) -> bool {
    !level.is_empty()
        && level.len() <= 64
        && level
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

impl Settings {
    pub fn validate(&mut self) -> Result<(), String> {
        if self
            .context_budget_bytes
            .is_some_and(|budget| !(MIN_CONTEXT_BYTES..=MAX_CONTEXT_BYTES).contains(&budget))
        {
            return Err("Choose a context budget between 2,731 and 174,762 tokens.".into());
        }
        if self.account.len() > MAX_ACCOUNT_BYTES || self.account.chars().any(char::is_control) {
            return Err("Invalid native account identifier.".into());
        }
        if self
            .reasoning
            .as_deref()
            .is_some_and(|value| !valid_effort(value))
        {
            return Err("Choose an available reasoning effort.".into());
        }
        self.model.truncate(self.model.trim_end().len());
        let leading = self.model.len() - self.model.trim_start().len();
        if leading != 0 {
            self.model.drain(..leading);
        }
        if self.model.len() > MAX_MODEL_BYTES {
            return Err("Choose a model name (at most 256 bytes).".into());
        }
        let endpoint = self.endpoint.trim();
        if !endpoint.is_empty() {
            let mut url =
                Url::parse(endpoint).map_err(|_| "The provider endpoint must be a URL.")?;
            if !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some()
            {
                return Err("Keep credentials in the API key field, not in the endpoint.".into());
            }
            let local = url
                .host_str()
                .is_some_and(|host| matches!(host, "localhost" | "127.0.0.1" | "[::1]"));
            if url.scheme() != "https" && !(url.scheme() == "http" && local) {
                return Err("Use HTTPS, or HTTP for a provider on localhost.".into());
            }
            if !url.path().ends_with('/') {
                url.set_path(&format!("{}/", url.path()));
            }
            self.endpoint = url.into();
        }
        if !self.directory.as_os_str().is_empty() {
            if !self.directory.is_absolute() || !self.directory.is_dir() {
                return Err("Choose an existing working directory using its full path, or leave it empty to inherit from the Fiote parent.".into());
            }
            self.directory = self
                .directory
                .canonicalize()
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}
