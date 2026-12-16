//! One monitor, temporary mode. The trial lives on Stage even if the
//! caller goes away. Neither readback nor a second command can extend it.
use super::*;
use crate::desktop_settings::StageSide;
use lince_stage::host::OutputMode;

pub(in crate::geist) fn handles(member:&str)->bool {
    member=="desktop-preferences/mode" || member.starts_with("desktop-mode/")
}

fn details(m:&OutputMode)->Value {
    json!({"width":m.width,"height":m.height,"refresh_mhz":m.refresh_mhz,
        "preferred":m.preferred,"current":m.current})
}

pub(in crate::geist) fn invoke(stage:&mut dyn StageSide,intent:Intent,session:bool,current:&Value)->Result<Value,String> {
    if !session {return Err("Display modes require Park".into());}
    let call=match &intent {
        Intent::Check(call)|Intent::Apply{call,..}=>call,
        _=>return Err("Choose a display mode operation".into()),
    };
    let ask=if call.member=="desktop-preferences/mode" {
        let Preferences::Mode{ask}=argument(call)? else {return Err("Choose a mode".into())};
        ask
    } else { argument(call)? };
    let name=match &ask {
        Mode::List{name}|Mode::Try{name,..}|Mode::Keep{name,..}|Mode::Revert{name,..}=>name.clone(),
    };
    let modes=stage.modes(&name)?;
    if modes.is_empty(){return Err("No display modes are available".into());}
    let next=match &ask {
        Mode::List{..}=>model::ModeAsk::List,
        Mode::Try{mode,..}=>{
            if !current["preview"].is_null() || !current["mode_preview"].is_null() {
                return Err("Resolve the current display preview first".into());
            }
            let (width,height,rate)=model::parse_mode(mode)?;
            let choice=modes.iter().filter(|m|m.width==width && m.height==height)
                .min_by_key(|m|rate.map_or(u32::MAX-m.refresh_mhz,|r|m.refresh_mhz.abs_diff(r)))
                .ok_or("Choose a mode offered by the display")?;
            if choice.current {return Err("The display already uses this mode".into());}
            model::ModeAsk::Try(mode.clone())
        }
        Mode::Keep{preview,..}|Mode::Revert{preview,..}=>{
            if current["mode_preview"]!=preview.as_str() || current["mode_output"]!=name {
                return Err("This display trial ended or changed".into());
            }
            if matches!(ask,Mode::Keep{..}) {model::ModeAsk::Keep} else {model::ModeAsk::Revert}
        }
    };
    let listed=modes.iter().map(details).collect::<Vec<_>>();
    let guard=json!(nucleus::json::sha256_hex(&(call,current,&listed)).map_err(|e|e.to_string())?);
    let Intent::Apply{ticket,guard:expected,expires_at_ms,..}=intent else {
        return Ok(json!({"guard":guard,"review":!matches!(next,model::ModeAsk::List)}));
    };
    if expected!=guard || nucleus::execution::now().timestamp_millis()>=expires_at_ms {
        return Err("The mode or decision changed".into());
    }
    let outcome=match next {
        model::ModeAsk::List=>json!({"modes":listed}),
        model::ModeAsk::Try(mode)=>{
            let (width,height,rate)=model::parse_mode(&mode)?;
            let applied=stage.try_mode(&name,width,height,rate)?;
            let preview=display::snapshot(stage)?["mode_preview"].clone();
            if preview.is_null(){return Err("The mode trial has ended".into());}
            json!({"mode":details(&applied),"preview":preview,
                "trial_ns":lince_stage::stage::input::MODE_TRIAL_NS})
        }
        model::ModeAsk::Keep if stage.keep_mode()=>json!({"kept":true}),
        model::ModeAsk::Revert if stage.revert_mode()?=>json!({"reverted":true}),
        _=>return Err("This display trial ended".into()),
    };
    Ok(json!({"owner":"desktop","ticket":ticket,"outcome":outcome}))
}
