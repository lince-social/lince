//! One supervisor per Cell. Bindings are scoped to a principal, never to the
//! window that happened to create them. Only the owner can commit a change.
mod activation;
mod archive;
#[cfg(target_os = "linux")]
pub mod bridge;
mod composition;
mod coverage;
mod decisions;
#[cfg(target_os = "linux")]
mod lab;
#[cfg(not(target_os = "linux"))]
#[path = "geist/portable.rs"]
mod lab;
mod owners;
mod providers;
pub(crate) mod services;

use archive::{Head, Private, Status, Trace, digest};
use engine::{
    Engine, EngineError,
    karma_geist::{self, Invocation},
};
use nucleus::geist::{Call, Change, Draft, Fields, Frame, Request, Resolved, Revision, Runtime};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};

fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn now() -> i64 {
    nucleus::execution::now().timestamp_millis()
}

pub(crate) struct Host {
    changed: tokio::sync::Notify,
    root: PathBuf,
    cell: String,
    resources: lab::Resources,
}

pub fn install(engine: &Arc<Engine>, cell_uid: String, root: PathBuf) -> Result<(), String> {
    prepare(engine, cell_uid, root).map(drop)
}

pub(crate) fn prepare(
    engine: &Arc<Engine>,
    cell_uid: String,
    root: PathBuf,
) -> Result<Arc<Host>, String> {
    let host = Arc::new(Host {
        root,
        cell: cell_uid,
        resources: lab::Resources::new(engine),
        changed: Default::default(),
    });
    engine.install_geist(host.clone())?;
    engine.set_karma_geist_host(host.clone());
    Ok(host)
}

struct Context<'a> {
    host: &'a Host,
    engine: &'a Engine,
    actor: Option<&'a str>,
    store: Private,
}

impl Host {
    fn context<'a>(
        &'a self,
        engine: &'a Engine,
        actor: Option<&'a str>,
    ) -> Result<Context<'a>, String> {
        Ok(Context {
            host: self,
            engine,
            actor,
            store: Private::new(&self.root, actor)?,
        })
    }
}

impl Context<'_> {
    async fn validate(&self, draft: &Draft) -> Result<String, String> {
        draft.validate()?;
        if nucleus::json::encoded_len(draft).map_err(error)? > 4 << 20 {
            return Err("Keep large artifacts outside the draft".into());
        }
        for a in &draft.actions {
            if a.call.owner == "geist"
                && a.slots.keys().any(|p| {
                    !(a.call.member == "invoke" && (p == "/event" || p.starts_with("/event/")))
                        && !(a.call.member == "install" && p.starts_with("/draft/"))
                })
            {
                return Err("Choose a fixed behavior and review policy".into());
            }
            if a.call.owner == "engine"
                && a.slots.keys().any(|p| {
                    p == "/action"
                        || matches!(p.as_str(), "/target" | "/subject" | "/uid" | "/record")
                            && !a.call.subject.is_empty()
                })
            {
                return Err("A model may not rewrite a pinned operation or subject".into());
            }
            owners::check(self.engine, self.actor, &a.call).await?;
        }
        let dependency = self.store.runtime_key(&draft.runtime)?;
        digest(&(&self.host.cell, self.actor, draft, dependency))
    }

    async fn install(&self, draft: Draft, replace: Option<Revision>) -> Result<Value, String> {
        self.validate(&draft).await?;
        let uid = replace
            .as_ref()
            .map(|r| r.uid.clone())
            .unwrap_or_else(|| nucleus::new_uid("geist"));
        let _lock = self.store.lock(&uid)?;
        let (revision, sequence) = if let Some(ref previous) = replace {
            let mut old = self.store.get(previous)?;
            old.invalidate(Status::Released)?;
            self.store.save(&old)?;
            self.host.changed.notify_one();
            owners::release(self.engine, self.actor, &old).await?;
            (
                previous
                    .revision
                    .checked_add(1)
                    .ok_or("Revision exhausted")?,
                old.sequence,
            )
        } else {
            (1, 0)
        };
        let binding = Revision { uid, revision };
        let head = Head {
            binding: binding.clone(),
            memory: draft.initial.clone(),
            draft,
            status: Status::Inert,
            epoch: 1,
            sequence,
            model: vec![],
            grant: None,
            pending: None,
        };
        archive::write(
            &self
                .store
                .folder(&binding.uid)
                .join(format!("draft-{revision}.json")),
            &head.draft,
        )?;
        self.store.save(&head)?;
        Ok(head.summary())
    }

    async fn change(&self, id: Revision, change: Change) -> Result<Value, String> {
        let _lock = self.store.lock(&id.uid)?;
        let mut h = self.store.get(&id)?;
        match change {
            Change::Enable | Change::Resume => {
                if change == Change::Resume && h.status != Status::Paused {
                    return Err("Pause the binding before resuming".into());
                }
                if h.status == Status::Enabled {
                    return Err("Already enabled".into());
                }
                let grant = self.validate(&h.draft).await?;
                let reads = owners::sample(self.engine, self.actor, &h.draft).await?;
                h.invalidate(Status::Enabled)?;
                h.grant = Some(grant);
                self.arm(&h, &reads)?;
                self.store.save(&h)?;
            }
            _ => {
                let status = match change {
                    Change::Pause if h.status == Status::Enabled => Status::Paused,
                    Change::Disable => Status::Inert,
                    Change::Release => Status::Released,
                    Change::Remove => Status::Removed,
                    _ => return Err("Only an enabled behavior can be paused".into()),
                };
                h.invalidate(status)?;
                if status != Status::Paused {
                    h.model.clear();
                    h.memory.clone_from(&h.draft.initial);
                }
                self.store.save(&h)?;
                self.host.changed.notify_one();
                owners::release(self.engine, self.actor, &h).await?;
            }
        }
        self.host.changed.notify_one();
        Ok(h.summary())
    }
}

