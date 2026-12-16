//! The display owner runs on Stage. A gesture or a proposal can ask for
//! a preview. Only a separate, reviewed confirmation of that trial can keep it.
use super::*;
use crate::desktop_settings::{StageSide, arrangement::{self, Effect}};
use lince_desktop_settings::model::{DisplayAction, DisplayChoice, Head, Trial, Turn};
use lince_stage::host::magnify::QuarterTurn;

#[derive(schemars::JsonSchema, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Change {
    name: String,
    enabled: Option<bool>,
    mode: Option<String>,
    scale: Option<f32>,
    position: Option<[i32;2]>,
    #[serde(default)]
    automatic_position: bool,
    adaptive_sync: Option<bool>,
    quarter_turns: Option<u8>,
}

#[derive(schemars::JsonSchema, serde::Deserialize)]
#[serde(tag="op", rename_all="kebab-case", deny_unknown_fields)]
pub(super) enum Operation {
    Identify,
    Test { heads: Vec<Change> },
    Preview { heads: Vec<Change> },
    Keep { preview: String },
    Revert { preview: String },
}

pub(super) fn describe() -> Value {
    json!(schemars::schema_for!(Operation))
}

pub(super) fn handles(intent: &Intent) -> bool {
    match intent {
        Intent::Read(call) => call.member == "display",
        Intent::Check(call) | Intent::Apply{call,..} => call.member.starts_with("display/")
            || call.member=="desktop-preferences/arrangement" || preferences::mode::handles(&call.member),
        _ => false,
    }
}

fn turns(turn:QuarterTurn) -> u8 {
    match turn {
        QuarterTurn::Normal => 0,
        QuarterTurn::Clockwise90 => 1,
        QuarterTurn::UpsideDown => 2,
        QuarterTurn::Clockwise270 => 3,
    }
}

pub(super) fn snapshot(stage:&dyn StageSide) -> Result<Value,String> {
    let heads:Vec<_> = stage.outputs().iter().enumerate().map(|(i,output)| {
        let state = stage.display_state(i);
        json!({"name":output.name,"width":output.width,"height":output.height,
            "refresh_mhz":output.refresh_mhz,"scale":state.map_or(output.scale,|s|s.scale),
            "enabled":state.map(|s|s.enabled),"position":state.and_then(|s|s.position),
            "adaptive_sync":state.map(|s|s.adaptive_sync),
            "adaptive_sync_capable":state.map(|s|s.adaptive_sync_capable),
            "quarter_turns":state.map(|s|turns(s.rotation))})
    }).collect();
    let preview = stage.confirmable_arrangement().map(|deadline|
        nucleus::json::sha256_hex(&("display.preview/1",deadline,&heads))
    ).transpose().map_err(|e| e.to_string())?;
    let (mode_preview,mode_output)=if let Some((index,generation,deadline))=stage.confirmable_mode() {
        let name=heads.get(index).ok_or("The display was disconnected")?["name"].clone();
        let key=nucleus::json::sha256_hex(&("display.mode/1",&name,index,generation,deadline))
            .map_err(|e|e.to_string())?;
        (json!(key),name)
    } else {(Value::Null,Value::Null)};
    Ok(json!({"heads":heads,"preview":preview,"mode_preview":mode_preview,"mode_output":mode_output}))
}

fn heads(stage:&dyn StageSide, changes:Vec<Change>) -> Result<Vec<Head>,String> {
    let outputs = stage.outputs();
    if changes.is_empty() || changes.len() > outputs.len() {
        return Err("Choose connected displays".into());
    }
    changes.into_iter().map(|change| {
        let mut choices = outputs.iter().enumerate().filter(|(_,d)| d.name == change.name);
        let (i,output) = choices.next().ok_or("This display is no longer connected")?;
        let state = stage.display_state(i).ok_or("Use a Park session to configure displays")?;
        if choices.next().is_some() || change.name.is_empty() || change.name.len() > 256
            || change.name.chars().any(char::is_control) || change.quarter_turns.is_some_and(|r|r>3)
            || change.automatic_position && change.position.is_some()
            || change.scale.is_some_and(|s|!(0.5..=4.).contains(&s)) {
            return Err("Check the display name, rotation, position and scale".into());
        }
        let mode = change.mode.unwrap_or_default();
        if !mode.is_empty() { lince_desktop_settings::model::parse_mode(&mode)?; }
        Ok(Head {
            name:output.name.as_str().into(),
            choice:DisplayChoice {
                scale:Some(change.scale.unwrap_or(state.scale)),
                position:if change.automatic_position {None} else {change.position.or(state.position)},
                adaptive_sync:Some(change.adaptive_sync.unwrap_or(state.adaptive_sync)),
                magnification:None,
            },
            trial:Trial { mode, off:!change.enabled.unwrap_or(state.enabled),
                turn:Turn::at(change.quarter_turns.unwrap_or_else(||turns(state.rotation))) },
        })
    }).collect()
}

