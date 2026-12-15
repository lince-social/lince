//! A distinct observed receiver value and validation refusal for each
//! operation. Metadata, a worker's exit code and unused nodes cannot qualify.
use super::*;

fn node(name:&str) -> Result<(Value, Value, Value), String> {
    let (term,ty,expected) = match name {
        "const" => (json!([7,"int"]),json!("int"),json!(7)),
        "input" => (json!(0),json!("int"),json!(9)),
        "state" => (json!(0),json!("int"),json!(6)),
        "add" => (json!([0,1]),json!("int"),json!(10)),
        "sub" => (json!([0,1]),json!("int"),json!(6)),
        "mul" => (json!([0,1]),json!("int"),json!(16)),
        "div" => (json!([0,1]),json!("int"),json!(4)),
        "neg" => (json!(0),json!("int"),json!(-8)),
        "lt" => (json!([0,1]),json!("bool"),json!(false)),
        "le" => (json!([1,1]),json!("bool"),json!(true)),
        "eq" => (json!([0,1]),json!("bool"),json!(false)),
        "ne" => (json!([0,1]),json!("bool"),json!(true)),
        "and" => (json!([2,3]),json!("bool"),json!(false)),
        "or" => (json!([2,3]),json!("bool"),json!(true)),
        "not" => (json!(3),json!("bool"),json!(true)),
        "select" => (json!([2,1,0]),json!("int"),json!(2)),
        "real" => (json!(0),json!({"real":{"unit":"1"}}),json!(8.0)),
        _ => return Err("Unclassified form operation".into()),
    };
    let valid = json!({"name":"Bounded reading","ports":[
        {"name":"sample","causality":"input","ty":"int"},
        {"name":"result","causality":"output","ty":ty}],
        "state":[{"name":"memory","ty":"int","initial":6}],
        "nodes":[{"const":[8,"int"]},{"const":[2,"int"]},{"const":[true,"bool"]},
            {"const":[false,"bool"]},{(name):term}],
        "reactions":[{"trigger":{"input":0},"effects":[{"emit":{"port":1,"value":4,"delay":1}}]}],
        "samples":[{"at_ns":1,"port":0,"value":9}],"until_ns":2});
    let mut invalid = valid.clone();
    // The same operator with an invalid type, port, state slot or operand.
    invalid["nodes"][4][name] = match name {
        "const" => json!([true,"int"]),
        "state" | "input" | "neg" | "real" | "not" => json!(999),
        "select" => json!([0,1,0]),
        _ => json!([0,999]),
    };
    Ok((valid, invalid, expected))
}

async fn pair(
    engine: &Engine, member:&str, valid:Value, invalid:Value,
) -> Result<Value,String> {
    let ask=|args:Value|json!({"do":"offer","write":false,
        "call":{"version":1,"owner":"laboratory","member":member,"args":args}});
    let reply=send(engine,ask(valid)).await.map_err(|e|format!("fixture failed: {member} observation: {e}"))?;
    assert_eq!(reply["required_permission"],"record:read");
    assert_eq!(reply["mode"],"observation");
    assert!(send(engine,ask(invalid)).await.is_err());
    Ok(reply["reading"].clone())
}

