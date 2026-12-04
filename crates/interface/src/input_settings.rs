//! The interface settings the Stage and the physical-session host keep (stage DS-111, DS-113,
//! DS-116, DS-117, DS-121): the focus policy, the size step, Overview's hover delay, the keyboard,
//! the touch and tablet preferences and the touchpad's desktop gestures.
//! They are fields of the interface document (`interface.lingua`, beside the bindings): `focus`
//! and `resize_step` under the product's names, `keyboard` and `absolute` as the product's
//! session settings named them. The rules are the wire's (`lince_wire::input`, the product's
//! own); a field that breaks one is left at its default and said in the log — the rest of the
//! file still applies.

use std::path::Path;

use lince_stage::host::Host;
use lince_stage::shell::workspaces::GestureSettings;
use lince_stage::stage::Stage;
use lince_wire::input::{
    AbsolutePreference, AbsolutePreferences, FocusPolicy, KeyboardSettings, validate_absolute,
};
use serde_json::{Map, Value};

/// What the document says, checked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputSettings {
    pub focus: FocusPolicy,
    /// The step of the size commands, px (1 to 10,000); none: the Stage's 64.
    pub resize_step: Option<f32>,
    /// None: the keymap the host gives (a parent compositor's, or the session's configuration).
    pub keyboard: Option<KeyboardSettings>,
    /// By device identity.
    pub absolute: AbsolutePreferences,
    /// How long a drag rests over a workspace's preview in Overview before the workspace opens,
    /// ms (100 to 2,000); none: the Stage's 400 (stage DS-116).
    pub hover_delay_ms: Option<u32>,
    /// The touchpad's desktop gestures (`gestures`: enabled, the sensitivity in percent, the
    /// commit threshold in logical px); none: the Stage's — on, 100 %, a quarter of the output
    /// (stage DS-121).
    pub gestures: Option<GestureSettings>,
    /// The fields left at their defaults, each with the rule it broke.
    pub refused: Vec<String>,
}

