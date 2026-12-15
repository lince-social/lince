//! Exercise Karma's real Program proof and frozen evaluator. The occurrence
//! inputs here are explicit fixtures. They do not attest to delivery from a
//! device, a live clock or a remote peer.
use super::*;
use management::Receipts;
use nucleus::karma::{
    CandidateRoute,DatumState,DurationMs,EvaluationLimits,EvaluationResult,
    ExpressionAst,FrozenEvaluationContext,InputBinding,InputSource,LateEventPolicy,LiteralValue,
    LocalId,NodeAst,NodeOperation as Op,OutputRef,ParameterDefinition,PortContract,ProgramAst,
    ProgramSchema,ReferenceKind,ResolvedReference,Sensitivity,SimulationStatePolicy,Slug,
    StateContract,StateMigrationPolicy,StatePersistence,StateResetPolicy,ThresholdDirection,
    TimestampMs,TriggerSource,TypedUid,ValueType,evaluate_program,
};
use std::collections::BTreeMap;

fn id(name:&str)->LocalId { LocalId::new(name).unwrap() }
fn int(value:i64)->LiteralValue { LiteralValue::I64{value} }
fn flag(value:bool)->LiteralValue { LiteralValue::Bool{value} }
fn at(offset:i64)->TimestampMs {
    TimestampMs::parse_canonical("2026-07-22T00:00:00.000Z").unwrap()
        .checked_add(DurationMs::new(offset)).unwrap()
}
fn reference(kind:ReferenceKind, prefix:&str)->ResolvedReference {
    ResolvedReference{target:TypedUid::new(kind,nucleus::new_uid(prefix)).unwrap(),display_slug:None}
}
fn port(value_type:ValueType)->PortContract {
    PortContract{value_type,sensitivity:Sensitivity::Secret,freshness:None}
}
fn from(node:&str)->OutputRef { OutputRef{node:id(node),port:id("value")} }
fn binding(node:&str,expected_type:ValueType)->InputBinding {
    InputBinding{source:from(node),expected_type}
}
fn boundary(operation:Op,value_type:ValueType)->NodeAst {
    NodeAst{inputs:Default::default(),outputs:[(id("value"),port(value_type))].into(),operation}
}
fn signal(value_type:ValueType)->NodeAst {
    boundary(Op::Input{source:InputSource::Signal{signal:reference(ReferenceKind::Signal,"r")},
        output:id("value")},value_type)
}
fn state()->StateContract {
    StateContract{persistence:StatePersistence::Program,reset:StateResetPolicy::OnRevisionChange,
        late_event:LateEventPolicy::Reject,migration:StateMigrationPolicy::RequireExplicit,
        simulation:SimulationStatePolicy::Clone}
}
fn program(node:NodeAst)->ProgramAst {
    ProgramAst{schema:ProgramSchema::V1,slug:Slug::new("private.receipt").unwrap(),
        purpose:"Check one frozen occurrence and its refusal".into(),tags:Default::default(),
        parameters:Default::default(),nodes:[(id("source"),node)].into(),
        outputs:[(id("value"),from("source"))].into(),required_capabilities:Default::default()}
}
fn context(value:LiteralValue)->FrozenEvaluationContext {
    FrozenEvaluationContext{boundary_values:[(id("source"),value)].into(),..Default::default()}
}
fn run(program:&ProgramAst,context:&FrozenEvaluationContext)->EvaluationResult {
    let result=evaluate_program(program,context,EvaluationLimits::default()).unwrap();
    assert_eq!(result.trace.len(),program.nodes.len());
    assert_eq!(result,evaluate_program(program,context,EvaluationLimits::default()).unwrap());
    result
}
fn refuses(program:&ProgramAst,context:&FrozenEvaluationContext) {
    assert!(evaluate_program(program,context,EvaluationLimits::default()).is_err());
}
fn save(out:&mut Receipts,key:&str,result:&EvaluationResult,refused:&str) {
    let proof=json!({"kind":"proved frozen Karma occurrence",
        "digest":nucleus::json::sha256_hex(result).unwrap(),"refusal":refused});
    assert!(out.insert(key.into(),proof).is_none(),"Duplicate Program receipt {key}");
}

