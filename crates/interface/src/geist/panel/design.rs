//! Native scene reviews use the same design owner, check and durable receipt
//! as a binding. A direct user change needs no installed controller.
use super::*;
use nucleus::geist::Revision;
mod simulation;
mod layers;
mod preview;

#[derive(Clone, PartialEq)]
struct Pending {
    generation: u64,
    call: Call,
    guard: Value,
    ticket: String,
}

#[derive(Clone, Copy)]
struct Fields {
    branch: NodeIdx,
    part: NodeIdx,
    args: NodeIdx,
    editor: Editor,
    pending: Signal<Option<Arc<Pending>>>,
}

/// Use the same generation, ticket and stale-input checks as a direct
/// native edit. Keeping a trial never installs an automatic behavior.
pub(super) fn review_room(w: &mut World, p: NodeIdx, editor: Editor,
                         branch: NodeIdx, args: NodeIdx, part: NodeIdx) {
    let fields = Fields { branch, args, part, editor, pending: w.signal(None::<Arc<Pending>>) };
    let row = look::wrap_row(w, p);
    for (label, action) in [
        ("Review site and room", "keep"),
        ("Confirm reviewed change", "confirm"),
        ("Review undo", "undo"),
    ] {
        look::button(w, row, label, move |w| {
            if action == "keep" && !parse(w, args).is_ok_and(|v| v["occupied"].is_object()) {
                editor.say(w, "Load an occupied study before reviewing.");
                return;
            }
            if let Err(message) = fields.submit(w, action) {
                editor.say(w, message);
            }
        });
    }
    look::button(w, row, "Discard review", move |w| {
        if let Some(n) = w.peek(editor.generation) {
            w.set(editor.generation, n.wrapping_add(1));
        }
        w.set(fields.pending, None);
        editor.say(w, "Review closed.");
    });
}

