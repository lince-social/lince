//! Review the actual page and private head before pinning the region. A
//! behavior receives only its limited reading, never the source document.
use super::*;

fn triple(w:&World,f:NodeIdx)->Result<[f64;3],String>{
    let values=look::field_text(w,f).split_whitespace().map(|v|
        v.parse::<f64>().ok().filter(|x|x.is_finite()).ok_or("Enter finite coordinates in metres")
    ).collect::<Result<Vec<_>,_>>()?;
    values.try_into().map_err(|_|"Enter three coordinates separated by spaces".into())
}

fn call(branch:&str,id:&str,cursor:Value)->Value {
    json!({"owner":"laboratory","member":"site","version":1,"subject":branch,
        "args":{"do":"region","grant":id,"cursor":cursor}})
}

fn attach(d:&mut Value,branch:&str,id:&str)->Result<(),String>{
    let next=call(branch,id,Value::Null);
    if d["reads"].is_null(){d["reads"]=json!({});}
    let reads=d["reads"].as_object_mut().ok_or("Choose named readings")?;
    if let Some(existing)=reads.get("siteRegion") && existing!=&next {
        return Err("Remove the existing siteRegion reading before choosing a different region".into());
    }
    reads.insert("siteRegion".into(),next);
    Ok(())
}

pub(super) fn controls(
    w:&mut World,p:NodeIdx,s:Site,task:NodeIdx,rows:NodeIdx,bytes:NodeIdx,tokens:NodeIdx,reply:NodeIdx,
) {
    note(w,p,"Only fully enclosed objects on this saved branch are included. Fields, purpose and budgets are fixed on approval. The grant is private to this account. A new branch head, revocation or expiry stops later reads.");
    let low=input(w,p,"Minimum east, north and up in metres","-5 -5 0");
    let high=input(w,p,"Maximum east, north and up in metres","5 5 4");
    let exposed=w.signal(0usize);
    lince_controls::select(w,p,"Visible fields",["Centres","Centres and extents","Names","Names, centres and extents"]
        .into_iter().map(Arc::from).collect(),exposed);
    let ttl=input(w,p,"Minutes before expiry (1–1440)","30");
    let grant=input(w,p,"Current region grant","");
    let pending=w.signal(None::<(u64,Arc<Value>)>);
    let build=move|w:&World|->Result<Value,String>{
        let choice=w.peek(exposed).ok_or("Choose the visible fields")?;
        let bounds=[triple(w,low)?,triple(w,high)?];
        let q=json!({"task":filled(w,task)?,"projection":{"Region":{"bounds_m":bounds,
            "names":choice>=2,"centres":choice!=2,"extents":choice==1 || choice==3}},
            "limit":number(w,rows)?,"bytes":number(w,bytes)?,
            "token_limit":number(w,tokens)?,"reply_tokens":number(w,reply)?});
        serde_json::from_value::<project::SiteQuery>(q.clone()).map_err(|e|e.to_string())?.validate_region()?;
        let minutes=number(w,ttl)?;
        if !(1..=1440).contains(&minutes) {return Err("Choose between one minute and one day".into());}
        Ok(json!({"query":q,"branch":filled(w,s.branch)?,"minutes":minutes}))
    };
    let row=look::wrap_row(w,p);
    s.button(w,row,"Review visible objects",move|w|{
        let plan=build(w)?;
        w.set(s.e.reply,Arc::new(Value::Null));
        s.e.send(w,json!({"do":"site","branch":plan["branch"],
            "operation":{"do":"page","query":plan["query"],"cursor":null}}))?;
        let generation=w.peek(s.e.generation).ok_or("Editor closed")?;
        w.set(pending,Some((generation,Arc::new(plan))));
        Ok(())
    });
    s.e.command(w,row,"Grant reviewed region",move|w|{
        let (generation,plan)=w.peek(pending).flatten().ok_or("Review the region first")?;
        let actual=build(w)?;
        let page=w.peek(s.e.reply).ok_or("Finish the region preview first")?;
        if *plan!=actual || !page["head"].is_array() || !page["rows"].is_array()
            || w.peek(s.e.generation)!=Some(generation)
        {return Err("The reviewed region or its settings changed. Review again.".into());}
        let minutes=actual["minutes"].as_i64().ok_or("Enter an expiry time")?;
        Ok(json!({"do":"site","branch":actual["branch"],"operation":{
            "do":"grant","head":page["head"],"query":actual["query"],"ticket":nucleus::new_uid("region"),
            "until_ms":nucleus::execution::now().timestamp_millis().saturating_add(minutes*60_000),
        }}))
    });
    s.button(w,row,"Use returned grant",move|w|{
        let v=w.peek(s.e.reply).ok_or("Grant the reviewed region first")?;
        let id=v["operation"]["grant"].as_str().ok_or("Choose a region grant receipt")?;
        w.set_field_text(grant,id);
        Ok(())
    });
    let row=look::wrap_row(w,p);
    for (label,next) in [("Read authorized region",false),("Next authorized page",true)] {
        s.e.command(w,row,label,move|w|{
            let id=filled(w,grant)?;
            let cursor=if next {
                let r=w.peek(s.e.reply).ok_or("Read the region first")?;
                if r["grant"]!=id || !r["next"].is_object() {return Err("No next page for this grant".into());}
                r["next"].clone()
            }else{Value::Null};
            Ok(json!({"do":"read","call":call(&filled(w,s.branch)?,&id,cursor)}))
        });
    }
    s.e.command(w,row,"Revoke region",move|w|{
        Ok(json!({"do":"site","branch":filled(w,s.branch)?,"operation":{"do":"revoke","grant":filled(w,grant)?}}))
    });
    look::button(w,row,"Add reading to draft",move|w|s.e.update(w,|w,d|
        attach(d,&filled(w,s.branch)?,&filled(w,grant)?)
    ));
    note(w,p,"The first page is available as siteRegion. A partial page cannot establish absence. To supply one coordinate to a trained model, choose a row on the first page and a model input in metres.");
    let ordinal=input(w,p,"Row number starting at 1","1");
    let column=w.signal(0usize);
    lince_controls::select(w,p,"Coordinate",["Centre east","Centre north","Centre up","Extent east","Extent north","Extent up"]
        .into_iter().map(Arc::from).collect(),column);
    let model=input(w,p,"Model node","policy");
    let port=input(w,p,"Input name","x0");
    look::button(w,p,"Connect coordinate to input",move|w|s.e.update(w,|w,d|{
        let id=filled(w,grant)?;
        let r=w.peek(s.e.reply).ok_or("Inspect the authorized first page")?;
        let page=r["rows"].as_array().ok_or("Inspect the authorized first page")?;
        if r["grant"]!=id || r["covered"].as_u64()!=Some(page.len() as u64){
            return Err("Read the first page for the current grant".into());
        }
        let i=number(w,ordinal)?.checked_sub(1).ok_or("Start at row one")?;
        let choice=w.peek(column).ok_or("Choose a coordinate")?;
        let field=if choice<3 {"centre_m"}else{"extent_m"};
        let path=format!("/rows/{i}/Region/{field}/{}",choice%3);
        let value=r.pointer(&path).and_then(Value::as_f64).ok_or("The selected coordinate is unavailable")?;
        attach(d,&filled(w,s.branch)?,&id)?;
        let name=filled(w,model)?;
        let input=filled(w,port)?;
        let edge=d.pointer_mut("/runtime/graph/nodes").and_then(|nodes|nodes.get_mut(name.as_str()))
            .and_then(|node|node.get_mut("inputs")).and_then(|inputs|inputs.get_mut(input.as_str()))
            .ok_or("Choose an existing graph node and input")?;
        if edge["field"]["unit"]!="m" || edge["field"]["delivery"]!="value" || !edge["timing"].is_null() {
            return Err("Choose a value input in metres without a live timing requirement".into());
        }
        let kind:nucleus::geist::Domain=serde_json::from_value(edge["field"]["domain"].clone()).map_err(|e|e.to_string())?;
        if !kind.accepts(&json!(value)){return Err("The coordinate is outside the model input limits".into());}
        edge["source"]=json!({"from":"read","name":"siteRegion","path":path});
        edge["optional"]=json!(false);
        edge["fallback"]=Value::Null;
        let draft:nucleus::geist::Draft=serde_json::from_value(d.clone()).map_err(|e|e.to_string())?;
        draft.validate()
    }));
}
