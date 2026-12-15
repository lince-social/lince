//! Introduce a component after the Cell starts. The only implementation of
//! the write lives here. The button, Rule and external model know only its
//! declaration, address and installation grant.
use super::{enable,host,outcome,record,request};
use engine::geist::{Intent,Owner};
use nucleus::geist::graph::Graph;
use serde_json::{Value,json};
use std::sync::{Arc,Mutex};
use tokio::{io::{AsyncReadExt,AsyncWriteExt},net::UnixListener};

#[derive(Default)]
struct Axis(Mutex<Vec<(String,f64)>>);

fn metadata()->Value {json!({"incarnation":"button-1","events":["selected"]})}

#[async_trait::async_trait]
impl Owner for Axis {
    async fn handle(&self,actor:Option<&str>,intent:Intent)->Result<Value,String>{
        if actor.is_some(){return Err("Private extension".into());}
        match intent {
            Intent::Describe(_)=>Ok(json!({"owner":"alignment","version":2,
                "members":["height","switch-hit","position"]})),
            Intent::Discover(_)=>Ok(json!(["stage"])),
            Intent::Read(c) if c.member=="height"=>Ok(json!(0.2)),
            Intent::Read(c) if c.member=="switch-hit"=>Ok(metadata()),
            Intent::Check(c) if c.member=="position" && c.subject=="stage"=>
                Ok(json!({"guard":{"stage":1},"review":false})),
            Intent::Apply{call,guard,ticket,..} if call.member=="position" && guard==json!({"stage":1})=>{
                let height=call.args["height"].as_f64().ok_or("No height")?;
                let mut receipts=self.0.lock().unwrap();
                if receipts.iter().any(|(id,_)|id==&ticket){return Err("Duplicate write".into());}
                receipts.push((ticket,height));
                Ok(json!(true))
            }
            Intent::Release(_)=>Ok(Value::Null),
            _=>Err("Retired member".into()),
        }
    }
}

#[tokio::test]
async fn registered_action_accepts_button_rule_and_model_and_checks_its_units(){
    let (engine,home)=host().await;
    let length=json!({"domain":{"number":{"min":0,"max":1,"unit":"m"}},
        "unit":"m","meaning":"Platform height","delivery":"value"});
    let reply=json!({"domain":"boolean","meaning":"Accepted","delivery":"value"});
    let declaration=json!({"owner":"alignment","subject_kind":"platform","deployment":"private",
        "version":2,"members":[
            {"kind":"read","member":"height","output":length,"handler":"axis.read","authority":"read",
                "recovery":"read","reference":"source","positive_case":"read","refusal_case":"hidden"},
            {"kind":"event","member":"switch-hit","output":{"domain":{"object":{}},
                "delivery":"event","meaning":"Activation"},"handler":"axis.hit","authority":"subscribe",
                "recovery":"remount","reference":"switch","positive_case":"click","refusal_case":"recycled"},
            {"kind":"action","member":"position","inputs":{"height":length},"output":reply,
                "handler":"axis.set","authority":"edit","recovery":"ticket","reference":"destination",
                "positive_case":"set","refusal_case":"wrong-unit"}
        ]});
    let owner=Arc::new(Axis::default());
    let lease=engine.behaviors.attach_declared(serde_json::from_value(declaration).unwrap(),owner.clone())
        .await.unwrap();
    let source=json!({"owner":"alignment","member":"height","subject":"stage","version":2});
    let button=json!({"owner":"alignment","member":"switch-hit","subject":"stage","version":2,"part":["row","go"]});
    let action=json!({"call":{"owner":"alignment","member":"position","subject":"stage","version":2,
        "args":{"height":0.0}},"slots":{"/height":{"domain":length["domain"],"value":{"read":"/model/request"}}}});
    let mut g=json!(Graph::direct());
    g["nodes"]["controller"]=json!({"version":1,"processor":{"kind":"convert","conversion":{"kind":"identity"}},
        "inputs":{"value":{"field":length,"source":{"from":"read","name":"level","path":""}}},
        "outputs":{"requested":length}});
    g["exports"]["request"]=json!({"node":"controller","port":"requested"});
    let base=json!({"name":"Adjust height","budget_ms":30000,"runtime":{"graph":g},
        "reads":{"level":source},"actions":[action]});
    let mut wrong=base.clone();
    wrong["actions"][0]["slots"]["/height"]["domain"]["number"]["unit"]=json!("mm");
    assert!(request(&engine,json!({"do":"install","draft":wrong})).await.is_err());
    let mut pressed=base.clone();
    pressed["reads"]["edge"]=button.clone();
    pressed["runtime"]["graph"]["trigger"]=json!({"source":"edge","event":"selected","max_age_ms":5000});
    let _id=enable(&engine,pressed).await;
    let emit=lease.emitter();
    let capture=||emit.capture(serde_json::from_value(button.clone()).unwrap(),metadata(),"selected",json!({})).unwrap();
    let first=emit.deliver(&engine,capture()).await.unwrap();
    assert_eq!(first[0]["status"],"committed","{first}");
    let inventory=record(&engine,"inventory").await;
    let _=record(&engine,"plan").await;
    let binding=enable(&engine,base.clone()).await;
    request(&engine,json!({"do":"rule","binding":binding,"condition":"@inventory","threshold":">=2",
        "target":"plan","operation":"decide","review":false,"ticket":nucleus::new_uid("rule")})).await.unwrap();
    engine.append_user(&inventory,2.).await.unwrap();
    outcome(&engine).await;
    let path=home.path().join("model");
    let socket=UnixListener::bind(&path).unwrap();
    request(&engine,json!({"do":"provider","name":"scale","socket":path})).await.unwrap();
    let worker=tokio::spawn(async move{
        let (mut io,_)=socket.accept().await.unwrap();
        let size=io.read_u32().await.unwrap();
        assert!(size<=65536);
        let mut buf=vec![0;size as usize];
        io.read_exact(&mut buf).await.unwrap();
        let mut frame=nucleus::geist::graph::decode(&buf).unwrap();
        assert_eq!(frame["inputs"]["value"],0.2);
        frame["outputs"]=json!({"requested":0.4});
        let bytes=serde_json::to_vec(&frame).unwrap();
        io.write_u32(bytes.len() as u32).await.unwrap();
        io.write_all(&bytes).await.unwrap();
    });
    let mut scaled=base;
    let node=&mut scaled["runtime"]["graph"]["nodes"]["controller"];
    node["processor"]=json!({"kind":"provider","name":"scale","persistent":false,"revision":"2"});
    node["inputs"]["value"]["disclose"]=json!(true);
    let binding=enable(&engine,scaled).await;
    let decision=request(&engine,json!({"do":"invoke","binding":binding,"ticket":"adjust"})).await.unwrap();
    assert_eq!(decision["status"],"committed");
    worker.await.unwrap();
    let late=capture();
    drop(lease);
    assert!(emit.deliver(&engine,late).await.is_err());
    let heights=owner.0.lock().unwrap().iter().map(|(_,height)|*height).collect::<Vec<_>>();
    assert_eq!(heights,[0.2,0.2,0.4]);
}
