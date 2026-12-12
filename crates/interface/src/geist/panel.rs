//! A selection and Laboratory share the same editor. Responses return through
//! Content with a generation check. A closed editor cannot receive a late reply.
use super::*;
use lince_content::{
    reactive::Signal,
    style::{LayoutStyle, Sizing},
    vocab::Placed,
};
use lince_controls::{DropdownDef, dropdown, look};
use lince_workspace::accordion::accordion;
use nucleus::geist::Request;
mod design;
mod learning;

pub(super) fn selection(w: &mut World, page: NodeIdx, target: Placed) {
    composer(w, page, Some(target));
}

pub(crate) fn composer(w: &mut World, page: NodeIdx, target: Option<Placed>) {
    let section = accordion(
        w,
        page,
        "geist-behavior",
        "Rules and models",
        move |w, body| build(w, body, target),
    );
    w.part_key(section, "geist-authority");
}

fn input(w: &mut World, p: NodeIdx, label: &str, value: &str) -> NodeIdx {
    look::label(w, p, look::SMALL, look::MUTED, label);
    look::input(
        w,
        p,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        label,
        value,
        1 << 20,
    )
}

fn parse(w: &World, f: NodeIdx) -> Result<Value, String> {
    serde_json::from_str(&look::field_text(w, f)).map_err(|e| format!("Check the JSON. {e}"))
}

fn put(w: &mut World, f: NodeIdx, value: &Value) {
    w.set_field_text(f, &value.to_string());
}

#[derive(Clone, Copy)]
struct Editor {
    generation: Signal<u64>,
    status: Signal<Arc<str>>,
    reply: Signal<Arc<Value>>,
    formatted: Signal<Arc<str>>,
    draft: NodeIdx,
    event: NodeIdx,
    binding: NodeIdx,
    ticket: NodeIdx,
    model: NodeIdx,
    job: NodeIdx,
    project: Signal<Arc<Value>>,
    response: NodeIdx,
    page: Signal<usize>,
}

// Materialize the text on the request task. Do not expand it to a Vec<char>
// or walk through every preceding page when the user advances one page.
fn pages(value: Value) -> (Arc<Value>, Arc<str>) {
    let text = if value.as_object().is_some_and(|m| m.len() > 64) {
        value.to_string()
    } else {
        serde_json::to_string_pretty(&value).unwrap_or_default()
    };
    (Arc::new(value), Arc::from(text))
}

impl Editor {
    fn say(self, w: &mut World, message: impl Into<Arc<str>>) {
        w.set(self.status, message.into());
    }

    fn send(self, w: &mut World, request: Value) -> Result<(), String> {
        let req: Request = serde_json::from_value(request).map_err(|e| e.to_string())?;
        let backend = w
            .ext::<crate::driver::furnish_room::live::Setup>()
            .ok_or("Open a Cell to manage behaviors")?
            .0
            .clone();
        let handle = backend.runtime().ok_or("Waiting for the Cell")?;
        let engine = backend.engine().ok_or("Waiting for the Cell")?;
        let poster = w.poster();
        let generation = w
            .peek(self.generation)
            .ok_or("Editor closed")?
            .wrapping_add(1);
        w.set(self.generation, generation);
        self.say(w, "Working…");
        let prepare =
            matches!(&req,Request::Train{operation,..} if operation.get("Prepare").is_some());
        let inspect = matches!(&req, Request::Inspect { .. });
        handle.spawn(async move {
            let result = engine
                .geist(None, req)
                .await
                .map(pages)
                .map_err(|e| e.to_string());
            poster.post(move |w| {
                if w.peek(self.generation) != Some(generation) {
                    return;
                }
                match result {
                    Err(e) => self.say(w, e),
                    Ok((value, text)) => {
                        if prepare {
                            w.set(self.project, value.clone());
                        }
                        if inspect && value["draft"].is_object() {
                            put(w, self.draft, &value["draft"]);
                        }
                        if value["binding"]["uid"].is_string() {
                            put(w, self.binding, &value["binding"]);
                        }
                        if let Some(ticket) = value["ticket"]
                            .as_str()
                            .or_else(|| value["pending"].as_str())
                        {
                            w.set_field_text(self.ticket, ticket);
                        }
                        if let Some(artifact) = value["artifact"].as_str() {
                            w.set_field_text(self.model, artifact);
                        }
                        if let Some(id) = value["id"].as_str() {
                            w.set_field_text(self.job, id);
                        }
                        self.say(
                            w,
                            value["status"]
                                .as_str()
                                .unwrap_or("Ready. Inspect the response below."),
                        );
                        w.set(self.page, 0);
                        w.set(self.formatted, text);
                        w.set(self.reply, value);
                    }
                }
            });
        });
        Ok(())
    }

