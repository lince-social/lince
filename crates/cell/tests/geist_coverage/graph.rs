//! Graph members are parameters, not ambient access to a model or shell.
//! Run the actual evaluator and its admission checks. For the external
//! boundary supply a controlled reply, never claim an outside side effect.
use super::*;
use management::Receipts;
use nucleus::geist::{Domain,Draft,Expr,Fields,Frame,Runtime,graph::*,stream::Delivery};

fn keep(out:&mut Receipts, family:&str, member:&str, observed:&Value, refusal:&str) {
    let receipt=json!({"kind":"graph parameter","refusal":refusal,
        "digest":nucleus::json::sha256_hex(observed).unwrap(),"external_effect":false});
    assert!(out.insert(format!("{family}/{member}"),receipt).is_none());
}

fn direct()->Value {
    json!({"name":"Private connection","runtime":{"graph":Graph::direct()},"reads":{},
        "result":{"read":"/model/ready"},"budget_ms":250})
}

fn draft(value:Value)->Draft {serde_json::from_value(value).unwrap()}

fn inputs(out:&mut Receipts) {
    let mut base=direct();
    base["initial"]=json!({"ready":true});
    base["reads"]["record"]=json!({"owner":"protein","member":"record","version":1,"subject":"sample"});
    let g=&mut base["runtime"]["graph"];
    g["retain"]=json!(true);
    g["state"]=json!({"ready":{"domain":"boolean","boundary":"observation"}});
    let field=g["nodes"]["activation"]["outputs"]["ready"].clone();
    g["nodes"]["feed"]=g["nodes"]["activation"].clone();
    g["nodes"]["activation"]["processor"]=json!({"kind":"compute","fields":{"ready":{"read":"/event/value"}}});
    for (name,source,invalid) in [
        ("event",json!({"from":"event","path":"/ok"}),json!({"from":"event","path":"ok"})),
        ("read",json!({"from":"read","name":"record","path":"/ok"}),json!({"from":"read","name":"missing","path":"/ok"})),
        ("previous",json!({"from":"previous","name":"ready"}),json!({"from":"previous","name":"missing"})),
        ("formula",json!({"from":"formula","expr":{"read":"/event/ok"}}),json!({"from":"formula","expr":{"read":"/model/ok"}})),
        ("literal",json!({"from":"literal","value":true}),json!({"from":"literal","value":"true"})),
        ("output",json!({"from":"output","node":"feed","port":"ready"}),json!({"from":"output","node":"activation","port":"ready"})),
    ] {
        let mut value=base.clone();
        value["runtime"]["graph"]["nodes"]["activation"]["inputs"]=json!({"value":{"source":source,"field":field}});
        let d=draft(value.clone());
        d.validate().unwrap();
        let Runtime::Graph(g)=&d.runtime else {unreachable!()};
        let mut frame=Frame::new([("record".into(),json!({"ok":true}))].into(),json!({"ok":true}),d.initial.clone());
        let prepared=g.prepare(&d).unwrap();
        let mut evaluation=prepared.start(&frame,"test",1,1);
        assert!(evaluation.next_call().unwrap().is_none());
        let returned=evaluation.finish().unwrap();
        frame.model(returned);
        assert_eq!(frame.resolve(&d).unwrap().result,true);
        value["runtime"]["graph"]["nodes"]["activation"]["inputs"]["value"]["source"]=invalid;
        let why=draft(value).validate().unwrap_err();
        keep(out,"graph-sources",name,&json!([source,true]),&why);
        if name=="output" {
            keep(out,"processors","compute",&json!([source,true]),&why);
            keep(out,"runtimes","graph",&json!(d),&why);
        }
    }
}

fn integer()->Field {
    Field{domain:Domain::Integer{min:0,max:10},meaning:"Item count".into(),
        unit:None,frame:None,delivery:Delivery::Value}
}

