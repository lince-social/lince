//! Local references for a Rule consequence. A reference conveys no grant.

use serde::{Deserialize, Serialize};

/// Operation requested from the owner of a pinned binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum GeistOperation {
    Decide,
    Start,
    Stop,
    Experiment,
    Train,
}

/// The only numeric projection a provider may publish for this invocation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GeistSignal {
    pub uid: String,
    pub unit: Option<String>,
    pub ttl_ms: u32,
    #[serde(default)]
    pub minimum_confidence_ppm: u32,
}

/// A consequence can disclose a literal, the carried value, or a named
/// reading already demanded by the successful branch of this Condition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "from", rename_all = "kebab-case", deny_unknown_fields)]
pub enum GeistInput {
    Carry,
    Reading { function: String, reference: String, window_seconds: Option<i64> },
    Literal { value: super::LiteralValue },
}

/// The binding revision pins roles, allowed operations, model and local authority.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GeistBinding {
    pub uid: String,
    pub revision: u64,
    pub operation: GeistOperation,
    pub budget_ms: u32,
    pub review: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<GeistSignal>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub inputs: std::collections::BTreeMap<String, GeistInput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epoch: Option<u64>,
}

impl GeistBinding {
    /// Reject ambiguous keys, unbounded waits, and invalid output contracts.
    ///
    /// # Errors
    ///
    /// Returns a message for an invalid binding reference or Signal definition.
    pub fn validate(&self) -> Result<(), String> {
        if self.uid.is_empty()
            || self.uid.len() > 200
            || self
                .uid
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
            || self.revision == 0
            || !(1..=300_000).contains(&self.budget_ms)
        {
            return Err("Choose a binding revision and a dispatch budget of 1–300000 ms".into());
        }
        if self.epoch == Some(0) || self.inputs.len() > 128
            || self.inputs.iter().any(|(k,v)| {
                k.is_empty() || k.len() > 128 || k.contains(['~','/']) || k.contains(char::is_control)
                    || match v {
                        GeistInput::Literal { value } => value.value_type().is_err()
                            || crate::json::encoded_len(value).map_or(true,|n|n>65536),
                        GeistInput::Reading { function, reference, .. } =>
                            function.is_empty() || function.len() > 128 || reference.is_empty() || reference.len() > 256,
                        GeistInput::Carry => false,
                    }
            }) {
            return Err("Choose named inputs, a current activation and bounded values".into());
        }
        if let Some(signal) = &self.signal
            && (!crate::valid_uid(&signal.uid, "r")
                || signal
                    .unit
                    .as_ref()
                    .is_some_and(|uid| !crate::valid_uid(uid, "c"))
                || signal.ttl_ms == 0
                || signal.minimum_confidence_ppm > 1_000_000
                || self.operation != GeistOperation::Decide
                || self.review)
        {
            return Err("Publishing a Signal requires a live decision, valid units, confidence and lifetime".into());
        }
        Ok(())
    }
}
