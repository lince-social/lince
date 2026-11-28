//! Hosted workspace operations are evaluated against the chosen host. Drafts
//! stay local, including the host and base revision they were authored against.
use super::*;
use serde_json::json;
pub enum Command{
    Connect{host:String},Login{host:String,username:String,password:String},Logout{host:String},
    Operation{host:String,op:Value},Protein{host:String,query:Value},
}
pub(super) fn mount(panel:&Rc<Panel>,w:&mut W,root:Node){
    title(w,root,"Shared workspaces");let host=field(w,root,"Host Organ (empty for local)","",128);let username=field(w,root,"Username","",256);let password=secret(w,root,"Password");
    let destination=w.signal(String::new());let catalogue=w.signal(Value::Null);let selection=w.signal(None::<(String,String)>);
    let result=w.signal(Value::Null);let draft=w.signal(Value::Null);
    let p=panel.clone();button(w,root,"Connect",move|w|{let host=value(w,host);w.set(destination,host.clone());w.set(selection,None);w.set(catalogue,Value::Null);w.set(result,Value::Null);
        p.call(w,Request::Workspace(Command::Connect{host}),move|w,v|w.set(catalogue,v.clone()));
    });
    let p=panel.clone();button(w,root,"Sign in",move|w|{let host=w.get(destination);let username=value(w,username);let pw=value(w,password);w.set_field_text(password,"");
        p.call(w,Request::Workspace(Command::Login{host,username,password:pw}),move|w,v|w.set(catalogue,v.clone()));
    });
    let p=panel.clone();button(w,root,"Sign out",move|w|{let host=w.get(destination);w.set(catalogue,Value::Null);w.set(selection,None);w.set(result,Value::Null);p.send(w,Request::Workspace(Command::Logout{host}));});
    panel.watch(w,Page::Workspace,move|w,v|if w.peek(destination).is_some_and(|s|s.is_empty()){w.set(catalogue,v.clone());});
    let new_name=field(w,root,"Workspace name","",500);let policy=field(w,root,"Participants, permissions and ceiling",r#"{"required_capabilities":[],"ceiling":{"read":{"all":[]},"grants":[]}}"#,65536);
    let layout=field(w,root,"Workspace layout for publication",r#"{"elements":[],"areas":{}}"#,262144);
    let validated=w.signal(None::<(String,Value)>);
    for (name,op) in [("Create shared workspace","create"),("Validate publication","validate_import"),("Publish reviewed workspace","publish"),("Host capabilities","capabilities"),("Refresh catalog","list"),("Local change drafts","drafts")]{
        let p=panel.clone();button(w,root,name,move|w|{
            let mut host=w.get(destination);let mut v=json!({"operation":op});
            if matches!(op,"create"|"validate_import"|"publish"){v["name"]=json!(value(w,new_name));let Ok(policy)=serde_json::from_str(&value(w,policy))else{w.set(p.status,"Enter a valid sharing policy".into());return;};v["policy"]=policy;}
            if matches!(op,"validate_import"|"publish"){let Ok(layout)=serde_json::from_str(&value(w,layout))else{w.set(p.status,"Enter a valid workspace layout".into());return;};v["layout"]=layout;}
            let mut proof=v.clone();proof["operation"]=Value::Null;
            if op=="publish"&&w.get(validated)!=Some((host.clone(),proof.clone())){w.set(p.status,"Validate this host, layout and policy first".into());return;}
            if op=="drafts"{host.clear();}let target=host.clone();
            p.call(w,Request::Workspace(Command::Operation{host,op:v}),move|w,v|{
                if op=="validate_import"{w.set(validated,Some((target.clone(),proof.clone())));}
                if op=="list"{w.set(catalogue,v.clone());}else{w.set(result,v.clone());}
            });
        });
    }
    let query=field(w,root,"Remote Protein",r#"{"source":"record","limit":100}"#,16384);let p=panel.clone();
    button(w,root,"Read remote Protein",move|w|{let Ok(query)=serde_json::from_str(&value(w,query))else{w.set(p.status,"Enter a valid Protein".into());return;};let host=w.get(destination);p.call(w,Request::Workspace(Command::Protein{host,query}),move|w,v|w.set(result,v.clone()));});
    w.effect(move|w|{let data=w.get(catalogue);let host=w.get(destination);if data["login_required"]==true{note(w,root,"Sign in to this Organ.");}
        for entry in rows(&data,"workspaces"){let uid=string(entry,"uid").to_owned();let host=host.clone();button(w,root,string(entry,"name"),move|w|{w.set(selection,Some((host.clone(),uid.clone())));w.set(result,Value::Null);w.set(draft,Value::Null);});}
    });
    let p=panel.clone();w.effect(move|w|{
        let Some((host,workspace))=w.get(selection)else{return};
        let current=w.signal(Value::Null);let permitted=toggle(w,root,"Show only permitted elements",true);
        let change=field(w,root,"Proposed change",r#"{"operation":"rename","name":""}"#,131072);let proposal=field(w,root,"Proposal or history cursor","",128);
        let revision=w.signal(0_i64);let reviewed=w.signal(None::<(i64,Value)>);let confirm=toggle(w,root,"Confirm deletion",false);
        w.effect(move|w|{let d=w.get(draft);if !d.is_null(){w.set_field_text(change,&pretty(&d["change"]));w.set(revision,d["base_revision"].as_i64().unwrap_or(0));}});
        for (label,op) in [("Inspect hosted replica","inspect"),("Preview proposed change","preview"),("Submit reviewed change","propose"),("Preview policy","preview_policy"),("Save draft locally","save_draft"),("History","history"),("Review proposal","preview_proposal"),("Approve proposal","approve"),("Reject proposal","reject"),("Delete hosted workspace","delete")]{
            let p=p.clone();let workspace=workspace.clone();let host=host.clone();
            button(w,root,label,move|w|{
                let mut target=host.clone();let base=w.get(revision);let mut v=json!({"operation":op,"workspace":workspace});
                match op{
                    "inspect"=>v["permitted_view"]=json!(w.get(permitted)),"history"=>v["before"]=json!(Some(value(w,proposal)).filter(|s|!s.is_empty())),
                    "preview"|"propose"|"save_draft"=>{let parsed=match serde_json::from_str(&value(w,change)){Ok(v)=>v,Err(e)=>{w.set(p.status,e.to_string().into());return;}};v["change"]=parsed;
                        if op=="propose"{if w.get(reviewed)!=Some((base,v["change"].clone())){w.set(p.status,"Preview this revision and change before submitting".into());return;}v["base_revision"]=json!(base);}
                        if op=="save_draft"{v["base_revision"]=json!(base);v["host"]=json!(Some(target.clone()).filter(|s|!s.is_empty()));target.clear();}
                    }
                    "preview_policy"=>{let Ok(parsed)=serde_json::from_str(&value(w,policy))else{return;};v["policy"]=parsed;}
                    "preview_proposal"=>v["proposal"]=json!(value(w,proposal)),
                    "approve"|"reject"=>{v["operation"]=json!("review");v["proposal"]=json!(value(w,proposal));v["expected_revision"]=json!(base);v["approve"]=json!(op=="approve");}
                    "delete"=>{if !w.get(confirm){return;}v["expected_revision"]=json!(base);}
                    _=>{}
                }
                let change=v["change"].clone();p.call(w,Request::Workspace(Command::Operation{host:target,op:v}),move|w,v|{
                    if !w.rt.signal_alive(current.id){return;}if op=="inspect"{if let Some(r)=v["revision"].as_i64().or(v["workspace"]["revision"].as_i64()){w.set(revision,r);}w.set(current,v.clone());}
                    if op=="preview"{w.set(reviewed,Some((base,change.clone())));}w.set(result,v.clone());
                });
            });
        }
        w.effect(move|w|{let snap=w.get(current);if !snap.is_null(){title(w,root,"Hosted elements");for e in rows(&snap["layout"],"elements"){info(w,root,e);}}});
    });
    let p=panel.clone();w.effect(move|w|{
        let v=w.get(result);if !v.is_null(){info(w,root,&v);}
        for d in rows(&v,"drafts"){let row=d.clone();button(w,root,"Load saved draft",move|w|{let host=string(&row,"host").to_owned();w.set(destination,host.clone());w.set(selection,Some((host,string(&row,"workspace").into())));w.set(draft,row.clone());});
            let id=string(d,"uid").to_owned();let p=p.clone();button(w,root,"Discard draft",move|w|p.send(w,Request::Workspace(Command::Operation{host:String::new(),op:json!({"operation":"discard_draft","uid":id})})));
        }
    });
}
