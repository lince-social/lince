//! Insight's record, history and update actions. Record and history work
//! runs on the Cell runtime. Only the Information page owns update grants.
use super::*;
use crate::adapter::insight as adapter;
use lince_insight::{actions::{Control,InsightAction},information::Control as Row};
use std::sync::Weak;
mod updates;
pub(crate) use updates::install;

#[derive(serde::Deserialize,serde::Serialize,schemars::JsonSchema)]
#[serde(tag="op",rename_all="kebab-case",deny_unknown_fields)]
enum Action {
    CheckUpdates,
    AutomaticUpdates { on:bool },
    DownloadUpdate,
    SyncKeep { days:u32 },
    SyncHistory { on:bool },
    SyncClear,
    RecordControl { selection:RecordControl },
}

#[derive(serde::Deserialize,serde::Serialize,schemars::JsonSchema)]
#[serde(tag="op",rename_all="kebab-case",deny_unknown_fields)]
enum RecordControl {
    Quantity { record:String,index:u32 },
    Action { record:String,index:u32 },
}

#[derive(serde::Deserialize,serde::Serialize,schemars::JsonSchema)]
#[serde(tag="op",rename_all="kebab-case",deny_unknown_fields)]
enum Panel {
    Restart,
    ParkWaits,
    Download,
    Check,
    Automatic { on:bool },
    ChecksDisabled,
}

#[derive(serde::Deserialize,serde::Serialize,schemars::JsonSchema)]
#[serde(tag="op",rename_all="kebab-case",deny_unknown_fields)]
enum Update {
    Check,
    DownloadAndRestart,
    Automatic { on:bool },
}

pub(super) fn describe()->Value {
    json!({"insight":schemars::schema_for!(Action),
        "insight-control":schemars::schema_for!(RecordControl),
        "insight-panel":schemars::schema_for!(Panel),
        "insight-update":schemars::schema_for!(Update),
        "insight_address":"Local operator, no subject or part. Select the current Record control by UID and index. All update decisions require a one-time permission on the Information page, including checks that could install an update. Read park-waits and checks-disabled for visibility only."})
}

fn argument<T:serde::de::DeserializeOwned+serde::Serialize>(call:&Call)->Result<T,String> {
    if call.owner!="desktop" || call.version!=1 || !call.subject.is_empty() || !call.part.is_empty() {
        return Err("Choose the local Information service without a placement".into());
    }
    let (_,member)=call.member.split_once('/').ok_or("Choose an Insight action")?;
    let mut body=if call.args.is_null() {json!({})} else {call.args.clone()};
    let fields=body.as_object_mut().ok_or("Supply named Insight arguments")?;
    if fields.insert("op".into(),json!(member)).is_some() {
        return Err("The member selects the Insight action".into());
    }
    let value:T=serde_json::from_value(body.clone()).map_err(|_|"Check the Insight action and fields")?;
    if serde_json::to_value(&value).map_err(|e|e.to_string())?!=body {
        return Err("Unexpected Insight field".into());
    }
    Ok(value)
}

pub(super) fn background(intent:&Intent)->bool {
    let (Intent::Check(c)|Intent::Apply{call:c,..})=intent else {return false;};
    matches!(c.member.as_str(),"insight/sync-keep"|"insight/sync-history"|"insight/sync-clear"
        |"insight/record-control"|"insight-control/quantity"|"insight-control/action")
}

fn data_action(call:&Call)->Result<InsightAction,String> {
    let selection=if call.member.starts_with("insight-control/") {
        argument(call)?
    } else {
        match argument::<Action>(call)? {
            Action::SyncKeep{days}=>return Ok(InsightAction::SyncKeep{days}),
            Action::SyncHistory{on}=>return Ok(InsightAction::SyncHistory{on}),
            Action::SyncClear=>return Ok(InsightAction::SyncClear),
            Action::RecordControl{selection}=>selection,
            _=>return Err("Use the current Information page".into()),
        }
    };
    let (record,control)=match selection {
        RecordControl::Quantity{record,index}=>(record,Control::Quantity(index)),
        RecordControl::Action{record,index}=>(record,Control::Action(index)),
    };
    if !nucleus::valid_uid(&record,"r") {return Err("Choose a current Record UID".into());}
    Ok(InsightAction::RecordControl{record:record.into(),control})
}

