use super::*;
use crate::geist::control::project::Package;

const DT: f64 = 0.001;
const SUBSTEPS: usize = 20;
const LAST_SECOND: usize = 9_000;
const HORIZON: usize = 10_000;
const PATH_LIMIT: f64 = 1e-4;
const SAMPLE_LIMIT: f64 = 1e-6;

type State = [f64; 2];

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub start: State,
    /// External angular impulse in N·m·s at a physics boundary, before sensing.
    pub disturbance: Option<(usize, f64)>,
}

fn scenarios() -> [Scenario; 6] {
    let a = 10_f64.to_radians();
    [
        Scenario { start: [-a, -0.5], disturbance: None },
        Scenario { start: [-a, 0.5], disturbance: None },
        Scenario { start: [a, -0.5], disturbance: None },
        Scenario { start: [a, 0.5], disturbance: None },
        Scenario { start: [-0.2, 0.37], disturbance: Some((3_019, -0.35)) },
        Scenario { start: [0.17, -0.64], disturbance: Some((4_400, 0.32)) },
    ]
}

pub(super) fn reserved() -> Vec<State> {
    scenarios().iter().map(|s| s.start).collect()
}

fn teacher(speed: f64) -> f64 {
    (-speed).clamp(-TORQUE, TORQUE)
}

/// Unit mass and radius give I = 1 kg·m². Integrate nonlinear gravity with
/// velocity Verlet. No solver damping or controller access to pose/velocity.
fn advance([q, w]: State, torque: f64) -> State {
    let mid = w + DT * 0.5 * (torque - 9.81 * q.sin());
    let angle = q + DT * mid;
    [angle, mid + DT * 0.5 * (torque - 9.81 * angle.sin())]
}

