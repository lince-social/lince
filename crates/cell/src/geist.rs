//! One supervisor per Cell. Bindings are scoped to a principal, never to the
//! window that happened to create them. Only the owner can commit a change.
mod activation;
mod archive;
#[cfg(all(feature = "measure", target_os = "linux"))]
pub mod metering;
#[cfg(target_os = "linux")]
pub mod bridge;
mod composition;
mod coverage;
mod decisions;
mod graph;
mod events;
#[cfg(test)]
mod event_tests;
#[cfg(target_os = "linux")]
mod lab;
#[cfg(not(target_os = "linux"))]
#[path = "geist/portable.rs"]
mod lab;
mod lifecycle;
mod rules;
mod owners;
mod subscription;
mod providers;
mod remote;
pub(crate) mod services;
mod training;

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
    scheduler: activation::Counters,
    retired: tokio::sync::watch::Sender<()>,
    root: PathBuf,
    cell: String,
    resources: lab::Resources,
    discovery: coverage::mixed::Cursors,
    #[cfg(all(target_os = "linux", any(debug_assertions, feature = "placement-test")))]
    site_test_worker: std::sync::OnceLock<PathBuf>,
    graphs: graph::Cache,
    events: events::Index,
}

pub fn install(engine: &Arc<Engine>, cell_uid: String, root: PathBuf) -> Result<(), String> {
    prepare(engine, cell_uid, root).map(drop)
}

/// Mounted Interface tests use a Rust test harness with no worker entry point.
/// Install a fresh private Cell and select its Site worker exactly once.
#[cfg(all(target_os = "linux", any(debug_assertions, feature = "placement-test")))]
#[doc(hidden)]
pub fn install_for_site_test(
    engine: &Arc<Engine>, cell_uid: String, root: PathBuf, worker: PathBuf,
) -> Result<(), String> {
    let worker = worker.canonicalize().map_err(error)?;
    if !worker.is_file() { return Err("Choose a prebuilt Site worker".into()); }
    prepare(engine, cell_uid, root)?.site_test_worker.set(worker)
        .map_err(|_| "A test worker was already installed".into())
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
        discovery: Default::default(),
        #[cfg(all(target_os = "linux", any(debug_assertions, feature = "placement-test")))]
        site_test_worker: Default::default(),
        graphs: Default::default(),
        events: Default::default(),
        changed: Default::default(),
        scheduler: Default::default(),
        retired: tokio::sync::watch::channel(()).0,
    });
    host.restore_events()?;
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

// An Engine subject may live directly in args instead of Call.subject.
// Match whole pointer segments, including replacement of a selector's parent.
// Native owners still check the values, revisions and request identities.
fn engine_selector(member: &str, path: &str) -> bool {
    let mut keys = path.split('/').skip(1);
    match (member, keys.next()) {
        (_, Some("action" | "target" | "subject" | "record" | "uid"))
        | ("set-record-stock-limit", Some("person"))
        | ("canvas", Some("canvas")) => true,
        // A group is keyed by Record UID. Only the amounts are parameters.
        ("add-quantity-group-exact", Some("changes")) => keys.next().is_none(),
        ("canvas", Some("request")) => match keys.next() {
            None | Some("operation" | "workspace" | "placement") => true,
            // Scene operations carry document and object handles. Move's
            // displacement is the value, including its individual axes.
            Some("query") => !matches!(
                (keys.next(), keys.next(), keys.next()),
                (Some("edit"), Some("operation"), Some("metres"))
            ),
            Some("mutation") => match keys.next() {
                None | Some("operation" | "placement" | "placements" | "workspace"
                    | "copy" | "group" | "receipt" | "records") => true,
                Some("members") => matches!(keys.nth(1), None | Some("room" | "parent")),
                Some("changes") => match keys.nth(1) {
                    None | Some("change" | "part" | "id" | "members") => true,
                    Some("behavior" | "link") => keys.next() != Some("enabled"),
                    Some("definition") => keys.next() != Some("size"),
                    Some("edit") => matches!(keys.next(), None | Some("parent" | "layout_parent")),
                    Some("component") => keys.next() != Some("settings"),
                    _ => false,
                },
                Some("component") => keys.next() != Some("settings"),
                Some("metadata") => match keys.next() {
                    None => true,
                    Some("room_member") => matches!(keys.next(), None | Some("room" | "parent")),
                    Some("binding") => matches!(keys.next(), None | Some("anchor")),
                    _ => false,
                },
                _ => false,
            },
            _ => false,
        },
        _ => false,
    }
}

