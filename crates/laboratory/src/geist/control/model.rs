//! Inert numerical policies. The feature binding supplies the *meaning* of each
//! channel, timing, authority and refusal handling. A policy can only turn a
//! finite observation into a proposal. It cannot apply or schedule an action.
//!
//! Import and prepare off the frame loop. Clone a prepared plan to share its
//! immutable weights; each instance owns all of its working memory. Inference
//! does no successful-path allocation. Roll back after a rejected proposal.

use super::super::{Digest, encode, fingerprint};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

mod bounded;
mod dense;
mod legacy;
mod onnx;
mod rule;

#[cfg(test)]
mod tests;

pub const MAX_WIDTH: usize = 4096;
pub const MAX_PARAMETERS: usize = 1 << 20;
pub const MAX_PACKAGE_BYTES: usize = 32 << 20;
const MAX_DEPTH: usize = 4;
const MAX_COMPONENTS: usize = 64;
const MAX_REGISTERS: usize = 4096;
const MAX_WORK: usize = 4 << 20;
const MAX_SCRATCH: usize = 8 << 20;

/// Golden samples are independent, each starting from reset state. Values are
/// in model coordinates, before decoding or action limits.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Example {
    #[serde(deserialize_with = "bounded::channels")]
    pub input: Vec<f64>,
    #[serde(deserialize_with = "bounded::channels")]
    pub output: Vec<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    version: u16,
    body: Body,
    /// Sparse output wiring. Omission preserves the bytes of existing packages.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "bounded::indices"
    )]
    retained_inputs: Vec<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
