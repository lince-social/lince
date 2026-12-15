//! Change design choices independently of registered measurements. A fresh
//! private preview must still reconcile the registration and every grade.
use super::*;
use lince_laboratory::geist::{digest,site::{self,Mode,Tree}};

fn read(w:&World,data:NodeIdx)->Result<Study,String>{
    serde_json::from_value(parse(w,data)?).map_err(|_|"Load a timber study first".into())
}

fn decimal<T:std::str::FromStr>(w:&World,f:NodeIdx)->Result<T,String>{
    look::field_text(w,f).trim().parse().map_err(|_|"Enter a number in each selected unit".into())
}

fn survey(owner:String,study:&Study)->Result<project::Request,String>{
    let template=project::World::surveyed(owner.clone(),study)?;
    let terrain=template.terrain.ok_or("Missing terrain")?;
    let report=digest(&serde_json::to_vec(&terrain).map_err(|err|err.to_string())?);
    let source=project::Source::Views{
        registration:study.registration.clone(),
        views:site::synthetic_views(),
    };
    if source.fingerprint()?!=study.capture.digest{return Err("Select the synthetic capture first".into());}
    let world=project::World::empty(owner,&study.registration.frame,study.grant);
    Ok(project::Request::new(world,vec![
        project::Operation::SurveyTerrain(Box::new(project::SiteSurvey{
            frame:study.registration.frame.clone(), terrain,
            elevations:project::Elevations::Raster{report,sigma_m:0.005},
        })),
        project::Operation::Observe(Box::new(project::Observation{
            pin:study.capture.clone(), now_ns:study.now_ns, max_age_ns:study.max_age_ns,
            match_radius_m:0.1, source,
        })),
    ]))
}

pub(super) fn controls(w:&mut World,p:NodeIdx,s:Site,data:NodeIdx) {
    s.button(w,p,"Preview registered sample survey",move |w|{
        let seed=Study::default();
        let request=survey(filled(w,s.branch)?,&seed)?;
        copy_editor(w,data,&json!(seed))?;
        w.set_field_text(s.camera,&seed.capture.camera);
        s.trial(w,json!(request))
    });
    note(w,p,"The sample uses synthetic calibrated views, a terrain raster and a separate grade survey. Review the observed subjects, then read the registered survey and load its trees. A real survey needs its own registration, dates, grades and evidence.");
    accordion(w,p,"geist-study-brief","Edit the timber brief",move |w,p|brief(w,p,s,data));
    accordion(w,p,"geist-study-areas","Candidate sites and access",move |w,p|areas(w,p,s,data));
    accordion(w,p,"geist-study-trees","Retain, withdraw or grade trees",move |w,p|trees(w,p,s,data));
}

fn brief(w:&mut World,p:NodeIdx,s:Site,data:NodeIdx){
    let flow=w.signal(0usize);
    lince_controls::select(w,p,"Construction mode",["Direct","Sequential","Supernatural"]
        .into_iter().map(Arc::from).collect(),flow);
    note(w,p,"Sequential construction accounts for trips and carrying limits. Supernatural mode removes trips while preserving processing time, material balances and support checks. Review the plan assumptions before choosing.");
    let settings=site::Brief::default();
    macro_rules! fields {
        ($($field:ident => $caption:literal),+ $(,)?) => {{
            $(let $field=input(w,p,$caption,&settings.$field.to_string());)+
            let connectors=w.signal(0usize);
            lince_controls::select(w,p,"Imported connectors",["Allow","Forbid"]
                .into_iter().map(Arc::from).collect(),connectors);
            let row=look::wrap_row(w,p);
            s.button(w,row,"Read current brief",move|w|{
                let current=read(w,data)?;
                w.set(flow,match current.mode {Mode::Direct=>0,Mode::Sequential=>1,Mode::Supernatural=>2});
                w.set(connectors,usize::from(!current.brief.permit_connectors));
                $(w.set_field_text($field,&current.brief.$field.to_string());)+
                Ok(())
            });
            s.button(w,row,"Apply brief",move|w|{
                let mut current=read(w,data)?;
                current.mode=match w.peek(flow){Some(1)=>Mode::Sequential,Some(2)=>Mode::Supernatural,_=>Mode::Direct};
                $(current.brief.$field=decimal(w,$field)?;)+
                current.brief.permit_connectors=w.peek(connectors)==Some(0);
                project::World::surveyed(filled(w,s.branch)?,&current)?;
                copy_editor(w,data,&json!(current))
            });
        }}
    }
    fields!(
        ridge_mm=>"Ridge length in mm",
        required_grade=>"Minimum timber grade",
        trim_mm=>"End trim in mm",
        kerf_mm=>"Saw width in mm",
        retained_trees=>"Minimum trees left standing",
        carry_g=>"Carrying capacity in grams",
        max_cost_minor=>"Cost ceiling in minor currency units",
        min_hours=>"Minimum sunlight in hours",
        stockpile_m3=>"Loose stockpile capacity in cubic metres",
        max_ponding_m=>"Maximum ponding in metres",
        max_extra_drain_cells=>"Limit on additional drainage cells",
        max_settlement_mm=>"Settlement limit in mm",
        roof_n_per_m=>"Distributed roof load in N/m",
        max_deflection_mm=>"Ridge deflection limit in mm",
        max_position_error_m=>"Registration error limit in metres",
        max_nodes=>"Maximum search nodes",
    );
}

