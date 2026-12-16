//! Action-aligned trajectories and shadow prediction. Latent vectors never
//! carry authority. The bell owner independently checks every chosen action.
use super::{Report, swing::Episode};
use crate::geist::control::{
    Channel,Schema,forecast::{Source,journal::{Boundary,Interval,Journal,Segment,Stamp}},
};
use crate::geist::runtime::{
    Access, Command, Decision, Effect, Host, LimitPolicy, Limits, Reason, Receipt, Rights, Window,
};
use crate::geist::{Digest, digest};
use ::geist::{Config, Transition, WorldModel};
use serde::{Deserialize, Serialize};

pub(super) mod bell;
pub use bell::{Bell, BellPlan, BellScore, bell, plans, simulate};

type Model = WorldModel<2, 8, 1>;
type Row = Transition<2, 1>;
pub(super) const MODEL_SEED: u64 = 42;
const PERIOD_NS: u64 = 100_000_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Applied {
    pub at_ns: u64,
    pub duration_ns: u64,
    pub revision: Digest,
    pub before: [f32; 2],
    pub after: [f32; 2],
    pub actual: f32,
    pub causes: Vec<u64>,
}

impl Applied {
    fn row(&self) -> Row {
        Row {
            observation: self.before,
            action: [self.actual],
            next_observation: self.after,
        }
    }
}

/// A revision boundary or a reset starts another trajectory. The actual
/// resultant can be an earlier still-active hold after a refused proposal.
pub fn transitions(rows: &[Applied], period_ns: u64) -> Result<Vec<Transition<2, 1>>, String> {
    if period_ns == 0 || rows.is_empty() || rows.len() > 100_000 {
        return Err("invalid trajectory budget".into());
    }
    let mut expected = rows[0].at_ns;
    let mut motion = rows[0].before;
    for r in rows {
        if r.at_ns != expected
            || r.duration_ns != period_ns
            || r.revision != rows[0].revision
            || motion != r.before
            || !r.actual.is_finite()
            || !r.before.iter().chain(&r.after).all(|x| x.is_finite())
        {
            return Err("trajectory reset, gap, changed revision or invalid measurement".into());
        }
        motion = r.after;
        expected = expected
            .checked_add(r.duration_ns)
            .ok_or("trajectory time overflow")?;
    }
    Ok(rows.iter().map(Applied::row).collect())
}

pub fn from_swing(episode: &Episode, revision: Digest) -> Result<Vec<Transition<2, 1>>, String> {
    episode.validate_capture()?;
    // Preserve the trajectory leading up to a failure. The final subperiod
    // has a different duration, so it cannot enter this fixed-time model.
    let mut frames = episode.frames.as_slice();
    if episode.score.terminal_failure
        && let Some((last, preceding)) = frames.split_last()
        && last.duration_ns < super::swing::PERIOD_NS
    {
        frames = preceding;
    }
    let rows: Vec<_> = frames
        .iter()
        .enumerate()
        .map(|(i, frame)| Applied {
            at_ns: frame.at_ns,
            duration_ns: frame.duration_ns,
            revision,
            before: [frame.before.angle as f32, frame.before.rate as f32],
            after: [frame.after.angle as f32, frame.after.rate as f32],
            actual: frame.applied_nm as f32,
            causes: vec![i as u64],
        })
        .collect();
    transitions(&rows, super::swing::PERIOD_NS)
}

fn advance([x, v]: [f32; 2], applied: f32) -> [f32; 2] {
    let v = 0.95 * v - 0.1 * x + 0.1 * applied;
    [x + 0.1 * v, v]
}

