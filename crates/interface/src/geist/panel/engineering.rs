//! All entries use the registered study operation. A subsequent edit is
//! prepared from the exact private document the worker returned.
use super::*;
use lince_laboratory::geist::engineering::{document::METHOD, layout::Layout};

fn study(input: Value) -> Value {
    json!({"method":METHOD.name,"input":{"json":input},"parameters":"","inline_json":true})
}

fn board() -> Value {
    json!({"operation":"board","source":{"id":1,"schema":1,"revision":1,"design":{
        "parts":{},"instances":{},"modules":{},"nets":{},"wires":{},
        "board":{"min":[0,0],"max":[50000000,50000000],"copper":{}}}},
        "revision":1,"edits":[],"nets":[],"pins":[],
        "limits":{"clearance":200000,"min_width":200000,"min_drill":250000,"min_ring":100000,"edge":300000}})
}

fn revised(mut request: Value, reply: &Value) -> Result<Value, String> {
    let bytes = serde_json::to_vec(&request).map_err(|e| e.to_string())?;
    let key = blake3::hash(&bytes).to_hex();
    if request["operation"] != "board"
        || reply["method"] != METHOD.name
        || reply["input"].as_str() != Some(key.as_str())
    {
        return Err("Run this board review before using its result".into());
    }
    let result = &reply["result"];
    if !result["document"].is_object() || !result["revision"].is_u64() {
        return Err("Use the output digest to read the complete revised document".into());
    }
    request["source"] = result["document"].clone();
    request["revision"] = result["revision"].clone();
    request["edits"] = json!([]);
    Ok(request)
}

pub(super) fn controls(w: &mut World, p: NodeIdx, e: Editor) {
    accordion(
        w,
        p,
        "geist-engineering",
        "Engineering studies",
        move |w, p| {
            look::paragraph(
                w,
                p,
                look::SMALL,
                look::MUTED,
                "Choose a starting input or supply a native document. Review the material, dimensions, limits and fidelity. Each study works on a private copy.",
            );
            let beam = json!({"operation":"beam","grain_rad":0.0,"load_n":100.0,"length_m":1.0,"width_m":0.05,"depth_m":0.1});
            let form = input(w, p, "Study input", &beam.to_string());
            let row = look::wrap_row(w, p);
            for (label, spec) in [
                ("Beam", beam),
                ("Board", board()),
                (
                    "Die",
                    json!({"operation":"die","layout":Layout::default(),"reference_ohm":504.0,"tolerance_ohm":0.001}),
                ),
                (
                    "Fastener",
                    json!({"operation":"bolt","occurrence":{"occurrence":1,"face":1,"length_mm":10.0,"radius_mm":2.0,"density_kg_m3":7800.0},
                "history":[],"length_mm":12.0,"grip_mm":9.0,"pocket_mm":15.0}),
                ),
                (
                    "Body",
                    json!({"operation":"replace-body","body":{"mass_kg":1.0,"inertia":[1,1,1],"center_m":[0,0,0],"velocity_m_s":[1,0,0],
                "spin_rad_s":[0,0,1]},"mass_kg":2.0,"inertia":[2,2,2],"center_m":[0,0,0]}),
                ),
                (
                    "Reach",
                    json!({"operation":"reach","radius_m":0.4,"payload_kg":1.0,"acceleration_rad_s2":1.0,"limit_nm":5.0}),
                ),
            ] {
                look::button(w, row, label, move |w| put(w, form, &spec));
            }
            let row = look::wrap_row(w, p);
            e.command(w, row, "Review study", move |w| {
                Ok(json!({"do":"model","task":{"study":study(parse(w,form)?)}}))
            });
            look::button(w, row, "Use revised board", move |w| {
                let result = parse(w, form).and_then(|v| {
                    revised(v, w.peek(e.reply).as_deref().ok_or("Review a board first")?)
                });
                match result {
                    Ok(v) => {
                        put(w, form, &v);
                        e.say(w, "Revised board ready for the next private edit");
                    }
                    Err(message) => e.say(w, message),
                }
            });
            look::button(w, row, "Add study action", move |w| {
                e.update(w, |w, d| {
                    if d.get("actions").is_none() {
                        d["actions"] = json!([]);
                    }
                    let args = study(parse(w, form)?);
                    d["actions"].as_array_mut().ok_or("Use a list of actions")?.push(json!({
                "call":{"owner":"laboratory","member":"study","version":1,"args":args},"review":true
            }));
                    Ok(())
                })
            });
            look::paragraph(
                w,
                p,
                look::SMALL,
                look::MUTED,
                "For Board, enter the saved document in source and copy its revision. Use edits for native changes. To delegate a dimension, add the study action and map a parameter such as /input/json/length_m.",
            );
        },
    );
}
