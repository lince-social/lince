use super::{
    Block, Digest, Example, Project, ResultData, Task, Value, disk::Run, fingerprint, json, ppo,
    worker,
};
use crate::geist::control::{
    model::Model,
    project::Method as FitMethod,
    service::Provider,
    worker::{Data, Fit},
};
use lince_worker::Cancel;
use serde::{Deserialize, Serialize};
use std::fmt::Write;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Method {
    Demonstrations,
    FineTune,
    /// Fit a linear readout and export it as editable equations.
    Rule,
    /// A window of prior readings and the current reading. Episode boundaries
    /// reset prior readings to zero in training and in the deployed model.
    Sequence {
        frames: usize,
    },
    Reward,
    Ppo(ppo::Settings),
    Settling,
    Latent {
        encoder: Box<Model>,
    },
    /// Existing, single-call, version-one trainer.
    External,
    /// Approved, independently versioned provider with continuation tokens.
    Provider(Provider),
}

impl Method {
    /// Positional parameters in addition to the Cell's named training fields.
    pub fn owner_arguments(named: Value) -> Value {
        crate::geist_owner_arguments!(tuple Method {
            "Ppo" => Ppo(config:ppo::Settings),
            "Provider" => Provider(provider:Provider),
        } in named)
    }

    pub(super) fn name(&self) -> &'static str {
        match self {
            Self::Demonstrations => "Demonstrations",
            Self::FineTune => "FineTune",
            Self::Rule => "Rule",
            Self::Sequence { .. } => "Sequence",
            Self::Reward => "Reward",
            Self::Ppo(_) => "Ppo",
            Self::Settling => "Settling",
            Self::Latent { .. } => "Latent",
            Self::External => "External",
            Self::Provider(_) => "Provider",
        }
    }

    pub(super) fn prepare(&self, p: &mut Project) -> Result<(), String> {
        p.session = None;
        match self {
            Self::Settling => {
                super::super::train::settle::validate(p)?;
                p.model = None;
                p.notes.clear();
            }
            Self::Reward | Self::Ppo(_) => {
                p.problem.validate()?;
                p.config.splits.clear();
                p.config.masks.clear();
            }
            _ => {
                p.config.validate_examples(&p.rows)?;
                p.config.splits = p.config.partitions(&p.rows)?;
            }
        }
        match self {
            Self::FineTune => p.warm_start()?,
            Self::Rule => {
                p.config.hidden.clear();
                if p.binding().senses.len().saturating_mul(p.binding().outputs) > 1024 {
                    return Err(
                        "Choose at most 1024 coefficients for an editable fitted equation".into(),
                    );
                }
            }
            Self::Sequence { frames } => {
                history(p.binding().senses.len(), *frames)?;
            }
            Self::Provider(provider) => provider.validate()?,
            Self::Latent { .. } if !p.binding().actions.is_empty() => {
                return Err("Select a transition dataset before latent training".into());
            }
            _ => {}
        }
        Ok(())
    }
}