    fn command(
        self,
        w: &mut World,
        p: NodeIdx,
        label: &str,
        make: impl Fn(&World) -> Result<Value, String> + 'static,
    ) {
        look::button(w, p, label, move |w| {
            if let Err(reason) = make(w).and_then(|v| self.send(w, v)) {
                self.say(w, reason);
            }
        });
    }

    fn update(self, w: &mut World, f: impl FnOnce(&World, &mut Value) -> Result<(), String>) {
        let result = parse(w, self.draft).and_then(|mut d| {
            if !d.is_object() {
                return Err("Start with a behavior draft".into());
            }
            f(w, &mut d)?;
            serde_json::from_value::<nucleus::geist::Draft>(d.clone())
                .map_err(|e| e.to_string())?;
            put(w, self.draft, &d);
            Ok(())
        });
        self.say(
            w,
            result
                .err()
                .unwrap_or_else(|| "Draft changed. Preview before saving.".into()),
        );
    }

    fn response(self, w: &mut World, p: NodeIdx) {
        let row = look::wrap_row(w, p);
        for (label, forward) in [("Previous page", false), ("Next page", true)] {
            look::button(w, row, label, move |w| {
                let page = w.peek(self.page).unwrap_or_default();
                w.set(
                    self.page,
                    if forward {
                        page.saturating_add(1).min(
                            w.peek(self.formatted)
                                .map_or(0, |s| s.len().saturating_sub(1) / 1000),
                        )
                    } else {
                        page.saturating_sub(1)
                    },
                );
            });
        }
        w.effect(move |w| {
            let text = w.get(self.formatted);
            let pages = text.len().div_ceil(1000).max(1);
            let page = w.get(self.page).min(pages - 1);
            let start = text.floor_char_boundary(page * 1000);
            let end = text.floor_char_boundary(((page + 1) * 1000).min(text.len()));
            let chunk = &text[start..end];
            w.set_field_text(self.response, &chunk.replace('\n', " "));
            look::label(
                w,
                p,
                look::SMALL,
                look::MUTED,
                &format!("Page {} of {}", page + 1, pages),
            );
            for line in chunk.lines().take(60) {
                look::paragraph(w, p, look::SMALL, look::INK, line);
            }
        });
    }
}

