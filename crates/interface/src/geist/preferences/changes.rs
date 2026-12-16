use super::*;
use lince_desktop_settings::state::Kept;
use std::collections::BTreeSet;

// Validate the same representation as a human edit. A lossy round trip
// would allow different values through a direct and a mounted request.
fn checked<T:NativeSetting>(value:T)->Result<T,String> {
    let native=T::of(&value.draft())?;
    if native!=value {return Err("Use the canonical desktop setting value".into());}
    Ok(native)
}

fn stamp<T:NativeSetting>(w:&World,kept:&Kept<T>)->Result<Value,String> {
    let old=w.peek(kept.saved).ok_or("The setting row was replaced")?.draft();
    let draft=kept.form.peek(w);
    Ok(json!([old.texts,old.flags,draft.texts,draft.flags]))
}

pub(super) fn resolve(w:&World,owner:&Owner,call:&Call,session:bool)->Result<(Change,Value),String> {
    use Preferences as P;
    let shared=owner.editor.shared();
    let input=if call.member.starts_with("desktop-opening/") {
        P::Opening{ask:argument(call)?}
    } else {argument(call)?};
    if !session && matches!(input,P::Tablet{..}|P::ForgetTablet{..}|P::Display{..}) {
        return Err("Device and display settings require Park".into());
    }
    Ok(match input {
        P::Focus{click,pointer_follow,warp}=>(
            Change::Focus(checked(model::Focus{click,pointer_follow,warp})?),stamp(w,&shared.focus)?),
        P::Keyboard{layout,variant,options,repeat_rate,repeat_delay_ms}=>{
            let k=checked(model::Keyboard{layout,variant,options,repeat_rate,repeat_delay_ms})?;
            lince_wire::input::KeyboardSettings{layout:k.layout.clone(),variant:k.variant.clone(),
                options:k.options.clone(),repeat_rate,repeat_delay_ms}.validate()?;
            (Change::Keyboard(k),stamp(w,&shared.keyboard)?)
        }
        P::Pointer{tap,natural_scroll,left_handed,acceleration}=>(
            Change::Pointer(checked(model::Pointer{tap,natural_scroll,left_handed,acceleration})?),
            stamp(w,&shared.pointer)?),
        P::Overview{hover_delay_ms,edge_scroll}=>(
            Change::Overview(checked(model::Overview{hover_delay_ms,edge_scroll})?),stamp(w,&shared.overview)?),
        P::Gestures{enabled,sensitivity,threshold}=>(
            Change::Gestures(checked(model::Gestures{enabled,sensitivity,threshold})?),stamp(w,&shared.gestures)?),
        P::Tablet{device,output,calibration,buttons}=>{
            let previous=shared.tablets.get(&device);
            if previous.is_none() && !w.peek(shared.devices).flatten().unwrap_or_default().iter()
                .any(|d|&*d.identity==device) {
                return Err("Choose a saved or connected device".into());
            }
            let mapped=lince_wire::input::AbsolutePreference {
                output:output.clone(),calibration,buttons:buttons.iter().copied().collect(),
            };
            if mapped.buttons.len()!=buttons.len(){return Err("Choose one mapping per button".into());}
            lince_wire::input::validate_absolute(&[(device.clone(),mapped)].into())?;
            let value=checked(model::Tablet{device,output,calibration,buttons})?;
            (Change::Tablet(value),previous.map(|row|stamp(w,&row)).transpose()?.unwrap_or(Value::Null))
        }
        P::ForgetTablet{device}=>{
            let old=shared.tablets.get(&device).ok_or("The device has no saved preference")?;
            (Change::ForgetTablet(device),stamp(w,&old)?)
        }
        P::Display{name,scale,position,adaptive_sync,magnification}=>{
            let previous=shared.displays.get(&name).ok_or("Choose a saved or connected display")?;
            let choice=checked(model::DisplayChoice{scale,position,adaptive_sync,magnification})?;
            (Change::Display{name:name.into(),choice},stamp(w,&previous)?)
        }
        P::Program{id}=>pending::verify(w,owner,&id,false)?,
        P::External{id}=>pending::verify(w,owner,&id,true)?,
        P::Reload=>(Change::Reload,read(w)),
        P::Opening{ask}=>opening(w,owner,session,ask)?,
        P::Mode{..}|P::Arrangement{..}=>return Err("Request live display changes on Stage".into()),
    })
}

fn opening(w:&World,owner:&Owner,session:bool,input:Opening)->Result<(Change,Value),String> {
    use rules::{Ask,RuleState};
    let state=&owner.editor.shared().opening;
    let rules=w.peek(state.rules).ok_or("The opening rules editor is unavailable")?;
    let revision=|uid:&str|rules.listed.iter().chain(&rules.unlisted).find(|r|&*r.uid==uid)
        .and_then(|r|match &r.state {RuleState::Rule{revision,..}=>Some(*revision),_=>None})
        .ok_or_else(||"Choose a loaded opening rule".to_owned());
    if !session && matches!(input,Opening::Probe|Opening::Reapply) {
        return Err("Application windows require Park".into());
    }
    let ask=match input {
        Opening::SaveOrder{order}=>{
            let mut seen=BTreeSet::new();
            for id in &order {
                revision(id)?;
                if !seen.insert(id){return Err("List each opening rule once".into());}
            }
            Ask::SaveOrder(order.into_iter().map(Arc::from).collect())
        }
        Opening::ReloadOrder=>Ask::ReloadOrder,
        Opening::Refresh=>Ask::Refresh,
        Opening::Enable{uid,enabled}=>{
            revision(&uid)?.checked_add(1).ok_or("The rule revision is exhausted")?;
            Ask::Enable{uid:uid.into(),enabled}
        }
        Opening::OpenRecord{uid}=>{
            revision(&uid)?;
            Ask::OpenRecord(uid.into())
        }
        Opening::Save{uid,name,base,enabled,match_all,conditions,workspace,output,width,height,floating,maximized,focus}=>{
            if w.peek(state.editor.pending)!=Some(false) || uid.as_deref().map(revision).transpose()?.unwrap_or(0)!=base
                || uid.is_none() && name.trim().is_empty() {
                return Err("Use the current revision or give the new rule a name".into());
            }
            let dimension=|text:Option<String>|rules::Dimension::parse(text.as_deref().unwrap_or(""));
            let preferences=rules::Preferences{workspace,output,width:dimension(width)?,height:dimension(height)?,
                floating,maximized,focus};
            preferences.check()?;
            let rule=rules::Rule{enabled,match_all,preferences,conditions:conditions.into_iter()
                .map(|(property,value)|rules::Condition{property,value}).collect()};
            crate::desktop_settings::validate_rule(&rule,base)?;
            Ask::Save{uid:uid.map(Arc::from),name,base,rule}
        }
        Opening::Probe=>Ask::Probe,
        Opening::Reapply=>Ask::Reapply,
        Opening::Choices=>Ask::Choices,
    };
    let selection=if matches!(ask,Ask::Reapply|Ask::Probe) {
        let model=workspace::model(w)?;
        let windows=w.peek(model.selection_windows).unwrap_or_default();
        if windows.is_empty(){return Err("Select an application window first".into());}
        windows.iter().map(|id|presentation::uid(w,*id).ok_or("The selected window closed"))
            .collect::<Result<Vec<_>,_>>()?
    } else {Vec::new()};
    Ok((Change::Opening(ask),json!([read(w)["rules"],selection,w.peek(state.order)])))
}
