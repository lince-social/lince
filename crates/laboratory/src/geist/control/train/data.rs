use std::collections::{BTreeMap, BTreeSet};

use super::super::model::Prepared;
use super::dense::{Buffers, cross_entropy, winner};
use super::{
    Assessment, Config, Digest, Example, Experiment, Job, Loss, Model, Scaling, Schedule, Split,
    State, Stream, Totals,
};

const MAX_ROWS: usize = 1 << 20;
const MAX_VALUES: usize = 16 << 20;

impl Config {
    /// Save the result in Config::splits when extending a demonstration set.
    /// Whole trajectories move together. Partitioning does not depend on row
    /// order, targets, optimizer seed or the number of frames in a trajectory.
    pub fn partitions(&self, rows: &[Example]) -> Result<BTreeMap<u64, Split>, String> {
        if rows.is_empty() || rows.len() > MAX_ROWS {
            return Err(format!("Supply 1 to {MAX_ROWS} demonstrations"));
        }
        let ids: BTreeSet<_> = rows.iter().map(|r| r.episode).collect();
        if !self.splits.is_empty() {
            if ids.iter().ne(self.splits.keys())
                || !self.splits.values().any(|s| *s == Split::Train)
            {
                return Err(
                    "Assign every episode exactly once and include training episodes".into(),
                );
            }
            return Ok(self.splits.clone());
        }
        let mut ids: Vec<_> = ids.into_iter().collect();
        ids.sort_unstable_by_key(|&id| Stream(id ^ self.split_seed).next());
        // About 2/3, 1/6 and 1/6. Small demonstrations still work, but
        // do not invent held-out evidence by splitting a single trajectory.
        let held = (ids.len() / 6).max(1);
        let test = if ids.len() >= 3 { held } else { 0 };
        let validation = if ids.len() >= 2 { held } else { 0 };
        Ok(ids
            .into_iter()
            .enumerate()
            .map(|(i, id)| {
                let split = if i < test {
                    Split::Test
                } else if i < test + validation {
                    Split::Validation
                } else {
                    Split::Train
                };
                (id, split)
            })
            .collect())
    }
}

pub(super) struct Dataset<'a> {
    rows: &'a [Example],
    config: &'a Config,
    pub digest: Digest,
    train: Vec<usize>,
    validation: Vec<usize>,
    test: Vec<usize>,
    stress: Vec<usize>,
    histogram: Vec<usize>,
    buffers: Option<Buffers>,
}

impl<'a> Dataset<'a> {
    pub fn new(rows: &'a [Example], config: &'a Config) -> Result<Self, String> {
        config.validate()?;
        let first = rows
            .first()
            .ok_or("Record a demonstration before fitting a policy")?;
        let (inputs, outputs) = (first.input.len(), first.target.len());
        if !(1..=4096).contains(&inputs)
            || !(1..=4096).contains(&outputs)
            || rows.len().saturating_mul(inputs + outputs) > MAX_VALUES
        {
            return Err("Invalid or oversized training examples".into());
        }
        let discrete = config.loss == Loss::CrossEntropy;
        if discrete && outputs < 2 {
            return Err("Cross entropy requires at least two output classes".into());
        }
        if !config.masks.is_empty() && (!discrete || config.masks.len() != rows.len()) {
            return Err(
                "Provide one legal mask per classification example or omit all masks".into(),
            );
        }
        let splits = config.partitions(rows)?;
        let mut data = Self {
            rows,
            config,
            digest: [0; 32],
            train: vec![],
            validation: vec![],
            test: vec![],
            stress: vec![],
            histogram: if discrete { vec![0; outputs] } else { vec![] },
            buffers: None,
        };
        let mut hash = blake3::Hasher::new();
        hash.update(b"geist/demonstrations/v1");
        hash.update(&(inputs as u64).to_le_bytes());
        hash.update(&(outputs as u64).to_le_bytes());
        for (i, row) in rows.iter().enumerate() {
            if row.input.len() != inputs
                || row.target.len() != outputs
                || !row.input.iter().chain(&row.target).all(|x| x.is_finite())
            {
                return Err(format!(
                    "Invalid dimensions or non-finite values in demonstration {i}"
                ));
            }
            let split = splits[&row.episode];
            if discrete {
                let mask = config.masks.get(i).map(Vec::as_slice);
                if mask.is_some_and(|m| m.len() != outputs || !m.iter().any(|v| *v))
                    || (row.target.iter().sum::<f64>() - 1.).abs() > 1e-6
                    || row.target.iter().enumerate().any(|(j, &y)| {
                        !(0.0..=1.0).contains(&y) || (y > 0. && mask.is_some_and(|m| !m[j]))
                    })
                {
                    return Err(format!(
                        "Invalid class distribution or masked target in demonstration {i}"
                    ));
                }
                if split == Split::Train {
                    data.histogram[winner(&row.target, mask)] += 1;
                }
            }
            hash.update(&row.episode.to_le_bytes());
            for value in row.input.iter().chain(&row.target) {
                hash.update(&value.to_bits().to_le_bytes());
            }
            match split {
                Split::Train => data.train.push(i),
                Split::Validation => data.validation.push(i),
                Split::Test => data.test.push(i),
                Split::Stress => data.stress.push(i),
            }
        }
        data.digest = *hash.finalize().as_bytes();
        Ok(data)
    }

