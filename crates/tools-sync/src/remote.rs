//! A remote Protein keeps its authenticated feed until the panel closes or the
//! user changes hosts. Losing the session immediately removes its private rows.
use super::*;
use workspace::Command;

pub fn mount(w: &mut World, parent: Node, draft: &Value) {
    let item = w.rows.item[parent as usize];
    let panel = Panel::new(w, item, Page::Workspace);
    let query = draft.clone();
    let open = w.signal(false);
    button(w, parent, "Read Protein on another Organ", move |w| w.set(open,true));
    w.effect(move |w| {
        if !w.get(open) { return; }
        let host = field(w,parent,"Host Organ","",128);
        let username = field(w,parent,"Username","",256);
        let pass = secret(w,parent,"Password");
        let chosen = w.signal(String::new());
        let ready = w.signal(false);
        let result = w.signal(Value::Null);
        let p = panel.clone();
        button(w,parent,"Connect or reconnect",move |w| {
            w.set(result,Value::Null);
            w.set(ready,false);
            let host = value(w,host);
            if host.is_empty(){w.set(p.status,"Choose a remote Organ".into());return;}
            w.set(chosen,host.clone());
            p.call(w,Request::Workspace(Command::Connect{host,catalogue:false}),move |w,v|w.set(ready,v["login_required"]!=true));
        });
        let p = panel.clone();
        button(w,parent,"Log in",move |w| {
            let host=w.get(chosen);let username=value(w,username);let password=value(w,pass);
            w.set_field_text(pass,"");
            p.call(w,Request::Workspace(Command::Login{host,username,password,catalogue:false}),move |w,_|w.set(ready,true));
        });
        let p=panel.clone();
        button(w,parent,"Sign out",move |w| {
            w.set(ready,false);w.set(result,Value::Null);
            let host=w.get(chosen);p.send(w,Request::Workspace(Command::Logout{host}));
        });
        let p=panel.clone();let q=query.clone();
        w.effect(move |w| {
            let host=w.get(chosen);if host.is_empty(){return;}
            if !w.get(ready){note(w,parent,"Protein locked · log in");return;}
            p.follow(w,Request::Workspace(Command::FollowProtein{host,query:q.clone()}),move |w,v|w.set(result,v.clone()));
        });
        w.effect(move |w| {
            for row in w.get(result).as_array().into_iter().flatten(){info(w,parent,row);}
        });
        let status=panel.status;look::status(w,parent,"Connection",move |w|w.get(status));
        button(w,parent,"Close remote Protein",move |w|w.set(open,false));
    });
}
