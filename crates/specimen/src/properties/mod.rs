//! Inline material candidates computed from a selected specimen revision, and the material
//! revisions a design assigns to its regions ([`material`], Ailuros 06): properties with their
//! units, validity intervals and uncertainties, relations over an operating point, imported values
//! that keep their originals, and coupon observations for `evidence/`.
pub mod binding;
pub mod bulk;
pub mod density;
pub mod elastic;
pub mod library;
pub mod material;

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
