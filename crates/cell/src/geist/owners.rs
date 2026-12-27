use super::*;
use engine::{
    actions::Action,
    geist::{Intent, Owner},
};
use protein::Protein;
use std::sync::OnceLock;

pub(super) fn training(call: &Call) -> Result<Request, String> {
    if call.args.get("operation").is_some() {
        if call
            .args
            .as_object()
            .is_none_or(|args| args.keys().any(|k| k != "provider" && k != "operation"))
        {
            return Err("Choose a training operation and an optional provider".into());
        }
        let provider: Option<String> =
            serde_json::from_value(call.args["provider"].clone()).map_err(error)?;
        if provider
            .as_deref()
            .is_some_and(|p| p.trim().is_empty() || p.len() > 256 || p.contains(char::is_control))
        {
            return Err("Invalid training provider".into());
        }
        return Ok(Request::Train {
            operation: call.args["operation"].clone(),
            provider,
        });
    }
    Ok(Request::Train {
        operation: call.args.clone(),
        provider: None,
    })
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Endpoints {
    instances: Fields<String>,
    contract: Option<String>,
}

impl Endpoints {
    pub(super) fn empty(&self) -> bool {
        self.instances.is_empty()
    }

    pub(super) fn current(&self, engine: &Engine) -> Result<(), String> {
        for (name, instance) in &self.instances {
            if engine.behaviors.attachment(name)?.0 != *instance {
                return Err(format!(
                    "The {name} owner was replaced. Request a fresh decision"
                ));
            }
        }
        Ok(())
    }

    pub(super) async fn resolve(
        engine: &Engine,
        actor: Option<&str>,
        draft: &Draft,
        previous: Option<&Self>,
    ) -> Result<Self, String> {
        let mut instances = Fields::new();
        let mut clients = Fields::new();
        for call in draft
            .reads
            .values()
            .chain(draft.actions.iter().map(|a| &a.call))
        {
            let name = &call.owner;
            if matches!(name.as_str(), "engine" | "protein" | "laboratory" | "geist")
                || instances.contains_key(name)
            {
                continue;
            }
            let (instance, client) = engine.behaviors.attachment(name)?;
            instances.insert(name.clone(), instance);
            clients.insert(name.clone(), client);
        }
        if let Some(old) = previous
            && old.instances == instances
        {
            return Ok(old.clone());
        }
        if instances.is_empty() {
            return Ok(Self::default());
        }
        let mut signatures = Fields::new();
        for (name, client) in clients {
            let offer = client.handle(actor, Intent::Describe(None)).await?;
            if nucleus::json::encoded_len(&offer).map_err(error)? > 4 << 20 {
                return Err("Select a bounded owner declaration".into());
            }
            signatures.insert(name, digest(&offer)?);
        }
        let contract = Some(digest(&signatures)?);
        if previous.is_some_and(|old| old.contract != contract) {
            return Err("Owner contract changed. Reauthorize the behavior".into());
        }
        let endpoints = Self {
            instances,
            contract,
        };
        endpoints.current(engine)?;
        Ok(endpoints)
    }
}

fn unpack(call: &Call, tag: &str) -> Result<Value, String> {
    call.validate()?;
    if call.version != 1 || !call.part.is_empty() {
        return Err("Unknown native operation revision or part".into());
    }
    let mut args = if call.args.is_null() {
        json!({})
    } else {
        call.args.clone()
    };
    let obj = args.as_object_mut().ok_or("Use a native argument object")?;
    if let Some(v) = obj.get(tag)
        && v.as_str() != Some(call.member.as_str())
    {
        return Err("Operation does not match the offer".into());
    }
    obj.insert(tag.into(), Value::String(call.member.clone()));
    if !call.subject.is_empty() {
        match tag {
            "action" => {
                let properties = &coverage::inventory()["engine"]["fields"][&call.member];
                let key = ["target", "subject", "record", "uid"]
                    .into_iter()
                    .find(|k| properties[*k].as_str() == Some("String"))
                    .ok_or("Use the owner's native argument fields for this subject")?;
                if obj
                    .get(key)
                    .is_some_and(|x| x.as_str() != Some(call.subject.as_str()))
                {
                    return Err("Subject changed".into());
                }
                obj.insert(key.into(), json!(call.subject));
            }
            "source" if call.member == "record" => {
                let filter = obj
                    .entry("where")
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                    .ok_or("Invalid query predicates")?;
                filter.push(
                    serde_json::to_value(protein::Predicate::UidEq(call.subject.clone()))
                        .map_err(error)?,
                );
            }
            _ => return Err("Use an explicit predicate for this source".into()),
        }
    }
    Ok(args)
}

fn query(call: &Call) -> Result<Protein, String> {
    let mut p: Protein = serde_json::from_value(unpack(call, "source")?).map_err(error)?;
    let preview = matches!(p.source, protein::Source::TransferSettlementPreview
        | protein::Source::TransferBulkCompletionPreview);
    if !preview {
        p.limit.get_or_insert(128);
    }
    if p.limit.is_some_and(|limit| limit > 4096) {
        return Err("Page large queries".into());
    }
    protein::validate(&p).map_err(error)?;
    Ok(p)
}

fn action(call: &Call) -> Result<Action, String> {
    serde_json::from_value(unpack(call, "action")?).map_err(error)
}

fn observation(a: &Action) -> bool {
    a.observes_state()
}

pub(super) async fn bind_canvas_occurrence(
    engine: &Engine,
    actor: Option<&str>,
    call: &mut Call,
    occurrence: (&Revision, u64, &str, usize),
) -> Result<(), String> {
    use nucleus::canvas::Request;
    if call.owner != "engine" || call.member != "canvas" {
        return Ok(());
    }
    let Action::Canvas { canvas, request: Request::Mutate { .. } } = action(call)? else {
        return Ok(());
    };
    let canvas = canvas.ok_or("Choose a fixed Canvas UID for a saved mutation")?;
    let key = nucleus::json::sha256(&("geist.canvas.v1", actor, &canvas, occurrence)).map_err(error)?;
    let id = u128::from_be_bytes(key[..16].try_into().map_err(error)?);
    let request = Request::Inspect {
        workspace: None,
        selected_only: false,
        offset: 0,
        limit: 1,
    };
    let result = act(engine, actor, Action::Canvas { canvas: Some(canvas), request }).await?;
    let revision = result["data"]["snapshot"]["revision"].as_u64().ok_or("Missing canvas revision")?;
    call.args["request"]["expected_revision"] = json!(revision);
    call.args["request"]["request_id"] = json!(format!("request_{}", nucleus::ulid_from((id >> 80) as u64, id)));
    Ok(())
}

async fn act(engine: &Engine, actor: Option<&str>, action: Action) -> Result<Value, String> {
    let outcome = engine
        .act(action, actor.map(String::from))
        .await
        .map_err(error)?;
    Ok(
        json!({"data":outcome.data,"created":outcome.created,"facts":outcome.facts,"warnings":outcome.warnings}),
    )
}

pub(super) async fn read(
    engine: &Engine,
    actor: Option<&str>,
    call: &Call,
) -> Result<Value, String> {
    workspace_consent(call)?;
    let result = read_owner(engine, actor, call).await;
    #[cfg(all(geist_owner_audit, debug_assertions))]
    coverage::evidence::observe(actor, "read", call, result.is_ok());
    result
}

async fn read_owner(
    engine: &Engine,
    actor: Option<&str>,
    call: &Call,
) -> Result<Value, String> {
    call.validate()?;
    let value = match call.owner.as_str() {
        "protein" => {
            let request = query(call)?;
            if protein::depends_on_forecast(&request) {
                let context = protein::calendar::context(&request, actor).map_err(error)?;
                engine.request_projection(context).await.map_err(error)?;
            }
            let signer = if actor.is_none() && protein::uses_signer(&request) {
                engine.signer_actor_uid().await
            } else {
                None
            };
            let nearby = protein::is_ephemeral(&request).then(|| engine.nearby_peers());
            let mut rows = protein::execute_for_with_context(
                &engine.store, &request, actor, signer.as_deref(),
                protein::Context { nearby: nearby.as_deref() },
            )
                .await
                .map_err(error)?;
            let status = (protein::depends_on_forecast(&request)
                && rows.last().is_some_and(|row| row["kind"] == "projection-status"))
                .then(|| rows.pop().unwrap());
            let context = request.source == protein::Source::Transfer
                && rows.first().is_some_and(|row| row["kind"] == "transfer_context");
            rows.truncate(request.limit.unwrap_or(1) + usize::from(context));
            rows.extend(status);
            Value::Array(rows)
        }
        "engine" => {
            let a = action(call)?;
            if !observation(&a) {
                return Err("A write cannot supply an observation".into());
            }
            engine.authorize_action(&a, actor).await.map_err(error)?;
            act(engine, actor, a).await?
        }
        "geist" => composition::read(engine, actor, call).await?,
        "laboratory" => lab::read(engine, actor, call).await?,
        name => {
            engine
                .behaviors
                .owner(name)?
                .handle(actor, Intent::Read(subscription::resolve(engine, actor, call).await?))
                .await?
        }
    };
    if nucleus::json::encoded_len(&value).map_err(error)? > (4 << 20) {
        return Err("Page large observations or use an artifact reference".into());
    }
    Ok(value)
}

pub(super) async fn sample(
    engine: &Engine,
    actor: Option<&str>,
    draft: &Draft,
) -> Result<Fields<Value>, String> {
    complete_sample(engine, actor, draft, Fields::new()).await
}

pub(super) async fn complete_sample(
    engine:&Engine,
    actor:Option<&str>,
    draft:&Draft,
    mut result:Fields<Value>,
) -> Result<Fields<Value>,String> {
    let mut sampled = Fields::<String>::new();
    let mut total = 0usize;
    for (name,value) in &result {
        let call=draft.reads.get(name).ok_or("The observed reading was removed")?;
        total=total.saturating_add(nucleus::json::encoded_len(value).map_err(error)?);
        if total > 8 << 20 { return Err("Select fewer observations".into()); }
        if let Some(other)=sampled.insert(digest(call)?,name.clone())
            && result.get(&other)!=Some(value) {
            return Err("A monitored reading changed during capture".into());
        }
    }
    for (key, call) in &draft.reads {
        if result.contains_key(key) {continue;}
        let hash = digest(call)?;
        let value = match sampled.get(&hash) {
            Some(name) => result.get(name).cloned().ok_or("Stale sample")?,
            None => {
                let v = read(engine, actor, call).await?;
                sampled.insert(hash, key.clone());
                v
            }
        };
        total += nucleus::json::encoded_len(&value).map_err(error)?;
        if total > 8 << 20 {
            return Err("Select fewer observations".into());
        }
        result.insert(key.clone(), value);
    }
    Ok(result)
}

pub(super) enum Prepared {
    Native(Box<Action>),
    Client(String, Arc<dyn Owner>, Value),
    Laboratory,
    Behavior(Value),
}

impl Prepared {
    pub(super) fn guard(&self) -> Value {
        match self {
            Self::Client(_, _, g) | Self::Behavior(g) => g.clone(),
            _ => Value::Null,
        }
    }
}

pub(super) async fn check_action(
    engine:&Engine, actor:Option<&str>, call:&Call, action:&nucleus::geist::Action,
)->Result<(Prepared,bool),String> {
    let checked=check(engine,actor,call).await?;
    if action.call.owner == "desktop" && action.call.member.starts_with("appearance/") {
        super::appearance::choices(action, &checked.0.guard())?;
    }
    if !action.slots.is_empty() && action.call.owner=="desktop" && action.call.member.starts_with("bench/") {
        let Prepared::Client(_,_,guard)=&checked.0 else {return Err("Choose the current physical owner".into());};
        nucleus::geist::mechanics::validate(action,Some(guard))?;
    }
    Ok(checked)
}

pub(super) fn workspace_sharing(call: &Call) -> bool {
    call.owner == "engine" && call.member == "workspace"
        || call.owner == "desktop"
            && (call.member.starts_with("sync-workspace/") || call.member == "sync-request/Workspace")
}

pub(super) fn shares_workspace(draft: &Draft) -> bool {
    draft.reads.values().chain(draft.actions.iter().map(|a| &a.call)).any(workspace_sharing)
}

pub(super) fn workspace_consent(call: &Call) -> Result<(), String> {
    if engine::operation_origin::is_delegated() && workspace_sharing(call) {
        return Err("Workspace sharing requires a verified participant on this host.".into());
    }
    if engine::operation_origin::is_fiote()
        && (matches!(call.owner.as_str(), "desktop" | "design")
            || call.owner == "engine" && matches!(call.member.as_str(), "canvas" | "inspect-canvases"))
    {
        return Err("Request the operator's workspace permission through lince_workspace.".into());
    }
    Ok(())
}

pub(super) async fn check(
    engine: &Engine,
    actor: Option<&str>,
    call: &Call,
) -> Result<(Prepared, bool), String> {
    workspace_consent(call)?;
    let result = check_owner(engine, actor, call).await;
    #[cfg(all(geist_owner_audit, debug_assertions))]
    coverage::evidence::observe(actor, "check", call, result.is_ok());
    result
}

async fn check_owner(
    engine: &Engine,
    actor: Option<&str>,
    call: &Call,
) -> Result<(Prepared, bool), String> {
    call.validate()?;
    match call.owner.as_str() {
        "engine" => {
            let a = action(call)?;
            engine.authorize_action(&a, actor).await.map_err(error)?;
            let review = a.requires_behavior_review() || workspace_sharing(call);
            Ok((Prepared::Native(Box::new(a)), review))
        }
        "protein" => {
            Err("Protein is a query. Choose the corresponding operation at its owner".into())
        }
        "geist" => {
            let (g, review) = composition::check(engine, actor, call).await?;
            Ok((Prepared::Behavior(g), review))
        }
        "laboratory" => Ok((Prepared::Laboratory, lab::check(call)?)),
        name => {
            let (instance, client) = engine.behaviors.attachment(name)?;
            let native = subscription::resolve(engine, actor, call).await?;
            let offer = client.handle(actor, Intent::Check(native)).await?;
            Ok((
                Prepared::Client(instance, client, offer["guard"].clone()),
                offer.get("review").and_then(Value::as_bool).unwrap_or(true),
            ))
        }
    }
}

pub(super) async fn apply(
    engine: &Engine,
    actor: Option<&str>,
    prepared: Prepared,
    call: &Call,
    t: &Trace,
    index: usize,
) -> Result<Value, String> {
    workspace_consent(call)?;
    let result = apply_owner(engine, actor, prepared, call, t, index).await;
    #[cfg(all(geist_owner_audit, debug_assertions))]
    coverage::evidence::observe(actor, "apply", call, result.is_ok());
    result
}

async fn apply_owner(
    engine: &Engine,
    actor: Option<&str>,
    prepared: Prepared,
    call: &Call,
    t: &Trace,
    index: usize,
) -> Result<Value, String> {
    let ticket = if let Some(destination) = t.children.get(index) {
        if destination.payload != digest(call)? { return Err("Destination payload changed".into()); }
        destination.key.clone()
    } else {
        digest(&(&t.binding, &t.ticket, index))?
    };
    match prepared {
        Prepared::Native(a) => act(engine, actor, *a).await,
        Prepared::Client(instance, client, guard) => {
            if engine.behaviors.attachment(&call.owner)?.0 != instance {
                return Err("Client replaced".into());
            }
            client
                .handle(
                    actor,
                    Intent::Apply {
                        guard,
                        call: subscription::resolve(engine, actor, call).await?,
                        binding: t.binding.clone(),
                        ticket,
                        expires_at_ms: t.expires_at_ms,
                    },
                )
                .await
        }
        Prepared::Behavior(g) => composition::apply(engine, actor, call, g, t, &ticket).await,
        Prepared::Laboratory => training::bound_laboratory(engine, actor, call, &ticket, t).await,
    }
}

pub(super) async fn release(
    engine: &Engine,
    actor: Option<&str>,
    head: &Head,
) -> Result<(), String> {
    let mut work = tokio::task::JoinSet::new();
    for (name, expected) in &head.endpoints.instances {
        if let Ok((instance, owner)) = engine.behaviors.attachment(name)
            && instance == *expected
        {
            let binding = head.binding.clone();
            let actor = actor.map(str::to_owned);
            work.spawn(async move {
                tokio::time::timeout(
                    std::time::Duration::from_secs(15),
                    owner.handle(actor.as_deref(), Intent::Release(binding)),
                )
                .await
                .map_err(|_| "Owner release timed out".to_owned())??;
                Ok::<_, String>(())
            });
        }
    }
    let mut errors = Vec::new();
    while let Some(result) = work.join_next().await {
        if let Err(e) = result.map_err(error).and_then(|x| x) {
            errors.push(e);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join(", "))
    }
}

pub(super) fn schema(name: &str) -> Result<&'static Value, String> {
    static ACTIONS: OnceLock<Value> = OnceLock::new();
    static QUERY: OnceLock<Value> = OnceLock::new();
    static GEIST: OnceLock<Value> = OnceLock::new();
    match name {
        "engine" => Ok(ACTIONS.get_or_init(|| json!(schemars::schema_for!(Action)))),
        "protein" => Ok(QUERY.get_or_init(|| json!(schemars::schema_for!(Protein)))),
        "geist" => Ok(GEIST.get_or_init(|| json!(schemars::schema_for!(Request)))),
        _ => Err("External owner".into()),
    }
}

