use super::{
    Block, Cancel, Endpoint, Job, Method, Operation, ResultData, Status, Task, Value, disk::Run,
    json, worker,
};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

impl Job {
    /// An exclusive per-job worker lease survives independently of metadata
    /// writes. Hold the short metadata lease only while claiming or committing.
    pub fn advance(
        &self,
        op: &Operation,
        slot: &mut Block<'_>,
        caller: &Cancel,
        endpoint: Option<&Endpoint>,
    ) -> Result<Value, String> {
        let _runner = self.runner()?;
        let cursor = {
            let _lease = self.lock()?;
            let mut head = self.head()?;
            let external = matches!(head.method.as_str(), "External" | "Provider");
            match (op, head.status) {
                (Operation::Start { .. }, Status::Draft | Status::Queued)
                | (Operation::Resume { .. }, Status::Paused | Status::Failed)
                | (Operation::Step { .. }, Status::Running) => {}
                _ => return Err(format!("Cannot start training from {:?}", head.status)),
            }
            if caller.is_cancelled() {
                return Err("Cancelled before dispatch".into());
            }
            if external && endpoint.is_none() {
                return Err("Resolve the current trainer and permission before training".into());
            }
            if external && head.flight && matches!(op, Operation::Step { .. }) {
                return self.publish(
                    &mut head,
                    Status::Failed,
                    "Provider delivery uncertain after restart. Reconcile before explicit Resume",
                    Value::Null,
                );
            }
            head.flight = true;
            self.publish(
                &mut head,
                Status::Running,
                "Submitted one training block",
                Value::Null,
            )?;
            head.cursor
        };
        let outcome: Result<Value, String> = (|| {
            let mut run = self.read()?;
            if run.head.cursor != cursor {
                return run.head.summary();
            }
            let cancel = Cancel::new().map_err(|e| e.to_string())?;
            let start = Instant::now();
            let (complete, mut metrics) = std::thread::scope(|scope| {
                // Handles other processes too, including a cancellation sent
                // by a reconnected client using the job's durable ID.
                let (tx, rx) = mpsc::channel::<()>();
                let token = &cancel;
                scope.spawn(move || {
                    while let Err(RecvTimeoutError::Timeout) =
                        rx.recv_timeout(Duration::from_millis(40))
                    {
                        if caller.is_cancelled() || !self.head().is_ok_and(|h| h.cursor == cursor) {
                            token.cancel();
                            break;
                        }
                    }
                });
                let result = run.compute(slot, &cancel, endpoint);
                drop(tx);
                result
            })?;
            if caller.is_cancelled() || cancel.is_cancelled() {
                return Err("Training interrupted at the last durable checkpoint".into());
            }
            let elapsed = start.elapsed();
            metrics["elapsed_ms"] = json!(elapsed.as_millis().min(u128::from(u64::MAX)) as u64);
            if let Some(n) = metrics["steps"].as_u64()
                && !elapsed.is_zero()
            {
                metrics["steps_per_second"] = json!(n as f64 / elapsed.as_secs_f64());
            }
            self.checkpoint(&mut run, complete, metrics)
        })();
        match outcome {
            Ok(value) => Ok(value),
            Err(reason) => {
                let _lease = self.lock()?;
                let mut head = self.head()?;
                if head.cursor != cursor {
                    return head.summary();
                }
                let status = if caller.is_cancelled() {
                    Status::Paused
                } else {
                    Status::Failed
                };
                head.flight = false;
                self.publish(&mut head, status, &reason, Value::Null)
            }
        }
    }
}

