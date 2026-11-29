use super::{Castle, Command, PREFIX, Operation as Op, editing::{disclosure,text,replace}, sections::{entry,number}};
use lince_content::{reactive::RtExt,rows::NodeIdx,runs::RunState,world::World};
use lince_controls::look;
use serde_json::{Value,json};
use std::rc::Rc;

impl Castle {
    /// The old "Record changes" (`records_ui::render`): a button that opens and closes it (closed
    /// at first); open, the captioned "Record UID or slug", the two captures, then what was
    /// captured, or the note that says what capturing is for.
    pub(super) fn records(self:&Rc<Self>,w:&mut World,parent:NodeIdx,scenario:&Value) {
        let open=w.peek(self.records_open).unwrap_or(false);
        let c=self.clone();
        Castle::button(w,parent,if open{"Hide Record changes"}else{"Record changes"},move|w|w.set(c.records_open,!open));
        if !open {return;}
        let record=self.draft.borrow().record.clone();
        let line=Castle::row(w,parent);
        self.line_editor(w,line,"Record UID or slug",13.,460.,&record,65_536,|c,v|c.draft.borrow_mut().record=v);
        self.buttons(w,parent,&[("Capture Record from base",Op::Capture),("Capture fresh current base",Op::Recapture)]);
        let Some(records)=scenario["proposal"]["records"].as_array() else{
            look::label(w,parent,crate::parts::CAPTION,look::INK,"Capture a base to try edits without saving them to your live Records.");
            return
        };
        let selected=records.iter().filter_map(|r|Some((r["uid"].as_str()?.into(),r["revision"].as_i64()?))).collect();
        if let Ok(spec)=serde_json::to_string(&Command::Observe{records:selected}){
            let id=w.run(Some(self.item),None,&format!("{PREFIX}{spec}"));
            look::status(w,parent,"Original Record revisions",move|w|{
                let Some(s)=w.run_state(id) else{return "Comparing captured revisions…".into()};
                if let RunState::Failed(reason)=s{return reason.clone();}
                s.progress().and_then(|p|p.note.clone()).unwrap_or_else(||"Comparing captured revisions…".into())
            });
            w.on_cleanup(move|w|w.forget_run(id));
        }
        let horizon=self.field(w,parent,"End of simulation (UTC timestamp or milliseconds)",&text(&scenario["end_ms"]),64);
        let c=self.clone();Castle::button(w,parent,"Set horizon",move|w|{let time=look::field_text(w,horizon);c.edit(w,|s|{s["end_ms"]=json!((c.types.instant)(&time)?);Ok(())});});
        for rec in records {
            let record=rec.clone();let c=self.clone();let label=format!("Propose changes to {} · {}",text(&record["head"]),text(&record["uid"]));
            disclosure(w,parent,&label,move|w,col| {
                let value=record.clone();
                disclosure(w,col,"Captured original values",move|w,p|{
                    look::paragraph(w,p,crate::parts::CAPTION,look::INK,&serde_json::to_string_pretty(&value).unwrap_or_default());
                });
                for (label,field) in [("Title","head"),("Description","body"),("Quantity","quantity"),("Slug","slug"),("Schedule","work"),("Add relation","assertion")] {
                    let record=record.clone();let c=c.clone();
                    disclosure(w,col,label,move|w,p| {
                        let initial=match field {
                            "quantity"=>(c.types.amount_text)(&record[field]).unwrap_or_default(),
                            "work"=>serde_json::to_string_pretty(&record[field]).unwrap_or_default(),
                            "assertion"=>String::new(), _=>text(&record[field])
                        };
                        let value=(field!="work").then(||Self::multiline(w,p,if field=="assertion"{"Predicate UID"}else{label},&initial,64.,65536));
                        let work=record["work"].clone();
                        let schedule=(field=="work").then(||[("Starts","start"),("Due","due"),("Estimated minutes","estimate_min")].map(|(label,key)|c.field(w,p,label,&text(&work[key]),256)));
                        let additional=if field=="assertion"{Some(["Object (optional)","Relation quantity (optional)","Unit (optional)"].map(|name|c.field(w,p,name,"",4096)))}else{None};
                        let after=c.field(w,p,"Apply after milliseconds","0",24);
                        let record=record["uid"].clone();let c=c.clone();
                        Castle::button(w,p,"Add proposed change",move|w|{
                            let time=look::field_text(w,after);let value=value.map(|n|look::field_text(w,n)).unwrap_or_default();
                            let times=schedule.map(|f|f.map(|n|look::field_text(w,n)));
                            let extras=additional.map(|f|f.map(|n|look::field_text(w,n)));
                            c.edit(w,|s|{
                                let edit=match field {
                                    "head"=>json!({"kind":"text","head":value,"body":null}),
                                    "body"=>json!({"kind":"text","body":value,"head":null}),
                                    "work"=>{
                                        let [start,due,estimate]=times.ok_or("Missing schedule")?;
                                        let mut updated=work.clone();
                                        let object=updated.as_object_mut().ok_or("Invalid captured schedule")?;
                                        for (key,v) in [("start",start),("due",due)] {
                                            if v.trim().is_empty() {object.remove(key);} else {object.insert(key.into(),json!(v.trim()));}
                                        }
                                        if estimate.trim().is_empty() {object.remove("estimate_min");}else{
                                            let n=estimate.trim().parse::<f64>().ok().filter(|n|n.is_finite() && *n>=0.).ok_or("Enter finite nonnegative estimated minutes")?;
                                            object.insert("estimate_min".into(),json!(n));
                                        }
                                        json!({"kind":"work","value":updated})
                                    },
                                    "quantity"=>json!({"kind":"property","mutation":{"kind":"quantity","value":value}}),
                                    "slug"=>json!({"kind":"property","mutation":{"kind":"slug","value":(!value.is_empty()).then_some(value)}}),
                                    _=>{
                                        let extras=extras.ok_or("Missing relation fields")?.map(|t|(!t.trim().is_empty()).then_some(t));
                                        json!({"kind":"property","mutation":{"kind":"assertion","predicate":value,"object":extras[0],"quantity":extras[1],"unit":extras[2]}})
                                    }
                                };
                                entry(&mut s["proposal"],"changes")?.push(json!({"id":(c.types.uid)("change"),"record":record,"after_ms":number(&time)?,"edit":edit}));Ok(())
                            });
                        });
                    });
                }
            });
        }
        for original in scenario["proposal"]["changes"].as_array().into_iter().flatten() {
            let change=original.clone();let c=self.clone();
            let label=format!("Edit {} at {} ms",text(&change["record"]),text(&change["after_ms"]));
            disclosure(w,parent,&label,move|w,p|{
                let after=c.field(w,p,"Apply after milliseconds",&text(&change["after_ms"]),24);
                let edit=Self::multiline(w,p,"Proposed edit",&serde_json::to_string_pretty(&change["edit"]).unwrap_or_default(),92.,65536);
                let orig=change.clone();let c=c.clone();Castle::button(w,p,"Save proposed change",move|w|{
                    let time=look::field_text(w,after);let edit=look::field_text(w,edit);
                    c.edit(w,|s|{let mut updated=orig.clone();updated["after_ms"]=json!(number(&time)?);updated["edit"]=serde_json::from_str(&edit).map_err(|e|e.to_string())?;replace(&mut s["proposal"],"changes",&orig,updated)});
                });
            });
            for (action,dir) in [("Earlier",-1isize),("Later",1),("Remove change",0)] {
                let orig=original.clone();let c=self.clone();
                Castle::button(w,parent,action,move|w|c.edit(w,|s|{
                    let changes=entry(&mut s["proposal"],"changes")?;
                    let i=changes.iter().position(|v|*v==orig).ok_or("The proposal changed")?;
                    if dir==0 {changes.remove(i);}else if let Some(j)=i.checked_add_signed(dir).filter(|&j|j<changes.len()) {
                        let a=changes[i]["after_ms"].clone();changes[i]["after_ms"]=changes[j]["after_ms"].clone();changes[j]["after_ms"]=a;changes.swap(i,j);
                    }
                    Ok(())
                }));
            }
        }
    }
}