pub(super) fn controls(w: &mut World, p: NodeIdx, editor: Editor, entry:Option<NodeIdx>) {
    simulation::controls(w, p, editor);
    layers::controls(w, p, editor);
    accordion(
        w,
        entry.unwrap_or(p),
        "geist-scenario-training",
        if entry.is_some() {"Find a solution"}else{"Scenario experiments"},
        move |w, p| experiments(w, p, editor),
    );
    accordion(
        w,
        p,
        "geist-native-design",
        "Editable scene",
        move |w, p| {
            look::paragraph(
                w,
                p,
                look::BODY,
                look::INK,
                "Bring a site trial into a native scene. Review the placement and stock changes before keeping them. Undo creates another journal entry.",
            );
            let branch = input(w, p, "Site branch", "alternative");
            let args = input(w, p, "Design arguments", "{}");
            let part = input(w, p, "Part ID from the site", "1");
            let fields = Fields {
                branch,
                part,
                args,
                editor,
                pending: w.signal(None::<Arc<Pending>>),
            };
            let row = look::wrap_row(w, p);
            editor.command(w, row, "Saved designs", |_| {
                Ok(json!({"do":"discover","owner":"design"}))
            });
            for (name, member) in [("Inspect scene", "scene"), ("Open site", "project")] {
                editor.command(w, row, name, move |w| {
                    Ok(json!({"do":"read","call":fields.call(w,member,json!({}))}))
                });
            }
            editor.command(w, row, "Options", |_| {
                Ok(json!({"do":"describe","owner":"design"}))
            });
            let row = look::wrap_row(w, p);
            look::button(w, row, "Use site trial", move |w| {
                let Some(reply) = w.peek(editor.reply) else {
                    return;
                };
                if let Some(id) = reply["candidate"].as_str() {
                    if reply["frame_replay"] == true && !reply["head"].is_array() {
                        editor.say(w, "Keep the derived site evidence before using this trial. The original frames stay with the source.");
                        return;
                    }
                    let Ok(current) = parse(w, args) else {
                        editor.say(w, "Check the current Workspace projection.");
                        return;
                    };
                    let mut next = if reply["head"].is_array() {
                        json!({"head":reply["head"]})
                    } else {
                        json!({"candidate":id})
                    };
                    for field in ["workspace", "bounds", "proxy_m", "revision"] {
                        if let Some(value) = current.get(field) {
                            next[field] = value.clone();
                        }
                    }
                    put(w, args, &next);
                } else {
                    editor.say(w, "Try a plan in Design alternatives first.");
                }
            });
            look::button(w, row, "Use current site", move |w| {
                put(w, args, &json!({}))
            });
            look::button(w, row, "New example", move |w| {
                put(
                    w,
                    args,
                    &json!({"input":lince_laboratory::geist::site::project::Request::example()}),
                )
            });
            look::button(w, row, "Prepare Workspace copy", move |w| {
                put(
                    w,
                    args,
                    &json!({"workspace":true,"bounds":[[-10,-10,-10],[10,10,10]],"proxy_m":[1,1,1]}),
                );
                editor.say(w,"Set the selection bounds and fallback dimensions in metres. The saved scene stays in its original folder.");
            });
            preview::controls(w, p, fields);
            let row = look::wrap_row(w, p);
            for (label, member) in [("Capture region", "capture"), ("Read channels", "channels")] {
                editor.command(w, row, label, move |w| {
                    Ok(json!({"do":"read","call":fields.call(w,member,parse(w,args)?)}))
                });
            }
            look::button(w, row, "Edit captured region", move |w| {
                let (Some(reply), Ok(mut value)) = (w.peek(editor.reply), parse(w, args)) else {
                    return;
                };
                if !reply["world"].is_object() || !value.is_object() {
                    editor.say(w, "Capture a region first.");
                    return;
                }
                value["input"] = json!({"version":1,"world":reply["world"],"steps":[{"id":1,"after":[],"operation":"Audit"}]});
                value["revision"] = reply["revision"].clone();
                put(w, args, &value);
                editor.say(w,"Edit the steps. Placement IDs and existing object identities are pinned to this scene.");
            });
            let row = look::wrap_row(w, p);
            look::button(w, row, "Select native command", move |w| {
                let (Some(reply), Ok(mut value), Ok(id)) = (
                    w.peek(editor.reply),
                    parse(w, args),
                    look::field_text(w, part).parse::<u64>(),
                ) else {
                    return;
                };
                let command = reply["author"]
                    .as_array()
                    .and_then(|list| list.iter().find(|r| r["part"] == json!(id)))
                    .and_then(|p| p["commands"].as_array())
                    .and_then(|v| v.first());
                if !value.is_object() || command.is_none() {
                    editor.say(
                        w,
                        "Capture the region and choose a part from the author list first.",
                    );
                    return;
                }
                value["native"] = json!([command]);
                value["revision"] = reply["revision"].clone();
                put(w, args, &value);
                editor.say(w,"Edit the native command or copy another from the captured list. Review includes dependent placements.");
            });
            look::button(w, row, "Use design region", move |w| {
                put(
                    w,
                    args,
                    &json!({"bounds":[[-10,-10,-10],[10,10,10]],"proxy_m":[1,1,1]}),
                )
            });
            editor.command(w, row, "Inspect site evidence", move |w| {
                Ok(json!({"do":"read","call":fields.call(w,"project",parse(w,args)?)}))
            });
            look::paragraph(
                w,
                p,
                look::SMALL,
                look::MUTED,
                "To inspect site evidence, enter a camera name in camera, a part ID in part, a stock ID in lot or a step number in receipt.",
            );
            let subject = input(w, p, "Observed subject ID or first visible subject", "");
            let row = look::wrap_row(w, p);
            look::button(w, row, "Survey template", move |w| {
                put(
                    w,
                    args,
                    &json!({"observation":{
                        "pin":{"camera":"survey","domain":"site","exposure_ns":[100,101],"received_ns":102,
                        "offset_ns":0,"sync_error_ns":0,"calibration":1,"grant":1,"coverage_mm":[[0,0],[10000,10000]]},
                        "now_ns":102,"max_age_ns":20,"match_radius_m":0.2,
                        "source":{"Regions":[{"name":"Surveyed object","at_m":[2,2,1],"extent_m":[0.5,0.5,2],
                            "sigma_m":0.01,"primitives":[1],"fidelity":"Surveyed"}]}
                    }}),
                )
            });
            editor.command(w, row, "Review survey", move |w| {
                Ok(json!({"do":"read","call":fields.call(w,"survey",parse(w,args)?)}))
            });
            look::button(w, row, "Promote observed subject", move |w| {
                let (Some(reply), Ok(id)) = (
                    w.peek(editor.reply),
                    look::field_text(w, part).parse::<u64>(),
                ) else {
                    return;
                };
                let review = &reply["receipts"][0]["outcome"]["Observed"];
                let chosen = look::field_text(w, subject);
                let key = if chosen.is_empty() {
                    review["subjects"][0].as_u64()
                } else {
                    chosen.parse().ok()
                };
                if review["accepted"] != true
                    || key.is_none()
                    || !reply["input"]["steps"].is_array()
                {
                    editor.say(
                        w,
                        "Review a survey first and resolve any unmatched measurements.",
                    );
                    return;
                }
                let mut input = reply["input"].clone();
                let Some(steps) = input["steps"].as_array_mut() else {
                    return;
                };
                steps.push(json!({"id":2,"after":[1],"operation":{"Promote":{
                    "camera":reply["layer"]["pin"]["camera"],"capture":reply["layer"]["pin"]["digest"],"subject":key,"part":id}}}));
                put(w, args, &json!({"head":reply["head"],"input":input}));
                editor.say(w,"Review the editable proxy before keeping it. To attach an independent weighing, append SurveyInventory.");
            });
            let rule = input(w, p, "Design rule", "x0 + 0.25");
            let row = look::wrap_row(w, p);
            for (name, model) in [("Use rule", false), ("Use model artifact", true)] {
                look::button(w, row, name, move |w| {
                    let Ok(id) = look::field_text(w, part).parse::<u64>() else {
                        editor.say(w, "Choose a numeric part ID from Open site.");
                        return;
                    };
                    let mut value = json!({"fields":[{"name":"East position","quantity":{"Centre":{"part":id,"axis":0}},"write":[-1000,1000]}],"ticks":1});
                    if model {
                        value["model"] = json!(look::field_text(w, editor.model));
                    } else {
                        value["rule"] = json!(look::field_text(w, rule));
                    }
                    put(w, args, &value);
                    editor.say(w,"Adjust fields, write ranges and timing in Design arguments, then read channels or review the change.");
                });
            }
            look::button(w, row, "Add channels to draft", move |w| {
                editor.update(w, |w, d| {
                    let a = parse(w, args)?;
                    let f = a["fields"].as_array().ok_or("Choose fields first")?;
                    d["reads"]["design"] = json!(fields.call(w, "channels", json!({"fields":f})));
                    Ok(())
                })
            });
            look::button(w, row, "Add keep to draft", move |w| {
                editor.update(w, |w, d| {
                    let action = json!({"call":fields.call(w,"keep",parse(w,args)?),"review":true});
                    d["actions"]
                        .as_array_mut()
                        .ok_or("Use a list of actions")?
                        .push(action);
                    Ok(())
                })
            });
            let row = look::wrap_row(w, p);
            for (label, external) in [
                ("Map model to fields", false),
                ("Map provider to fields", true),
            ] {
                look::button(w, row, label, move |w| {
                    editor.update(w, |w, d| {
                        let source = look::field_text(w, editor.model);
                        let call = fields.call(w, "keep", parse(w, args)?);
                        connect(d, call, &source, external)
                    })
                });
            }
            look::paragraph(
                w,
                p,
                look::SMALL,
                look::MUTED,
                "Mapping sets the draft’s decision source. Inputs follow the field order. Each writable field receives one output in metres. Preview the draft before saving.",
            );
            let row = look::wrap_row(w, p);
            for (label, action) in [
                ("Review changes", "keep"),
                ("Review Workspace position", "writeback"),
                ("Review undo", "undo"),
                ("Confirm reviewed change", "confirm"),
            ] {
                look::button(w, row, label, move |w| {
                    if let Err(message) = fields.submit(w, action) {
                        editor.say(w, message);
                    }
                });
            }
            look::button(w, row, "Discard review", move |w| {
                w.set(fields.pending, None);
                if let Some(n) = w.peek(editor.generation) {
                    w.set(editor.generation, n.wrapping_add(1));
                }
                editor.say(w, "Review closed.");
            });
        },
    );
}