enum Body {
    Rule {
        inputs: usize,
        outputs: usize,
        text: String,
    },
    Dense(dense::Network),
    Onnx {
        inputs: usize,
        outputs: usize,
        #[serde(deserialize_with = "bounded::onnx")]
        payload: Vec<u8>,
        #[serde(deserialize_with = "bounded::examples")]
        examples: Vec<Example>,
    },
    Legacy(#[serde(deserialize_with = "bounded::legacy")] Vec<u8>),
    Chain(#[serde(deserialize_with = "bounded::children")] Vec<Model>),
    Parallel(#[serde(deserialize_with = "bounded::children")] Vec<Model>),
    Select {
        condition: Box<Model>,
        yes: Box<Model>,
        no: Box<Model>,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<T> {
    version: u16,
    digest: Digest,
    payload_bytes: u64,
    model: T,
}

/// Aggregate bounds count both arms of a selection and repeated uses of the
/// same weights. Work counts scalar kernels, with a multiply-accumulate
/// counted as one step. Scheduling still needs a measured deadline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Requirements {
    pub components: usize,
    pub parameters: usize,
    pub work: usize,
    pub scratch_bytes: usize,
    pub registers: usize,
    pub period_ns: Option<u64>,
}

fn charge(used: &mut usize, amount: usize, limit: usize, name: &str) -> Result<(), String> {
    *used = used
        .checked_add(amount)
        .filter(|&n| n <= limit)
        .ok_or_else(|| format!("policy exceeds {name} limit ({limit})"))?;
    Ok(())
}

impl Requirements {
    fn reserve(&mut self, parameters: usize, work: usize, scratch: usize) -> Result<(), String> {
        charge(
            &mut self.parameters,
            parameters,
            MAX_PARAMETERS,
            "parameter",
        )?;
        charge(&mut self.work, work, MAX_WORK, "work")?;
        charge(
            &mut self.scratch_bytes,
            scratch,
            MAX_SCRATCH,
            "scratch byte",
        )
    }
}

fn width(n: usize) -> Result<usize, String> {
    if !(1..=MAX_WIDTH).contains(&n) {
        return Err(format!("policy width {n} is outside 1..={MAX_WIDTH}"));
    }
    Ok(n)
}

pub(super) type DenseParts<'a> = (&'a [usize], &'a [Vec<f64>], &'a [Vec<f64>]);

impl Model {
    fn new(body: Body) -> Result<Self, String> {
        let model = Self {
            version: 1,
            body,
            retained_inputs: Vec::new(),
        };
        model.shape()?;
        Ok(model)
    }

    /// Zero-based output coordinates wired to the corresponding current input.
    pub fn retained_inputs(&self) -> &[usize] {
        &self.retained_inputs
    }

    pub fn runtime_family(&self) -> &'static str {
        match &self.body {
            Body::Rule { .. } => "rule",
            Body::Dense(_) => "dense",
            Body::Onnx { .. } => "onnx",
            Body::Legacy(_) => "legacy",
            Body::Chain(_) => "chain",
            Body::Parallel(_) => "parallel",
            Body::Select { .. } => "select",
        }
    }

    /// Metadata only for a worker-verified artifact. Do not instantiate ONNX
    /// or open a legacy package just to display the library.
    pub fn declared_shape(&self) -> Option<(usize, usize)> {
        match &self.body {
            Body::Rule {
                inputs, outputs, ..
            }
            | Body::Onnx {
                inputs, outputs, ..
            } => Some((*inputs, *outputs)),
            Body::Dense(network) => Some((*network.widths.first()?, *network.widths.last()?)),
            Body::Chain(models) => Some((
                models.first()?.declared_shape()?.0,
                models.last()?.declared_shape()?.1,
            )),
            Body::Parallel(models) => Some((
                models.first()?.declared_shape()?.0,
                models
                    .iter()
                    .try_fold(0usize, |out, m| out.checked_add(m.declared_shape()?.1))?,
            )),
            Body::Select { yes, .. } => yes.declared_shape(),
            Body::Legacy(_) => None,
        }
    }

    /// Inputs x0, x1, ... and initially zero registers m0..m255 are numerical.
    /// Assignments run in order before the comma-separated result expressions.
    /// Comparisons and short-circuit Boolean operators feed if(condition,a,b).
    /// A Boolean result is exported as 1 or 0. See [RULE_HELP] for examples.
    pub fn rule(text: &str, inputs: usize, outputs: usize) -> Result<Self, String> {
        rule::validate_length(text)?;
        Self::new(Body::Rule {
            text: text.to_owned(),
            inputs,
            outputs,
        })
    }

    pub fn rule_text(&self) -> Option<&str> {
        match &self.body {
            Body::Rule { text, .. } if self.retained_inputs.is_empty() => Some(text),
            _ => None,
        }
    }

    /// `weights[layer][output * input_width + input]`. Hidden layers use tanh.
    /// The output layer is affine so the binding can choose its decoder.
    pub fn dense(
        widths: Vec<usize>,
        weights: Vec<Vec<f64>>,
        biases: Vec<Vec<f64>>,
    ) -> Result<Self, String> {
        Self::new(Body::Dense(dense::Network {
            widths,
            weights,
            biases,
        }))
    }

    pub(super) fn dense_parts(&self) -> Option<DenseParts<'_>> {
        if !self.retained_inputs.is_empty() {
            return None;
        }
        match &self.body {
            Body::Dense(n) if (2..=17).contains(&n.widths.len()) => {
                Some((&n.widths, &n.weights, &n.biases))
            }
            _ => None,
        }
    }

    /// For a raw import, run tract in the confined Laboratory worker and save
    /// independent reference outputs. Use onnx_checked for known valid inputs
    /// when the model's domain excludes a default probe.
    pub fn onnx(bytes: Vec<u8>, inputs: usize, outputs: usize) -> Result<Self, String> {
        Self::import(bytes, inputs, outputs, None)
    }

    pub fn onnx_checked(
        bytes: Vec<u8>,
        inputs: usize,
        outputs: usize,
        examples: Vec<Example>,
    ) -> Result<Self, String> {
        if examples.is_empty() {
            return Err("provide at least one independent ONNX example".into());
        }
        Self::import(bytes, inputs, outputs, Some(examples))
    }

    fn import(
        payload: Vec<u8>,
        inputs: usize,
        outputs: usize,
        examples: Option<Vec<Example>>,
    ) -> Result<Self, String> {
        let examples = onnx::verify(
            &payload,
            width(inputs)?,
            width(outputs)?,
            examples.as_deref(),
        )?;
        Ok(Self {
            version: 1,
            retained_inputs: Vec::new(),
            body: Body::Onnx {
                inputs,
                outputs,
                payload,
                examples,
            },
        })
    }

    /// Repeat the independent runtime check on all ONNX leaves, only in a
    /// worker. This also validates the enclosing composition before any work
    /// is handed to the runtime. Reopening a candidate never starts tract.
    pub fn verify_import(&self) -> Result<(), String> {
        self.shape()?;
        self.visit_imports()
    }

    pub(super) fn has_imports(&self) -> bool {
        match &self.body {
            Body::Onnx { .. } | Body::Legacy(_) => true,
            Body::Chain(models) | Body::Parallel(models) => models.iter().any(Self::has_imports),
            Body::Select { condition, yes, no } => {
                condition.has_imports() || yes.has_imports() || no.has_imports()
            }
            Body::Dense(_) | Body::Rule { .. } => false,
        }
    }

    fn visit_imports(&self) -> Result<(), String> {
        match &self.body {
            Body::Onnx {
                inputs,
                outputs,
                payload,
                examples,
            } => {
                onnx::verify(payload, *inputs, *outputs, Some(examples))?;
            }
            Body::Chain(models) | Body::Parallel(models) => {
                for m in models {
                    m.visit_imports()?;
                }
            }
            Body::Select { condition, yes, no } => {
                condition.visit_imports()?;
                yes.visit_imports()?;
                no.visit_imports()?;
            }
            Body::Legacy(bytes) => crate::geist::learning::package::verify_import(bytes)?,
            Body::Rule { .. } | Body::Dense(_) => {}
        }
        Ok(())
    }

    /// Import in the worker. Existing Geist packages keep their preprocessing, masks,
    /// golden checks and timing. Wind reads angle, rate and (if required) wind
    /// torque, emitting torque. Swing reads angle and rate, then target angle
    /// when required, then elapsed seconds and availability (0 or 1) when
    /// required. It emits torque and an apply flag. All channels use SI.
    pub fn legacy(bytes: Vec<u8>) -> Result<Self, String> {
        let model = Self::new(Body::Legacy(bytes))?;
        model.visit_imports()?;
        Ok(model)
    }

    pub(super) fn prepend_projection(projection: Self, encoder: Self) -> Result<Self, String> {
        encoder.check_version()?;
        // A retained channel belongs to the encoder's input coordinates.
        // Flattening would replace them with the projection's inputs.
        if encoder.retained_inputs.is_empty()
            && let Body::Chain(mut layers) = encoder.body
        {
            layers.insert(0, projection);
            Self::chain(layers)
        } else {
            Self::chain(vec![projection, encoder])
        }
    }

    /// Each output row becomes the next model's entire input row.
    pub fn chain(models: Vec<Self>) -> Result<Self, String> {
        Self::new(Body::Chain(models))
    }

    /// All children see the same input. Concatenate outputs in caller order.
    /// For example, follow this with a rule to arbitrate among several models.
    pub fn parallel(models: Vec<Self>) -> Result<Self, String> {
        Self::new(Body::Parallel(models))
    }

    /// A positive selector runs only the yes branch. Inactive branch memory
    /// stays frozen and no failure silently selects an alternative policy.
    pub fn select(condition: Self, yes: Self, no: Self) -> Result<Self, String> {
        Self::new(Body::Select {
            condition: Box::new(condition),
            yes: Box::new(yes),
            no: Box::new(no),
        })
    }

    pub fn shape(&self) -> Result<(usize, usize), String> {
        if self.retained_inputs.is_empty()
            && let Body::Dense(n) = &self.body
        {
            self.check_version()?;
            return n.validate(&mut Requirements::default());
        }
        Ok(self.prepare()?.shape())
    }

    pub fn period_ns(&self) -> Result<Option<u64>, String> {
        self.check_version()?;
        match &self.body {
            Body::Rule { .. } | Body::Dense(_) | Body::Onnx { .. }
                if self.retained_inputs.is_empty() =>
            {
                Ok(None)
            }
            _ => Ok(self.prepare()?.requirements().period_ns),
        }
    }

    /// The digest detects damage, it does not authenticate the author or
    /// confer any permission. Only portable data is included.
    pub fn bytes(&self) -> Result<Vec<u8>, String> {
        self.shape()?;
        let (digest, payload_bytes) = fingerprint(self, MAX_PACKAGE_BYTES as u64)?;
        let bytes = encode(&Envelope {
            version: 1,
            digest,
            payload_bytes,
            model: self,
        })?;
        if bytes.len() > MAX_PACKAGE_BYTES {
            return Err("policy envelope too large".into());
        }
        Ok(bytes)
    }

    pub fn open(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_PACKAGE_BYTES {
            return Err("policy envelope too large".into());
        }
        let envelope: Envelope<Self> = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if envelope.version != 1
            || fingerprint(&envelope.model, MAX_PACKAGE_BYTES as u64)?
                != (envelope.digest, envelope.payload_bytes)
        {
            return Err("unsupported, incomplete or damaged policy".into());
        }
        envelope.model.shape()?;
        Ok(envelope.model)
    }

    fn check_version(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err("unsupported policy version".into());
        }
        Ok(())
    }