fn areas(w:&mut World,p:NodeIdx,s:Site,data:NodeIdx) {
    let x=input(w,p,"East grid index","2");
    let y=input(w,p,"North grid index","3");
    let row=look::wrap_row(w,p);
    for (caption,mode) in [
        ("Offer site",0),("Remove site",1),("Set yard",2),("Set stockpile",3),
        ("Protect cell",4),("Release cell",5),("Mark drainage",6),("Remove drainage",7),
    ] {
        s.button(w,row,caption,move|w|{
            let mut study=read(w,data)?;
            let cell=[decimal(w,x)?,decimal(w,y)?];
            if cell.iter().zip(study.size).any(|(i,n)|*i>=n) {return Err("Choose a cell on the survey grid".into());}
            match mode {
                0=>if !study.sites.contains(&cell){study.sites.push(cell)},
                1=>study.sites.retain(|item| *item!=cell),
                2=>study.yard=cell,
                3=>study.pile=cell,
                4=>{study.obstacles.insert(cell);}
                5=>{study.obstacles.remove(&cell);}
                6=>{study.drainage.insert(cell);}
                _=>{study.drainage.remove(&cell);}
            }
            project::World::surveyed(filled(w,s.branch)?,&study)?;
            copy_editor(w,data,&json!(study))
        });
    }
    note(w,p,"A change to site protection or drainage requires a new terrain review. Use Survey and plan for a private alternative.");
}

fn tree(w:&World,field:NodeIdx,study:&mut Study,edit:impl FnOnce(&mut Tree)->Result<(),String>)->Result<(),String>{
    let id=number(w,field)?;
    let t=study.trees.iter_mut().find(|t|t.id==id).ok_or("No such local timber number")?;
    let before=json!(t);
    edit(t)?;
    if before!=json!(t){t.revision=t.revision.checked_add(1).ok_or("Tree revision exhausted")?;}
    Ok(())
}

fn trees(w:&mut World,p:NodeIdx,s:Site,data:NodeIdx){
    note(w,p,"Use the local timber number. A grade requires a visible tree and independent inspection. Withdrawing a tree removes it from this proposed study only.");
    let selected=input(w,p,"Timber number","4");
    let grade=input(w,p,"Inspected grade, 0 for unknown","2");
    let start=input(w,p,"Defect starts at mm","0");
    let end=input(w,p,"Defect ends at mm","100");
    let row=look::wrap_row(w,p);
    for (caption,kind) in [
        ("Inspect",0),("Protect",1),("Release protection",2),("Withdraw",3),
        ("Restore",4),("Set grade",5),("Add measured defect",6),("Remove last defect",7),
    ]{
        s.button(w,row,caption,move|w|{
            let mut study=read(w,data)?;
            let mut message=String::new();
            tree(w,selected,&mut study,|t|{
                match kind {
                    1=>t.protected=true,
                    2=>t.protected=false,
                    3=>t.present=false,
                    4=>t.present=true,
                    5=>{
                        let g=decimal(w,grade)?;
                        if g!=0 && (!t.present || t.length_mm.is_none() || t.primitives.is_empty()){
                            return Err("Choose a visible tree with measured length".into());
                        }
                        t.grade=g;
                    }
                    6=>{
                        let interval=[number(w,start)?,number(w,end)?];
                        if interval[0]>=interval[1] || t.length_mm.is_none_or(|l|interval[1]>l) {
                            return Err("Measure a positive interval within the visible trunk".into());
                        }
                        t.defects_mm.push(interval);
                    }
                    7=>{t.defects_mm.pop().ok_or("No defect to remove")?;}
                    _=>{}
                }
                let length=t.length_mm.map_or_else(||"unknown length".to_owned(),|v|format!("{v} mm"));
                let status=if !t.present {"withdrawn"}else if t.protected {"protected"}else{"standing"};
                message=format!("T{:02} · {status} · {length} · grade {} · {} defects · base {:.2} m east, {:.2} m north",
                    t.id,t.grade,t.defects_mm.len(),t.base_m[0],t.base_m[1]);
                Ok(())
            })?;
            if kind!=0{copy_editor(w,data,&json!(study))?;}
            s.e.say(w,message);
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn synthetic_button_builds_an_observation_before_a_plan() {
        let mut study=Study::default();
        let request=survey("woodlot".into(),&study).unwrap();
        assert_eq!(request.steps.len(),2);
        assert!(matches!(&request.steps[1].operation,project::Operation::Observe(_)));
        study.capture.digest=[0;32];
        assert!(survey("woodlot".into(),&study).is_err());
    }
}
