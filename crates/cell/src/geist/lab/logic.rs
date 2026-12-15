//! Drive both read-only members through the same Cell routing as a saved
//! rule. This fixture intentionally never attaches a desktop or worker.
use super::*;

#[tokio::test]
async fn kernel_forms_and_connections_work_without_a_mounted_desktop() {
    let root=tempfile::tempdir().unwrap();
    let engine=Arc::new(Engine::open_memory().await.unwrap());
    crate::geist::install(&engine,"cell".into(),root.path().into()).unwrap();
    let schema=engine.geist(None,Request::Describe{owner:Some("laboratory".into()),member:None})
        .await.unwrap();
    let call=|member:&str,args:Value| Call {
        owner:"laboratory".into(),version:1,member:member.into(),subject:String::new(),part:vec![],args,
    };
    let form=|args:Value| Request::Read{call:call("form",args)};
    let ports=|args:Value| Request::Read{call:call("ports",args)};
    let mut program=schema["logic"]["form"]["example"].clone();
    let mut link=schema["logic"]["ports"]["example"].clone();

    // The extra checked nodes exercise each arithmetic, comparison and
    // logic operation, including a real conversion of an integer result.
    program["nodes"].as_array_mut().unwrap().extend([
        json!({"const":[2,"int"]}),  // 5
        json!({"const":[3,"int"]}),
        json!({"add":[5,6]}),json!({"sub":[6,5]}),
        json!({"div":[7,5]}),json!({"neg":9}),
        json!({"lt":[5,6]}),json!({"le":[6,5]}),
        json!({"eq":[9,5]}),json!({"ne":[5,6]}),
        json!({"and":[11,13]}),json!({"or":[12,14]}),
        json!({"not":12}),json!({"select":[17,5,6]}),json!({"real":18}),
    ]);
    let read=call("form",program.clone());
    let offer=engine.geist(None,Request::Offer{call:read.clone(),write:false}).await.unwrap();
    assert_eq!(offer["mode"],"observation");
    assert_eq!(offer["required_permission"],"record:read");
    assert_eq!(offer["reading"]["outputs"]["target"],0.2);
    assert_eq!(offer["reading"]["arrivals"][0]["at_ns"],5_002_000);
    assert_eq!(offer["reading"]["ports"][1]["causality"],"parameter");
    assert!(engine.geist(None,Request::Offer{call:read.clone(),write:true}).await.is_err());
    let draft=serde_json::from_value(json!({"name":"Target from kernel","runtime":"rule",
        "reads":{"control":read},"result":{"read":"/reads/control/outputs/target"},"budget_ms":2000})).unwrap();
    let result=engine.geist(None,Request::Preview{draft,event:Value::Null}).await.unwrap();
    assert_eq!(result["decision"]["result"],0.2);
    let mut early=program.clone();
    early["until_ns"]=json!(5_001_999);
    let pending=engine.geist(None,form(early)).await.unwrap();
    assert_eq!(pending["outputs"],json!({}));
    assert_eq!(pending["next_ns"],5_002_000);
    let mut superseded=program.clone();
    superseded["samples"][0]["at_ns"]=json!(500);
    superseded["samples"][0]["value"]=json!(900);
    superseded["samples"].as_array_mut().unwrap().push(program["samples"][0].clone());
    let read=engine.geist(None,form(superseded)).await.unwrap();
    assert_eq!(read["outputs"]["target"],0.2);
    assert_eq!(read["arrivals"].as_array().unwrap().len(),1);
    for (path,bad) in [
        ("/ports/2/ty/real/unit",json!("s")),
        ("/samples/0/port",json!(1)),
        ("/samples/0/value",json!("1")),
        ("/nodes/5/const/0",json!(0)), // denominator of node 9
        ("/nodes/8",json!({"add":[5,8]})),
        ("/reactions/1/effects/1/arm/timer",json!(9)),
    ] {
        let mut invalid=program.clone();
        *invalid.pointer_mut(path).unwrap()=bad;
        assert!(engine.geist(None,form(invalid)).await.is_err(),"{path}");
    }
    let looping=json!({"name":"instant","ports":[],"timers":1,"until_ns":0,
        "nodes":[{"const":[0,{"real":{"unit":"s"}}]}],
        "reactions":[{"trigger":"start","effects":[{"arm":{"timer":0,"after":0}}]},
            {"trigger":{"timer":0},"effects":[{"arm":{"timer":0,"after":0}}]}]});
    assert!(engine.geist(None,form(looping)).await.is_err());
    let scaled=engine.geist(None,Request::Offer{call:call("ports",link.clone()),write:false}).await.unwrap();
    assert_eq!(scaled["reading"]["conversion"],"scale");
    assert_eq!(scaled["reading"]["sample"],200.);
    link["allow_scale"]=json!(false);
    assert!(engine.geist(None,ports(link.clone())).await.is_err());
    link["to"]["ty"]["real"]["unit"]=json!("m");
    assert_eq!(engine.geist(None,ports(link.clone())).await.unwrap()["conversion"],"same");
    link["to"]["ty"]["real"]["unit"]=json!("kg");
    assert!(engine.geist(None,ports(link)).await.is_err());
    let mut joint=json!({"from":{"name":"shaft","ty":{"terminal":{"domain":"rotation"}}},
        "to":{"name":"rotor","ty":{"terminal":{"domain":"rotation"}}},"terminals":[[0.2,3],[0.2,-3]]});
    let connected=engine.geist(None,ports(joint.clone())).await.unwrap();
    assert_eq!(connected["conversion"],"node");
    assert!(connected["verified_node"].is_string());
    joint["terminals"][1][1]=json!(3);
    assert!(engine.geist(None,ports(joint)).await.is_err());
    let mut stream=json!({"from":{"name":"video","ty":{"stream":{"format":"rgba8"}}},
        "to":{"name":"display","ty":{"stream":{"format":"rgba8"}}}});
    assert_eq!(engine.geist(None,ports(stream.clone())).await.unwrap()["conversion"],"same");
    stream["to"]["ty"]["stream"]["format"]=json!("pcm");
    assert!(engine.geist(None,ports(stream)).await.is_err());
}
