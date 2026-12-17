//! The `ailuros.dependencies/1` inventory kept at `requirements/dependencies.json`.
//!
//! One entry per dependency: embedded files, external tools, physical components and anything
//! excluded from sharing. Each carries an identity, a pinned revision, a digest when one is
//! available, the terms it travels under, the reason behind the decision, the operations it affects
//! and the replacement path when there is one. `included: false` says only that the bytes are
//! absent; it says nothing about whether the dependency is permitted.
//!
//! **The schema is pinned.** The Record fixes this document, so unknown fields are refused rather
//! than preserved: a field this reader does not know could carry an obligation it would then
//! silently drop. The two example inventories in the reference study are incomplete on purpose and
//! both parse, including the `digest_scope` they use to say that a launcher checksum identifies one
//! file and not a whole dependency tree.
//!
//! **Unresolved items.** [`Inventory::unresolved`] returns the entries whose terms are still
//! `unknown` or `unverified`. They may stay in a draft; from Custom onward they cannot support an
//! accepted design, so the project crate blocks adoption on exactly this list.

use crate::error::{Error, Result};
use crate::manifest::is_digest;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// The only schema identifier this reader admits.
pub const SCHEMA: &str = "ailuros.dependencies/1";
/// Terms that have not been established yet.
const UNRESOLVED: [&str; 2] = ["unknown", "unverified"];

/// One declared dependency. Fields are declared in the sorted order the document emits them in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    /// The operations that become unavailable without this dependency.
    pub affects: Vec<String>,
    /// The replacement path, when one has been identified.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alternative: Option<String>,
    /// What `sha256` covers, when it covers less than the whole dependency.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digest_scope: Option<String>,
    /// The stable identity of this dependency within the project.
    pub id: String,
    /// Whether the bytes travel inside the package.
    pub included: bool,
    /// What kind of dependency this is: `external-tool`, `fmi3-co-simulation`, a part, a standard.
    pub kind: String,
    /// The licence or agreement, as an SPDX identifier where one represents the terms accurately.
    pub license: String,
    /// Where the terms were read.
    pub origin: String,
    /// Why the decision stands as recorded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Whether and how this dependency may be redistributed.
    pub redistribution: String,
    /// The pinned version of this dependency.
    pub revision: String,
    /// Lowercase hexadecimal SHA-256 when a digest is available, `null` when none is.
    pub sha256: Option<String>,
    /// Where the dependency itself can be obtained.
    pub source: String,
}

impl Item {
    /// Whether the terms of this item are still `unknown` or `unverified`.
    pub fn is_unresolved(&self) -> bool {
        [&self.license, &self.redistribution]
            .iter()
            .any(|value| UNRESOLVED.contains(&value.trim().to_ascii_lowercase().as_str()))
    }
}

/// The inventory document. Fields are declared in the sorted order the document emits them in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inventory {
    /// Every declared dependency, in the order the document lists them.
    pub items: Vec<Item>,
    /// Always [`SCHEMA`].
    pub schema: String,
}

impl Inventory {
    /// An empty inventory for this schema.
    pub fn new(items: Vec<Item>) -> Self {
        Self {
            items,
            schema: SCHEMA.to_owned(),
        }
    }

    /// Read and type one inventory document.
    ///
    /// Refuses an unknown schema, an unknown field, an empty identity, a repeated item id, an empty
    /// `affects` list and a digest that is not 64 lowercase hexadecimal characters.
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

    /// The exact bytes this inventory publishes: sorted keys, two-space indentation, final newline.
    pub fn to_json(&self) -> Result<String> {
        let mut text = serde_json::to_string_pretty(self)
            .map_err(|error| Error::MalformedManifest(error.to_string()))?;
        text.push('\n');
        Ok(text)
    }

    /// Every item whose terms are still `unknown` or `unverified`.
    pub fn unresolved(&self) -> Vec<&Item> {
        self.items
            .iter()
            .filter(|item| item.is_unresolved())
            .collect()
    }
}
