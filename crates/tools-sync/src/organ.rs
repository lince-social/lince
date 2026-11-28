//! Organ administration and social requests use the Cell's published form schemas.
use super::*;
use serde_json::json;
mod social;
pub enum Command{Claims{subject:String,before:Option<String>},Act(Value),Nearby{node:String,name:String,pair:bool},ScanFile(String),ScanCamera(u32),Cameras,Qr(String)}
pub(super) fn mount(panel:&Rc<Panel>,w:&mut W,root:Node){
    title(w,root,"Organ Castle");
    let selected=w.signal(Value::Null);let chosen=w.signal(Value::Null);let report=w.signal(Value::Null);let invite=field(w,root,"Pairing or enrolment code","",8192);
    button(w,root,"Copy invitation",move|w|{let code=value(w,invite);if !code.is_empty(){w.copy_text(&code);}});
    let name=field(w,root,"Contact name","",256);
    let accept=toggle(w,root,"I reviewed this invitation and its Organ",false);
    let p=panel.clone();button(w,root,"Add known Organ",move|w|{if w.get(accept){let v=json!({"action":"add-known-organ","name":value(w,name),"invite":value(w,invite)});p.send(w,Request::Organ(Command::Act(v)));}});
    let p=panel.clone();picker(w,root,"Read QR image",p.item,FileMode::Read,FileScope::File,move|w,g,_|p.call(w,Request::Organ(Command::ScanFile(g.into())),move|w,v|w.set_field_text(invite,string(v,"scanned"))));
    let cams=w.signal(Vec::<Value>::new());let p=panel.clone();button(w,root,"Choose QR camera",move|w|p.call(w,Request::Organ(Command::Cameras),move|w,v|w.set(cams,v.as_array().cloned().unwrap_or_default())));
    let p=panel.clone();w.effect(move|w|{for cam in w.get(cams){let p=p.clone();let Some(index)=cam["index"].as_u64().and_then(|n|u32::try_from(n).ok())else{continue;};button(w,root,string(&cam,"name"),move|w|p.call(w,Request::Organ(Command::ScanCamera(index)),move|w,v|w.set_field_text(invite,string(v,"scanned"))));}});
    let p=panel.clone();let qr=w.signal(Vec::<u8>::new());button(w,root,"Display invitation QR",move|w|{let text=value(w,invite);p.call(w,Request::Organ(Command::Qr(text)),move|w,v|if let Ok(bytes)=serde_json::from_value(v.clone()){w.set(qr,bytes);});});
    w.effect(move|w|{let png=w.get(qr);if !png.is_empty(){let key=w.image_from_bytes(png.into());w.image(root,LayoutStyle::default().fixed(224.,224.),Visual::NONE,key,lince_content::image::ImageFit::Contain);}});
    let group=w.signal("Contacts".to_owned());choice(w,root,["Contacts","Device roster","Pairing","Nearby","Mail","Discovery","Public profile","Local settings","Ask contacts","Saved searches","Operator"].into_iter().map(|s|(s.into(),s.into())).collect(),group);
    let snap=w.signal(Value::Null);panel.watch(w,Page::Organs,move|w,v|w.set(snap,v.clone()));
    let p=panel.clone();w.effect(move|w|{
        let g=w.get(group);let v=w.get(snap);
        for entry in rows(&v,match g.as_str(){"Contacts"=>"organs","Device roster"=>"roster","Nearby"=>"nearby","Pairing"=>"pairing",_=>"social"}){
            if g=="Nearby"{let node=string(entry,"node_id").to_owned();note(w,root,entry["name"].as_str().unwrap_or(&node));
                for (label,pair) in [("Pair nearby Organ",true),("Open nearby conversation",false)]{let p=p.clone();let node=node.clone();button(w,root,label,move|w|{let name=value(w,name);p.call(w,Request::Organ(Command::Nearby{node:node.clone(),name,pair}),move|w,v|w.set(report,v.clone()));});}
            }else{let e=entry.clone();button(w,root,entry["head"].as_str().or(entry["name"].as_str()).unwrap_or("Details"),move|w|w.set(selected,e.clone()));}
        }
        let descriptors=&v["commands"][&g];for schema in descriptors.as_array().into_iter().flatten(){let s=schema.clone();button(w,root,string(schema,"name").replace('-'," ").as_str(),move|w|w.set(chosen,s.clone()));}
    });
    w.effect(move|w|{let row=w.get(selected);if !row.is_null(){info(w,root,&row);}});
    let p=panel.clone();w.effect(move|w|{
        let s=w.get(chosen);if s.is_null(){return;}let target=w.get(selected);let social=s["social"]==true;
        let label=string(&s,"name");title(w,root,&label.replace('-'," "));let mut inputs=Vec::new();
        for (key,prop) in s["properties"].as_object().into_iter().flatten(){
            if key==if social{"command"}else{"action"}{continue;}
            let ty=prop["type"].as_str().unwrap_or("json");let initial=s["defaults"].get(key).cloned().or_else(||prop.get("default").cloned()).unwrap_or_else(||if matches!(key.as_str(),"organ"|"target"|"organ_uid"){target["uid"].clone()}else{Value::Null});
            let initial=if let Some(v)=initial.as_str(){v.into()}else if initial.is_null(){String::new()}else{initial.to_string()};
            let n=field(w,root,&key.replace('_'," "),&initial,65536);let options=prop["enum"].as_array().cloned().unwrap_or_default();for o in options.iter().filter_map(Value::as_str){let o=o.to_owned();button(w,root,&o.clone(),move|w|w.set_field_text(n,&o));}
            if matches!((label,key.as_str()),("root-key-export","destination")|("root-key-detach","copy_at")|("import-profile-image","path")){
                let mode=if label=="root-key-export"{FileMode::Create}else{FileMode::Read};picker(w,root,"Choose file",p.item,mode,FileScope::File,move|w,g,_|w.set_field_text(n,g));
            }
            if label=="save-subscription"&&key=="filter"{social::subscription(w,root,n,&s["defaults"]["filter"]);}
            if label=="save-profile"&&key=="fields"{social::claims(&p,w,root,n);}
            if key=="choice"&&label=="set-ask-contact"{
                let organ=field(w,root,"Contact Organ",string(&target,"uid"),128);let ask=toggle(w,root,"Ask this contact",false);let answer=toggle(w,root,"Answer this contact",false);let forward=toggle(w,root,"Forward questions from this contact",false);
                button(w,root,"Use contact search consent",move|w|{let v=json!({"organ":value(w,organ),"ask":w.get(ask),"answer":w.get(answer),"forward":w.get(forward)});w.set_field_text(n,&pretty(&v));});
            }
            if matches!(key.as_str(),"fields"|"accept_fields"|"offer_fields")&&label!="save-profile"{
                let named=field(w,root,"Named fields, separated by commas","",2048);
                for label in ["All fields","Minimum only","Named fields"]{button(w,root,label,move|w|{let raw=match label{"All fields"=>"null".into(),"Minimum only"=>"[]".into(),_=>json!(value(w,named).split(',').map(str::trim).filter(|s|!s.is_empty()).collect::<Vec<_>>()).to_string()};w.set_field_text(n,&raw);});}
            }
            if let Some(desc)=prop["description"].as_str(){note(w,root,desc);}
            if !matches!(ty,"string"|"integer"|"number"|"boolean")&&prop.get("properties").is_some(){info(w,root,prop);}
            inputs.push((n,key.clone(),ty.to_owned(),s["required"].as_array().is_some_and(|a|a.contains(&json!(key)))));
        }
        let preview=w.signal(Value::Null);let build=Rc::new(move|w:&W|->Result<Value,String>{
            let mut v=if social{json!({"command":s["name"]})}else{json!({"action":s["name"]})};
            for (input,key,ty,required)in &inputs{let text=value(w,*input);if text.is_empty()&&!*required{continue;}
                v[key]=if ty=="string"{json!(text)}else{serde_json::from_str(&text).map_err(|e|format!("{key}: {e}"))?};}
            Ok(if social{json!({"action":"social","request":v})}else{v})
        });
        let prepare=build.clone();let p2=p.clone();button(w,root,"Review request",move|w|match prepare(w){Ok(v)=>w.set(preview,v),Err(e)=>w.set(p2.status,e.into())});
        let p=p.clone();w.effect(move|w|{let reviewed=w.get(preview);if reviewed.is_null(){return;}info(w,root,&reviewed);let p=p.clone();let build=build.clone();
            button(w,root,"Submit reviewed request",move|w|{if build(w).ok().as_ref()!=Some(&reviewed){w.set(p.status,"Review the changed request first".into());return;}p.call(w,Request::Organ(Command::Act(reviewed.clone())),move|w,v|w.set(report,v.clone()));});
        });
    });
    let reader=panel.clone();w.effect(move|w|{let result=w.get(report);if !result.is_null(){info(w,root,&result);social::locations(&reader,w,root,&result);public_routes(w,root,&result,0);let catalog=w.peek(snap).unwrap_or_default();social::followups(w,root,&result,&catalog,chosen);}});
}

fn public_routes(w:&mut W,root:Node,v:&Value,depth:usize){
    if depth>5{return;}
    if let (Some(a),Some(expiry))=(v.get("transport"),v["expires_at"].as_i64()){
        let area=|s:&str|->Option<(f64,f64,u32)>{let a=&a[s];Some((a["latitude_e5"].as_i64()? as f64/100000.,a["longitude_e5"].as_i64()? as f64/100000.,u32::try_from(a["radius_metres"].as_u64()?).ok()?))};
        if let (Some(origin),Some(destination))=(area("origin"),area("destination")){button(w,root,"Map public transport areas",move|w|if let Some(h)=w.ext::<lince_tool_hosts::PublicMap>(){(h.0)(w,[origin,destination],expiry);});}
    }
    if let Some(items)=v.as_array(){for item in items.iter().take(100){public_routes(w,root,item,depth+1);}}
    if let Some(props)=v.as_object(){for (key,item) in props{if matches!(key.as_str(),"document"|"announcements"|"search"|"results"|"social"|"entries"|"rows"){public_routes(w,root,item,depth+1);}}}
}