fn validate_engine_selection(call: &Call) -> Result<(), String> {
    // Engine resolves a slug on each use. For a saved write that can run
    // without another review, the user must have selected a stable Record.
    // The owner still resolves each UID and checks access at execution.
    let uid = |s: &str| nucleus::valid_uid(s.trim_start_matches('@'), "r");
    let selected = |field: &str| {
        if call.subject.is_empty() {
            call.args[field].as_str().is_some_and(uid)
        } else {
            uid(&call.subject)
        }
    };
    let stable = match call.member.as_str() {
        "set-quantity" | "set-quantity-exact" | "add-quantity" | "add-quantity-exact"
        | "present-component" => selected("target"),
        "transition-record" => selected("subject"),
        "set-record-stock-limit" => selected("record") && call.args["person"].as_str().is_some_and(uid),
        "add-quantity-group-exact" => call.args["changes"].as_object()
            .is_some_and(|changes| changes.keys().all(|key| uid(key))),
        "canvas" => {
            // The only connected Canvas can change between invocations.
            // Preserve implicit selection for inspection and direct interaction.
            if !call.args["canvas"].as_str().is_some_and(|id| nucleus::valid_uid(id, "canvas"))
                && serde_json::from_value::<nucleus::canvas::Request>(call.args["request"].clone())
                    .map_err(error)?.is_mutation()
            {
                return Err("Choose a fixed Canvas UID for a saved mutation".into());
            }
            true
        }
        _ => true,
    };
    if !stable {
        return Err(format!("Resolve each target of {} to its Record UID before saving. A slug can be reassigned.", call.member));
    }
    Ok(())
}