fn text(m: &Map<String, Value>, key: &str) -> String {
    m.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn number(m: &Map<String, Value>, key: &str, default: u32) -> u32 {
    m.get(key)
        .and_then(Value::as_u64)
        .map_or(default, |n| u32::try_from(n).unwrap_or(u32::MAX))
}

/// The settings of a document's fields.
pub fn decode(doc: &Map<String, Value>) -> InputSettings {
    let mut s = InputSettings::default();
    if let Some(f) = doc.get("focus").and_then(Value::as_object) {
        let d = FocusPolicy::default();
        let flag =
            |key: &str, default: bool| f.get(key).and_then(Value::as_bool).unwrap_or(default);
        s.focus = FocusPolicy {
            click: flag("click", d.click),
            pointer_follow: flag("pointer_follow", d.pointer_follow),
            warp: flag("warp", d.warp),
        };
    }
    match doc.get("resize_step").and_then(Value::as_u64) {
        Some(step) if (1..=10_000).contains(&step) => s.resize_step = Some(step as f32),
        Some(_) => s
            .refused
            .push("The resize step must be between 1 and 10,000 pixels.".into()),
        None => {}
    }
    match doc
        .get("overview")
        .and_then(Value::as_object)
        .and_then(|o| o.get("hover_delay_ms"))
        .and_then(Value::as_u64)
    {
        Some(ms) if (100..=2000).contains(&ms) => s.hover_delay_ms = Some(ms as u32),
        Some(_) => s
            .refused
            .push("The Overview hover delay must be between 100 and 2,000 ms.".into()),
        None => {}
    }
    if let Some(g) = doc.get("gestures").and_then(Value::as_object) {
        let d = GestureSettings::default();
        let mut gestures = GestureSettings {
            enabled: g
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(d.enabled),
            ..d
        };
        match g.get("sensitivity").and_then(Value::as_u64) {
            Some(percent) if (10..=800).contains(&percent) => {
                gestures.sensitivity = percent as f32 / 100.0
            }
            Some(_) => s
                .refused
                .push("The gesture sensitivity must be between 10 and 800 percent.".into()),
            None => {}
        }
        match g.get("threshold").and_then(Value::as_u64) {
            Some(travel) if (16..=400).contains(&travel) => {
                gestures.threshold = Some(travel as f32)
            }
            Some(_) => s
                .refused
                .push("The gesture commit threshold must be between 16 and 400.".into()),
            None => {}
        }
        s.gestures = Some(gestures);
    }
    if let Some(k) = doc.get("keyboard").and_then(Value::as_object) {
        let d = KeyboardSettings::default();
        let k = KeyboardSettings {
            layout: text(k, "layout"),
            variant: text(k, "variant"),
            options: text(k, "options"),
            repeat_rate: number(k, "repeat_rate", d.repeat_rate),
            repeat_delay_ms: number(k, "repeat_delay_ms", d.repeat_delay_ms),
        };
        match k.validate() {
            Ok(()) => s.keyboard = Some(k),
            Err(why) => s.refused.push(why),
        }
    }
    if let Some(devices) = doc.get("absolute").and_then(Value::as_object) {
        let mut all = AbsolutePreferences::new();
        for (id, p) in devices {
            let Some(p) = p.as_object() else { continue };
            let calibration = p
                .get("calibration")
                .and_then(Value::as_array)
                .and_then(|a| {
                    let v: Vec<f32> = a
                        .iter()
                        .filter_map(Value::as_f64)
                        .map(|x| x as f32)
                        .collect();
                    <[f32; 6]>::try_from(v).ok()
                });
            let buttons = p
                .get("buttons")
                .and_then(Value::as_object)
                .map(|b| {
                    b.iter()
                        .filter_map(|(from, to)| {
                            Some((from.parse::<u32>().ok()?, u32::try_from(to.as_u64()?).ok()?))
                        })
                        .collect()
                })
                .unwrap_or_default();
            all.insert(
                id.clone(),
                AbsolutePreference {
                    output: p.get("output").and_then(Value::as_str).map(str::to_string),
                    calibration,
                    buttons,
                },
            );
        }
        match validate_absolute(&all) {
            Ok(()) => s.absolute = all,
            Err(why) => s.refused.push(why),
        }
    }
    if let Some(devices) = doc.get("absolute").and_then(Value::as_array) {
        let mut all = AbsolutePreferences::new();
        for p in devices.iter().filter_map(Value::as_object) {
            let Some(id) = p.get("device").and_then(Value::as_str) else {
                continue;
            };
            let six = |v: Vec<f32>| <[f32; 6]>::try_from(v).ok();
            let calibration = match p.get("calibration") {
                Some(Value::Array(a)) => six(a
                    .iter()
                    .filter_map(Value::as_f64)
                    .map(|x| x as f32)
                    .collect()),
                Some(Value::String(text)) => six(text
                    .split_whitespace()
                    .filter_map(|x| x.parse::<f32>().ok())
                    .collect()),
                _ => None,
            };
            let buttons = p
                .get("buttons")
                .and_then(Value::as_array)
                .map(|b| {
                    b.iter()
                        .filter_map(|pair| {
                            Some((
                                u32::try_from(pair.get("from")?.as_u64()?).ok()?,
                                u32::try_from(pair.get("to")?.as_u64()?).ok()?,
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default();
            all.insert(
                id.to_string(),
                AbsolutePreference {
                    output: p.get("output").and_then(Value::as_str).map(str::to_string),
                    calibration,
                    buttons,
                },
            );
        }
        match validate_absolute(&all) {
            Ok(()) => s.absolute = all,
            Err(why) => s.refused.push(why),
        }
    }
    s
}

/// The settings in a data directory's interface document: the defaults with no file, or with
/// one that does not read (the bindings' reader says why).
pub fn read(path: &Path) -> InputSettings {
    let s = std::fs::read(path)
        .ok()
        .and_then(|bytes| crate::commands::fields(&bytes).ok())
        .map(|doc| decode(&doc))
        .unwrap_or_default();
    for why in &s.refused {
        eprintln!("lince-interface: interface settings: {why}");
    }
    s
}

/// Gives the Stage what it keeps of them: the focus policy, the size step, the hover delay and —
/// when the document names one — the keyboard; and, through it, the host its touch and tablet
/// preferences.
pub fn apply<H: Host>(stage: &mut Stage<H>, s: &InputSettings) {
    stage.set_focus_policy(s.focus);
    if let Some(step) = s.resize_step {
        stage.set_resize_step(step);
    }
    if let Some(ms) = s.hover_delay_ms {
        stage.set_preview_hover_delay(ms);
    }
    if let Some(k) = &s.keyboard
        && let Err(why) = stage.set_keyboard_settings(k)
    {
        eprintln!("lince-interface: keyboard settings: {why}");
    }
    if let Err(why) = stage.set_absolute_preferences(&s.absolute) {
        eprintln!("lince-interface: touch and tablet settings: {why}");
    }
    stage.set_gesture_settings(s.gestures.unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_documents_fields_are_read_by_the_products_rules() {
        let doc = serde_json::json!({
            "focus": { "click": false, "pointer_follow": true, "warp": true },
            "resize_step": 32,
            "overview": { "hover_delay_ms": 900 },
            "keyboard": { "layout": "us,br", "variant": ",abnt2", "options": "caps:escape", "repeat_rate": 35, "repeat_delay_ms": 300 },
            "absolute": { "Wacom One 056a:037a": { "output": "DP-1", "calibration": [1.0, 0.0, 0.0, 0.0, 1.0, 0.0], "buttons": { "331": 332 } } },
        });
        let s = decode(doc.as_object().expect("an object"));
        assert_eq!(
            s.focus,
            FocusPolicy {
                click: false,
                pointer_follow: true,
                warp: true
            }
        );
        assert_eq!(s.resize_step, Some(32.0));
        assert_eq!(s.hover_delay_ms, Some(900));
        assert_eq!(
            s.keyboard.as_ref().map(|k| (&*k.layout, k.repeat_rate)),
            Some(("us,br", 35))
        );
        let pen = &s.absolute["Wacom One 056a:037a"];
        assert_eq!(
            (pen.output.as_deref(), pen.button(331)),
            (Some("DP-1"), 332)
        );
        assert!(s.refused.is_empty());
        assert_eq!(decode(&Map::new()), InputSettings::default());
        let doc = serde_json::json!({ "focus": { "warp": true }, "resize_step": 0, "keyboard": { "layout": "../br" }, "absolute": { "pen": { "calibration": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0] } } });
        let s = decode(doc.as_object().expect("an object"));
        assert!(s.focus.warp && s.focus.click);
        assert!(s.resize_step.is_none() && s.keyboard.is_none() && s.absolute.is_empty());
        assert_eq!(s.refused.len(), 3);
    }
}
