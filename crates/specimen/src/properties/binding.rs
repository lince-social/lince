//! The resolved effective density of one local placement, independent of the appearance.
use serde::{Deserialize, Serialize};
pub const KEY: &str = "physical.binding.density.v1";
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    pub source: String,
    pub source_revision: String,
    pub material: String,
    pub conditions: String,
    pub kg_m3: f64,
    pub standard_uncertainty: Option<f64>,
}
impl Binding {
    pub fn validate(&self) -> Result<(), String> {
        if [
            &self.source,
            &self.source_revision,
            &self.material,
            &self.conditions,
        ]
        .iter()
        .any(|t| t.trim().is_empty())
            || !self.kg_m3.is_finite()
            || self.kg_m3 <= 0.
            || self
                .standard_uncertainty
                .is_some_and(|u| !u.is_finite() || u < 0.)
        {
            return Err("invalid material binding, provenance or density".into());
        }
        Ok(())
    }
    pub fn encode(&self) -> Result<String, String> {
        self.validate()?;
        serde_json::to_string(self).map_err(|e| e.to_string())
    }
    pub fn summary(&self) -> String {
        format!(
            "{} · {:.5} kg/m³ · {} · source {} @ {}",
            self.material, self.kg_m3, self.conditions, self.source, self.source_revision
        )
    }
}