pub(super) fn sources(out:&mut Receipts) {
    use TriggerSource as Trigger;
    for (name,source) in [
        ("manual",Trigger::Manual),("startup",Trigger::Startup),("sync",Trigger::Sync),
        ("owner",Trigger::Owner{channel:id("sample")}),
        ("boundary",Trigger::Boundary{channel:id("sample")}),
        ("job",Trigger::Job{channel:id("sample")}),
        ("fact",Trigger::Fact{record:Some(reference(ReferenceKind::Record,"r")),
            concept:Some(reference(ReferenceKind::Concept,"c"))}),
        ("frequency",Trigger::Frequency{frequency:reference(ReferenceKind::Frequency,"r")}),
        ("signal",Trigger::Signal{signal:reference(ReferenceKind::Signal,"r")}),
        ("decision",Trigger::Decision{decision:reference(ReferenceKind::Decision,"r")}),
        ("receipt",Trigger::Receipt{receipt:reference(ReferenceKind::Receipt,"r")}),
    ] {
        let graph=program(boundary(Op::Trigger{source,output:id("value")},ValueType::Bool));
        refuses(&graph,&Default::default());
        let result=run(&graph,&context(flag(true)));
        assert_eq!(result.outputs[&id("value")],flag(true));
        save(out,&format!("triggers/{name}"),&result,"missing frozen trigger");
        if name=="manual" { save(out,"karma/trigger",&result,"missing frozen trigger"); }
    }
    for (name,source) in [
        ("record-quantity",InputSource::RecordQuantity{record:reference(ReferenceKind::Record,"r")}),
        ("saved-protein",InputSource::SavedProtein{view:reference(ReferenceKind::View,"r")}),
        ("signal",InputSource::Signal{signal:reference(ReferenceKind::Signal,"r")}),
        ("captured-fact",InputSource::CapturedFact{fact:reference(ReferenceKind::Fact,"f")}),
        ("parameter",InputSource::Parameter{parameter:id("sample")}),
    ] {
        let mut graph=program(boundary(Op::Input{source,output:id("value")},ValueType::I64));
        refuses(&graph,&Default::default());
        let (event,reason)=if name=="parameter" {
            graph.parameters.insert(id("sample"),ParameterDefinition{
                value_type:ValueType::I64,default:int(4),mutable:true});
            assert_eq!(run(&graph,&Default::default()).outputs[&id("value")],int(4));
            (FrozenEvaluationContext{parameter_values:[(id("sample"),int(18))].into(),
                ..Default::default()},"missing parameter declaration")
        } else {(context(int(18)),"missing frozen boundary")};
        let result=run(&graph,&event);
        assert_eq!(result.outputs[&id("value")],int(18));
        save(out,&format!("inputs/{name}"),&result,reason);
        if name=="record-quantity" { save(out,"karma/input",&result,reason); }
    }
}

fn connected(operation:Op,input:ValueType,output:ValueType,pulses:bool)->ProgramAst {
    let mut graph=program(signal(input.clone()));
    let mut outputs=BTreeMap::from([(id("value"),port(output))]);
    if pulses {
        for pulse in ["entered","left"] { outputs.insert(id(pulse),port(ValueType::Bool)); }
    }
    graph.nodes.insert(id("control"),NodeAst{
        inputs:[(id("input"),binding("source",input))].into(),outputs,operation});
    graph.outputs.insert(id("value"),from("control"));
    graph
}

