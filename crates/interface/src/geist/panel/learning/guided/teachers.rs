use super::*;
use base64::{Engine as _,engine::general_purpose::STANDARD};
use lince_laboratory::geist::control::model::MAX_PACKAGE_BYTES;

fn finite_list(s:&str,line:usize)->Result<Vec<f64>,String> {
    let v=s.split_whitespace().map(|x|x.parse::<f64>()).collect::<Result<Vec<_>,_>>()
        .map_err(|_|format!("Use numbers separated by spaces on line {line}"))?;
    if v.is_empty() || v.iter().any(|n|!n.is_finite()) {return Err(format!("Missing or nonfinite sample on line {line}"));}
    Ok(v)
}

fn golden(s:&str)->Result<Vec<Value>,String> {
    let mut examples=vec![];
    for (n,line) in s.lines().enumerate(){
        if line.trim().is_empty() {continue;}
        let (x,y)=line.split_once("->").ok_or_else(||format!("Separate inputs and outputs with -> on line {}",n+1))?;
        examples.push(json!({"input":finite_list(x,n+1)?,"output":finite_list(y,n+1)?}));
    }
    Ok(examples)
}

fn returned_model(r:&Value)->Option<&Value> {
    r.get("model")
        .or_else(||r.pointer("/result/Policy/model"))
        .or_else(||r.pointer("/result/OfflineRule/model"))
        .or_else(||r.pointer("/result/Campaign/package/deployment/model"))
        .or_else(||r.pointer("/result/Transfer/package/deployment/model"))
        .filter(|m|m.is_object())
}

pub fn teachers(w:&mut World,p:NodeIdx,e:Editor,rows:NodeIdx,config:NodeIdx) {
    note(w,p,"Choose a saved model, paste a portable export or import a numerical ONNX network. Supply independently known inputs and expected outputs to compare the imported model before using it.");
    let source=input(w,p,"Model content","");
    let vectors=input(w,p,"ONNX examples, one per line, such as 1 0 -> 0 1 -1","");
    let row=look::wrap_row(w,p);
    e.command(w,row,"Read selected artifact",move|w|{
        Ok(json!({"do":"model","task":{"export":look::field_text(w,e.model)}}))
    });
    button(w,row,e,"Copy export to model content",move|w|{
        let r=w.peek(e.reply).ok_or("Read an artifact first")?;
        if !r["digest"].is_array() || !r["model"].is_object() {return Err("Read an artifact first".into());}
        copy(w,source,&r)
    });
    e.command(w,row,"Import portable model",move|w|{
        Ok(json!({"do":"model","task":{"Import":{"Portable":look::field_text(w,source)}}}))
    });
    e.command(w,row,"Import base64 ONNX",move|w|{
        let encoded=look::field_text(w,source);
        if encoded.len()>MAX_PACKAGE_BYTES*2 {return Err("The ONNX file is too large".into());}
        let bytes=STANDARD.decode(encoded.split_whitespace().collect::<String>())
            .map_err(|_|"Paste the ONNX file as base64")?;
        if bytes.is_empty() || bytes.len()>MAX_PACKAGE_BYTES{return Err("Choose a bounded ONNX file".into());}
        let examples=golden(&look::field_text(w,vectors))?;
        Ok(json!({"do":"model","task":{"Import":{"Onnx":{"bytes":bytes,"examples":examples}}}}))
    });
    let probe=input(w,p,"Probe readings in model order","0 0");
    e.command(w,p,"Try one observation",move|w|{
        let r=w.peek(e.reply).ok_or("Choose a verified model")?;
        let model=returned_model(&r).ok_or("Read a saved artifact or import its weights first")?;
        Ok(json!({"do":"model","task":{"Infer":{"model":model,"input":numbers(w,probe)?,"state":[]}}}))
    });
    note(w,p,"To teach from a model, enter examples above or below. A blank target is allowed until the teacher supplies one. The teacher sees only the readings, resetting its memory at each episode boundary. Review a few labels before replacing the draft targets.");
    let row=look::wrap_row(w,p);
    e.command(w,row,"Ask model for labels",move|w|{
        let r=w.peek(e.reply).ok_or("Choose a verified model")?;
        let model=returned_model(&r).ok_or("Read a saved artifact or import its weights first")?;
        Ok(json!({"do":"model","task":{"Label":{"teacher":model,"rows":parse(w,rows)?,"config":parse(w,config)?}}}))
    });
    button(w,row,e,"Use returned labels",move|w|{
        let r=w.peek(e.reply).ok_or("Ask the teacher for labels first")?;
        let next=&r["result"]["Rows"];
        let samples=next.as_array().ok_or("Ask the teacher for labels first")?;
        let draft=parse(w,rows)?;
        let entries=draft.as_array().ok_or("Select a list of examples")?;
        if samples.len()!=entries.len() || samples.iter().zip(entries).any(|(a,b)|
            a["input"]!=b["input"] || a["episode"]!=b["episode"]) {
            return Err("The input examples changed. Label them again.".into());
        }
        copy(w,rows,next)
    });
    let body=look::column(w,p,4.);
    w.effect(move|w|{
        let r=w.get(e.reply);
        if let Some(v)=r["result"]["Policy"]["description"].as_str() {
            note(w,body,&v.chars().take(512).collect::<String>());
        }
        if let Some(a)=r["result"]["Inference"]["output"].as_array() {
            let s=a.iter().take(32).map(ToString::to_string).collect::<Vec<_>>().join("  ");
            note(w,body,&format!("Predicted values · {s}"));
        }
        if let Some(labels)=r["result"]["Rows"].as_array() {
            note(w,body,&format!("{} labels returned",labels.len()));
            for row in labels.iter().take(6){
                let display=|key:&str| row[key].as_array().into_iter().flatten().take(8)
                    .map(ToString::to_string).collect::<Vec<_>>().join(" ");
                note(w,body,&format!("Episode {} · {} → {}",row["episode"],display("input"),display("target")));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn onnx_probe_rows_require_complete_finite_pairs() {
        assert_eq!(golden(" 1 0 -> 0 1 -1\n0 1 -> 0 -1 1").unwrap().len(),2);
        assert!(golden("0 -> NaN").is_err());
        assert!(golden("-> 1").is_err());
        assert!(golden("1 2 3").is_err());
    }
}
