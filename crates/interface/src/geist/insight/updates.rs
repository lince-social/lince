//! The queue owns no update authority. A protected Information page can
//! reserve one matching operation for the current release and session.
use super::*;
use cell::information::{Information,InformationChannel,UpdatePhase};
use lince_content::reactive::ScopeId;
use lince_insight::information::{self,PrepareUpdate};
use std::{cell::RefCell,time::Instant};

struct Grant {
    id:String,
    row:Row,
    scope:ScopeId,
    expires:Instant,
    state:Information,
}

struct Host {
    channel:InformationChannel,
    session:bool,
    grant:RefCell<Option<Grant>>,
}

pub(crate) fn install(w:&mut World,channel:InformationChannel,session:bool) {
    let host=Rc::new(Host{channel,session,grant:RefCell::new(None)});
    let weak=Rc::downgrade(&host);
    w.set_ext(host);
    w.set_ext(Rc::new(PrepareUpdate(Rc::new(move |w,choice,seen|{
        let host=weak.upgrade().ok_or("The Information service was replaced")?;
        host.grant.take();
        let Some(row)=choice else {return Ok(());};
        let state=host.channel.state.borrow().clone();
        if &adapter::info(&state)!=seen || !eligible(&state,row,host.session) {
            return Err("Refresh this page and check the selected update".into());
        }
        let id=Pid::generate().ulid();
        host.grant.replace(Some(Grant{id:id.clone(),scope:w.current_scope(),row,
            state,expires:Instant::now()+Duration::from_secs(60)}));
        let weak=Rc::downgrade(&host);
        w.within(w.rt.root(),|w|w.after(60_000_000_000,move |_|{
            if let Some(host)=weak.upgrade() {
                let mut held=host.grant.borrow_mut();
                if held.as_ref().is_some_and(|g|g.id==id) {held.take();}
            }
        }));
        Ok(())
    }))));
}

fn eligible(state:&Information,row:Row,session:bool)->bool {
    let phase=match row {
        Row::Restart=>UpdatePhase::ReadyToRestart,
        Row::Check|Row::Automatic|Row::Download=>UpdatePhase::Idle,
        Row::ParkWaits|Row::ChecksDisabled=>return false,
    };
    state.phase==phase && information::controls(&adapter::info(state),session).contains(&row)
}

pub(super) fn marker(w:&World,row:Row,session:bool)->Result<Value,String> {
    let host=w.ext::<Host>().ok_or("The Information service is unavailable")?;
    if host.session!=session {return Err("The current desktop changed".into());}
    let info=adapter::info(&host.channel.state.borrow());
    Ok(json!({"visible":information::controls(&info,session).contains(&row)}))
}

pub(super) fn invoke(w:&mut World,call:&Call,session:bool,row:Row,on:Option<bool>,apply:bool)
    ->Result<Value,String> {
    let host=w.ext::<Host>().ok_or("Use the current Information service")?;
    if host.session!=session || w.gated() || w.has_live_modal() {
        return Err("Return to the available local desktop".into());
    }
    let slot=host.grant.borrow();
    let grant=slot.as_ref().ok_or("Allow the exact operation once on the Information page")?;
    if grant.row!=row || !w.rt.scope_alive(grant.scope) || Instant::now()>=grant.expires
        || *host.channel.state.borrow()!=grant.state || !eligible(&grant.state,row,session)
        || (row==Row::Automatic && on!=Some(!grant.state.automatic)) {
        return Err("The update or its permission changed".into());
    }
    if !apply {
        let guard=nucleus::json::sha256_hex(&(call,&grant.id)).map_err(|e|e.to_string())?;
        return Ok(json!({"guard":guard,"review":true}));
    }
    drop(slot);
    let grant=host.grant.take().ok_or("Update permission withdrawn")?;
    let action=match row {
        Row::Restart=>{
            let restart=w.rt.event_name(information::RESTART_FOR_UPDATE);
            w.emit(grant.scope,restart,Rc::new(()));
            return Ok(json!({"restart_requested":true}));
        }
        Row::Download=>InsightAction::DownloadUpdate,
        Row::Check=>InsightAction::CheckUpdates,
        Row::Automatic=>InsightAction::AutomaticUpdates{on:!grant.state.automatic},
        Row::ParkWaits|Row::ChecksDisabled=>return Err("This is a status line".into()),
    };
    let command=adapter::update_command(&action).ok_or("Choose an update action")?;
    host.channel.request_reviewed(command,&grant.state,grant.expires)?;
    Ok(json!({"queued":true,"member":call.member}))
}
