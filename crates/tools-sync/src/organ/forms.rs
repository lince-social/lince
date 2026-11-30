//! The old Organ Castle's forms (`organ_castle/forms.rs`): each field a 14 px caption over the
//! old captioned editor, or a choice whose caption names the chosen value over its buttons; the
//! answer above the form's button; a form with a question asks it with "Confirm" and "Cancel"
//! before it sends.
use super::*;

pub(super) enum Kind {
    Text,
    /// The old `OptionalText`: empty is `null`.
    OptionalText,
    /// The old `TextList`: names separated by commas or lines.
    TextList,
    /// The old `DateTime`: a date, time and timezone, sent as seconds; empty is `null`.
    DateTime,
    Number,
    Choice(Vec<(&'static str, Value)>),
    /// The old `Kind::Scope`: all fields (`null`), named ones (a list) or the minimum (`[]`).
    Scope,
    /// No control: the value a signal holds (a chosen folder's grant).
    Hidden(Signal<String>),
}

/// A field: where its value goes in the payload, its caption, its kind and its first value.
pub(super) struct F(pub &'static str, pub String, pub Kind, pub Value);

pub(super) fn text(path: &'static str, caption: &str, value: &str) -> F {
    F(path, caption.into(), Kind::Text, json!(value))
}

/// The old `boolean()`: "On" or "Off".
pub(super) fn boolean() -> Kind {
    Kind::Choice(vec![("On", json!(true)), ("Off", json!(false))])
}

/// The old Organ Castle's line: 14 px Ink, wrapping.
pub(super) fn line(w: &mut W, p: Node, s: &str) {
    look::paragraph(w, p, look::BODY, look::INK, s);
}

/// What the old `Kind::parse` made of a text editor's text.
#[derive(Clone, Copy)]
enum Parse {
    Text,
    Optional,
    List,
    Time,
    Number,
}

/// Shows more of an answer under it (the old social answers' own views).
pub(super) type Then = Rc<dyn Fn(&mut W, Node, &Value)>;

enum Input {
    Text(Node, Parse),
    Choice(Signal<Value>),
    Scope(Signal<&'static str>, Node),
    Hidden(Signal<String>),
}

/// A form sending `payload` with its fields' values in place, under the button `caption`;
/// answers its text editors in the fields' order.
pub(super) fn form(p: &Rc<Panel>, w: &mut W, parent: Node, caption: &str, payload: Value, fields: Vec<F>, confirm: Option<&'static str>) -> Vec<Node> {
    form_then(p, w, parent, caption, payload, fields, confirm, None)
}

/// [`form`] whose answer `then` shows more of under it.
#[expect(clippy::too_many_arguments, reason = "the old form's arguments and its answer's view")]
pub(super) fn form_then(p: &Rc<Panel>, w: &mut W, parent: Node, caption: &str, payload: Value, fields: Vec<F>, confirm: Option<&'static str>, then: Option<Then>) -> Vec<Node> {
    let container = look::stack(w, parent);
    let mut inputs = Vec::new();
    let mut editors = Vec::new();
    for F(path, caption, kind, value) in fields {
        if let Kind::Hidden(s) = kind {
            inputs.push((path, Input::Hidden(s)));
            continue;
        }
        let field = look::stack(w, container);
        match kind {
            Kind::Choice(options) => {
                let chosen = w.signal(value);
                let names: Vec<(&'static str, Value)> = options.clone();
                let n = w.bound_label(field, LayoutStyle::default().w(Sizing::Fill(1.)), look::text(look::BODY, look::INK), move |w| {
                    let v = w.get(chosen);
                    let name = names.iter().find(|(_, o)| *o == v).map_or("", |(n, _)| n);
                    format!("{caption}: {name}").into()
                });
                w.semantics(n, Semantics { role: Role::Label, ..Default::default() });
                let row = look::wrap_row(w, field);
                for (name, option) in options {
                    button(w, row, name, move |w| w.set(chosen, option.clone()));
                }
                inputs.push((path, Input::Choice(chosen)));
            }
            Kind::Scope => {
                let names: Vec<&str> = value.as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
                let mode = w.signal(if value.is_null() { "all" } else if names.is_empty() { "none" } else { "some" });
                let n = w.bound_label(field, LayoutStyle::default().w(Sizing::Fill(1.)), look::text(look::BODY, look::INK), move |w| {
                    let name = match w.get(mode) { "all" => "All fields", "none" => "Minimum only", _ => "Named fields" };
                    format!("{caption}: {name}").into()
                });
                w.semantics(n, Semantics { role: Role::Label, ..Default::default() });
                let row = look::wrap_row(w, field);
                for (name, m) in [("All fields", "all"), ("Named fields", "some"), ("Minimum only", "none")] {
                    button(w, row, name, move |w| w.set(mode, m));
                }
                let text = crate::field(w, field, "Field names, separated by commas", &names.join(", "), 4096);
                inputs.push((path, Input::Scope(mode, text)));
            }
            kind => {
                line(w, field, &caption);
                let initial = match &kind {
                    Kind::DateTime => value.as_i64().and_then(|t| chrono::DateTime::from_timestamp(t, 0)).map(|t| t.to_rfc3339()).unwrap_or_default(),
                    Kind::TextList => value.as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default(),
                    _ => value.as_str().map_or_else(|| if value.is_null() { String::new() } else { value.to_string() }, str::to_owned),
                };
                let n = crate::field(w, field, &caption, &initial, 8192);
                editors.push(n);
                let parse = match kind { Kind::Number => Parse::Number, Kind::OptionalText => Parse::Optional, Kind::TextList => Parse::List, Kind::DateTime => Parse::Time, _ => Parse::Text };
                inputs.push((path, Input::Text(n, parse)));
            }
        }
    }
    let inputs = Rc::new(inputs);
    let out = look::stack(w, container);
    let answer = w.signal(Value::Null);
    let asking = w.signal(None::<Value>);
    let build = {
        let inputs = inputs.clone();
        move |w: &W| -> Result<Value, String> {
            let mut v = payload.clone();
            for (path, input) in inputs.iter() {
                let got = match input {
                    Input::Text(n, parse) => {
                        let text = crate::value(w, *n);
                        match parse {
                            Parse::Number => serde_json::from_str(text.trim()).map_err(|_| format!("Enter a number for {}", path.trim_start_matches('/')))?,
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
                        _ => json!(crate::value(w, *n).split(',').map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>()),
                    },
                    Input::Hidden(s) => json!(w.peek(*s).unwrap_or_default()),
                };
                *v.pointer_mut(path).ok_or("Invalid form field")? = got;
            }
            Ok(v)
        }
    };
    let panel = p.clone();
    button(w, container, caption, move |w| match build(w) {
        Ok(v) if confirm.is_some() => w.set(asking, Some(v)),
        Ok(v) => super::submit(&panel, w, v, answer),
        Err(e) => w.set(panel.status, e.into()),
    });
    let panel = p.clone();
    w.effect(move |w| {
        let question = w.get(asking);
        let result = w.get(answer);
        w.untrack(|w| {
            if let (Some(v), Some(q)) = (question, confirm) {
                line(w, out, q);
                // The old `profile_confirmation`: the profile fields about to be signed.
                if v["action"] == "social" && v["request"]["command"] == "save-profile" {
                    for key in ["name", "description", "area", "contact", "avatar", "banner"] {
                        line(w, out, &format!("{key}: {}", v["request"]["fields"][key].as_str().unwrap_or("none")));
                    }
                }
                let (p, sent) = (panel.clone(), v.clone());
                button(w, out, "Confirm", move |w| {
                    w.set(asking, None);
                    super::submit(&p, w, sent.clone(), answer);
                });
                button(w, out, "Cancel", move |w| w.set(asking, None));
            } else {
                info(w, out, &result);
                if let Some(then) = then.as_ref().filter(|_| !result.is_null()) {
                    then(w, out, &result);
                }
            }
        });
    });
    editors
}

/// A form without fields (the old `request`).
pub(super) fn request(p: &Rc<Panel>, w: &mut W, parent: Node, caption: &str, payload: Value) {
    form(p, w, parent, caption, payload, Vec::new(), None);
}