    pub fn inputs(&self) -> usize {
        self.rows[0].input.len()
    }

    pub fn outputs(&self) -> usize {
        self.rows[0].target.len()
    }

    pub fn schedule(&self) -> Schedule {
        let synthetic_stress = self.stress.is_empty() && !self.test.is_empty();
        Schedule {
            search: false,
            updates: self.train.len(),
            train: self.train.len(),
            validation: self.validation.len(),
            test: self.test.len(),
            stress: if synthetic_stress {
                self.test.len()
            } else {
                self.stress.len()
            },
            synthetic_stress,
        }
    }

    pub fn scaling(&self) -> Result<Scaling, String> {
        let mut scaling = Scaling::identity(self.inputs(), self.outputs());
        for (j, &index) in self.train.iter().enumerate() {
            let row = &self.rows[index];
            let count = (j + 1) as f64;
            Scaling::measure(&mut scaling.input, &row.input, count);
            if self.config.loss == Loss::Mse {
                Scaling::measure(&mut scaling.output, &row.target, count);
            }
        }
        Scaling::finish(&mut scaling.input, self.train.len() as f64)?;
        if self.config.loss == Loss::Mse {
            Scaling::finish(&mut scaling.output, self.train.len() as f64)?;
        }
        Ok(scaling)
    }
}

impl Experiment for Dataset<'_> {
    fn update(&mut self, job: &Job<'_>, state: &mut State) -> Result<bool, String> {
        if state.cursor == self.train.len() {
            return Ok(true);
        }
        let mut order = self.train.clone();
        let mut stream = Stream(job.config.seed ^ ((state.epoch() as u64) << 32));
        for i in (1..order.len()).rev() {
            order.swap(i, (stream.next() % (i as u64 + 1)) as usize);
        }
        let buffers = self
            .buffers
            .get_or_insert_with(|| Buffers::new(&job.layout));
        // Large models can take much longer per row. Poll after bounded
        // blocks without changing the configured Adam batch size or shuffle.
        let block = (256_000 / job.layout.size).max(1);
        while state.cursor < order.len() {
            let base = state.cursor / job.config.batch * job.config.batch;
            let end = (base + job.config.batch).min(order.len());
            if state.cursor == base {
                buffers.gradient.fill(0.);
            } else {
                buffers.gradient = std::mem::take(&mut state.partial_gradient);
            }
            for chunk in order[state.cursor..end].chunks(block) {
                if (job.stop)() {
                    if state.cursor > base {
                        state.partial_gradient = std::mem::take(&mut buffers.gradient);
                    }
                    return Ok(false);
                }
                for &index in chunk {
                    let mask = job.config.masks.get(index).map(Vec::as_slice);
                    buffers.accumulate(job, &state.params, &self.rows[index], mask)?;
                }
                state.cursor += chunk.len();
            }
            state.adam.apply(
                &mut state.params,
                &buffers.gradient,
                end - base,
                job.config.learning_rate,
            )?;
        }
        Ok(true)
    }

    fn measure(
        &mut self,
        job: &Job<'_>,
        model: &Model,
        split: Split,
        _epoch: usize,
        totals: &mut Totals,
    ) -> Result<bool, String> {
        self.score(&mut model.prepare()?, split, totals, &job.scaling, job.stop)
    }

    fn histogram(&self) -> Vec<usize> {
        self.histogram.clone()
    }
}

