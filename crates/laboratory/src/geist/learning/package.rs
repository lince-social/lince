//! Inert, versioned controller packages. The worker checks model semantics,
//! runs a known example under the independent importer, then prepares a
//! bounded synchronous form. Every attachment starts in shadow mode.
use super::Report;
use super::karma::{self, Rule};
use super::network::{Network, Schema};
use super::swing::{self, Conditions, Observation, Pulse, Start, decode};
use crate::geist::runtime::{Decision, Motion, Torque};
use crate::geist::{Digest, digest};
use serde::{Deserialize, Serialize};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

static NEXT_INSTANCE: AtomicU64 = AtomicU64::new(1);

thread_local! {
    // Cold-path counter only. Decisions and forks never touch this cell.
    static PACKAGE_LOADS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
pub(super) fn package_loads() -> usize { PACKAGE_LOADS.get() }

mod onnx;
pub use onnx::affine_example;

/// Export a frozen swing policy as one static ONNX decision graph. No
/// optimizer, teacher, critic, recordings or live grants enter the model.
/// Masked decisions use one power-of-two scaling of the three scores, named
/// in the output port. They cannot reconstruct a stochastic training policy.
/// Importers must verify the returned vectors before admitting a controller.
pub fn export_onnx(bytes: &[u8]) -> Result<(Manifest, Vec<u8>), String> {
    let body = unpack(bytes)?;
    let Body::Dense { ref network, .. } = body else {
        return Err("Choose a frozen dense swing policy".into());
    };
    let (manifest, payload) = onnx::dense(network)?;
    Prepared::from_body(body)?;
    Ok((manifest, payload))
}

const MAX_BYTES: usize = 512 * 1024;
const WIDTH: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Inputs {
    BottomRadians,
    TopClockwiseDegrees,
    SinCosRateTarget,
    SinCosRateTargetElapsedAvailable,
}

impl Inputs {
    fn len(self) -> usize {
        match self {
            Self::BottomRadians | Self::TopClockwiseDegrees => 2,
            Self::SinCosRateTarget => 4,
            Self::SinCosRateTargetElapsedAvailable => 6,
        }
    }

    fn features(self, o: Observation) -> Result<[f32; 6], &'static str> {
        let mut x = [0.0; 6];
        match self {
            Self::BottomRadians => {
                x[0] = o.motion.angle as f32;
                x[1] = o.motion.rate as f32;
            }
            Self::TopClockwiseDegrees => {
                x[0] = model_angle_deg(o.motion.angle).ok_or("invalid angle")? as f32;
                x[1] = -o.motion.rate.to_degrees() as f32;
            }
            _ => x = o.features(),
        }
        if x[..self.len()].iter().all(|v| v.is_finite()) {
            Ok(x)
        } else {
            Err("invalid preprocessing result")
        }
    }
}

