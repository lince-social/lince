//! Narrow numeric projections, grouped by authenticated source. Dropping a run
//! drops every remote subscription. A missing row withdraws its previous value.
use crate::adapter::{Adapter, lock, runs::RunCtx, sync::Sessions};
use crate::bus::{MutationId, Progress, RecordId, Reply};
use futures::{StreamExt, stream::{self, BoxStream, SelectAll}};
use lince_tools_spaces::shader::{READINGS, Readings};
use nucleus::shader_effect::bindings::{self, NumericBinding};
use protein::{Include, Predicate, Protein, Source, shader_inputs};
use serde_json::Value;
use std::{collections::{BTreeMap, BTreeSet}, sync::Arc, time::Duration};

type Rows = Arc<Vec<Value>>;
type Updates = BoxStream<'static, (Option<String>, Rows)>;

impl Adapter {
    pub(in crate::adapter) fn numeric_run(&mut self, id: MutationId, record: Option<RecordId>, spec: &str) -> bool {
        let Some(body) = spec.strip_prefix(READINGS) else { return false };
        let owner = record.and_then(|id| lock(&self.interner).uid(id).cloned());
        let bindings = (|| {
            if body.len() > 32_768 { return Err("Numeric bindings exceed 32 KiB".to_owned()); }
            let bindings: Vec<NumericBinding> = serde_json::from_str(body).map_err(|e| e.to_string())?;
            bindings::validate(&bindings)?;
            Ok(bindings)
        })();
        let cell = self.runtime.clone();
        let sessions = self.sharing.clone();
        self.runs.start(id, false, move |ctx| Box::pin(async move {
            let bindings = bindings?;
            if owner.is_none() && bindings.iter().any(|b|b.source.record.is_none()){
                return Err("Choose a readable Record".into());
            }
            let owner=owner.as_deref().unwrap_or("");
            let mut groups = BTreeMap::<Option<String>, Vec<shader_inputs::Request>>::new();
            for binding in &bindings {
                let record = binding.source.record.as_deref().unwrap_or(owner);
                let requests = groups.entry(binding.source.organ.clone()).or_default();
                if !requests.iter().any(|r| r.record == record && r.field == binding.source.field) {
                    requests.push(shader_inputs::Request { record: record.into(), field: binding.source.field.clone() });
                }
            }
            let mut feeds = SelectAll::new();
            for (organ, requests) in groups {
                let ids: BTreeSet<_> = requests.iter().map(|r| r.record.clone()).collect();
                let query = Protein {
                    source: Source::Record,
                    limit: Some(ids.len()),
                    filter: vec![Predicate::Any(ids.into_iter().map(Predicate::UidEq).collect())],
                    fields: Some(["uid", "numeric_values"].map(str::to_owned).into()),
                    include: Include { numeric_fields: requests, ..Default::default() },
                    order: vec![], aggregate: None,
                };
                feeds.push(match organ {
                    Some(organ) => remote(sessions.clone(), organ, query),
                    None => local(cell.engine.clone(), query, ctx.clone()),
                });
            }
            let mut sources = BTreeMap::new();
            let mut last = None;
            while let Some((organ, rows)) = feeds.next().await {
                sources.insert(organ, rows);
                let values = bindings::NumericValues::resolve(&bindings, |s| {
                    let record = s.record.as_deref().unwrap_or(owner);
                    let row = sources.get(&s.organ)?.iter().find(|r| r["uid"].as_str() == Some(record))?;
                    row["numeric_values"][shader_inputs::key(&s.field)].as_str().map(str::to_owned)
                })?;
                let readings = Readings(std::array::from_fn(|i| values.get(i as u8).map(str::to_owned)));
                if last.as_ref() != Some(&readings) {
                    last = Some(readings.clone());
                    ctx.progress(Progress { partial: Some(Reply::new(readings)), ..Default::default() });
                }
            }
            Ok(None)
        }));
        true
    }
}

fn local(engine: Arc<engine::Engine>, query: Protein, ctx: RunCtx) -> Updates {
    stream::unfold((engine, query, ctx, true), |(engine, query, ctx, first)| async move {
        if !first { ctx.changed().await; }
        let rows = protein::execute_for(&engine.store, &query, None).await.unwrap_or_default();
        Some(((None, Arc::new(rows)), (engine, query, ctx, false)))
    }).boxed()
}

fn remote(sessions: Sessions, organ: String, query: Protein) -> Updates {
    stream::unfold((sessions, organ, query, None, false), |(sessions, organ, query, mut feed, retry)| async move {
        if retry { tokio::time::sleep(Duration::from_secs(5)).await; }
        if feed.is_none() { feed = sessions.subscribe(&organ, query.clone()).await.ok(); }
        let rows = match &mut feed {
            Some(sub) => sub.next().await.ok(),
            None => None,
        };
        let retry = rows.is_none();
        if retry { feed = None; }
        Some(((Some(organ.clone()), rows.unwrap_or_default()), (sessions, organ, query, feed, retry)))
    }).boxed()
}

pub(crate) const REFERENCE:&str="spaces.shader.reference ";
#[derive(Clone,Debug,PartialEq)]
pub(crate) struct Reference {pub extension:String,pub quantity:Option<String>}

impl Adapter {
    pub(in crate::adapter) fn shader_reference(&mut self,id:MutationId,spec:&str)->bool{
        let Some(body)=spec.strip_prefix(REFERENCE) else{return false};
        let source=serde_json::from_str::<(String,String)>(body);
        let cell=self.runtime.clone();let sessions=self.sharing.clone();
        self.runs.start(id,false,move|ctx|Box::pin(async move{
            let (organ,uid)=source.map_err(|e|e.to_string())?;
            if !nucleus::valid_uid(&uid,"r") || !organ.is_empty()&&!nucleus::valid_uid(&organ,"r"){return Err("Invalid effect reference".into())}
            let query:Protein=serde_json::from_value(serde_json::json!({
                "source":"record","where":[{"uid_eq":uid}],"fields":["uid","extension","quantity"],
                "include":{"extension":{"namespace":nucleus::shader_effect::NAMESPACE}},"limit":1
            })).map_err(|e|e.to_string())?;
            let mut stream=if organ.is_empty(){local(cell.engine.clone(),query,ctx.clone())}else{remote(sessions,organ,query)};
            let mut last=None;
            while let Some((_,rows))=stream.next().await {
                let value=rows.iter().find(|r|r["uid"].as_str()==Some(uid.as_str())).and_then(|r|{
                    if !r["extension"].is_object(){return None}
                    let quantity=match &r["quantity"]{Value::String(q)=>Some(q.clone()),Value::Number(q)=>Some(q.to_string()),_=>None};
                    Some(Reference{extension:r["extension"].to_string(),quantity})
                });
                if last.as_ref()!=Some(&value){
                    last=Some(value.clone());
                    ctx.progress(Progress{partial:Some(Reply::new(value)),..Default::default()});
                }
            }
            Ok(None)
        }));true
    }
}
