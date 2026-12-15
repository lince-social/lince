//! Local manual reviews and ordinary behavior calls share the Simulation owner.
use super::*;

pub(super) fn controls(w:&mut World, p:NodeIdx, editor:Editor) {
    accordion(w,p,"geist-private-simulation","Private Record simulation",move|w,p|{
        look::paragraph(w,p,look::SMALL,look::MUTED,
            "Create a Record, propose edits and inspect the result inside a temporary Cell. A second Cell on this computer can join it. Only the binding that created a session can change it. Stop erases both Cells.");
        let branch=input(w,p,"Simulation name","practice");
        let record=input(w,p,"Private Record UID","");
        let head=input(w,p,"Title","Study");
        let body=input(w,p,"Notes","");
        let quantity=input(w,p,"Quantity","1");
        let minutes=input(w,p,"Estimated minutes","30");
        let args=input(w,p,"Review arguments","{}");
        let fields=Fields{branch,part:record,args,editor,pending:w.signal(None::<Arc<Pending>>)};
        let row=look::wrap_row(w,p);
        editor.command(w,row,"List private sessions",|_|Ok(json!({"do":"discover","owner":"design","query":{"kind":"simulation"}})));
        for (title,member) in [
            ("Status","simulation/status"),("Quantity","simulation/quantity"),("Last edit and current state","simulation/proposal"),
        ] {
            editor.command(w,row,title,move|w|{
                let input=if member=="simulation/status" {json!({})} else {json!({"record":look::field_text(w,record)})};
                Ok(json!({"do":"read","call":fields.call(w,member,input)}))
            });
        }
        look::button(w,row,"Select created Record",move|w|{
            if let Some(reply)=w.peek(editor.reply)
                && let Some(uid)=reply["created"].as_str().filter(|id|nucleus::valid_uid(id,"r")) {
                w.set_field_text(record,uid);
            } else {editor.say(w,"Confirm a new private Record first.");}
        });
        let selected=w.signal("simulation/action");
        let row=look::wrap_row(w,p);
        for (title,member) in [
            ("Review new Record","simulation/action"),
            ("Review text","simulation/edit/text"),
            ("Review quantity","simulation/edit/property"),
            ("Review work","simulation/edit/work"),
            ("Review pairing","simulation/pair"),
            ("Review sync","simulation/sync"),
            ("Review stop","simulation/stop"),
        ] {
            look::button(w,row,title,move |w|{
                let build=|w:&World|->Result<Value,String>{
                    let record=look::field_text(w,record);
                    let head=look::field_text(w,head);
                    let body=look::field_text(w,body);
                    let value=look::field_text(w,quantity);
                    Ok(match member {
                        "simulation/action"=>{
                            let amount=value.parse::<f64>().ok().filter(|n|n.is_finite())
                                .ok_or("Choose a finite initial quantity")?;
                            json!({"action":{"action":"create-record","kind":"plain","head":head,"body":body,"quantity":amount}})
                        }
                        "simulation/edit/text"=>json!({"record":record,"head":head,"body":body}),
                        "simulation/edit/property"=>json!({"record":record,"mutation":{"kind":"quantity","value":value}}),
                        "simulation/edit/work"=>{
                            let minutes=look::field_text(w,minutes).parse::<u32>().map_err(|_|"Enter whole minutes")?;
                            json!({"record":record,"value":{"estimate_min":minutes}})
                        }
                        "simulation/pair"=>json!({"code":"companion"}),
                        _=>json!({}),
                    })
                };
                let result=build(w).and_then(|value|{
                    put(w,args,&value);
                    w.set(selected,member);
                    fields.submit(w,member)
                });
                if let Err(why)=result {editor.say(w,why);}
            });
        }
        look::paragraph(w,p,look::SMALL,look::MUTED,
            "Review buttons fill the arguments above. Confirmation applies exactly the reviewed arguments. To use the same operation as a behavior, choose a separate session name for it.");
        let row=look::wrap_row(w,p);
        look::button(w,row,"Review edited arguments",move|w|{
            if let Some(member)=w.peek(selected)
                && let Err(why)=fields.submit(w,member) {editor.say(w,why);}
        });
        look::button(w,row,"Confirm operation",move|w|{
            if let Err(why)=fields.submit(w,"confirm") {editor.say(w,why);}
        });
        look::button(w,row,"Discard review",move|w|{
            if let Some(generation)=w.peek(editor.generation){w.set(editor.generation,generation.wrapping_add(1));}
            w.set(fields.pending,None);
            editor.say(w,"Review discarded.");
        });
        look::button(w,row,"Add operation to draft",move|w|editor.update(w,|w,draft|{
            let member=w.peek(selected).ok_or("Choose a private operation")?;
            let call=fields.call(w,member,parse(w,args)?);
            if draft["actions"].is_null() {draft["actions"]=json!([]);}
            draft["actions"].as_array_mut().ok_or("Use an action list")?
                .push(json!({"call":call,"slots":{},"review":true}));
            Ok(())
        }));
        look::button(w,row,"Add quantity to draft",move|w|editor.update(w,|w,draft|{
            let source=fields.call(w,"simulation/quantity",json!({"record":look::field_text(w,record)}));
            if draft["reads"].is_null(){draft["reads"]=json!({});}
            let reads=draft["reads"].as_object_mut().ok_or("Use named readings")?;
            if reads.contains_key("simulated_quantity") {return Err("The draft already has a simulated quantity".into());}
            reads.insert("simulated_quantity".into(),json!(source));
            Ok(())
        }));
    });
}
