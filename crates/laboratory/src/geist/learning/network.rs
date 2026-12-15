//! CPU policy. The exported parameter buffer is independent of Adam, the
//! rollout critic and any per-binding memory. Matrices are row major.
use super::Random;
use super::swing::{Observation, Pulse, decode};
use crate::geist::runtime::{Decision, Policy, Torque};
use serde::{Deserialize, Serialize};

const H: usize = 32;
const OUTPUT: usize = 3;
const B2: usize = H * H;
const W3: usize = B2 + H;
const B3: usize = W3 + OUTPUT * H;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Schema {
    AngleRateTarget,
    WithAvailability,
}

impl Schema {
    pub fn inputs(self) -> usize {
        match self {
            Self::AngleRateTarget => 4,
            Self::WithAvailability => 6,
        }
    }

    pub fn parameters(self) -> usize {
        (self.inputs() + 1) * H + B3 + OUTPUT
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Network {
    schema: Schema,
    weights: Vec<f32>,
}

pub(super) struct Forward {
    h1: [f32; H],
    h2: [f32; H],
    pub logits: [f32; OUTPUT],
}

impl Network {
    pub fn new(schema: Schema, seed: u64) -> Self {
        let mut rng = Random(seed);
        let mut weights = Vec::with_capacity(schema.parameters());
        for (inputs, units) in [(schema.inputs(), H), (H, H), (H, OUTPUT)] {
            let gain = (6.0 / (inputs + units) as f32).sqrt();
            weights.extend((0..inputs * units).map(|_| (2.0 * rng.uniform() - 1.0) * gain));
            weights.resize(weights.len() + units, 0.0);
        }
        Self { schema, weights }
    }

    /// Initialize a bank of trainable phase projections. For small swings
    /// the angle and rate / sqrt(g / length) have comparable amplitudes.
    /// Orientations cover a full cycle, independent of the requested target
    /// and the optimizer seed. The remaining units, hidden layer and action
    /// head stay seeded. Neither training method starts with teacher labels.
    pub(super) fn swing(seed: u64) -> Self {
        let mut policy = Self::new(Schema::AngleRateTarget, seed);
        let target_scale = std::f32::consts::FRAC_PI_6;
        let rate_scale = 2.0 / 9.81_f32.sqrt();
        for (i, row) in policy.weights.chunks_exact_mut(4).take(24).enumerate() {
            let (phase, gain, threshold) = if i < 16 {
                (i as f32 / 16., 12., target_scale)
            } else {
                ((i - 16) as f32 / 8., 4., 0.)
            };
            let (s, c) = (phase * std::f32::consts::TAU).sin_cos();
            row.copy_from_slice(&[gain * c, 0., gain * rate_scale * s, -gain * threshold]);
        }
        // Start stochastic collection with support for all three choices.
        for weight in &mut policy.weights[5 * H + W3..5 * H + B3] {
            *weight *= 0.05;
        }
        policy
    }

    /// Resolve the direction of motion even when one pulse is enough to
    /// reverse it. A controller insensitive to these rates can get stuck at
    /// the static displacement of a constant torque. All projections and
    /// their connections to the policy remain trainable.
    pub(super) fn reinforcement(seed: u64) -> Self {
        let mut policy = Self::swing(seed);
        let dt = super::swing::PERIOD_NS as f32 * 1e-9;
        let pulse_speed = dt * Pulse::Positive.torque() as f32;
        for (row, pulses) in policy.weights.chunks_exact_mut(4).skip(24).zip([1., -1., 10., -10.]) {
            row.copy_from_slice(&[0., 0., 2. / (pulses * pulse_speed), 0.]);
        }
        // Equal prior mass for inaction and an intervention. Within the
        // latter, both directions begin with the same prior.
        policy.weights[5 * H + B3 + Pulse::Pass as usize] = std::f32::consts::LN_2;
        policy
    }

    pub fn schema(&self) -> Schema {
        self.schema
    }

    /// Frozen row-major weights followed by each layer's bias. Validate the
    /// shape before slicing a network loaded from a saved package.
    pub(super) fn layers(&self) -> Result<[(&[f32], &[f32]); 3], &'static str> {
        self.validate()?;
        let n = self.schema.inputs();
        let (a, tail) = self.weights.split_at((n + 1) * H);
        let (b, c) = tail.split_at((H + 1) * H);
        Ok([a.split_at(n * H), b.split_at(H * H), c.split_at(OUTPUT * H)])
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.weights.len() != self.schema.parameters()
            || self.weights.iter().any(|x| !x.is_finite())
        {
            return Err("invalid dense parameter buffer");
        }
        Ok(())
    }

    #[inline]
    pub(super) fn forward(&self, x: &[f32; 6]) -> Forward {
        let n = self.schema.inputs();
        let (a, b) = self.weights.split_at((n + 1) * H);
        let h1: [f32; H] =
            std::array::from_fn(|i| (dot(&a[i * n..(i + 1) * n], &x[..n]) + a[H * n + i]).tanh());
        let h2: [f32; H] =
            std::array::from_fn(|i| (dot(&b[i * H..(i + 1) * H], &h1) + b[B2 + i]).tanh());
        let logits =
            std::array::from_fn(|i| dot(&b[W3 + i * H..W3 + (i + 1) * H], &h2) + b[B3 + i]);
        Forward { h1, h2, logits }
    }

    pub fn scores(&self, x: [f32; 6]) -> Result<[f32; 3], &'static str> {
        if self.weights.len() != self.schema.parameters()
            || x[..self.schema.inputs()].iter().any(|f| !f.is_finite())
        {
            return Err("invalid policy shape or input");
        }
        let scores = self.forward(&x).logits;
        if scores.iter().all(|s| s.is_finite()) {
            Ok(scores)
        } else {
            Err("invalid policy output")
        }
    }

