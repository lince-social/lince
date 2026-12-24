//! The question form (parity QF): a flat form built from a question's JSON Schema (the backend's
//! `nucleus::question`), and the answers collected from it. The thread that shows a question owns
//! what surrounds the form (its prompt, "Submit answers", "Decline").
//!
//! Each field shows its title, "*" when it is required or "(optional)", and its description. A
//! yes/no field and a field with choices show one button per choice, the selection, and "Clear
//! selection"; a field with several choices toggles each choice in and out. Any other field is a
//! text input of at most 8,192 characters. [`Form::answers`] checks the answers against the form
//! and gives them as JSON, or the first problem as a message; constraints Content cannot check
//! (a `pattern`, the `uri`, `date` and `date-time` formats) are checked by the backend when the
//! answers are sent, and its refusal names them.

use crate::look::{self, BODY, INK, MUTED, SMALL};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::{FieldBinding, World};
use serde_json::{Map, Value, json};
use std::rc::Rc;
use std::sync::Arc;

/// The largest form and the largest answers, in bytes of JSON.
pub const MAX_FORM_BYTES: usize = 64 * 1024;
/// Fields in a form.
pub const MAX_FIELDS: usize = 32;
/// Choices in a field.
pub const MAX_CHOICES: usize = 64;
/// Characters in a text answer.
pub const MAX_TEXT: usize = 8192;

/// What a field takes.
#[derive(Clone, Debug, PartialEq)]
pub enum FieldKind {
    Text,
    Number,
    Integer,
    YesNo,
    /// One of the choices: (label, value).
    OneOf(Vec<(Arc<str>, Arc<str>)>),
    /// Several of the choices.
    SeveralOf(Vec<(Arc<str>, Arc<str>)>),
}

/// One field of a form.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldDef {
    /// Its key in the answers.
    pub name: Arc<str>,
    pub title: Arc<str>,
    pub description: Option<Arc<str>>,
    pub required: bool,
    pub kind: FieldKind,
    pub schema: Value,
}

/// A whole-form refusal has no individual field to focus.
struct Problem {
    field: Option<usize>,
    message: String,
}

impl Problem {
    fn at(index: usize, message: String) -> Self {
        Self {
            field: Some(index),
            message,
        }
    }

    fn form(message: &str) -> Self {
        Self {
            field: None,
            message: message.into(),
        }
    }
}

/// A checked form.
#[derive(Clone, Debug, PartialEq)]
pub struct Schema {
    pub fields: Vec<FieldDef>,
    raw: Value,
}

fn choices_of(field: &Value) -> Vec<(Arc<str>, Arc<str>)> {
    if let Some(e) = field.get("enum").and_then(Value::as_array) {
        return e
            .iter()
            .filter_map(Value::as_str)
            .map(|v| (Arc::from(v), Arc::from(v)))
            .collect();
    }
    let entries = field
        .get("oneOf")
        .or_else(|| field.get("anyOf"))
        .and_then(Value::as_array);
    entries
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let v = e.get("const")?.as_str()?;
            let label = e.get("title").and_then(Value::as_str).unwrap_or(v);
            Some((Arc::from(label), Arc::from(v)))
        })
        .collect()
}

impl Schema {
    /// Reads and checks a form (the backend's rules: a flat object of 1–32 fields smaller than
    /// 64 KiB, each a string, number, integer, yes/no or several string choices, with only the
    /// constraints the backend supports).
    pub fn parse(json: &str) -> Result<Schema, String> {
        let raw: Value = serde_json::from_str(json)
            .map_err(|_| "Use a flat question form smaller than 64 KiB.".to_string())?;
        Schema::from_value(raw)
    }

