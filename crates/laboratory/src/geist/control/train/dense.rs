//! Flat, row-major training buffers. Inference uses the common model runtime.
//! Normalization is fitted only on the training partition and eliminated from
//! the exported graph by composing it with the first and last affine maps.
use super::{Example, Job, Model, Stream};
use serde::{Deserialize, Serialize};

use super::super::model::MAX_PARAMETERS;

pub(super) struct Layout {
    widths: Vec<usize>,
    layers: Vec<Layer>,
    pub size: usize,
}

struct Layer {
    inputs: usize,
    outputs: usize,
    start: usize,
    bias: usize,
}

impl Layout {
    pub fn new(inputs: usize, outputs: usize, hidden: &[usize]) -> Result<Self, String> {
        let mut widths = vec![inputs];
        widths.extend_from_slice(hidden);
        widths.push(outputs);
        if widths.len() > 17 || widths.iter().any(|d| !(1..=4096).contains(d)) {
            return Err("Training requires 1 to 16 dense layers with widths in 1..=4096".into());
        }
        let mut size = 0;
        let mut layers = Vec::with_capacity(widths.len() - 1);
        for dims in widths.windows(2) {
            // Bounded dimensions above keep these products inside u32.
            let (inputs, outputs) = (dims[0], dims[1]);
            let bias = size + inputs * outputs;
            layers.push(Layer {
                inputs,
                outputs,
                start: size,
                bias,
            });
            size = bias + outputs;
            if size > MAX_PARAMETERS {
                return Err(format!(
                    "Dense training checkpoint exceeds {MAX_PARAMETERS} parameters"
                ));
            }
        }
        Ok(Self {
            widths,
            layers,
            size,
        })
    }

    pub fn admit(&self, steps: u64) -> Result<(), String> {
        if steps.saturating_mul(self.size as u64) > 32_000_000_000 {
            return Err(
                "Too much dense work for one dispatch. Select fewer epochs or a smaller network"
                    .into(),
            );
        }
        Ok(())
    }

    pub fn dimensions(&self) -> (usize, usize) {
        (self.widths[0], self.widths[self.layers.len()])
    }

    pub fn initialize(
        &self,
        initial: Option<&Model>,
        scaling: &Scaling,
        seed: u64,
    ) -> Result<Vec<f64>, String> {
        let mut params = vec![0.; self.size];
        if let Some(model) = initial {
            model.shape()?;
            let (widths, weights, biases) = model.dense_parts().ok_or(
                "Fine-tuning needs dense weights. To imitate another model, record its demonstrations"
            )?;
            if widths != self.widths {
                return Err(
                    "Initial model must have the configured input, hidden and output widths".into(),
                );
            }
            for (i, layer) in self.layers.iter().enumerate() {
                let (matrix, bias) = layer.slices(&mut params);
                matrix.copy_from_slice(&weights[i]);
                bias.copy_from_slice(&biases[i]);
                // Undo output folding first. The order matters for a linear readout.
                if i + 1 == self.layers.len() {
                    for ((row, b), scale) in matrix
                        .chunks_exact_mut(layer.inputs)
                        .zip(bias.iter_mut())
                        .zip(&scaling.output)
                    {
                        *b = (*b - scale.mean) / scale.scale;
                        for w in row {
                            *w /= scale.scale;
                        }
                    }
                }
                if i == 0 {
                    for (row, b) in matrix.chunks_exact_mut(layer.inputs).zip(bias.iter_mut()) {
                        for (w, scale) in row.iter_mut().zip(&scaling.input) {
                            *b += *w * scale.mean;
                            *w *= scale.scale;
                        }
                    }
                }
            }
            if params.iter().any(|v| !v.is_finite()) {
                return Err("Initial model overflowed in training coordinates".into());
            }
        } else {
            let mut stream = Stream(seed);
            for layer in &self.layers {
                let gain = (6.0 / (layer.inputs + layer.outputs) as f64).sqrt();
                for w in &mut params[layer.start..layer.bias] {
                    *w = stream.signed() * gain;
                }
            }
        }
        Ok(params)
    }

    pub fn export(&self, params: &[f64], scaling: &Scaling) -> Result<Model, String> {
        let mut weights = Vec::with_capacity(self.layers.len());
        let mut biases = Vec::with_capacity(self.layers.len());
        for (i, layer) in self.layers.iter().enumerate() {
            let mut matrix = params[layer.start..layer.bias].to_vec();
            let mut bias = params[layer.bias..layer.bias + layer.outputs].to_vec();
            if i == 0 {
                for (row, b) in matrix.chunks_exact_mut(layer.inputs).zip(&mut bias) {
                    for (w, scale) in row.iter_mut().zip(&scaling.input) {
                        *w /= scale.scale;
                        *b -= *w * scale.mean;
                    }
                }
            }
            if i + 1 == self.layers.len() {
                for ((row, b), scale) in matrix
                    .chunks_exact_mut(layer.inputs)
                    .zip(&mut bias)
                    .zip(&scaling.output)
                {
                    *b = *b * scale.scale + scale.mean;
                    for w in row {
                        *w *= scale.scale;
                    }
                }
            }
            weights.push(matrix);
            biases.push(bias);
        }
        Model::dense(self.widths.clone(), weights, biases)
    }
}

