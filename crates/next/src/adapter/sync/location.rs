use super::*;
use nucleus::location::{self,Invitation};
use ui::location::Command;
pub(super) async fn execute(cell:&CellRuntime,cmd:Command,practice:bool)->Result<Value,String>{
    let request=match cmd{
        Command::Saved(v)=>return act(cell,Action::SavedLocation{request:serde_json::from_value(v).map_err(strerr)?}).await,
        Command::Authenticate{node,record,person,username,password}=>{
            let who=cell.authenticate_location_device(&node,&record,&person,None,username,password).await?;return Ok(json!({"person":who}));
        }
        Command::Reference{reference,person}=>{
            let invitation=Invitation::parse(&reference)?;let who=if let Some(g)=&invitation.grant{if !person.is_empty()&&person!=g.recipient{return Err("This invitation belongs to another Person".into());}g.recipient.clone()}else{person};
            let v=act(cell,Action::Location{request:location::Command::ObserveInvitation{person:who.clone(),invitation:invitation.clone()}}).await?;
            return Ok(json!({"view":v,"person":who,"record":invitation.record_uid,"authority":invitation.authority_node_id,"invitation":invitation.grant.map(|_|reference)}));
        }
        Command::Live(v)=>serde_json::from_value(v).map_err(strerr)?,
        Command::Publish{person,record,session,sequence,lat,lon}=>location::Command::Publish{person,record_uid:record,session_uid:session,fix:location::Fix{latitude:lat,longitude:lon,sequence,captured_at_ms:nucleus::execution::now().timestamp_millis(),capture_age_ms:0,accuracy_metres:None}},
    };
    if practice&&matches!(&request,location::Command::Configure{settings}|location::Command::Handover{settings,..} if settings.source_kind==location::SourceKind::Device){return Err("Choose a manual location source in a practice Cell".into());}
    let preview=if let location::Command::PrepareInvitation{person,recipient,record_uid,duration_seconds,radius_metres}=&request{Some((person.clone(),recipient.clone(),record_uid.clone(),*duration_seconds,*radius_metres))}else{None};
    let sent=std::time::Instant::now();
    let mut result=act(cell,Action::Location{request}).await?;
    if let Some((issuer,recipient,record,seconds,radius))=preview{
        let invite:Invitation=serde_json::from_value(result["invitation"].clone()).map_err(strerr)?;invite.validate()?;
        if invite.record_uid!=record || invite.grant.as_ref().is_none_or(|g|g.issuer!=issuer||g.recipient!=recipient||g.radius_metres!=radius){return Err("Location invitation did not match the reviewed scope".into());}
        let ms=result["remaining_millis"].as_u64().filter(|ms|*ms<=u64::from(seconds)*1000).ok_or("Invalid invitation lifetime")?.saturating_sub(sent.elapsed().as_millis() as u64);
        if ms==0{return Err("Location invitation expired".into());}result["remaining_millis"]=json!(ms);result["reference"]=json!(invite.reference()?);
    }
    Ok(result)
}