pub fn model_angle_deg(local_rad: f64) -> Option<f64> {
    let deg = local_rad.to_degrees();
    if !deg.is_finite() {
        return None;
    }
    let wrapped = 180.0 - deg.rem_euclid(360.0);
    Some(if wrapped >= 180.0 { -180.0 } else { wrapped })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    HingeController,
    Encoder,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Golden {
    pub observation: Observation,
    pub features: Vec<f32>,
    pub logits: [f32; 3],
    /// Decoded in model coordinates before axis conversion.
    pub choice: Pulse,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: u16,
    pub payload_bytes: usize,
    pub digest: Digest,
    pub runtime: String,
    pub role: Role,
    pub inputs: Inputs,
    pub input_name: String,
    pub output_name: String,
    pub classes: [Pulse; 3],
    pub magnitude_nm: f64,
    pub clockwise_torque: bool,
    pub period_ns: u64,
    pub max_latency_ns: u64,
    pub reset_each_call: bool,
    pub pass_on_missing: bool,
    pub vectors: Vec<Golden>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Binding {
    pub step_ns: u64,
    pub latency_ns: u64,
    pub has_angle: bool,
    pub has_rate: bool,
    pub has_target: bool,
    pub has_elapsed: bool,
    pub torque_limit_nm: f64,
    pub grant: u64,
}

impl Default for Binding {
    fn default() -> Self {
        Self {
            step_ns: 1_000_000,
            latency_ns: 0,
            has_angle: true,
            has_rate: true,
            has_target: true,
            has_elapsed: true,
            torque_limit_nm: 0.5,
            grant: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Compatibility {
    pub inputs: Inputs,
    pub period_ns: u64,
    pub max_latency_ns: u64,
    pub instance_bytes: usize,
    pub hold_steps: u64,
    pub clockwise_from_top: bool,
    pub reverse_output: bool,
    pub parameters_bytes: usize,
    pub scratch_bytes: usize,
    pub shape: [usize; 2],
}

fn model_mask(mut local: [bool; 3], reverse: bool) -> [bool; 3] {
    if reverse {
        local.swap(1, 2);
    }
    local
}

impl Manifest {
    fn check(&self, bytes: &[u8]) -> Result<(), String> {
        if self.version != 1
            || self.runtime != "tract-onnx-0.23.10/opset13/f32"
            || self.role != Role::HingeController
            || self.classes != Pulse::ALL
            || self.magnitude_nm != 0.5
            || !self.reset_each_call
            || !self.pass_on_missing
            || self.period_ns == 0
            || self.period_ns > 1_000_000_000
            || self.max_latency_ns >= self.period_ns
            || self.input_name.is_empty()
            || self.output_name.is_empty()
            || self.input_name == self.output_name
            || self.input_name.len() > 256
            || self.output_name.len() > 256
            || !(1..=32).contains(&self.vectors.len())
        {
            return Err("unsupported model role, runtime, timing or action schema".into());
        }
        if bytes.len() != self.payload_bytes
            || bytes.len() > MAX_BYTES
            || digest(bytes) != self.digest
        {
            return Err("invalid payload size or digest".into());
        }
        for v in &self.vectors {
            let x = self.inputs.features(v.observation)?;
            if v.features.len() != self.inputs.len()
                || !close(&x[..self.inputs.len()], &v.features)
                || decode(
                    v.logits,
                    model_mask(v.observation.mask, self.clockwise_torque),
                )? != v.choice
            {
                return Err("inconsistent preprocessing or golden choice".into());
            }
        }
        Ok(())
    }
}

fn close(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-6)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Body {
    Dense {
        network: Network,
        seed: u64,
        reinforcement: bool,
        epoch: usize,
        inputs: Inputs,
        period_ns: u64,
        classes: [Pulse; 3],
        magnitude_nm: f64,
        vector: Golden,
    },
    Karma(Rule),
    Imported {
        manifest: Manifest,
        payload: Vec<u8>,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    version: u16,
    digest: Digest,
    body: Body,
}

fn pack(body: Body) -> Result<Vec<u8>, String> {
    let digest = digest(&serde_json::to_vec(&body).map_err(|e| e.to_string())?);
    serde_json::to_vec(&Envelope {
        version: 1,
        digest,
        body,
    })
    .map_err(|e| e.to_string())
}

fn unpack(bytes: &[u8]) -> Result<Body, String> {
    if bytes.len() > 5 * MAX_BYTES {
        return Err("policy package too large".into());
    }
    let package: Envelope = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let hash = digest(&serde_json::to_vec(&package.body).map_err(|e| e.to_string())?);
    if package.version != 1 || package.digest != hash {
        return Err("unsupported or damaged policy".into());
    }
    Ok(package.body)
}

pub(super) fn seed(bytes: &[u8]) -> Result<Option<u64>, String> {
    match unpack(bytes)? {
        Body::Dense { seed, .. } => Ok(Some(seed)),
        Body::Karma(_) | Body::Imported { .. } => Ok(None),
    }
}

fn schema(network: &Network) -> Inputs {
    match network.schema() {
        Schema::AngleRateTarget => Inputs::SinCosRateTarget,
        Schema::WithAvailability => Inputs::SinCosRateTargetElapsedAvailable,
    }
}

pub fn export_network(
    network: &Network,
    seed: u64,
    reinforcement: bool,
    epoch: usize,
) -> Result<Vec<u8>, String> {
    network.validate()?;
    let observation = Observation {
        motion: Motion {
            angle: 0.1,
            rate: -0.2,
        },
        target_rad: 20_f64.to_radians(),
        elapsed_ns: None,
        mask: [true; 3],
    };
    let x = observation.features();
    let logits = network.scores(x)?;
    let inputs = schema(network);
    let vector = Golden {
        observation,
        features: x[..inputs.len()].to_vec(),
        logits,
        choice: decode(logits, observation.mask)?,
    };
    pack(Body::Dense {
        network: network.clone(),
        seed,
        reinforcement,
        epoch,
        inputs,
        period_ns: swing::PERIOD_NS,
        classes: Pulse::ALL,
        magnitude_nm: 0.5,
        vector,
    })
}

pub fn export_rule(rule: &Rule) -> Result<Vec<u8>, String> {
    rule.prepare()?;
    pack(Body::Karma(rule.clone()))
}

pub fn offline_rule(bytes: &[u8]) -> Result<karma::Controller, String> {
    match unpack(bytes)? {
        Body::Karma(rule) => rule.prepare(),
        _ => Err("this package contains no Karma rule".into()),
    }
}

enum Weights {
    Dense(Network),
    External(onnx::Graph),
}

#[derive(Clone)]
pub struct Prepared {
    weights: Arc<Weights>,
    inputs: Inputs,
    reverse: bool,
    period_ns: u64,
    max_latency_ns: u64,
    parameters_bytes: usize,
}

impl Prepared {
    fn from_body(body: Body) -> Result<Self, String> {
        match body {
            Body::Dense {
                network,
                inputs,
                classes,
                period_ns,
                magnitude_nm,
                vector,
                ..
            } => {
                network.validate()?;
                let x = vector.observation.features();
                let result = network.scores(x)?;
                if schema(&network) != inputs
                    || classes != Pulse::ALL
                    || period_ns != swing::PERIOD_NS
                    || magnitude_nm != 0.5
                    || !close(&x[..inputs.len()], &vector.features)
                    || !close(&vector.logits, &result)
                    || decode(result, vector.observation.mask)? != vector.choice
                {
                    return Err("incompatible neural policy or failed golden vector".into());
                }
                Ok(Self {
                    parameters_bytes: network.schema().parameters() * size_of::<f32>(),
                    weights: Arc::new(Weights::Dense(network)),
                    inputs,
                    reverse: false,
                    period_ns,
                    max_latency_ns: 0,
                })
            }
            Body::Imported { manifest, payload } => Self::external(&manifest, &payload, false),
            Body::Karma(_) => Err("the continuous wind rule needs the wind binding".into()),
        }
    }

    fn external(manifest: &Manifest, payload: &[u8], check_runtime: bool) -> Result<Self, String> {
        manifest.check(payload)?;
        let graph = onnx::prepare(manifest, payload, check_runtime)?;
        Ok(Self {
            parameters_bytes: graph.parameters_bytes,
            weights: Arc::new(Weights::External(graph)),
            inputs: manifest.inputs,
            reverse: manifest.clockwise_torque,
            period_ns: manifest.period_ns,
            max_latency_ns: manifest.max_latency_ns,
        })
    }

    /// Reopen immutable candidate bytes without starting tract or any provider.
    /// Validate the profile and reproduce the saved test vectors again.
    pub fn open(bytes: &[u8]) -> Result<Self, String> {
        let program = Self::from_body(unpack(bytes)?)?;
        PACKAGE_LOADS.set(PACKAGE_LOADS.get().saturating_add(1));
        Ok(program)
    }

    pub fn compatibility(&self, b: Binding) -> Result<Compatibility, String> {
        if b.step_ns == 0
            || !self.period_ns.is_multiple_of(b.step_ns)
            || b.latency_ns > self.max_latency_ns
            || !b.has_angle
            || !b.has_rate
            || (self.inputs.len() >= 4 && !b.has_target)
            || (self.inputs.len() == 6 && !b.has_elapsed)
            || !(b.torque_limit_nm >= 0.5 && b.torque_limit_nm.is_finite())
        {
            return Err("missing observation, insufficient torque or incompatible timing".into());
        }
        Ok(Compatibility {
            inputs: self.inputs,
            period_ns: self.period_ns,
            max_latency_ns: self.max_latency_ns,
            instance_bytes: size_of::<Instance>(),
            hold_steps: self.period_ns / b.step_ns,
            clockwise_from_top: self.inputs == Inputs::TopClockwiseDegrees,
            reverse_output: self.reverse,
            parameters_bytes: self.parameters_bytes,
            scratch_bytes: (2 * WIDTH + 6 + 3) * size_of::<f32>(),
            shape: [1, self.inputs.len()],
        })
    }

    pub fn choose(&self, o: Observation) -> Result<Pulse, &'static str> {
        let x = self.inputs.features(o)?;
        let scores = match self.weights.as_ref() {
            Weights::Dense(n) => n.scores(x)?,
            Weights::External(g) => g.run(x)?,
        };
        // Resolve availability and ties in the declared model order. Swapping
        // logits before decoding would break a tie in the opposite direction.
        let model = decode(scores, model_mask(o.mask, self.reverse))?;
        Ok(match (self.reverse, model) {
            (true, Pulse::Negative) => Pulse::Positive,
            (true, Pulse::Positive) => Pulse::Negative,
            _ => model,
        })
    }

    pub fn attach(&self, binding: Binding) -> Result<Instance, String> {
        self.compatibility(binding)?;
        Ok(Instance {
            identity: NEXT_INSTANCE.fetch_add(1, Ordering::Relaxed),
            policy: self.clone(),
            binding,
            generation: 0,
            active: false,
            pending: None,
            next_ns: None,
            last_observed_ns: None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    identity: u64,
    generation: u64,
    sampled_ns: u64,
    mask: [bool; 3],
}

pub struct Instance {
    identity: u64,
    policy: Prepared,
    binding: Binding,
    generation: u64,
    active: bool,
    pending: Option<Request>,
    next_ns: Option<u64>,
    last_observed_ns: Option<u64>,
}

impl Instance {
    pub fn activate(&mut self, grant: u64, passed_branch: bool) -> Result<(), &'static str> {
        if grant == 0 || grant != self.binding.grant || !passed_branch || self.active {
            return Err("fresh local grant and successful branch required");
        }
        self.pending = None;
        self.next_ns = None;
        self.last_observed_ns = None;
        self.active = true;
        Ok(())
    }

    /// The host routes Release at this boundary before activating another
    /// instance. No generation or pending reply survives replacement.
    pub fn release(&mut self) -> Decision<Torque> {
        self.active = false;
        self.binding.grant = 0;
        self.generation = self.generation.wrapping_add(1);
        self.pending = None;
        Decision::Release
    }

    pub fn sample(&mut self, ns: u64, mask: [bool; 3]) -> Result<Option<Request>, &'static str> {
        if !self.active
            || !mask[0]
            || self.last_observed_ns.is_some_and(|t| ns <= t)
            || !ns.is_multiple_of(self.binding.step_ns)
        {
            return Err("inactive or stale sampling boundary");
        }
        // A missed decision cannot shift all subsequent boundaries.
        if self
            .next_ns
            .is_some_and(|t| ns < t || !(ns - t).is_multiple_of(self.policy.period_ns))
        {
            self.last_observed_ns = Some(ns);
            return Ok(None);
        }
        if self
            .pending
            .is_some_and(|r| ns.saturating_sub(r.sampled_ns) > self.policy.max_latency_ns)
        {
            self.pending = None;
        }
        if self.pending.is_some() {
            return Err("pending inference limit");
        }
        let next = ns
            .checked_add(self.policy.period_ns)
            .ok_or("decision clock overflow")?;
        let request = Request {
            identity: self.identity,
            generation: self.generation,
            sampled_ns: ns,
            mask,
        };
        self.last_observed_ns = Some(ns);
        self.pending = Some(request);
        self.next_ns = Some(next);
        Ok(Some(request))
    }

    /// Duration is explicit so impulses can never be reissued as holds.
    pub fn resolve(
        &mut self,
        request: Request,
        ns: u64,
        grant: u64,
        observation: Option<Observation>,
    ) -> Result<(Decision<Torque>, u64), &'static str> {
        if !self.active || self.pending != Some(request) || grant != self.binding.grant {
            return Err("stale reply or lost grant");
        }
        self.pending = None;
        let latency = ns
            .checked_sub(request.sampled_ns)
            .ok_or("response precedes sample")?;
        if latency > self.policy.max_latency_ns
            || self.last_observed_ns.is_some_and(|t| ns < t)
            || !ns.is_multiple_of(self.binding.step_ns)
        {
            return Err("late or off-clock response");
        }
        self.last_observed_ns = Some(ns);
        let Some(mut o) = observation else {
            return Ok((Decision::Pass, 0));
        };
        for (current, sampled) in o.mask.iter_mut().zip(request.mask) {
            *current &= sampled;
        }
        let choice = self.policy.choose(o)?;
        let duration = if choice == Pulse::Pass {
            0
        } else {
            self.policy.period_ns - latency
        };
        Ok((choice.decision(), duration))
    }
}

/// Repeat independent ONNX verification for legacy artifacts imported by
/// the general controller worker. Native preparation and reopening never
/// initialize tract. The common package reader verifies the digest first.
pub(crate) fn verify_import(bytes: &[u8]) -> Result<(), String> {
    if let Body::Imported { manifest, payload } = unpack(bytes)? {
        Prepared::external(&manifest, &payload, true)?;
    }
    Ok(())
}

pub(super) fn import(manifest: Manifest, payload: Vec<u8>) -> Result<Report, String> {
    let prepared = Prepared::external(&manifest, &payload, true)?;
    let compatibility = prepared.compatibility(Binding::default())?;
    let evidence = serde_json::json!({
        "compatibility": compatibility, "golden": manifest.vectors, "runtime":manifest.runtime,
        "digest":manifest.digest, "mode":"observation only",
    });
    Ok(Report {
        summary: format!(
            "Imported {} golden vectors for observation",
            manifest.vectors.len()
        ),
        feasible: true,
        simulated_steps: 0,
        evidence,
        artifact: Some(pack(Body::Imported { manifest, payload })?),
        checkpoint: None,
    })
}

pub(super) fn replay(bytes: &[u8], target: u8, stop: &impl Fn() -> bool) -> Result<Report, String> {
    let body = unpack(bytes)?;
    if let Body::Karma(rule) = body {
        return karma::replay(&rule, stop);
    }
    let policy = Prepared::from_body(body)?;
    let binding = Binding::default();
    let compatibility = policy.compatibility(binding)?;
    let sample_stride = 200_000_000_u64.div_ceil(policy.period_ns) as usize;
    let result = swing::trial_at_period(
        Start::rest(target),
        Conditions::Nominal,
        binding.step_ns,
        policy.period_ns,
        true,
        |o| {
            if stop() {
                return Err("policy replay cancelled".into());
            }
            policy.choose(o).map_err(Into::into)
        },
    )?;
    let peak_error_unavailable = result.score.peaks.is_empty().then(|| {
        if result.score.terminal_failure {
            "Trial ended before a late reversal"
        } else if result.frames.iter().all(|f| f.requested == Pulse::Pass) {
            "Policy passed at every decision from rest"
        } else {
            "No angular reversal between 12 and 20 seconds"
        }
    });
    Ok(Report {
        summary: format!(
            "Replayed {target}° target with {} reversals",
            result.score.peaks.len()
        ),
        feasible: result.score.feasible,
        simulated_steps: u64::from(result.score.steps),
        evidence: serde_json::json!({
            "score": result.score, "compatibility": compatibility,
            "peak_error_unavailable":peak_error_unavailable,
            "sample_stride": sample_stride, "period_ns":policy.period_ns,
            "actions":result.frames.iter().map(|f| f.requested).collect::<Vec<_>>(),
            "samples":result.frames.iter().step_by(sample_stride).collect::<Vec<_>>(),
        }),
        artifact: Some(bytes.to_vec()),
        checkpoint: None,
    })
}

/// Inspect the immutable envelope before choosing an evaluator. This never
/// prepares, loads or activates the contained controller.
pub fn is_wind(bytes: &[u8]) -> bool {
    matches!(unpack(bytes), Ok(Body::Karma(_)))
}
