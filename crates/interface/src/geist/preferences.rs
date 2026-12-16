//! Desktop settings share the editor's validation, storage and callbacks.
//! The desktop host alone manages active mode and arrangement previews.
use super::*;
use lince_desktop_settings::{
    Desktop as Editor,
    model::{self,Change,Setting as NativeSetting},
    opening::model as rules,
};
use std::cell::{Cell,RefCell};
mod changes;
pub(super) mod mode;
mod pending;

#[derive(schemars::JsonSchema,serde::Deserialize)]
#[serde(tag="op",rename_all="kebab-case",deny_unknown_fields)]
enum Preferences {
    Focus {click:bool,pointer_follow:bool,warp:bool},
    Keyboard {layout:String,variant:String,options:String,repeat_rate:u32,repeat_delay_ms:u32},
    Pointer {tap:Option<bool>,natural_scroll:Option<bool>,left_handed:Option<bool>,acceleration:Option<f64>},
    Overview {hover_delay_ms:u32,edge_scroll:u32},
    Gestures {enabled:bool,sensitivity:u32,threshold:u32},
    Tablet {device:String,output:Option<String>,calibration:Option<[f32;6]>,buttons:Vec<(u32,u32)>},
    ForgetTablet {device:String},
    External {id:String},
    Program {id:String},
    Display {name:String,scale:Option<f32>,position:Option<[i32;2]>,adaptive_sync:Option<bool>,
        magnification:Option<f32>},
    Mode {ask:Mode},
    Arrangement {action:display::Operation},
    Opening {ask:Opening},
    Reload,
}

#[derive(schemars::JsonSchema,serde::Deserialize)]
#[serde(tag="op",rename_all="kebab-case",deny_unknown_fields)]
enum Opening {
    SaveOrder {order:Vec<String>},
    ReloadOrder,
    Refresh,
    Enable {uid:String,enabled:bool},
    OpenRecord {uid:String},
    Save {uid:Option<String>,name:String,base:u64,enabled:bool,match_all:bool,
        conditions:Vec<(u8,String)>,workspace:Option<u64>,output:Option<String>,
        width:Option<String>,height:Option<String>,floating:Option<bool>,maximized:Option<bool>,focus:Option<bool>},
    Probe,
    Reapply,
    Choices,
}

#[derive(schemars::JsonSchema,serde::Deserialize)]
#[serde(tag="op",rename_all="kebab-case",deny_unknown_fields)]
enum Mode {
    List {name:String},
    Try {name:String,mode:String},
    Keep {name:String,preview:String},
    Revert {name:String,preview:String},
}

#[derive(schemars::JsonSchema,serde::Deserialize)]
#[serde(tag="op",rename_all="kebab-case",deny_unknown_fields)]
enum Session {
    RevokeAutomation,
    StopCapture {session:u64,client:u64},
}

pub(super) fn describe()->Value {
    json!({
        "desktop-preferences":schemars::schema_for!(Preferences),
        "desktop-opening":schemars::schema_for!(Opening),
        "desktop-mode":schemars::schema_for!(Mode),
        "desktop-session":schemars::schema_for!(Session),
        "preferences_address":"Use no placement or part. Read workspace.desktop_preferences for device, program, rule and capture IDs. Prepare a command edit locally in its protected row before requesting program or external. Use display.mode_preview for the separate Keep or Revert decision.",
    })
}

pub(super) fn argument<T:serde::de::DeserializeOwned>(call:&Call)->Result<T,String> {
    let (_,name)=call.member.split_once('/').ok_or("Choose a desktop setting")?;
    let mut object=if call.args.is_null(){json!({})}else{call.args.clone()};
    let fields=object.as_object_mut().ok_or("Supply named desktop fields")?;
    if fields.insert("op".into(),json!(name)).is_some() {
        return Err("The setting is fixed by the member".into());
    }
    serde_json::from_value(object).map_err(|_|"Check the desktop setting and its fields".into())
}

pub(super) fn arrangement(call:&Call)->Result<display::Operation,String> {
    let Preferences::Arrangement{action}=argument(call)? else {return Err("Choose a display arrangement".into())};
    Ok(action)
}

struct Owner {
    editor:Editor,
    key:String,
    revision:Cell<u64>,
    prepared:RefCell<Option<pending::Prepared>>,
}