impl Context<'_> {
    fn retire(&self, binding: &Revision) {
        self.host.retired.send_replace(());
        self.host.resources.retire(self.actor, binding);
        self.host.graphs.retire(self.actor, binding);
        if self.actor.is_none() { self.host.events.remove(binding); }
    }

    async fn validate(&self, draft: &Draft) -> Result<String, String> {
        self.validate_access(draft, true).await
    }

    async fn validate_access(&self, draft: &Draft, preflight:bool) -> Result<String, String> {
        draft.validate_routes()?;
        if nucleus::json::encoded_len(draft).map_err(error)? > 4 << 20 {
            return Err("Keep large artifacts outside the draft".into());
        }
        if let Runtime::Graph(graph) = &draft.runtime {
            self.host.graphs.prepare(self.actor, draft, graph)?;
            events::contracts(self.engine, draft, graph)?;
            for node in graph.nodes.values() {
                if let nucleus::geist::graph::Processor::Command { uid, revision, host } = &node.processor {
                    self.engine.validate_geist_command(self.actor, uid, *revision, host).await.map_err(error)?;
                }
            }
        }
        for a in &draft.actions {
            if a.call.owner == "geist" && a.call.member == "invoke"
                && !a.slots.is_empty() && matches!(&draft.runtime, Runtime::Graph(g) if !g.retain)
            {
                // Child tickets have their own durable history. An ephemeral
                // input must not silently become a retained nested event.
                let binding = serde_json::from_value(a.call.args["binding"].clone()).map_err(error)?;
                let child = self.store.get(&binding)?;
                if !matches!(&child.draft.runtime, Runtime::Graph(g) if !g.retain) {
                    return Err("Pass private event fields only to a child without input retention".into());
                }
            }
            if a.call.owner == "geist"
                && a.slots.keys().any(|p| {
                    !(a.call.member == "invoke" && (p == "/event" || p.starts_with("/event/")))
                        && !(a.call.member == "install" && p.starts_with("/draft/"))
                })
            {
                return Err("Choose a fixed behavior and review policy".into());
            }
            if a.call.owner == "engine" {
                if a.slots.keys().any(|path| engine_selector(&a.call.member, path)) {
                    return Err("A model may not rewrite a pinned operation or subject".into());
                }
                validate_engine_selection(&a.call)?;
            }
            if a.call.owner=="desktop" && a.call.member=="media/start" && !a.slots.is_empty() {
                return Err("Fix the media source and grants before authorization".into());
            }
            if a.call.owner == "laboratory"
                && a.slots.keys().any(|path| {
                    let fixed = |p: &str| {
                        path == p
                            || path
                                .strip_prefix(p)
                                .is_some_and(|tail| tail.starts_with('/'))
                    };
                    match a.call.member.as_str() {
                        "train" => fixed("/provider"),
                        "model" => {
                            fixed("/provider")
                                || fixed("/infer_artifact")
                                || fixed("/controller")
                                || path == "/study"
                                || fixed("/study/method")
                                || fixed("/study/trust_local")
                        }
                        "study" => fixed("/method") || fixed("/trust_local"),
                        _ => false,
                    }
                })
            {
                return Err(
                    "Choose the Laboratory deployment, provider, method and enforcement before granting access".into(),
                );
            }
            if preflight { owners::check_action(self.engine, self.actor, &a.call, a).await?; }
        }
        self.grant_key(draft)
    }

    fn grant_key(&self, draft: &Draft) -> Result<String, String> {
        let dependency = self.store.runtime_key(&draft.runtime)?;
        let grant = digest(&(&self.host.cell, self.actor, draft, dependency))?;
        let mut attachments = Fields::new();
        for call in draft
            .reads
            .values()
            .chain(draft.actions.iter().map(|a| &a.call))
            .filter(|c| c.owner == "laboratory")
        {
            #[cfg(target_os = "linux")]
            match call.member.as_str() {
                "train" => {
                    if let Some(name) = call.args["provider"].as_str() {
                        attachments
                            .insert(format!("trainer/{name}"), self.store.provider_key(name)?);
                    }
                }
                "model" => {
                    if let Some(runtime) = call.args.get("infer_artifact") {
                        let runtime: Runtime =
                            serde_json::from_value(runtime.clone()).map_err(error)?;
                        attachments.insert(
                            format!("inference/{}", digest(&runtime)?),
                            self.store.runtime_key(&runtime)?,
                        );
                    }
                }
                _ => {}
            }
            #[cfg(not(target_os = "linux"))]
            {
                let _ = call;
                attachments.insert(
                    "laboratory".to_owned(),
                    self.store.provider_key("laboratory")?,
                );
            }
        }
        if attachments.is_empty() {
            Ok(grant)
        } else {
            digest(&(grant, attachments))
        }
    }

    async fn install(&self, draft: Draft, replace: Option<Revision>) -> Result<Value, String> {
        self.publish_revision(draft,replace,None).await
    }

    async fn publication_key(&self, previous:&Head, draft:&Draft, grant:&str)->Result<String,String>{
        let endpoints=owners::Endpoints::resolve(self.engine,self.actor,draft,None).await?;
        endpoints.current(self.engine)?;
        digest(&("geist.approval.v2",&previous.binding,previous.epoch,&previous.rules,grant,&endpoints))
    }

    async fn revision_plan(&self, binding:&Revision, draft:&Draft)->Result<Value,String>{
        let old=self.store.get(binding)?;
        let grant=self.validate(draft).await?;
        let approval=self.publication_key(&old,draft,&grant).await?;
        let previous=&old.draft;
        let plans=self.uses(binding).await?;
        Ok(json!({"binding":binding,"current_status":old.status,"approval":approval,
            "changed":{"actions":previous.actions!=draft.actions,"observations":previous.reads!=draft.reads,
                "runtime":previous.runtime!=draft.runtime,"deadline":previous.budget_ms!=draft.budget_ms,
                "activation":previous.wake!=draft.wake,"karma":previous.karma!=draft.karma,"fiotes":previous.fiotes!=draft.fiotes},
            "affected":plans,"migrate_state":false,"starts_enabled":false,
            "plan":nucleus::geist::graph::explain(draft)?}))
    }

    async fn publish_revision(&self, draft:Draft, replace:Option<Revision>, approval:Option<&str>)
        -> Result<Value,String> {
        let grant=self.validate(&draft).await?;
        let uid = replace
            .as_ref()
            .map(|r| r.uid.clone())
            .unwrap_or_else(|| nucleus::new_uid("geist"));
        let previous=replace.as_ref().map(|r|self.store.get(r)).transpose()?;
        if approval.is_none() && previous.as_ref().is_some_and(|p|
            matches!(p.draft.runtime,Runtime::Graph(_)) || matches!(draft.runtime,Runtime::Graph(_))) {
            return Err("Compare the saved and proposed behavior before changing a shared connection".into());
        }
        let revision=previous.as_ref().map_or(Ok(1),|old|
            old.binding.revision.checked_add(1).ok_or("Revision exhausted"))?;
        let sequence=previous.as_ref().map_or(0,|old|old.sequence);
        let binding = Revision { uid, revision };
        let mut head = Head {
            progress: Default::default(),
            rules: Default::default(),
            binding: binding.clone(),
            memory: draft.initial.clone(),
            draft,
            status: Status::Inert,
            epoch: 1,
            sequence,
            model: vec![],
            grant: None,
            pending: None,
            endpoints: Default::default(),
            started_by: None,
        };
        // Warm and validate before withdrawing any current authorization.
        // The new revision has no authority until deliberately enabled.
        if previous.is_some() {
            self.prepare_graph(&head).await?;
            #[cfg(target_os="linux")]
            if matches!(head.draft.runtime, Runtime::Model{..}) {
                self.prepare_numeric(&head.draft.runtime,head.draft.budget_ms.max(5000)).await?;
            }
        }
        let _lock=self.store.lock(&binding.uid)?;
        let mut prior=replace.as_ref().map(|r|self.store.get(r)).transpose()?;
        if let Some(old)=prior.as_ref() {
            if let Some(approval)=approval && self.publication_key(old,&head.draft,&grant).await?!=approval {
                return Err("Approval expired. Compare the current revision again".into());
            }
            if old.pending.as_ref().is_some_and(|t|self.store.trace(&old.binding,t)
                .ok().flatten().is_none_or(|t|t.unresolved().is_some() ||
                    !matches!(t.status.as_str(),"evaluating"|"proposed"|"prepared"))) {
                return Err("Reconcile the previous owner effect before replacing it".into());
            }
            head.sequence=old.sequence;
        }
        if self.grant_key(&head.draft)?!=grant {return Err("Provider changed during preparation".into());}
        archive::write(&self.store.folder(&binding.uid).join(format!("draft-{revision}.json")),&head.draft)?;
        // A reader sees one complete head. Stale replies cannot address a
        // different revision while retire wakes any outstanding providers.
        self.store.save(&head)?;
        let mut result=head.summary();
        if let Some(old)=prior.as_mut() {
            self.retire(&old.binding);
            self.host.reschedule(self.actor,&old.binding);
            if let Err(reason)=self.store.withdraw(old) { result["withdrawal"]=json!(reason); }
            if let Err(reason)=owners::release(self.engine,self.actor,old).await {
                result["release"]=json!({"status":"incomplete","reason":reason});
            }
        }
        Ok(result)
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
                if h.pending.is_some() {
                    return Err("Reconcile the previous owner effect before enabling".into());
                }
                h.endpoints =
                    owners::Endpoints::resolve(self.engine, self.actor, &h.draft, None).await?;
                let grant = self.validate(&h.draft).await?;
                self.prepare_graph(&h).await?;
                let reads = owners::sample(self.engine, self.actor, &h.draft).await?;
                h.endpoints.current(self.engine)?;
                h.invalidate(Status::Enabled)?;
                h.grant = Some(grant);
                if let Runtime::Graph(g) = &h.draft.runtime {
                    for (name,state) in &g.state {
                        if state.reset_on_resume { h.memory.insert(name.clone(), h.draft.initial[name].clone()); }
                    }
                    if let Some(trigger) = &g.trigger {
                        if self.actor.is_some() || !reads[&trigger.source]["events"].as_array()
                            .is_some_and(|all|all.iter().any(|name|name == trigger.event.as_str())) {
                            return Err("This source does not offer the selected native event".into());
                        }
                        self.store.prepare_events(&id)?;
                    }
                }
                self.arm(&h, &reads)?;
                // Reserve the event route before granting authority. A racing
                // capture must still match the persisted epoch to run.
                if self.actor.is_none() { self.host.events.register(&h)?; }
                if let Err(reason) = self.store.save(&h) {
                    if self.actor.is_none() { self.host.events.remove(&id); }
                    return Err(reason);
                }
            }
            _ => {
                let status = match change {
                    Change::Pause if h.status == Status::Enabled => Status::Paused,
                    Change::Disable => Status::Inert,
                    Change::Release => Status::Released,
                    Change::Remove => Status::Removed,
                    _ => return Err("Only an enabled behavior can be paused".into()),
                };
                self.store.withdraw(&mut h)?;
                let interrupted = h.pending.take();
                if interrupted.is_some() && status == Status::Removed {
                    return Err("Reconcile the previous owner effect before removing it".into());
                }
                h.invalidate(status)?;
                h.pending = interrupted;
                if status != Status::Paused {
                    h.model.clear();
                    h.memory.clone_from(&h.draft.initial);
                }
                self.store.save(&h)?;
                self.retire(&h.binding);
                self.host.reschedule(self.actor,&h.binding);
                owners::release(self.engine, self.actor, &h).await?;
            }
        }
        if h.status==Status::Enabled && h.draft.wake.is_some() {
            self.host.reschedule(self.actor,&h.binding);
        }
        Ok(h.summary())
    }
}