fn processors(out:&mut Receipts) {
    let vector=||vec!["input0".to_owned()];
    let outputs=||vec!["ready".to_owned()];
    for (name,processor) in [
        ("convert",Processor::Convert{conversion:Conversion::Identity}),
        ("model",Processor::Model{artifact:"policy".into(),inputs:vector(),outputs:outputs()}),
        ("service-v1",Processor::ServiceV1{provider:"local".into(),inputs:vector(),outputs:outputs()}),
        ("structured-v1",Processor::StructuredV1{provider:"local".into()}),
        ("command",Processor::Command{uid:"sample".into(),revision:1,host:"private".into()}),
        ("provider",Processor::Provider{name:"isolated".into(),persistent:true,revision:"sample".into(),
            read_only:true,max_microusd:0}),
    ] {
        let mut value=direct();
        value["runtime"]["graph"]["nodes"]["activation"]=json!({
            "version":1,"processor":processor,"outputs":{"ready":integer()},
            "inputs":{"input0":{"source":{"from":"literal","value":4},"field":integer(),"disclose":true}}
        });
        let d=draft(value.clone());
        d.validate().unwrap();
        let Runtime::Graph(g)=&d.runtime else {unreachable!()};
        let frame=Frame::new(Fields::new(),Value::Null,Fields::new());
        let prepared=g.prepare(&d).unwrap();
        let mut evaluation=prepared.start(&frame,"test",1,1);
        let pending=evaluation.next_call().unwrap();
        let why=if name=="convert" {
            assert!(pending.is_none());
            value["runtime"]["graph"]["nodes"]["activation"]["outputs"]["ready"]["meaning"]=json!("Distance");
            draft(value).validate().unwrap_err()
        } else {
            let (index,args)=pending.unwrap();
            assert_eq!(args["input0"],4);
            let refusal=evaluation.supply(index,[("ready".into(),json!(11))].into()).unwrap_err();
            evaluation.supply(index,[("ready".into(),json!(4))].into()).unwrap();
            assert!(evaluation.next_call().unwrap().is_none());
            value["runtime"]["graph"]["limits"]["calls"]=json!(0);
            assert!(draft(value).validate().is_err());
            refusal
        };
        let returned=evaluation.finish().unwrap();
        assert_eq!(returned["ready"],4);
        keep(out,"processors",name,&json!([processor,returned]),&why);
    }
}

fn runtimes(out:&mut Receipts) {
    let mut original=draft(direct());
    let args=||vec![Expr::Literal(json!(4))];
    let results=||vec!["ready".to_owned()];
    for (name,legacy) in [
        ("model",Runtime::Model{artifact:"policy".into(),inputs:args(),outputs:results()}),
        ("service",Runtime::Service{provider:"loop".into(),inputs:args(),outputs:results()}),
        ("structured",Runtime::Structured{provider:"loop".into(),inputs:[("input0".into(),args().remove(0))].into(),
            outputs:[("ready".into(),integer().domain)].into()}),
        ("rule",Runtime::Rule),
    ] {
        original.runtime=legacy;
        let mut mapping=Migration::default();
        if name=="rule" {
            original.result=Some(Expr::Literal(json!(true)));
        } else {
            mapping.disclose=true;
            mapping.inputs.insert("input0".into(),integer());
            mapping.outputs.insert("ready".into(),integer());
        }
        let revised=migrate(&original,mapping.clone()).unwrap();
        let Runtime::Graph(g)=&revised.runtime else {unreachable!()};
        let mut frame=Frame::new(Fields::new(),Value::Null,Fields::new());
        let prepared=g.prepare(&revised).unwrap();
        let mut evaluation=prepared.start(&frame,"test",1,1);
        if name!="rule" {
            let (index,values)=evaluation.next_call().unwrap().unwrap();
            assert_eq!(values["input0"],4);
            evaluation.supply(index,[("ready".into(),json!(6))].into()).unwrap();
        }
        assert!(evaluation.next_call().unwrap().is_none());
        let returned=evaluation.finish().unwrap();
        frame.model(returned);
        let result=frame.resolve(&revised).unwrap().result;
        assert_eq!(result,if name=="rule" {json!(true)}else{json!(6)});
        mapping.inputs.insert("unknown".into(),integer());
        let why=migrate(&original,mapping).unwrap_err();
        // The rule runtime already has a direct slot assertion in typed.rs.
        if name!="rule" {keep(out,"runtimes",name,&result,&why);}
    }
}