impl Dataset<'_> {
    fn score(
        &self,
        machine: &mut Prepared,
        split: Split,
        totals: &mut Totals,
        scaling: &Scaling,
        stop: &dyn Fn() -> bool,
    ) -> Result<bool, String> {
        let jitter = split == Split::Stress && self.stress.is_empty();
        let indices = match split {
            Split::Train => &self.train,
            Split::Validation => &self.validation,
            Split::Test => &self.test,
            Split::Stress if jitter => &self.test,
            Split::Stress => &self.stress,
        };
        if totals.count == indices.len() {
            return Ok(true);
        }
        let requirements = machine.requirements();
        let mut ordered;
        let indices = if requirements.registers > 0 {
            // Stateful imported teachers can receive interleaved recordings.
            // Preserve the order within an episode without crossing resets.
            ordered = indices.clone();
            ordered.sort_unstable_by_key(|&i| (self.rows[i].episode, i));
            &ordered
        } else {
            indices
        };
        let mut previous = None;
        let batch = (1_000_000 / requirements.work.max(1)).clamp(1, self.config.batch.min(128));
        let mut output = vec![0.; self.outputs()];
        let mut delta = vec![0.; self.outputs()];
        let mut perturbed = vec![0.; self.inputs()];
        for chunk in indices[totals.count..].chunks(batch) {
            if stop() {
                return Ok(false);
            }
            for &index in chunk {
                let row = &self.rows[index];
                if previous != Some(row.episode) {
                    machine.reset();
                    previous = Some(row.episode);
                }
                let input = if jitter {
                    // This is a sensitivity probe, never presented as a new
                    // observed trajectory or used for selecting a candidate.
                    let mut stream = Stream(self.config.split_seed ^ index as u64);
                    for ((dst, x), col) in perturbed.iter_mut().zip(&row.input).zip(&scaling.input)
                    {
                        *dst = *x + 0.05 * col.scale * stream.signed();
                    }
                    &perturbed
                } else {
                    &row.input
                };
                machine.infer(input, &mut output)?;
                let (loss, correct) = match self.config.loss {
                    Loss::Mse => {
                        let loss = output
                            .iter()
                            .zip(&row.target)
                            .map(|(a, b)| (a - b).powi(2))
                            .sum::<f64>()
                            / output.len() as f64;
                        (loss, false)
                    }
                    Loss::CrossEntropy => {
                        let mask = self.config.masks.get(index).map(Vec::as_slice);
                        cross_entropy(&output, &row.target, mask, &mut delta)?
                    }
                };
                totals.add(row.episode, loss, correct, false)?;
            }
        }
        Ok(true)
    }
}