pub(super) fn controls(out:&mut Receipts) {
    let delay=connected(Op::Delay{input:id("input"),output:id("value"),initial:int(2),state:state()},
        ValueType::I64,ValueType::I64,false);
    let first=run(&delay,&context(int(7)));
    assert_eq!(first.outputs[&id("value")],int(2));
    assert_eq!(first.state_updates[&id("control")],int(7));
    let mut next=context(int(11));
    next.delay_state=first.state_updates;
    let delayed=run(&delay,&next);
    assert_eq!(delayed.outputs[&id("value")],int(7));
    next.delay_state.insert(id("control"),flag(false));
    refuses(&delay,&next);
    save(out,"karma/delay",&delayed,"wrong delayed value type");

    let derive=connected(Op::Derive{expressions:[(id("value"),ExpressionAst::Input{input:id("input")})].into()},
        ValueType::I64,ValueType::I64,false);
    let result=run(&derive,&context(int(15)));
    assert_eq!(result.outputs[&id("value")],int(15));
    let mut wrong=derive.clone();
    wrong.nodes.get_mut(&id("control")).unwrap().inputs.clear();
    refuses(&wrong,&context(int(15)));
    save(out,"karma/derive",&result,"expression input is unbound");

    let threshold=connected(Op::Threshold{input:id("input"),active:id("value"),entered:id("entered"),
        left:id("left"),direction:ThresholdDirection::Above,enter:int(10),exit:int(8),
        initial_active:false,state:state()},ValueType::I64,ValueType::Bool,true);
    let mut event=context(int(10));
    let entered=run(&threshold,&event);
    assert_eq!(entered.outputs[&id("value")],flag(true));
    event.control_state=entered.control_state_updates;
    event.boundary_values.insert(id("source"),int(9));
    assert_eq!(run(&threshold,&event).outputs[&id("value")],flag(true));
    event.boundary_values.insert(id("source"),int(8));
    let left=run(&threshold,&event);
    assert_eq!(left.outputs[&id("value")],flag(false));
    refuses(&threshold,&context(flag(true)));
    save(out,"karma/threshold",&left,"boolean at an integer boundary");

    for (name,op,expected) in [
        ("debounce",Op::Debounce{input:id("input"),stable:id("value"),entered:id("entered"),
            left:id("left"),for_at_least:DurationMs::new(250),initial:false,state:state()},[false,false,true]),
        ("cooldown",Op::Cooldown{input:id("input"),allowed:id("value"),
            cooldown:DurationMs::new(250),state:state()},[true,false,true]),
        ("rate-limit",Op::RateLimit{input:id("input"),allowed:id("value"),
            max:1,window:DurationMs::new(250),state:state()},[true,false,true]),
    ] {
        let graph=connected(op,ValueType::Bool,ValueType::Bool,name=="debounce");
        let mut event=context(flag(true));
        refuses(&graph,&event);
        for (offset,expected) in [0,249,250].into_iter().zip(expected) {
            event.logical_at=Some(at(offset));
            let result=run(&graph,&event);
            assert_eq!(result.outputs[&id("value")],flag(expected),"{name} at {offset}");
            if offset==250 { save(out,&format!("karma/{name}"),&result,"missing logical time"); }
            event.control_state=result.control_state_updates;
        }
    }
}

pub(super) fn candidates(out:&mut Receipts) {
    let template=Slug::new("private.candidate").unwrap();
    let kind=ValueType::Candidate{route:CandidateRoute::Recommend,template:template.clone(),
        fields:[(id("amount"),ValueType::I64)].into()};
    let operation=Op::RouteCandidate{condition:id("input"),output:id("value"),
        route:CandidateRoute::Recommend,template:template.clone(),fields:[(id("amount"),id("amount"))].into()};
    let mut graph=connected(operation,ValueType::Bool,ValueType::Datum{value:Box::new(kind.clone())},false);
    graph.nodes.insert(id("amount"),signal(ValueType::I64));
    graph.nodes.get_mut(&id("control")).unwrap().inputs.insert(id("amount"),binding("amount",ValueType::I64));
    let mut event=context(flag(false));
    refuses(&graph,&event);
    event.boundary_values.insert(id("amount"),int(3));
    let missing=run(&graph,&event);
    assert_eq!(missing.outputs[&id("value")],LiteralValue::Datum{value_type:Box::new(kind.clone()),
        state:DatumState::Missing,value:None});
    event.boundary_values.insert(id("source"),flag(true));
    let candidate=run(&graph,&event);
    assert_eq!(candidate.outputs[&id("value")],LiteralValue::Datum{value_type:Box::new(kind),
        state:DatumState::Value,value:Some(Box::new(LiteralValue::Candidate{
            route:CandidateRoute::Recommend,template,fields:[(id("amount"),int(3))].into()}))});
    save(out,"karma/route-candidate",&candidate,"missing candidate amount");
}

pub(super) fn manual()->ProgramAst {
    let template=Slug::new("private.move").unwrap();
    let route=CandidateRoute::Act;
    let mut graph=program(boundary(Op::Trigger{source:TriggerSource::Manual,output:id("value")},ValueType::Bool));
    let mut action=boundary(Op::RouteCandidate{condition:id("guard"),output:id("value"),route,
        template:template.clone(),fields:Default::default()},ValueType::Datum{
            value:Box::new(ValueType::Candidate{route,template,fields:Default::default()})});
    action.inputs.insert(id("guard"),binding("source",ValueType::Bool));
    graph.nodes.insert(id("move"),action);
    for node in graph.nodes.values_mut() {
        for port in node.outputs.values_mut() {port.sensitivity=Sensitivity::Private;}
    }
    graph.outputs.insert(id("value"),from("move"));
    graph
}