pub(super) fn cases(schema: &Value, tag: &str) -> Fields<Value> {
    schema
        .get("oneOf")
        .or_else(|| schema.get("anyOf"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| {
            let field = &v["properties"][tag];
            let key = field
                .get("const")
                .or_else(|| field.get("enum").and_then(|a| a.get(0)))?
                .as_str()?;
            Some((key.to_owned(), v.clone()))
        })
        .collect()
}

pub(super) async fn visible_owners(engine: &Engine, actor: Option<&str>) -> Vec<String> {
    let mut visible = Vec::new();
    for name in engine.behaviors.names() {
        if actor.is_none() {
            visible.push(name);
        } else if let Ok(owner) = engine.behaviors.owner(&name)
            && matches!(
                tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    owner.handle(actor, Intent::Describe(None))
                )
                .await,
                Ok(Ok(_))
            )
        {
            visible.push(name);
        }
    }
    visible
}

pub(super) async fn describe(
    engine: &Engine,
    actor: Option<&str>,
    name: Option<String>,
    member: Option<String>,
) -> Result<Value, String> {
    let Some(name) = name else {
        let mut names = vec![
            "engine".to_owned(),
            "protein".into(),
            "geist".into(),
            "laboratory".into(),
        ];
        names.extend(visible_owners(engine, actor).await);
        return Ok(json!({"version":1,"owners":names,"contract":schemars::schema_for!(Draft)}));
    };
    if name == "laboratory" {
        return lab::describe(member);
    }
    if name == "native" {
        return match member {
            Some(query) if query == "mixed" => Ok(coverage::mixed::describe()),
            Some(family) => coverage::inventory()
                .get(&family)
                .cloned()
                .ok_or("Unknown native family".into()),
            None => Ok(
                json!({"families":coverage::inventory().as_object().map(|v|v.keys().collect::<Vec<_>>()),
                    "mixed":coverage::mixed::describe()}),
            ),
        };
    }
    if let Ok(s) = schema(&name) {
        let tag = match name.as_str() {
            "engine" => "action",
            "geist" => "do",
            _ => "source",
        };
        if name == "protein" {
            return Ok(
                json!({"version":1,"owner":name,"schema":s,"members":s["$defs"]["Source"]["enum"],"mode":"read"}),
            );
        }
        static REGISTERED: OnceLock<Fields<Value>> = OnceLock::new();
        static MANAGEMENT: OnceLock<Fields<Value>> = OnceLock::new();
        let entries = (if name == "engine" {
            &REGISTERED
        } else {
            &MANAGEMENT
        })
        .get_or_init(|| cases(s, tag));
        let Some(member) = member else {
            return Ok(
                json!({"version":1,"owner":name,"members":entries.keys().collect::<Vec<_>>()}),
            );
        };
        let definition = entries.get(&member).ok_or("Unknown operation")?;
        let mut defs = Fields::new();
        gather(s, definition, &mut defs);
        return Ok(json!({"version":1,"member":member,"schema":definition,"$defs":defs}));
    }
    engine
        .behaviors
        .owner(&name)?
        .handle(actor, Intent::Describe(member))
        .await
}