impl Run {
    pub(super) fn validate(&self) -> Result<(), String> {
        self.project.validate_session()?;
        let progressed = self.head.epoch > 0;
        let internal = matches!(
            self.method,
            Method::Reward | Method::FineTune | Method::Demonstrations
        );
        if self.ppo.is_some() != (progressed && matches!(self.method, Method::Ppo(_)))
            || self.settling.is_some() != (progressed && matches!(self.method, Method::Settling))
            || self.latent.is_some() != (progressed && matches!(self.method, Method::Latent { .. }))
            || self.provider.is_some() != (progressed && matches!(self.method, Method::Provider(_)))
            || self.sequence.is_some()
                != (progressed && matches!(self.method, Method::Rule | Method::Sequence { .. }))
            || self.project.session.is_some() != (progressed && internal)
            || self.project.session.as_ref().is_some_and(|s| {
                s.checkpoint.epochs() != self.head.epoch
                    || (s.method == FitMethod::Reward) != self.simulated()
            })
        {
            return Err("Job method, generation and optimizer state disagree".into());
        }
        if let Some(cp) = &self.settling {
            cp.verify(&self.project, self.head.epoch)?;
        }
        if let Some(cp) = &self.sequence {
            let rows = self.training_rows()?;
            let model = cp.selected_model(&self.project.config, &rows)?;
            let exported = self.export(model)?;
            if cp.epochs() != self.head.epoch
                || self.project.model()?.bytes()? != exported.bytes()?
            {
                return Err("Fitted rule or sequence differs from checkpoint".into());
            }
        }
        if let Some(cp) = &self.ppo {
            if cp.epoch() != self.head.epoch {
                return Err("PPO epoch differs from the saved generation".into());
            }
            self.ppo_request()?.verify(self.project.model()?)?;
        }
        if let Some(cp) = &self.latent {
            let Method::Latent { encoder } = &self.method else {
                return Err("Unexpected latent readout".into());
            };
            cp.verify(
                encoder,
                &self.project.rows,
                &self.project.config,
                self.project.model()?,
                self.head.epoch,
            )?;
        }
        if let Some(cp) = &self.provider {
            let Method::Provider(provider) = &self.method else {
                return Err("Unexpected trainer continuation".into());
            };
            cp.verify(provider, self.head.service_id()?, self.head.epoch)?;
        }
        if self.head.epoch > 0 {
            let p = &self.project;
            if p.model()?.shape()? != (p.binding().senses.len(), p.binding().outputs) {
                return Err("Checkpoint does not fit the stored binding".into());
            }
        }
        Ok(())
    }

    pub(super) fn ppo_request(&self) -> Result<ppo::Request, String> {
        let Method::Ppo(settings) = &self.method else {
            return Err("Expected PPO settings".into());
        };
        Ok(ppo::Request {
            problem: self.project.problem.clone(),
            config: self.project.config.clone(),
            settings: settings.clone(),
            resume: self.ppo.clone(),
        })
    }

    fn training_rows(&self) -> Result<Vec<Example>, String> {
        if let Method::Sequence { frames } = self.method {
            windows(
                &self.project.rows,
                self.project.binding().senses.len(),
                frames,
            )
        } else {
            Ok(self.project.rows.clone())
        }
    }

    pub(super) fn export(&self, model: Model) -> Result<Model, String> {
        match self.method {
            Method::Sequence { frames } => {
                let memory = history(self.project.binding().senses.len(), frames)?;
                Model::chain(vec![memory, model])
            }
            Method::Rule => equation(&model),
            _ => Ok(model),
        }
    }

    pub(super) fn fit(&self) -> Result<(FitMethod, Fit), String> {
        let p = &self.project;
        let method = if matches!(self.method, Method::Reward) {
            FitMethod::Reward
        } else {
            FitMethod::Demonstrations
        };
        let fit = if matches!(self.method, Method::Rule | Method::Sequence { .. }) {
            Fit {
                data: Data::Examples(self.training_rows()?),
                config: p.config.clone(),
                initial: None,
                resume: self.sequence.clone(),
                epochs: 1,
            }
        } else {
            p.fit(
                method,
                1,
                p.session.is_some(),
                matches!(self.method, Method::FineTune),
            )?
        };
        Ok((method, fit))
    }

