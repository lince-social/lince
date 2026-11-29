//! Editors retain the id and original definition they opened. An edit from a replaced draft
//! cannot retarget a different assumption or check.
use super::{Castle,sections::{number,optional,entry}};
use lince_content::{reactive::RtExt,rows::NodeIdx,world::World};
use lince_controls::look;
use serde_json::{Value,json};
use std::rc::Rc;

pub(super) fn text(v:&Value)->String {v.as_str().map(str::to_owned).unwrap_or_else(||if v.is_null(){String::new()}else{v.to_string()})}
pub(super) fn replace(s:&mut Value,list:&str,from:&Value,revised:Value)->Result<(),String>{
    let target=entry(s,list)?.iter_mut().find(|v| **v==*from).ok_or("This entry changed. Open its editor again.")?;
    *target=revised;Ok(())
}
pub(super) fn disclosure(w:&mut World,root:NodeIdx,name:&str,build:impl Fn(&mut World,NodeIdx)+'static) {
    let active=w.signal(false);
    Castle::button(w,root,name,move |w| {let open=w.get(active);w.set(active,!open);});
    let host=look::column(w,root,3.);
    look::keyed(w,host,move|w|w.get(active).then_some(()).into_iter().collect(),move|w,parent,_|{
        let col=look::column(w,parent,3.); build(w,col);col
    });
}
impl Castle {
    pub(super) fn edit_check(self:&Rc<Self>,w:&mut World,root:NodeIdx,check:&Value) {
        let c=self.clone(); let check=check.clone();
        disclosure(w,root,"Edit check",move|w,parent|{
            let options=&check["options"];let eval=&options["evaluation"];
            let interval=["at_ms","every","millis"].iter().find_map(|key|eval.get(*key)).map(text).unwrap_or_default();
            let values=[text(&options["name"]),eval["kind"].as_str().unwrap_or("default").into(),interval,
                text(&options["window"]["from_ms"]),text(&options["window"]["until_ms"]),options["quantity"].as_str().unwrap_or("stored").into()];
            let fields=["Name","Evaluation (default, end, at, every-change, every-events, every-duration)","Evaluation time or interval","Starts (optional)","Ends (optional)","Quantity basis (stored, available)"]
                .into_iter().zip(values).map(|(label,s)|c.field(w,parent,label,&s,4096)).collect::<Vec<_>>();
            let pred=&check["predicate"];
            let quantity=(pred["kind"]=="quantity").then(|| {
                let inputs=[text(&pred["cell"]),text(&pred["record"]),text(&pred["comparison"]),(c.types.amount_text)(&pred["expected"]["value"]).unwrap_or_default(),text(&pred["expected"]["unit"])];
                ["Cell","Record","Comparison (less, at_most, equal, at_least, greater)","Expected amount","Unit (optional)"].into_iter().zip(inputs)
                    .map(|(label,v)|c.field(w,parent,label,&v,4096)).collect::<Vec<_>>()
            });
            let advanced=quantity.is_none().then(||Self::multiline(w,parent,"Predicate",&serde_json::to_string_pretty(pred).unwrap_or_default(),96.,65536));
            let original=check.clone();let c=c.clone();
            Castle::button(w,parent,"Apply check changes",move|w|{
                let field=|i:usize|look::field_text(w,fields[i]); let (name,when,interval,from,until,basis)=(field(0),field(1),field(2),field(3),field(4),field(5));
                let advanced=advanced.map(|node|look::field_text(w,node));
                let fields=quantity.as_ref().map(|inputs|inputs.iter().map(|&n|look::field_text(w,n)).collect::<Vec<_>>());
                c.edit(w,|scenario|{
                    let mut updated=original.clone();let mut eval=json!({"kind":when});
                    match when.as_str(){"at"=>eval["at_ms"]=json!((c.types.instant)(&interval)?),"every-events"=>eval["every"]=json!(number(&interval)?),"every-duration"=>eval["millis"]=json!(number(&interval)?),_=>{}}
                    updated["options"]=json!({"name":name,"enabled":original["options"]["enabled"].as_bool().unwrap_or(true),"quantity":basis,"evaluation":eval,
                        "window":{"from_ms":optional(&from,c.types.instant)?,"until_ms":optional(&until,c.types.instant)?}});
                    updated["predicate"]=if let Some(values)=fields {
                        json!({"kind":"quantity","cell":values[0],"record":values[1],"comparison":values[2],
                            "expected":{"value":(c.types.decimal)(&values[3])?,"unit":(!values[4].is_empty()).then_some(&values[4])}})
                    } else {serde_json::from_str(advanced.as_deref().ok_or("Missing predicate")?).map_err(|e|e.to_string())?};
                    replace(scenario,"checks",&original,updated)
                });
            });
        });
    }
    pub(super) fn edit_transfer(self:&Rc<Self>,w:&mut World,root:NodeIdx,s:&Value,input:&Value) {
        let c=self.clone();let original=input.clone();
        let start=s["start_ms"].as_i64().unwrap_or_default();
        disclosure(w,root,"Edit assumption",move|w,parent|{
            let event=&original["event"];let loan=event["kind"]=="assume-loan";let key=if loan{"timing"}else{"assumption"};
            let a=&event[key];let hours=(original["at_ms"].as_i64().unwrap_or(start).saturating_sub(start) as f64/3_600_000.).to_string();
            let cell=c.field(w,parent,"Cell",&text(&original["cell"]),256);
            let time=c.field(w,parent,"Hours after start",&hours,32);
            let person=c.field(w,parent,"Person",&text(&a["person"]),256);
            let inputs:Vec<_>=if loan {
                vec![("Loan due",text(&a["until"])),("Returned quantity",(c.types.amount_text)(&a["returned"]).unwrap_or_default())]
            } else {vec![("Title",text(&a["title"])),("Local Record",text(&a["record"])),("Quantity",(c.types.amount_text)(&a["quantity"]).unwrap_or_default()),
                ("Unit",text(&a["unit"])),("Direction (incoming or outgoing)",text(&a["direction"]))]}
                .into_iter().map(|(name,v)|c.field(w,parent,name,&v,4096)).collect();
            let original=original.clone();let c=c.clone();
            Castle::button(w,parent,"Apply assumption changes",move|w|{
                let (owner,cell,hours)=(look::field_text(w,person),look::field_text(w,cell),look::field_text(w,time));
                let values=inputs.iter().map(|&i|look::field_text(w,i)).collect::<Vec<_>>();
                c.edit(w,|s|{
                    let hours=hours.trim().parse::<f64>().map_err(|_|"Enter hours after the start")?;
                    if !(0.0..=24.*365000.).contains(&hours){return Err("Choose a valid assumption time".into());}
                    let mut update=original.clone();update["cell"]=json!(cell);
                    update["at_ms"]=json!(start.checked_add((hours*3_600_000.).round() as i64).ok_or("Assumption time overflow")?);
                    let a=&mut update["event"][key];a["person"]=json!(owner);
                    if loan {a["until"]=json!((!values[0].trim().is_empty()).then_some(values[0].trim()));a["returned"]=json!(optional(&values[1],c.types.decimal)?);}
                    else {
                        a["title"]=json!(values[0]);a["record"]=json!(values[1]);a["quantity"]=(c.types.decimal)(&values[2])?;
                        a["unit"]=json!((!values[3].trim().is_empty()).then_some(values[3].trim()));a["direction"]=json!(values[4]);
                    }
                    replace(s,"inputs",&original,update)
                });
            });
        });
    }
}
