//! Small controls write to the same editable forms as headless requests.
//! A separate explicit preview or job submission always follows a form edit.
use super::*;
use lince_laboratory::geist::control::{Channel, Schema, store::Snapshot, train::Config, trial};
mod forecasts;
mod teachers;
mod reports;
pub(super) use teachers::teachers;
pub(super) use forecasts::{ForecastForm,journal};
pub(super) use reports::reports;

fn note(w:&mut World,p:NodeIdx,s:&str) {
    look::paragraph(w,p,look::SMALL,look::MUTED,s);
}

fn field<T:std::str::FromStr>(w:&World,f:NodeIdx)->Result<T,String> {
    look::field_text(w,f).trim().parse().map_err(|_|"Enter a number in the indicated units".into())
}

fn numbers(w:&World,f:NodeIdx)->Result<Vec<f64>,String> {
    look::field_text(w,f).split_whitespace().map(|s| {
        s.parse::<f64>().ok().filter(|n|n.is_finite()).ok_or_else(||"Enter finite, space-separated numbers".into())
    }).collect()
}

fn button(
    w:&mut World,p:NodeIdx,e:Editor,title:&str,run:impl Fn(&mut World)->Result<(),String>+'static,
) {
    look::button(w,p,title,move|w|if let Err(why)=run(w){e.say(w,why)});
}

fn copy(w:&mut World,id:NodeIdx,data:&Value)->Result<(),String> {
    let text=data.to_string();
    if text.len()>1<<20 {return Err("Use a smaller selection in this editor or import through Laboratory".into());}
    w.set_field_text(id,&text);
    Ok(())
}

pub(super) fn studies(w:&mut World,p:NodeIdx,e:Editor) {
    note(w,p,"These studies use private simulations. Try the sample inputs, compare the result and replay a saved swing policy. Training, demonstrations and forecasts leave live controls disconnected.");
    let target=input(w,p,"Swing height in degrees (10, 20 or 30)","20");
    let seed=input(w,p,"Random seed","7");
    let epochs=input(w,p,"Learning epochs (1–20)","5");
    let updates=input(w,p,"Particle updates (1–2000)","400");
    let row=look::wrap_row(w,p);
    for (caption,choice) in [
        ("Show demonstrations",0),("Imitate the teacher",1),("Learn from reward",2),
        ("Predict the particle",3),("Plan a bell strike",4),("Check an imported network",5),
        ("Compare in wind",6),("Replay the last policy",7),("Learn one epoch",9),("Continue a checkpoint",8),
    ] {
        e.command(w,row,caption,move |w| {
            let study=match choice {
                0=>json!({"Demonstrate":{"target_degrees":field::<u8>(w,target)?}}),
                1|2|9=>json!({"Swing":{"seed":field::<u64>(w,seed)?,"epochs":field::<u8>(w,epochs)?,
                    "reinforcement":choice==2}}),
                3=>json!({"Forecast":{"updates":field::<u16>(w,updates)?}}),
                4=>json!("Bell"),
                5=>json!("ImportExample"),
                6=>json!("Wind"),
                _=>{
                    let reply=w.peek(e.reply).ok_or("Run a learning study first")?;
                    let report=&reply["capture"]["report"]["evidence"]["Learning"];
                    if choice==7 {
                        let artifact=report.get("artifact").filter(|v|v.is_array()).ok_or("Choose a finished policy first")?;
                        json!({"Replay":{"artifact":artifact,"target_degrees":field::<u8>(w,target)?}})
                    } else {
                        let cp=report.get("checkpoint").filter(|v|v.is_array()).ok_or("Choose a resumable checkpoint first")?;
                        json!({"Resume":{"checkpoint":cp}})
                    }
                }
            };
            let method=if choice==9 {"Epoch"} else {"Learn"};
            Ok(json!({"do":"model","task":{"subject":{(method):study}}}))
        });
    }
    e.command(w,p,"Register this study policy",move|w| {
        let reply=w.peek(e.reply).ok_or("Run a learning study first")?;
        let artifact=reply.pointer("/capture/report/evidence/Learning/artifact")
            .filter(|v|v.is_array()).ok_or("Choose a finished numerical policy first")?;
        Ok(json!({"do":"model","task":{"Import":{"Legacy":artifact}}}))
    });
}

