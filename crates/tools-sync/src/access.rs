//! User, standing, permission and Role policy editors.
use super::*;
use serde_json::json;
pub struct Command(pub Value);
fn send(p:&Rc<Panel>,w:&mut W,v:Value){p.send(w,Request::Access(Command(v)));}
pub(super) fn mount(p:&Rc<Panel>,w:&mut W,root:Node){
    title(w,root,"Access Control");
    let selected=w.signal(None::<Value>);
    let role_name=field(w,root,"New Role","",128);
    let panel=p.clone();button(w,root,"Create Role",move|w|{let name=value(w,role_name);send(&panel,w,json!({"action":"create-role","name":name}));});
    button(w,root,"Create user",move|w|w.set(selected,Some(json!({"kind":"new"}))));
    let catalog=Rc::new(RefCell::new(Vec::new()));let seen=catalog.clone();
    p.watch(w,Page::Access,move|w,data|{
        let entries=data.as_array().cloned().unwrap_or_default();seen.replace(entries.clone());
        for row in entries{
            match string(&row,"kind"){
                "role"|"person"|"user"=>{let label=row["name"].as_str().or(row["head"].as_str()).unwrap_or("Person").to_owned();button(w,root,&label,move|w|w.set(selected,Some(row.clone())));}
                "permission_catalog"=>{},_=>info(w,root,&row),
            }
        }
    });
    let p=p.clone();w.effect(move|w|{
        let Some(row)=w.get(selected)else{return};let role=string(&row,"name").to_owned();
        button(w,root,"Close details",move|w|w.set(selected,None));
        if row["kind"]=="role"{
            let id=row["id"].as_str().and_then(|v|v.parse::<i64>().ok()).or_else(||row["id"].as_i64()).unwrap_or(0);let rev=row["revision"].as_i64().unwrap_or(0);
            let name=field(w,root,"Role name",&role,128);let panel=p.clone();button(w,root,"Rename Role",move|w|{let name=value(w,name);send(&panel,w,json!({"action":"rename-role","role":id,"name":name,"expected_revision":rev}));});
            let existing=row.get("policy").filter(|v|v.is_object()).cloned().unwrap_or_else(||json!({"read":{"all":[]},"grants":[]}));
            let policy=field(w,root,"Read selectors, write grants and assertion rules",&pretty(&existing),65536);
            super::policy::controls(w,root,policy,false,p.status);
            let policy_rev=row["policy_revision"].as_i64().unwrap_or(0);
            let panel=p.clone();let r=role.clone();button(w,root,"Save Role policy",move|w|match serde_json::from_str::<Value>(&value(w,policy)){Ok(v)=>send(&panel,w,json!({"action":"set-role-policy","role":r,"policy":v,"expected_revision":policy_rev})),Err(e)=>w.set(panel.status,e.to_string().into())});
            for entry in catalog.borrow().iter().filter(|r|r["kind"]=="permission_catalog"){
                for permission in rows(entry,"keys").iter().filter_map(Value::as_str){
                    let granted=rows(&row,"permissions").iter().any(|v|v==permission);
                    let panel=p.clone();let permission=permission.to_owned();let r=role.clone();button(w,root,&format!("{} {permission}",if granted{"Revoke"}else{"Grant"}),move|w|send(&panel,w,json!({"action":if granted{"revoke-permission"}else{"grant-permission"},"role":r,"permission":permission})));
                }
            }
            let panel=p.clone();let confirm=toggle(w,root,"Confirm Role deletion",false);button(w,root,"Delete Role",move|w|if w.get(confirm){send(&panel,w,json!({"action":"delete-role","role":id,"expected_revision":rev}));});
            return;
        }
        let create=row["kind"]=="new";let uid=row["uid"].as_str().or(row["id"].as_str()).unwrap_or("").to_owned();
        info(w,root,&row["effective_permissions"]);let username=field(w,root,"Username",string(&row,"username"),256);let name=field(w,root,"Name",string(&row,"name"),500);let password=secret(w,root,"Password");
        let roles:Vec<_>=catalog.borrow().iter().filter(|r|r["kind"]=="role").map(|r|{let role=string(r,"name");(role.to_owned(),toggle(w,root,role,rows(&row,"roles").iter().any(|v|v==role)))}).collect();
        let panel=p.clone();let user=uid.clone();let assigned=roles.clone();
        if create||row["has_credentials"]==true{button(w,root,if create{"Create account"}else{"Update account"},move|w|{
            let username=value(w,username);let name=value(w,name);let pw=value(w,password);w.set_field_text(password,"");
            let v=if create{let chosen:Vec<_>=assigned.iter().filter(|(_,s)|w.get(*s)).collect();if chosen.len()!=1{w.set(panel.status,"Choose one initial Role".into());return;}json!({"action":"create-user","username":username,"name":name,"password":pw,"role":chosen[0].0})}
            else{json!({"action":"update-user","user":user,"username":username,"name":name,"password":pw})};send(&panel,w,v);
        });}else{note(w,root,"This Actor signs in through an Organ grant.");}
        if !create{
            let panel=p.clone();let id=uid.clone();let rev=row["access_revision"].as_i64().unwrap_or(0);
            button(w,root,"Save assigned Roles",move|w|{let roles:Vec<_>=roles.iter().filter(|(_,s)|w.get(*s)).map(|(r,_)|r).collect();send(&panel,w,json!({"action":"assign-roles","person":id,"roles":roles,"expected_revision":rev}));});
            let record=field(w,root,"Inspect authority for Record","",128);let id=uid.clone();let panel=p.clone();let result=w.signal(Arc::<str>::from(""));
            button(w,root,"Inspect effective authority",move|w|{if !w.operation_allowed("inspect access"){return;}let item=panel.item;let uid=value(w,record);panel.call(w,Request::Access(Command(json!({"action":"inspect-record-authority","person":id,"record_uid":uid}))),move|w,v|if w.rt.signal_alive(result.id){w.set(result,pretty(v).into());let preview=v.get("authority").unwrap_or(v);if preview["read"]==true && preview["update_properties"].as_array().is_some_and(Vec::is_empty){w.report_operation(item,"inspect access");}});});
            look::status(w,root,"Effective authority",move|w|w.get(result));
            let reason=field(w,root,"Standing note","",1024);let active=row["active"]==false;
            let confirm=toggle(w,root,if active{"Confirm restoration"}else{"Confirm soft deletion"},false);
            let panel=p.clone();button(w,root,if active{"Restore access"}else{"Soft-delete this user"},move|w|if w.get(confirm){
                let text=value(w,reason);send(&panel,w,json!({"action":"set-person-standing","person":uid,"active":active,"note":Some(text).filter(|s|!active&&!s.is_empty())}));
            });
        }
    });
}