impl Layer {
    fn slices<'a>(&self, params: &'a mut [f64]) -> (&'a mut [f64], &'a mut [f64]) {
        params[self.start..self.bias + self.outputs].split_at_mut(self.bias - self.start)
    }
}

pub(super) struct Scaling {
    pub input: Vec<Column>,
    pub output: Vec<Column>,
}

#[derive(Clone, Copy)]
pub(super) struct Column {
    mean: f64,
    pub scale: f64,
}

impl Scaling {
    pub fn identity(inputs: usize, outputs: usize) -> Self {
        let unit = Column {
            mean: 0.,
            scale: 1.,
        };
        Self {
            input: vec![unit; inputs],
            output: vec![unit; outputs],
        }
    }

    pub fn measure(cols: &mut [Column], values: &[f64], count: f64) {
        for (col, &x) in cols.iter_mut().zip(values) {
            let delta = x - col.mean;
            col.mean += delta / count;
            // Until finish(), scale stores the running sum of squares.
            let prior = if count == 1. { 0. } else { col.scale };
            col.scale = prior + delta * (x - col.mean);
        }
    }

    pub fn finish(cols: &mut [Column], count: f64) -> Result<(), String> {
        for col in cols {
            let std = (col.scale / count).sqrt();
            if !std.is_finite() || !col.mean.is_finite() {
                return Err("Training values overflowed during normalization".into());
            }
            col.scale = if std > 1e-12 { std } else { 1. };
        }
        Ok(())
    }
}

impl Column {
    fn normalize(&self, value: f64) -> f64 {
        (value - self.mean) / self.scale
    }
}

/// Caller-allocated workspace, reused for every training row and batch.
pub(super) struct Buffers {
    values: Vec<Vec<f64>>,
    delta: Vec<f64>,
    previous: Vec<f64>,
    pub gradient: Vec<f64>,
}

impl Buffers {
    pub fn new(layout: &Layout) -> Self {
        let width = layout.widths.iter().copied().max().unwrap_or_default();
        Self {
            values: layout.widths.iter().map(|&n| vec![0.; n]).collect(),
            delta: vec![0.; width],
            previous: vec![0.; width],
            gradient: vec![0.; layout.size],
        }
    }

    pub fn accumulate(
        &mut self,
        job: &Job<'_>,
        params: &[f64],
        row: &Example,
        mask: Option<&[bool]>,
    ) -> Result<(), String> {
        for ((dst, &x), scale) in self.values[0]
            .iter_mut()
            .zip(&row.input)
            .zip(&job.scaling.input)
        {
            *dst = scale.normalize(x);
        }
        self.backpropagate(&job.layout, params, |output, gradient| {
            match job.config.loss {
                super::Loss::Mse => {
                    let factor = 2. / output.len() as f64;
                    for (((d, &prediction), &target), scale) in gradient
                        .iter_mut()
                        .zip(output)
                        .zip(&row.target)
                        .zip(&job.scaling.output)
                    {
                        *d = factor * (prediction - scale.normalize(target));
                    }
                }
                super::Loss::CrossEntropy => {
                    cross_entropy(output, &row.target, mask, gradient)?;
                }
            }
            Ok(())
        })
    }

    /// Apply a custom derivative in output coordinates. The actor and
    /// critic share these kernels with supervised fitting.
    pub fn accumulate_with(
        &mut self,
        layout: &Layout,
        params: &[f64],
        input: &[f64],
        derivative: impl FnOnce(&[f64], &mut [f64]) -> Result<(), String>,
    ) -> Result<(), String> {
        self.values[0].copy_from_slice(input);
        self.backpropagate(layout, params, derivative)
    }

