use crate::store::{ComponentKinds, Entry};
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    style::{LayoutStyle, Sizing},
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
use serde::{Deserialize, Serialize};
use std::{rc::Rc, sync::Arc};
const KIND: &str = "laboratory.compare_behaviors";
const KEY: &str = "compare_behaviors.definition.v1";
pub(crate) const ENTRY: Entry = Entry {
    kind: KIND,
    name: "Compare lamp behaviors",
    description: "Replay captured triggers on two timed lamps, compare their traces and adopt one change.",
    size: [760., 600.],
    group: StoreGroup::Castles,
};
pub(crate) const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == KIND,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| Vec::new(),
    seeded: "compare_behaviors.seeded",
    seed_ops: |_, _| Vec::new(),
};
fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _: u8,
) -> bool {
    if kind != KIND {
        return false;
    }
    let data: Config = settings
        .iter()
        .find_map(|(k, v)| {
            if k.as_ref() == KEY
                && let Value::Text(s) = v
            {
                serde_json::from_str(s).ok()
            } else {
                None
            }
        })
        .unwrap_or_default();
    let scope = w.kept_scope(item);
    let cfg = w.within(scope, |w| w.signal(data));
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |w, _| {
            w.peek(cfg)
                .and_then(|c| serde_json::to_string(&c).ok())
                .map(|s| vec![(KEY.into(), Value::Text(s.into()))])
                .unwrap_or_default()
        }),
    );
    w.add_item(
        item,
        title,
        Rc::new(move |w, item, parent| {
            let panel = look::castle_frame(w, parent, "");
            look::block_input(w, panel);
            let row = look::row(w, panel, look::COLUMN_GAP);
            let h = w.label(
                row,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::text(look::TITLE, look::INK),
                "Compare lamp behaviors",
            );
            w.rows.handlers.entry(h).or_default().drag = true;
            look::button(w, row, "Remove", move |w| w.remove(&[item]));
            let body = look::form_body(w, panel);
            controls(w, body, cfg);
        }),
    );
    true
}

