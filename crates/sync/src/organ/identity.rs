//! Keeps the displayed Organ tied to the signed session selected in this Castle.
use super::*;

pub(super) fn mount(panel: &Rc<Panel>, w: &mut W, root: Node) {
    let source = w.signal(String::new());
    let host = field(w, root, "Switch to Organ UID", "", 256);
    let username = field(w, root, "Organ username", "", 256);
    let pass = secret(w, root, "Organ password");
    let p = panel.clone();
    button(w, root, "Connect to Organ", move |w| {
        let host = value(w, host);
        if host.is_empty() {
            w.set(p.status, "Enter the contact Organ UID".into());
            return;
        }
        p.send(
            w,
            Request::Workspace(workspace::Command::Connect {
                host,
                catalogue: false,
            }),
        );
    });
    let p = panel.clone();
    button(w, root, "Log in to Organ", move |w| {
        let host = value(w, host);
        let username = value(w, username);
        let password = value(w, pass);
        w.set_field_text(pass, "");
        if host.is_empty() {
            w.set(p.status, "Enter the contact Organ UID".into());
            return;
        }
        p.send(
            w,
            Request::Workspace(workspace::Command::Login {
                host,
                username,
                password,
                catalogue: false,
            }),
        );
    });
    let p = panel.clone();
    button(w, root, "Switch to Organ", move |w| {
        let chosen = value(w, host);
        if chosen.is_empty() || chosen == w.get(source) || !w.operation_allowed("switch the Organ")
        {
            return;
        }
        p.call(
            w,
            Request::Organ(Command::Identity {
                host: chosen.clone(),
            }),
            move |w, _| w.set(source, chosen.clone()),
        );
    });
    let p = panel.clone();
    w.effect(move|w|{
        let host=w.get(source);
        if host.is_empty(){
            w.untrack(|w|{
                let identity=w.signal(Value::Null);let reader=p.clone();
                button(w,root,"Inspect this Organ",move|w|{
                    if !w.operation_allowed("inspect an Organ"){return;}
                    let item=reader.item;
                    reader.call(w,Request::Organ(Command::Identity{host:String::new()}),move|w,v|{
                        w.set(identity,v.clone());w.report_operation(item,"inspect an Organ");
                    });
                });
                w.effect(move|w|{let data=w.get(identity);info(w,root,&data);});
            });
            return;
        }
        let identity=w.signal(Value::Null);
        let reported=std::cell::Cell::new(false);let item=p.item;
        p.follow(w,Request::Workspace(workspace::Command::FollowProtein{host:host.clone(),query:json!({
            "source":"record","where":[{"slug_eq":"local-organ"}],"fields":["uid","head","slug"],"limit":1
        })}),move|w,v|{
            let row=v.as_array().and_then(|rows|rows.first()).filter(|r|r["slug"]=="local-organ"&&r["uid"].is_string());
            w.set(identity,row.cloned().unwrap_or_default());
            if row.is_some()&&!reported.replace(true)&&w.operation_allowed("switch the Organ"){w.report_operation(item,"switch the Organ");}
        });
        title(w,root,"Selected Organ");
        button(w,root,"Return to this Organ",move|w|w.set(source,String::new()));
        w.effect(move|w|{let row=w.get(identity);if row.is_null(){note(w,root,"Waiting for this Organ");}else{info(w,root,&row);}});
        button(w,root,"Inspect this Organ",move|w|{
            if !w.get(identity).is_null()&&w.operation_allowed("inspect an Organ"){w.report_operation(item,"inspect an Organ");}
        });
        button(w,root,"Return to my Organ",move|w|w.set(source,String::new()));
        let reader=p.clone();button(w,root,"Sign out of this Organ",move|w|{
            let target=host.clone();w.set(source,String::new());reader.send(w,Request::Workspace(workspace::Command::Logout{host:target}));
        });
    });
}
