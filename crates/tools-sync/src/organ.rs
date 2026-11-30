//! Organ administration and social requests use the Cell's published form schemas.
use super::*;
use serde_json::json;
mod social;
mod identity;
mod forms;
mod pages;
mod discovery;
pub enum Command{Identity{host:String},Share{host:String,record:String},Claims{subject:String,before:Option<String>},Act(Value),Nearby{node:String,name:String,pair:bool},ScanFile(String),ScanCamera(u32),Cameras,Qr(String)}
/// The old Organ Castle's "Local settings" page: the Program builds the Configuration panel there
/// for this Castle's item, as the old page held the Configuration Castle.
pub struct LocalSettings(pub Rc<dyn Fn(&mut W,ItemId,Node)>);

/// The old tabs, in order; "Organs" shows first.
const TABS:[&str;8]=["Local settings","Organs","Nearby","Add contact","My devices","Mail","Discovery","Public profile"];
const ORGANS:usize=1;
/// The old Castle's "Licenses and credits": its QR libraries and its social ones (the old showed
/// them as two buttons of the same name, review item 4: one button here).
const CREDITS:&[lince_components::parts::Credit]=&[
    ("nokhwa","l1npengtul and contributors",include_str!("../licenses/organ/nokhwa-Apache-2.0.txt")),
    ("qrcode-rust","Kenneth Yip and contributors",include_str!("../licenses/organ/qrcode-MIT.txt")),
    ("rqrr","Wanja B. (WanzenBug), Daniel Beer, and contributors",include_str!("../licenses/organ/rqrr-LICENSES.txt")),
    ("image","The image-rs developers",include_str!("../licenses/organ/image-MIT.txt")),
    ("rfd","The rfd contributors",include_str!("../licenses/organ/rfd-MIT.txt")),
    ("base64","Marshall Pierce and contributors",include_str!("../licenses/organ/base64-MIT.txt")),
    ("vodozemac","The Matrix.org Foundation and contributors",include_str!("../licenses/organ/vodozemac-Apache-2.0.txt")),
];

/// Text typed in a page's editors while another page is shown (the old pages stayed built, only
/// hidden): by page and the editor's place among the page's editors, with its name.
type Drafts=Rc<RefCell<std::collections::HashMap<(usize,usize),(Option<Arc<str>>,String)>>>;

/// A page's own editors (not a Record's), in order.
fn editors(w:&W,root:Node)->Vec<Node>{
    let mut found=Vec::new();let mut stack=vec![root];
    while let Some(n)=stack.pop(){
        if w.fields.get(&n).is_some_and(|f|matches!(f.binding,lince_content::world::FieldBinding::Local)){found.push(n);}
        let kids:Vec<Node>=w.rows.children(n).collect();stack.extend(kids.into_iter().rev());
    }
    found
}
fn name(w:&W,n:Node)->Option<Arc<str>>{w.rows.semantics.get(&n).and_then(|s|s.name.clone())}

