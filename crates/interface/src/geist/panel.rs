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
use nucleus::geist::{Catalogue, Request};
mod connections;
mod design;
mod engineering;
mod experiments;
mod learning;
mod site;

pub(super) fn selection(w: &mut World, page: NodeIdx, target: Placed) {
    composer(w, page, Some(target));
}

pub(crate) fn composer(w: &mut World, page: NodeIdx, target: Option<Placed>) {
    let section = accordion(
        w,
        page,
        "geist-behavior",
        "Rules and models",
        move |w, body| { build(w, body, target); },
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
    nucleus::geist::graph::decode(look::field_text(w, f).as_bytes()).map_err(|e| format!("Check the JSON. {e}"))
}

fn put(w: &mut World, f: NodeIdx, value: &Value) {
    w.set_field_text(f, &value.to_string());
}

#[derive(Clone, Copy)]
struct Editor {
    generation: Signal<u64>,
    status: Signal<Arc<str>>,
    reply: Signal<Arc<Value>>,
    catalogue: Signal<Arc<Catalogue>>,
    formatted: Signal<Arc<str>>,
    draft: NodeIdx,
    view: Signal<Arc<Value>>,
    event: NodeIdx,
    binding: NodeIdx,
    ticket: NodeIdx,
    model: NodeIdx,
    job: NodeIdx,
    project: Signal<Option<(Arc<Value>, Arc<Value>)>>,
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
        let prepare = match &req {
            Request::Train { operation, .. } => operation.get("Prepare").cloned().map(Arc::new),
            _ => None,
        };
        if prepare.is_some() {
            w.set(self.project, None);
        }
        let inspect = matches!(&req, Request::Inspect { .. } | Request::ImportBinding { .. } | Request::Retarget { .. }
            | Request::OutputSignal { .. } | Request::Migrate { .. });
        let previous = (inspect || matches!(&req, Request::Rehearse {..} | Request::Plan {..}))
            .then(||look::field_text(w,self.draft));
        let job_result = matches!(&req, Request::Train{operation,..}
            if operation != "DescribeProvider" && operation.get("Prepare").is_none());
        let coverage = matches!(&req, Request::Coverage);
        let browse = Catalogue::tracks(&req).then(|| req.clone());
        let list = matches!(&req, Request::List | Request::Find { .. } | Request::History { .. })
            || matches!(&req, Request::Train{operation, ..} if operation == "List");
        handle.spawn(async move {
            let result = engine
                .geist(None, req)
                .await
                .map(|value| {
                    let mut catalogue = browse
                        .as_ref()
                        .map(|r| Catalogue::from_reply(r, &value))
                        .unwrap_or_default();
                    if list {
                        catalogue.choices.extend(saved_choices(&value));
                    }
                    (pages(value), Arc::new(catalogue))
                })
                .map_err(|e| e.to_string());
            poster.post(move |w| {
                if w.peek(self.generation) != Some(generation) {
                    return;
                }
                match result {
                    Err(e) => self.say(w, e),
                    Ok(((value, text), catalogue)) => {
                        w.set_always(self.catalogue, catalogue);
                        if let Some(inputs) = prepare {
                            w.set(self.project, Some((inputs, value.clone())));
                        }
                        let unchanged=previous.as_ref().is_none_or(|s|*s==look::field_text(w,self.draft));
                        if unchanged && inspect && value["draft"].is_object() {
                            put(w, self.draft, &value["draft"]);
                            w.set(self.view,Arc::new(value["draft"].clone()));
                        } else if previous.is_some() && let Ok(current)=parse(w,self.draft) {
                            w.set(self.view,Arc::new(current));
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
                        if job_result && let Some(id) = value["id"].as_str() {
                            w.set_field_text(self.job, id);
                        }
                        self.say(
                            w,
                            if !unchanged { "The response is for an earlier draft. Your edits have been kept." }
                            else { value[if coverage { "summary" } else { "status" }]
                                .as_str()
                                .unwrap_or("Ready. Inspect the response below.") },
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
            w.set(self.view,Arc::new(d));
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

pub(super) fn karma(w:&mut World, p:NodeIdx, draft:lince_life::karma::BehaviorDraft) {
    // The embedded editor has exactly the same authority as the standalone
    // one. No automation may grant itself access via a different entry point.
    let p=look::column(w,p,6.);
    w.part_key(p,"geist-authority");
    let shortcuts=look::column(w,p,4.);
    let editor=build(w,p,None);
    connections::karma(w,shortcuts,editor,draft);
}

fn build(w: &mut World, p: NodeIdx, target: Option<Placed>) -> Editor {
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
        "Saved behaviors start disabled. Live preview reads the selected sources and may contact a provider. Rehearse in Behavior connections to use only a recording.",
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
        catalogue: w.signal(Arc::new(Catalogue::default())),
        formatted: w.signal(Arc::<str>::from("")),
        draft: behavior,
        view: w.signal(Arc::new(draft)),
        event,
        binding,
        ticket,
        model,
        job,
        project: w.signal(None),
        response,
        page: w.signal(0),
    };
    browse(w, choice, editor, uid.as_deref());
    for (name, cmd) in [
        ("Validate", "validate"),
        ("Live preview", "preview"),
        ("Save new", "install"),
        ("Compare revisions", "revision-plan"),
    ] {
        editor.command(w, preview, name, move |w| {
            let draft = parse(w, behavior)?;
            Ok(match cmd {
                "preview" => json!({"do":"preview","draft":draft,"event":parse(w,event)?}),
                "revision-plan" => json!({"do":cmd,"draft":draft,"binding":parse(w,binding)?}),
                _ => json!({"do":cmd,"draft":draft}),
            })
        });
    }
    policy_controls(w, policy, editor);
    manage(w, lifecycle, editor);
    learning::controls(w, tools, editor);
    engineering::controls(w, tools, editor);
    experiments::controls(w, tools, editor, uid.as_deref());
    design::controls(w, tools, editor);
    accordion(w, tools, "geist-custom", "All operations", move |w, p| {
        let request = input(w, p, "Geist request", r#"{"do":"describe"}"#);
        let row = look::wrap_row(w, p);
        editor.command(w, row, "Send request", move |w| parse(w, request));
        editor.command(w, row, "Request schema", |_| {
            Ok(json!({"do":"describe","owner":"geist"}))
        });
        editor.command(w, row, "Coverage", |_| Ok(json!({"do":"coverage"})));
        let family = input(w, p, "Operation family", "");
        let row = look::wrap_row(w, p);
        editor.command(w, row, "List families", |_| {
            Ok(json!({"do":"describe","owner":"native"}))
        });
        editor.command(w,row,"Inspect family",move |w|{
            let family=look::field_text(w,family);
            Ok(json!({"do":"discover","owner":"native","query":{"family":(!family.is_empty()).then_some(family)}}))
        });
        editor.command(w, row, "Next operations", move |w| {
            let page = w.peek(editor.reply).ok_or("Inspect a family first")?;
            if page["owner"] != "native" || !page["next_query"].is_object() {
                return Err("No further operations on this page".into());
            }
            Ok(json!({"do":"discover","owner":"native","query":page["next_query"]}))
        });
    });
    editor.response(w, p);
    editor
}

fn browse(w: &mut World, p: NodeIdx, e: Editor, uid: Option<&str>) {
    let call=input(w,p,"Operation",&json!({"owner":"desktop","member":if uid.is_some_and(|s|s.starts_with("window/")){"window"}else if uid.is_some(){"item"}else{"workspace"},"subject":uid.unwrap_or(""),"version":1}).to_string());
    connections::controls(w,p,e,call,uid);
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
    let filters = input(w, p, "Discovery query", "null");
    let row = look::wrap_row(w, p);
    e.command(w, row, "Browse with query", move |w| {
        Ok(json!({"do":"discover","owner":parse(w,call)?["owner"],"query":parse(w,filters)?}))
    });
    e.command(w, row, "More results", move |w| {
        let c = w.peek(e.catalogue).ok_or("Editor closed")?;
        let req = c
            .next
            .as_ref()
            .ok_or("No further results from this owner")?;
        serde_json::to_value(req).map_err(|err| err.to_string())
    });
    e.command(w, row, "Mount and browse", move |w| {
        let operation = parse(w,call)?;
        if operation["owner"] != "desktop" || operation["subject"].as_str().is_none_or(str::is_empty) {
            return Err("Choose a desktop placement first".into());
        }
        Ok(json!({"do":"discover","owner":"desktop","query":{"subject":operation["subject"],"mount":true}}))
    });
    const PAGE: usize = 32;
    let offset = w.signal(0usize);
    let options = w.memo(move |w| {
        let menu = w.get(e.catalogue);
        let start = w.get(offset);
        menu.choices
            .iter()
            .skip(start)
            .take(PAGE)
            .cloned()
            .collect::<Vec<_>>()
    });
    let selected = w.signal(None::<usize>);
    w.effect(move |w| {
        let _ = w.get(e.catalogue);
        w.set(offset, 0);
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
                    w.set_field_text(
                        e.ticket,
                        v["ticket"]
                            .as_str()
                            .or(v["pending"].as_str())
                            .unwrap_or_default(),
                    );
                } else if let Some(id) = v["artifact"].as_str().or(v["provider"].as_str()) {
                    w.set_field_text(e.model, id);
                    e.say(w,"Selected. Check the input expressions, output names and action domains before preview.");
                } else if let Some(id) = v["job"].as_str() {
                    w.set_field_text(e.job, id);
                } else if let Some(ticket) = v["ticket"].as_str() {
                    w.set_field_text(e.ticket, ticket);
                } else {
                    let chosen = Catalogue::select_subject(&look::field_text(w, call), v);
                    put(w, call, &chosen);
                }
                w.set(selected, Some(i));
            }
        },
    );
    let row = look::wrap_row(w, p);
    for (label, forward) in [("Earlier choices", false), ("Later choices", true)] {
        look::button(w, row, label, move |w| {
            let start = w.peek(offset).unwrap_or_default();
            let count = w.peek(e.catalogue).map_or(0, |m| m.choices.len());
            if forward && start + PAGE >= count {
                return;
            }
            w.set(
                offset,
                if forward {
                    start + PAGE
                } else {
                    start.saturating_sub(PAGE)
                },
            );
            w.set(selected, None);
        });
    }
    look::status(w, p, "Available choices", move |w| {
        let menu = w.get(e.catalogue);
        let count = menu.choices.len();
        let start = w.get(offset).min(count);
        let more = if menu.next.is_some() {
            " · More results available"
        } else {
            ""
        };
        Arc::<str>::from(if count == 0 {
            "No choices on this page".to_owned()
        } else {
            format!(
                "{}–{} of {count}{more}",
                start + 1,
                (start + PAGE).min(count)
            )
        })
    });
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

fn saved_choices(v: &Value) -> Vec<(String, Value)> {
    let mut options = Vec::new();
    for row in v.as_array().into_iter().flatten() {
        if let Some(t) = row["ticket"].as_str() {
            options.push((
                format!(
                    "{} · {} · {t}",
                    row["sequence"],
                    row["status"].as_str().unwrap_or("Decision")
                ),
                json!({"ticket":t,"binding":row["binding"]}),
            ));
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
        let query = input(w, p, "Library filter and feature mapping", "{}");
        e.command(w,p,"Browse models and providers",move|w|Ok(json!({"do":"read","call":{"owner":"laboratory","member":"library","version":1,"args":parse(w,query)?}})));
        look::paragraph(
            w,
            p,
            look::SMALL,
            look::MUTED,
            "Pick an artifact or provider under Discovered features. A channel match still requires a review of the selected feature and its permissions.",
        );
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
        for (name,field) in [("Prepare model","prepare_only"),("Retire model","retire")] {
            e.command(w,p,name,move |w|{
                let draft = parse(w,e.draft)?;
                if !draft["runtime"]["model"].is_object() { return Err("Choose a model artifact first".into()); }
                let mut task = json!({"infer_artifact":draft["runtime"],"budget_ms":draft["budget_ms"]});
                task[field] = json!(true);
                Ok(json!({"do":"model","task":task}))
            });
        }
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
    let filter=input(w,p,"Find behavior by name or UID","");
    let search=look::wrap_row(w,p);
    for (label,state) in [("Find all",None),("Running",Some("enabled")),("Paused",Some("paused"))] {
        e.command(w,search,label,move|w|Ok(json!({"do":"find","status":state,"query":look::field_text(w,filter)})));
    }
    for (name, op) in [("Open", "inspect"), ("History", "history")] {
        e.command(w, row, name, move |w| {
            Ok(json!({"do":op,"binding":parse(w,e.binding)?}))
        });
    }
    let row = look::wrap_row(w, p);
    e.command(w, row, "More history", move |w| {
        let receipts = w.peek(e.reply).ok_or("Open the history first")?;
        let after = receipts
            .as_array()
            .and_then(|rows| rows.last())
            .and_then(|row| row["sequence"].as_u64())
            .ok_or("No more decisions on this page")?;
        Ok(json!({"do":"history","binding":parse(w,e.binding)?,"after":after}))
    });
    for (name, change) in [
        ("Enable", "enable"),
        ("Pause", "pause"),
        ("Resume", "resume"),
        ("Release", "release"),
        ("Disable", "disable"),
        ("Remove", "remove"),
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
        let start = w.signal(0usize);
        lince_controls::select(
            w,
            p,
            "Begin sampling",
            ["When enabled", "Wait for Karma Start"]
                .into_iter()
                .map(Arc::from)
                .collect(),
            start,
        );
        let row = look::wrap_row(w, p);
        look::button(w, row, "Add activation", move |w| {
            e.update(w,|w,d|{
            d["wake"]=json!({"changes":parse(w,changes)?,"period_ms":parse(w,period)?,"limit":parse(w,limit)?,
                "on_start":w.peek(start)==Some(1)});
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
            e.command(w,row,"Retry confirmed unapplied action",move|w|Ok(json!({"do":"redeliver",
                "binding":parse(w,e.binding)?,"ticket":look::field_text(w,e.ticket),
                "evidence":look::field_text(w,proof)})));
            for (label, applied) in [("Confirm effect", true), ("Close without effect", false)] {
                e.command(w,row,label,move|w|Ok(json!({"do":"reconcile","binding":parse(w,e.binding)?,"ticket":look::field_text(w,e.ticket),"applied":applied,"evidence":look::field_text(w,proof)})));
            }
        },
    );
    accordion(w, p, "geist-fiote", "Fiote access", move |w, p| {
        let fiote = input(w, p, "Fiote or conversation UID", "");
        look::paragraph(
            w,
            p,
            look::SMALL,
            look::MUTED,
            "A conversation can use an enabled revision. Use a Fiote UID to allow all its conversations. Replace the saved revision for changes to take effect.",
        );
        let row = look::wrap_row(w, p);
        for (label, grant) in [("Allow in draft", true), ("Remove from draft", false)] {
            look::button(w, row, label, move |w| {
                e.update(w, |w, d| {
                    let id = look::field_text(w, fiote);
                    let uid = id.trim();
                    if uid.is_empty() {
                        return Err("Choose a Fiote or conversation UID".into());
                    }
                    if d["fiotes"].is_null() {
                        d["fiotes"] = json!([]);
                    }
                    let ids = d["fiotes"]
                        .as_array_mut()
                        .ok_or("Use a list of Fiote identifiers")?;
                    ids.retain(|current| current != uid);
                    if grant {
                        ids.push(json!(uid));
                    }
                    Ok(())
                })
            });
        }
    });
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