#[async_trait::async_trait]
impl engine::geist::Host for Host {
    fn listens(&self, subject:&str) -> bool { self.events.interested(subject) }
    async fn dispatch_event(&self, engine: &Engine, event: engine::geist::NativeEvent) -> Result<Value,String> {
        self.deliver_gesture(engine, event).await
    }
    async fn request(
        &self,
        engine: &Engine,
        actor: Option<&str>,
        request: Request,
    ) -> Result<Value, String> {
        use Request::*;
        let ctx = self.context(engine, actor)?;
        training::check_arguments(&request)?;
        #[cfg(target_os = "linux")]
        if let Some(result) = bridge::authorize(&ctx, &request).await? {
            return Ok(result);
        }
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
            Discover { owner, query } if owner == "native" && query.get("mixed").is_some() =>
                coverage::mixed::page(&ctx, query).await,
            Discover { owner, query } => owners::discover(engine, actor, owner, query).await,
            Coverage => coverage::report(engine, actor).await,
            RegisterOwner { attachment, declaration } => {
                coverage::operator(actor)?;
                let owner = declaration.owner.clone();
                coverage::idle(&ctx, &owner)?;
                let attachment = engine.behaviors.register_declaration(&attachment, *declaration).await?;
                Ok(json!({"owner":owner,"attachment":attachment,"registered":true}))
            }
            WithdrawOwner { owner, attachment } => {
                coverage::operator(actor)?;
                coverage::idle(&ctx, &owner)?;
                engine.behaviors.withdraw_declaration(&owner, &attachment)?;
                Ok(json!({"owner":owner,"withdrawn":true}))
            }
            Uses { binding } => ctx.uses(&binding).await,
            OutputSignal { binding, slug, head, ttl_ms, minimum_confidence_ppm, unit, draft, output, arguments } =>
                ctx.output_signal(binding,slug,head,ttl_ms,minimum_confidence_ppm,unit,draft,output,arguments).await,
            Rule { binding,condition,threshold,target,operation,review,ticket,inputs } =>
                ctx.create_rule(binding,condition,threshold,target,operation,review,ticket,inputs).await,
            LinkRule { binding,rule,revision,allow } => ctx.link_rule(&binding,&rule,revision,allow).await,
            #[cfg(not(target_os="linux"))]
            Read { call } if lab::is_kernel(&call) => ctx.kernel(call).await,
            Read { call } => owners::read(engine, actor, &call).await,
            Offer { call, write } => owners::offer(engine, actor, call, write).await,
            Plan { draft } => nucleus::geist::graph::explain(&draft),
            Rehearse { draft, snapshot } => nucleus::geist::graph::rehearse(&draft, *snapshot),
            RevisionPlan { binding, draft } => ctx.revision_plan(&binding,&draft).await,
            Switch { binding, draft, approval } => ctx.publish_revision(*draft,Some(binding),Some(&approval)).await,
            Find { query, status, selection } => {
                if query.len()>256 {return Err("Use a shorter search".into());}
                let term=query.to_lowercase();
                if let Some(selection) = selection {
                    // Capture task-local authority before leaving the request
                    // executor. Archive I/O never runs on the input dispatcher.
                    let origin = engine::operation_origin::current_fiote();
                    let store = ctx.store.clone();
                    return tokio::task::spawn_blocking(move || {
                        store.for_subject(origin, &selection, &term, status.as_deref())
                    }).await.map_err(error)?;
                }
                let mut list=ctx.store.list()?;
                if let Some(items)=list.as_array_mut() {
                    items.retain(|item|status.as_ref().is_none_or(|s|item["status"]==s.as_str())
                        && [&item["name"],&item["binding"]["uid"]].iter()
                            .any(|v|v.as_str().is_some_and(|s|s.to_lowercase().contains(&term))));
                }
                Ok(list)
            }
            Migrate { draft, mapping } => {
                let updated=nucleus::geist::graph::migrate(&draft,*mapping)?;
                Ok(json!({"draft":updated,"plan":nucleus::geist::graph::explain(&updated)?,
                    "enabled":false,"applied":false}))
            }
            ImportBinding { document } => {
                let draft = nucleus::geist::graph::import(document.as_bytes())?;
                Ok(json!({"draft":draft, "plan":nucleus::geist::graph::explain(&draft)?,"enabled":false}))
            }
            Retarget { draft, role, members } => {
                let Runtime::Graph(g) = &draft.runtime else { return Err("Choose a graph to retarget".into()) };
                let updated = g.role_revision(&role,members,&draft)?;
                Ok(json!({"draft":updated,"plan":nucleus::geist::graph::explain(&updated)?,"enabled":false}))
            }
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
                if ticket.starts_with("event:") || ticket.starts_with("karma:")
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
            Redeliver { binding, ticket, evidence } => ctx.redeliver(binding, ticket, evidence).await,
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
                if actor.is_none() && !engine::operation_origin::is_fiote() {
                    value["scheduler"] = self.scheduler.report();
                }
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
        if !h.permits(request) {
            return Err(EngineError::Forbidden(
                "This Rule has no grant for the binding".into(),
            ));
        }
        let ticket = format!("karma:{}", request.id);
        if request.binding.epoch.is_some_and(|expected| h.epoch != expected)
            && ctx.store.trace(&id, &ticket).map_err(fail)?.is_none() {
            return Err(fail("The requested activation generation has retired".into()));
        }
        if matches!(request.origin, store::karma::geist::Origin::Operand { .. }) {
            let pure = match &h.draft.runtime {
                Runtime::Rule | Runtime::Model { .. } => true,
                Runtime::Graph(g) => g.retain && g.signals.is_empty() && g.channel.is_none() && g.trigger.is_none() && g.nodes.values().all(|n|
                    n.processor.observation_only()),
                _ => false,
            };
            if !pure || !h.draft.actions.is_empty() || !h.draft.memory.is_empty()
                || !h.draft.initial.is_empty() || !h.model.is_empty() {
                return Err(fail("Fresh operands require a read-only stateless calculation".into()));
            }
        }
        match request.binding.operation {
            GeistOperation::Experiment | GeistOperation::Train
                if !h
                    .draft
                    .actions
                    .iter()
                    .any(|a| lifecycle::performs(&a.call, request.binding.operation)) =>
            {
                return Err(fail(
                    "Choose a binding offering the requested Laboratory operation".into(),
                ));
            }
            _ => {}
        }
        if let Some(signal)=&request.binding.signal {
            rules::exact_result(&h.draft,signal.unit.as_deref()).map_err(fail)?;
        }
        if request.binding.signal.is_some() && (!h.draft.actions.is_empty()
            || matches!(&h.draft.runtime, Runtime::Graph(g) if !g.retain || !g.signals.is_empty())) {
            return Err(fail("A Signal producer must be observation-only".into()));
        }
        let event = json!({"inputs":request.inputs,"target":request.target,"rule":request.rule,
            "generation":request.generation,"occurrence":request.occurrence,"operation":request.binding.operation});
        let t = if matches!(
            request.binding.operation,
            GeistOperation::Start | GeistOperation::Stop
        ) {
            ctx.control(id, ticket, event, request).await
        } else {
            ctx.invoke(id, ticket, event, request.binding.review, Some(request))
                .await
        }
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
            | RegisterOwner { .. } | WithdrawOwner { .. }
            | Rule { .. } | LinkRule { .. } | Uses { .. } | OutputSignal { .. }
            | ProviderFor { .. }
            | Change { .. }
            | Review { .. }
            | Redeliver { .. } | Reconcile { .. } | RevisionPlan { .. } | Switch { .. }
            | Connect { .. }
            | Trigger { .. }
            | Install {
                replace: Some(_), ..
            } => Err(denied()),
            Preview { draft, .. }
                if matches!(
                    draft.runtime,
                    Runtime::Structured { .. } | Runtime::Service { .. } | Runtime::Graph(_)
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
