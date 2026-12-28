use std::fmt::from_fn;

use serde::{Deserialize, Serialize};

use crate::{execution::now, new_uid};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Usage {
    pub id: String,
    pub source: String,
    pub scope: String,
    pub updated_ms: u64,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
    pub context_used: Option<u64>,
    pub context_capacity: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timing: Option<RequestTiming>,
    pub cost: Option<Cost>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RequestTiming {
    pub prepare_ms: u64,
    pub first_text_ms: Option<u64>,
    pub last_text_ms: Option<u64>,
    pub first_save_ms: Option<u64>,
    pub provider_ms: u64,
    pub save_ms: u64,
    pub updates: usize,
    pub saves: usize,
    pub preceding_timeline_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Cost {
    pub amount: f64,
    pub currency: String,
    pub estimated: bool,
}

pub fn now_ms() -> u64 {
    u64::try_from(now().timestamp_millis()).unwrap_or_default()
}

impl Usage {
    pub fn request(
        source: String,
        input: Option<u64>,
        output: Option<u64>,
        total: Option<u64>,
    ) -> Self {
        Self {
            id: new_uid("usage"),
            source,
            scope: "request".into(),
            updated_ms: now_ms(),
            input_tokens: input,
            output_tokens: output,
            total_tokens: total,
            ..Default::default()
        }
    }
}

#[expect(
    missing_docs,
    clippy::exhaustive_enums,
    reason = "Rustdoc feeds the published schema and callers match every variant"
)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    Pending,
    InProgress,
    Completed,
}

#[expect(
    missing_docs,
    clippy::exhaustive_enums,
    reason = "Rustdoc feeds the published schema and callers match every variant"
)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Low,
    Medium,
    High,
}

#[expect(missing_docs, reason = "Rustdoc feeds the published step schema")]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub content: String,
    pub status: StepState,
    pub priority: Priority,
}

const MAX_STEPS: usize = 64;
const MAX_STEP_TEXT_BYTES: usize = 2048;

pub fn validate_steps(steps: &[Step]) -> Result<(), String> {
    if steps.is_empty()
        || steps.len() > MAX_STEPS
        || steps
            .iter()
            .any(|step| step.content.len() > MAX_STEP_TEXT_BYTES || step.content.trim().is_empty())
    {
        return Err("Use 1–64 steps, each with 1–2048 bytes of text.".into());
    }
    Ok(())
}

pub fn steps_text(steps: &[Step]) -> String {
    from_fn(|output| {
        for (
            index,
            Step {
                content,
                status,
                priority,
            },
        ) in steps.iter().enumerate()
        {
            let separator = if index == 0 { "" } else { "\n" };
            write!(output, "{separator}[{status:?}] {content} ({priority:?})")?;
        }
        Ok(())
    })
    .to_string()
}
