//! Plugin commands carry the package digest or binding revision being reviewed.
use super::*;
use serde_json::json;

pub enum Command { Install(String), Operation(Value) }

pub(super) fn mount(panel:&Rc<Panel>, w:&mut W, root:Node) {
    section(w,root,"Plugins and recurring sync");
    let p=panel.clone();
    picker(w,root,"Install from folder",p.item,FileMode::Read,FileScope::Folder,move|w,g,_|p.send(w,Request::Plugin(Command::Install(g.into()))));
    operation(panel,w,root,"Reload plugins",json!({"operation":"reload"}));
    let editor=w.signal(None::<(String,Value,Value,Vec<Value>)>);
    let p=panel.clone();
    panel.watch(w,Page::Plugins,move|w,data|{
        for d in rows(data,"diagnostics"){note(w,root,d.as_str().unwrap_or(""));}
        for package in rows(data,"packages"){
            let manifest=&package["manifest"];let id=string(manifest,"id");let enabled=package["enabled"]==true;
            title(w,root,string(manifest,"name"));info(w,root,&manifest["compatibility"]);
            operation(&p,w,root,if enabled{"Disable plugin"}else{"Enable plugin"},json!({"operation":"enable","plugin":id,"digest":package["digest"],"enabled":!enabled}));
            operation(&p,w,root,"Remove plugin",json!({"operation":"remove","plugin":id,"digest":package["digest"]}));
            for c in rows(manifest,"contributions"){
                let target=format!("{id}/{}",string(c,"id"));
                if !enabled || c["feature"]=="schema"{info(w,root,c);continue;}
                let draft=(target.clone(),c.clone(),Value::Null,rows(data,"proteins").to_vec());
                button(w,root,string(c,"name"),move|w|w.set(editor,Some(draft.clone())));
                for status in rows(data,"bindings").iter().filter(|s|s["binding"]["provider"]==target){
                    let b=&status["binding"];let draft=(target.clone(),c.clone(),b.clone(),rows(data,"proteins").to_vec());
                    note(w,root,&format!("{} · {} · {} pending · {} failed",string(b,"name"),string(status,"status"),status["pending"],status["failed"]));
                    button(w,root,"Edit binding",move|w|w.set(editor,Some(draft.clone())));
                    for (name,op) in [("Run now","run"),("Start","start"),("Stop","stop"),("Remove binding","remove_binding")]{
                        operation(&p,w,root,name,json!({"operation":op,"binding":b["uid"]}));
                    }
                }
            }
        }
        for d in rows(data,"deliveries"){
            info(w,root,d);
            operation(&p,w,root,"Retry delivery",json!({"operation":"retry","delivery":d["uid"]}));
            operation(&p,w,root,"Resolve delivery",json!({"operation":"resolve_delivery","delivery":d["uid"]}));
        }
        operation(&p,w,root,"Clear delivery history",json!({"operation":"clear_history"}));
    });
    let p=panel.clone();
    w.effect(move|w|{
        let Some((target,descriptor,existing,proteins))=w.get(editor)else{return};
        let sync=descriptor["feature"]=="sync";
        title(w,root,string(&descriptor,"name"));
        let mut inputs=Vec::new();
        for f in rows(&descriptor,if sync{"settings"}else{"arguments"}){
            let key=string(f,"id");let initial=existing["settings"].get(key).unwrap_or(&f["default"]);
            let text=if initial.is_null(){String::new()}else if let Some(s)=initial.as_str(){s.into()}else{initial.to_string()};
            inputs.push((key.to_owned(),string(f,"kind").to_owned(),f["required"]==true,field(w,root,string(f,"name"),&text,8192)));
        }
        let name=sync.then(||field(w,root,"Binding name",existing["name"].as_str().unwrap_or(string(&descriptor,"name")),256));
        let interval=sync.then(||field(w,root,"Refresh interval in seconds",&existing["interval_seconds"].as_u64().unwrap_or(60).to_string(),12));
        let filter=sync.then(||field(w,root,"Incoming Protein filter",&existing.get("incoming_filter").cloned().unwrap_or(json!([])).to_string(),8192));
        let protein=w.signal(string(&existing,"protein_uid").to_owned());
        let direction=w.signal(existing["direction"].as_str().unwrap_or(if descriptor["incoming"]==true{"incoming"}else{"outgoing"}).to_owned());
        if sync{
            let mut options=vec![("".to_owned(),"No Protein".to_owned())]; options.extend(proteins.iter().filter_map(|r|Some((r[0].as_str()?.to_owned(),r[1].as_str()?.to_owned()))));choice(w,root,options,protein);
            choice(w,root,["incoming","outgoing","both"].into_iter().filter(|&d|(d=="incoming"||descriptor["outgoing"]==true)&&(d=="outgoing"||descriptor["incoming"]==true)).map(|d|(d.into(),d.into())).collect(),direction);
        }
        let new_uid=w.ext::<Uid>().map(|new|(new.0)()).unwrap_or_default();
        let preview=w.signal(None::<(Value,String)>);
        let result=w.signal(Arc::<str>::from(""));
        let fields=Rc::new(move|w:&mut W|->Result<Value,String>{
            let mut settings=json!({});
            for (key,kind,required,n) in &inputs{
                let raw=value(w,*n);
                if raw.is_empty(){if *required{return Err(format!("{key} is required"));}continue;}
                settings[key]=match kind.as_str(){"text"=>Value::String(raw),"integer"=>json!(raw.parse::<i64>().map_err(|_|format!("{key} needs an integer"))?),"boolean"=>json!(raw.parse::<bool>().map_err(|_|format!("{key} needs true or false"))?),_=>serde_json::from_str(&raw).map_err(|e|format!("{key}: {e}"))?};
            }
            if !sync{return Ok(json!({"operation":"invoke","contribution":target,"arguments":settings}));}
            Ok(json!({"uid":existing["uid"].as_str().unwrap_or(&new_uid),"revision":existing["revision"].as_u64().unwrap_or(0),"provider":target,"name":value(w,name.unwrap()),"interval_seconds":value(w,interval.unwrap()).parse::<u64>().map_err(|_|"Choose a positive interval")?,"incoming_filter":serde_json::from_str::<Value>(&value(w,filter.unwrap())).map_err(|e|e.to_string())?,"protein_uid":Some(w.get(protein)).filter(|s|!s.is_empty()),"direction":w.get(direction),"enabled":true,"settings":settings}))
        });
        for (label,review) in if sync{vec![("Preview binding",true),("Save binding",false)]}else{vec![("Invoke",false)]}{
            let p=p.clone();let fields=fields.clone();button(w,root,label,move|w|{
                let draft=match fields(w){Ok(v)=>v,Err(e)=>{w.set(p.status,e.into());return;}};
                let cmd=if !sync{draft.clone()}else if review{json!({"operation":"preview","binding":draft})}else{
                    let proof=w.get(preview).filter(|(b,_)|b==&draft).map(|(_,proof)|proof);
                    if draft["direction"]!="incoming" && proof.is_none(){w.set(p.status,"Preview these outgoing settings first".into());return;}
                    json!({"operation":"save_binding","binding":draft,"preview":proof})
                };
                p.call(w,Request::Plugin(Command::Operation(cmd)),move|w,v|{
                    if !w.rt.signal_alive(result.id){return;}
                    if review && let Some(token)=v["preview"].as_str(){w.set(preview,Some((draft.clone(),token.into())));}
                    w.set(result,pretty(v).into());
                });
            });
        }
        look::status(w,root,"Result",move|w|w.get(result));
        button(w,root,"Close plugin settings",move|w|w.set(editor,None));
    });
}
fn operation(p:&Rc<Panel>,w:&mut W,root:Node,label:&str,operation:Value){
    let p=p.clone();button(w,root,label,move|w|p.send(w,Request::Plugin(Command::Operation(operation.clone()))));
}
