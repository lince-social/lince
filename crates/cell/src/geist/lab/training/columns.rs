//! Replay the same typed conversions at the observation boundary. The target,
//! proposal and ensuing effect are deliberately absent from this frame. This
//! path has neither a provider registry nor an authority to fetch media.
use super::*;
use nucleus::geist::graph::{Prepared,Processor};
use std::collections::BTreeMap;

pub(super) struct Columns {
    pub revision:String,
    plan:Prepared,
    last:BTreeMap<u64,(Revision,u64,u64,i64)>,
    remaining:usize,
}

impl Columns {
    pub fn new(draft:&Draft,snapshot:&Snapshot,rows:usize)->Result<Self,String> {
        draft.validate_routes()?;
        let Runtime::Graph(graph)=&draft.runtime else {
            return Err("Use a typed processing graph for recorded columns".into());
        };
        let width=snapshot.schema.inputs.len();
        if rows==0 || width==0 || width!=graph.exports.len()
            || rows.saturating_mul(width)>4<<20 || !draft.actions.is_empty()
            || !draft.memory.is_empty() || draft.wake.is_some() || !graph.signals.is_empty()
            || graph.trigger.is_some() || graph.channel.is_some()
            || graph.nodes.values().any(|n|!matches!(n.processor,
                Processor::Compute{..}|Processor::Convert{..}))
            || rows.saturating_mul(graph.nodes.len())>1<<20
            || nucleus::json::encoded_len(draft).map_err(error)?>1<<20
        {
            return Err("Select recorded decisions and a bounded conversion graph without effects, model calls or live inputs".into());
        }
        snapshot.validate()?;
        let plan=graph.prepare(draft)?;
        for c in &snapshot.schema.inputs {
            let port=graph.exports.get(&c.name).ok_or_else(||format!("No encoded column {}",c.name))?;
            let field=&graph.nodes[&port.node].outputs[&port.port];
            if field.unit.as_deref().unwrap_or("1")!=c.unit {
                return Err(format!("Convert {} into {} first",c.name,c.unit));
            }
        }
        Ok(Self{revision:digest(draft)?,plan,last:BTreeMap::new(),remaining:128<<20})
    }

    pub fn row(&mut self,snapshot:&Snapshot,d:&Demonstration,t:&Trace)->Result<Vec<f64>,String>{
        if !d.inputs.is_empty(){
            return Err("Use either the saved encoder or per-row input expressions".into());
        }
        if let Some((key,epoch,seq,time))=self.last.get(&d.episode)
            && (key!=&d.binding || *epoch!=t.epoch || *seq>=t.sequence || *time>t.issued_at_ms)
        {
            return Err("Record decisions in source order. Start a new episode after replacement or reset".into());
        }
        self.last.insert(d.episode,(d.binding.clone(),t.epoch,t.sequence,t.issued_at_ms));
        self.remaining=self.remaining.checked_sub(nucleus::json::encoded_len(t).map_err(error)?)
            .ok_or("Reduce the recorded byte count")?;
        let now=u64::try_from(t.issued_at_ms).ok().and_then(|v|v.checked_mul(1_000_000))
            .ok_or("Unsupported observation clock")?;
        let frame=Frame::new(t.reads.clone(),t.event.clone(),t.memory.clone());
        let mut run=self.plan.start(&frame,"unix",t.epoch,now);
        if run.next_call()?.is_some(){ return Err("Live work unavailable while collecting columns".into()); }
        self.remaining=self.remaining.checked_sub(run.bytes_used()).ok_or("Reduce converted data size")?;
        let fields=run.finish()?;
        snapshot.schema.inputs.iter().map(|channel|{
            let raw=fields.get(&channel.name).ok_or_else(||format!("Unavailable column {}",channel.name))?;
            let value=nucleus::geist::numeric(raw)?;
            if !channel.accepts(value){return Err(format!("Out-of-range column {}",channel.name));}
            Ok(value)
        }).collect()
    }
}
