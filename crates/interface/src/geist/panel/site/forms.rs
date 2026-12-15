//! Structured editing of opening inventory, observation models, placement
//! and cuts. These buttons prepare ordinary draft data for a private trial.
use super::*;
use lince_laboratory::geist::site::stock::{Boundary,Change,Component,Lot,Product};

fn field<T:std::str::FromStr>(w:&World,id:NodeIdx)->Result<T,String>{
    look::field_text(w,id).trim().parse().map_err(|_|"Check the number and its units".into())
}

fn list<T:std::str::FromStr>(w:&World,id:NodeIdx)->Result<Vec<T>,String>{
    look::field_text(w,id).split_whitespace().map(|s|s.parse()
        .map_err(|_|"Enter numbers separated by spaces".into())).collect()
}

fn triple(w:&World,id:NodeIdx)->Result<[u32;3],String>{
    list(w,id)?.try_into().map_err(|_|"Enter three distances in millimetres".into())
}

pub(super) fn relocate(scene:&Value,id:u64,to:u64,transaction:u64,until_s:u64)->Result<Value,String>{
    let ledger=&scene["ledger"];
    let mut lot:Lot=serde_json::from_value(lookup(&ledger["book"]["lots"],id)?.clone()).map_err(|e|e.to_string())?;
    if lot.id!=id || lot.at==to || scene["parts"].as_object().is_some_and(|m|
        m.values().any(|p|p["stock"]["lot"].as_u64()==Some(id))) {
        return Err("Choose an uninstalled lot and a different destination".into());
    }
    lot.mass()?;
    let location=lookup(&ledger["locations"],lot.at)?;
    lookup(&ledger["locations"],to)?;
    lot.at=to;
    let product=Product::split(id,lot);
    let change=Change{
        transaction,until_s,
        holder:location["custodian"].as_u64().ok_or("Missing source custodian")?,
        geometry:ledger["geometry"].as_u64().ok_or("Missing geometry revision")?,
        inputs:product.from.clone(),outputs:vec![product],boundary:Boundary::Internal,
    };
    Ok(json!(change))
}

pub(super) fn inventory(
    w:&mut World,p:NodeIdx,s:Site,stock:NodeIdx,location:NodeIdx,grams:NodeIdx,scale:NodeIdx,
) {
    note(w,p,"Enter the storage location ID above. Each location needs an owner and a maximum load.");
    let store=input(w,p,"Storage name","Store");
    let east=input(w,p,"East coordinate in mm","0");
    let north=input(w,p,"North coordinate in mm","0");
    let capacity=input(w,p,"Capacity in grams","1000000");
    let owner=input(w,p,"Custodian ID","1");
    s.button(w,p,"Save location in draft",move|w|{
        let mut opening=parse(w,stock)?;
        let places=opening.pointer_mut("/inventory/locations").and_then(Value::as_object_mut)
            .ok_or("Supply an opening inventory")?;
        places.insert(number(w,location)?.to_string(),json!({
            "name":filled(w,store)?,"east_north_mm":[field::<i64>(w,east)?,field::<i64>(w,north)?],
            "capacity_g":number(w,capacity)?,"custodian":number(w,owner)?,
        }));
        copy_editor(w,stock,&opening)
    });
    let key=input(w,p,"New material ID","1");
    let name=input(w,p,"Material name","");
    let low=input(w,p,"Minimum density in kg/m³","450");
    let high=input(w,p,"Maximum density in kg/m³","550");
    let error=input(w,p,"Allowed material error in grams","0");
    let kind=input(w,p,"Component name","DryWood");
    s.button(w,p,"Define material from measurement",move |w|{
        let mut opening=parse(w,stock)?;
        let id=number(w,key)?;
        let material:project::Material=serde_json::from_value(json!({
            "name":filled(w,name)?,"density_kg_m3":[field::<f64>(w,low)?,field::<f64>(w,high)?],
            "evidence":evidence(w,scale)?,"tolerance_g":number(w,error)?
        })).map_err(|e|e.to_string())?;
        material.mass_bounds_g(1.)?;
        let index=opening.pointer_mut("/inventory/materials").and_then(Value::as_object_mut)
            .ok_or("Supply an opening inventory")?;
        if id==0 || index.contains_key(&id.to_string()) {return Err("Choose a new positive material ID".into());}
        index.insert(id.to_string(),json!(material));
        copy_editor(w,stock,&opening)?;
        w.set_field_text(kind,&format!("component/{id}"));
        Ok(())
    });
    let load=input(w,p,"Measured grams, 0 to remove","1000");
    let row=look::wrap_row(w,p);
    for component in ["DryWood","Water","Mineral","Topsoil","Stone","Metal","Glass","Rubber"]{
        look::button(w,row,component,move|w|w.set_field_text(kind,component));
    }
    for (title,replace) in [("Set sole component",true),("Update one component",false)]{
        s.button(w,p,title,move|w|{
            let mut masses=if replace{json!({})}else{parse(w,grams)?};
            let name=filled(w,kind)?;
            Component::try_from(name.clone())?;
            let data=masses.as_object_mut().ok_or("Choose component masses in grams")?;
            let value=number(w,load)?;
            if value>0{data.insert(name,json!(value));}else{data.remove(&name);}
            copy_editor(w,grams,&masses)
        });
    }
}