    pub fn from_value(raw: Value) -> Result<Schema, String> {
        if raw.to_string().len() > MAX_FORM_BYTES || raw["type"] != "object" {
            return Err("Use a flat question form smaller than 64 KiB.".into());
        }
        let props = raw["properties"]
            .as_object()
            .ok_or("The question has no fields.")?;
        let root = raw
            .as_object()
            .ok_or("Use a flat question form smaller than 64 KiB.")?;
        if root.keys().any(|k| {
            ![
                "type",
                "properties",
                "required",
                "title",
                "description",
                "additionalProperties",
                "_meta",
            ]
            .contains(&k.as_str())
        }) {
            return Err("This question uses unsupported form constraints.".into());
        }
        if raw.get("required").is_some_and(|v| !v.is_array())
            || raw
                .get("additionalProperties")
                .is_some_and(|v| !v.is_boolean())
        {
            return Err("Invalid form constraints.".into());
        }
        if props.is_empty() || props.len() > MAX_FIELDS {
            return Err("Use 1–32 question fields.".into());
        }
        let required: Vec<&str> = raw["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if raw["required"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|n| n.as_str().is_none_or(|n| !props.contains_key(n)))
        {
            return Err("Required fields must exist in the form.".into());
        }
        let mut fields = Vec::with_capacity(props.len());
        for (name, f) in props {
            let obj = f
                .as_object()
                .filter(|_| {
                    !name.is_empty() && name.len() <= 128 && !name.chars().any(char::is_control)
                })
                .ok_or("Invalid question field name.")?;
            let ty = f["type"].as_str();
            let specific: &[&str] = match ty {
                Some("string") => &[
                    "minLength",
                    "maxLength",
                    "pattern",
                    "format",
                    "enum",
                    "oneOf",
                ],
                Some("number" | "integer") => &["minimum", "maximum"],
                Some("boolean") => &[],
                Some("array") => &["items", "minItems", "maxItems"],
                _ => return Err(format!("Unsupported question field type: {name}")),
            };
            if obj.keys().any(|k| {
                !["type", "title", "description", "default", "_meta"].contains(&k.as_str())
                    && !specific.contains(&k.as_str())
            }) {
                return Err(format!("Unsupported question constraint: {name}"));
            }
            for k in ["minLength", "maxLength", "minItems", "maxItems"] {
                if f.get(k).is_some_and(|v| v.as_u64().is_none()) {
                    return Err(format!("Invalid {k} for {name}"));
                }
            }
            for k in ["minimum", "maximum"] {
                if f.get(k)
                    .is_some_and(|v| v.as_f64().is_none_or(|v| !v.is_finite()))
                {
                    return Err(format!("Invalid {k} for {name}"));
                }
            }
            for k in ["title", "description", "pattern", "format"] {
                if f.get(k).is_some_and(|v| !v.is_string()) {
                    return Err(format!("Invalid {k} for {name}"));
                }
            }
            for (lo, hi) in [
                ("minimum", "maximum"),
                ("minLength", "maxLength"),
                ("minItems", "maxItems"),
            ] {
                if let (Some(lo), Some(hi)) = (f[lo].as_f64(), f[hi].as_f64())
                    && lo > hi
                {
                    return Err(format!("Conflicting limits for {name}"));
                }
            }
            let array = ty == Some("array");
            let cf = if array { &f["items"] } else { f };
            if array
                && (cf.as_object().is_none_or(|i| {
                    i.keys()
                        .any(|k| !["type", "enum", "anyOf", "oneOf", "_meta"].contains(&k.as_str()))
                }) || cf.get("type").is_some_and(|v| v != "string"))
            {
                return Err("Multiple-choice fields need string choices.".into());
            }
            let mut forms = 0;
            for k in ["enum", "oneOf", "anyOf"] {
                if let Some(v) = cf.get(k) {
                    forms += 1;
                    let entries = v
                        .as_array()
                        .filter(|e| !e.is_empty() && e.len() <= MAX_CHOICES)
                        .ok_or("Use 1–64 choices per field.")?;
                    let found = choices_of(cf);
                    let mut seen: Vec<&str> = found.iter().map(|c| &*c.1).collect();
                    seen.sort_unstable();
                    seen.dedup();
                    if seen.len() != entries.len() || found.len() != entries.len() {
                        return Err("Question choices must be distinct strings.".into());
                    }
                    if k != "enum"
                        && entries.iter().any(|e| {
                            e.as_object().is_none_or(|e| {
                                e.keys().any(|k| {
                                    !["const", "title", "description", "_meta"]
                                        .contains(&k.as_str())
                                })
                            })
                        })
                    {
                        return Err("Unsupported constraint on a question choice.".into());
                    }
                }
            }
            if forms > 1 {
                return Err("Choose one form of choices for each field.".into());
            }
            if f["format"]
                .as_str()
                .is_some_and(|x| !["email", "uri", "date", "date-time"].contains(&x))
            {
                return Err(format!("Unsupported field format: {name}"));
            }
            if array && forms == 0 {
                return Err("Multiple-choice fields need 1–64 string choices.".into());
            }
            let kind = match ty {
                Some("boolean") => FieldKind::YesNo,
                Some("array") => FieldKind::SeveralOf(choices_of(cf)),
                Some("number") => FieldKind::Number,
                Some("integer") => FieldKind::Integer,
                _ if forms > 0 => FieldKind::OneOf(choices_of(cf)),
                _ => FieldKind::Text,
            };
            fields.push(FieldDef {
                name: Arc::from(name.as_str()),
                title: Arc::from(f["title"].as_str().unwrap_or(name)),
                description: f["description"].as_str().map(Arc::from),
                required: required.contains(&name.as_str()),
                kind,
                schema: f.clone(),
            });
        }
        Ok(Schema { fields, raw })
    }

    /// Checks named answers against the form, in field order: the first problem as a message.
    pub fn check(&self, answers: &Map<String, Value>) -> Result<(), String> {
        self.validate(answers).map_err(|e| e.message)
    }

    fn validate(&self, answers: &Map<String, Value>) -> Result<(), Problem> {
        if Value::Object(answers.clone()).to_string().len() > MAX_FORM_BYTES {
            return Err(Problem::form("Answers exceed 64 KiB."));
        }
        if answers
            .keys()
            .any(|k| !self.fields.iter().any(|f| &*f.name == k))
        {
            return Err(Problem::form("The answer contains an unknown field."));
        }
        for (index, f) in self.fields.iter().enumerate() {
            if f.required && !answers.contains_key(&*f.name) {
                return Err(Problem::at(
                    index,
                    format!("Answer the required field {}.", f.name),
                ));
            }
        }
        for (index, f) in self.fields.iter().enumerate() {
            let Some(a) = answers.get(&*f.name) else {
                continue;
            };
            let bad = || Problem::at(index, format!("Check the answer for {}.", f.name));
            let s = &f.schema;
            match &f.kind {
                FieldKind::Text | FieldKind::OneOf(_) => {
                    let t = a.as_str().ok_or_else(bad)?;
                    let n = t.chars().count() as u64;
                    if n > MAX_TEXT as u64
                        || s["minLength"].as_u64().is_some_and(|m| n < m)
                        || s["maxLength"].as_u64().is_some_and(|m| n > m)
                    {
                        return Err(bad());
                    }
                    if let FieldKind::OneOf(c) = &f.kind
                        && !c.iter().any(|(_, v)| &**v == t)
                    {
                        return Err(bad());
                    }
                    if s["format"] == "email"
                        && !t.split_once('@').is_some_and(|(l, h)| {
                            !l.is_empty()
                                && h.contains('.')
                                && !t.chars().any(char::is_whitespace)
                                && !h.contains('@')
                        })
                    {
                        return Err(bad());
                    }
                }
                FieldKind::Number | FieldKind::Integer => {
                    let x = a.as_f64().filter(|x| x.is_finite()).ok_or_else(bad)?;
                    if (f.kind == FieldKind::Integer && x.fract() != 0.0)
                        || s["minimum"].as_f64().is_some_and(|m| x < m)
                        || s["maximum"].as_f64().is_some_and(|m| x > m)
                    {
                        return Err(bad());
                    }
                }
                FieldKind::YesNo if a.is_boolean() => {}
                FieldKind::YesNo => return Err(bad()),
                FieldKind::SeveralOf(c) => {
                    let vs = a.as_array().ok_or_else(bad)?;
                    let n = vs.len() as u64;
                    let mut seen: Vec<&str> = Vec::new();
                    if vs.len() > MAX_CHOICES
                        || s["minItems"].as_u64().is_some_and(|m| n < m)
                        || s["maxItems"].as_u64().is_some_and(|m| n > m)
                    {
                        return Err(bad());
                    }
                    for v in vs {
                        let v = v.as_str().ok_or_else(bad)?;
                        if !c.iter().any(|(_, x)| &**x == v) || seen.contains(&v) {
                            return Err(bad());
                        }
                        seen.push(v);
                    }
                }
            }
        }
        Ok(())
    }

    /// The form as JSON.
    pub fn json(&self) -> &Value {
        &self.raw
    }
}

/// What a field holds while the form is shown.
enum Input {
    /// A text input.
    Text(NodeIdx),
    /// The chosen value (several values for a field with several choices).
    Choice(Signal<Option<Value>>, NodeIdx),
}

/// A form being filled in. Its answers stay while the form's rows exist.
pub struct Form {
    pub schema: Schema,
    inputs: Vec<Input>,
    attempted: Signal<bool>,
}

impl std::fmt::Debug for Form {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Form")
            .field("fields", &self.schema.fields.len())
            .finish_non_exhaustive()
    }
}

