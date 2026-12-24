use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use uuid::{Uuid, fmt::Hyphenated};

use crate::json::encoded_len;

pub const MAX_ENTRIES: usize = 4096;
pub const MAX_BYTES: u64 = 1 << 40;
pub const MAX_OFFER_BYTES: usize = 2 * 1024 * 1024;

const OFFER_ENVELOPE_BYTES: usize = 128;
const HASH_HEX_BYTES: usize = 64;
const MAX_PATH_BYTES: usize = 1024;
const MAX_PATH_COMPONENTS: usize = 64;
const MAX_COMPONENT_BYTES: usize = 240;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub path: String,
    pub hash: Option<String>,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub id: String,
    pub entries: Vec<Entry>,
}

impl Manifest {
    pub fn bytes(&self) -> u64 {
        self.entries.iter().map(|entry| entry.size).sum()
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.id.len() != Hyphenated::LENGTH || Uuid::parse_str(&self.id).is_err() {
            return Err("Invalid Blob Sync offer identifier".into());
        }
        if self.entries.is_empty() || self.entries.len() > MAX_ENTRIES {
            return Err(format!(
                "Choose between 1 and {MAX_ENTRIES} files and directories"
            ));
        }
        let mut paths = BTreeMap::new();
        let mut total = 0u64;
        for entry in &self.entries {
            validate_path(&entry.path)?;
            if paths
                .insert(entry.path.to_lowercase(), entry.hash.is_none())
                .is_some()
            {
                return Err("Files must have distinct names, including letter case".into());
            }
            match &entry.hash {
                Some(hash)
                    if hash.len() == HASH_HEX_BYTES
                        && hash.bytes().all(|b| b.is_ascii_hexdigit()) => {}
                None if entry.size == 0 => {}
                _ => return Err("Invalid file hash or directory size".into()),
            }
            total = total
                .checked_add(entry.size)
                .filter(|bytes| *bytes <= MAX_BYTES)
                .ok_or("A Blob Sync copy cannot exceed 1 TiB")?;
        }
        if paths
            .keys()
            .filter_map(|path| path.rsplit_once('/'))
            .any(|(parent, _)| paths.get(parent) != Some(&true))
        {
            return Err("Every parent must be a directory in the offer".into());
        }
        if encoded_len(self).map_err(|error| error.to_string())?
            > MAX_OFFER_BYTES - OFFER_ENVELOPE_BYTES
        {
            return Err("The file list is too large for one offer".into());
        }
        Ok(())
    }
}

pub fn validate_path(path: &str) -> Result<(), String> {
    let parts = path.split('/');
    if path.is_empty()
        || path.len() > MAX_PATH_BYTES
        || parts.clone().nth(MAX_PATH_COMPONENTS).is_some()
    {
        return Err("Invalid file path length".into());
    }
    for part in parts {
        if part.is_empty()
            || part.len() > MAX_COMPONENT_BYTES
            || part.ends_with(['.', ' '])
            || part
                .chars()
                .any(|c| c.is_control() || "\\:<>\"|?*".contains(c))
            || is_reserved_name(part)
        {
            return Err(
                "Choose portable filenames without special characters or parent paths".into(),
            );
        }
    }
    Ok(())
}

fn is_reserved_name(part: &str) -> bool {
    let stem = part
        .split_once('.')
        .map_or(part, |(stem, _)| stem)
        .as_bytes();
    [b"CON", b"PRN", b"AUX", b"NUL"]
        .iter()
        .any(|reserved| stem.eq_ignore_ascii_case(*reserved))
        || matches!(
            stem.split_last(),
            Some((b'1'..=b'9', prefix))
                if prefix.eq_ignore_ascii_case(b"COM") || prefix.eq_ignore_ascii_case(b"LPT")
        )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub node_id: String,
    pub label: String,
    pub nearby: bool,
}
