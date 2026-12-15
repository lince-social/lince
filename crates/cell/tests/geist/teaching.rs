use super::*;

#[tokio::test]
async fn correcting_a_declined_action_keeps_the_receipt_and_original_owner() {
    let (engine, _root) = host().await;
    let uid = record(&engine).await;
    let binding = enable(
        &engine,
        json!({"name":"Correction","budget_ms":30000,"runtime":"rule","reads":{},
       "actions":[{"call":{"owner":"engine","member":"set-quantity-exact","version":1,
         "subject":uid,"args":{"amount":"2"}},"review":true}]}),
    )
    .await;
    let ask = json!({"do":"invoke","binding":binding,"ticket":"wrong","event":{"x":0.25}});
    assert_eq!(call(&engine, ask).await.unwrap()["status"], "proposed");
    let answer = call(
        &engine,
        json!({"do":"review","accept":false,"binding":binding,"ticket":"wrong"}),
    )
    .await
    .unwrap();
    assert_eq!(answer["status"], "declined");
    let ch = |name: &str| json!({"name":name,"unit":"1","kind":"Real","min":-1.0,"max":1.0});
    let mut prepare = json!({"do":"train","operation":{"Prepare":{"period_ns":1000000,
        "snapshot":{"schema":{"identity":"feedback","revision":1,"inputs":[ch("x")],"outputs":[ch("y")]},"values":[0.25]},
        "demonstrations":[{"binding":binding,"ticket":"wrong","episode":9,"inputs":[{"read":"/event/event/x"}],
            "split":"Train","note":"operator correction"}]}}});
    assert!(call(&engine, prepare.clone()).await.is_err());
    prepare["operation"]["Prepare"]["demonstrations"][0]["correction"] = json!([-0.125]);
    let project = call(&engine, prepare.clone()).await.unwrap();
    assert_eq!(project["rows"][0]["target"], json!([-0.125]));
    assert_eq!(project["rows"][0]["input"], json!([0.25]));
    let source = &project["sources"][0];
    assert_eq!(source["disposition"], "declined");
    assert_eq!(source["corrected"], true);
    assert_eq!(source["note"], "operator correction");
    assert_eq!(source["row_digest"].as_array().unwrap().len(), 32);
    assert_eq!(project["config"]["splits"]["9"], "Train");
    let mut forged = project.clone();
    forged["sources"][0]["disposition"] = json!("committed");
    let attempt = json!({"do":"train","operation":{"Create":{"project":forged,
        "method":"Demonstrations","lifetime":"Persistent"}}});
    assert!(
        call(&engine, attempt)
            .await
            .unwrap_err()
            .contains("original principal")
    );
    let demos = prepare["operation"]["Prepare"]["demonstrations"]
        .as_array_mut()
        .unwrap();
    let mut duplicate = demos[0].clone();
    duplicate["episode"] = json!(10);
    duplicate["split"] = json!("Test");
    demos.push(duplicate);
    assert!(call(&engine, prepare).await.is_err());
    assert_eq!(quantity(&engine, &uid).await, 1.);
}

#[tokio::test]
async fn studies_can_expose_dimensions_without_delegating_worker_enforcement() {
    let (engine, _root) = host().await;
    let args = json!({"method":"laboratory.geist.engineering/1","trust_local":false,"parameters":"",
        "input":{"json":{"operation":"beam","grain_rad":0,"load_n":100,"length_m":1,"width_m":0.05,"depth_m":0.1}}});
    for (member, arguments, prefix) in [
        ("study", args.clone(), ""),
        ("model", json!({"study":args}), "/study"),
    ] {
        let validate = |path: &str, domain: Value, value: Value| {
            json!({"do":"validate","draft":{"name":"Measure","reads":{},
            "budget_ms":30000,"runtime":"rule","actions":[{"call":{"owner":"laboratory",
            "member":member,"version":1,"args":arguments},"slots":{(format!("{prefix}/{path}")):{
                "domain":domain,"value":{"literal":value}}}}]}})
        };
        let dimension = validate(
            "input/json/length_m",
            json!({"number":{"min":0.1,"max":2.0,"unit":"m"}}),
            json!(0.75),
        );
        call(&engine, dimension).await.unwrap();
        let trust = validate("trust_local", json!({"choice":[false,true]}), json!(true));
        assert!(
            call(&engine, trust)
                .await
                .unwrap_err()
                .contains("enforcement")
        );
        let method = validate("method", json!({"choice":["unknown"]}), json!("unknown"));
        assert!(
            call(&engine, method)
                .await
                .unwrap_err()
                .contains("enforcement")
        );
    }
}

#[tokio::test]
async fn observation_columns_share_the_typed_graph_and_exclude_the_result() {
    let (engine,_root)=host().await;
    let binding=enable(&engine,json!({"name":"Recorder","runtime":"rule","budget_ms":5000,
        "reads":{},"result":{"literal":0.25}})).await;
    for ticket in ["first","next"] {
        call(&engine,json!({"do":"invoke","binding":binding,"ticket":ticket,
            "event":{"samples":[0.0,1.0]}})).await.unwrap();
    }
    let scalar=json!({"number":{"min":-1.0,"max":1.0,"unit":"1"}});
    let output=json!({"domain":scalar,"meaning":"sensor","unit":"1","delivery":"value"});
    let mut input=output.clone();
    input["domain"]=json!({"list":{"max":2,"element":scalar}});
    let mut graph=json!(nucleus::geist::graph::Graph::direct());
    graph["nodes"]=json!({"mean":{"version":1,
        "processor":{"kind":"convert","conversion":{"kind":"mean"}},
        "inputs":{"values":{"source":{"from":"event","path":"/samples"},"field":input}},
        "outputs":{"mean":output}}});
    graph["exports"]=json!({"x":{"node":"mean","port":"mean"}});
    let channel=|name:&str|json!({"name":name,"unit":"1","kind":"Real","min":-1.0,"max":1.0});
    let demo=|ticket:&str|json!({"binding":binding,"ticket":ticket,"episode":7,
        "targets":[{"read":"/event/result"}]});
    let mut args=json!({"do":"train","operation":{"Prepare":{"period_ns":20000000,
        "snapshot":{"schema":{"identity":"jig","revision":1,"inputs":[channel("x")],
            "outputs":[channel("y")]},"values":[0.5]},
        "encoder":{"name":"Mean","reads":{},"runtime":{"graph":graph},"budget_ms":1000,
            "result":{"read":"/model/x"}},
        "demonstrations":[demo("first"),demo("next")]}}});
    let response=call(&engine,args.clone()).await.unwrap();
    assert_eq!(response["rows"][0]["input"],json!([0.5]));
    assert_eq!(response["rows"][0]["target"],json!([0.25]));
    assert!(response["sources"][0]["encoder"].is_string());
    args["operation"]["Prepare"]["demonstrations"]=json!([demo("next"),demo("first")]);
    assert!(call(&engine,args.clone()).await.is_err());
    args["operation"]["Prepare"]["demonstrations"]=json!([demo("first")]);
    let data=&mut args["operation"]["Prepare"]["encoder"]["runtime"]["graph"]["nodes"]["mean"];
    data["inputs"]["values"]["source"]["path"]=json!("/result");
    assert!(call(&engine,args.clone()).await.is_err());
    args["operation"]["Prepare"]["encoder"]["runtime"]["graph"]["nodes"]["mean"]["processor"]=
        json!({"kind":"command","uid":"denied","host":"unavailable","revision":1});
    assert!(call(&engine,args).await.is_err());
}