pub(super) fn demonstrate(
    mut state: State,
    rows: &mut Vec<([f64; 3], f64)>,
    stop: &impl Fn() -> bool,
) -> Result<(), String> {
    for _ in 0..DECISIONS {
        if stop() {
            return Err("Settling episode generation cancelled".into());
        }
        let torque = teacher(state[1]);
        rows.push((features(state), torque / TORQUE));
        for _ in 0..SUBSTEPS {
            state = advance(state, torque);
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Failure {
    pub step: usize,
    pub reason: String,
    pub joint_state: State,
    pub text_state: State,
    pub joint_request_nm: f64,
    pub text_request_nm: f64,
}

/// One decision interval. None is an unactuated passive baseline, whereas
/// Some(0.) is an explicit zero request, still subject to the owner's grant.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interval {
    pub at_ns: u64,
    pub reading: State,
    pub raw_nm: Option<f64>,
    pub applied_nm: f64,
    pub text_nm: Option<f64>,
    pub saturated: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trial {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<Interval>,
    pub passed: bool,
    pub decisions: usize,
    pub physics_steps: usize,
    pub settlement_ms: Option<usize>,
    pub maximum_angle_rad: f64,
    pub absolute_work_j: f64,
    pub max_request_nm: f64,
    pub violations: usize,
    pub max_feature_error: f64,
    pub max_normalized_torque_error: f64,
    pub max_path_error: State,
    pub first_failure: Option<Failure>,
    pub path_digest: Digest,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Comparison {
    pub scenario: Scenario,
    pub passive: Trial,
    pub damping: Trial,
    pub trained: Trial,
    pub reloaded: Trial,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assessment {
    pub fixture: String,
    pub seed: u64,
    pub best_epoch: u32,
    pub validation: Score,
    pub complete: bool,
    pub sample_tolerance: f64,
    pub path_tolerance: f64,
    pub acceptance: Vec<Comparison>,
    pub stress: Vec<Comparison>,
    pub package_digest: Digest,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evaluation {
    pub checkpoint: Checkpoint,
}

impl Evaluation {
    pub fn run(self, stop: impl Fn() -> bool) -> Result<Assessment, String> {
        let cp = self.checkpoint;
        let mut p = project(cp.seed, cp.epochs)?;
        cp.validate(cp.seed, cp.epochs)?;
        if cp.epoch != cp.epochs {
            return Err("Finish training before opening the reserved settling trials".into());
        }
        p.install(export(&cp.selected)?, description(cp.seed, cp.best_epoch))?;
        let mut original = p.model()?.prepare()?;
        let bytes = Package::export(&p, &p.preview()?)?;
        let package = Package::open(&bytes)?;
        golden(&package.deployment.model, &cp.selected)?;
        let mut reloaded = package.deployment.model.prepare()?;
        let mut report = Assessment {
            fixture: CONTRACT.into(),
            seed: cp.seed,
            best_epoch: cp.best_epoch,
            validation: cp.best,
            complete: true,
            sample_tolerance: SAMPLE_LIMIT,
            path_tolerance: PATH_LIMIT,
            acceptance: vec![],
            stress: vec![],
            package_digest: crate::geist::digest(&bytes),
        };
        for scenario in scenarios() {
            let comparison = Comparison {
                scenario,
                passive: run(scenario, Control::Passive, &stop)?,
                damping: run(scenario, Control::Damping, &stop)?,
                trained: run(scenario, Control::Policy(&mut original, true), &stop)?,
                reloaded: run(scenario, Control::Policy(&mut reloaded, true), &stop)?,
            };
            let same = comparison.trained.path_digest == comparison.reloaded.path_digest;
            report.complete &= same;
            if scenario.disturbance.is_none() {
                report.complete &= comparison.trained.passed && comparison.reloaded.passed;
                report.acceptance.push(comparison);
            } else {
                report.stress.push(comparison);
            }
        }
        Ok(report)
    }
}

pub(crate) fn description(seed: u64, epoch: u32) -> String {
    format!(
        "Pendulum settling, seed {seed}, selected epoch {epoch}. Angle from downward vertical in rad and positive Z speed in rad/s. Signed hinge torque ±0.5 N·m for 20 ms. Unit mass and length, gravity 9.81 m/s², no damping."
    )
}

pub(super) fn validation(
    start: State,
    model: &mut Prepared,
    stop: &impl Fn() -> bool,
) -> Result<Trial, String> {
    run(Scenario { start, disturbance: None }, Control::Policy(model, false), stop)
}

enum Control<'a> {
    Passive,
    Damping,
    Policy(&'a mut Prepared, bool),
}

fn ask(policy: &mut Prepared, state: State) -> Result<f64, String> {
    let mut output = [0.];
    policy.infer(&state, &mut output)?;
    if !output[0].is_finite() {
        return Err("Invalid settling torque".into());
    }
    Ok(output[0])
}

fn convert(x: State, stamp: Stamp) -> Result<State, String> {
    let text = serde_json::to_vec(&Degrees {
        angle_deg: x[0].to_degrees(),
        speed_deg_s: x[1].to_degrees(),
    }).map_err(|e| e.to_string())?;
    decode(stamp, stamp, Sample::Text(&text))
}

fn settled([q, w]: State) -> bool {
    q.abs() <= 2_f64.to_radians() && w.abs() <= 0.05
}

fn run(
    scenario: Scenario,
    mut control: Control<'_>,
    stop: &impl Fn() -> bool,
) -> Result<Trial, String> {
    let mut state = scenario.start;
    let mut text = state;
    let log = !matches!(&control,Control::Policy(_,false));
    let passive = matches!(&control,Control::Passive);
    let mut parity = match &mut control {
        Control::Policy(policy, compare) => {
            policy.reset();
            (*compare).then(|| (policy.fork(), policy.fork()))
        }
        _ => None,
    };
    let mut report = Trial {
        requests: if log { Vec::with_capacity(DECISIONS) } else { vec![] },
        passed: false,
        decisions: 0, physics_steps: 0, settlement_ms: None,
        maximum_angle_rad: state[0].abs(), absolute_work_j: 0.,
        max_request_nm: 0., violations: 0, max_feature_error: 0.,
        max_normalized_torque_error: 0., max_path_error: [0.; 2],
        first_failure: None, path_digest: [0; 32],
    };
    let mut digest = blake3::Hasher::new();
    let mut last_unsettled = (!settled(state)).then_some(0);
    for k in 0..DECISIONS {
        if stop() {
            return Err("Settling trial cancelled before the final boundary".into());
        }
        // Each request expires at the following decision. The initial state
        // enters the same stamped decoder as every subsequent observation.
        let stamp = Stamp {
            hinge: 1, generation: 1, positive_axis: [0, 0, 1], origin: 1,
            time_ns: k as u64 * PERIOD_NS,
        };
        if let Some((step, impulse)) = scenario.disturbance
            && step == k * SUBSTEPS
        {
            state[1] += impulse;
            text[1] += impulse;
        }
        let request = match &mut control {
            Control::Passive => 0.,
            Control::Damping => teacher(state[1]),
            Control::Policy(model, _) => {
                let typed = decode(stamp, stamp, Sample::Joint {
                    angle_rad: state[0], speed_rad_s: state[1],
                })?;
                ask(model, typed)?
            }
        };
        let mut other = request;
        let mut reason = None;
        if let Some((frozen, independent)) = &mut parity {
            let decoded = convert(state, stamp)?;
            let error = features(decoded).into_iter().zip(features(state))
                .chain(decoded.into_iter().zip(state))
                .map(|(a, b)| (a - b).abs())
                .fold(0., f64::max);
            let normalized = ((ask(frozen, decoded)? - request) / TORQUE).abs();
            report.max_feature_error = report.max_feature_error.max(error);
            report.max_normalized_torque_error = report.max_normalized_torque_error.max(normalized);
            if error > SAMPLE_LIMIT || normalized > SAMPLE_LIMIT {
                reason = Some("Decoded input or normalized torque diverged");
            }
            other = ask(independent, convert(text, stamp)?)?;
        }
        // The owner limits even a request already scaled by the network.
        let torque = request.clamp(-TORQUE, TORQUE);
        let text_torque = other.clamp(-TORQUE, TORQUE);
        if log {
            report.requests.push(Interval {
                at_ns:stamp.time_ns, reading:state, raw_nm:(!passive).then_some(request),
                applied_nm:torque, text_nm:parity.is_some().then_some(other),
                saturated:request!=torque || other!=text_torque,
            });
        }
        report.max_request_nm = report.max_request_nm.max(request.abs()).max(other.abs());
        if request != torque || other != text_torque {
            report.violations += 1;
            reason = Some("Owner torque limit reached");
        }
        if let Some(why) = reason {
            report.first_failure.get_or_insert_with(|| Failure {
                step: k * SUBSTEPS, reason: why.into(),
                joint_state: state, text_state: text,
                joint_request_nm: request, text_request_nm: other,
            });
        }
        report.decisions += 1;
        for j in 0..SUBSTEPS {
            if let Some((step, impulse)) = scenario.disturbance
                && j > 0 && step == k * SUBSTEPS + j
            {
                state[1] += impulse;
                text[1] += impulse;
            }
            let previous = state;
            state = advance(state, torque);
            text = if parity.is_some() { advance(text, text_torque) } else { state };
            report.physics_steps += 1;
            let n = report.physics_steps;
            report.absolute_work_j += 0.5 * torque.abs() * DT * (previous[1].abs() + state[1].abs());
            report.maximum_angle_rad = report.maximum_angle_rad.max(state[0].abs());
            let mut divergent = false;
            for i in 0..2 {
                let error = (state[i] - text[i]).abs();
                report.max_path_error[i] = report.max_path_error[i].max(error);
                divergent |= error > PATH_LIMIT;
            }
            if !settled(state) || !settled(text) {
                last_unsettled = Some(n);
            }
            if divergent || (n >= LAST_SECOND && last_unsettled == Some(n)) {
                report.first_failure.get_or_insert_with(|| Failure {
                    step: n,
                    reason: if divergent { "Joint and text paths diverged" } else { "Outside the settling band" }.into(),
                    joint_state: state, text_state: text,
                    joint_request_nm: request, text_request_nm: other,
                });
            }
            if log {
                for v in [state[0], state[1], text[0], text[1], request, other] {
                    digest.update(&v.to_le_bytes());
                }
            }
        }
    }
    let first = last_unsettled.map_or(0, |n| n + 1);
    report.settlement_ms = (first <= HORIZON).then_some(first);
    report.path_digest = *digest.finalize().as_bytes();
    report.passed = report.first_failure.is_none() && first <= LAST_SECOND
        && report.physics_steps == HORIZON && report.decisions == DECISIONS;
    Ok(report)
}
