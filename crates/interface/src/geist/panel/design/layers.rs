//! Direct review and behavior authoring share the same concrete Call.
use super::*;

fn attach(w:&mut World, p:NodeIdx, fields:Fields, read:&'static str) {
    let editor=fields.editor;
    let row=look::wrap_row(w,p);
    look::button(w,row,"Confirm reviewed change",move|w|{
        if let Err(why)=fields.submit(w,"confirm") {editor.say(w,why);}
    });
    look::button(w,row,"Use reviewed action in behavior",move|w|editor.update(w,|w,d|{
        let pending=w.peek(fields.pending).flatten().ok_or("Review an operation first")?;
        if w.peek(editor.generation)!=Some(pending.generation) ||
            fields.call(w,&pending.call.member,parse(w,fields.args)?) != pending.call {
            return Err("Review the current arguments first".into());
        }
        if d["actions"].is_null() { d["actions"]=json!([]); }
        d["actions"].as_array_mut().ok_or("Use an ordered action list")?
            .push(json!({"call":pending.call,"review":true}));
        if d["runtime"]["graph"].is_object() { d["runtime"]["graph"]["retain"]=json!(true); }
        Ok(())
    }));
    look::button(w,row,"Add reading to behavior",move|w|editor.update(w,|w,d|{
        if !d["reads"][read].is_null() {
            return Err(format!("The name {read} is already in use"));
        }
        d["reads"][read]=json!(fields.call(w,read,json!({})));
        Ok(())
    }));
    look::button(w,row,"Discard proposal",move|w|{
        if let Some(n)=w.peek(editor.generation){w.set(editor.generation,n.wrapping_add(1));}
        w.set(fields.pending,None);
        editor.say(w,"Proposal closed.");
    });
}

pub(super) fn controls(w:&mut World, p:NodeIdx, editor:Editor) {
    accordion(w,p,"geist-delegated-desk","Edit within a desk grant",move|w,p|{
        look::paragraph(w,p,look::SMALL,look::MUTED,
            "Grant a local behavior edits on the live desk. Paste its UID here, then inspect the desk. Choose an operation by its index in the available list, starting at zero. Coordinates are metres in the parent frame.");
        let branch=input(w,p,"Local desk UID","");
        let part=input(w,p,"Offered operation index","0");
        let xyz=input(w,p,"New position in metres","[0,0,0]");
        let args=input(w,p,"Review arguments","{}");
        let fields=Fields{branch,part,args,editor,pending:w.signal(None::<Arc<Pending>>)};
        let row=look::wrap_row(w,p);
        editor.command(w,row,"Inspect desk",move|w|Ok(json!({
            "do":"read","call":fields.call(w,"desk",json!({}))
        })));
        look::button(w,row,"Review offered operation",move|w|{
            let prepare=|w:&mut World|->Result<(),String>{
                let reply=w.peek(editor.reply).ok_or("Inspect the desk first")?;
                if reply["uid"] != look::field_text(w,branch) {
                    return Err("Inspect this desk again".into());
                }
                let i=look::field_text(w,part).parse::<usize>().map_err(|_|"Enter an operation index")?;
                let choice=&reply["available"][i];
                let member=choice["member"].as_str().ok_or("Choose an available operation")?;
                let mut data=choice["args"].clone();
                match member {
                    "desk/place"|"desk/place-copy"=>data["at"]=parse(w,xyz)?,
                    "desk/move"=>data["to"]=parse(w,xyz)?,
                    "desk/undo"=>{},
                    _=>return Err("Inspect the offered desk operations again".into()),
                }
                put(w,args,&data);
                fields.submit(w,member)
            };
            if let Err(why)=prepare(w){editor.say(w,why);}
        });
        attach(w,p,fields,"desk");
    });
    accordion(w,p,"geist-edit-copy","Edit an imported model copy",move |w,p|{
        look::paragraph(w,p,look::SMALL,look::MUTED,
            "Start in a separate design with a model already in the local asset store. Create a new copy UID for each import. To edit one element, use its copy UID followed by /node or /node/primitive. Place and overlay use the parent frame in metres. Overlay needs an authored definition from this design.");
        let branch=input(w,p,"Layer design","model study");
        let asset=input(w,p,"Local model asset ID","");
        let part=input(w,p,"Copy UID and optional element path","");
        let pose=input(w,p,"Pose",r#"{"at_m":[0,0,0],"rotation_xyzw":[0,0,0,1],"scale":1}"#);
        let definition=input(w,p,"Overlay definition UID","");
        let offset=input(w,p,"Page offset","0");
        let args=input(w,p,"Review arguments","null");
        let fields=Fields{branch,part,args,editor,pending:w.signal(None::<Arc<Pending>>)};
        let row=look::wrap_row(w,p);
        look::button(w,row,"New copy UID",move|w|w.set_field_text(part,&lince_scene::Pid::generate().ulid()));
        for (label,member) in [("Inspect design","scene"),("Inspect copy","imported")] {
            editor.command(w,row,label,move|w|Ok(json!({"do":"read",
                "call":fields.call(w,member,json!({"offset":parse(w,offset)?,"limit":32}))
            })));
        }
        let row=look::wrap_row(w,p);
        for (label,member,import) in [
            ("Review import","imported/place",true),
            ("Review pose","imported/place",false),
            ("Review hide","imported/hide",false),
            ("Review show","imported/show",false),
            ("Review overlay","imported/overlay",false),
            ("Review undo","undo",false),
        ] {
            look::button(w,row,label,move |w|{
                let review=|w:&mut World|->Result<(),String>{
                    let data=match member {
                        "imported/place"=>json!({"asset":import.then(||look::field_text(w,asset)),"pose":parse(w,pose)?}),
                        "imported/overlay"=>json!({"definition":look::field_text(w,definition),
                            "slot":lince_scene::Pid::generate().ulid(),"pose":parse(w,pose)?}),
                        _=>Value::Null,
                    };
                    put(w,args,&data);
                    fields.submit(w,member)
                };
                if let Err(why)=review(w){editor.say(w,why);}
            });
        }
        attach(w,p,fields,"imported");
    });
}
