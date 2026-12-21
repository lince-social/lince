//! Compare direct and reviewed deliveries at the local Transport service
//! boundary. A private host records the typed input in memory in place of
//! launching arbitrary programs, opening devices or contacting providers.
//! The adjacent host and login cases also exercise the actual local hosts.
use super::*;
use std::sync::Mutex;
use ::fiote::{config, speech};
#[path = "assistants/forms.rs"]
mod forms;

struct Local {
    status: config::Status,
    calls: Mutex<Vec<Value>>,
}

#[async_trait::async_trait]
impl transport::fiote::Service for Local {
    async fn handle(&self,request:config::Request) -> Result<config::Status,String> {
        self.calls.lock().unwrap().push(json!(request));
        Ok(self.status.clone())
    }

    async fn send(&self,_thread:&str,_body:&str) -> Result<Option<engine::actions::ActionOutcome>,String> {
        Err("The sample host cannot send messages".into())
    }
}

#[async_trait::async_trait]
impl transport::speech::Service for Local {
    async fn handle(&self,request:speech::Request) -> Result<speech::Status,String> {
        self.calls.lock().unwrap().push(json!(request));
        Ok(speech::Status::default())
    }
}

fn variant(request:&Value) -> &str {
    request.as_str().unwrap_or_else(|| {
        let fields = request.as_object().unwrap();
        assert_eq!(fields.len(),1);
        fields.keys().next().unwrap()
    })
}

fn targets<'a>(service:&'a str, request:&'a Value)->Vec<(&'a str,&'a str)> {
    let key=variant(request);
    let mut names=vec![(service,key)];
    match (service,key) {
        ("fiote","Connections") => names.push(("connections",request[key]["request"]["operation"].as_str().unwrap())),
        ("speech","Voice") => names.push(("voice",variant(&request[key]["request"]))),
        _=>{}
    }
    names
}

fn extra(value:&mut Value) {
    if value.is_string() {
        *value=json!({(value.as_str().unwrap()):{"unexpected":true}});
    } else {
        let field=variant(value).to_owned();
        let fields=&mut value[field.as_str()];
        match field.as_str() {
            "Voice"=>extra(&mut fields["request"]),
            "Connections"=>fields["request"]["unexpected"]=json!(true),
            "AgentConfigure"=>fields["config"]["unexpected"]=json!(true),
            "Configure"=>fields["settings"]["unexpected"]=json!(true),
            _=>fields["unexpected"]=json!(true),
        }
    }
}

async fn boundaries(owner:&dyn Owner,request:&Call) {
    let mut malformed=request.clone();
    extra(&mut malformed.args["request"]);
    assert!(owner.handle(None,Intent::Check(malformed)).await.is_err());
    assert!(owner.handle(Some("visitor"),Intent::Check(request.clone())).await.is_err());
    let mut secret=request.clone();
    let name=variant(&request.args["request"]);
    if !matches!(name,"Configure"|"Connections"|"ConfigureEndpoint"|"AgentConfigure") { return; }
    let value=&mut secret.args["request"][name];
    let marker="never-return-this-value";
    match name {
        "Configure"=>value["api_key"]=json!(marker),
        "Connections" if matches!(value["request"]["operation"].as_str(),Some("select"|"replace-key"))=>
            value["request"]["api_key"]=json!(marker),
        "ConfigureEndpoint"=>value["credential"]=json!(marker),
        "AgentConfigure"=>value["config"]["environment"]=json!({"EXAMPLE":marker}),
        _=>return,
    }
    let reason=owner.handle(None,Intent::Check(secret.clone())).await.unwrap_err();
    assert!(!reason.contains(marker));
    assert!(reason.contains("directly"),"{name}: {reason}");
    assert!(owner.handle(None,apply(&secret,Value::Null)).await.is_err());
}

pub(super) async fn exercise(runtime:&cell::CellRuntime, dir:&std::path::Path, out:&mut Receipts) {
    let host=cell::fiote::Host::open(runtime.engine.clone(),dir.join("request-fiote")).await.unwrap();
    let status=transport::fiote::Service::handle(&host,config::Request::Directory).await.unwrap();
    let private=Arc::new(Local{status,calls:Mutex::default()});
    let owner=runtime.geist_service_owner_with(Some(private.clone()),Some(private.clone()));
    let mut native=runtime.local_session().with_fiote(private.clone()).with_speech(private.clone());
    let schema=owner.handle(None,Intent::Describe(None)).await.unwrap();
    let mut expected=BTreeSet::new();
    for (family,operations) in schema["requests"].as_object().unwrap() {
        for name in operations.as_object().unwrap().keys() {
            expected.insert(format!("services.{family}/{name}"));
        }
    }
    assert!(!expected.is_empty());
    let stream="local-forms";
    for (service,form) in forms::samples() {
        let key=variant(&form);
        let direct=serde_json::from_value(json!({"type":service,"id":"compare","request":form})).unwrap();
        let response=json!(native.handle(direct).await);
        assert_eq!(response[0]["type"],service);
        let reference=private.calls.lock().unwrap().pop().unwrap();
        let args=json!({"id":"compare","request":form});
        let proposal=call(stream,service,args.clone());
        boundaries(owner.as_ref(),&proposal).await;
        let manual=matches!(key,"AgentPermission"|"AgentQuestionAnswer"|"ListeningSegment"|
            "WokenSegment"|"StartLocal"|"StartEndpoint")
            || (key=="Connections" && form[key]["request"]["operation"]=="replace-key");
        let checked=owner.handle(None,Intent::Check(proposal.clone())).await;
        let refusal=if manual {
            let why=checked.unwrap_err();
            assert!(why.contains("directly"));
            assert!(owner.handle(None,apply(&proposal,Value::Null)).await.is_err());
            why
        } else {
            let checked=checked.unwrap();
            assert_eq!(checked["review"],true);
            assert!(owner.handle(Some("visitor"),apply(&proposal,checked["guard"].clone())).await.is_err());
            let mut expired=apply(&proposal,checked["guard"].clone());
            if let Intent::Apply{expires_at_ms,..}=&mut expired { *expires_at_ms=0; }
            assert!(owner.handle(None,expired).await.is_err());
            assert!(private.calls.lock().unwrap().is_empty());
            let result=request(owner.as_ref(),out,stream,service,args).await;
            assert_eq!(result,response,"Mismatched response for {key}");
            assert_eq!(private.calls.lock().unwrap().pop().unwrap(),reference);
            "Foreign actor, expired ticket and undeclared field all refused before delivery".into()
        };
        assert!(private.calls.lock().unwrap().is_empty());
        for (family,operation) in targets(service,&form) {
            let name=format!("services.{family}/{operation}");
            if !expected.remove(&name) {
                assert!(matches!(operation,"Connections"|"Voice"),"Unexpected request {name}");
                continue;
            }
            out.insert(name,json!({
                "kind":if manual {"direct operator service"} else {"reviewed transport delivery"},
                "digest":nucleus::json::sha256_hex(&(&reference,&response)).unwrap(),
                "refusal":refusal
            }));
        }
    }
    assert!(expected.is_empty(),"Missing typed samples {expected:?}");
    owner.handle(None,Intent::Release(binding(stream))).await.unwrap();
}
