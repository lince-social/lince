use super::{Requirements, width};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Network {
    #[serde(deserialize_with = "super::bounded::widths")]
    pub widths: Vec<usize>,
    #[serde(deserialize_with = "super::bounded::matrices")]
    pub weights: Vec<Vec<f64>>,
    #[serde(deserialize_with = "super::bounded::matrices")]
    pub biases: Vec<Vec<f64>>,
}

impl Network {
    pub fn validate(&self, budget: &mut Requirements) -> Result<(usize, usize), String> {
        if !(2..=17).contains(&self.widths.len())
            || self.weights.len() != self.widths.len() - 1
            || self.biases.len() != self.weights.len()
        {
            return Err("expected 1 to 16 dense layers with weights and biases".into());
        }
        let mut widest = 0;
        for (layer, dims) in self.widths.windows(2).enumerate() {
            let (input, output) = (width(dims[0])?, width(dims[1])?);
            let (weights, biases) = (&self.weights[layer], &self.biases[layer]);
            let parameters = input * output + output;
            budget.reserve(parameters, parameters, 0)?;
            if weights.len() != input * output
                || biases.len() != output
                || weights.iter().chain(biases).any(|v| !v.is_finite())
            {
                return Err(format!("invalid dense matrix or bias at layer {layer}"));
            }
            widest = widest.max(output);
        }
        budget.reserve(0, 0, widest * 2 * size_of::<f64>())?;
        Ok((self.widths[0], self.widths[self.widths.len() - 1]))
    }

    pub fn prepare(&self) -> Machine {
        let n = self.widths[1..].iter().copied().max().unwrap_or(0);
        Machine {
            network: Arc::new(self.clone()),
            a: vec![0.; n],
            b: vec![0.; n],
        }
    }
}

#[derive(Clone)]
pub(super) struct Machine {
    network: Arc<Network>,
    a: Vec<f64>,
    b: Vec<f64>,
}

impl Machine {
    pub fn run(&mut self, input: &[f64], output: &mut [f64]) -> Result<(), String> {
        for (layer, (weights, biases)) in self
            .network
            .weights
            .iter()
            .zip(&self.network.biases)
            .enumerate()
        {
            let x = if layer == 0 {
                input
            } else {
                &self.a[..self.network.widths[layer]]
            };
            let hidden = layer + 1 < self.network.weights.len();
            for ((row, &bias), y) in weights.chunks_exact(x.len()).zip(biases).zip(&mut self.b) {
                // Keep the reduction order identical to the training path.
                let sum = bias + row.iter().zip(x).map(|(w, value)| w * value).sum::<f64>();
                if !sum.is_finite() {
                    return Err("dense accumulator overflow".into());
                }
                *y = if hidden { sum.tanh() } else { sum };
            }
            std::mem::swap(&mut self.a, &mut self.b);
        }
        output.copy_from_slice(&self.a[..output.len()]);
        Ok(())
    }
}