    pub(super) fn estimate(&self) -> Result<Value, String> {
        let p = &self.project;
        let units = match &self.method {
            Method::Settling | Method::Ppo(_) | Method::Reward => "simulation steps",
            Method::Latent { .. } => "upper bound on scalar operations",
            Method::Provider(_) | Method::External => "training rows disclosed to approved provider",
            _ => "row evaluations",
        };
        // Estimate the *next* dispatch. A closed job has no pending block.
        // Constructing a Fit for it would attempt to resume a final checkpoint.
        let cost = if matches!(self.head.status, super::Status::Completed | super::Status::Cancelled) {
            0
        } else {
            match &self.method {
                Method::Settling => super::super::train::settle::STEPS,
                Method::Ppo(_) => self.ppo_request()?.cost()?,
                Method::Latent { encoder } => {
                    super::super::train::latent::cost(encoder, &p.rows, &p.config)?
                }
                Method::Provider(_) | Method::External => p
                    .rows
                    .iter()
                    .filter(|r| {
                        p.config.splits.get(&r.episode) == Some(&super::super::train::Split::Train)
                    })
                    .count() as u64,
                _ => self.fit()?.1.cost()?,
            }
        };
        let mut counts = [0_u64; 4];
        for split in p.config.splits.values() {
            counts[*split as usize] += 1;
        }
        if matches!(self.method, Method::Settling) {
            counts = [64, 16, 4, 2];
        }
        Ok(json!({
            "method":self.method.name(), "block_cost":cost, "units":units,
            "epoch_limit":p.config.epochs, "completed":self.head.epoch,
            "episodes_by_split":counts,
            "inputs":p.binding().senses.len(),"outputs":p.binding().outputs,
        }))
    }

    pub(super) fn evaluation_key(&self) -> Result<Digest, String> {
        let p = &self.project;
        fingerprint(
            &(
                &p.problem,
                &p.rows,
                p.config.loss,
                &p.config.masks,
                p.config.split_seed,
                &p.config.splits,
                self.simulated(),
                matches!(self.method, Method::Settling),
            ),
            160 << 20,
        )
        .map(|v| v.0)
    }

    fn simulated(&self) -> bool {
        matches!(self.method, Method::Reward | Method::Ppo(_))
    }

    pub(super) fn cohort(p: &Project, include_exam: bool) -> (Vec<Example>, super::Config) {
        use super::super::train::Split;
        if include_exam {
            return (p.rows.clone(), p.config.clone());
        }
        let mut config = p.config.clone();
        config
            .splits
            .retain(|_, s| matches!(s, Split::Train | Split::Validation));
        config.masks.clear();
        let mut rows = Vec::new();
        for (i, row) in p.rows.iter().enumerate() {
            if config.splits.contains_key(&row.episode) {
                rows.push(row.clone());
                if let Some(mask) = p.config.masks.get(i) {
                    config.masks.push(mask.clone());
                }
            }
        }
        (rows, config)
    }

    pub(super) fn pair(&self, other: &Self, include_exam: bool) -> Result<worker::Pair, String> {
        let (data, config) = if self.simulated() {
            (
                Data::Simulation(Box::new(self.project.problem.clone())),
                self.project.config.clone(),
            )
        } else {
            let (rows, config) = Self::cohort(&self.project, include_exam);
            (Data::Examples(rows), config)
        };
        Ok(worker::Pair {
            data,
            config,
            left: self.project.model()?.clone(),
            right: other.project.model()?.clone(),
        })
    }

