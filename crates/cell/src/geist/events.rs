//! Entry point reserved for authenticated native owners. A user-submitted
//! invocation cannot fabricate a gesture by posting an event with the same name.
use super::*;
use engine::geist::NativeEvent;
use std::sync::Mutex;
use futures::{StreamExt,stream::FuturesUnordered};

const MAX_SUBSCRIBERS: usize = 1024;

#[derive(Default)]
pub(super) struct Index(Mutex<Routes>);

#[derive(Default)]
struct Routes {
    by_event: Fields<Fields<(Revision,u64,std::time::Instant)>>,
    by_subject: Fields<usize>,
    by_binding: Fields<(String,String)>,
}

impl Routes {
    fn remove(&mut self, uid:&str) {
        let Some((key,subject)) = self.by_binding.remove(uid) else {return};
        if let Some(entries) = self.by_event.get_mut(&key) {
            entries.remove(uid);
            if entries.is_empty() { self.by_event.remove(&key); }
        }
        if let Some(count) = self.by_subject.get_mut(&subject) {
            *count -= 1;
            if *count == 0 { self.by_subject.remove(&subject); }
        }
    }
}

impl Index {
    pub(super) fn register(&self, head: &Head) -> Result<(),String> {
        let Runtime::Graph(graph) = &head.draft.runtime else { return Ok(()) };
        let Some(trigger) = &graph.trigger else { return Ok(()) };
        let source = head.draft.reads.get(&trigger.source).ok_or("Missing native source")?;
        let key = digest(&(source,&trigger.event))?;
        let uid = &head.binding.uid;
        let mut routes = self.0.lock().map_err(error)?;
        if routes.by_event.get(&key).is_some_and(|set|
            set.len() >= MAX_SUBSCRIBERS && !set.contains_key(uid)) {
            return Err(format!("This event already has {MAX_SUBSCRIBERS} subscribers"));
        }
        routes.remove(uid);
        routes.by_binding.insert(uid.clone(),(key.clone(),source.subject.clone()));
        *routes.by_subject.entry(source.subject.clone()).or_default() += 1;
        routes.by_event.entry(key).or_default().insert(uid.clone(),(head.binding.clone(),head.epoch,std::time::Instant::now()));
        Ok(())
    }
    pub(super) fn interested(&self, subject: &str) -> bool {
        self.0.lock().is_ok_and(|index|index.by_subject.contains_key(subject))
    }
    pub(super) fn remove(&self, binding:&Revision) {
        if let Ok(mut routes) = self.0.lock() { routes.remove(&binding.uid); }
    }
}

impl Host {
    pub(super) fn restore_events(&self) -> Result<(), String> {
        let private = Private::new(&self.root,None)?;
        let folder = private.0.join("bindings");
        if !folder.try_exists().map_err(error)? { return Ok(()); }
        for dir in std::fs::read_dir(folder).map_err(error)? {
            let path = dir.map_err(error)?.path();
            if let Ok(Some(h)) = archive::load::<Head>(&path.join("current.json"))
                && path == private.folder(&h.binding.uid) && h.status == Status::Enabled
                && let Runtime::Graph(g) = &h.draft.runtime && g.trigger.is_some()
                && h.draft.validate().is_ok() {
                private.prepare_events(&h.binding)?;
                self.events.register(&h)?;
            }
        }
        Ok(())
    }