    pub fn choose(&self, o: Observation) -> Result<Pulse, &'static str> {
        decode(self.scores(o.features())?, o.mask)
    }

    /// Accumulate a cross-entropy or policy-gradient derivative into the
    /// caller's reused batch buffer. The optimizer only runs between batches.
    pub(super) fn backward(&self, x: &[f32; 6], cache: &Forward, dz: [f32; 3], grad: &mut [f32]) {
        let n = self.schema.inputs();
        let offset = (n + 1) * H;
        let b = &self.weights[offset..];
        let (ga, gb) = grad.split_at_mut(offset);
        let mut dh2 = [0.0; H];
        for (i, d) in dz.into_iter().enumerate() {
            gb[B3 + i] += d;
            let k = W3 + i * H;
            for j in 0..H {
                gb[k + j] += d * cache.h2[j];
                dh2[j] += d * b[k + j];
            }
        }
        let mut dh1 = [0.0; H];
        for (i, d) in dh2.into_iter().enumerate() {
            let d = d * (1.0 - cache.h2[i] * cache.h2[i]);
            gb[B2 + i] += d;
            for j in 0..H {
                gb[i * H + j] += d * cache.h1[j];
                dh1[j] += d * b[i * H + j];
            }
        }
        for (i, d) in dh1.into_iter().enumerate() {
            let d = d * (1.0 - cache.h1[i] * cache.h1[i]);
            ga[n * H + i] += d;
            for j in 0..n {
                ga[i * n + j] += d * x[j];
            }
        }
    }
}

impl Policy<Observation, Torque> for Network {
    type Memory = ();
    type Error = &'static str;

    fn decide(&self, o: &Observation, _: &mut ()) -> Result<Decision<Torque>, Self::Error> {
        self.choose(*o).map(Pulse::decision)
    }
}

#[inline]
fn dot(w: &[f32], x: &[f32]) -> f32 {
    w.iter().zip(x).map(|(a, b)| a * b).sum()
}

/// Returns both probabilities and the stable log probabilities. A masked
/// entry is excluded before taking the maximum.
pub(super) fn distribution(
    logits: [f32; 3],
    mask: [bool; 3],
) -> Result<([f32; 3], [f32; 3]), &'static str> {
    let best = decode(logits, mask)? as usize;
    let shifted: [f32; 3] = std::array::from_fn(|i| {
        if mask[i] {
            logits[i] - logits[best]
        } else {
            f32::NEG_INFINITY
        }
    });
    let exp = shifted.map(f32::exp);
    let sum = exp.iter().sum::<f32>();
    let log_sum = sum.ln();
    Ok((exp.map(|v| v / sum), shifted.map(|v| v - log_sum)))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Adam {
    first: Vec<f32>,
    second: Vec<f32>,
    pub updates: u32,
}

impl Adam {
    pub fn new(schema: Schema) -> Self {
        Self {
            first: vec![0.0; schema.parameters()],
            second: vec![0.0; schema.parameters()],
            updates: 0,
        }
    }

    pub fn valid(&self, schema: Schema) -> bool {
        self.first.len() == schema.parameters()
            && self.second.len() == schema.parameters()
            && self.first.iter().all(|x| x.is_finite())
            && self.second.iter().all(|x| x.is_finite() && *x >= 0.0)
            && self.updates <= 1_000_000
    }

    pub fn apply(
        &mut self,
        policy: &mut Network,
        grad: &[f32],
        count: usize,
    ) -> Result<(), String> {
        self.updates += 1;
        let m = 1.0 / (1.0 - 0.9_f32.powi(self.updates as i32));
        let v = 1.0 / (1.0 - 0.999_f32.powi(self.updates as i32));
        for (i, &g) in grad.iter().enumerate() {
            let g = g / count as f32;
            self.first[i] = 0.9 * self.first[i] + 0.1 * g;
            self.second[i] = 0.999 * self.second[i] + 0.001 * g * g;
            let change = (self.first[i] * m) / ((self.second[i] * v).sqrt() + 1e-8);
            policy.weights[i] -= 0.001 * change;
            if !policy.weights[i].is_finite() || !self.second[i].is_finite() {
                return Err("non-finite optimizer update".into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masked_cross_entropy_backpropagates_through_both_hidden_layers() {
        let mut model = Network::new(Schema::AngleRateTarget, 7);
        let x = [0.3, 0.9, -0.2, 0.5, 0., 0.];
        let mask = [true, false, true];
        let cache = model.forward(&x);
        let (mut gradient, _) = distribution(cache.logits, mask).unwrap();
        assert_eq!(gradient[1], 0.0);
        gradient[2] -= 1.;
        let mut analytic = vec![0.; model.schema.parameters()];
        model.backward(&x, &cache, gradient, &mut analytic);
        let loss = |m: &Network| -distribution(m.forward(&x).logits, mask).unwrap().1[2];
        for i in [0, 23, 157, 171, 600, 1184, 1300, 1314] {
            let old = model.weights[i];
            model.weights[i] = old + 0.002;
            let above = loss(&model);
            model.weights[i] = old - 0.002;
            let below = loss(&model);
            model.weights[i] = old;
            assert!((analytic[i] - (above - below) / 0.004).abs() < 4e-4);
        }
    }
}