    pub(super) fn assess(
        &self,
        slot: &mut Block<'_>,
        cancel: &Cancel,
        include_exam: bool,
    ) -> Result<Value, String> {
        let p = &self.project;
        let task = if matches!(self.method, Method::Settling) {
            if !include_exam {
                return Err("Finish the settling fit before evaluating its reserved trials".into());
            }
            Task::EvaluateSettling(Box::new(super::super::train::settle::Evaluation {
                checkpoint: self.settling.clone().ok_or("Missing settling checkpoint")?,
            }))
        } else if self.simulated() {
            Task::Compare(p.problem.clone(), p.model()?.clone())
        } else {
            let (rows, config) = Self::cohort(p, include_exam);
            Task::Evaluate {
                model: p.model()?.clone(),
                rows,
                config,
            }
        };
        match worker::dispatch_in(slot, task, cancel)?.result {
            ResultData::Comparison(report) if report.predicted => {
                let mut out=serde_json::to_value(&report).map_err(|e|e.to_string())?;
                if let Some(owner)=p.reference_problem()? {
                    let answer=worker::dispatch_in(slot,Task::Compare(owner,p.model()?.clone()),cancel)?;
                    let ResultData::Comparison(observed)=answer.result else {return Err("Missing native replay".into())};
                    if observed.predicted || observed.decisions!=report.decisions {
                        return Err("The prediction and native decision schedules differ".into());
                    }
                    let mut worst=0_f64;
                    let mut first=None;
                    if observed.frames.len()!=report.frames.len(){
                        return Err("The prediction and native checkpoints differ".into());
                    }
                    for (a,b) in observed.frames.iter().zip(&report.frames) {
                        if a.at!=b.at || a.state.len()!=b.state.len() {
                            return Err("The native comparison has different sampling coordinates".into());
                        }
                        for (x,y) in a.state.iter().zip(&b.state) {worst=worst.max((x-y).abs());}
                        if first.is_none() && (a.action!=b.action || a.decision!=b.decision) {first=Some(a.at_ns);}
                    }
                    out["independent"]=json!({
                        "measured":observed,"max_saved_state_error":worst,
                        "first_saved_action_difference_ns":first,
                        "loss_difference":observed.score-report.score,
                    });
                } else {
                    out["independent"]=Value::Null;
                }
                return Ok(out);
            }
            ResultData::Comparison(report) => serde_json::to_value(report),
            ResultData::SettlingAssessment(report) => serde_json::to_value(report),
            ResultData::Assessment(report) => serde_json::to_value(report),
            _ => return Err("Unexpected evaluation result".into()),
        }
        .map_err(|e| e.to_string())
    }
}

fn history(width: usize, frames: usize) -> Result<Model, String> {
    let n = frames.saturating_mul(width);
    if width == 0 || !(2..=256).contains(&frames) || n > 256 {
        return Err("Choose at least two frames and at most 256 history values".into());
    }
    let mut source = String::new();
    for i in (width..n).rev() {
        write!(&mut source, "m{i}=m{};", i - width).map_err(|e| e.to_string())?;
    }
    for i in 0..width {
        write!(&mut source, "m{i}=x{i};").map_err(|e| e.to_string())?;
    }
    for i in 0..n {
        if i > 0 {
            source.push(',');
        }
        write!(&mut source, "m{i}").map_err(|e| e.to_string())?;
    }
    Model::rule(&source, width, n)
}

fn windows(rows: &[Example], width: usize, frames: usize) -> Result<Vec<Example>, String> {
    let mut encoder = history(width, frames)?.prepare()?;
    let n = width * frames;
    if rows.len().saturating_mul(n) > 8 << 20 {
        return Err("Shorten history or trim the selected trajectories".into());
    }
    let mut order: Vec<_> = (0..rows.len()).collect();
    order.sort_unstable_by_key(|&i| (rows[i].episode, i));
    let mut data = rows.to_vec();
    let mut episode = None;
    for i in order {
        if episode != Some(rows[i].episode) {
            encoder.reset();
            episode = Some(rows[i].episode);
        }
        data[i].input.resize(n, 0.);
        encoder.infer(&rows[i].input, &mut data[i].input)?;
    }
    Ok(data)
}

fn equation(model: &Model) -> Result<Model, String> {
    let (widths, weights, biases) = model.dense_parts().ok_or("Expected a fitted readout")?;
    let [inputs, outputs] = widths else {
        return Err("Only linear readouts are equations".into());
    };
    let mut text = String::new();
    for (i, (row, bias)) in weights[0].chunks_exact(*inputs).zip(&biases[0]).enumerate() {
        if i > 0 {
            text.push(',');
        }
        write!(&mut text, "{bias:e}").map_err(|e| e.to_string())?;
        for (j, w) in row.iter().enumerate() {
            write!(&mut text, "+({w:e})*x{j}").map_err(|e| e.to_string())?;
        }
    }
    Model::rule(&text, *inputs, *outputs)
}