fn gather(root: &Value, v: &Value, defs: &mut Fields<Value>) {
    match v {
        Value::Object(o) => {
            if let Some(key) = o
                .get("$ref")
                .and_then(Value::as_str)
                .and_then(|s| s.strip_prefix("#/$defs/"))
                && !defs.contains_key(key)
                && let Some(def) = root["$defs"].get(key)
            {
                defs.insert(key.to_owned(), def.clone());
                gather(root, def, defs);
            }
            for child in o.values() {
                gather(root, child, defs);
            }
        }
        Value::Array(items) => {
            for child in items {
                gather(root, child, defs);
            }
        }
        _ => {}
    }
}

pub(super) async fn discover(
    engine: &Engine,
    actor: Option<&str>,
    name: String,
    args: Value,
) -> Result<Value, String> {
    match name.as_str() {
        "native" if args.get("extension").is_some() => coverage::dynamic(engine, actor, args),
        "native" => coverage::page(args),
        "engine" if args.is_null() => act(engine, actor, Action::InspectCanvases).await,
        "protein" | "engine" => {
            let member = args
                .get("source")
                .and_then(Value::as_str)
                .unwrap_or("record")
                .to_string();
            read(
                engine,
                actor,
                &Call {
                    owner: "protein".into(),
                    member,
                    version: 1,
                    subject: String::new(),
                    part: vec![],
                    args,
                },
            )
            .await
        }
        "geist" => describe(engine, actor, Some(name), None).await,
        "laboratory" => lab::discover(engine, actor).await,
        _ => {
            engine
                .behaviors
                .owner(&name)?
                .handle(actor, Intent::Discover(args))
                .await
        }
    }
}