pub(super) struct Service {
    engine:Weak<engine::Engine>,
    incarnation:String,
    revision:tokio::sync::Mutex<u64>,
}

impl Service {
    pub(super) fn new(engine:Weak<engine::Engine>)->Self {
        Self{engine,incarnation:Pid::generate().ulid(),
            revision:tokio::sync::Mutex::new(1)}
    }

    pub(super) async fn run(&self,intent:Intent)->Result<Value,String> {
        let (call,apply)=match intent {
            Intent::Check(c)=>(c,None),
            Intent::Apply{call,ticket,guard,expires_at_ms,..}=>(call,Some((ticket,guard,expires_at_ms))),
            _=>return Err("Choose a reviewed Insight action".into()),
        };
        let action=data_action(&call)?;
        let engine=self.engine.upgrade().ok_or("The local Cell closed")?;
        let mut revision=self.revision.try_lock().map_err(|_|"Insight is busy")?;
        let effect=adapter::prepare(&engine,&action).await?;
        let digest=nucleus::json::sha256_hex(&(&call,&self.incarnation,*revision,&effect))
            .map_err(|e|e.to_string())?;
        let Some((ticket,guard,expiry))=apply else {
            return Ok(json!({"guard":digest,"review":true}));
        };
        if guard!=digest || nucleus::execution::now().timestamp_millis()>=expiry {
            return Err("The history or declared Record control changed. Review it again.".into());
        }
        let next=revision.checked_add(1).ok_or("Refresh Insight")?;
        adapter::perform(&engine,effect).await?;
        *revision=next;
        Ok(json!({"owner":"desktop","ticket":ticket,"outcome":{
            "applied":true,"member":call.member,"revision":next}}))
    }
}

pub(super) fn handles(member:&str)->bool {
    member.starts_with("insight/") || member.starts_with("insight-panel/")
        || member.starts_with("insight-update/")
}

pub(super) fn read(w:&World,call:&Call,session:bool)->Result<Value,String> {
    let marker=match argument::<Panel>(call)? {
        Panel::ParkWaits=>Row::ParkWaits,
        Panel::ChecksDisabled=>Row::ChecksDisabled,
        _=>return Err("This row requires an operator decision".into()),
    };
    updates::marker(w,marker,session)
}

pub(super) fn invoke(w:&mut World,call:&Call,session:bool,apply:bool)->Result<Value,String> {
    let request=if call.member.starts_with("insight-panel/") {
        argument::<Panel>(call)?
    } else if call.member.starts_with("insight-update/") {
        match argument::<Update>(call)? {
            Update::Check=>Panel::Check,
            Update::DownloadAndRestart=>Panel::Download,
            Update::Automatic{on}=>Panel::Automatic{on},
        }
    } else {
        match argument::<Action>(call)? {
            Action::CheckUpdates=>Panel::Check,
            Action::AutomaticUpdates{on}=>Panel::Automatic{on},
            Action::DownloadUpdate=>Panel::Download,
            _=>return Err("Use the attached Insight service".into()),
        }
    };
    let (row,on)=match request {
        Panel::Restart=>(Row::Restart,None),
        Panel::Download=>(Row::Download,None),
        Panel::Automatic{on}=>(Row::Automatic,Some(on)),
        Panel::Check=>(Row::Check,None),
        Panel::ChecksDisabled|Panel::ParkWaits=>return Err("This Information row is display only".into()),
    };
    updates::invoke(w,call,session,row,on,apply)
}