fn experiments(w: &mut World, p: NodeIdx, e: Editor) {
    use lince_laboratory::geist::scenarios::portable::drawings;
    let templates = match drawings() {
        Ok(v) if !v.is_empty() => v,
        _ => {
            e.say(w, "Scenario templates unavailable.");
            return;
        }
    };
    let selected = w.signal(0usize);
    lince_controls::select(
        w,
        p,
        "Starting experiment",
        templates
            .iter()
            .map(|v| Arc::from(v.name.as_str()))
            .collect(),
        selected,
    );
    let cases = input(w, p, "Experiment cases", &json!([templates[0]]).to_string());
    let variant = input(w, p, "Teacher variant", "");
    let actor = input(w, p, "Teacher role", "");
    let row = look::wrap_row(w, p);
    for (label, append) in [("Load template", false), ("Add episode", true)] {
        let drawings = templates.clone();
        look::button(w, row, label, move |w| {
            let Some(item) = drawings.get(w.peek(selected).unwrap_or_default()) else {
                return;
            };
            let mut list = if append {
                parse(w, cases).unwrap_or(Value::Null)
            } else {
                json!([])
            };
            let Some(rows) = list.as_array_mut() else {
                e.say(w, "Use a list of experiment cases.");
                return;
            };
            rows.push(json!(item));
            put(w, cases, &list);
            if !append {
                if let Some((name, roles)) = item.variants.first_key_value()
                    && let Some(role) = roles.first()
                {
                    w.set_field_text(variant, name);
                    w.set_field_text(actor, &role.actor);
                }
                e.say(
                    w,
                    "Edit the events, dynamics, goals and granted actions in Experiment cases.",
                );
            }
        });
    }
    look::button(w, row, "Learn dynamics", move |w| {
        w.set_field_text(variant, "");
        w.set_field_text(actor, "");
    });
    look::paragraph(
        w,
        p,
        look::SMALL,
        look::MUTED,
        "Choose a variant and role to imitate. Leave both blank to predict the next state. Give each episode different starting conditions or events. All alternatives from the same episode stay in one training split.",
    );
    let row = look::wrap_row(w, p);
    for (label, collect, model) in [
        ("Compare cases", false, false),
        ("Collect examples", true, false),
        ("Compare artifact", false, true),
    ] {
        e.command(w,row,label,move |w|{
            let target=look::field_text(w,actor);
            let group=look::field_text(w,variant);
            let mut args=json!({"cases":parse(w,cases)?,"collect":collect});
            if !target.is_empty(){args["role"]=json!(target);}
            if !group.is_empty(){args["variant"]=json!(group);}
            if model{args["model"]=json!(look::field_text(w,e.model));}
            Ok(json!({"do":"read","call":{"owner":"design","member":"experiment","version":1,"subject":"experiments","args":args}}))
        });
    }
    e.command(w, row, "Prepare collected training", move |w| {
        let reply = w.peek(e.reply).ok_or("Collect examples first")?;
        if !reply["training"].is_object() {
            return Err("Collect examples first".into());
        }
        Ok(json!({"do":"train","operation":{"Prepare":reply["training"]}}))
    });
    look::paragraph(
        w,
        p,
        look::SMALL,
        look::MUTED,
        "After preparing, choose Create from collected examples in Train and compare. Verify the job artifact there and return to compare it on new cases. Role outputs stay in the declared range. A final positive output activates the commands.",
    );
}