use lince_kernel::{
    Activity, Form, Port, Quantity, Stepping, Ty, Value as V, check,
    form::{Effect, Op, Trigger},
};
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct Variant {
    hold_ms: u32,
    binding: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct Config {
    variants: [Variant; 2],
}
impl Default for Config {
    fn default() -> Self {
        Self {
            variants: [250, 550].map(|hold_ms| Variant {
                hold_ms,
                binding: "lit".into(),
            }),
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Trace {
    samples: Vec<(u64, bool)>,
    events: Vec<String>,
}
fn replay(v: &Variant) -> Result<Trace, String> {
    if v.binding != "lit" {
        return Err(format!(
            "Broken output link Lamp.{}; expected boolean Lamp.lit.",
            v.binding
        ));
    }
    if !(1..=10_000).contains(&v.hold_ms) {
        return Err("Hold duration must be 1–10000 ms.".into());
    }
    let mut f = Form::new("Lamp hold");
    let i = f.port(Port::input("trigger", Ty::Bool));
    let out = f.port(Port::output("lit", Ty::Bool));
    let timer = f.timer();
    let state = f.slot("lit", Ty::Bool, V::Bool(false));
    let received = f.push(Op::Input(i));
    let on = f.push(Op::Const(V::Bool(true), Ty::Bool));
    let off = f.push(Op::Const(V::Bool(false), Ty::Bool));
    let delay = f.push(Quantity::seconds(f64::from(v.hold_ms) / 1000.).op());
    f.react(
        Trigger::Input(i),
        Some(received),
        vec![
            Effect::Set(state, on),
            Effect::Emit {
                port: out,
                value: on,
                delay: 0,
            },
            Effect::Arm {
                timer,
                after: delay,
            },
        ],
    );
    f.react(
        Trigger::Timer(timer),
        None,
        vec![
            Effect::Set(state, off),
            Effect::Emit {
                port: out,
                value: off,
                delay: 0,
            },
        ],
    );
    let mut a = Activity::new("Lamp variant", 64);
    let node = a
        .add("Lamp", 1, Arc::new(check(f).map_err(|e| e.to_string())?))
        .map_err(|e| e.to_string())?;
    let input = a.end(node, "trigger").map_err(|e| e.to_string())?;
    let output = a.end(node, "lit").map_err(|e| e.to_string())?;
    let port = a.expose(input, "capture").map_err(|e| e.to_string())?;
    let mut samples = Vec::new();
    for (ms, trigger) in [
        (0, true),
        (100, true),
        (200, false),
        (400, false),
        (700, false),
        (10_100, false),
    ] {
        a.run_to(ms * 1_000_000);
        if trigger {
            a.set_input(port, V::Bool(true))
                .map_err(|e| format!("{e:?}"))?;
            a.run_to(a.now());
        }
        samples.push((ms, a.value(output) == Some(V::Bool(true))));
    }
    Ok(Trace {
        samples,
        events: a.trace().iter().map(|e| a.describe(e)).collect(),
    })
}
fn matches_inputs(w: &mut World, variant: &Variant, ms: NodeIdx, bind: NodeIdx) -> bool {
    w.field_value(ms)
        .is_some_and(|(v, _)| v.trim().parse() == Ok(variant.hold_ms))
        && w.field_value(bind)
            .is_some_and(|(v, _)| v.trim() == variant.binding)
}

fn controls(w: &mut World, p: NodeIdx, cfg: Signal<Config>) {
    let c = w.get(cfg);
    let preview = w.signal(None::<([Variant; 2], [Trace; 2])>);
    let status = w.signal(Arc::<str>::from("Input capture: trigger at 0 and 100 ms."));
    let names = ["Lamp A", "Lamp B"];
    let columns = look::wrap_row(w, p);
    let fields = [0, 1].map(|i| {
        let p = look::form_column(w, columns, 284.);
        let name = names[i];
        look::section_heading(w, p, name);
        let ms = look::field(
            w,
            p,
            "Hold in milliseconds",
            &c.variants[i].hold_ms.to_string(),
            12,
        );
        let bind = look::field(w, p, "Appearance output", &c.variants[i].binding, 32);
        look::report(w, p, &format!("{name} saved settings"), move |w| {
            let saved = &w.get(cfg).variants[i];
            let edited = !matches_inputs(w, saved, ms, bind);
            let state = if edited { "Edited · saved" } else { "Saved" };
            format!("{state} {} ms · Lamp.{}", saved.hold_ms, saved.binding).into()
        });
        let row = look::wrap_row(w, p);
        (ms, bind, row)
    });
    for (i, &(ms, bind, row)) in fields.iter().enumerate() {
        let name = names[i];
        for label in [
            "Preview variant",
            "Repair appearance link",
            "Adopt this variant",
        ] {
            let action = look::button(w, row, label, move |w| {
                if label == "Repair appearance link" {
                    w.set_field_text(bind, "lit");
                }
                let read = |ms, bind| Variant {
                    hold_ms: look::field_text(w, ms).parse().unwrap_or(0),
                    binding: look::field_text(w, bind),
                };
                if label == "Adopt this variant" {
                    let variant = read(ms, bind);
                    if let Err(e) = replay(&variant) {
                        w.set(status, e.into());
                        return;
                    }
                    let mut c = w.get(cfg);
                    let hold = variant.hold_ms;
                    c.variants[i] = variant;
                    w.set(cfg, c);
                    w.set(status, format!("Adopted {name} · {hold} ms.").into());
                    return;
                }
                let variants = fields.map(|(ms, bind, _)| read(ms, bind));
                let traces = replay(&variants[0]).and_then(|a| Ok([a, replay(&variants[1])?]));
                match traces {
                    Ok([a, b]) => {
                        let difference = a
                            .samples
                            .iter()
                            .zip(&b.samples)
                            .find(|(a, b)| a != b)
                            .map(|(s, _)| s.0);
                        let difference = difference.map_or_else(
                            || "No sampled difference".to_string(),
                            |ms| format!("First sampled difference at {ms} ms"),
                        );
                        w.set(
                            status,
                            format!(
                                "{difference}; hold A {} ms, B {} ms.",
                                variants[0].hold_ms, variants[1].hold_ms
                            )
                            .into(),
                        );
                        w.set(preview, Some((variants, [a, b])));
                    }
                    Err(e) => {
                        w.set(status, e.into());
                    }
                }
            });
            if label == "Preview variant" {
                look::bind_action_style(w, action, look::ActionStyle::Primary, |_| false);
            }
        }
    }
    let bar = look::wrap_row(w, p);
    look::button(w, bar, "Discard comparison", move |w| {
        let c = w.get(cfg);
        for (&(ms, bind, _), variant) in fields.iter().zip(c.variants) {
            w.set_field_text(ms, &variant.hold_ms.to_string());
            w.set_field_text(bind, &variant.binding);
        }
        w.set(preview, None);
        w.set(status, "Accepted variants restored.".into());
    });
    look::live_output(
        w,
        p,
        "Behavior comparison status",
        look::text(look::BODY, look::INK),
        move |w| w.get(status),
    );
    look::report(w, p, "Behavior comparison histories", move |w| {
        w.get(preview)
            .map(|(variants, ts)| {
                let current = fields
                    .iter()
                    .zip(&variants)
                    .all(|(&(ms, bind, _), variant)| matches_inputs(w, variant, ms, bind));
                let state = if current {
                    "Preview"
                } else {
                    "Earlier preview · inputs have changed"
                };
                let traces = ts
                    .into_iter()
                    .enumerate()
                    .map(|(i, t)| {
                        format!(
                            "Lamp {} · {} ms · Lamp.{}\n{}\n{}",
                            if i == 0 { "A" } else { "B" },
                            variants[i].hold_ms,
                            variants[i].binding,
                            t.samples
                                .iter()
                                .map(|(ms, lit)| format!(
                                    "{ms} ms {}",
                                    if *lit { "on" } else { "off" }
                                ))
                                .collect::<Vec<_>>()
                                .join(" · "),
                            t.events.join("\n")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n");
                format!("{state}\n{traces}")
            })
            .unwrap_or_default()
            .into()
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn captured_retrigger_changes_visible_output_at_400_ms() {
        let c = Config::default();
        assert_eq!(replay(&c.variants[0]).unwrap().samples[3], (400, false));
        assert_eq!(replay(&c.variants[1]).unwrap().samples[3], (400, true));
    }
}