    /// Copy fixed coordinates from this step's input without growing the
    /// executable graph or concatenating an extra row on every decision.
    pub(super) fn with_retained_inputs(mut self, columns: &[usize]) -> Result<Self, String> {
        if columns.len() > MAX_WIDTH
            || (!self.retained_inputs.is_empty() && self.retained_inputs != columns)
        {
            return Err("incompatible retained policy inputs".into());
        }
        self.retained_inputs = columns.to_vec();
        self.shape()?;
        Ok(self)
    }

    pub fn prepare(&self) -> Result<Prepared, String> {
        let mut requirements = Requirements::default();
        let root = self.compile(1, &mut requirements)?;
        let state = vec![0.; requirements.registers];
        Ok(Prepared {
            root,
            requirements,
            previous: state.clone(),
            state,
        })
    }

    fn compile(&self, depth: usize, budget: &mut Requirements) -> Result<Plan, String> {
        self.check_version()?;
        if depth > MAX_DEPTH {
            return Err("policy nesting exceeds four levels".into());
        }
        charge(&mut budget.components, 1, MAX_COMPONENTS, "component")?;
        let (inputs, outputs, engine) = match &self.body {
            Body::Rule {
                inputs,
                outputs,
                text,
            } => (
                *inputs,
                *outputs,
                Engine::Rule(rule::compile(
                    text,
                    width(*inputs)?,
                    width(*outputs)?,
                    budget,
                )?),
            ),
            Body::Dense(n) => {
                let (i, o) = n.validate(budget)?;
                (i, o, Engine::Dense(n.prepare()))
            }
            Body::Onnx {
                inputs,
                outputs,
                payload,
                examples,
            } => (
                *inputs,
                *outputs,
                Engine::Onnx(onnx::prepare(
                    payload,
                    width(*inputs)?,
                    width(*outputs)?,
                    examples,
                    budget,
                )?),
            ),
            Body::Legacy(bytes) => {
                let (i, o, policy) = legacy::prepare(bytes, budget)?;
                (i, o, Engine::Legacy(Arc::new(policy)))
            }
            Body::Chain(models) | Body::Parallel(models) => {
                if !(2..=MAX_COMPONENTS).contains(&models.len()) {
                    return Err("a composition needs 2 to 64 components".into());
                }
                let parallel = matches!(&self.body, Body::Parallel(_));
                let mut plans = Vec::with_capacity(models.len());
                let mut inputs = 0;
                let mut outputs = 0;
                for model in models {
                    let plan = model.compile(depth + 1, budget)?;
                    if plans.is_empty() {
                        inputs = plan.inputs;
                    } else if plan.inputs != if parallel { inputs } else { outputs } {
                        return Err("incompatible shapes in composition".into());
                    }
                    outputs = width(if parallel {
                        outputs + plan.output.len()
                    } else {
                        plan.output.len()
                    })?;
                    plans.push(plan);
                }
                (
                    inputs,
                    outputs,
                    if parallel {
                        Engine::Parallel(plans)
                    } else {
                        Engine::Chain(plans)
                    },
                )
            }
            Body::Select { condition, yes, no } => {
                let c = condition.compile(depth + 1, budget)?;
                let y = yes.compile(depth + 1, budget)?;
                let n = no.compile(depth + 1, budget)?;
                if c.output.len() != 1
                    || c.inputs != y.inputs
                    || y.inputs != n.inputs
                    || y.output.len() != n.output.len()
                {
                    return Err("selector needs one score and matching branch shapes".into());
                }
                (
                    c.inputs,
                    y.output.len(),
                    Engine::Select(Box::new([c, y, n])),
                )
            }
        };
        budget.reserve(0, outputs, outputs * size_of::<f64>())?;
        let retained = &self.retained_inputs;
        if retained.windows(2).any(|pair| pair[0] >= pair[1])
            || retained.last().is_some_and(|&i| i >= inputs.min(outputs))
        {
            return Err("invalid retained input columns".into());
        }
        budget.reserve(0, retained.len(), retained.len() * size_of::<usize>())?;
        Ok(Plan {
            inputs,
            output: vec![0.; outputs],
            retained_inputs: retained.clone().into_boxed_slice(),
            engine,
        })
    }
}