/// Only selected numerical readings reach the inference process. The owner
/// retains a local read of the exact branch head throughout inference and
/// review. A draft can be edited to provide a different expression per slot.
fn connect(draft: &mut Value, mut call: Call, source: &str, external: bool) -> Result<(), String> {
    use lince_laboratory::geist::site::project::{Field, Quantity};
    if source.trim().is_empty() {
        return Err("Enter the model artifact ID or provider name".into());
    }
    let fields: Vec<Field> = serde_json::from_value(call.args["fields"].clone())
        .map_err(|_| "Choose design fields first")?;
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    let mut commands = Vec::new();
    let mut slots = json!({
        "/head":{"value":{"read":"/reads/design/head"},
            "domain":{"list":{"max":32,"element":{"integer":{"min":0,"max":255}}}}}
    });
    for (i, f) in fields.iter().enumerate() {
        inputs.push(json!({"read":format!("/reads/design/snapshot/values/{i}")}));
        if let Some([min, max]) = f.write {
            if !matches!(
                f.quantity,
                Quantity::Centre { .. } | Quantity::Extent { .. }
            ) || min > max
            {
                return Err(
                    "Only part positions and editable dimensions can receive design commands"
                        .into(),
                );
            }
            let port = outputs.len();
            let key = format!("field{port}");
            slots[format!("/commands/{port}/value")] = json!({
                "value":{"read":format!("/model/{key}")},
                "domain":{"number":{"min":min,"max":max,"unit":"m"}}
            });
            commands.push(json!({"port":port,"value":min}));
            outputs.push(key);
        }
    }
    if !(1..=255).contains(&outputs.len()) || inputs.len() > 4096 {
        return Err("Choose up to 4096 inputs and between one and 255 writable fields".into());
    }
    let mut reading = call.clone();
    reading.member = "channels".into();
    reading.args = json!({"fields":fields});
    let mut args = json!({"fields":fields,"head":null,"commands":commands});
    for key in ["bounds", "proxy_m"] {
        if let Some(v) = call.args.get(key) {
            args[key] = v.clone();
        }
    }
    call.args = args;
    draft["runtime"] = if external {
        json!({"service":{"provider":source,"inputs":inputs,"outputs":outputs}})
    } else {
        json!({"model":{"artifact":source,"inputs":inputs,"outputs":outputs}})
    };
    draft["reads"]["design"] = json!(reading);
    if draft["actions"].is_null() {
        draft["actions"] = json!([]);
    }
    draft["actions"]
        .as_array_mut()
        .ok_or("Use a list of actions")?
        .push(json!({"call":call,"slots":slots,"review":true}));
    Ok(())
}