fn requested(stage:&dyn StageSide, call:&Call, current:&Value) -> Result<DisplayAction,String> {
    let action:Operation=if call.member=="desktop-preferences/arrangement" {
        preferences::arrangement(call)?
    } else {
        if !call.member.starts_with("display/") {return Err("Select a display operation".into());}
        preferences::argument(call)?
    };
    if let Operation::Keep{preview} | Operation::Revert{preview} = &action
        && current["preview"].as_str() != Some(preview.as_str()) {
        return Err("This preview ended or the display arrangement changed".into());
    }
    Ok(match action {
        Operation::Identify => DisplayAction::Identify,
        Operation::Test{heads:items} => DisplayAction::Test(heads(stage,items)?),
        Operation::Preview{heads:items} => DisplayAction::Preview(heads(stage,items)?),
        Operation::Keep{..} => DisplayAction::Keep,
        Operation::Revert{..} => DisplayAction::Revert,
    })
}

/// Called on Stage, including for a second validation just before commit.
pub(super) fn invoke(stage:&mut dyn StageSide, intent:Intent, session:bool)
    -> Result<(Value,Option<Effect>),String> {
    let call = match &intent {
        Intent::Read(c) | Intent::Check(c) | Intent::Apply{call:c,..} => c,
        _ => return Err("Choose a display request".into()),
    };
    if call.owner != "desktop" || call.version != 1 || !call.part.is_empty() || !call.subject.is_empty() {
        return Err("Refresh the display configuration".into());
    }
    let current = snapshot(stage)?;
    if matches!(intent,Intent::Read(_)) {
        if call.member != "display" || !call.args.is_null() { return Err("Choose a display reading".into()); }
        return Ok((current,None));
    }
    if preferences::mode::handles(&call.member) {
        return preferences::mode::invoke(stage,intent,session,&current).map(|v|(v,None));
    }
    let action = requested(stage,call,&current)?;
    if !session && !matches!(action,DisplayAction::Identify) {
        return Err("This display configuration needs a Park session".into());
    }
    let guard = json!(nucleus::json::sha256_hex(&(call,&current)).map_err(|e|e.to_string())?);
    if let Intent::Apply { ticket, guard:expected, expires_at_ms,.. } = intent {
        if expected != guard || nucleus::execution::now().timestamp_millis() >= expires_at_ms {
            return Err("Display configuration or decision changed".into());
        }
        let effect = arrangement::perform(stage,action)?;
        let outcome = match &effect {
            Effect::Identified(displays) => json!({"labels_requested":displays.len()}),
            Effect::Tested(n) => json!({"tested":true,"changes":n,"applied":false}),
            Effect::Previewed(_,n) => json!({"changes":n,"preview":snapshot(stage)?["preview"],
                "trial_ns":lince_stage::stage::displays::ARRANGEMENT_TRIAL_NS}),
            Effect::Kept => json!({"kept":true,"preferences":"save requested"}),
            Effect::Reverted => json!({"reverted":true}),
        };
        Ok((json!({"owner":"desktop","ticket":ticket,"outcome":outcome}),Some(effect)))
    } else {
        if let DisplayAction::Test(items) | DisplayAction::Preview(items) = &action {
            stage.arrangement(items,false)?;
        }
        let review = matches!(action, DisplayAction::Preview(_) | DisplayAction::Keep | DisplayAction::Revert);
        Ok((json!({"guard":guard,"review":review}),None))
    }
}

pub(super) fn dispatch(w:&mut World, intent:Intent, session:bool,
    reply:tokio::sync::oneshot::Sender<Result<Value,String>>) {
    if w.pressed.is_some() || w.gated() || w.has_live_modal() {
        let _ = reply.send(Err("Finish the manual interaction first".into()));
        return;
    }
    let poster = w.poster();
    let job = Box::new(move |stage:&mut dyn StageSide| {
        if reply.is_closed() { return; }
        let result = invoke(stage,intent,session).map(|(receipt,effect)| {
            if let Some(effect) = effect { arrangement::publish(&poster,effect); }
            receipt
        });
        let _ = reply.send(result);
    });
    // Dropping a rejected job also closes the reserved response channel.
    let _ = arrangement::enqueue(w,job);
}
