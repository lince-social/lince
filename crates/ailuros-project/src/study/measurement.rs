//! Acquisition information belongs to the physical observation. It carries no
//! predicted answer and grants no authority to operate an instrument.
pub mod trial;

use crate::dependencies::privacy::public_text;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Setup {
    pub instrument: String,
    pub configuration: String,
    pub at_unix_ms: u64,
    pub uncertainty: f64,
    pub unit: String,
}
impl Setup {
    /// "now" means the operator is recording a contemporaneous observation.
    /// A transcription must carry the original acquisition time.
    pub fn read(
        instrument: &str,
        configuration: &str,
        at: &str,
        uncertainty: &str,
        unit: &str,
    ) -> Result<Self, String> {
        let at_unix_ms=match at.trim(){
            "now"=>SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e|e.to_string())?.as_millis().try_into().map_err(|_|"Acquisition time overflow.")?,
            text=>text.parse::<u64>().map_err(|_|"Give the observation time in Unix milliseconds, or now for a current measurement.")?,
        };
        let setup = Self {
            instrument: instrument.trim().into(),
            configuration: configuration.trim().into(),
            at_unix_ms,
            uncertainty: uncertainty
                .trim()
                .parse()
                .map_err(|_| "Give the absolute uncertainty of the observation.")?,
            unit: unit.into(),
        };
        setup.validate(unit)?;
        Ok(setup)
    }

    pub fn validate(&self, unit: &str) -> Result<(), String> {
        for (key, text) in [
            ("instrument", &self.instrument),
            ("configuration", &self.configuration),
            ("unit", &self.unit),
        ] {
            if text.trim().is_empty() || text.len() > 512 || !public_text(text) {
                return Err(format!("Record the {key}, excluding private details."));
            }
        }
        if self.at_unix_ms == 0
            || self.unit != unit
            || !self.uncertainty.is_finite()
            || self.uncertainty < 0.
        {
            return Err(format!(
                "Check acquisition time and nonnegative absolute uncertainty in {unit}."
            ));
        }
        Ok(())
    }
    pub fn describe(&self) -> String {
        format!(
            "{} · {} · {} Unix ms · ±{} {}",
            self.instrument, self.configuration, self.at_unix_ms, self.uncertainty, self.unit
        )
    }
}