pub use onnx::{OnnxInfo, TensorInfo};
pub use rule::RULE_HELP;

#[derive(Clone)]
enum Engine {
    Rule(rule::Machine),
    Dense(dense::Machine),
    Onnx(onnx::Machine),
    Legacy(Arc<legacy::Policy>),
    Chain(Vec<Plan>),
    Parallel(Vec<Plan>),
    Select(Box<[Plan; 3]>),
}

#[derive(Clone)]
struct Plan {
    inputs: usize,
    output: Vec<f64>,
    retained_inputs: Box<[usize]>,
    engine: Engine,
}

impl Plan {
    fn run(&mut self, input: &[f64], state: &mut [f64]) -> Result<(), String> {
        let output = &mut self.output;
        match &mut self.engine {
            Engine::Rule(vm) => vm.run(input, output, state)?,
            Engine::Dense(vm) => vm.run(input, output)?,
            Engine::Onnx(vm) => vm.run(input, output)?,
            Engine::Legacy(vm) => vm.run(input, output)?,
            Engine::Chain(plans) => {
                let mut row = input;
                for plan in plans {
                    plan.run(row, state)?;
                    row = &plan.output;
                }
                output.copy_from_slice(row);
            }
            Engine::Parallel(plans) => {
                let mut start = 0;
                for plan in plans {
                    plan.run(input, state)?;
                    let end = start + plan.output.len();
                    output[start..end].copy_from_slice(&plan.output);
                    start = end;
                }
            }
            Engine::Select(plans) => {
                let [condition, yes, no] = plans.as_mut();
                condition.run(input, state)?;
                let branch = if condition.output[0] > 0. { yes } else { no };
                branch.run(input, state)?;
                output.copy_from_slice(&branch.output);
            }
        }
        if output.iter().any(|v| !v.is_finite()) {
            return Err("non-finite policy output".into());
        }
        for &i in &self.retained_inputs {
            output[i] = input[i];
        }
        Ok(())
    }
}

