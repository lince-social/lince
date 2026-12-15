//! Portable golden contracts. No native owner, filesystem or service needed.
use nucleus::geist::{Draft, Fields, Frame, Runtime, graph::{self, Graph, Snapshot}};
use serde_json::{Value, json};

fn direct() -> Value {
    json!({"name":"Fixture", "runtime":{"graph":Graph::direct()}, "reads":{},
        "result":{"read":"/model/ready"}, "budget_ms":250})
}

fn draft(value: Value) -> Draft { serde_json::from_value(value).unwrap() }

fn real(unit:&str) -> Value {
    json!({"meaning":"Distance","unit":unit, "delivery":"value",
        "domain":{"number":{"min":-1000,"max":1000,"unit":unit}}})
}

#[test]
fn canonical_binding_bytes() {
    let mut v = direct();
    v["karma"] = json!(["z","b"]);
    v["result"] = json!({"literal":{"β":-0.0,"a":"\n\""}});
    let a = draft(v.clone());
    let bytes = graph::canonical_bytes(&a).unwrap();
    assert!(bytes.starts_with(b"geist.binding.v2\0{"));
    let text = std::str::from_utf8(&bytes).unwrap();
    assert!(text.contains(r#""result":{"literal":{"a":"\n\"","β":-0.0}}"#),"{text}");
    assert_eq!(graph::signature(&a).unwrap(), format!("sha256:{}",nucleus::fact::sha256_hex(&bytes)));
    v["karma"]=json!(["b","z"]);
    v["name"]=json!("Amostra");
    assert_eq!(bytes,graph::canonical_bytes(&draft(v.clone())).unwrap());
    v["budget_ms"]=json!(251);
    assert_ne!(bytes,graph::canonical_bytes(&draft(v.clone())).unwrap());
    v["actions"]=json!([
        {"call":{"owner":"test","member":"a","version":1}},
        {"call":{"owner":"test","member":"b","version":1}}
    ]);
    let before=graph::signature(&draft(v.clone())).unwrap();
    v["actions"].as_array_mut().unwrap().reverse();
    assert_ne!(before,graph::signature(&draft(v.clone())).unwrap());
    let encoded = serde_json::to_vec(&v).unwrap();
    assert_eq!(graph::import(&encoded).unwrap(),draft(v));
    assert!(graph::decode(br#"{"scope":{"ok":true,"\u006fk":false}}"#).is_err());
    assert!(graph::decode(br#"{"ok":1e999}"#).is_err());
}

#[test]
fn reject_unbounded_routes() {
    let mut v=direct();
    let field=v["runtime"]["graph"]["nodes"]["activation"]["outputs"]["ready"].clone();
    let g=&mut v["runtime"]["graph"];
    g["nodes"]["activation"]["inputs"]=json!({"self":{"field":field,
        "source":{"from":"output","node":"activation","port":"ready"}}});
    assert!(draft(v.clone()).validate().unwrap_err().contains("cycle"));
    let mut v=direct();
    v["runtime"]["graph"]["nodes"]["activation"]["processor"]=json!({
        "kind":"provider","name":"service","revision":"1","persistent":true,"max_microusd":1
    });
    assert!(draft(v.clone()).validate().is_err());
    v["runtime"]["graph"]["limits"]["max_microusd"]=json!(1);
    v["runtime"]["graph"]["nodes"]["activation"]["inputs"]=json!({
        "permission":{"field":field,"source":{"from":"literal","value":true}}
    });
    assert!(draft(v.clone()).validate().is_err());
    v["runtime"]["graph"]["nodes"]["activation"]["inputs"]["permission"]["disclose"]=json!(true);
    draft(v.clone()).validate().unwrap();
    v["runtime"]["graph"]["nodes"]["activation"]["version"]=json!(2);
    assert!(draft(v).validate().is_err());
    let mut delayed=direct();
    delayed["runtime"]["graph"]["retain"]=json!(true);
    delayed["runtime"]["graph"]["state"]=json!({"prior":{"domain":"boolean"}});
    delayed["initial"]=json!({"prior":false});
    delayed["memory"]=json!({"prior":{"read":"/model/ready"}});
    let node=&mut delayed["runtime"]["graph"]["nodes"]["activation"];
    node["inputs"]=json!({"old":{"source":{"from":"previous","name":"prior"},"field":field}});
    node["processor"]["fields"]["ready"]=json!({"not":{"read":"/event/old"}});
    let plan=draft(delayed);
    let mut s=Snapshot::default();
    for expected in [true,false,true,false] {
        let result=graph::rehearse(&plan,s.clone()).unwrap();
        assert_eq!(result["decision"]["result"],expected);
        s.memory=serde_json::from_value(result["decision"]["memory"].clone()).unwrap();
    }
}

#[test]
fn carriage_crossings() {
    let plan=graph::carriage("workbench".into(),"Carriage".into(),0,0.2,2_000_000_000,0.80,0.30).unwrap();
    let mut sample=Snapshot::default();
    let xs=json!([0.79,0.81,0.82,0.29,0.81,0.3,0.8,0.2,null,0.9,0.7,0.8]);
    for (i,x) in xs.as_array().unwrap().iter().enumerate() {
        sample.reads.insert("rail".into(),json!({"position_m":x}));
        let result=graph::rehearse(&plan,sample.clone()).unwrap();
        assert_eq!(result["decision"]["result"], matches!(i,1|4|11), "sample {i}");
        let actions=result["decision"]["actions"].as_array().unwrap();
        if matches!(i,1|4|11) {
            assert_eq!(actions.len(),1);
            assert_eq!(actions[0][0]["member"],"bench/target");
            assert_eq!(actions[0][0]["args"]["position_m"],0.2);
        } else { assert!(actions.is_empty()); }
        sample.memory=serde_json::from_value(result["decision"]["memory"].clone()).unwrap();
    }
}

#[test]
fn timed_conversions() {
    let mut v=direct();
    let timing=json!({"clock":"simulation","max_age_ns":"20","max_span_ns":"10","skew_ns":"3"});
    let g=&mut v["runtime"]["graph"];
    g["nodes"]["distance"]=json!({"version":1,"processor":{"kind":"convert",
        "conversion":{"kind":"real","scale":0.001,"offset":0.0}},
        "inputs":{"source":{"source":{"from":"event","path":"/x"},"field":real("mm"),"timing":timing}},
        "outputs":{"distance":real("m")}});
    g["nodes"]["compare"]=json!({"version":1,"processor":{"kind":"compute","fields":{
        "different":{"less":[{"read":"/event/a"},{"read":"/event/b"}]}}},
        "inputs":{"a":{"field":real("m"),"timing":timing,
                "source":{"from":"output","node":"distance","port":"distance"}},
            "b":{"field":real("m"),"timing":timing,"source":{"from":"event","path":"/y"}}},
        "outputs":{"different":{"domain":"boolean","meaning":"Different","delivery":"value"}}});
    g["exports"]["below"]=json!({"node":"compare","port":"different"});
    let stamp=|end:u64,payload:f64|json!({"clock":"simulation","validity":"present","payload":payload,
        "interval":{"epoch":"7","start_ns":(end-4).to_string(),"end_ns":end.to_string(),"uncertainty_ns":"1"}});
    let d=draft(v.clone());
    let mut s=Snapshot { clock:"simulation".into(),epoch:7,now_ns:100,
        event:json!({"x":stamp(91,500.),"y":stamp(92,0.6)}),..Default::default() };
    let preview = graph::rehearse(&d,s.clone()).unwrap();
    assert_eq!(preview["outputs"]["below"],true);
    assert_eq!(preview["samples"]["distance"]["before"]["source"],500.);
    assert_eq!(preview["samples"]["distance"]["after"]["distance"],0.5);
    assert_eq!(preview["samples"]["compare"]["maximum_age_ns"],"10");
    let mut downstream=v.clone();
    downstream["runtime"]["graph"]["nodes"]["compare"]["inputs"]["a"].as_object_mut().unwrap().remove("timing");
    let inherited=draft(downstream);
    assert!(graph::rehearse(&inherited,s.clone()).is_ok());
    s.event["y"]=stamp(93,0.6);
    assert!(graph::rehearse(&inherited,s.clone()).is_err());
    assert!(graph::rehearse(&d,s.clone()).is_err());
    s.event["y"]=stamp(92,0.6);
    s.now_ns=111;
    assert!(graph::rehearse(&d,s).is_err());
    v["runtime"]["graph"]["nodes"]["compare"]["inputs"]["a"]["field"]=real("ft");
    assert!(draft(v).validate().is_err());
}

#[test]
fn guarded_shared_call() {
    let mut v=direct();
    let g=&mut v["runtime"]["graph"];
    g["nodes"]["activation"]["processor"]=json!({"kind":"provider","name":"score",
        "revision":"2","persistent":false});
    g["nodes"]["activation"]["guard"]=json!({"from":"event","path":"/allow"});
    g["exports"]["again"]=g["exports"]["ready"].clone();
    v["result"]=json!({"exists":"/model/again"});
    let d=draft(v);
    let Runtime::Graph(g)=&d.runtime else { unreachable!() };
    let plan=g.prepare(&d).unwrap();
    for allow in [false,true] {
        let frame=Frame::new(Fields::new(),json!({"allow":allow}),Fields::new());
        let mut run=plan.start(&frame,"test",1,0);
        assert!(run.supply(0,Fields::new()).is_err());
        if allow {
            let (index,inputs)=run.next_call().unwrap().unwrap();
            assert!(inputs.is_empty());
            assert!(run.next_call().is_err());
            assert!(run.supply(index+1, Fields::new()).is_err());
            run.supply(index,Fields::from([("ready".to_string(),json!(true))])).unwrap();
        }
        assert!(run.next_call().unwrap().is_none());
        assert_eq!(run.finish().unwrap().len(),if allow {2} else {0});
    }
}


#[test]
fn revision_upgrade_preserves_the_selected_protocol_and_decision() {
    let legacy = draft(json!({"name":"Use once","runtime":"rule","reads":{},
        "budget_ms":500,"result":{"read":"/event/reading"}}));
    let sample = Snapshot { event:json!({"reading":1.25}), ..Default::default() };
    let upgraded=graph::migrate(&legacy,graph::Migration::default()).unwrap();
    assert_eq!(graph::rehearse(&legacy,sample.clone()).unwrap()["decision"],
        graph::rehearse(&upgraded,sample.clone()).unwrap()["decision"]);
    for (runtime, kind, name) in [
        (json!({"model":{"artifact":"regressor","inputs":[{"read":"/event/reading"}],"outputs":["x"]}}),
            "model","input0"),
        (json!({"service":{"provider":"scale","inputs":[{"read":"/event/reading"}],"outputs":["x"]}}),
            "service-v1","input0"),
        (json!({"structured":{"provider":"scale","inputs":{"a":{"read":"/event/reading"}},
            "outputs":{"x":real("m")["domain"]}}}), "structured-v1","a"),
    ] {
        let original=draft(json!({"name":"Legacy","runtime":runtime,"reads":{},
            "budget_ms":500,"result":{"read":"/model/x"}}));
        assert!(graph::migrate(&original,Default::default()).is_err());
        let mapping=serde_json::from_value(json!({
            "inputs":{(name):real("m")},"outputs":{"x":real("m")},"disclose":true})).unwrap();
        let v2=graph::migrate(&original,mapping).unwrap();
        let Runtime::Graph(g)=&v2.runtime else {panic!("upgrade")};
        assert!(g.parent.as_deref().unwrap().starts_with("cell-json:"));
        assert_eq!(json!(&g.nodes["model"].processor)["kind"],kind);
        let mut snap=sample.clone();
        snap.replies.insert("model".into(),Fields::from([("x".into(),json!(2.5))]));
        assert_eq!(graph::rehearse(&original,snap.clone()).unwrap()["decision"],
            graph::rehearse(&v2,snap).unwrap()["decision"]);
    }
}

#[test]
fn mapped_angles_wrap_and_slots_do_not_relabel_units() {
    use std::f64::consts::{FRAC_PI_2,PI};
    let mut v=direct();
    let mut a=real("rad");
    let mut b=real("deg");
    a["frame"]=json!("bottom-ccw");
    b["frame"]=json!("top-cw");
    v["runtime"]["graph"]["nodes"]["angle"]=json!({
        "version":1,"inputs":{"local":{"source":{"from":"event","path":""},"field":a}},
        "processor":{"kind":"convert","conversion":{"kind":"wrap",
            "scale":-180.0/PI,"offset":180,"period":360,"lower":-180}},
        "outputs":{"top":b}
    });
    v["runtime"]["graph"]["exports"]["angle"]=json!({"node":"angle","port":"top"});
    v["actions"]=json!([{"call":{"owner":"fixture","member":"rotate","version":1,"args":{"a":0}},
        "slots":{"/a":{"domain":a["domain"],"value":{"read":"/model/angle"}}}}]);
    assert!(draft(v.clone()).validate().unwrap_err().contains("receiving type"));
    v["actions"][0]["slots"]["/a"]["domain"]=b["domain"].clone();
    let d=draft(v);
    for (value,expected) in [(0.,-180.),(FRAC_PI_2,90.),(PI,0.),(-FRAC_PI_2,-90.),(4.*PI,-180.)] {
        let view=graph::rehearse(&d,Snapshot { event:json!(value), ..Default::default() }).unwrap();
        assert!((view["decision"]["actions"][0][0]["args"]["a"].as_f64().unwrap()-expected).abs()<1e-10);
    }
}


#[test]
fn retarget_and_reorder_preserve_ownership_and_effect_state() {
    let mut v=direct();
    v["reads"]=json!({"angle":{"owner":"sim","member":"read","subject":"hinge-a","version":1}});
    v["actions"]=json!([
        {"call":{"owner":"sim","member":"drive","subject":"hinge-a","version":1}},
        {"call":{"owner":"sim","member":"show","subject":"panel","version":1}}
    ]);
    v["initial"]=json!({"sent":false});
    v["memory"]=json!({"sent":{"literal":true}});
    v["runtime"]["graph"]["retain"]=json!(true);
    v["runtime"]["graph"]["state"]=json!({"sent":{"domain":"boolean","boundary":{"effect":{"action":0}}}});
    let mut d=draft(v);
    d.assign_roles().unwrap();
    d.swap_destinations(0,1).unwrap();
    let Runtime::Graph(g)=&d.runtime else {unreachable!()};
    assert_eq!(g.roles["role-1"].reads,["angle"]);
    assert_eq!(g.roles["role-1"].actions,[1]);
    assert_eq!(g.state["sent"].boundary,graph::StateBoundary::Effect{action:1});
    assert!(g.role_revision("role-1",vec!["".into()],&d).is_err());
    let child=g.role_revision("role-1",vec!["hinge-b".into()],&d).unwrap();
    assert_eq!(child.reads["angle"].subject,"hinge-b");
    assert_eq!(child.actions[1].call.subject,"hinge-b");
    assert_eq!(child.actions[0].call.subject,"panel");
    assert_eq!(d.actions[1].call.subject,"hinge-a");
}

#[test]
fn recorded_service_outputs_need_a_checked_decoder_before_driving_a_slot() {
    let mut v=direct();
    let text=json!({"domain":{"text":{"bytes":256}},"meaning":"Reply","delivery":"value"});
    let graph=&mut v["runtime"]["graph"];
    graph["nodes"]["service"]=json!({"version":1,
        "processor":{"kind":"provider","name":"external","persistent":true,"revision":"4"},
        "inputs":{"instruction":{"source":{"from":"event","path":"/instruction"},"field":text,"disclose":true}},
        "outputs":{"response":text}});
    graph["nodes"]["decode"]=json!({"version":1,
        "processor":{"kind":"convert","conversion":{"kind":"parse-json","path":"/strength"}},
        "inputs":{"text":{"source":{"from":"output","node":"service","port":"response"},"field":text}},
        "outputs":{"y":real("N·s")}});
    graph["exports"]["jump"]=json!({"node":"decode","port":"y"});
    v["actions"]=json!([{"call":{"owner":"sim","member":"impulse","version":1,
        "subject":"chair","args":{"up":0}},
        "slots":{"/up":{"domain":{"number":{"min":0,"max":12,"unit":"N·s"}},
            "value":{"read":"/model/jump"}}}}]);
    let draft=draft(v);
    let replay=|response:&str|graph::rehearse(&draft,Snapshot{
        event:json!({"instruction":"jump"}),
        replies:Fields::from([("service".into(),Fields::from([("response".into(),json!(response))]))]),
        ..Default::default()
    });
    let preview=replay(r#"{"strength":12}"#).unwrap();
    assert_eq!(preview["decision"]["actions"][0][0]["args"]["up"],12);
    assert_eq!(preview["external_calls"],0);
    assert_eq!(preview["applied"],false);
    for denied in ["please jump",r#"{"strength":"12"}"#,r#"{"strength":13}"#,
        r#"{"strength":1,"strength":12}"#] {
        assert!(replay(denied).is_err());
    }
}

#[test]
fn disclosure_includes_earlier_conversions_and_control_dependencies() {
    let mut v=direct();
    let g=&mut v["runtime"]["graph"];
    let field=real("m");
    g["nodes"]["position"]=json!({"version":1,
        "processor":{"kind":"convert","conversion":{"kind":"identity"}},
        "inputs":{"in":{"source":{"from":"event","path":"/x"},"field":field}},
        "outputs":{"out":field}});
    g["nodes"]["provider"]=json!({"version":1,
        "processor":{"kind":"provider","name":"tracking","persistent":true,
            "revision":"revision-one","read_only":true},
        "guard":{"from":"output","node":"activation","port":"ready"},
        "inputs":{"distance":{"source":{"from":"output","node":"position","port":"out"},
            "field":field,"disclose":true}},"outputs":{"next":field}});
    g["limits"]["calls"]=json!(1);
    g["exports"]["next"]=json!({"node":"provider","port":"next"});
    let info=graph::explain(&draft(v.clone())).unwrap();
    let sink=&info["disclosures"][0];
    assert_eq!(sink["node"],"provider");
    assert_eq!(sink["upstream"],json!([0,1]));
    assert_eq!(info["order"],json!(["activation","position","provider"]));
    v["runtime"]["graph"]["nodes"]["provider"]["inputs"]["distance"]["disclose"]=json!(false);
    assert!(graph::explain(&draft(v)).is_err());
}


#[test]
fn only_a_live_press_can_own_a_bounded_private_motion() {
    let mut v=direct();
    v["reads"]["control"]=json!({"owner":"desktop","member":"event","version":1,
        "subject":"button","part":["key/hold"]});
    v["runtime"]["graph"]["trigger"]=json!({"source":"control","event":"pressed","max_age_ms":200});
    v["runtime"]["graph"]["groups"]=json!([{"key":"hold","lifetime":"held","atomic":true,"actions":[0]}]);
    v["actions"]=json!([{"call":{"owner":"desktop","version":1,"member":"bench/target",
        "subject":"drive","args":{"selection":"cart","axis":0,"position_m":0.1,"duration_ns":200000000}}}]);
    draft(v.clone()).validate().unwrap();
    for (field,value) in [
        ("/runtime/graph/trigger/event",json!("activated")),
        ("/actions/0/call/member",json!("bench/keep")),
        ("/actions/0/call/args/duration_ns",json!(61_000_000_000u64)),
    ] {
        let mut invalid=v.clone();
        *invalid.pointer_mut(field).unwrap()=value;
        assert!(draft(invalid).validate().is_err(),"{field}");
    }
    v["runtime"]["graph"]["groups"][0]["retry_unapplied"]=json!(true);
    assert!(draft(v).validate().is_err());
}
