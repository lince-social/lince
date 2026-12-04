//! A staged publication and its corresponding signed review. Editing a draft
//! invalidates the approval before another stage can be enabled.
use super::*;
use serde_json::json;
use transfer::Command;
pub(super) fn mount(panel: &Rc<Panel>, w: &mut W, root: Node, row: &Value, person: Signal<String>) {
    let selected = string(row, "uid").to_owned();
    let revision = row["revision"].as_u64().unwrap_or(0);
    let state = w.signal(Value::Null);
    let p = panel.clone();
    let r = selected.clone();
    button(w, root, "Review staged audience", move |w| {
        let person = w.get(person);
        p.call(
            w,
            Request::Transfer(Command::Audience {
                source: r.clone(),
                person,
                revision,
                op: Value::Null,
            }),
            move |w, v| w.set(state, v.clone()),
        );
    });
    let p = panel.clone();
    let r = selected.clone();
    w.effect(move|w|{
        let ctx=w.get(state);if ctx.is_null(){return;}
        info(w,root,&ctx["visibility"]);
        let definition=field(w,root,"Public fields, stages, delays, exclusions and expiry",&pretty(&ctx["definition"]),65536);
        let proof=w.signal(Value::Null);let p2=p.clone();let uid=r.clone();
        button(w,root,"Review staged publication",move|w|{
            let Ok(draft)=serde_json::from_str::<Value>(&value(w,definition))else{w.set(p2.status,"Enter a valid audience definition".into());return;};
            let person=w.get(person);p2.call(w,Request::Transfer(Command::Audience{source:uid.clone(),person,revision,op:json!({"kind":"review","definition":draft})}),move|w,v|w.set(proof,v.clone()));
        });
        let p2=p.clone();let uid=r.clone();w.effect(move|w|{
            let data=w.get(proof);if data.is_null(){return;}info(w,root,&data["review"]);let p=p2.clone();let uid=uid.clone();
            button(w,root,"Enable reviewed stages",move|w|{
                let now=serde_json::from_str::<Value>(&value(w,definition)).ok();
                if now.as_ref()!=Some(&data["review"]["definition"]){w.set(p.status,"Review these changes first".into());return;}
                let person=w.get(person);p.send(w,Request::Transfer(Command::Audience{source:uid.clone(),person,revision,op:json!({"kind":"enable","review":data["review"],"commitment":data["commitment"]})}));
            });
        });
        for saved in rows(&ctx["saved"],"plans"){
            info(w,root,saved);
            for cmd in ["pause","stop"]{let p=p.clone();let uid=r.clone();let id=saved["review"]["definition"]["uid"].clone();let expected=saved["revision"].clone();button(w,root,cmd,move|w|{
                let who=w.get(person);p.send(w,Request::Transfer(Command::Audience{source:uid.clone(),person:who.clone(),revision,op:json!({"kind":cmd,"controller_uid":who,"plan_uid":id,"expected_revision":expected})}));
            });}
        }
    });
    let karma = w.signal(Value::Null);
    let p = panel.clone();
    let uid = selected.clone();
    button(w, root, "Inspect transfer automation", move |w| {
        let who = w.get(person);
        p.call(
            w,
            Request::Transfer(Command::Karma {
                record: uid.clone(),
                person: who,
                op: Value::Null,
            }),
            move |w, v| w.set(karma, v.clone()),
        );
    });
    let p = panel.clone();
    w.effect(move |w| {
        let result = w.get(karma);
        if result.is_null() {
            return;
        }
        info(w, root, &result);
        for rule in rows(&result, "rules") {
            let id = string(rule, "uid").to_owned();
            let rev = rule["revision"].as_i64().unwrap_or(0);
            let paused = rule["paused"] == true || rule["state"] == "paused";
            let p = p.clone();
            let uid = selected.clone();
            button(
                w,
                root,
                if paused {
                    "Resume rule"
                } else {
                    "Pause transfer rule"
                },
                move |w| {
                    if !paused && !w.operation_allowed("pause a transfer rule") {
                        return;
                    }
                    let item = p.item;
                    let who = w.get(person);
                    p.call(
                        w,
                        Request::Transfer(Command::Karma {
                            record: uid.clone(),
                            person: who,
                            op: json!({"pause":!paused,"rule":id,"revision":rev}),
                        }),
                        move |w, v| {
                            w.set(karma, v.clone());
                            if !paused {
                                w.report_operation(item, "pause a transfer rule");
                            }
                        },
                    );
                },
            );
        }
        for (label, mode) in [
            ("Configure reopening Need", "reopen"),
            ("Configure repeated transfer", "repeat"),
        ] {
            let p = p.clone();
            let uid = selected.clone();
            button(w, root, label, move |w| {
                let person = w.get(person);
                p.call(
                    w,
                    Request::Transfer(Command::Karma {
                        record: uid.clone(),
                        person,
                        op: json!({"draft":mode}),
                    }),
                    move |w, v| {
                        if let Some(h) = w.ext::<KarmaDraft>() {
                            (h.0)(w, v.clone());
                        }
                    },
                );
            });
        }
    });
}
pub struct KarmaDraft(pub Rc<dyn Fn(&mut World, Value)>);