/// No model, provider or recurrent memory crosses a worker boundary through
/// this type. Use Model for transport and prepare in the receiving process.
#[derive(Clone)]
pub struct Prepared {
    root: Plan,
    requirements: Requirements,
    state: Vec<f64>,
    previous: Vec<f64>,
}

impl Prepared {
    pub fn shape(&self) -> (usize, usize) {
        (self.root.inputs, self.root.output.len())
    }

    pub fn requirements(&self) -> Requirements {
        self.requirements
    }

    /// A fresh independent controller sharing the immutable compiled program.
    pub fn fork(&self) -> Self {
        let mut fresh = self.clone();
        fresh.reset();
        fresh
    }

    pub fn reset(&mut self) {
        self.state.fill(0.);
        self.previous.fill(0.);
    }

    pub fn state(&self) -> &[f64] {
        &self.state
    }

    /// Restore only a checkpoint for this exact policy revision. The caller
    /// is responsible for matching the policy digest before restoring.
    pub fn restore(&mut self, state: &[f64]) -> Result<(), String> {
        if state.len() != self.state.len() || state.iter().any(|v| !v.is_finite()) {
            return Err("invalid policy memory".into());
        }
        self.state.copy_from_slice(state);
        self.previous.copy_from_slice(state);
        Ok(())
    }

    /// Reject the latest proposal, including updates by earlier children in
    /// a composition. This is idempotent until the next inference.
    pub fn rollback(&mut self) {
        self.state.copy_from_slice(&self.previous);
    }

    /// Each call begins a new transaction. Failed evaluation never changes
    /// the supplied output or commits a partial state update.
    pub fn infer(&mut self, input: &[f64], output: &mut [f64]) -> Result<(), String> {
        self.previous.copy_from_slice(&self.state);
        if (input.len(), output.len()) != self.shape() || input.iter().any(|v| !v.is_finite()) {
            return Err("invalid observation or output width".into());
        }
        if let Err(error) = self.root.run(input, &mut self.state) {
            self.rollback();
            return Err(error);
        }
        output.copy_from_slice(&self.root.output);
        Ok(())
    }
}
