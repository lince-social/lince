pub mod binding;
pub mod bulk;
pub mod coupons;
pub mod density;
pub mod elastic;
pub mod grade;
pub mod library;
pub mod material;
pub mod predict;

use crate::Result;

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