/// The old Organ Castle (`native/organ_castle.rs`): "Organ", the tabs, "Reconnect" and "Licenses
/// and credits" in one wrapping row, the 14 px status, then the chosen tab's page; the credits
/// open under the page.
pub(super) fn mount(panel:&Rc<Panel>,w:&mut W,root:Node){
    title(w,root,"Organ");
    let page=w.signal(ORGANS);let generation=w.signal(0u32);
    let drafts:Drafts=Rc::default();let shown_body=Rc::new(Cell::new(None::<Node>));
    let tabs=look::wrap_row(w,root);
    for (i,name) in TABS.into_iter().enumerate(){
        let (drafts,shown_body)=(drafts.clone(),shown_body.clone());
        button(w,tabs,name,move|w|{
            // What was typed in the page shown is kept for when it shows again.
            if let (Some(body),Some(was))=(shown_body.get(),w.peek(page)){
                for (k,n) in editors(w,body).into_iter().enumerate(){drafts.borrow_mut().insert((was,k),(self::name(w,n),value(w,n)));}
            }
            w.set(page,i);
        });
    }
    // "Reconnect" subscribes to the Organs' data again.
    button(w,tabs,"Reconnect",move|w|{let n=w.peek(generation).unwrap_or(0);w.set(generation,n.wrapping_add(1));});
    w.set(panel.status,"Connecting to the local Organ…".into());
    let status=panel.status;
    let n=w.bound_label(root,LayoutStyle::default().w(Sizing::Fill(1.)),look::text(look::BODY,look::INK),move|w|w.get(status));
    w.semantics(n,Semantics{role:Role::Label,name:Some("Status".into()),live:Some(lince_content::rows::Live::Polite),..Default::default()});
    let snap=w.signal(Value::Null);
    let p=panel.clone();w.effect(move|w|{
        w.get(generation);
        w.untrack(|w|p.watch(w,Page::Organs,move|w,v|{
            if v.is_null(){return;}
            w.set(snap,v.clone());
            w.set(status,"Connected · drafts change only when you select or reload an Organ".into());
        }));
    });
    let selected=w.signal(None::<String>);
    // The pages' place: the chosen page fills it; the credits open under it.
    let place=w.node(root,NodeKind::Box,look::column_layout().h(Sizing::Fill(1.)),Visual::NONE);
    lince_components::parts::credits(w,tabs,root,CREDITS);
    let p=panel.clone();w.effect(move|w|{
        let shown=w.get(page);
        w.untrack(|w|{
            // Local settings is the Configuration panel filling the page (it scrolls its own
            // pages); the others scroll under the tabs and the status, each from its top.
            let body=if shown==0{
                w.node(place,NodeKind::Box,look::column_layout().h(Sizing::Fill(1.)),Visual::NONE)
            }else{
                w.node(place,NodeKind::Scroll,look::column_layout().h(Sizing::Fill(1.)).scroll_y().gap(look::PANEL_GAP),Visual::NONE)
            };
            match shown{
                0=>if let Some(host)=w.ext::<LocalSettings>(){(host.0)(w,p.item,body);},
                1=>{pages::organs(&p,w,body,snap,selected);identity::mount(&p,w,body);}
                2=>pages::nearby(&p,w,body,snap,selected,page),
                3=>pages::add_contact(&p,w,body),
                4=>pages::devices(&p,w,body,snap),
                5=>pages::mail(&p,w,body),
                6=>discovery::page(&p,w,body,snap),
                _=>discovery::profile(&p,w,body,snap,&json!({})),
            }
            // Back to this page: what was typed in it.
            for (k,n) in editors(w,body).into_iter().enumerate(){
                if let Some((was,text))=drafts.borrow().get(&(shown,k))&&*was==name(w,n)&&*text!=value(w,n){w.set_field_text(n,text);}
            }
            shown_body.set(Some(body));
        });
    });
}
/// The action an answer offers, as the Cell's published request form for it with the answer's
/// values: its fields, "Review request", then the reviewed request's own button.
fn reviewed(panel:&Rc<Panel>,w:&mut W,root:Node,snap:Signal<Value>,chosen:Signal<Value>){
    let report=w.signal(Value::Null);
    let p=panel.clone();w.effect(move|w|{
        let s=w.get(chosen);if s.is_null(){return;}let target=Value::Null;let social=s["social"]==true;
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
            let name=operation(&reviewed).map_or("Submit reviewed request",|(label,_)|label);
            button(w,root,name,move|w|{if build(w).ok().as_ref()!=Some(&reviewed){w.set(p.status,"Review the changed request first".into());return;}submit(&p,w,reviewed.clone(),report);});
        });
    });
    let reader=panel.clone();w.effect(move|w|{let result=w.get(report);if !result.is_null(){info(w,root,&result);social::locations(&reader,w,root,&result);public_routes(w,root,&result,0);let catalog=w.peek(snap).unwrap_or_default();social::followups(w,root,&result,&catalog,chosen);}});
}

fn operation(payload:&Value)->Option<(&'static str,&'static str)>{
    match (payload["action"].as_str()?,payload["request"]["command"].as_str()){
        ("social",Some("search"))=>Some(("Search discovery","search discovery")),
        ("social",Some("save-draft"))=>Some(("Save announcement draft","prepare an announcement")),
        ("social",Some("open-request"))=>Some(("Open discovery request","open a discovery request")),
        ("add-known-organ",_)=>Some(("Add reviewed contact","pair a contact")),
        ("roster-status",_)=>Some(("Inspect devices","inspect the devices")),
        ("mailbox-outbound",_)=>Some(("Inspect outgoing mail","inspect the mail")),
        _=>None
    }
}

fn submit(panel:&Rc<Panel>,w:&mut W,payload:Value,report:Signal<Value>){
    let event=operation(&payload).map(|(_,event)|event);
    if event.is_some_and(|event|!w.operation_allowed(event)){return;}
    let item=panel.item;
    panel.call(w,Request::Organ(Command::Act(payload)),move|w,v|{
        let result=v.get("social").unwrap_or(v);
        w.set(report,result.clone());
        let confirmed=match event{
            Some("pair a contact")=>result["paired"].is_string(),
            Some("inspect the devices")=>result["this_cell"].is_string()&&result["has_roster"].as_bool().is_some(),
            Some("inspect the mail")=>rows(result,"saved_outgoing").iter().any(|r|r["uid"].is_string()),
            Some("search discovery")=>!rows(result,"results").is_empty(),
            Some("prepare an announcement")=>result["record"].is_string(),
            Some("open a discovery request")=>result["conversation"].is_string()||result["record"].is_string(),
            _=>false
        };
        if let Some(event)=event.filter(|_|confirmed){w.report_operation(item,event);}
    });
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
