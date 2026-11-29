use super::{Castle, Operation as Op};
use lince_content::{reactive::RtExt, rows::{NodeIdx, NodeKind}, style::{LayoutStyle, Sizing, Visual}, world::World};
use lince_controls::look;
use serde_json::{Value, json};
use std::rc::Rc;

pub(super) fn number(text:&str)->Result<u64,String>{text.trim().parse().map_err(|_|"Enter a whole nonnegative number".into())}
pub(super) fn optional<T>(text:&str, f:impl FnOnce(&str)->Result<T,String>)->Result<Option<T>,String>{
    if text.trim().is_empty(){Ok(None)}else{f(text).map(Some)}
}
pub(super) fn entry<'a>(v:&'a mut Value,key:&str)->Result<&'a mut Vec<Value>,String>{
    v[key].as_array_mut().ok_or_else(||format!("Scenario has no {key} list"))
}
impl Castle {
    /// One of the setup's sections, in its own place, always shown and kept current with the
    /// draft: 1 checks, 2 Record changes, 3 limits, 4 transfer assumptions, 5 sharing.
    pub(super) fn section(self:&Rc<Self>,w:&mut World,parent:NodeIdx,which:u8){
        let gap=if which==2{6.}else{4.};
        let place=w.node(parent,NodeKind::Box,LayoutStyle::column().w(Sizing::Fill(1.)).gap(gap),Visual::NONE);
        // What the section shows, so that typing elsewhere in the setup does not rebuild it.
        let c=self.clone();let shown=w.memo(move|w|{
            let version=w.get(c.version);
            let s=serde_json::from_str::<Value>(&c.draft.borrow().scenario).ok();
            let assumptions=c.draft.borrow().assumptions.clone();
            s.map(|s|match which {
                1=>json!([s["checks"],s["checking"]]),3=>json!(s["limits"]),
                4=>json!([s["inputs"],s["start_ms"],assumptions]),5=>json!([version,s]),_=>s,
            })
        });
        let c=self.clone();w.effect(move|w|{
            let parsed=w.read(shown);
            w.untrack(|w|{
                let draft=c.draft.borrow().scenario.clone();
                let (Some(_),Ok(s))=(parsed,serde_json::from_str::<Value>(&draft))else{
                    if which==1{look::label(w,place,crate::parts::CAPTION,look::INK,"Correct the scenario before editing checks.");}
                    return;
                };
                match which {
                    1=>c.checks(w,place,&s),2=>c.records(w,place,&s),3=>c.limits_form(w,place,&s),
                    4=>c.transfers(w,place,&s),5=>c.sharing(w,place,&s),_=>()
                }
            });
        });
    }
    fn limits_form(self:&Rc<Self>,w:&mut World,parent:NodeIdx,s:&Value){
        let fields=[("Rule evaluations","rule_evaluations"),("Real running milliseconds (optional)","wall_time_ms"),
            ("Steps","steps"),("Evidence bytes","evidence_bytes"),("Pending messages","pending_messages")]
            .map(|(label,key)|self.field(w,parent,label,&s["limits"][key].as_u64().map(|v|v.to_string()).unwrap_or_default(),32));
        let c=self.clone();Castle::button(w,parent,"Apply limits",move|w|{
            let [evaluations,wall,steps,bytes,messages]=fields.map(|f|look::field_text(w,f));
            c.edit(w,|s|{s["limits"]=json!({"rule_evaluations":number(&evaluations)?,"wall_time_ms":optional(&wall,number)?,
                "steps":number(&steps)?,"evidence_bytes":number(&bytes)?,"pending_messages":number(&messages)?});Ok(())});
        });
    }
    fn checks(self:&Rc<Self>,w:&mut World,parent:NodeIdx,s:&Value){
        look::label(w,parent,16.,look::INK,"Checks · optional and private");
        let ctl=Castle::row(w,parent);
        let c=self.clone();let stop=s["checking"]["on_failure"]!="continue";
        Castle::button(w,ctl,if stop{"On failure: Stop"}else{"On failure: Continue"},move|w|c.edit(w,|s|{
            s["checking"]["on_failure"]=json!(if stop{"continue"}else{"stop"});Ok(())
        }));
        for (name,kind) in [("Fact integrity","fact-chain"),("No duplicates","once-per-occurrence"),
            ("No unexpected refusals","no-unexpected-refusals"),("No feedback cycles","no-rule-cycles")] {
            let c=self.clone();Castle::button(w,ctl,name,move|w|{
                c.edit(w,|s|{entry(s,"checks")?.push(json!({"id":(c.types.uid)("check"),"predicate":{"kind":kind}}));Ok(())});
            });
        }
        for check in s["checks"].as_array().into_iter().flatten() {
            let row=Castle::row(w,parent);
            let id=check["id"].as_str().unwrap_or("").to_string();
            let enabled=check["options"]["enabled"].as_bool().unwrap_or(true);
            let name=check["options"]["name"].as_str().filter(|s|!s.is_empty()).unwrap_or(&id);
            let c=self.clone();let key=id.clone();
            // As the old rows: Enabled / Disabled, the check's name, Remove.
            Castle::button(w,row,if enabled{"Enabled"}else{"Disabled"},move|w|c.edit(w,|s|{
                let ch=entry(s,"checks")?.iter_mut().find(|v|v["id"]==key).ok_or("Check no longer exists")?;
                ch["options"]["enabled"]=json!(!enabled);Ok(())
            }));
            look::label(w,row,look::BODY,look::INK,name);
            let c=self.clone();Castle::button(w,row,"Remove",move|w|c.edit(w,|s|{entry(s,"checks")?.retain(|v|v["id"]!=id);Ok(())}));
            self.edit_check(w,parent,check);
        }
        let cell=self.draft.borrow().selected_cell.clone();
        let fields=[("Check name",""),("Cell",&cell),("Record",""),("Comparison (less, at_most, equal, at_least, greater)","at_least"),("Amount","0"),("Unit UID",""),
            ("Quantity basis (stored, available)","stored"),("Evaluation (default, end, at, every-change, every-events, every-duration)","default"),
            ("Time or evaluation interval",""),("Window from (UTC)",""),("Window until (UTC)","")].map(|(n,v)|self.field(w,parent,n,v,4096));
        let c=self.clone();Castle::button(w,parent,"Add quantity check",move|w|{
            let [name,cell,record,comparison,amount,unit,basis,when,interval,from,until]=fields.map(|f|look::field_text(w,f));
            c.edit(w,|s|{
                let mut evaluation=json!({"kind":when});
                match when.as_str() {"at"=>evaluation["at_ms"]=json!((c.types.instant)(&interval)?),"every-events"=>evaluation["every"]=json!(number(&interval)?),
                    "every-duration"=>evaluation["millis"]=json!(number(&interval)?),_=>()}
                entry(s,"checks")?.push(json!({"id":(c.types.uid)("check"),"options":{"name":name,"enabled":true,"quantity":basis,"evaluation":evaluation,
                    "window":{"from_ms":optional(&from,c.types.instant)?,"until_ms":optional(&until,c.types.instant)?}},
                    "predicate":{"kind":"quantity","comparison":comparison,"record":record,"cell":cell,
                    "expected":{"value":(c.types.decimal)(&amount)?,"unit":(!unit.is_empty()).then_some(unit)}}}));Ok(())
            });
        });
        self.buttons(w,parent,&[("Save check set",Op::SaveChecks),("Load check set",Op::LoadChecks),("List saved sets",Op::ListChecks),("Search with these checks",Op::SearchSelected)]);
    }
    fn transfers(self:&Rc<Self>,w:&mut World,parent:NodeIdx,s:&Value){
        let pending=self.draft.borrow().assumptions.first().cloned().unwrap_or_default();
        for input in s["inputs"].as_array().into_iter().flatten().filter(|i|matches!(i["event"]["kind"].as_str(),Some("assume-transfer"|"assume-loan"))) {
            self.edit_transfer(w,parent,s,input);
            let id=input["id"].clone();let c=self.clone();
            look::label(w,parent,crate::parts::CAPTION,look::INK,&format!("{} · {}",input["cell"],input["event"]));
            Castle::button(w,parent,"Remove assumption",move|w|c.edit(w,|s|{entry(s,"inputs")?.retain(|v|v["id"]!=id);Ok(())}));
        }
        let get=|key:&str,default:&'static str|pending[key].as_str().unwrap_or(default);
        let fields=[("Assumption title",get("title","Transfer assumption")),("Person",get("person","")),("Local Record",get("record","")),
            ("Quantity",get("amount","1")),("Unit",get("unit","")),("Hours after start",get("hours","24")),
            ("Direction",if pending["incoming"]==true{"incoming"}else{"outgoing"}),("Loan due (UTC)",""),("Loan returned quantity","")].map(|(n,v)|self.field(w,parent,n,v,4096));
        let c=self.clone();Castle::button(w,parent,"Add assumption",move|w|{
            let [title,person,record,amount,unit,hours,direction,due,returned]=fields.map(|f|look::field_text(w,f));
            let cell=c.draft.borrow().selected_cell.clone();
            let accepted=c.apply(w,|s|{
                let h=hours.parse::<f64>().map_err(|_|"Enter hours from the start")?;
                if !(0.0..=24.0*365000.0).contains(&h){return Err("Choose hours within the simulation".into())}
                let at=s["start_ms"].as_i64().and_then(|v|v.checked_add((h*3_600_000.).round() as i64)).ok_or("Invalid start")?;
                let key=(c.types.uid)("assume");let event=if pending["loan"].is_object(){
                    let mut loan=pending["loan"].clone();loan["until"]=json!((!due.is_empty()).then_some(due));
                    loan["returned"]=json!(optional(&returned,c.types.decimal)?);json!({"kind":"assume-loan","timing":loan})
                }else{json!({"kind":"assume-transfer","assumption":{"key":key,"title":title,"person":person,"record":record,
                    "quantity":(c.types.decimal)(&amount)?,"unit":(!unit.is_empty()).then_some(unit),"direction":direction,"source":pending["source"]}})};
                entry(s,"inputs")?.push(json!({"id":key,"cell":cell,"at_ms":at,"event":event}));
                Ok(())
            });
            if accepted && c.draft.borrow().assumptions.first()==Some(&pending) {
                c.draft.borrow_mut().assumptions.remove(0);
                c.changed(w);
            }

        });
    }
    fn sharing(self:&Rc<Self>,w:&mut World,parent:NodeIdx,draft:&Value){
        let answer=self.frozen.borrow().clone().unwrap_or_default();
        let completed=answer.completed_scenario.as_ref().and_then(|v|serde_json::from_str::<Value>(v).ok());
        let s=completed.as_ref().unwrap_or(draft).clone();
        let selected=w.signal(Vec::<usize>::new());let coverage=w.signal(Vec::<usize>::new());
        let preview=w.signal(Option::<(String,String)>::None);
        let discussion=w.signal(Option::<(String,u64)>::None);
        let mut sources=Vec::new();
        for input in s["inputs"].as_array().into_iter().flatten() {
            let reference=&input["event"]["assumption"]["source"];
            if let (Some(transfer),Some(revision))=(reference["transfer"].as_str(),reference["revision"].as_u64()) {
                let key=(transfer.to_owned(),revision);
                if sources.contains(&key){continue;}
                sources.push(key.clone());
                let label=format!("Discussion for {transfer} · revision {revision}");
                Castle::button(w,parent,&label,move|w|{w.set(discussion,Some(key.clone()));w.set(preview,None);});
            }
        }
        look::status(w,parent,"Selected discussion",move|w|w.get(discussion).map(|(id,r)|format!("{id} · revision {r}").into()).unwrap_or_else(||"Select a discussion or a public assumption".into()));
        for (items,values,label) in [(selected,s["inputs"].as_array().cloned().unwrap_or_default(),"Assumption"),(coverage,answer.coverage.clone(),"Check result")] {
            for (index,value) in values.into_iter().enumerate() {
                if label=="Assumption" && (value["event"]["kind"]!="assume-transfer" || !value["event"]["assumption"]["source"].is_object()){continue;}
                let name=format!("{label} {} · {}",index+1,value.pointer("/event/assumption/title").or_else(||value.get("check")).and_then(Value::as_str).unwrap_or(""));
                w.effect(move|w|{
                    let entries=w.get(items);let on=entries.contains(&index);
                    Castle::button(w,parent,&format!("{} {name}",if on{"✓"}else{"○"}),move|w|{
                        let mut indices=w.get(items);
                        if on{indices.retain(|&v|v!=index);}else{indices.push(index);}
                        w.set(items,indices);w.set(preview,None);
                    });
                });
            }
        }
        let c=self.clone();Castle::button(w,parent,"Preview shared information",move|w|{
            let build=||->Result<(String,String),String>{
                let mut assumptions=vec![];let mut binding=None;let mut revision_binding=w.peek(discussion).flatten();
                for i in w.peek(selected).unwrap_or_default(){
                    let input=&s["inputs"][i];let a=&input["event"]["assumption"];
                    let owner=(input["cell"].clone(),a["person"].clone());
                    if binding.as_ref().is_some_and(|b|b!=&owner){return Err("Select assumptions for one owner".into());}
                    binding=Some(owner);
                    let src=&a["source"];
                    let key=(src["transfer"].as_str().ok_or("Choose an assumption tied to a Transfer")?.to_owned(),src["revision"].as_u64().ok_or("Missing Transfer revision")?);
                    if revision_binding.as_ref().is_some_and(|choice|choice!=&key){return Err("Choose one Transfer revision for this discussion".into());}
                    revision_binding=Some(key);
                    let after=input["at_ms"].as_i64().zip(s["start_ms"].as_i64()).and_then(|(a,b)|a.checked_sub(b)).ok_or("Invalid assumption time")?;
                    assumptions.push(json!({"source":a["source"],"quantity":a["quantity"],"after_ms":after}));
                }
                let (transfer,revision)=revision_binding.ok_or("Choose a Transfer discussion")?;
                let indices=w.peek(coverage).unwrap_or_default();
                let result=if indices.is_empty(){Value::Null}else{
                    let mut result=answer.result.clone().ok_or("Inspect a saved run first")?;
                    let mut checks=vec![];for i in indices{let mut row=answer.coverage.get(i).ok_or("Check result changed")?.clone();
                        row["check"]=json!(format!("Selected check {}",checks.len()+1));checks.push(row);}
                    result["selected_coverage"]=json!(checks);result
                };
                let span=s["end_ms"].as_i64().zip(s["start_ms"].as_i64()).and_then(|(a,b)|a.checked_sub(b)).ok_or("Invalid duration")?;
                let share=json!({"kind":"transfer-simulation","id":(c.types.uid)("shared-simulation"),"transfer":transfer,"revision":revision,
                    "source_at_ms":s["start_ms"],"duration_ms":span,"assumptions":assumptions,"result":result});
                Ok((transfer,(c.types.share)(&share)?))
            };
            match build(){Ok(v)=>w.set(preview,Some(v)),Err(e)=>w.set(c.note,e.into())}
        });
        w.effect(move|w|if let Some((uid,body))=w.get(preview){
            look::paragraph(w,parent,crate::parts::CAPTION,look::INK,&body);
            Castle::button(w,parent,"Open Transfer discussion draft",move|w|{
                if let Some(open)=w.ext::<lince_tool_hosts::SimulationDiscussion>(){(open.0)(w,uid.clone(),body.clone());}
            });
        });
    }
}