#[async_trait::async_trait]
impl engine::geist::Host for Host {
    async fn request(
        &self,
        engine: &Engine,
        actor: Option<&str>,
        request: Request,
    ) -> Result<Value, String> {
        use Request::*;
        let ctx = self.context(engine, actor)?;
        if let Some((agent, thread)) = engine::operation_origin::current_fiote() {
            ctx.permit_assistant(&agent, &thread, &request)?;
        }
        match request {
            #[cfg(not(target_os = "linux"))]
            Describe {
                owner: Some(owner),
                member,
            } if owner == "laboratory" && ctx.store.endpoint("laboratory").is_ok() => {
                ctx.worker(json!({"do":"describe","owner":"laboratory","member":member}))
                    .await
            }
            Describe { owner, member } => owners::describe(engine, actor, owner, member).await,
            Discover { owner, query } => owners::discover(engine, actor, owner, query).await,
            Coverage => coverage::report(engine, actor).await,
            Read { call } => owners::read(engine, actor, &call).await,
            Offer { call, write } => owners::offer(engine, actor, call, write).await,
            Validate { draft } => {
                let seal = ctx.validate(&draft).await?;
                let reads = owners::sample(engine, actor, &draft).await?;
                Ok(json!({"signature":seal,"reads":reads}))
            }
            Preview { draft, event } => ctx.preview(*draft, event).await,
            Install { draft, replace } => ctx.install(*draft, replace).await,
            Change { binding, change } => ctx.change(binding, change).await,
            Invoke {
                binding,
                ticket,
                event,
                review,
            } => {
                if ticket.starts_with("karma:")
                    || ticket.starts_with("wake:")
                    || (ticket.starts_with("child:") && !composition::delegated())
                {
                    return Err("Reserved ticket namespace".into());
                }
                ctx.invoke(binding, ticket, event, review, None)
                    .await
                    .map(|t| json!(t))
            }
            Review {
                binding,
                ticket,
                accept,
            } => ctx.review(binding, ticket, accept).await,
            Reconcile {
                binding,
                ticket,
                applied,
                evidence,
            } => ctx.reconcile(binding, ticket, applied, evidence),
            List => ctx.store.list(),
            Inspect { binding } => {
                let h = ctx.store.get(&binding)?;
                let mut value = serde_json::to_value(&h).map_err(error)?;
                value["activation"] = ctx.activity(&h)?;
                Ok(value)
            }
            History { binding, after } => ctx.store.history(&ctx.store.get(&binding)?, after),
            Replay { binding, ticket } => ctx.replay(&binding, &ticket),
            Provider { name, socket } => ctx.provider(None, name, socket).await,
            ProviderFor {
                person,
                name,
                socket,
            } => ctx.provider(Some(person), name, socket).await,
            Train {
                operation,
                provider,
            } => ctx.train(operation, provider).await,
            Model { task } => ctx.model(task).await,
            Site { branch, operation } => ctx.site(branch, operation).await,
            Connect {
                program,
                template,
                target,
                binding,
            } => {
                if let Some(reference) = &binding {
                    reference.validate()?;
                    let h = ctx.store.get(&Revision {
                        uid: reference.uid.clone(),
                        revision: reference.revision,
                    })?;
                    if !h.draft.karma.contains(&program) {
                        return Err("Grant this Program in the binding".into());
                    }
                }
                engine
                    .bind_karma_geist(actor, &program, &template, &target, binding)
                    .await
                    .map_err(error)?;
                Ok(json!({"program":program,"template":template,"target":target}))
            }
            Trigger { program, ticket } => engine
                .trigger_karma_program(actor, &program, &ticket)
                .await
                .map(Value::String)
                .map_err(error),
        }
    }
}

