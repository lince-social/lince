//! Import only after explicit selection. No activation, owner reads or
//! transfer of the previous job's permissions occur during inspection.
use super::*;

pub(super) fn controls(w:&mut World,p:NodeIdx,e:Editor,snapshot:NodeIdx) {
    look::paragraph(w,p,look::SMALL,look::MUTED,
        "Verify a finished job, then inspect its artifact here. The proposed draft has no destinations. The training encoder is reused when available. A predictor needs applied actions, external inputs and the matching source generation.");
    let after=input(w,p,"Continue after this mapping, optional","");
    let row=look::wrap_row(w,p);
    for (label,next) in [("Find connections",false),("Next connections",true)] {
        e.command(w,row,label,move|w|{
            let mut key=look::field_text(w,after);
            if next {
                let reply=w.peek(e.reply).ok_or("Open the connections first")?;
                key=reply["next"].as_str().ok_or("No further mappings")?.into();
            }
            Ok(json!({"do":"model","task":{"library":{
                "artifact":look::field_text(w,e.model),"detail":true,"connect":true,"limit":4,
                "after":(!key.is_empty()).then_some(key),
            }}}))
        });
    }
    let body=look::column(w,p,4.);
    w.effect(move |w| {
        let reply=w.get(e.reply);
        let Some(rows)=reply["policies"].as_array() else{return;};
        for row in rows.iter().take(4) {
            let connection=&row["connection"];
            if let Some(why)=row["unavailable"].as_str() {
                look::paragraph(w,body,look::SMALL,look::MUTED,why);
                continue;
            }
            if !connection["draft"].is_object(){continue;}
            let id=row["identity"].as_str().unwrap_or("Feature");
            let variant=if connection["prediction"]==true {"Predict next state"}else{"Propose actions"};
            let time=connection["period_ns"].as_u64().map(|p|format!("{p} ns")).unwrap_or("variable interval".into());
            look::paragraph(w,body,look::BODY,look::INK,&format!("{variant} · {id} · {time}"));
            if let Some(outputs)=connection["projections"].as_object(){
                for (name,port) in outputs.iter().take(16) {
                    look::paragraph(w,body,look::SMALL,look::MUTED,&format!("{name} ← {}",port.as_str().unwrap_or("")));
                }
            }
            if connection["gate"].is_string(){
                look::paragraph(w,body,look::SMALL,look::MUTED,
                    "Use the gate with these commands. Positive applies the proposal, zero passes and negative releases.");
            }
            let card=Arc::new(row.clone());
            let buttons=look::wrap_row(w,body);
            let mapped=card.clone();
            look::button(w,buttons,"Use channel schema",move |w|{
                let schema=&mapped["mapping"]["schema"];
                let n=schema["inputs"].as_array().map_or(0,Vec::len);
                put(w,snapshot,&json!({"schema":schema,"values":vec![Value::Null;n]}));
            });
            look::button(w,buttons,"Replace draft with connections",move|w|{
                let connection=&card["connection"];
                if card["artifact"].as_str()!=Some(look::field_text(w,e.model).as_str()) {
                    e.say(w,"The artifact changed. Inspect its connections again.");
                    return;
                }
                if connection["draft"].to_string().len()>1<<20 {
                    e.say(w,"This connection exceeds the editor limit. Use the Laboratory API.");
                    return;
                }
                e.update(w,|_,draft|{
                    *draft=connection["draft"].clone();
                    Ok(())
                });
                if connection["uses_encoder"]!=true {put(w,e.event,&connection["event"]);}
            });
        }
    });
    look::paragraph(w,p,look::SMALL,look::MUTED,
        "Sample event numbers are placeholders. Connect authorized readings, inspect the results and choose where each may go. Prediction outputs are labeled next0, next1 and so on in feature order.");
}
