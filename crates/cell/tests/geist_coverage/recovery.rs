//! Compare a pre-commit disconnect against an acknowledged state change
//! whose reply was lost. Only the former is eligible for redelivery.
use super::*;
use management::Receipts;
use std::sync::{Mutex,atomic::AtomicBool};

#[derive(Default)]
struct Controls {
    disconnected:AtomicBool,
    applied:Mutex<Vec<(String,String)>>,
}

#[async_trait::async_trait]
impl Owner for Controls {
    async fn handle(&self,actor:Option<&str>,intent:Intent)->Result<Value,String> {
        if actor.is_some() {return Err("Local controller".into());}
        let guard=json!({"instance":"private-mount"});
        match intent {
            Intent::Describe(_)|Intent::Discover(_)=>Ok(json!({"member":"position","units":"m"})),
            Intent::Read(_)=>Ok(json!(self.applied.lock().unwrap().clone())),
            Intent::Check(_)=>Ok(json!({"guard":guard,"review":false})),
            Intent::Release(_)=>Ok(Value::Null),
            Intent::Apply{call,ticket,guard:checked,..}=>{
                assert_eq!(checked,guard);
                if call.subject=="disconnected" && !self.disconnected.swap(true,Ordering::SeqCst) {
                    return Err("Disconnected before application".into());
                }
                let mut applied=self.applied.lock().unwrap();
                assert!(!applied.iter().any(|(_,seen)|seen==&ticket));
                applied.push((call.subject.clone(),ticket.clone()));
                if call.subject=="lost" {return Err("Reply lost after application".into());}
                Ok(json!({"ticket":ticket,"applied":true}))
            }
        }
    }
}

pub(super) async fn exercise(out:&mut Receipts) {
    let (engine,_storage)=host().await;
    let controls=Arc::new(Controls::default());
    let _lease=engine.behaviors.attach("positioner".into(),controls.clone()).unwrap();
    for (destination,request,applied,evidence) in [
        ("disconnected","redeliver",false,"First actuator present, second absent from the ledger"),
        ("lost","reconcile",true,"Both actuator receipts are present"),
    ] {
        let mut graph=json!(nucleus::geist::graph::Graph::direct());
        graph["retain"]=json!(true);
        graph["groups"]=json!([{"key":"position","actions":[0,1],"atomic":false,
            "lifetime":"once","retry_unapplied":true}]);
        let action=|subject:&str|json!({"call":{"owner":"positioner","member":"position",
            "subject":subject,"version":1,"args":{"metres":0.5}}});
        let install=json!({"do":"install","draft":{"name":destination,"runtime":{"graph":graph},
            "reads":{},"actions":[action("first"),action(destination)],"budget_ms":30000}});
        let id=send(&engine,install).await.unwrap()["binding"].clone();
        let change=|state:&str|json!({"do":"change","binding":id,"change":state});
        send(&engine,change("enable")).await.unwrap();
        let invoke=json!({"do":"invoke","binding":id,"ticket":request});
        let offset=controls.applied.lock().unwrap().len();
        assert!(send(&engine,invoke.clone()).await.is_err());
        let before=controls.applied.lock().unwrap().clone();
        assert_eq!(before.len(),offset+if applied{2}else{1});
        assert_eq!(before[offset].0,"first");
        if applied {assert_eq!(before[offset+1].0,destination);}
        let mut correct=json!({"do":request,"binding":id,"ticket":request,"evidence":evidence});
        if applied {correct["applied"]=json!(true);}
        let mut empty=correct.clone();
        empty["evidence"]=json!(" ");
        assert!(send(&engine,empty).await.is_err());
        assert_eq!(*controls.applied.lock().unwrap(),before);
        let response=send(&engine,correct.clone()).await.unwrap();
        assert_eq!(response["status"],"committed");
        assert_eq!(response["children"][0]["attempts"].as_array().unwrap().len(),1);
        assert_eq!(response["children"][1]["attempts"].as_array().unwrap().len(),if applied{1}else{2});
        assert!(send(&engine,correct).await.is_err());
        assert_eq!(send(&engine,invoke).await.unwrap()["status"],"committed");
        let after=controls.applied.lock().unwrap().clone();
        assert_eq!(after.len(),offset+2);
        assert_eq!(after[offset],before[offset]);
        assert_eq!(after[offset+1].0,destination);
        assert_eq!(after[offset+1].1,response["children"][1]["key"].as_str().unwrap());
        send(&engine,change("release")).await.unwrap();
        out.insert(format!("geist/{request}"),json!({"kind":"observed actuator receipts",
            "digest":nucleus::json::sha256_hex(&(&response,&after)).unwrap(),
            "refusal":"blank owner evidence and repeated recovery"}));
    }
}