pub(super) async fn exercise(engine:&Engine, family:&str, member:&str)->Result<Value,String>{
    if family=="form-ops" {
        let (valid,invalid,expected)=node(member)?;
        let observed=pair(engine,"form",valid,invalid).await?;
        assert_eq!(observed["outputs"]["result"],expected,"{member}");
        assert_eq!(observed["arrivals"][0]["at_ns"],2);
        return Ok(json!({"receiver":observed["outputs"]["result"],"expected":expected,
            "at_ns":"2","refusal":"invalid operand for this operation"}));
    }
    let logic=send(engine,json!({"do":"describe","owner":"laboratory"})).await?["logic"].clone();
    if family=="port-conversions" || (family=="laboratory-members" && member=="ports") {
        let mut valid=logic["ports"]["example"].clone();
        let conversion=if member=="ports" {"scale"} else {member};
        match conversion {
            "same"=>valid["to"]["ty"]["real"]["unit"]=json!("m"),
            "node"=>valid=json!({"from":{"name":"drive","ty":{"terminal":{"domain":"rotation"}}},
                "to":{"name":"shaft","ty":{"terminal":{"domain":"rotation"}}},
                "terminals":[[0.2,3],[0.2,-3]]}),
            "scale"=>(),
            _=>return Err("No independent port conversion fixture".into()),
        }
        let mut invalid=valid.clone();
        match conversion {
            "same"=>invalid["to"]["ty"]["real"]["unit"]=json!("kg"),
            "node"=>invalid["terminals"][1][1]=json!(3),
            _=>invalid["allow_scale"]=json!(false),
        }
        let result=pair(engine,"ports",valid,invalid).await?;
        assert_eq!(result["conversion"],conversion);
        match conversion {
            "same"=>assert_eq!(result["sample"],0.2),
            "scale"=>assert_eq!(result["sample"],200.),
            _=>assert!(result["verified_node"].is_string()),
        }
        return Ok(json!({"expected":conversion,"observed":result["conversion"],
            "sample":result["sample"],"refusal":"invalid unit, scale or node balance"}));
    }
    let mut valid=logic["form"]["example"].clone();
    let mut invalid=valid.clone();
    match (family,member) {
        ("laboratory-members","form")=>invalid["until_ns"]=json!(3_600_000_000_001_u64),
        ("port-causality","input")=>invalid["ports"][0]["value"]=json!(0),
        ("port-causality","output")=>invalid["ports"][2]["causality"]=json!("input"),
        ("port-causality","parameter")=>invalid["ports"][1]["value"]=Value::Null,
        ("form-triggers","input")=>invalid["reactions"][1]["trigger"]=json!({"input":2}),
        ("form-triggers","timer")=>invalid["reactions"][2]["trigger"]=json!({"timer":3}),
        ("form-triggers","start")=>{
            valid["reactions"][0]["effects"]=json!([{"set":[0,1]}]);
            valid["nodes"][1]=json!({"const":[0.4,{"real":{"unit":"m"}}]});
            valid["nodes"][2]=json!({"input":0});
            valid["samples"]=json!([]);
            invalid=valid.clone();
            invalid["reactions"][0]["trigger"]=json!({"start":5});
        }
        ("form-effects","cancel")=>{
            valid["reactions"][0]["effects"]=json!([{"arm":{"timer":0,"after":3}}]);
            valid["reactions"][1]["effects"]=json!([{"cancel":0}]);
            invalid=valid.clone();
            invalid["reactions"][1]["effects"]=json!([{"cancel":2}]);
        }
        ("form-effects","set")=>invalid["reactions"][1]["effects"][0]=json!({"set":[2,2]}),
        ("form-effects","arm")=>invalid["reactions"][1]["effects"][1]["arm"]["timer"]=json!(2),
        ("form-effects","emit")=>invalid["reactions"][2]["effects"][0]["emit"]["port"]=json!(0),
        _=>return Err("No independent kernel read fixture".into()),
    }
    let result=pair(engine,"form",valid,invalid).await?;
    match (family,member) {
        ("form-triggers","start")=>assert_eq!(result["state"]["last"],0.4),
        ("form-effects","cancel")=>{
            assert!(result["next_ns"].is_null());
            assert_eq!(result["outputs"],json!({}));
        }
        _=>{
            assert_eq!(result["outputs"]["target"],0.2);
            assert_eq!(result["arrivals"][0]["at_ns"],5_002_000);
        }
    }
    Ok(json!({"outputs":result["outputs"],"state":result["state"],"arrivals":result["arrivals"],
        "refusal":"rejected invalid form field at the owning kernel"}))
}