    pub(super) async fn deliver_gesture(&self, engine:&Engine, event:NativeEvent) -> Result<Value,String> {
        let key = digest(&(&event.source, &event.name))?;
        let entries = {
            let routes=self.events.0.lock().map_err(error)?;
            let Some(entries)=routes.by_event.get(&key) else { return Ok(Value::Array(Vec::new())); };
            entries.values().filter(|(_,_,since)|*since<=event.captured)
                .map(|(id,epoch,_)|(id.clone(),*epoch)).collect::<Vec<_>>()
        };
        let ctx = self.context(engine,None)?;
        let mut receipts = vec![Value::Null; entries.len()];
        // Only independent subscribers can overlap. A single binding keeps
        // its own sequence, deadline and effect log. Return in stable order.
        let invoke = |(index,(id,epoch)):(usize,(Revision,u64))| {
            let event = &event;
            let ctx = &ctx;
            async move {
                let result = async {
                    let h = ctx.store.get(&id)?;
                    if h.status != Status::Enabled || h.epoch != epoch ||
                        engine.behaviors.attachment(&event.source.owner)?.0 != event.instance {
                        return Err("Retired event source".to_string());
                    }
                    if event.expires_at_ms.is_some_and(|deadline|deadline<=now()) {
                        return Err("Native event expired while queued".to_string());
                    }
                    let ticket = format!("event:{}",digest(&(&id,epoch,&event.instance,&event.occurrence))?);
                    let data = json!({"kind":event.name, "source":event.guard, "payload":event.payload,
                        "occurrence":event.occurrence, "at_ms":event.at_ms,"expires_at_ms":event.expires_at_ms,
                        "owner":event.instance});
                    let run = ctx.invoke(id.clone(),ticket,data,false,None);
                    let t = if matches!(&h.draft.runtime, Runtime::Graph(g) if g.held()) {
                        event.while_pressed(run).await??
                    } else { run.await? };
                    Ok(json!({"binding":id,"ticket":t.ticket,"status":t.status,"effects":t.effects.len()}))
                }.await;
                (index, result.unwrap_or_else(|reason| json!({"binding":id,"refused":reason})))
            }
        };
        // Refill each slot as it finishes. A late provider must not pin a
        // group of unrelated subscribers behind its own deadline.
        let mut iter = entries.into_iter().enumerate();
        let mut pending = FuturesUnordered::new();
        for entry in iter.by_ref().take(4) {
            pending.push(Box::pin(invoke(entry)));
        }
        while let Some((index,receipt)) = pending.next().await {
            receipts[index] = receipt;
            if let Some(entry) = iter.next() {
                pending.push(Box::pin(invoke(entry)));
            }
        }
        Ok(Value::Array(receipts))
    }
}

pub(super) fn validate(head:&Head, ticket:&str, event:&Value, reads:&Fields<Value>,
                       engine:&Engine, expires:&mut i64) -> Result<(),String> {
    let Runtime::Graph(graph) = &head.draft.runtime else { return Ok(()) };
    let Some(trigger) = &graph.trigger else { return Ok(()) };
    let call = head.draft.reads.get(&trigger.source).ok_or("Missing trigger")?;
    let instance = engine.behaviors.attachment(&call.owner)?.0;
    let fields = event["payload"].as_object().ok_or("Missing native payload")?;
    let at = event["at_ms"].as_i64().ok_or("Missing gesture time")?;
    *expires = (*expires).min(at.saturating_add(i64::from(trigger.max_age_ms)));
    if let Some(end)=event["expires_at_ms"].as_i64() { *expires=(*expires).min(end); }
    let occurrence = event["occurrence"].as_str().ok_or("Missing gesture identity")?;
    let expected = digest(&(&head.binding,head.epoch,&instance,occurrence))?;
    if ticket.strip_prefix("event:") != Some(expected.as_str())
        || event["kind"] != trigger.event || event["owner"] != instance
        || at > now() || reads.get(&trigger.source) != Some(&event["source"])
        || fields.len() != trigger.fields.len() || !trigger.fields.iter().all(|(k,d)|
            fields.get(k).is_some_and(|value| d.accepts(value))) {
        return Err("Native event has invalid fields or its source changed".into());
    }
    Ok(())
}

pub(super) fn channel<'a>(h:&'a Head,ticket:&str)->Option<(nucleus::karma::occurrence::EventKind,&'a str)> {
    use nucleus::{geist::graph::Channel,karma::occurrence::EventKind};
    let Runtime::Graph(g) = &h.draft.runtime else { return None };
    match g.channel.as_ref()? {
        Channel::Owner{name} if ticket.starts_with("event:") => Some((EventKind::Owner,name.as_str())),
        Channel::Boundary{name} if ticket.starts_with("wake:") => Some((EventKind::Boundary,name.as_str())),
        _ => None,
    }
}


/// Attachments are revocable. Consult the current registry on both sides of
/// the decision without asking an extension to interpret its own type claims.
pub(super) fn contracts(engine:&Engine,draft:&Draft,g:&nucleus::geist::graph::Graph)->Result<(),String>{
    let mut owners=std::collections::BTreeSet::new();
    let source=g.trigger.as_ref().and_then(|t|draft.reads.get(&t.source));
    for call in draft.reads.values().chain(draft.actions.iter().map(|a|&a.call)) {
        if matches!(call.owner.as_str(),"desktop"|"engine"|"laboratory"|"protein"|"geist"|"design"|"services")
            || !owners.insert(call.owner.as_str()) { continue; }
        let (instance,_)=engine.behaviors.attachment(&call.owner)?;
        if let Some(declaration)=engine.behaviors.declaration(&call.owner,&instance)? {
            declaration.check_connections(draft)?;
        } else if source.is_some_and(|c| c.owner==call.owner && !matches!(c.member.as_str(),"event"|"area-event")) {
            return Err("Register an event declaration for this source".into());
        }
    }
    Ok(())
}