pub(crate) fn install(w:&mut World,editor:&Editor) {
    let owner=Rc::new(Owner {
        editor:editor.clone(),key:Pid::generate().ulid(),revision:Cell::new(1),prepared:RefCell::default(),
    });
    pending::install(w,&owner);
    w.set_ext(owner);
}

pub(super) fn read(w:&World)->Value {
    let Some(owner)=w.ext::<Owner>() else {return Value::Null};
    let shared=owner.editor.shared();
    let ids=|s:&str|s.to_owned();
    let mut rules=Vec::new();
    if let Some(current)=w.peek(shared.opening.rules) {
        for (listed,items) in [(true,current.listed),(false,current.unlisted)] {
            for rule in items {
                let revision=match rule.state {rules::RuleState::Rule{revision,..}=>Some(revision),_=>None};
                rules.push(json!({"uid":rule.uid,"listed":listed,"revision":revision}));
            }
        }
    }
    let captures=crate::media::capture::sessions(w).into_iter()
        .map(|s|json!({"session":s.id,"client":s.client})).collect::<Vec<_>>();
    json!({
        "external":w.peek(shared.external_rows).unwrap_or_default().iter().map(|r|ids(&r.id)).collect::<Vec<_>>(),
        "programs":w.peek(shared.program_rows).unwrap_or_default().iter().map(|r|ids(&r.id)).collect::<Vec<_>>(),
        "displays":w.peek(shared.display_rows).unwrap_or_default().iter().map(|r|ids(&r.name)).collect::<Vec<_>>(),
        "devices":w.peek(shared.devices).flatten().unwrap_or_default().iter().map(|d|ids(&d.identity)).collect::<Vec<_>>(),
        "captures":captures,"rules":rules,"automation":w.ext::<lince_component_hosts::ParkAutomation>().is_some(),
    })
}

pub(super) fn handles(member:&str)->bool {
    member.starts_with("desktop-preferences/") || member.starts_with("desktop-opening/")
        || member.starts_with("desktop-session/")
}

pub(super) fn invoke(w:&mut World,call:&Call,session:bool,apply:bool)->Result<Value,String> {
    if call.owner!="desktop" || call.version!=1 || !call.subject.is_empty() || !call.part.is_empty()
        || w.gated() || w.has_live_modal() {
        return Err("Use the available desktop without selecting a placement".into());
    }
    let owner=w.ext::<Owner>().ok_or("Desktop settings are unavailable")?;
    let revision=owner.revision.get();
    let next=revision.checked_add(1).ok_or("Reload desktop settings")?;
    let (stamp,send)=if call.member.starts_with("desktop-session/") {
        if !session {return Err("Session management requires Park".into());}
        session_change(w,argument(call)?)?
    } else {
        let (change,stamp)=changes::resolve(w,&owner,call,session)?;
        let private=matches!(change,Change::Program{..}|Change::External{..});
        let editor=owner.editor.clone();
        let send:SendChange=Box::new(move |w| {
            if private {w.ext::<Owner>().unwrap().prepared.take();}
            editor.shared().send(w,change);
            Ok(())
        });
        (stamp,send)
    };
    if !apply {
        let guard=nucleus::json::sha256_hex(&(call,&owner.key,revision,stamp))
            .map_err(|e|e.to_string())?;
        return Ok(json!({"guard":guard,"review":true}));
    }
    owner.revision.set(next);
    send(w)?;
    Ok(json!({"queued":true,"revision":next,"member":call.member}))
}

type SendChange=Box<dyn FnOnce(&mut World)->Result<(),String>>;

fn session_change(w:&World,request:Session)->Result<(Value,SendChange),String> {
    match request {
        Session::RevokeAutomation=>{
            let link=w.ext::<lince_component_hosts::ParkAutomation>().ok_or("No automation host")?;
            let status=w.peek(link.status).ok_or("The automation host closed")?;
            Ok((json!(status),Box::new(move |_|{(link.revoke)();Ok(())})))
        }
        Session::StopCapture{session,client}=>{
            let target=crate::media::capture::sessions(w).into_iter()
                .find(|s|s.id==session && s.client==client).ok_or("The capture session ended")?;
            let stop=w.ext::<crate::media::capture::Stop>().ok_or("Capture controls are unavailable")?;
            let stamp=json!([target.id,target.client,target.label]);
            Ok((stamp,Box::new(move |w|stop.send(w,target))))
        }
    }
}
