use super::{
    Backend, Example, Feature, Mode, Reply, Response, Simulation, Snapshot, Stop, Task, Workshop,
    bounded, error, files, json, store, train,
};
use lince_laboratory::geist::control::{
    Request,
    service::{Endpoint, Session},
};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub(in crate::driver::geist) enum Operation {
    Decide,
    Demonstrate,
    Label,
    Fit,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
enum Suggestion {
    Pass,
    Release,
    Values(Vec<f64>),
    Current,
    Pinned,
}

pub(super) struct Pending {
    session: Session,
    snapshot: Snapshot,
    ticket: Request,
    start: Instant,
}

impl Pending {
    fn new(w: &Workshop) -> Result<Self, String> {
        let mut snapshot = w.project.snapshot()?;
        let mut session = Session::new(
            snapshot.schema.clone(),
            w.project.binding().clone(),
            &snapshot,
            Mode::Shadow,
        )?;
        let ticket = session
            .request(&mut snapshot, 0)?
            .ok_or("No external decision due")?;
        Ok(Self {
            session,
            snapshot,
            ticket,
            start: Instant::now(),
        })
    }
    fn review(mut self, reply: Reply) -> Result<String, String> {
        if self.start.elapsed() > Duration::from_secs(120) {
            return Err("The external review expired".into());
        }
        let raw = bounded(&reply.action)?;
        let d = self.session.reply(&mut self.snapshot, 0, reply)?;
        Ok(format!(
            "External preview · {d:?} · {raw}\nCommands {}\nThe selection remains unchanged.",
            bounded(&self.session.commands())?
        ))
    }
}

impl Workshop {
    fn review_reply(&mut self, p: Pending, reply: Reply) -> Result<String, String> {
        self.proposal = None;
        self.service_review = None;
        let proposal = (p.ticket.input.clone(), reply.action.clone());
        let text = p.review(reply)?;
        self.proposal = Some(proposal);
        Ok(text)
    }
    fn external_target(&self, action: &Response) -> Result<Vec<f64>, String> {
        let binding = self.project.binding();
        let loss = self.project.config.loss;
        if binding.gate.is_some() && loss == train::Loss::CrossEntropy {
            return Err("Use Mse labels for an explicit Pass or Release gate".into());
        }
        match action {
            Response::Values(y) => train::teacher_target(y, loss, None),
            Response::Pass | Response::Release => {
                let gate = binding
                    .gate
                    .ok_or("Map a gate output to record Pass or Release")?;
                let mut y = vec![0.; binding.outputs];
                if matches!(action, Response::Release) {
                    y[gate] = -1.;
                }
                Ok(y)
            }
        }
    }
    pub(super) fn teach_reply(&mut self, episode: u64) -> Result<String, String> {
        let (input, action) = self
            .proposal
            .as_ref()
            .ok_or("Review a new external proposal first")?;
        let target = self.external_target(action)?;
        let msg = self.sample(episode, input.clone(), target)?;
        self.proposal = None;
        Ok(msg)
    }
    pub(super) fn request(&mut self, path: &str) -> Result<String, String> {
        self.proposal = None;
        self.service_review = None;
        self.pending = None;
        let p = Pending::new(self)?;
        let msg = files::write(path, &serde_json::to_vec(&p.ticket).map_err(error)?)?;
        self.pending = Some(p);
        Ok(format!(
            "{msg} · load one matching reply within 120 seconds"
        ))
    }
    pub(super) fn reply(&mut self, path: &str) -> Result<String, String> {
        self.proposal = None;
        self.service_review = None;
        let reply = serde_json::from_slice(&files::read(path, 256 << 10)?).map_err(error)?;
        let p = self.pending.take().ok_or("Export a request first")?;
        self.review_reply(p, reply)
    }

    pub(super) fn service(
        &mut self,
        op: Operation,
        path: &str,
        dir: &std::path::Path,
        stop: &Stop,
    ) -> Result<String, String> {
        self.service_review = None;
        self.proposal = None;
        self.pending = None;
        let cancelled = || stop.cancel.is_cancelled() || *stop.provider.borrow();
        let endpoint = Endpoint::new(
            files::explicit(path)?,
            if matches!(op, Operation::Fit) {
                600_000
            } else {
                10_000
            },
        )?;
        match op {
            Operation::Decide => {
                let head = store::head(dir)?;
                let p = Pending::new(self)?;
                let reply = endpoint.decide(&p.ticket, cancelled)?;
                let action = reply.action.clone();
                let text = self.review_reply(p, reply)?;
                let proof = store::ServicePreview::run(
                    &self.project.snapshot()?,
                    self.project.binding(),
                    action,
                )?;
                self.reviewed = None;
                self.service_review = Some((proof, head));
                Ok(format!(
                    "{text}\nKeep external mapping saves the channels and this reviewed example. Supply a socket again when running."
                ))
            }
            Operation::Fit => {
                let model = endpoint.fit(&self.project.rows, &self.project.config, cancelled)?;
                let msg = self.imported(Task::Verify(model), stop)?;
                Ok(format!(
                    "External fit · assess the result on local examples before Keep.\n{msg}"
                ))
            }
            Operation::Label => {
                let mut examples = endpoint.predict(
                    &self.project.rows,
                    self.project.binding().outputs,
                    cancelled,
                )?;
                let config = self.project.config.clone();
                for (i, r) in examples.iter_mut().enumerate() {
                    r.target = train::teacher_target(
                        &r.target,
                        config.loss,
                        config.masks.get(i).map(Vec::as_slice),
                    )?;
                }
                self.project.set_rows(examples)?;
                self.project.assign(config)?;
                Ok(format!(
                    "External labels · {} examples",
                    self.project.rows.len()
                ))
            }
            Operation::Demonstrate => {
                let p = &self.project.problem;
                p.charge(1)?;
                if self.project.config.loss == train::Loss::CrossEntropy && p.binding.gate.is_some()
                {
                    return Err("Use Mse labels for an explicit Pass or Release gate".into());
                }
                let width = p.binding.outputs + p.binding.senses.len();
                if p.goal.horizon as usize * width > 4_000_000 {
                    return Err("Reduce the external capture horizon".into());
                }
                let mut sim = Simulation::new(p, None)?;
                let mut session = Session::new(sim.schema()?, p.binding.clone(), &sim, Mode::Live)?;
                let start = Instant::now();
                let mut rows = Vec::new();
                let episode = self
                    .project
                    .rows
                    .iter()
                    .map(|r| r.episode)
                    .max()
                    .unwrap_or(0)
                    .checked_add(1)
                    .ok_or("Episode overflow")?;
                for _ in 0..p.goal.horizon {
                    if cancelled() || start.elapsed() > Duration::from_secs(600) {
                        return Err("External demonstration stopped".into());
                    }
                    let t = sim.now();
                    let ticket = session.request(&mut sim, t)?.ok_or("No decision due")?;
                    let reply = endpoint.decide(&ticket, cancelled)?;
                    let target = self.external_target(&reply.action)?;
                    session.reply(&mut sim, t, reply)?;
                    sim.advance()?;
                    rows.push(Example {
                        episode,
                        input: ticket.input,
                        target,
                    });
                }
                session.release(&mut sim)?;
                let state = bounded(&sim.state())?;
                let n = rows.len();
                if self.project.rows.len() + n > 1_000_000 {
                    return Err("Export examples and start a new set".into());
                }
                if !self.project.config.masks.is_empty() {
                    let width = self.project.binding().outputs;
                    self.project
                        .config
                        .masks
                        .extend((0..n).map(|_| vec![true; width]));
                }
                if !self.project.config.splits.is_empty() {
                    self.project
                        .config
                        .splits
                        .insert(episode, train::Split::Train);
                }
                self.project.rows.extend(rows);
                self.project.session = None;
                Ok(format!(
                    "External demonstration · {n} decisions in episode {episode}\nFinal simulated state {state}"
                ))
            }
        }
    }

    pub(super) fn fiote(
        &mut self,
        backend: Option<&Backend>,
        person: &str,
        thread: &str,
        brief: &str,
        stop: &Stop,
    ) -> Result<String, String> {
        self.proposal = None;
        self.service_review = None;
        self.pending = None;
        let pending = Pending::new(self)?;
        if brief.is_empty() || brief.len() > 2048 || pending.ticket.input.len() > 256 {
            return Err("Choose a short instruction and at most 256 values".into());
        }
        let (handle, host) = backend.ok_or("Fiote connection unavailable")?.provider()?;
        let eligible = |model: &super::Model| {
            model
                .shape()
                .is_ok_and(|shape| shape == (pending.ticket.input.len(), pending.ticket.outputs))
                && model.period_ns().is_ok_and(|period| {
                    period.is_none_or(|ns| ns == self.project.binding().period_ns)
                })
        };
        let current = self.project.model.as_ref().filter(|m| eligible(m));
        let pinned = self.other.as_ref().filter(|m| eligible(m));
        let mut allowed = vec!["Pass", "Release"];
        if current.is_some() {
            allowed.push("Current");
        }
        if pinned.is_some() {
            allowed.push("Pinned");
        }
        let prompt = format!(
            r#"Return one JSON action. Choose a string from {} or an object {{"Values":[0.0]}} with exactly {} finite numbers. Current and Pinned each call one local controller on the same observation when offered. Pass adds no command. Release ends the current effect. No tools or file access. This is a private proposal for review. The input in binding order is {}. The instruction is {}."#,
            serde_json::json!(allowed),
            pending.ticket.outputs,
            serde_json::json!(&pending.ticket.input),
            serde_json::json!(brief)
        );
        let mut cancelled = stop.provider.subscribe();
        let answer = handle.block_on(async {
            tokio::select! {
                biased;
                _=cancelled.wait_for(|value|*value)=>Err("Fiote review cancelled".into()),
                _=tokio::time::sleep(Duration::from_secs(120))=>Err("Fiote review expired".into()),
                result=async{
                    let model=host.workspace_model(thread.trim()).await?;
                    let answer=host.workspace_reply_checked(&model,&prompt,&[],None,||async{
                        host.workspace_delegator(person.trim(),&model).await?;
                        if stop.cancel.is_cancelled(){return Err("Review withdrawn".into());}
                        Ok(())
                    }).await?;
                    host.workspace_current(&model).await?;
                    host.workspace_delegator(person.trim(),&model).await?;
                    Ok::<_,String>(answer)
                }=>result
            }
        })?;
        if answer.len() > 128 << 10 || stop.cancel.is_cancelled() {
            return Err("Invalid or withdrawn response".into());
        }
        let ticket = pending.ticket.ticket;
        let (action, source) = match json::<Suggestion>(answer.trim())? {
            Suggestion::Pass => (Response::Pass, "Pass"),
            Suggestion::Release => (Response::Release, "Release"),
            Suggestion::Values(y) => (Response::Values(y), "Proposed values"),
            selection => {
                let (skill, source) = if matches!(selection, Suggestion::Current) {
                    (current, "Current controller")
                } else {
                    (pinned, "Pinned controller")
                };
                let mut policy = skill
                    .ok_or("That controller is unavailable for this mapping")?
                    .prepare()?;
                let mut values = vec![0.; pending.ticket.outputs];
                policy.infer(&pending.ticket.input, &mut values)?;
                (Response::Values(values), source)
            }
        };
        Ok(format!(
            "Fiote · {source}\n{}",
            self.review_reply(pending, Reply { ticket, action })?
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn teaching_requires_review_and_consumes_one_proposal() {
        let mut w = Workshop::default();
        let p = Pending::new(&w).unwrap();
        let ticket = p.ticket.ticket;
        let input = p.ticket.input.clone();
        let reply = Reply {
            ticket,
            action: Response::Values(vec![0.2]),
        };
        w.review_reply(p, reply.clone()).unwrap();
        assert!(w.project.rows.is_empty());
        w.teach_reply(7).unwrap();
        assert_eq!(w.project.rows.len(), 1);
        assert_eq!(w.project.rows[0].episode, 7);
        assert_eq!(w.project.rows[0].input, input);
        assert_eq!(w.project.rows[0].target, vec![0.2]);
        assert!(w.teach_reply(7).is_err());
        let next = Pending::new(&w).unwrap();
        assert!(w.review_reply(next, reply).is_err());
        assert!(w.teach_reply(8).is_err());
        assert_eq!(w.project.rows.len(), 1);
    }

    #[test]
    fn file_review_expires_when_the_observation_contract_changes() {
        let d = tempfile::tempdir().unwrap();
        let request = d.path().join("request.json");
        let answer = d.path().join("reply.json");
        let mut w = Workshop::default();
        w.request(request.to_str().unwrap()).unwrap();
        let request: Request = serde_json::from_slice(&std::fs::read(request).unwrap()).unwrap();
        let reply = Reply {
            ticket: request.ticket,
            action: Response::Values(vec![0.25]),
        };
        std::fs::write(&answer, serde_json::to_vec(&reply).unwrap()).unwrap();
        let mut binding = w.project.binding().clone();
        binding.senses.swap(0, 1);
        w.map(binding).unwrap();
        assert!(w.reply(answer.to_str().unwrap()).is_err());
        assert!(w.teach_reply(1).is_err());
        assert!(w.project.rows.is_empty());
    }

    #[test]
    fn explicit_pass_and_release_do_not_become_zero_torque() {
        let mut w = Workshop::default();
        assert!(w.external_target(&Response::Release).is_err());
        let mut binding = w.project.binding().clone();
        binding.gate = Some(binding.outputs);
        binding.outputs += 1;
        w.map(binding).unwrap();
        assert_eq!(w.external_target(&Response::Pass).unwrap(), vec![0., 0.]);
        assert_eq!(
            w.external_target(&Response::Release).unwrap(),
            vec![0., -1.]
        );
        assert_eq!(
            w.external_target(&Response::Values(vec![0., 1.])).unwrap(),
            vec![0., 1.]
        );
    }
}
