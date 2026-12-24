use std::{collections::BTreeMap, fmt};

use serde::{Deserialize, Serialize};

use crate::{
    BinaryOperator, CanonicalHash, DecimalValue, FailurePath, LiteralValue, LocalId, NodeOperation,
    OutputRef, ProgramAst, ProofStatus, Rounding, TimestampMs, ValueType, prove_program,
};

mod control;
mod expression;
mod meter;
mod node;

use meter::{FuelMeter, Path, Site};
use node::evaluate_node;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EvaluationErrorCode {
    ProofRejected,
    MissingInput,
    MissingParameter,
    MissingStateSource,
    RuntimeTypeMismatch,
    ArithmeticOverflow,
    DivisionByZero,
    FuelExhausted,
    ExpressionDepthExceeded,
    MissingLogicalTime,
    NonMonotonicLogicalTime,
    ReplayRequired,
    InvariantViolation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvaluationError {
    pub code: EvaluationErrorCode,
    pub message: String,
    pub path: FailurePath,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<LocalId>,
    pub fuel_used: u64,
}

impl fmt::Display for EvaluationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} at {}: {}", self.code, self.path, self.message)
    }
}

impl std::error::Error for EvaluationError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvaluationLimits {
    pub fuel: u64,
    pub max_expression_depth: u16,
}

