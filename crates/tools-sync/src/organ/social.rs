//! An action taken from a retained answer carries the exact document, cursor,
//! recipient or revision displayed in that answer into a fresh review form.
use super::*;

pub(super) fn followups(w:&mut W,root:Node,v:&Value,catalog:&Value,chosen:Signal<Value>){
    let mut actions=vec![];
    if let Some(hash)=v["preview_hash"].as_str(){
        for (key,name) in [("report_preview","send-report"),("document","publish"),("snippet","publish")]{
            if let Some(document)=v.get(key){actions.push((name,json!({"record":v["record"],"document":document,"preview_hash":hash})));}
        }
    }
    if v["can_resend"]==true{actions.push(("resend-expired-private",json!({"message":v["message"]})));}
    if v["can_resume"]==true{actions.push(("resume-private",json!({"message":v["message"]})));}
    for r in rows(v,"received_reports"){
        actions.push(("dismiss-report",json!({"id":r["id"]})));
        if v["can_manage_services"]==true{actions.push(("remove-listing",json!({"post":r["document"]["document"]["id"]})));}
    }
    for r in rows(v,"results").iter().chain(rows(v,"posts")).chain(rows(v,"announcements")){
        if let Some(post)=r["document"]["id"].as_str(){
            actions.push(("open-request",json!({"post":r["document"]})));
            actions.push(("preview-report",json!({"post":post,"service":r["source"]})));
            actions.push(("mute-post",json!({"post":post,"whole_author":false})));
        }
    }
    for r in rows(v,"requests"){for m in rows(r,"messages"){actions.push(("private-delivery-status",json!({"message":m["uid"].as_str().or(m["record"].as_str())})));}}
    for f in rows(v,"subscriptions"){actions.push(("subscription-results",json!({"id":f["id"]})));actions.push(("save-subscription",json!({"filter":f}))); }
    for c in rows(&v["asks"],"contacts"){actions.push(("set-ask-contact",json!({"choice":c["choice"]})));}
    if let Some(cursor)=v["next_conflict_after"].as_str(){let mut query=v["query"].clone();query["after"]=json!(cursor);actions.push(("search",json!({"query":query,"services":[]})));}
    for (name,defaults) in actions{
        let Some(template)=catalog["commands"].as_object().into_iter().flat_map(|sections|sections.values()).flat_map(|section|section.as_array().into_iter().flatten()).find(|s|s["name"]==name)else{continue;};
        let mut s=template.clone();s["defaults"]=defaults.clone();
        let target=["record","message","post","id"].iter().find_map(|k|defaults[*k].as_str()).unwrap_or("");
        button(w,root,&format!("Review {} {target}",name.replace('-'," ")),move|w|w.set(chosen,s.clone()));
    }
}

pub(super) fn claims(p:&Rc<Panel>,w:&mut W,root:Node,profile:Node){
    let subject=field(w,root,"Profile Organ","",128);let listings=w.signal(Value::Null);
    let p=p.clone();button(w,root,"Choose signed public claims",move|w|{
        let subject=value(w,subject);p.call(w,Request::Organ(Command::Claims{subject,before:None}),move|w,v|w.set(listings,v.clone()));
    });
    w.effect(move|w|{
        let list=w.get(listings);for c in rows(&list,"claims"){
            let doc=c["document"].clone();info(w,root,&doc["statement"]);
            button(w,root,"Add signed snapshot to draft",move|w|{
                let mut draft:Value=serde_json::from_str(&value(w,profile)).unwrap_or_else(|_|json!({"name":"","description":""}));
                if !draft["claims"].is_array(){draft["claims"]=json!([]);}if let Some(claims)=draft["claims"].as_array_mut(){
                    claims.retain(|c|c["statement"]["claim"]!=doc["statement"]["claim"]||c["statement"]["issuer"]!=doc["statement"]["issuer"]);
                    if claims.len()<4{claims.push(doc.clone());w.set_field_text(profile,&pretty(&draft));}
                }
            });
        }
    });
    button(w,root,"Remove last draft claim",move|w|if let Ok(mut v)=serde_json::from_str::<Value>(&value(w,profile))&&let Some(claims)=v["claims"].as_array_mut(){claims.pop();w.set_field_text(profile,&pretty(&v));});
}
