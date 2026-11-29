use super::*;
#[derive(Clone)]
pub enum Command{Preview{record:String,target:String},Send{record:String,target:String,hash:String},Thread{id:String,accept:bool},Replica{root:String,target:String},Move{id:String,accept:bool},CancelMove(String),Transfer{id:String,transfer:String,person:String,revision:u64,accept:bool}}
fn action(p:&Rc<Panel>,w:&mut W,body:Node,title:&str,command:Command){let p=p.clone();button(w,body,title,move|w|p.send(w,Request::Offer(command.clone())));}
pub(super) fn mount(p:&Rc<Panel>,w:&mut W,body:Node){
    section(w,body,"Pending offers");let record=field(w,body,"Record to move","",128);let target=field(w,body,"Destination Organ","",256);
    let prepared=w.signal(None::<(String,String,String)>);let preview=w.signal(Arc::<str>::from(""));
    let panel=p.clone();button(w,body,"Preview move",move|w|{let record=value(w,record);let target=value(w,target);let req=Command::Preview{record:record.clone(),target:target.clone()};
        w.set(prepared,None);panel.call(w,Request::Offer(req),move|w,result|{if let Some(hash)=result["hash"].as_str(){w.set(prepared,Some((record.clone(),target.clone(),hash.into())));}w.set(preview,pretty(result).into());});
    });
    look::status(w,body,"Move preview",move|w|w.get(preview));
    let panel=p.clone();button(w,body,"Offer the reviewed move",move|w|{
        if let Some((r,t,hash))=w.get(prepared) && r==value(w,record) && t==value(w,target){panel.call(w,Request::Offer(Command::Send{record:r,target:t,hash}),move|w,_|w.set(prepared,None));}
        else{w.set(panel.status,"Preview the current move first".into());}
    });
    let panel=p.clone();p.watch(w,Page::Offers,move|w,data|{
        for row in rows(data,"pending"){let id=string(row,"subject_uid").to_owned();let kind=string(row,"kind");let peer=string(row,"other_party");
            title(w,body,&format!("{kind} · {} · {peer}",string(row,"direction")));
            match kind{
                "thread-invite"=>for (label,accept) in [("Accept invitation",true),("Decline privately",false)]{action(&panel,w,body,label,Command::Thread{id:id.clone(),accept});},
                "replica-grant"=>action(&panel,w,body,"Cancel replica offer",Command::Replica{root:id,target:peer.to_owned()}),
                "record-move"=>if let Some(m)=rows(data,"moves").iter().find(|m|m["uid"]==id){info(w,body,m);
                    if m["direction"]=="incoming"&&m["state"]=="offered"{for (label,accept) in [("Accept move and complete set",true),("Decline move privately",false)]{action(&panel,w,body,label,Command::Move{id:id.clone(),accept});}}
                    else if m["direction"]=="outgoing" && matches!(string(m,"state"),"offered"|"changed"){action(&panel,w,body,"Cancel move",Command::CancelMove(id));}},
                "transfer"=>if let Some(t)=rows(data,"transfers").iter().find(|t|t["uid"]==id){for(label,accept) in [("Accept transfer",true),("Reject transfer",false)]{action(&panel,w,body,label,Command::Transfer{id:id.clone(),transfer:string(t,"transfer").into(),person:string(t,"person").into(),revision:t["revision"].as_u64().unwrap_or(0),accept});}},
                "blob-sync"=>{let page=panel.page;button(w,body,"Review file copy",move|w|w.set(page,Page::Files));},_=>{}
            }
        }
        for key in ["moves","outcomes","refusals","transfers","replicas"]{let values=rows(data,key);if !values.is_empty(){title(w,body,key);for v in values{info(w,body,v);}}}
    });
}
