use std::rc::Rc;

use lince_content::world::World;
use lince_desktop_settings::identify::SHOW_NS;
use lince_desktop_settings::model::{self, DisplayAction, Section};
use serde_json::{Value, json};

use super::{Answer, Doc, Installed, StageJob, StageSide, park, put, set, work};

const NO_HOST: &str = "The displays need a running display host.";
const KEPT: &str = "Kept. Each display's scale, position and adaptive sync are saved; a mode, a display turned off and a turned picture last until the session ends.";

fn put_choices(doc: &mut Doc, heads: &[model::Head]) {
    let mut outputs = doc
        .get("outputs")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for head in heads.iter().filter(|head| {
        !head.trial.off
            && !head.name.is_empty()
            && head.name.len() <= 256
            && !head.name.chars().any(char::is_control)
    }) {
        let name = head.name.to_string();
        let mut output = outputs
            .get(&name)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        set(
            &mut output,
            "scale",
            head.choice.scale.map(|s| json!(f64::from(s))),
        );
        set(
            &mut output,
            "position",
            head.choice.position.map(|[x, y]| json!([x, y])),
        );
        set(
            &mut output,
            "adaptive_sync",
            head.choice.adaptive_sync.map(Value::Bool),
        );
        if output.is_empty() {
            outputs.remove(&name);
        } else {
            outputs.insert(name, Value::Object(output));
        }
    }
    put(doc, "outputs", outputs);
}

fn trial_seconds() -> u64 {
    lince_stage::stage::displays::ARRANGEMENT_TRIAL_NS / 1_000_000_000
}

pub(crate) enum Effect {
    Identified(Vec<lince_desktop_settings::identify::Identified>),
    Tested(usize),
    Previewed(Vec<model::Head>, usize),
    Kept,
    Reverted,
}

pub(crate) fn perform(stage: &mut dyn StageSide, action: DisplayAction) -> Result<Effect, String> {
    match action {
        DisplayAction::Identify => Ok(Effect::Identified(stage.identified())),
        DisplayAction::Test(heads) => stage.arrangement(&heads, false).map(Effect::Tested),
        DisplayAction::Preview(heads) => {
            let changes = stage.arrangement(&heads, true)?;
            Ok(Effect::Previewed(heads, changes))
        }
        DisplayAction::Keep => stage.keep_arrangement().then_some(Effect::Kept)
            .ok_or_else(|| "The preview has ended. Start a new preview to keep an arrangement.".into()),
        DisplayAction::Revert => stage.revert_arrangement()?.then_some(Effect::Reverted)
            .ok_or_else(|| "No arrangement is being previewed.".into()),
    }
}

pub(crate) fn publish(poster: &lince_content::jobs::Poster, effect: Effect) {
    poster.post(move |w| {
        let Some(me) = w.ext::<Installed>() else { return };
        let message = match effect {
            Effect::Identified(displays) => {
                me.component.identify(w, &displays);
                match displays.len() {
                    0 => "No display has a visible workspace.".to_owned(),
                    1 => format!("The display shows its number and name for {} seconds.", SHOW_NS / 1_000_000_000),
                    n => format!("{n} displays show their numbers and names for {} seconds.", SHOW_NS / 1_000_000_000),
                }
            }
            Effect::Tested(0) => "The displays show this arrangement already.".into(),
            Effect::Tested(1) => "One change is available. Preview it to see whether the display accepts it.".into(),
            Effect::Tested(n) => format!("{n} changes are available. Preview them to see whether the displays accept them."),
            Effect::Previewed(heads, _) => {
                *me.previewed.borrow_mut() = heads;
                format!("Previewing for {} seconds. Choose “Keep arrangement” to keep it. Otherwise every display goes back by itself.", trial_seconds())
            }
            Effect::Kept => {
                let heads = me.previewed.take();
                work(w, &me, park(move |doc: &mut Doc| put_choices(doc, &heads)),
                    Answer::Saved(Section::Displays, KEPT));
                return;
            }
            Effect::Reverted => {
                me.previewed.borrow_mut().clear();
                "The displays are back to their previous arrangement.".into()
            }
        };
        me.component.say(w, Section::Displays, &message);
    });
}

pub(crate) fn enqueue(w: &World, job: StageJob) -> Result<(), String> {
    let me = w.ext::<Installed>().ok_or(NO_HOST)?;
    let adder = me.adder.as_ref().ok_or(NO_HOST)?;
    adder.desktop(job).then_some(()).ok_or_else(|| NO_HOST.into())
}

pub(super) fn carry_out(w: &mut World, me: &Rc<Installed>, action: DisplayAction) {
    let poster = w.poster();
    let job: StageJob = Box::new(move |stage| {
        let finishing = matches!(action, DisplayAction::Keep | DisplayAction::Revert);
        match perform(stage,action) {
            Ok(effect) => publish(&poster,effect),
            Err(why) => poster.post(move |w| {
                let Some(me) = w.ext::<Installed>() else { return };
                if finishing { me.previewed.borrow_mut().clear(); }
                me.component.say(w, Section::Displays, &why);
            }),
        }
    });
    if let Err(why) = enqueue(w,job) {
        me.component.say(w, Section::Displays, &why);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn head(name: &str, scale: Option<f32>, off: bool) -> model::Head {
        model::Head {
            name: Arc::from(name),
            choice: model::DisplayChoice {
                scale,
                position: Some([1920, 0]),
                adaptive_sync: Some(false),
                magnification: Some(3.0),
            },
            trial: model::Trial {
                mode: "1280x720".into(),
                off,
                turn: model::Turn::Quarter,
            },
        }
    }

    #[test]
    fn keeping_saves_the_choices_and_never_a_mode_a_turn_or_a_display_turned_off() {
        let mut doc: Doc = serde_json::from_str(r#"{"lock":{"program":"swaylock"},"outputs":{"eDP-1":{"magnification":2.0,"mode":[1366,768]},"DP-9":{"scale":1.25}}}"#).unwrap_or_default();
        put_choices(
            &mut doc,
            &[
                head("eDP-1", Some(1.5), false),
                head("HDMI-A-1", None, true),
            ],
        );
        let saved = &doc["outputs"]["eDP-1"];
        assert_eq!(
            (
                saved["scale"].as_f64(),
                saved["position"].clone(),
                saved["adaptive_sync"].as_bool()
            ),
            (Some(1.5), json!([1920, 0]), Some(false))
        );
        assert_eq!(
            (saved["magnification"].as_f64(), saved["mode"].clone()),
            (Some(2.0), json!([1366, 768]))
        );
        assert_eq!(doc["outputs"]["DP-9"]["scale"].as_f64(), Some(1.25));
        assert_eq!(doc["lock"]["program"], "swaylock");
        assert!(doc["outputs"].get("HDMI-A-1").is_none());
        let text = Value::Object(doc).to_string();
        assert!(
            !text.contains("1280")
                && !text.contains("upside")
                && !text.contains("enabled")
                && !text.contains("rotation")
                && !text.contains("turn")
        );
    }
}