/// Unit mass on the vertical fixture axis. One force unit is one newton.
/// The host owns saturation and refusal before inputs reach the recurrence.
pub fn particle(
    id: u16,
    limit: f64,
    excessive: LimitPolicy,
) -> Result<(Vec<Applied>, Vec<Receipt>), String> {
    let phase = f32::from(id) * 0.73;
    let mut state = [phase.sin() * 0.7, phase.cos() * 0.3];
    let revision = digest(b"particle/1/s=0.1");
    let access = Access {
        trial: u128::from(id) + 1,
        branch: 1,
        reset: 1,
        binding: 1,
        grant: 1,
        membership: 1,
        actor: 2,
        delegator: 1,
        reads: revision,
        rights: Rights::READ.with(Rights::LIFT),
    };
    let refusal = |e: Reason| format!("particle authority {e:?}");
    let mut host = Host::new(
        access,
        Limits {
            lift_n: limit,
            excessive,
            cadence_ns: PERIOD_NS,
            max_duration_ns: PERIOD_NS,
            ..Limits::default()
        },
    )
    .map_err(refusal)?;
    let mut rows = Vec::with_capacity(16);
    let mut receipts = Vec::with_capacity(16);
    for i in 0..16 {
        let force = (phase + i as f32 * 0.31).sin() * 0.5;
        let now = i * PERIOD_NS;
        let mut encoded = [0_u8; 8];
        encoded[..4].copy_from_slice(&state[0].to_le_bytes());
        encoded[4..].copy_from_slice(&state[1].to_le_bytes());
        let observation = digest(&encoded);
        let request = host
            .ask(
                i + 1,
                observation,
                Window::local(now).map_err(refusal)?,
                access,
            )
            .map_err(refusal)?;
        let proposal = Decision::Apply(Command::Lift {
            newtons: f64::from(force),
            duration_ns: PERIOD_NS,
        });
        let receipt = host
            .answer(
                request.reply(proposal),
                access.actor,
                access,
                now,
                0,
                |action| {
                    let Decision::Apply(Command::Lift { newtons, .. }) = action else {
                        return Err(Reason::Rejected);
                    };
                    let predicted = advance(state, newtons as f32);
                    Ok(Effect {
                        natural: 0.0,
                        effective: newtons,
                        work_j: newtons * f64::from(predicted[0] - state[0]),
                        measurement: Some(f64::from(predicted[0])),
                    })
                },
            )
            .map_err(refusal)?;
        // Every hold expires exactly here. A refusal leaves natural zero.
        let actual = receipt.effective.unwrap_or(0.0) as f32;
        let after = advance(state, actual);
        rows.push(Applied {
            at_ns: now,
            duration_ns: PERIOD_NS,
            revision,
            before: state,
            after,
            actual,
            causes: vec![receipt.ticket.sequence],
        });
        receipts.push(receipt);
        state = after;
    }
    Ok((rows, receipts))
}

/// Ridge regression with a bias. The feature matrix for the readout is
/// always fit on training trajectories, including the linear comparator.
#[derive(Serialize)]
pub(super) struct Readout([[f64; 2]; 9]);

impl Readout {
    pub(super) fn fit(
        samples: impl IntoIterator<Item = ([f32; 8], [f32; 2])>,
    ) -> Result<Self, String> {
        let mut a = [[0.0_f64; 11]; 9];
        for (z, y) in samples {
            let row: [f64; 11] = std::array::from_fn(|i| match i {
                0..=7 => f64::from(z[i]),
                8 => 1.0,
                _ => f64::from(y[i - 9]),
            });
            for (i, matrix_row) in a.iter_mut().enumerate() {
                for (cell, v) in matrix_row.iter_mut().zip(row) {
                    *cell += row[i] * v;
                }
            }
        }
        for (i, row) in a.iter_mut().enumerate() {
            row[i] += 1e-6;
        }
        for i in 0..9 {
            let pivot = (i..9)
                .max_by(|&u, &v| a[u][i].abs().total_cmp(&a[v][i].abs()))
                .ok_or("missing ridge pivot")?;
            a.swap(i, pivot);
            let scale = a[i][i];
            if scale.abs() < 1e-14 || !scale.is_finite() {
                return Err("singular training readout".into());
            }
            for v in &mut a[i] {
                *v /= scale;
            }
            let normalized = a[i];
            for (j, row) in a.iter_mut().enumerate() {
                if i != j {
                    let coefficient = row[i];
                    for (v, p) in row.iter_mut().zip(normalized) {
                        *v -= p * coefficient;
                    }
                }
            }
        }
        Ok(Self(a.map(|row| [row[9], row[10]])))
    }

    pub(super) fn state(&self, z: [f32; 8]) -> [f32; 2] {
        std::array::from_fn(|i| {
            (self.0[8][i]
                + z.iter()
                    .zip(&self.0)
                    .map(|(&x, w)| f64::from(x) * w[i])
                    .sum::<f64>()) as f32
        })
    }
}