    fn backpropagate(
        &mut self,
        layout: &Layout,
        params: &[f64],
        derivative: impl FnOnce(&[f64], &mut [f64]) -> Result<(), String>,
    ) -> Result<(), String> {
        let depth = layout.layers.len();
        for (i, layer) in layout.layers.iter().enumerate() {
            let (before, after) = self.values.split_at_mut(i + 1);
            let input = &before[i];
            let matrix = &params[layer.start..layer.bias];
            for (j, (dst, weights)) in after[0]
                .iter_mut()
                .zip(matrix.chunks_exact(layer.inputs))
                .enumerate()
            {
                let z = params[layer.bias + j]
                    + weights.iter().zip(input).map(|(w, v)| w * v).sum::<f64>();
                if !z.is_finite() {
                    return Err("Non-finite activation while fitting policy".into());
                }
                *dst = if i + 1 == depth { z } else { z.tanh() };
            }
        }
        let output = &self.values[depth];
        let gradient = &mut self.delta[..output.len()];
        derivative(output, gradient)?;
        for (i, layer) in layout.layers.iter().enumerate().rev() {
            let (matrix, bias) = layer.slices(&mut self.gradient);
            let previous = &mut self.previous[..layer.inputs];
            previous.fill(0.);
            for (j, (row_grad, b)) in matrix.chunks_exact_mut(layer.inputs).zip(bias).enumerate() {
                let d = self.delta[j];
                *b += d;
                let start = layer.start + j * layer.inputs;
                for (k, (g, &value)) in row_grad.iter_mut().zip(&self.values[i]).enumerate() {
                    *g += d * value;
                    if i > 0 {
                        previous[k] += d * params[start + k];
                    }
                }
            }
            if i > 0 {
                for (d, h) in previous.iter_mut().zip(&self.values[i]) {
                    *d *= 1. - h * h;
                }
                std::mem::swap(&mut self.delta, &mut self.previous);
            }
        }
        Ok(())
    }
}

pub(in crate::geist::control) fn winner(values: &[f64], mask: Option<&[bool]>) -> usize {
    let mut best = None;
    for (i, &v) in values.iter().enumerate() {
        if mask.is_none_or(|m| m[i]) && best.is_none_or(|b| v > values[b]) {
            best = Some(i);
        }
    }
    best.unwrap_or_default()
}

/// Exclude masked classes *before* selecting the maximum. Computing the
/// log-probability from shifted logits keeps extreme mistakes measurable
/// even when the corresponding probability underflows to zero.
pub(super) fn softmax(
    logits: &[f64],
    mask: Option<&[bool]>,
    delta: &mut [f64],
) -> Result<(usize, f64), String> {
    let prediction = winner(logits, mask);
    let max = logits[prediction];
    let mut sum = 0.;
    for (i, (d, logit)) in delta.iter_mut().zip(logits).enumerate() {
        *d = if mask.is_none_or(|m| m[i]) {
            (logit - max).exp()
        } else {
            0.
        };
        sum += *d;
    }
    if !sum.is_finite() || sum <= 0. {
        return Err("Invalid masked class distribution".into());
    }
    for d in delta {
        *d /= sum;
    }
    Ok((prediction, sum.ln()))
}

pub(super) fn cross_entropy(
    logits: &[f64],
    target: &[f64],
    mask: Option<&[bool]>,
    delta: &mut [f64],
) -> Result<(f64, bool), String> {
    let (prediction, ln_sum) = softmax(logits, mask, delta)?;
    let max = logits[prediction];
    let mut loss = 0.;
    for ((d, &x), &y) in delta.iter_mut().zip(logits).zip(target) {
        if y > 0. {
            loss += y * (ln_sum - (x - max));
        }
        *d -= y;
    }
    if !loss.is_finite() {
        return Err("Invalid masked class distribution".into());
    }
    Ok((loss, prediction == winner(target, mask)))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Adam {
    first: Vec<f64>,
    second: Vec<f64>,
    updates: u64,
}

impl Adam {
    pub fn new(params: usize) -> Self {
        Self {
            first: vec![0.; params],
            second: vec![0.; params],
            updates: 0,
        }
    }

    pub fn valid(&self, size: usize, updates: u64) -> bool {
        self.updates == updates
            && self.first.len() == size
            && self.second.len() == size
            && self.first.iter().all(|x| x.is_finite())
            && self.second.iter().all(|x| x.is_finite() && *x >= 0.)
    }

    pub fn apply(
        &mut self,
        params: &mut [f64],
        gradient: &[f64],
        count: usize,
        rate: f64,
    ) -> Result<(), String> {
        self.updates += 1;
        let m = 1. / (1. - 0.9_f64.powf(self.updates as f64));
        let v = 1. / (1. - 0.999_f64.powf(self.updates as f64));
        let norm = gradient.iter().map(|g| g * g).sum::<f64>().sqrt();
        if !norm.is_finite() {
            return Err("Non-finite gradient norm".into());
        }
        // Clip the L2 norm of the mean batch gradient at five.
        let denom = (count as f64).max(norm / 5.);
        for (i, (param, &g)) in params.iter_mut().zip(gradient).enumerate() {
            let g = g / denom;
            self.first[i] = 0.9 * self.first[i] + 0.1 * g;
            self.second[i] = 0.999 * self.second[i] + 0.001 * g * g;
            *param -= rate * (m * self.first[i]) / ((v * self.second[i]).sqrt() + 1e-8);
            if !param.is_finite() {
                return Err("Non-finite Adam update".into());
            }
        }
        Ok(())
    }
}