impl Form {
    /// The answers as a JSON object, checked against the form, or the first problem as a message.
    /// An empty text answer to an optional field is left out.
    pub fn answers(&self, w: &World) -> Result<String, String> {
        self.collect(w)
            .map(|v| v.to_string())
            .map_err(|e| e.message)
    }

    /// Return valid answers or show the first problem next to this form.
    /// After a failed submission, the warning follows edits to the answers.
    pub fn submit(&self, w: &mut World) -> Option<Value> {
        let answers = self.collect(w);
        w.set(self.attempted, answers.is_err());
        match answers {
            Ok(v) => Some(v),
            Err(problem) => {
                if let Some(index) = problem.field {
                    match &self.inputs[index] {
                        Input::Text(n) => w.focus_field(*n),
                        Input::Choice(_, row) => {
                            if let Some(first) = w.focus_order_under(*row).first().copied() {
                                w.set_focus(Some(first));
                                w.reveal_after_layout(first);
                            }
                        }
                    }
                }
                None
            }
        }
    }

    fn collect(&self, w: &World) -> Result<Value, Problem> {
        let mut out = Map::new();
        for (index, (f, input)) in self.schema.fields.iter().zip(&self.inputs).enumerate() {
            let v = match input {
                Input::Text(n) => {
                    let text = w
                        .field_text(*n)
                        .ok_or_else(|| Problem::form("The question field is closed."))?
                        .to_string();
                    if text.is_empty() && !f.required {
                        None
                    } else if matches!(f.kind, FieldKind::Number | FieldKind::Integer) {
                        Some(
                            serde_json::from_str::<Value>(text.trim())
                                .ok()
                                .filter(Value::is_number)
                                .ok_or_else(|| {
                                    Problem::at(index, format!("Enter a number for {}.", f.name))
                                })?,
                        )
                    } else {
                        Some(Value::String(text))
                    }
                }
                Input::Choice(s, _) => w.peek(*s).flatten(),
            };
            if let Some(v) = v {
                out.insert(f.name.to_string(), v);
            }
        }
        self.schema.validate(&out)?;
        Ok(Value::Object(out))
    }
}