fn latent_readout(model: &Model, train: &[Row]) -> Result<Readout, String> {
    let samples = train
        .iter()
        .map(|t| {
            model
                .target(&t.next_observation)
                .map(|z| (z, t.next_observation))
                .map_err(|e| e.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    Readout::fit(samples)
}

fn linear([x, v]: [f32; 2], f: f32) -> [f32; 8] {
    [x, v, f, 0.0, 0.0, 0.0, 0.0, 0.0]
}

fn mse<const N: usize>(a: [f32; N], b: [f32; N]) -> f64 {
    a.into_iter()
        .zip(b)
        .map(|(x, y)| f64::from(x - y).powi(2))
        .sum::<f64>()
        / N as f64
}

/// Capture the same replayable transition journal used by the model editor.
/// Every decision keeps its proposal and owner receipt reference. The model
/// only sees the effective action, never a rejected proposal or a future label.
pub fn particle_journal(
    ids:std::ops::Range<u16>, limit:f64, excessive:LimitPolicy, stop:&impl Fn()->bool,
) -> Result<Journal,String> {
    use crate::geist::control::forecast::journal::Episode as Recording;
    if ids.is_empty() || ids.len()>256 {
        return Err("Capture between one and 256 particle trajectories".into());
    }
    let schema=Schema {
        identity:format!("Scaled particle · 0.1 step · {excessive:?} above {limit}"),revision:1,
        inputs:vec![Channel::real("position","1",-100.,100.),Channel::real("velocity","1",-100.,100.)],
        outputs:vec![Channel::real("applied force","1",-0.5,0.5)],
    };
    let generation=schema.digest()?;
    let mut journal=Journal {
        invariant_inputs:vec![],
        schema,event_channels:vec![],impulse_channels:vec![],ordinary:vec![0.],
        period_ns:Some(PERIOD_NS),max_segments:1,episodes:Vec::with_capacity(ids.len()),
    };
    for id in ids {
        if stop() {
            return Err("forecast cancelled".into());
        }
        let (captured,receipts)=particle(id,limit,excessive)?;
        let first=captured.first().ok_or("Missing initial state")?;
        let ticket=receipts.first().ok_or("Missing particle receipt")?.ticket;
        let boundary=|ns:u64,state:[f32;2]|->Result<Boundary,String>{
            let at=Stamp{ns,microstep:0};
            let key=(generation,id,ticket.branch,ticket.reset,at,state);
            Ok(Boundary{id:crate::geist::fingerprint(&key,1024)?.0,at,
                values:state.map(f64::from).to_vec(),uncertainty_ns:0})
        };
        let mut episode=Recording {
            id:u64::from(id),branch:ticket.branch,reset:ticket.reset,generation,
            boundaries:vec![boundary(first.at_ns,first.before)?],intervals:Vec::with_capacity(captured.len()),
        };
        if captured.len()!=receipts.len() {
            return Err("Missing particle owner receipt".into());
        }
        for (row,receipt) in captured.iter().zip(receipts) {
            let Decision::Apply(Command::Lift{newtons,..})=receipt.decision else {
                return Err("Particle decision requires a force".into());
            };
            if row.revision!=first.revision || row.causes!=[receipt.ticket.sequence]
                || receipt.ticket.trial!=u128::from(id)+1
                || receipt.ticket.branch!=ticket.branch || receipt.ticket.reset!=ticket.reset
                || row.at_ns!=receipt.at_ns || row.duration_ns!=PERIOD_NS
                || row.actual!=receipt.effective.unwrap_or(0.) as f32
            {
                return Err("Particle source or applied action changed".into());
            }
            let a=boundary(row.at_ns,row.before)?;
            let b=boundary(row.at_ns.checked_add(PERIOD_NS).ok_or("Particle time overflow")?,row.after)?;
            let segment=Segment {
                start:a.at,effective:vec![f64::from(row.actual)],impulses:vec![],
                source:if receipt.accepted {Source::Applied} else {Source::Refused},
                receipts:vec![crate::geist::fingerprint(&receipt,8192)?.0],
                proposed:Some(vec![newtons]),legal:Some(vec![receipt.accepted]),
                annotation:format!("{:?}",receipt.reason),
            };
            episode.append(Interval{before:a.id,after:b.id,segments:vec![segment],events:vec![]},b)?;
        }
        journal.episodes.push(episode);
    }
    Ok(journal)
}

fn capture(ids:std::ops::Range<u16>,stop:&impl Fn()->bool)->Result<(Journal,Vec<Row>),String> {
    let journal=particle_journal(ids,0.5,LimitPolicy::Refuse,stop)?;
    let rows=journal.compile()?.rows.into_iter().map(|r| Row {
        observation:[r.before[0] as f32,r.before[1] as f32],
        action:[r.applied[0] as f32],
        next_observation:[r.after[0] as f32,r.after[1] as f32],
    }).collect();
    Ok((journal,rows))
}

const CANDIDATES: [&str; 3] = ["persistence", "linear", "latent"];
type FieldErrors = [[f64; 2]; 8];

#[derive(Default)]
struct Curves {
    count: usize,
    latent: [f64; 8],
    persistence: [f64; 8],
    reconstruction: FieldErrors,
    simulation: [f64; 8],
    state: [FieldErrors; 3],
    max_absolute: [FieldErrors; 3],
    outside: [[usize; 2]; 8],
}

impl Curves {
    fn errors(&self) -> [[f64; 8]; 3] {
        self.state
            .map(|fields| fields.map(|[x, v]| 0.5 * (x + v) / self.count as f64))
    }
}

fn curves(
    rows: &[Row],
    model: &Model,
    readout: &Readout,
    autoregressive: &Readout,
    calibration: Option<(usize, &FieldErrors)>,
    stop: &impl Fn() -> bool,
) -> Result<Curves, String> {
    let err = |e: ::geist::Error| e.to_string();
    let mut scores = Curves::default();
    for trajectory in rows.chunks_exact(16) {
        if stop() {
            return Err("forecast cancelled".into());
        }
        for window in trajectory.windows(8) {
            let start = window[0].observation;
            let base = model.encode(&start).map_err(err)?;
            let mut current = base;
            let mut estimate = start;
            let mut simulator = start;
            for (i, row) in window.iter().enumerate() {
                current = model.predict(&current, &row.action).map_err(err)?;
                let actual = model.target(&row.next_observation).map_err(err)?;
                let decoded = readout.state(current);
                // This diagnostic gives the same frozen decoder the true target
                // embedding. Neither prediction path receives the held state.
                let decoded_target = readout.state(actual);
                estimate = autoregressive.state(linear(estimate, row.action[0]));
                simulator = advance(simulator, row.action[0]);
                if !decoded
                    .into_iter()
                    .chain(decoded_target)
                    .chain(estimate)
                    .all(f32::is_finite)
                {
                    return Err("Particle readout left its finite range".into());
                }
                scores.latent[i] += mse(current, actual);
                scores.persistence[i] += mse(base, actual);
                scores.simulation[i] += mse(simulator, row.next_observation);
                for (j, truth) in row.next_observation.into_iter().enumerate() {
                    scores.reconstruction[i][j] += f64::from(decoded_target[j] - truth).powi(2);
                    for (k, candidate) in [start, estimate, decoded].into_iter().enumerate() {
                        let error = f64::from(candidate[j] - truth).abs();
                        scores.state[k][i][j] += error * error;
                        let peak = &mut scores.max_absolute[k][i][j];
                        *peak = peak.max(error);
                        if let Some((chosen, bounds)) = calibration
                            && k == chosen
                            && error > bounds[i][j]
                        {
                            scores.outside[i][j] += 1;
                        }
                    }
                }
            }
            scores.count += 1;
        }
    }
    if scores.count == 0 {
        return Err("forecast needs complete trajectories".into());
    }
    Ok(scores)
}

pub(super) fn forecast(updates: u16, stop: &impl Fn() -> bool) -> Result<Report, String> {
    if !(1..=2000).contains(&updates) {
        return Err("forecast requires 1 to 2000 updates".into());
    }
    let (training,train) = capture(0..16, stop)?;
    let err = |e: ::geist::Error| e.to_string();
    let mut model = Model::new(Config::default(), MODEL_SEED).map_err(err)?;
    for _ in 0..updates {
        if stop() {
            return Err("forecast cancelled".into());
        }
        model.train_step(&train).map_err(err)?;
    }
    let readout = latent_readout(&model, &train)?;
    let autoregressive = Readout::fit(
        train
            .iter()
            .map(|t| (linear(t.observation, t.action[0]), t.next_observation)),
    )?;
    // Select a single model over the whole rollout before capturing the
    // reference exam. Break equal scores in favour of the simpler model.
    let (calibration,validation) = capture(24..32, stop)?;
    let selection = curves(&validation, &model, &readout, &autoregressive, None, stop)?;
    let averages = selection.errors().map(|curve| curve.iter().sum::<f64>() / 8.);
    let chosen = (0..CANDIDATES.len())
        .min_by(|&i, &j| averages[i].total_cmp(&averages[j]))
        .ok_or("no particle predictors")?;
    let bounds = &selection.max_absolute[chosen];
    let (exam,held) = capture(16..24, stop)?;
    let metrics = model.evaluate(&held).map_err(err)?;
    let scores = curves(
        &held,
        &model,
        &readout,
        &autoregressive,
        Some((chosen, bounds)),
        stop,
    )?;
    let probe = model.rollout(&[0.3, 0.0], &[[0.2]; 8]).map_err(err)?;
    let held_probe = model
        .rollout(
            &held[0].observation,
            &std::array::from_fn::<_, 8, _>(|i| held[i].action),
        )
        .map_err(err)?;
    let average = |x: f64| x / scores.count as f64;
    // Compare the physical readouts in the same coordinates. A lower
    // latent loss alone cannot promote the predictor or authorize a force.
    let errors = scores.errors();
    let [stationary, direct, decoded] = errors;
    let best = std::array::from_fn::<_, 8, _>(|i| {
        if stationary[i] <= direct[i].min(decoded[i]) {
            "persistence"
        } else if direct[i] <= decoded[i] {
            "linear"
        } else {
            "latent"
        }
    });
    Ok(Report {
        summary: format!(
            "Eight-step particle forecast over {} held windows. Validation chose {}. The {} predictor had the lowest final error. Decoded MSE {:.2e}, linear {:.2e}. The simulator retains control.",
            scores.count, CANDIDATES[chosen], best[7], decoded[7], direct[7],
        ),
        feasible: metrics.latent_std > 1e-6 && scores.latent[7] < scores.persistence[7],
        simulated_steps: (train.len() + validation.len() + held.len()) as u64
            + (selection.count + scores.count) as u64 * 8,
        evidence: serde_json::json!({
            "updates":updates, "held_one_step":metrics.prediction_loss, "std":metrics.latent_std,
            "variance_penalty":metrics.variance_loss, "latent_mse":scores.latent.map(average),
            "position_velocity_mse":scores.state[2].map(|e|e.map(average)),
            "target_reconstruction_mse":scores.reconstruction.map(|e|e.map(average)),
            "training_trajectories":(0..16).collect::<Vec<_>>(),
            "held_trajectories":(16..24).collect::<Vec<_>>(), "held_windows":scores.count,
            "validation":{
                "trajectories":(24..32).collect::<Vec<_>>(), "windows":selection.count,
                "candidates":CANDIDATES, "mean_state_mse":averages, "chosen":CANDIDATES[chosen],
                "observed_max_absolute":bounds,
            },
            "chosen_state_mse":errors[chosen],
            "chosen_position_velocity_mse":scores.state[chosen].map(|e|e.map(average)),
            "outside_validation_max":scores.outside,
            "target_readout":readout, "linear_readout":autoregressive,
            "persistence_latent_mse":scores.persistence.map(average), "linear_mse":direct,
            "persistence_state_mse":stationary, "decoded_state_mse":decoded,
            "lowest_state_error":best, "authority":"owner simulator",
            "owner_mse":scores.simulation.map(average), "example_probe":probe, "held_probe":held_probe,
            "held_start":held[0].observation, "actions":held[..8].iter().map(|t|t.action).collect::<Vec<_>>(),
            "recordings":{"training":training,"validation":calibration,"held":exam},
        }),
        artifact: None,
        checkpoint: None,
    })
}