fn owners(out:&mut Receipts) {
    let mut base=direct();
    base["actions"]=json!([{"call":{"owner":"desktop","version":1,"member":"bench/target",
        "subject":"drive","args":{"selection":"cart","axis":0,"position_m":0.1,"duration_ns":200000000}}}]);
    base["runtime"]["graph"]["retain"]=json!(true);
    let press=|d:&mut Value|{
        d["reads"]["control"]=json!({"owner":"desktop","member":"event","version":1,
            "subject":"button","part":["key/hold"]});
        d["runtime"]["graph"]["trigger"]=json!({"source":"control","event":"pressed","max_age_ms":200});
    };
    for (name,boundary) in [
        ("observation",json!("observation")),("inference",json!("inference")),("effect",json!({"effect":{"action":0}}))
    ] {
        let mut value=base.clone();
        value["initial"]=json!({"seen":false});
        value["memory"]=json!({"seen":{"read":"/model/ready"}});
        value["runtime"]["graph"]["state"]=json!({"seen":{"domain":"boolean","boundary":boundary}});
        let d=draft(value.clone());
        d.validate().unwrap();
        let Runtime::Graph(g)=&d.runtime else {unreachable!()};
        let mut frame=Frame::new(Fields::new(),Value::Null,d.initial.clone());
        let prepared=g.prepare(&d).unwrap();
        let mut evaluation=prepared.start(&frame,"test",1,1);
        assert!(evaluation.next_call().unwrap().is_none());
        let returned=evaluation.finish().unwrap();
        frame.model(returned);
        assert_eq!(frame.resolve(&d).unwrap().memory["seen"],true);
        if name=="effect" {value["actions"]=json!([])} else {value["initial"]["seen"]=json!(0)}
        let why=draft(value).validate().unwrap_err();
        keep(out,"state-boundaries",name,&json!([boundary,true]),&why);
    }
    for (name,lifetime) in [
        ("once",json!("once")),("held",json!("held")),
        ("sequence",json!({"sequence":{"duration_ms":200}})),("renew",json!({"renew":{"max_age_ms":100}})),
    ] {
        let mut value=base.clone();
        value["runtime"]["graph"]["groups"]=json!([{"key":"move","lifetime":lifetime,"atomic":true,"actions":[0]}]);
        if name=="held" {press(&mut value);}
        if name=="renew" {
            value["wake"]=json!({"period_ms":100,"limit":2});
            value["actions"][0]["call"]["args"]=json!({"max_age_ms":100});
            value["actions"][0]["call"]["member"]=json!("bench/keep");
        }
        let d=draft(value.clone());
        d.validate().unwrap();
        let Runtime::Graph(g)=&d.runtime else {unreachable!()};
        assert_eq!(g.held(),name=="held");
        match name {
            "held"=>value["runtime"]["graph"]["trigger"]["event"]=json!("activated"),
            "sequence"=>value["actions"][0]["call"]["args"]["duration_ns"]=json!(200000001),
            "renew"=>value["wake"]["period_ms"]=json!(101),
            _=>value["runtime"]["graph"]["groups"][0]["actions"]=json!([1]),
        }
        let why=draft(value).validate().unwrap_err();
        keep(out,"lifetimes",name,&json!(g.groups),&why);
    }
    for name in ["owner","boundary","job"] {
        let mut value=base.clone();
        value["runtime"]["graph"]["channel"]=json!({"kind":name,"name":"completion"});
        let why=draft(value.clone()).validate().unwrap_err();
        match name {
            "owner"=>press(&mut value),
            "boundary"=>value["wake"]=json!({"period_ms":100,"limit":2}),
            _=>value["actions"][0]["call"]=json!({"owner":"laboratory","member":"train","version":1}),
        }
        let d=draft(value);
        d.validate().unwrap();
        let Runtime::Graph(g)=&d.runtime else {unreachable!()};
        let prepared=g.prepare(&d).unwrap();
        assert_eq!(prepared.graph().channel,g.channel);
        keep(out,"graph-channels",name,&json!(g.channel),&why);
    }
}

pub(super) fn exercise(out:&mut Receipts) {
    inputs(out);
    processors(out);
    runtimes(out);
    owners(out);
}