impl Fields {
    fn call(self, w: &World, member: &str, args: Value) -> Call {
        Call {
            owner: "design".into(),
            member: member.into(),
            subject: look::field_text(w, self.branch),
            version: 1,
            part: if member == "imported" || member.starts_with("imported/") {
                let path = look::field_text(w, self.part);
                if path.trim().is_empty() { vec![] } else {
                    path.split('/').map(|k|k.trim().to_owned()).collect()
                }
            } else { vec![] },
            args,
        }
    }

    fn submit(self, w: &mut World, action: &str) -> Result<(), String> {
        let editor = self.editor;
        let generation = w.peek(editor.generation).ok_or("Editor closed")?;
        let next = generation.wrapping_add(1);
        let (call, intent, ticket, confirm) = if action == "confirm" {
            let pending = w
                .peek(self.pending)
                .flatten()
                .filter(|p| p.generation == generation)
                .ok_or("Review the current design change first")?;
            let current = parse(w, self.args)?;
            let args = if pending.call.member == "undo" && current["occupied"].is_object() {
                pending.call.args.clone()
            } else {
                current
            };
            let call = self.call(w, &pending.call.member, args);
            if call != pending.call {
                return Err("Design arguments changed. Review again.".into());
            }
            let binding = Revision {
                uid: if call.member.starts_with("simulation/") {
                    format!("manual-simulation-{}", nucleus::json::sha256_hex(&call.subject).map_err(|e|e.to_string())?)
                } else {pending.ticket.clone()},
                revision: 1,
            };
            let intent = Intent::Apply {
                call: call.clone(),
                guard: pending.guard.clone(),
                binding,
                ticket: pending.ticket.clone(),
                expires_at_ms: nucleus::execution::now()
                    .timestamp_millis()
                    .saturating_add(120_000),
            };
            (call, intent, pending.ticket.clone(), true)
        } else {
            let args = if action == "undo" {
                let reply = w
                    .peek(editor.reply)
                    .ok_or("Inspect the current scene first")?;
                if !reply["head"].is_array() {
                    return Err("Inspect the current scene first".into());
                }
                let args = json!({"head":reply["head"]});
                if !parse(w, self.args).is_ok_and(|v| v["occupied"].is_object()) {
                    put(w, self.args, &args);
                }
                args
            } else if action == "writeback" {
                let id = look::field_text(w, self.part)
                    .parse::<u64>()
                    .map_err(|_| "Select the original placement ID")?;
                let a = parse(w, self.args)?;
                let mut args =
                    json!({"part":id,"bounds":[[-10,-10,-10],[10,10,10]],"proxy_m":[1,1,1]});
                for key in ["bounds", "proxy_m"] {
                    if let Some(v) = a.get(key) {
                        args[key] = v.clone();
                    }
                }
                put(w, self.args, &args);
                args
            } else {
                parse(w, self.args)?
            };
            let call = self.call(w, action, args);
            let intent = Intent::Check(call.clone());
            (call, intent, nucleus::new_uid("design"), false)
        };
        let backend = w
            .ext::<crate::driver::furnish_room::live::Setup>()
            .ok_or("Open a Cell first")?
            .0
            .clone();
        let handle = backend.runtime().ok_or("Waiting for the Cell")?;
        let engine = backend.engine().ok_or("Waiting for the Cell")?;
        let owner = engine.behaviors.owner("design")?;
        let poster = w.poster();
        w.set(editor.generation, next);
        w.set(self.pending, None);
        editor.say(
            w,
            if confirm {
                "Keeping reviewed change…"
            } else {
                "Preparing native review…"
            },
        );
        handle.spawn(async move {
            let result = owner.handle(None, intent).await.map(super::pages);
            poster.post(move |w| {
                if w.peek(editor.generation) != Some(next) {
                    return;
                }
                match result {
                    Ok((value, text)) => {
                        if confirm {
                            editor.say(w, if call.member.starts_with("simulation/") {
                                "Private simulation updated. Inspect the receipt below."
                            } else if call.member.starts_with("desk/") {
                                "Desk updated. Read it again to see available actions and edits left."
                            } else if call.member.starts_with("imported/") {
                                "Updated the selected copy. Use Inspect copy to see its elements."
                            } else if call.member=="writeback"{"Workspace position accepted. Use the original scene history to undo."}else{"Scene and site journal updated."});
                        } else {
                            let guard = value["guard"].clone();
                            w.set(
                                self.pending,
                                Some(Arc::new(Pending {
                                    generation: next,
                                    call,
                                    guard,
                                    ticket,
                                })),
                            );
                            editor.say(w, "Inspect the changes below, then confirm or discard.");
                        }
                        w.set(editor.page, 0);
                        w.set(editor.formatted, text);
                        w.set_always(editor.catalogue, Arc::new(Catalogue::default()));
                        w.set(editor.reply, value);
                    }
                    Err(message) => editor.say(w, message),
                }
            });
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nucleus::geist::{Draft, Frame};

    #[test]
    fn artifact_and_provider_commands_keep_exact_current_head_and_write_limits() {
        let head = [129u8; 32];
        for external in [false, true] {
            let mut source =
                json!({"name":"motion","budget_ms":1500,"runtime":"rule","reads":{},"actions":[]});
            let call = Call {
                owner: "design".into(),
                subject: "bench".into(),
                member: "keep".into(),
                part: vec![],
                version: 1,
                args: json!({"fields":[
                    {"name":"east","quantity":{"Centre":{"part":11,"axis":0}},"write":[-1,5]},
                    {"name":"height","quantity":{"Height":{"cell":88}}}
                ]}),
            };
            connect(&mut source, call, "policy", external).unwrap();
            let draft: Draft = serde_json::from_value(source).unwrap();
            draft.validate().unwrap();
            let mut frame = Frame::new(
                nucleus::geist::Fields::from([("design".into(), json!({"head":head}))]),
                Value::Null,
                Default::default(),
            );
            frame.model(nucleus::geist::Fields::from([("field0".into(), json!(4.))]));
            let action = frame.resolve(&draft).unwrap().actions.remove(0);
            assert!(action.1);
            assert_eq!(action.0.args["head"], json!(head));
            assert_eq!(action.0.args["commands"], json!([{"port":0,"value":4.}]));
            frame.model(nucleus::geist::Fields::from([("field0".into(), json!(9.))]));
            assert!(frame.resolve(&draft).is_err());
        }
    }
}