impl Default for EvaluationLimits {
    fn default() -> Self {
        Self {
            fuel: 100_000,
            max_expression_depth: 128,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct FrozenEvaluationContext {
    #[serde(default)]
    pub boundary_values: BTreeMap<LocalId, LiteralValue>,
    #[serde(default)]
    pub parameter_values: BTreeMap<LocalId, LiteralValue>,
    #[serde(default)]
    pub delay_state: BTreeMap<LocalId, LiteralValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logical_at: Option<TimestampMs>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub control_state: BTreeMap<LocalId, ControlState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ControlState {
    Threshold { active: bool },
    Debounce {
        stable: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        pending: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pending_since: Option<TimestampMs>,
        #[serde(skip_serializing_if = "Option::is_none")]
        last_observed_at: Option<TimestampMs>,
    },
    Cooldown {
        #[serde(skip_serializing_if = "Option::is_none")]
        last_allowed_at: Option<TimestampMs>,
        #[serde(skip_serializing_if = "Option::is_none")]
        last_observed_at: Option<TimestampMs>,
    },
    RateLimit {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        accepted_at: Vec<TimestampMs>,
        #[serde(skip_serializing_if = "Option::is_none")]
        last_observed_at: Option<TimestampMs>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeTrace {
    pub node: LocalId,
    pub inputs: BTreeMap<LocalId, LiteralValue>,
    pub outputs: BTreeMap<LocalId, LiteralValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_before: Option<LiteralValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub staged_state_update: Option<LiteralValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_state_before: Option<ControlState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staged_control_state_update: Option<ControlState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoundingNote {
    pub node: LocalId,
    pub path: FailurePath,
    pub operator: BinaryOperator,
    pub scale: u8,
    pub rounding: Rounding,
    pub result: DecimalValue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvaluationResult {
    pub revision_hash: CanonicalHash,
    pub outputs: BTreeMap<LocalId, LiteralValue>,
    pub trace: Vec<NodeTrace>,
    pub state_updates: BTreeMap<LocalId, LiteralValue>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub control_state_updates: BTreeMap<LocalId, ControlState>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rounding: Vec<RoundingNote>,
    pub fuel_used: u64,
}

pub fn evaluate_program(
    program: &ProgramAst,
    context: &FrozenEvaluationContext,
    limits: EvaluationLimits,
) -> Result<EvaluationResult, EvaluationError> {
    let proof = prove_program(program);
    if proof.status != ProofStatus::Accepted {
        return Err(EvaluationError {
            code: EvaluationErrorCode::ProofRejected,
            message: format!("program has {} Proof issue(s)", proof.issues.len()),
            path: FailurePath::root(),
            node: None,
            fuel_used: 0,
        });
    }
    let revision_hash = proof.revision_hash.ok_or_else(|| EvaluationError {
        code: EvaluationErrorCode::InvariantViolation,
        message: "accepted Proof has no revision hash".to_string(),
        path: FailurePath::root(),
        node: None,
        fuel_used: 0,
    })?;
    let mut meter = FuelMeter::new(limits);
    let mut trace = Vec::with_capacity(proof.evaluation_order.len());
    let mut index = BTreeMap::new();
    let mut control_state_updates = BTreeMap::new();

    for node_id in proof.evaluation_order {
        let site = Site::node(&node_id);
        meter.consume(site)?;
        let (key, node) = program
            .nodes
            .get_key_value(&node_id)
            .ok_or_else(|| meter.invariant(site, "Proof order contains an unknown node"))?;
        let mut inputs = BTreeMap::new();
        if !node.operation.is_state_boundary() {
            for (name, binding) in &node.inputs {
                let value = traced_value(&trace, &index, &binding.source).ok_or_else(|| {
                    meter.invariant(
                        site.at(Path::InputSource(name)),
                        "Proof order did not make an input source available",
                    )
                })?;
                ensure_type(value, &binding.expected_type, site, &meter)?;
                inputs.insert(name.clone(), value.clone());
            }
        }
        let evaluated = evaluate_node(program, node, &inputs, context, site, &mut meter)?;
        for (name, value) in &evaluated.outputs {
            let contract = node
                .outputs
                .get(name)
                .ok_or_else(|| meter.invariant(site, "Proof accepted an undeclared node output"))?;
            ensure_type(value, &contract.value_type, site, &meter)?;
        }
        index.insert(key, trace.len());
        if let Some(update) = &evaluated.control_state_update {
            control_state_updates.insert(node_id.clone(), update.clone());
        }
        trace.push(NodeTrace {
            node: node_id,
            inputs,
            outputs: evaluated.outputs,
            state_before: evaluated.delay_state_before,
            staged_state_update: None,
            control_state_before: evaluated.control_state_before,
            staged_control_state_update: evaluated.control_state_update,
        });
    }

    let mut state_updates = BTreeMap::new();
    for (node_id, node) in &program.nodes {
        let NodeOperation::Delay { input, .. } = &node.operation else {
            continue;
        };
        let site = Site::node(node_id);
        let binding = node
            .inputs
            .get(input)
            .ok_or_else(|| meter.invariant(site, "Proof accepted a delay without an input"))?;
        let value = traced_value(&trace, &index, &binding.source).ok_or_else(|| {
            meter.error(
                EvaluationErrorCode::MissingStateSource,
                site.at(Path::DelayInput),
                "delay update source did not produce a value",
            )
        })?;
        ensure_type(value, &binding.expected_type, site, &meter)?;
        let update = value.clone();
        let item = index
            .get(node_id)
            .and_then(|&slot| trace.get_mut(slot))
            .ok_or_else(|| meter.invariant(site, "Proof order did not include a delay"))?;
        state_updates.insert(node_id.clone(), update.clone());
        item.inputs.insert(input.clone(), update.clone());
        item.staged_state_update = Some(update);
    }

    let outputs = program
        .outputs
        .iter()
        .map(|(name, source)| {
            let value = traced_value(&trace, &index, source).ok_or_else(|| {
                meter.invariant(
                    Site::node(&source.node).at(Path::Output(name)),
                    "declared Program output was not evaluated",
                )
            })?;
            Ok((name.clone(), value.clone()))
        })
        .collect::<Result<_, EvaluationError>>()?;

    Ok(EvaluationResult {
        revision_hash,
        outputs,
        trace,
        state_updates,
        control_state_updates,
        rounding: meter.rounding,
        fuel_used: meter.used,
    })
}

fn traced_value<'a>(
    trace: &'a [NodeTrace],
    index: &BTreeMap<&LocalId, usize>,
    source: &OutputRef,
) -> Option<&'a LiteralValue> {
    trace
        .get(*index.get(&source.node)?)?
        .outputs
        .get(&source.port)
}

fn ensure_type(
    value: &LiteralValue,
    expected: &ValueType,
    site: Site<'_>,
    meter: &FuelMeter,
) -> Result<(), EvaluationError> {
    let message = match value.value_type() {
        Ok(actual) if &actual == expected => return Ok(()),
        Ok(actual) => format!("frozen value has type {actual:?}, expected {expected:?}"),
        Err(error) => error.to_string(),
    };
    Err(meter.error(EvaluationErrorCode::RuntimeTypeMismatch, site, message))
}