#[async_trait::async_trait]
impl karma_geist::Host for Host {
    fn can_recover(&self, request: &Invocation) -> bool {
        if self.cell != request.cell {
            return false;
        }
        let Ok(store) = Private::new(&self.root, request.actor.as_deref()) else {
            return false;
        };
        let id = Revision {
            uid: request.binding.uid.clone(),
            revision: request.binding.revision,
        };
        matches!(store.trace(&id,&format!("karma:{}",request.id)),Ok(Some(t)) if matches!(t.status.as_str(),"passed"|"committed"|"proposed"))
    }
    async fn invoke(
        &self,
        engine: &Engine,
        request: &Invocation,
    ) -> Result<karma_geist::Reply, EngineError> {
        use nucleus::karma::GeistOperation;
        let fail = EngineError::Consequence;
        if request.cell != self.cell {
            return Err(fail("Invocation belongs to another Cell".into()));
        }
        engine.revalidate_karma_geist(request).await?;
        let ctx = self
            .context(engine, request.actor.as_deref())
            .map_err(fail)?;
        let id = Revision {
            uid: request.binding.uid.clone(),
            revision: request.binding.revision,
        };
        let h = ctx.store.get(&id).map_err(fail)?;
        if !h.draft.karma.contains(&request.rule) {
            return Err(EngineError::Forbidden(
                "This Rule has no grant for the binding".into(),
            ));
        }
        let ticket = format!("karma:{}", request.id);
        match request.binding.operation {
            GeistOperation::Stop => {
                if request.binding.review {
                    return Err(fail(
                        "Use the operator's Pause control for a reviewed stop".into(),
                    ));
                }
                if h.status == Status::Enabled {
                    ctx.change(id, Change::Pause).await.map_err(fail)?;
                }
                return Ok(karma_geist::Reply {
                    receipt: ticket,
                    value: None,
                    confidence_ppm: None,
                });
            }
            GeistOperation::Experiment | GeistOperation::Train
                if !h.draft.actions.iter().any(|a| a.call.owner == "laboratory") =>
            {
                return Err(fail("Choose a binding with a Laboratory job".into()));
            }
            _ => {}
        }
        if request.binding.signal.is_some() && !h.draft.actions.is_empty() {
            return Err(fail("A Signal producer must be observation-only".into()));
        }
        let event = json!({"inputs":request.inputs,"target":request.target,"rule":request.rule,
            "generation":request.generation,"occurrence":request.occurrence,"operation":request.binding.operation});
        let t = ctx
            .invoke(id, ticket, event, request.binding.review, Some(request))
            .await
            .map_err(fail)?;
        let value = if request.binding.signal.is_some() {
            Some(decisions::decimal(&t.decision.result).map_err(fail)?)
        } else {
            None
        };
        Ok(karma_geist::Reply {
            receipt: t.ticket,
            value,
            confidence_ppm: t.decision.confidence_ppm,
        })
    }
}

/// The command-line product has no Content dependency on a headless host.
#[cfg(target_os = "linux")]
pub fn bounded_worker() -> std::process::ExitCode {
    lince_worker::child::main_with(lince_laboratory::METHODS)
}

impl Context<'_> {
    fn permit_assistant(&self, agent: &str, thread: &str, request: &Request) -> Result<(), String> {
        use Request::*;
        let denied = || "The operator must grant this action in Laboratory".to_string();
        match request {
            Provider { .. }
            | ProviderFor { .. }
            | Change { .. }
            | Review { .. }
            | Reconcile { .. }
            | Connect { .. }
            | Trigger { .. }
            | Install {
                replace: Some(_), ..
            } => Err(denied()),
            Preview { draft, .. }
                if matches!(
                    draft.runtime,
                    Runtime::Structured { .. } | Runtime::Service { .. }
                ) =>
            {
                Err(denied())
            }
            Train {
                provider,
                operation,
            } if provider.is_some() || operation.get("Delete").is_some() => Err(denied()),
            Site { operation, .. }
                if matches!(
                    operation.get("do").and_then(Value::as_str),
                    Some("keep" | "undo")
                ) =>
            {
                Err(denied())
            }
            Invoke { binding, .. }
            | History { binding, .. }
            | Inspect { binding }
            | Replay { binding, .. } => {
                let head = self.store.get(binding)?;
                if !head
                    .draft
                    .fiotes
                    .iter()
                    .any(|name| name == agent || name == thread)
                {
                    return Err(denied());
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}
