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
    for item in rows(v,"saved_searches"){let f=&item["filter"];actions.push(("subscription-results",json!({"id":f["id"]})));actions.push(("save-subscription",json!({"filter":f})));actions.push(("clear-subscription-matches",json!({"id":f["id"]})));actions.push(("remove-subscription",json!({"id":f["id"]})));}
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
    let pager=p.clone();let p=p.clone();button(w,root,"Choose signed public claims",move|w|{
        let subject=value(w,subject);p.call(w,Request::Organ(Command::Claims{subject,before:None}),move|w,v|w.set(listings,v.clone()));
    });
    w.effect(move|w|{
        let list=w.get(listings);if let Some(before)=list["next"].as_str(){
            let before=before.to_owned();let p=pager.clone();button(w,root,"More signed claims",move|w|{let subject=value(w,subject);p.call(w,Request::Organ(Command::Claims{subject,before:Some(before.clone())}),move|w,v|w.set(listings,v.clone()));});
        }for c in rows(&list,"claims"){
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

pub(super) fn locations(p:&Rc<Panel>,w:&mut W,root:Node,v:&Value){
    for thread in rows(v,"requests"){
        for message in rows(thread,"messages"){
            let reference=string(message,"body").lines().find(|line|line.trim().starts_with("lince-location:1:"));
            let Some(raw)=reference.filter(|s|s.len()<=1024)else{continue;};let raw=raw.to_owned();
            let show=w.signal(false);button(w,root,"Open private location controls",move|w|w.set(show,true));
            let p=p.clone();w.effect(move|w|if w.get(show){crate::location::received(&p,w,root,&raw);});
        }
    }
}

pub(super) fn subscription(w:&mut W,root:Node,output:Node,current:&Value){
    let uid=field(w,root,"Saved search ID",string(current,"id"),128);
    let label=field(w,root,"Search name",string(current,"label"),256);
    let query=field(w,root,"Search terms",string(&current["query"],"text"),2048);
    let endpoints=field(w,root,"Search services",&rows(current,"services").iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "),4096);
    let minutes=field(w,root,"Check interval (minutes)",&current["interval_minutes"].as_u64().unwrap_or(60).to_string(),8);
    let start=field(w,root,"Quiet hours start",&current["quiet_start_hour"].as_u64().unwrap_or(22).to_string(),2);
    let end=field(w,root,"Quiet hours end",&current["quiet_end_hour"].as_u64().unwrap_or(8).to_string(),2);
    let on=toggle(w,root,"Check periodically",current["enabled"]==true);
    let notify=toggle(w,root,"Show notifications",current["notifications"]==true);let saved=current.clone();
    button(w,root,"Use saved search settings",move|w|{
        let (Ok(interval),Ok(start),Ok(end))=(value(w,minutes).parse::<u32>(),value(w,start).parse::<u32>(),value(w,end).parse::<u32>())else{return;};
        let id=value(w,uid);
        let mut filter=if saved.is_object(){saved.clone()}else{json!({})};
        filter["id"]=json!(id);filter["label"]=json!(value(w,label));filter["query"]["text"]=json!(value(w,query));
        filter["services"]=json!(value(w,endpoints).split(',').map(str::trim).filter(|s|!s.is_empty()).collect::<Vec<_>>());
        filter["interval_minutes"]=json!(interval);filter["quiet_start_hour"]=json!(start);filter["quiet_end_hour"]=json!(end);filter["enabled"]=json!(w.get(on));filter["notifications"]=json!(w.get(notify));
        w.set_field_text(output,&pretty(&filter));
    });
}
