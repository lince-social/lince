//! Fixed, verified file copies. Incoming offers require a destination gesture.
use super::*;
pub enum Command{Send{recipient:String,sources:Vec<String>},Accept{id:String,directory:String},Stop(String)}
pub(super) fn mount(p:&Rc<Panel>,w:&mut W,body:Node){
    section(w,body,"Blob Sync");note(w,body,"Send a fixed copy. The recipient must accept each offer.");
    let sources=w.signal(Vec::<(String,String)>::new());let recipient=w.signal(String::new());
    let row=look::row(w,body,4.);
    for (name,scope) in [("Choose files",FileScope::File),("Choose folder",FileScope::Folder)]{
        picker(w,row,name,p.item,FileMode::Read,scope,move|w,g,n|{let mut files=w.get(sources);if files.len()<256 && !files.iter().any(|(source,_)|source==g){files.push((g.to_owned(),n.to_owned()));w.set(sources,files);}});
    }
    button(w,row,"Clear selection",move|w|w.set(sources,Vec::new()));
    look::status(w,body,"Selected files",move|w|w.get(sources).iter().map(|(_,n)|n.as_str()).collect::<Vec<_>>().join(", ").into());
    let panel=p.clone();button(w,row,"Send copy",move|w|{
        if !w.operation_allowed("send a file copy"){return;}
        let files=w.get(sources);let recipient=w.get(recipient);if files.is_empty()||recipient.is_empty(){w.set(panel.status,"Choose files and a recipient".into());return;}
        let item=panel.item;panel.call(w,Request::Blob(Command::Send{recipient,sources:files.iter().map(|f|f.0.clone()).collect()}),move|w,_|w.report_operation(item,"send a file copy"));
    });
    let panel=p.clone();p.watch(w,Page::Files,move|w,data|{
        choice(w,body,rows(data,"targets").iter().map(|t|(string(t,"node_id").into(),format!("{} · {}",string(t,"label"),if t["nearby"]==true{"Nearby"}else{"Contact"}))).collect(),recipient);
        for t in rows(data,"transfers"){let id=string(t,"id").to_string();let state=string(t,"state");let incoming=t["direction"]=="incoming";
            title(w,body,&format!("{} · {} · {state}",if incoming{"Receiving"}else{"Sending"},string(t,"label")));
            let list=rows(&t["manifest"],"entries");let bytes=list.iter().filter_map(|r|r["size"].as_u64()).sum::<u64>();
            note(w,body,&format!("{} files · {} / {bytes} bytes · {} {}",list.len(),t["progress"],string(t,"destination"),string(t,"error")));
            let expanded=w.signal(false);let manifest=list.to_owned();
            w.effect(move|w|{let all=w.get(expanded);for f in manifest.iter().take(if all{usize::MAX}else{12}){note(w,body,&format!("{} · {} bytes",string(f,"path"),f["size"]));}
                if manifest.len()>12 {button(w,body,if all{"Show fewer files"}else{"Show all files"},move|w|w.set(expanded,!all));}
            });
            if incoming && (state=="offered" || (state=="accepted"&&!string(t,"error").is_empty())){
                let p=panel.clone();let id=id.clone();
                picker(w,body,"Accept copy to folder",panel.item,FileMode::ReadWrite,FileScope::Folder,move|w,g,_|{
                    if !w.operation_allowed("accept a file copy"){return;}
                    let item=p.item;p.call(w,Request::Blob(Command::Accept{id:id.clone(),directory:g.into()}),move|w,_|w.report_operation(item,"accept a file copy"));
                });
            }
            if matches!(state,"offered"|"accepted"){let p=panel.clone();button(w,body,if incoming&&state=="offered"{"Decline"}else{"Cancel copy"},move|w|p.send(w,Request::Blob(Command::Stop(id.clone()))));}
        }
    });
}