pub(super) async fn offer(
    engine: &Engine,
    actor: Option<&str>,
    call: Call,
    write: bool,
) -> Result<Value, String> {
    call.validate()?;
    let id = digest(&(
        &call.owner,
        &call.subject,
        &call.member,
        call.version,
        &call.part,
    ))?;
    let permission = match call.owner.as_str() {
        "engine" => action(&call)?.behavior_permission(),
        "protein" => Some("record:read"),
        "desktop" if call.member == "bench/group" && call.args.get("subscription").is_some() => Some("record:read"),
        "desktop" if call.member == "bench/keep" && call.args.pointer("/group_query/subscription").is_some() => Some("record:read"),
        "laboratory" if matches!(call.member.as_str(),"form"|"ports") => Some("record:read"),
        "laboratory" if write => Some("record:update"),
        _ => None,
    };
    let (review, guard, reading) = if write {
        let (prepared, review) = check(engine, actor, &call).await?;
        (review, prepared.guard(), None)
    } else {
        let value = read(engine, actor, &call).await?;
        (false, Value::Null, Some(value))
    };
    let description=describe(engine,actor,Some(call.owner.clone()),Some(call.member.clone()));
    #[cfg(target_os="linux")]
    let schema=description.await?;
    #[cfg(not(target_os="linux"))]
    let schema=if lab::is_kernel(&call) {
        engine.geist(actor,Request::Describe{owner:Some(call.owner.clone()),member:Some(call.member.clone())})
            .await.map_err(error)?
    } else { description.await? };
    Ok(
        json!({"id":id,"call":call,"version":call.version,"schema":schema,
        "mode":if write{"action"}else{"observation"},"required_permission":permission,"subject_check":true,
        "review":review,"guard":guard,"reading":reading,"clock":"cell","issued_at_ms":now(),
        "activation":["manual","change","interval","karma","fiote"],"lifetime":"until release, revocation or expiry",
        "recovery":["history","replay","reconcile"],"concurrency":"one pending decision per binding",
        "limits":{"deadline_ms":300000,"read_bytes":4<<20,"frame_bytes":8<<20,"actions":256}}),
    )
}