pub(super) fn estimator(w:&mut World,p:NodeIdx,s:Site,estimator:NodeIdx){
    note(w,p,"Use a stateless model with eight inputs in this order. Pass the three extents in metres, uncertainty in metres, visible count, metric flag, fitted slice count and support flag. Supply one label per output score.");
    let labels=input(w,p,"Class names, separated by commas","tree, support, unknown");
    let margin=input(w,p,"Required difference in probabilities","0.15");
    let row=look::wrap_row(w,p);
    s.e.command(w,row,"Read selected model",move |w|Ok(json!({"do":"model","task":{"export":filled(w,s.e.model)?}})));
    s.button(w,row,"Use this estimator",move|w|{
        let r=w.peek(s.e.reply).ok_or("Read a saved artifact first")?;
        let model=r.get("model").or_else(||r.pointer("/result/Policy/model"))
            .filter(|m|m.is_object()).ok_or("Read a saved model or import one first")?;
        let names=filled(w,labels)?.split(',').map(|s|s.trim().to_owned()).collect::<Vec<_>>();
        let m=field::<f64>(w,margin)?;
        if !(0.0..=1.).contains(&m) || names.len()<2 || names.iter().any(|s|s.is_empty()){
            return Err("Choose at least two names and a margin between zero and one".into());
        }
        copy_editor(w,estimator,&json!({"version":1,"model":model,"labels":names,"minimum_margin":m}))
    });
    look::button(w,row,"Use measured geometry only",move|w|put(w,estimator,&Value::Null));
}

pub(super) fn drawing(w:&mut World,p:NodeIdx,s:Site,brief:NodeIdx) {
    let name=input(w,p,"Assembly name","Assembly");
    let x=input(w,p,"Footprint width in cells","1");
    let y=input(w,p,"Footprint depth in cells","1");
    let site=input(w,p,"Optional east and north cell indices","");
    let rotate=w.signal(0usize);
    lince_controls::select(w,p,"Orientation",["Allow rotation","Keep drawing orientation"].into_iter().map(Arc::from).collect(),rotate);
    let holder=input(w,p,"Custodian ID","1");
    let dest=input(w,p,"Products location ID","1");
    let scrap=input(w,p,"Residue location ID","1");
    let clock=input(w,p,"Posting time in seconds","1");
    let tx=input(w,p,"First transaction ID","1");
    let kerf=input(w,p,"Saw width in mm","3");
    let trim=input(w,p,"End trim in mm","5");
    s.button(w,p,"Apply drawing settings",move|w|{
        let mut plan:project::Brief=serde_json::from_value(parse(w,brief)?).map_err(|e|e.to_string())?;
        plan.name=filled(w,name)?;
        plan.footprint=[field(w,x)?,field(w,y)?];
        plan.rotate=w.peek(rotate)==Some(0);
        plan.holder=number(w,holder)?;
        plan.destination=number(w,dest)?;
        plan.residue=number(w,scrap)?;
        plan.at_s=number(w,clock)?;
        plan.transaction=number(w,tx)?;
        plan.kerf_mm=field(w,kerf)?;
        plan.trim_mm=field(w,trim)?;
        plan.select=None;
        let cells=list::<usize>(w,site)?;
        if !cells.len().is_multiple_of(2) {return Err("Enter one east and north pair per proposed site".into());}
        plan.candidate_sites=cells.chunks_exact(2).map(|pair|[pair[0],pair[1]]).collect();
        copy_editor(w,brief,&json!(plan))
    });
    let id=input(w,p,"Member ID","101");
    let part=input(w,p,"Member name","Member");
    let origin=input(w,p,"Corner in mm, east north height","0 0 0");
    let size=input(w,p,"Dimensions in mm, east north height","500 50 50");
    let axis=input(w,p,"Length axis (0, 1 or 2)","0");
    let grade=input(w,p,"Required grade","1");
    let component=input(w,p,"Required component","DryWood");
    let after=input(w,p,"Earlier member IDs separated by spaces","");
    let row=look::wrap_row(w,p);
    for (caption,remove) in [("Set member",false),("Remove member",true)]{
        s.button(w,row,caption,move|w|{
            let mut plan:project::Brief=serde_json::from_value(parse(w,brief)?).map_err(|e|e.to_string())?;
            let id=number(w,id)?;
            plan.elements.retain(|m|m.id!=id);
            if !remove {
                plan.elements.push(project::Element{
                    id,name:filled(w,part)?,offset_mm:triple(w,origin)?,size_mm:triple(w,size)?,
                    axis:field(w,axis)?,grade:field(w,grade)?,component:Component::try_from(filled(w,component)?)?,
                    after:list(w,after)?.into_iter().collect(),
                });
            }
            plan.select=None;
            copy_editor(w,brief,&json!(plan))
        });
    }
    let lat=input(w,p,"Garden latitude","-23.5");
    let lon=input(w,p,"Garden longitude","-46.6");
    let day=input(w,p,"Julian day","2460390.5");
    let sun=input(w,p,"Minimum direct sun in hours","3");
    let row=look::wrap_row(w,p);
    for (title,add) in [("Require garden sunlight",true),("Clear sunlight requirement",false)] {
        s.button(w,row,title,move|w|{
            let mut plan:project::Brief=serde_json::from_value(parse(w,brief)?).map_err(|e|e.to_string())?;
            plan.bed=if add{
                Some(project::Bed{min_hours:field(w,sun)?,latitude:field(w,lat)?,
                    longitude:field(w,lon)?,day_jd:field(w,day)?,samples:96})
            }else{None};
            plan.select=None;
            copy_editor(w,brief,&json!(plan))
        });
    }
}
