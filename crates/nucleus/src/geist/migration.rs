//! Lossless upgrade of the envelope around legacy readers. Missing semantics
//! must be supplied by the operator before offering a new revision.
use super::{Draft, Expr, Fields, Runtime,graph::{Field,Graph,Input,Node,Port,Processor,Source,State}};
use serde::{Deserialize,Serialize};
use schemars::JsonSchema;

#[derive(Clone,Default,Debug,PartialEq,Serialize,Deserialize,JsonSchema)]
#[serde(default,deny_unknown_fields)]
pub struct Migration {
    /// Legacy vectors use keys input0, input1, ... in declaration order.
    pub inputs: Fields<Field>,
    pub outputs: Fields<Field>,
    pub state: Fields<State>,
    pub disclose: bool,
    pub retain: bool,
}

pub fn migrate(original:&Draft, mapping:Migration)->Result<Draft,String> {
    original.validate()?;
    let mut draft=original.clone();
    let mut g=Graph::direct();
    g.parent=Some(format!("cell-json:{}",crate::json::sha256_hex(original).map_err(|e|e.to_string())?));
    g.retain=mapping.retain;
    g.state=mapping.state;
    let numbered=|inputs:&[Expr]| inputs.iter().enumerate().map(|(i,e)|(format!("input{i}"),e.clone())).collect::<Vec<_>>();
    let (expressions,processor)=match &original.runtime {
        Runtime::Graph(_) => return Err("Already a version 2 binding".into()),
        Runtime::Rule => {
            if !mapping.inputs.is_empty() || !mapping.outputs.is_empty() {
                return Err("A direct rule has no model fields".into());
            }
            draft.runtime=Runtime::Graph(Box::new(g));
            draft.validate()?;
            return Ok(draft);
        }
        Runtime::Model{artifact,inputs,outputs}=>{
            let ordered=numbered(inputs);
            let inputs=ordered.iter().map(|(n,_)|n.clone()).collect();
            (ordered,Processor::Model{artifact:artifact.clone(),inputs,outputs:outputs.clone()})
        }
        Runtime::Service{provider,inputs,outputs}=>{
            let ordered=numbered(inputs);
            let inputs=ordered.iter().map(|(n,_)|n.clone()).collect();
            (ordered,Processor::ServiceV1{provider:provider.clone(),inputs,outputs:outputs.clone()})
        }
        Runtime::Structured{provider,inputs,outputs}=>{
            if outputs.len()!=mapping.outputs.len() || outputs.iter().any(|(k,d)|
                mapping.outputs.get(k).is_none_or(|f|&f.domain!=d)) {
                return Err("Preserve every declared structured result domain".into());
            }
            (inputs.clone().into_iter().collect(),Processor::StructuredV1{provider:provider.clone()})
        }
    };
    if expressions.len()!=mapping.inputs.len() { return Err("Map every legacy input".into()); }
    let mut inputs=Fields::new();
    for (name,expr) in expressions {
        let field=mapping.inputs.get(&name).ok_or_else(||format!("Supply the meaning and unit for {name}"))?.clone();
        inputs.insert(name,Input{field,source:Source::Formula{expr},optional:false,fallback:None,
            timing:None,queue:None,disclose:mapping.disclose});
    }
    let key="model".to_owned();
    g.nodes=Fields::from([(key.clone(),Node{version:1,processor,inputs,guard:None,
        outputs:mapping.outputs.clone()})]);
    g.exports=mapping.outputs.into_keys().map(|port|(port.clone(),Port{node:key.clone(),port})).collect();
    draft.runtime=Runtime::Graph(Box::new(g));
    draft.validate()?;
    Ok(draft)
}
