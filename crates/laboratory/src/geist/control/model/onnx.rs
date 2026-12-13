//! Static, embedded f32 ONNX inference. Flatten tensor ports in graph order
//! and row-major element order. The host owns preprocessing and decoding.
//! Operators are admitted before tract sees an independently re-encoded model.
//! A prepared plan uses only immutable weights and one private f32 arena.

use super::{Example, Model, Requirements, width};
use prost::Message;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tract_onnx::pb::ModelProto;
use tract_onnx::prelude::*;

mod admit;
mod graph;
mod ops;
mod spatial;

pub(super) const MAX_ONNX: usize = 5 << 20;
const MAX_NODES: usize = 256;
pub(super) const MAX_EXAMPLES: usize = 16;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TensorInfo {
    pub name: String,
    pub shape: Vec<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OnnxInfo {
    pub inputs: Vec<TensorInfo>,
    pub outputs: Vec<TensorInfo>,
    pub operators: Vec<String>,
    pub model_version: i64,
    pub opset: i64,
    pub requirements: Requirements,
}

impl OnnxInfo {
    pub fn shape(&self) -> (usize, usize) {
        fn total(ports: &[TensorInfo]) -> usize {
            ports
                .iter()
                .map(|p| p.shape.iter().copied().fold(1usize, usize::saturating_mul))
                .fold(0usize, usize::saturating_add)
        }
        (total(&self.inputs), total(&self.outputs))
    }
}

impl Model {
    /// Parse tensor names, shapes, resource limits and operator support.
    /// No optimizer or executable model is started during inspection.
    pub fn inspect_onnx(bytes: &[u8]) -> Result<OnnxInfo, String> {
        let model = admit::decode(bytes)?;
        let mut info = graph::lower(&model)?.info;
        let outputs = info.shape().1;
        info.requirements
            .reserve(0, outputs, outputs * size_of::<f64>())?;
        Ok(info)
    }
}

#[derive(Clone)]
pub(super) struct Machine {
    plan: Arc<graph::Plan>,
    arena: Vec<f32>,
}

impl Machine {
    fn new(
        model: &ModelProto,
        inputs: usize,
        outputs: usize,
        budget: &mut Requirements,
    ) -> Result<Self, String> {
        let plan = graph::lower(model)?;
        let actual = plan.info.shape();
        if actual != (inputs, outputs) {
            return Err(format!(
                "expected ONNX {inputs} → {outputs}, got {} → {}",
                actual.0, actual.1
            ));
        }
        let r = plan.info.requirements;
        budget.reserve(r.parameters, r.work, r.scratch_bytes)?;
        Ok(Self {
            arena: vec![0.; plan.cells],
            plan: Arc::new(plan),
        })
    }

    pub fn run(&mut self, x: &[f64], y: &mut [f64]) -> Result<(), String> {
        for (dest, &src) in self.arena.iter_mut().zip(x) {
            *dest = src as f32;
            if !dest.is_finite() {
                return Err("observation is out of f32 range".into());
            }
        }
        for node in &self.plan.nodes {
            node.run(&mut self.arena)?;
        }
        let mut pos = 0;
        for port in &self.plan.outputs {
            for &value in port.read(&self.arena) {
                y[pos] = f64::from(value);
                pos += 1;
            }
        }
        Ok(())
    }

    fn golden(&mut self, examples: &[Example]) -> Result<(), String> {
        let (inputs, outputs) = self.plan.info.shape();
        check_examples(examples, inputs, outputs)?;
        let mut actual = vec![0.; outputs];
        for sample in examples {
            self.run(&sample.input, &mut actual)?;
            compare(&sample.output, &actual)?;
        }
        Ok(())
    }
}

fn check_examples(examples: &[Example], inputs: usize, outputs: usize) -> Result<(), String> {
    if !(1..=MAX_EXAMPLES).contains(&examples.len())
        || examples.iter().any(|v| {
            v.input.len() != inputs
                || v.output.len() != outputs
                || v.input
                    .iter()
                    .chain(&v.output)
                    .any(|&x| !(x as f32).is_finite())
        })
    {
        return Err("expected 1 to 16 finite ONNX examples matching both port widths".into());
    }
    Ok(())
}

fn compare(expected: &[f64], actual: &[f64]) -> Result<(), String> {
    if expected.len() != actual.len()
        || expected.iter().zip(actual).any(|(&a, &b)| {
            !a.is_finite() || !b.is_finite() || (a - b).abs() > 1e-6 * a.abs().max(1.)
        })
    {
        return Err("ONNX output disagrees with its golden example".into());
    }
    Ok(())
}

pub(super) fn prepare(
    payload: &[u8],
    inputs: usize,
    outputs: usize,
    examples: &[Example],
    budget: &mut Requirements,
) -> Result<Machine, String> {
    let model = admit::decode(payload)?;
    let mut vm = Machine::new(&model, inputs, outputs, budget)?;
    vm.golden(examples)?;
    Ok(vm)
}

/// The three independent probes include both signs and expose swapped
/// coordinates. A training-domain-specific artifact can supply its own.
fn probes(inputs: usize, outputs: usize) -> Vec<Example> {
    (0..3)
        .map(|probe| {
            let mut input = vec![0.; inputs];
            if probe == 2 {
                for (i, v) in input.iter_mut().enumerate() {
                    *v = ((i * 13 + 7) % 31) as f64 / 16. - 1.;
                }
            } else {
                input[probe % inputs] = if inputs == 1 && probe == 1 { -1. } else { 1. };
            }
            Example {
                input,
                output: vec![0.; outputs],
            }
        })
        .collect()
}

pub(super) fn verify(
    payload: &[u8],
    inputs: usize,
    outputs: usize,
    expected: Option<&[Example]>,
) -> Result<Vec<Example>, String> {
    if let Some(samples) = expected {
        check_examples(samples, inputs, outputs)?;
    }
    let model = admit::decode(payload)?;
    let mut requirements = Requirements::default();
    requirements.reserve(0, outputs, outputs * size_of::<f64>())?;
    let mut vm = Machine::new(&model, inputs, outputs, &mut requirements)?;
    let info = &vm.plan.info;
    let mut reader = std::io::Cursor::new(model.encode_to_vec());
    let checked = tract_onnx::onnx()
        .model_for_read(&mut reader)
        .and_then(InferenceModelExt::into_optimized)
        .and_then(IntoRunnable::into_runnable)
        .map_err(|e| format!("ONNX preparation failed: {e}"))?;
    let mut examples = expected.map_or_else(|| probes(inputs, outputs), <[Example]>::to_vec);
    for sample in &mut examples {
        let row: Vec<f32> = sample.input.iter().map(|&v| v as f32).collect();
        let mut start = 0;
        let mut tensors = tvec!();
        for port in &info.inputs {
            let end = start + port.shape.iter().product::<usize>();
            let tensor =
                Tensor::from_shape(&port.shape, &row[start..end]).map_err(|e| e.to_string())?;
            tensors.push(tensor.into());
            start = end;
        }
        let result = checked
            .run(tensors)
            .map_err(|e| format!("ONNX inference failed: {e}"))?;
        if result.len() != info.outputs.len() {
            return Err("ONNX runtime returned an unexpected tensor count".into());
        }
        let mut actual = Vec::with_capacity(outputs);
        for (value, port) in result.iter().zip(&info.outputs) {
            let tensor = value.try_as_plain_ram().map_err(|e| e.to_string())?;
            if tensor.shape() != port.shape.as_slice() {
                return Err(format!("ONNX runtime shape mismatch for {}", port.name));
            }
            let row = tensor.as_slice::<f32>().map_err(|e| e.to_string())?;
            actual.extend(row.iter().copied().map(f64::from));
        }
        if expected.is_some() {
            compare(&sample.output, &actual)?;
        } else {
            sample.output = actual;
        }
    }
    vm.golden(&examples)?;
    Ok(examples)
}