fn build(w: &mut World, p: NodeIdx, target: Option<Placed>) {
    let uid = match target {
        Some(Placed::Item(id)) => subject(w, id),
        Some(Placed::Window(id)) => presentation::uid(w, id),
        None => None,
    };
    let attached = target.and_then(|t| {
        w.ext::<lince_component_hosts::ItemRecords>()
            .and_then(|h| w.untrack(|w| (h.attached)(w, t)))
    });
    let mut reads = json!({});
    if let Some(id) = &uid {
        reads["selection"] = json!({"owner":"desktop","member":if id.starts_with("window/"){"window"}else{"item"},"subject":id,"version":1});
    }
    if let Some(id) = attached.filter(|s| !s.is_empty()) {
        reads["record"] = json!({"owner":"protein","member":"record","subject":id,"version":1});
    }
    let draft = json!({"name":"Behavior","reads":reads,"runtime":"rule","result":{"read":"/reads"},"budget_ms":5000,"actions":[]});
    look::paragraph(
        w,
        p,
        look::BODY,
        look::INK,
        "Choose what to read and change. Preview works without applying the actions. Saved behaviors start disabled.",
    );
    let status = w.signal(Arc::<str>::from(
        "Choose a feature or open a saved behavior.",
    ));
    look::status(w, p, "Behavior status", move |w| w.get(status));
    let choice = look::column(w, p, 6.);
    let behavior = input(w, p, "Behavior draft", &draft.to_string());
    let event = input(w, p, "Input event", "{}");
    let preview = look::wrap_row(w, p);
    let policy = look::column(w, p, 6.);
    let model = input(w, policy, "Artifact ID or provider", "");
    let binding = input(w, p, "Saved binding", "null");
    let ticket = input(w, p, "Decision ticket", "");
    let lifecycle = look::column(w, p, 6.);
    let job = input(w, p, "Training job ID", "");
    let tools = look::column(w, p, 6.);
    let response = input(w, p, "Response text", "");
    let editor = Editor {
        status,
        generation: w.signal(0),
        reply: w.signal(Arc::new(Value::Null)),
        formatted: w.signal(Arc::<str>::from("")),
        draft: behavior,
        event,
        binding,
        ticket,
        model,
        job,
        project: w.signal(Arc::new(Value::Null)),
        response,
        page: w.signal(0),
    };
    browse(w, choice, editor, uid.as_deref());
    for (name, cmd) in [
        ("Validate", "validate"),
        ("Preview", "preview"),
        ("Save new", "install"),
        ("Replace saved", "replace"),
    ] {
        editor.command(w, preview, name, move |w| {
            let draft = parse(w, behavior)?;
            Ok(match cmd {
                "preview" => json!({"do":"preview","draft":draft,"event":parse(w,event)?}),
                "replace" => json!({"do":"install","draft":draft,"replace":parse(w,binding)?}),
                _ => json!({"do":cmd,"draft":draft}),
            })
        });
    }
    policy_controls(w, policy, editor);
    manage(w, lifecycle, editor);
    learning::controls(w, tools, editor);
    design::controls(w, tools, editor);
    accordion(w, tools, "geist-custom", "All operations", move |w, p| {
        let request = input(w, p, "Geist request", r#"{"do":"describe"}"#);
        let row = look::wrap_row(w, p);
        editor.command(w, row, "Send request", move |w| parse(w, request));
        editor.command(w, row, "Request schema", |_| {
            Ok(json!({"do":"describe","owner":"geist"}))
        });
        editor.command(w, row, "Coverage", |_| Ok(json!({"do":"coverage"})));
    });
    editor.response(w, p);
}

fn browse(w: &mut World, p: NodeIdx, e: Editor, uid: Option<&str>) {
    let call=input(w,p,"Operation",&json!({"owner":"desktop","member":if uid.is_some_and(|s|s.starts_with("window/")){"window"}else if uid.is_some(){"item"}else{"workspace"},"subject":uid.unwrap_or(""),"version":1}).to_string());
    let row = look::wrap_row(w, p);
    e.command(w, row, "Owners", |_| Ok(json!({"do":"describe"})));
    e.command(w, row, "Browse", move |w| {
        let c = parse(w, call)?;
        let query = if c["subject"].as_str().is_some_and(|s| !s.is_empty()) {
            json!({"subject":c["subject"]})
        } else {
            Value::Null
        };
        Ok(json!({"do":"discover","owner":c["owner"],"query":query}))
    });
    e.command(w, row, "Operations", move |w| {
        Ok(json!({"do":"describe","owner":parse(w,call)?["owner"]}))
    });
    e.command(w, row, "Parameters", move |w| {
        let c = parse(w, call)?;
        Ok(json!({"do":"describe","owner":c["owner"],"member":c["member"]}))
    });
    e.command(w, row, "Check action", move |w| {
        Ok(json!({"do":"offer","call":parse(w,call)?,"write":true}))
    });
    e.command(w, row, "Read", move |w| {
        Ok(json!({"do":"read","call":parse(w,call)?}))
    });
    let options = w.memo(move |w| selections(w.get(e.reply).as_ref()));
    let selected = w.signal(None::<usize>);
    w.effect(move |w| {
        let _ = w.get(e.reply);
        w.set(selected, None);
    });
    dropdown(
        w,
        p,
        DropdownDef {
            name: "Discovered features",
            placeholder: "Choose from the latest response",
        },
        move |w| {
            w.read(options)
                .iter()
                .map(|(s, _)| Arc::from(s.as_str()))
                .collect()
        },
        move |w| w.get(selected),
        move |w, i| {
            if let Some((_, v)) = w.read(options).get(i) {
                if v["binding"].is_object() {
                    put(w, e.binding, &v["binding"]);
                    w.set_field_text(e.ticket, v["pending"].as_str().unwrap_or_default());
                } else if let Some(id) = v["job"].as_str() {
                    w.set_field_text(e.job, id);
                } else if let Some(ticket) = v["ticket"].as_str() {
                    w.set_field_text(e.ticket, ticket);
                } else {
                    put(w, call, v);
                }
                w.set(selected, Some(i));
            }
        },
    );
    let name = input(w, p, "Reading name", "input");
    let row = look::wrap_row(w, p);
    look::button(w, row, "Add reading", move |w| {
        e.update(w, |w, d| {
            let key = look::field_text(w, name);
            if d["reads"].get(&key).is_some() {
                return Err("Choose a new reading name".into());
            }
            if !d["reads"].is_object() {
                return Err("Use named readings".into());
            }
            d["reads"][key] = parse(w, call)?;
            Ok(())
        })
    });
    look::button(w, row, "Add action", move |w| {
        e.update(w, |w, d| {
            if d.get("actions").is_none() {
                d["actions"] = json!([]);
            }
            d["actions"]
                .as_array_mut()
                .ok_or("Use a list of actions")?
                .push(json!({"call":parse(w,call)?}));
            Ok(())
        })
    });
    accordion(
        w,
        p,
        "geist-slots",
        "Map a decision to an action",
        move |w, p| {
            let condition = input(w, p, "Act when", r#"{"literal":true}"#);
            let path = input(w, p, "Parameter path", "/fraction/0");
            let value = input(w, p, "Expression", r#"{"read":"/model/output"}"#);
            let domain = input(
                w,
                p,
                "Allowed values",
                r#"{"number":{"min":0,"max":1,"unit":"1"}}"#,
            );
            look::button(w, p, "Map last action", move |w| {
                e.update(w, |w, d| {
                    let a = d["actions"]
                        .as_array_mut()
                        .and_then(|a| a.last_mut())
                        .filter(|a| a.is_object())
                        .ok_or("Add an action first")?;
                    a["when"] = parse(w, condition)?;
                    let key = look::field_text(w, path);
                    if !key.is_empty() {
                        if !a["slots"].is_null() && !a["slots"].is_object() {
                            return Err("Use named action slots".into());
                        }
                        a["slots"][key] =
                            json!({"domain":parse(w,domain)?,"value":parse(w,value)?});
                    }
                    Ok(())
                })
            });
        },
    );
}

fn selections(v: &Value) -> Vec<(String, Value)> {
    let mut options = Vec::new();
    let each = |name: &str| v[name].as_array().into_iter().flatten();
    for name in each("owners").filter_map(Value::as_str) {
        options.push((name.to_owned(), json!({"owner":name,"version":1})));
    }
    for member in each("members").filter_map(Value::as_str) {
        options.push((
            member.to_owned(),
            json!({"owner":v["owner"],"member":member,"version":1,"args":{}}),
        ));
    }
    for worker in each("workers").filter_map(Value::as_str) {
        options.push((format!("Study · {worker}"), json!({"owner":"laboratory","version":1,
            "member":"study","args":{"method":worker,"input":"","parameters":"","trust_local":false}})));
    }
    for entry in each("items").filter(|i| i["create"].is_object()) {
        options.push((
            format!("Add · {}", entry["name"].as_str().unwrap_or_default()),
            entry["create"].clone(),
        ));
    }
    for entry in each("commands").filter(|i| i["member"].is_string()) {
        options.push((
            format!("Command · {}", entry["name"].as_str().unwrap_or_default()),
            json!({"owner":"desktop","member":entry["member"],"version":1}),
        ));
    }
    for window in each("windows") {
        options.push((
            format!("Window · {}", window["title"]),
            json!({"owner":"desktop","member":"window","subject":window["uid"],"version":1}),
        ));
    }
    for item in each("items").filter(|i| i["uid"].is_string()) {
        options.push((
            format!("{} · {}", item["title"], item["uid"]),
            json!({"owner":"desktop","member":"item","subject":item["uid"],"version":1}),
        ));
    }
    for c in each("controls") {
        let name = c["name"]
            .as_str()
            .or_else(|| c["role"].as_str())
            .unwrap_or("Control");
        for member in std::iter::once("control").chain(
            c["members"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str),
        ) {
            let args = match member {
                "set" => json!({"fraction":[0.5,0.5]}),
                "replace" | "insert" | "text" => json!({"text":""}),
                "key" => json!({"symbol":0}),
                "press" => json!({"point":[0,0]}),
                "wheel" => json!({"steps":[0,1]}),
                "hover" => json!({"inside":true}),
                "hold" => json!({"point":[0,0],"travel":[0,0]}),
                "drop" => json!({"target":null,"world":[0,0],"output":0}),
                "paste" => json!({"mime":c["paste_types"][0],"bytes":[]}),
                _ => Value::Null,
            };
            options.push((format!("{name} · {member}"),json!({"owner":"desktop","member":member,"subject":v["uid"],"version":1,"part":c["part"],"args":args})));
        }
    }
    for row in v.as_array().into_iter().flatten() {
        if let Some(t) = row["ticket"].as_str() {
            options.push((t.to_owned(), json!({"ticket":t})));
        } else if row["binding"].is_object() {
            options.push((format!("{} · {}", row["name"], row["status"]), row.clone()));
        } else if let Some(id) = row["id"].as_str() {
            options.push((format!("{id} · {}", row["status"]), json!({"job":id})));
        }
    }
    options
}

fn policy_controls(w: &mut World, p: NodeIdx, e: Editor) {
    accordion(w, p, "geist-policy", "Rule or model", move |w, p| {
        let choice = w.signal(0usize);
        lince_controls::select(
            w,
            p,
            "Decision source",
            [
                "Rule",
                "Model artifact",
                "Numeric provider",
                "Structured provider",
            ]
            .into_iter()
            .map(Arc::from)
            .collect(),
            choice,
        );
        let ins = input(w, p, "Input expressions", r#"[{"read":"/event/input"}]"#);
        let outs = input(w, p, "Output names", r#"["output"]"#);
        let result = input(w, p, "Result expression", r#"{"read":"/event"}"#);
        look::paragraph(
            w,
            p,
            look::SMALL,
            look::MUTED,
            "Read /reads, /event, /memory or /model. For a structured provider, give an object of named inputs and one of allowed output domains.",
        );
        look::button(w, p, "Use decision source", move |w| {
            e.update(w,|w,d|{
            let name=look::field_text(w,e.model);
            let runtime=match w.peek(choice).unwrap_or_default(){
                0=>json!("rule"),
                1=>json!({"model":{"artifact":name,"inputs":parse(w,ins)?,"outputs":parse(w,outs)?}}),
                2=>json!({"service":{"provider":name,"inputs":parse(w,ins)?,"outputs":parse(w,outs)?}}),
                _=>json!({"structured":{"provider":name,"inputs":parse(w,ins)?,"outputs":parse(w,outs)?}}),
            };
            d["runtime"]=runtime;
            d["result"]=parse(w,result)?;
            Ok(())
        })
        });
        let socket = input(w, p, "Local provider socket", "");
        let row = look::wrap_row(w, p);
        for (label, attach) in [("Connect provider", true), ("Disconnect provider", false)] {
            e.command(w,row,label,move|w|Ok(json!({"do":"provider","name":look::field_text(w,e.model),"socket":attach.then(||look::field_text(w,socket))})));
        }
        let person = input(w, p, "Provider recipient UID", "");
        let row = look::wrap_row(w, p);
        for (label, attach) in [
            ("Connect for person", true),
            ("Withdraw from person", false),
        ] {
            e.command(w,row,label,move|w|Ok(json!({"do":"provider-for","person":look::field_text(w,person),
                "name":look::field_text(w,e.model),"socket":attach.then(||look::field_text(w,socket))})));
        }
        let task = input(w, p, "Import, verify or evaluate a model", "{}");
        e.command(w, p, "Run model task", move |w| {
            Ok(json!({"do":"model","task":parse(w,task)?}))
        });
    });
}

fn manage(w: &mut World, p: NodeIdx, e: Editor) {
    let row = look::wrap_row(w, p);
    e.command(w, row, "Saved behaviors", |_| Ok(json!({"do":"list"})));
    for (name, op) in [("Open", "inspect"), ("History", "history")] {
        e.command(w, row, name, move |w| {
            Ok(json!({"do":op,"binding":parse(w,e.binding)?}))
        });
    }
    let row = look::wrap_row(w, p);
    for (name, change) in [
        ("Enable", "enable"),
        ("Pause", "pause"),
        ("Resume", "resume"),
        ("Release", "release"),
        ("Disable", "disable"),
    ] {
        e.command(w, row, name, move |w| {
            Ok(json!({"do":"change","change":change,"binding":parse(w,e.binding)?}))
        });
    }
    let row = look::wrap_row(w, p);
    for (name, review) in [("Propose", true), ("Run", false)] {
        e.command(w, row, name, move |w| {
            Ok(
                json!({"do":"invoke","binding":parse(w,e.binding)?,"event":parse(w,e.event)?,
            "ticket":Pid::generate().ulid(),"review":review}),
            )
        });
    }
    e.command(w,row,"Replay",move|w|Ok(json!({"do":"replay","binding":parse(w,e.binding)?,"ticket":look::field_text(w,e.ticket)})));
    for (label, accept) in [("Approve", true), ("Decline", false)] {
        e.command(w,row,label,move|w|Ok(json!({"do":"review","binding":parse(w,e.binding)?,"ticket":look::field_text(w,e.ticket),"accept":accept})));
    }
    accordion(w, p, "geist-subscribe", "Watch and record", move |w, p| {
        look::paragraph(
            w,
            p,
            look::BODY,
            look::INK,
            "Enter reading names to run on changes. An empty list runs on a timer. For demonstrations, use a result expression with no actions. Save and enable the draft to begin.",
        );
        let changes = input(w, p, "Readings to watch", r#"["input"]"#);
        let period = input(w, p, "Sampling period in milliseconds", "1000");
        let limit = input(w, p, "Maximum decisions", "100");
        let row = look::wrap_row(w, p);
        look::button(w, row, "Add activation", move |w| {
            e.update(w,|w,d|{
            d["wake"]=json!({"changes":parse(w,changes)?,"period_ms":parse(w,period)?,"limit":parse(w,limit)?});
            Ok(())
        })
        });
        look::button(w, row, "Manual only", move |w| {
            e.update(w, |_, d| {
                d["wake"] = Value::Null;
                Ok(())
            })
        });
    });
    accordion(
        w,
        p,
        "geist-recover",
        "Resolve an interrupted action",
        move |w, p| {
            look::paragraph(
                w,
                p,
                look::SMALL,
                look::MUTED,
                "Replay the ticket and inspect the affected owner. Recording its outcome never repeats an action.",
            );
            let proof = input(w, p, "Owner receipt or evidence", "");
            let row = look::wrap_row(w, p);
            for (label, applied) in [("Confirm effect", true), ("Close without effect", false)] {
                e.command(w,row,label,move|w|Ok(json!({"do":"reconcile","binding":parse(w,e.binding)?,"ticket":look::field_text(w,e.ticket),"applied":applied,"evidence":look::field_text(w,proof)})));
            }
        },
    );
    accordion(w, p, "geist-karma", "Karma activation", move |w, p| {
        let program = input(w, p, "Karma Program UID", "");
        let template = input(w, p, "Event template", "");
        let target = input(w, p, "Consequence target", "");
        let grant = input(
            w,
            p,
            "Activation",
            r#"{"operation":"decide","budget_ms":5000,"review":true}"#,
        );
        look::button(w, p, "Allow Program in draft", move |w| {
            e.update(w, |w, d| {
                if d.get("karma").is_none() {
                    d["karma"] = json!([]);
                }
                let ids = d["karma"].as_array_mut().ok_or("Use a list of Programs")?;
                let uid = json!(look::field_text(w, program));
                if !ids.contains(&uid) {
                    ids.push(uid);
                }
                Ok(())
            })
        });
        look::paragraph(
            w,
            p,
            look::SMALL,
            look::MUTED,
            "Save and enable the draft before connecting the Program. Use the current binding revision.",
        );
        let row = look::wrap_row(w, p);
        for (name, on) in [("Connect", true), ("Disconnect", false)] {
            e.command(w,row,name,move|w|{
                let mut b=Value::Null;
                if on {
                    b=parse(w,grant)?;
                    let id=parse(w,e.binding)?;
                    if !b.is_object(){return Err("Use an activation object".into());}
                    b["uid"]=id["uid"].clone();
                    b["revision"]=id["revision"].clone();
                }
                Ok(json!({"do":"connect","program":look::field_text(w,program),"template":look::field_text(w,template),"target":look::field_text(w,target),"binding":b}))
            });
        }
        e.command(w,row,"Trigger",move|w|Ok(json!({"do":"trigger","program":look::field_text(w,program),"ticket":Pid::generate().ulid()})));
    });
}