fn label_of(kind: &FieldKind, v: &Value) -> String {
    let find = |c: &[(Arc<str>, Arc<str>)], x: &str| {
        c.iter()
            .find(|(_, val)| &**val == x)
            .map_or_else(|| x.to_string(), |(l, _)| l.to_string())
    };
    match (kind, v) {
        (FieldKind::YesNo, Value::Bool(b)) => if *b { "Yes" } else { "No" }.into(),
        (FieldKind::OneOf(c), Value::String(s)) => find(c, s),
        (FieldKind::SeveralOf(c), Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .map(|x| find(c, x))
            .collect::<Vec<_>>()
            .join(", "),
        _ => v.to_string(),
    }
}

/// Builds the form of `schema` (JSON) under `parent`, filled with `initial` answers (JSON) or the
/// fields' defaults. Returns the form, whose answers are read with [`Form::answers`], or the
/// form's first problem as a message.
pub fn question_form(
    w: &mut World,
    parent: NodeIdx,
    schema: &str,
    initial: Option<&str>,
) -> Result<Rc<Form>, String> {
    let schema = Schema::parse(schema)?;
    let initial: Option<Value> = initial.and_then(|t| serde_json::from_str(t).ok());
    let col = w.node(
        parent,
        NodeKind::Box,
        look::column_layout().gap(look::CASTLE_GAP),
        Visual::NONE,
    );
    let mut inputs = Vec::with_capacity(schema.fields.len());
    for f in &schema.fields {
        let mark = if f.required { " *" } else { " (optional)" };
        look::label(w, col, BODY, INK, &format!("{}{mark}", f.title));
        if let Some(d) = &f.description {
            look::paragraph(w, col, SMALL, MUTED, d);
        }
        let start = initial
            .as_ref()
            .and_then(|v| v.get(&*f.name))
            .or_else(|| f.schema.get("default"))
            .cloned();
        let choices: Option<Vec<(Arc<str>, Value)>> = match &f.kind {
            FieldKind::YesNo => Some(vec![
                (Arc::from("Yes"), json!(true)),
                (Arc::from("No"), json!(false)),
            ]),
            FieldKind::OneOf(c) | FieldKind::SeveralOf(c) => Some(
                c.iter()
                    .map(|(l, v)| (l.clone(), Value::String(v.to_string())))
                    .collect(),
            ),
            _ => None,
        };
        let Some(choices) = choices else {
            let text = start
                .map(|v| {
                    v.as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| v.to_string())
                })
                .unwrap_or_default();
            let n = w.field(
                col,
                LayoutStyle {
                    max: [f32::INFINITY, 120.0],
                    ..LayoutStyle::default()
                        .w(Sizing::Fill(1.0))
                        .pad(look::INPUT_PAD)
                        .min_h(look::BUTTON_MIN_H)
                },
                look::field_visual(),
                look::input_text(),
                FieldBinding::Local,
                true,
            );
            let need = if f.required {
                " (required)"
            } else {
                " (optional)"
            };
            w.semantics(
                n,
                Semantics {
                    role: Role::TextInput,
                    name: Some(format!("{}{need}", f.title).into()),
                    ..Default::default()
                },
            );
            if let Some(fs) = w.fields.get_mut(&n) {
                fs.field.max_chars = MAX_TEXT;
            }
            w.set_field_text(n, &text);
            inputs.push(Input::Text(n));
            continue;
        };
        let several = matches!(f.kind, FieldKind::SeveralOf(_));
        let value = w.signal(start);
        let kind = f.kind.clone();
        look::value_label(
            w,
            col,
            LayoutStyle::default(),
            SMALL,
            MUTED,
            &format!("{} selection", f.title),
            move |w| match w.get(value) {
                Some(v) => format!("Selected: {}", label_of(&kind, &v)).into(),
                None => "No selection".into(),
            },
        );
        let row = look::wrap_row(w, col);
        w.semantics(
            row,
            Semantics {
                role: Role::Group,
                name: Some(f.title.clone()),
                ..Default::default()
            },
        );
        for (label, v) in choices {
            let b = look::button(w, row, &label, {
                let v = v.clone();
                move |w| {
                    let cur = w.peek(value).flatten();
                    let next = if several {
                        let mut list = cur.and_then(|c| c.as_array().cloned()).unwrap_or_default();
                        if let Some(i) = list.iter().position(|x| *x == v) {
                            list.remove(i);
                        } else {
                            list.push(v.clone());
                        }
                        Some(Value::Array(list))
                    } else {
                        Some(v.clone())
                    };
                    w.set(value, next);
                }
            });
            w.effect(move |w| {
                let on = match w.get(value) {
                    Some(Value::Array(a)) => a.contains(&v),
                    Some(x) => x == v,
                    None => false,
                };
                look::set_button_selected(w, b, on);
                if let Some(s) = w.rows.semantics.get_mut(&b) {
                    s.checked = Some(on);
                }
                w.sem_dirty.insert(b);
            });
        }
        look::button(w, row, "Clear selection", move |w| w.set(value, None));
        inputs.push(Input::Choice(value, row));
    }
    let attempted = w.signal(false);
    let form = Rc::new(Form {
        schema,
        inputs,
        attempted,
    });
    let validation = form.clone();
    look::report(w, col, "Answer validation", move |w| {
        if !w.get(attempted) {
            return "".into();
        }
        for input in &validation.inputs {
            match input {
                Input::Choice(signal, _) => {
                    w.get(*signal);
                }
                Input::Text(node) => {
                    w.field_value(*node);
                }
            }
        }
        validation
            .collect(w)
            .err()
            .map(|e| e.message)
            .unwrap_or_default()
            .into()
    });
    Ok(form)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_backends_form_rules_hold() {
        assert!(Schema::parse(r#"{"type":"object","properties":{}}"#).is_err());
        assert_eq!(
            Schema::parse(r#"{"type":"object","properties":{"a":{"type":"date"}}}"#).unwrap_err(),
            "Unsupported question field type: a"
        );
        assert_eq!(Schema::parse(r#"{"type":"object","properties":{"a":{"type":"string","minLength":3,"maxLength":2}}}"#).unwrap_err(), "Conflicting limits for a");
        assert_eq!(
            Schema::parse(
                r#"{"type":"object","properties":{"a":{"type":"string","enum":["x","x"]}}}"#
            )
            .unwrap_err(),
            "Question choices must be distinct strings."
        );
        assert_eq!(
            Schema::parse(
                r#"{"type":"object","properties":{"a":{"type":"string"}},"required":["b"]}"#
            )
            .unwrap_err(),
            "Required fields must exist in the form."
        );
        let s = Schema::parse(r#"{"type":"object","properties":{"z":{"type":"integer","minimum":1},"a":{"type":"array","items":{"type":"string","enum":["l","r"]}}},"required":["z"]}"#).unwrap();
        assert_eq!(
            s.fields.iter().map(|f| &*f.name).collect::<Vec<_>>(),
            ["z", "a"]
        );
        let mut m = Map::new();
        assert_eq!(s.check(&m).unwrap_err(), "Answer the required field z.");
        m.insert("z".into(), json!(0));
        assert_eq!(s.check(&m).unwrap_err(), "Check the answer for z.");
        m.insert("z".into(), json!(2));
        m.insert("a".into(), json!(["r", "r"]));
        assert_eq!(s.check(&m).unwrap_err(), "Check the answer for a.");
        m.insert("a".into(), json!(["r"]));
        assert!(s.check(&m).is_ok());
    }
}