pub(super) fn channels(w:&mut World,p:NodeIdx,e:Editor,snapshot:NodeIdx) {
    note(w,p,"Choose an existing feature or describe the columns of a private dataset. Enter one channel at a time. These sample values are for inspection and carry no permission.");
    let name=input(w,p,"Feature name","selection");
    let revision=input(w,p,"Feature revision","1");
    let row=look::wrap_row(w,p);
    for (title,scene) in [("Hinge",trial::World::default()),("Floating board",trial::World::hover())] {
        button(w,row,e,title,move|w|copy(w,snapshot,&json!(scene.snapshot()?)));
    }
    button(w,row,e,"Use latest offered channels",move|w| {
        let reply=w.peek(e.reply).ok_or("Inspect a feature or offer a site selection first")?;
        let source=reply["state"]["receipts"].as_array().and_then(|rows|rows.last())
            .and_then(|r|r["outcome"].get("Offered"))
            .or_else(||reply.get("snapshot")).unwrap_or(&reply);
        let selected:Snapshot=serde_json::from_value(source.clone()).map_err(|_|"Choose an offered feature snapshot")?;
        selected.validate()?;
        copy(w,snapshot,&json!(selected))
    });
    button(w,row,e,"Start empty columns",move|w| {
        let s=Snapshot {schema:Schema {identity:look::field_text(w,name).trim().to_owned(),
            revision:field(w,revision)?,inputs:vec![],outputs:vec![]},values:vec![]};
        copy(w,snapshot,&json!(s))
    });
    let channel=input(w,p,"Channel name","height");
    let unit=input(w,p,"Unit","m");
    let min=input(w,p,"Minimum","-10");
    let max=input(w,p,"Maximum","10");
    let current=input(w,p,"Sample reading, blank if unknown","");
    let row=look::wrap_row(w,p);
    for (label,action) in [("Add reading",false),("Add action",true)] {
        button(w,row,e,label,move|w|{
            let mut s:Snapshot=serde_json::from_value(parse(w,snapshot)?).map_err(|e|e.to_string())?;
            let label=look::field_text(w,channel);
            let symbol=look::field_text(w,unit);
            let ch=Channel::real(label.trim(),symbol.trim(),field(w,min)?,field(w,max)?);
            if action {s.schema.outputs.push(ch);}
            else {
                s.schema.inputs.push(ch);
                s.values.push(if look::field_text(w,current).trim().is_empty(){None}else{Some(field(w,current)?)});
            }
            s.validate()?;
            copy(w,snapshot,&json!(s))
        });
    }
}

pub(super) fn examples(
    w:&mut World,p:NodeIdx,e:Editor,snapshot:NodeIdx,data:NodeIdx,config:NodeIdx,episode:NodeIdx,
) {
    note(w,p,"Enter numbers in channel order separated by spaces. Use a different episode for each independent sequence. Prepare the project after editing.");
    let x=input(w,p,"Observed values","");
    let y=input(w,p,"Desired action values","");
    let row=look::wrap_row(w,p);
    button(w,row,e,"Add row",move|w|{
        let source:Snapshot=serde_json::from_value(parse(w,snapshot)?).map_err(|e|e.to_string())?;
        let mut rows=parse(w,data)?;
        let read=numbers(w,x)?;
        let write=numbers(w,y)?;
        let valid=|v:&[f64],c:&[Channel]|v.len()==c.len() && v.iter().zip(c).all(|(&x,ch)|ch.accepts(x));
        if !valid(&read,&source.schema.inputs) || !write.is_empty() && !valid(&write,&source.schema.outputs) {
            return Err("Supply one value inside each selected channel's range".into());
        }
        rows.as_array_mut().ok_or("Choose a dataset first")?.push(json!({
            "episode":field::<u64>(w,episode)?,"input":read,"target":write
        }));
        copy(w,data,&rows)
    });
    button(w,row,e,"Remove last row",move|w|{
        let mut rows=parse(w,data)?;
        rows.as_array_mut().and_then(Vec::pop).ok_or("No examples to remove")?;
        copy(w,data,&rows)
    });
    button(w,row,e,"Next episode",move|w|{
        let next=field::<u64>(w,episode)?.checked_add(1).ok_or("Choose a smaller episode number")?;
        w.set_field_text(episode,&next.to_string());
        Ok(())
    });
    let seed=input(w,p,"Optimizer seed","7");
    let split_seed=input(w,p,"Episode split seed","17");
    let epochs=input(w,p,"Epochs","20");
    let widths=input(w,p,"Hidden widths, blank for linear","32 32");
    let batch=input(w,p,"Batch size","128");
    let rate=input(w,p,"Learning rate","0.001");
    button(w,p,e,"Apply settings",move|w|{
        let mut cfg:Config=serde_json::from_value(parse(w,config)?).map_err(|e|e.to_string())?;
        cfg.seed=field(w,seed)?;
        cfg.split_seed=field(w,split_seed)?;
        cfg.epochs=field(w,epochs)?;
        cfg.batch=field(w,batch)?;
        cfg.learning_rate=field(w,rate)?;
        cfg.hidden=look::field_text(w,widths).split_whitespace().map(|v|v.parse::<usize>())
            .collect::<Result<_,_>>().map_err(|_|"Use positive hidden widths")?;
        cfg.validate()?;
        copy(w,config,&json!(cfg))
    });
}