impl Run {
    fn compute(
        &mut self,
        slot: &mut Block<'_>,
        cancel: &Cancel,
        endpoint: Option<&Endpoint>,
    ) -> Result<(bool, Value), String> {
        if matches!(self.method, Method::External | Method::Provider(_)) {
            let endpoint = endpoint.ok_or("Trainer dependency is unavailable")?;
            return self.external(slot, cancel, endpoint);
        }
        if matches!(self.method, Method::Settling) {
            use super::super::train::settle;
            let seed = self.project.config.seed;
            let task = Task::Settling(Box::new(settle::Request {
                seed,
                epochs: self.project.config.epochs,
                resume: self.settling.take(),
            }));
            let answer = worker::dispatch_in(slot, task, cancel)?;
            let ResultData::Settling(r) = answer.result else {
                return Err("Expected continuous settling fit".into());
            };
            self.head.epoch = r.epoch;
            self.head.best_validation = Some(f64::from(r.best.successes) / 16.);
            self.settling = Some(r.checkpoint);
            self.project.install(r.model, settle::description(seed, r.best_epoch))?;
            return Ok((
                r.complete,
                json!({
                    "source":answer.source,"enforcement":answer.enforcement,"worker":answer.usage,
                    "seed":seed,"steps":settle::STEPS,"simulated_seconds":settle::STEPS / 1000,
                    "training_rows":32000,"validation_trials":16,"validation":r.validation,
                    "best_epoch":r.best_epoch,"best":r.best,"training_mse":r.mean_squared_error,
                }),
            ));
        }
        if let Method::Latent { encoder } = &self.method {
            let task = Task::Latent(Box::new(super::super::train::latent::Request {
                encoder: (**encoder).clone(),
                rows: self.project.rows.clone(),
                config: self.project.config.clone(),
                resume: self.latent.take(),
            }));
            let answer = worker::dispatch_in(slot, task, cancel)?;
            let ResultData::Latent(r) = answer.result else {
                return Err("Expected a latent training result".into());
            };
            self.head.epoch = r.epoch;
            self.latent = Some(r.checkpoint);
            self.project.install(
                r.model,
                format!("Latent predictor and readout at epoch {}", r.epoch),
            )?;
            return Ok((
                r.complete,
                json!({
                    "source":answer.source,"enforcement":answer.enforcement,"worker":answer.usage,
                    "steps":r.steps, "min_latent_std":r.training_std.iter().copied().reduce(f64::min),
                    "latent_validation":r.latent_validation,"readout_validation":r.readout_validation,
                    "latent_test":r.latent_test,"readout_test":r.readout_test,
                }),
            ));
        }
        if matches!(self.method, Method::Ppo(_)) {
            let task = Task::Ppo(Box::new(self.ppo_request()?));
            let answer = worker::dispatch_in(slot, task, cancel)?;
            let ResultData::Ppo(r) = answer.result else {
                return Err("Expected PPO report".into());
            };
            self.head.epoch = r.epoch;
            self.head.best_validation = Some(r.best_validation);
            self.ppo = Some(r.checkpoint);
            self.project.install(
                r.model,
                format!(
                    "PPO epoch {}. Best validation return {} at epoch {}",
                    r.epoch, r.best_validation, r.best_epoch
                ),
            )?;
            return Ok((
                r.complete,
                json!({
                    "source":answer.source,"enforcement":answer.enforcement,"worker":answer.usage,
                    "best_epoch":r.best_epoch, "steps":r.steps,"training":r.training,
                    "validation":r.validation, "best_validation":r.best_validation,
                    "test":r.test, "stress":r.stress, "surrogate":r.surrogate,
                }),
            ));
        }
        let (method, fit) = self.fit()?;
        let cost = fit.cost()?;
        let answer = worker::dispatch_in(slot, Task::Fit(Box::new(fit)), cancel)?;
        let ResultData::Training(report) = answer.result else {
            return Err("Expected a training checkpoint".into());
        };
        let complete = report.complete;
        self.head.epoch = report.epochs;
        self.head.best_validation = report.has_validation.then_some(report.validation);
        let metrics = json!({
            "source":answer.source,"enforcement":answer.enforcement,"worker":answer.usage,
            "best_epoch":report.best_epoch,"cost":cost,"steps":report.steps,
            "split_counts":report.split_counts, "latest":report.checkpoint.history().last(),
            "best_training":report.training, "best_validation":self.head.best_validation,
            "test":report.test, "stress":report.stress, "synthetic_stress":report.synthetic_stress,
        });
        if matches!(self.method, Method::Sequence { .. } | Method::Rule) {
            let model = self.export(report.model)?;
            self.project.install(model, report.summary)?;
            self.sequence = Some(report.checkpoint);
        } else {
            self.project
                .accept(method, *report, answer.source, answer.enforcement)?;
        }
        Ok((complete, metrics))
    }

    fn external(
        &mut self,
        slot: &mut Block<'_>,
        cancel: &Cancel,
        endpoint: &Endpoint,
    ) -> Result<(bool, Value), String> {
        let p = &mut self.project;
        let model = if let Method::Provider(provider) = &self.method {
            let (model, cp) = endpoint.train(
                provider,
                self.head.service_id()?,
                self.provider.as_ref(),
                &p.rows,
                &p.config,
                || cancel.is_cancelled(),
            )?;
            self.provider = Some(cp);
            self.head.epoch += 1;
            model
        } else {
            let model = endpoint.fit(&p.rows, &p.config, || cancel.is_cancelled())?;
            self.head.epoch = self.head.epochs;
            model
        };
        let verified = worker::dispatch_in(slot, Task::Verify(model), cancel)?;
        let ResultData::Policy { model, description, .. } = verified.result else {
            return Err("Unexpected import result".into());
        };
        let (rows, config) = Self::cohort(p, false);
        let report = worker::dispatch_in(
            slot,
            Task::Evaluate {
                model: model.clone(),
                rows,
                config,
            },
            cancel,
        )?;
        let ResultData::Assessment(a) = report.result else {
            return Err("Unexpected trainer assessment".into());
        };
        let loss = a.validation.as_ref().map(|s| s.loss);
        if self
            .head
            .best_validation
            .zip(loss)
            .is_none_or(|(best, x)| x < best)
        {
            self.head.best_validation = loss;
            p.install(
                model,
                format!("External epoch {}. {description}", self.head.epoch),
            )?;
        }
        let complete = self.head.epoch == self.head.epochs;
        let mut metrics = json!({
            "source":verified.source, "enforcement":verified.enforcement, "worker":verified.usage,"assessment_worker":report.usage,
            "training":a.training,"validation":a.validation,"best_validation":self.head.best_validation,
        });
        if complete {
            metrics["final_assessment"] = self.assess(slot, cancel, true)?;
        }
        Ok((complete, metrics))
    }
}
