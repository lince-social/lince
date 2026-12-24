use crate::error::{Error, Result};
use crate::manifest::is_digest;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const SCHEMA: &str = "ailuros.dependencies/1";
const UNRESOLVED: [&str; 2] = ["unknown", "unverified"];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub affects: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alternative: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digest_scope: Option<String>,
    pub id: String,
    pub included: bool,
    pub kind: String,
    pub license: String,
    pub origin: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub redistribution: String,
    pub revision: String,
    pub sha256: Option<String>,
    pub source: String,
}

impl Item {
    pub fn is_unresolved(&self) -> bool {
        [&self.license, &self.redistribution]
            .iter()
            .any(|value| UNRESOLVED.contains(&value.trim().to_ascii_lowercase().as_str()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inventory {
    pub items: Vec<Item>,
    pub schema: String,
}

impl Inventory {
    pub fn new(items: Vec<Item>) -> Self {
        Self {
            items,
            schema: SCHEMA.to_owned(),
        }
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self> {
        let inventory: Self = serde_json::from_slice(bytes)
            .map_err(|error| Error::MalformedManifest(error.to_string()))?;
        if inventory.schema != SCHEMA {
            return Err(Error::MalformedManifest(format!(
                "unsupported dependency schema {}",
                inventory.schema
            )));
        }
        let mut seen = BTreeSet::new();
        for item in &inventory.items {
            if item.id.trim().is_empty() {
                return Err(Error::MalformedManifest("item id is empty".to_owned()));
            }
            if !seen.insert(item.id.clone()) {
                return Err(Error::DuplicateItem(item.id.clone()));
            }
            for (field, value) in [
                ("kind", &item.kind),
                ("origin", &item.origin),
                ("revision", &item.revision),
                ("source", &item.source),
                ("license", &item.license),
                ("redistribution", &item.redistribution),
            ] {
                if value.trim().is_empty() {
                    return Err(Error::MalformedManifest(format!(
                        "{field} of {} is empty",
                        item.id
                    )));
                }
            }
            if item.affects.is_empty() || item.affects.iter().any(|a| a.trim().is_empty()) {
                return Err(Error::MalformedManifest(format!(
                    "affects of {} is empty",
                    item.id
                )));
            }
            if item.sha256.as_deref().is_some_and(|hash| !is_digest(hash)) {
                return Err(Error::MalformedManifest(format!(
                    "sha256 of {} is not 64 lowercase hexadecimal characters",
                    item.id
                )));
            }
        }
        Ok(inventory)
    }

    pub fn to_json(&self) -> Result<String> {
        let mut text = serde_json::to_string_pretty(self)
            .map_err(|error| Error::MalformedManifest(error.to_string()))?;
        text.push('\n');
        Ok(text)
    }

    pub fn unresolved(&self) -> Vec<&Item> {
        self.items
            .iter()
            .filter(|item| item.is_unresolved())
            .collect()
    }
}
