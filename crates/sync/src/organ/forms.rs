use super::*;

pub(super) enum Kind {
    Text,
    OptionalText,
    TextList,
    DateTime,
    Number,
    Choice(Vec<(&'static str, Value)>),
    Scope,
    Hidden(Signal<String>),
    Organ(Node),
    Value(Signal<Value>),
}

pub(super) struct F(pub &'static str, pub String, pub Kind, pub Value);

pub(super) fn text(path: &'static str, caption: &str, value: &str) -> F {
    F(path, caption.into(), Kind::Text, json!(value))
}

pub(super) fn boolean() -> Kind {
    Kind::Choice(vec![("On", json!(true)), ("Off", json!(false))])
}

pub(super) fn line(w: &mut W, p: Node, s: &str) {
    let label = look::paragraph(w, p, look::BODY, look::INK, s);
    look::copyable_output(w, label);
}

#[derive(Clone, Copy)]
enum Parse {
    Text,
    Optional,
    List,
    Time,
    Number,
}

pub(super) type Then = Rc<dyn Fn(&mut W, Node, &Value)>;

enum Input {
    Text(Node, Parse),
    Choice(Signal<Value>),
    Scope(Signal<&'static str>, Node),
    Hidden(Signal<String>),
    Organ(Node),
    Value(Signal<Value>),
}

fn gated(
    w: &mut W,
    parent: Node,
    caption: &str,
    enabled: bool,
    f: impl Fn(&mut W) + 'static,
) -> Node {
    let n = look::button(w, parent, caption, move |w| {
        if enabled {
            f(w);
        }
    });
    if !enabled {
        w.semantics(
            n,
            Semantics {
                role: Role::Button,
                name: Some(caption.into()),
                disabled: true,
                ..Default::default()
            },
        );
    }
    n
}

pub(super) fn form(
    p: &Rc<Panel>,
    w: &mut W,
    parent: Node,
    caption: &str,
    payload: Value,
    fields: Vec<F>,
    confirm: Option<&'static str>,
) -> Vec<Node> {
    form_then(p, w, parent, caption, payload, fields, confirm, None, true)
}

#[expect(
    clippy::too_many_arguments,
    reason = "the old form's arguments, its answer's view and whether it can act"
)]
pub(super) fn form_then(
    p: &Rc<Panel>,
    w: &mut W,
    parent: Node,
    caption: &str,
    payload: Value,
    fields: Vec<F>,
    confirm: Option<&'static str>,
    then: Option<Then>,
    enabled: bool,
) -> Vec<Node> {
    let style = match payload["action"].as_str() {
        Some("social") if matches!(payload["request"]["command"].as_str(), Some("search" | "save-draft" | "save-profile")) => look::ActionStyle::Primary,
        Some(
            "delete-record"
            | "forget-organ-contact"
            | "revoke-organ-login"
            | "roster-revoke-cell"
            | "mailbox-stop-carrying"
            | "mailbox-remove-pickup",
        ) => look::ActionStyle::Destructive,
        Some(
            "register-organ"
            | "edit-record-text"
            | "add-known-organ"
            | "roster-create-organ"
            | "roster-join-organ",
        ) => look::ActionStyle::Primary,
        _ => look::ActionStyle::Normal,
    };
    let container = look::stack(w, parent);
    let mut inputs = Vec::new();
    let mut editors = Vec::new();
    for F(path, caption, kind, value) in fields {
        match kind {
            Kind::Organ(n) => {
                inputs.push((path, Input::Organ(n)));
                continue;
            }
            Kind::Hidden(s) => {
                inputs.push((path, Input::Hidden(s)));
                continue;
            }
            Kind::Value(s) => {
                inputs.push((path, Input::Value(s)));
                continue;
            }
            _ => {}
        }
        let field = look::stack(w, container);
        match kind {
            Kind::Choice(options) => {
                let chosen = w.signal(value);
                let names: Vec<(&'static str, Value)> = options.clone();
                let n = w.bound_label(
                    field,
                    LayoutStyle::default().w(Sizing::Fill(1.)),
                    look::text(look::BODY, look::INK),
                    move |w| {
                        let v = w.get(chosen);
                        let name = names.iter().find(|(_, o)| *o == v).map_or("", |(n, _)| n);
                        format!("{} · {}", look::tr_text(&caption), look::tr_text(name)).into()
                    },
                );
                w.semantics(
                    n,
                    Semantics {
                        role: Role::Label,
                        ..Default::default()
                    },
                );
                let row = look::wrap_row(w, field);
                for (name, option) in options {
                    let value = option.clone();
                    let b = gated(w, row, look::tr_text(name), enabled, move |w| {
                        w.set(chosen, option.clone())
                    });
                    look::bind_button_selection(w, b, move |w| w.get(chosen) == value);
                }
                inputs.push((path, Input::Choice(chosen)));
            }
            Kind::Scope => {
                let names: Vec<&str> = value
                    .as_array()
                    .map(|a| a.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                let mode = w.signal(if value.is_null() {
                    "all"
                } else if names.is_empty() {
                    "none"
                } else {
                    "some"
                });
                let n = w.bound_label(
                    field,
                    LayoutStyle::default().w(Sizing::Fill(1.)),
                    look::text(look::BODY, look::INK),
                    move |w| {
                        let name = match w.get(mode) {
                            "all" => "All fields",
                            "none" => "Minimum only",
                            _ => "Named fields",
                        };
                        format!("{} · {}", look::tr_text(&caption), look::tr_text(name)).into()
                    },
                );
                w.semantics(
                    n,
                    Semantics {
                        role: Role::Label,
                        ..Default::default()
                    },
                );
                let row = look::wrap_row(w, field);
                for (name, m) in [
                    ("All fields", "all"),
                    ("Named fields", "some"),
                    ("Minimum only", "none"),
                ] {
                    let b = gated(w, row, name, enabled, move |w| w.set(mode, m));
                    look::bind_button_selection(w, b, move |w| w.get(mode) == m);
                }
                let text = crate::field(
                    w,
                    field,
                    "Field names, separated by commas",
                    &names.join(", "),
                    4096,
                );
                inputs.push((path, Input::Scope(mode, text)));
            }
            kind => {
                let initial = match &kind {
                    Kind::DateTime => value
                        .as_i64()
                        .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                        .map(|t| t.to_rfc3339())
                        .unwrap_or_default(),
                    Kind::TextList => value
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join(", ")
                        })
                        .unwrap_or_default(),
                    _ => value.as_str().map_or_else(
                        || {
                            if value.is_null() {
                                String::new()
                            } else {
                                value.to_string()
                            }
                        },
                        str::to_owned,
                    ),
                };
                let width = match kind {
                    Kind::Number => look::FieldWidth::Columns(16),
                    Kind::DateTime => look::FieldWidth::Columns(32),
                    _ => look::FieldWidth::Full,
                };
                let n = look::sized_field(w, field, look::tr_text(&caption), &initial, 8192, width);
                editors.push(n);
                let parse = match kind {
                    Kind::Number => Parse::Number,
                    Kind::OptionalText => Parse::Optional,
                    Kind::TextList => Parse::List,
                    Kind::DateTime => Parse::Time,
                    _ => Parse::Text,
                };
                inputs.push((path, Input::Text(n, parse)));
            }
        }
    }
    let inputs = Rc::new(inputs);
    let out = look::stack(w, container);
    let answer = w.signal(Value::Null);
    let asking = w.signal(None::<Value>);
    let build = Rc::new({
        let inputs = inputs.clone();
        move |w: &W| -> Result<Value, String> {
            let mut v = payload.clone();
            for (path, input) in inputs.iter() {
                let got = match input {
                    Input::Text(n, parse) => {
                        let text = crate::value(w, *n);
                        match parse {
                            Parse::Number => serde_json::from_str::<Value>(text.trim()).ok().filter(Value::is_number).ok_or_else(|| format!("Enter a number for {}", w.rows.semantics.get(n).and_then(|s|s.name.as_deref()).unwrap_or("this field")))?,
                            Parse::Optional if text.trim().is_empty() => Value::Null,
                            Parse::Optional => json!(text.trim()),
                            Parse::List => json!(text.split([',', '\n']).map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>()),
                            Parse::Time if text.trim().is_empty() => Value::Null,
                            Parse::Time => json!(chrono::DateTime::parse_from_rfc3339(text.trim()).map_err(|_| "Use a date, time and timezone, for example 2026-10-17T15:00:00-03:00")?.timestamp()),
                            Parse::Text => json!(text),
                        }
                    }
                    Input::Choice(s) => w.peek(*s).unwrap_or_default(),
                    Input::Scope(mode, n) => match w.peek(*mode).unwrap_or("all") {
                        "all" => Value::Null,
                        "none" => json!([]),
                        _ => json!(
                            crate::value(w, *n)
                                .split(',')
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .collect::<Vec<_>>()
                        ),
                    },
                    Input::Organ(n) => {
                        let uid = crate::value(w, *n);
                        if uid.trim().is_empty() {
                            return Err(look::tr_text("Choose an Organ").to_owned());
                        }
                        json!(uid.trim())
                    }
                    Input::Hidden(s) => json!(w.peek(*s).unwrap_or_default()),
                    Input::Value(s) => w.peek(*s).unwrap_or_default(),
                };
                *v.pointer_mut(path).ok_or("Invalid form field")? = got;
            }
            Ok(v)
        }
    });
    let panel = p.clone();
    let disabled = if enabled { p.busy } else { w.signal(true) };
    let prepare = build.clone();
    let send = look::action_button(
        w,
        container,
        look::tr_text(caption),
        disabled,
        style,
        move |w| match prepare(w) {
            Ok(v) if confirm.is_some() => w.set(asking, Some(v)),
            Ok(v) => super::submit(&panel, w, v, answer),
            Err(e) => w.set(panel.feedback(), e.into()),
        },
    );
    let panel = p.clone();
    w.effect(move |w| {
        let question = w.get(asking);
        let result = w.get(answer);
        w.untrack(|w| {
            if let (Some(v), Some(q)) = (question, confirm) {
                let warning = look::paragraph(w,out,look::BODY,look::WARNING,q);
                look::copyable_output(w,warning);
                if let Some(uid) = v["organ_uid"].as_str() {
                    line(w, out, &format!("Organ · {uid}"));
                }
                if v["action"] == "social" && v["request"]["command"] == "save-profile" {
                    let request = &v["request"];
                    for claim in rows(&request["fields"], "claims") {
                        line(w, out, &super::answers::claim_confirmation(claim));
                    }
                    for key in ["name", "description", "area", "contact", "avatar", "banner"] {
                        line(w, out, &format!("{key}: {}", request["fields"][key].as_str().unwrap_or("none")));
                    }
                    line(w, out, &format!("Chosen hosts: {}", request["destinations"]));
                    line(w, out, "Exact addresses or personal contact details entered above become public. Previous public copies can remain.");
                }
                let p = panel.clone();
                let current = build.clone();
                let confirm = look::action_button(w, out, look::tr_text("Confirm"), disabled, style, move |w| {
                    if w.peek(asking).flatten().as_ref() != Some(&v) { return; }
                    w.set(asking, None);
                    w.set_focus(Some(send));
                    match current(w) {
                        Ok(now) if now == v => super::submit(&p, w, now, answer),
                        Ok(_) => w.set(p.feedback(), "The form changed. Review it and ask to confirm again.".into()),
                        Err(e) => w.set(p.feedback(), e.into()),
                    }
                });
                button(w, out, look::tr_text("Cancel"), move |w| {
                    w.set(asking, None);
                    w.set_focus(Some(send));
                });
                w.reveal_after_layout(confirm);
            } else if let Some(then) = then.as_ref() {
                if !result.is_null() {
                    then(w, out, &result);
                }
            } else {
                if result.get("created").is_some() && result["warnings"].is_array() {
                    for warning in rows(&result,"warnings").iter().filter_map(Value::as_str) {
                        line(w,out,warning);
                    }
                    if let Some(id)=result["created"].as_str(){line(w,out,&format!("Created · {id}"));}
                } else { info(w, out, &result); }
            }
        });
    });
    editors
}

pub(super) fn request(p: &Rc<Panel>, w: &mut W, parent: Node, caption: &str, payload: Value) {
    form(p, w, parent, caption, payload, Vec::new(), None);
}
