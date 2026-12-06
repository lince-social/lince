//! Inline material candidates computed from a selected specimen revision.
pub mod binding;
pub mod bulk;
pub mod density;
pub mod elastic;

use crate::Result;

/// References to the actual edited specimen, source data and applicable conditions.
/// The caller supplies its authoritative revision identifier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evidence {
    pub specimen_revision: String,
    pub data_source: String,
    pub conditions: String,
}
impl Evidence {
    pub fn validate(&self) -> Result<()> {
        if [&self.specimen_revision, &self.data_source, &self.conditions]
            .iter()
            .any(|s| s.trim().is_empty())
        {
            return Err("missing specimen revision, evidence source or material conditions".into());
        }
        Ok(())
    }
}
pub mod pack;