/// Compare an already frozen policy, including an imported model or a rule,
/// with recorded examples. Use this explicit evaluation only after choosing a
/// candidate. No gradient is computed and the original model stays unchanged.
pub fn evaluate(
    rows: &[Example],
    config: &Config,
    model: &Model,
    stop: impl Fn() -> bool,
) -> Result<Assessment, String> {
    let data = Dataset::new(rows, config)?;
    let mut machine = model.prepare()?;
    let schedule = data.schedule();
    if machine.shape() != (data.inputs(), data.outputs()) {
        return Err("The policy and demonstration widths differ".into());
    }
    let count = schedule.train + schedule.validation + schedule.test + schedule.stress;
    if (count as u64).saturating_mul(machine.requirements().work as u64) > 32_000_000_000 {
        return Err("Use a smaller evaluation cohort".into());
    }
    let scaling = data.scaling()?;
    let mut summary = match config.loss {
        Loss::Mse => String::from("MSE"),
        Loss::CrossEntropy => String::from("Cross entropy"),
    };
    let mut measure = |split: Split| -> Result<_, String> {
        let mut totals = Totals::default();
        if !data.score(&mut machine, split, &mut totals, &scaling, &stop)? {
            return Err("Evaluation cancelled".into());
        }
        let score = totals.score(config.loss);
        if let Some(value) = &score {
            let name = match split {
                Split::Train => "training",
                Split::Validation => "validation",
                Split::Test => "test",
                Split::Stress if schedule.synthetic_stress => "input jitter",
                Split::Stress => "stress",
            };
            summary.push_str(&format!(
                " · {name} {:.6} ({} rows)",
                value.loss, value.rows
            ));
            if let Some(a) = value.accuracy {
                summary.push_str(&format!(" · {:.1}% correct", a * 100.));
            }
        }
        Ok(score)
    };
    let training = measure(Split::Train)?.ok_or("No training rows")?;
    let validation = measure(Split::Validation)?;
    let test = measure(Split::Test)?;
    let stress = measure(Split::Stress)?;
    if validation.is_none() && test.is_none() && stress.is_none() {
        summary.push_str(" · training only");
    }
    Ok(Assessment {
        summary,
        training,
        validation,
        test,
        stress,
        synthetic_stress: schedule.synthetic_stress,
    })
}

/// Convert a teacher's actual output at a decision boundary. Training keeps
/// the whole distribution when distilling a classifier into a new model.
pub fn teacher_target(
    output: &[f64],
    loss: Loss,
    mask: Option<&[bool]>,
) -> Result<Vec<f64>, String> {
    if output.is_empty() || output.len() > 4096 || output.iter().any(|v| !v.is_finite()) {
        return Err("Invalid teacher output".into());
    }
    match loss {
        Loss::Mse if mask.is_none() => Ok(output.to_vec()),
        Loss::Mse => Err("Only classification examples can carry legal-action masks".into()),
        Loss::CrossEntropy => {
            if output.len() < 2
                || mask.is_some_and(|m| m.len() != output.len() || !m.iter().any(|v| *v))
            {
                return Err("Missing classes or invalid legal mask for the teacher".into());
            }
            let mut target = vec![0.; output.len()];
            super::dense::softmax(output, mask, &mut target)?;
            Ok(target)
        }
    }
}

/// Label fixed observations using any prepared model, including a stateful
/// rule or imported policy. Read inputs in the order recorded for each episode,
/// reset between episodes, and return labels in the original row order.
/// The incoming targets are ignored. Existing human labels remain untouched.
pub fn teacher_examples(
    teacher: &Model,
    rows: &[Example],
    loss: Loss,
    masks: &[Vec<bool>],
    stop: impl Fn() -> bool,
) -> Result<Vec<Example>, String> {
    if rows.is_empty() || rows.len() > MAX_ROWS || (!masks.is_empty() && masks.len() != rows.len())
    {
        return Err("Missing observations, too many rows or mismatched teacher masks".into());
    }
    let mut machine = teacher.prepare()?;
    let (inputs, outputs) = machine.shape();
    if rows.len().saturating_mul(inputs + outputs) > MAX_VALUES
        || rows
            .iter()
            .any(|r| r.input.len() != inputs || !r.input.iter().all(|x| x.is_finite()))
        || (rows.len() as u64).saturating_mul(machine.requirements().work as u64) > 32_000_000_000
    {
        return Err("Teacher input width, readings or evaluation budget do not fit".into());
    }
    let mut order: Vec<_> = (0..rows.len()).collect();
    order.sort_unstable_by_key(|&i| (rows[i].episode, i));
    let mut previous = None;
    let mut scores = vec![0.; outputs];
    let mut labelled: Vec<_> = rows
        .iter()
        .map(|row| Example {
            episode: row.episode,
            input: row.input.clone(),
            target: vec![],
        })
        .collect();
    for i in order {
        if stop() {
            return Err("Teacher capture cancelled".into());
        }
        if previous != Some(rows[i].episode) {
            machine.reset();
            previous = Some(rows[i].episode);
        }
        machine.infer(&rows[i].input, &mut scores)?;
        labelled[i].target = teacher_target(&scores, loss, masks.get(i).map(Vec::as_slice))?;
    }
    Ok(labelled)
}
