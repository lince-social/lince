//! The actions the Life components send that are not field writes (`World::action`): the contract with
//! the Program's adapter, typed (as lince-boards' `outbox`). A component sends [`LifeAction::json`]
//! on a Record; the adapter reads it with [`LifeAction::parse`] and makes the backend's change,
//! journaled like a field edit, answered by a receipt.

use serde_json::{Value as J, json};
use std::sync::Arc;

/// A shared field a rule's field is linked to (K44): the field's uid and the revision it was read at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub uid: Arc<str>,
    pub revision: i64,
}

/// The links of a rule's condition, threshold and consequence; none: the field is saved as text.
pub type Links = [Option<Link>; 3];

/// An action of the Life components, on the Record it is sent with.
#[derive(Clone, Debug, PartialEq)]
pub enum LifeAction {
    /// Start (`running`) a new interval of the Record's work timer at the backend's now, or end
    /// every running interval (WT12): the backend's `Mutation::Timer`.
    Timer { running: bool },
    /// Set work log `id` ("work.log:…", at most 160 bytes) to `start` – `end` (RFC 3339; no end:
    /// running), creating it if new (WT16–WT18): the backend's `Mutation::WorkLog`.
    WorkLog {
        id: Arc<str>,
        start: Arc<str>,
        end: Option<Arc<str>>,
    },
    /// Delete work log `id` (WT19): `Mutation::WorkLog` with no value.
    DeleteWorkLog { id: Arc<str> },
    /// Save a Karma rule (K51–K56): sent on the rule (none for a new one), at the revision its edit
    /// started from: the backend's `SaveKarmaRule` with the three fields as text, or as a
    /// reference to a shared field where `links` names one (K44).
    SaveRule {
        revision: Option<i64>,
        name: Arc<str>,
        slug: Arc<str>,
        condition: Arc<str>,
        threshold: Arc<str>,
        consequence: Arc<str>,
        links: Links,
    },
    /// Pause or resume the rule it is sent on, at `revision` (K60–K67): `SetRecurrencePaused`.
    PauseRule { revision: i64, paused: bool },
    /// Delete the rule it is sent on (K62–K66): `DeleteRecurrence`.
    DeleteRule,
    /// A change the Cell answers with a receipt only: `what` names it (each component's module names
    /// its own, with the form it sends), `form` is a JSON object of what it needs. The Record it
    /// changes is the one it is sent on.
    Do { what: Arc<str>, form: J },
}

impl LifeAction {
    /// A change named `what` with `form`.
    pub fn change(what: &str, form: J) -> LifeAction {
        LifeAction::Do {
            what: what.into(),
            form,
        }
    }
}

fn quoted(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

impl LifeAction {
    /// The action's JSON, as `World::action` sends it.
    pub fn json(&self) -> String {
        match self {
            LifeAction::Timer { running } => format!(r#"{{"life":"timer","running":{running}}}"#),
            LifeAction::WorkLog { id, start, end } => {
                let end = end.as_deref().map_or_else(|| "null".to_string(), quoted);
                format!(
                    r#"{{"life":"work-log","id":{},"start":{},"end":{end}}}"#,
                    quoted(id),
                    quoted(start)
                )
            }
            LifeAction::DeleteWorkLog { id } => {
                format!(r#"{{"life":"work-log","id":{},"delete":true}}"#, quoted(id))
            }
            LifeAction::SaveRule {
                revision,
                name,
                slug,
                condition,
                threshold,
                consequence,
                links,
            } => {
                let links: Vec<J> = links
                    .iter()
                    .map(|l| l.as_ref().map_or(J::Null, |l| json!([&*l.uid, l.revision])))
                    .collect();
                json!({ "life": "save-rule", "revision": revision, "name": &**name, "slug": &**slug, "condition": &**condition, "threshold": &**threshold, "consequence": &**consequence, "links": links }).to_string()
            }
            LifeAction::PauseRule { revision, paused } => {
                format!(r#"{{"life":"pause-rule","revision":"{revision}","paused":{paused}}}"#)
            }
            LifeAction::DeleteRule => r#"{"life":"delete-rule"}"#.to_string(),
            LifeAction::Do { what, form } => {
                json!({ "life": "do", "what": &**what, "form": form }).to_string()
            }
        }
    }

    /// The Life action an action's JSON names, if it is one (the adapter's side).
    pub fn parse(json: &str) -> Option<LifeAction> {
        if let Ok(v) = serde_json::from_str::<J>(json) {
            let text = |k: &str| v.get(k).and_then(J::as_str).map(Arc::<str>::from);
            match v.get("life").and_then(J::as_str) {
                Some("do") => {
                    return Some(LifeAction::Do {
                        what: text("what")?,
                        form: v.get("form").filter(|f| f.is_object())?.clone(),
                    });
                }
                Some("save-rule") => {
                    let link = |i: usize| {
                        let l = v.get("links")?.get(i)?;
                        Some(Link {
                            uid: l.get(0)?.as_str()?.into(),
                            revision: l.get(1)?.as_i64()?,
                        })
                    };
                    return Some(LifeAction::SaveRule {
                        revision: v.get("revision").and_then(J::as_i64),
                        name: text("name")?,
                        slug: text("slug")?,
                        condition: text("condition")?,
                        threshold: text("threshold")?,
                        consequence: text("consequence")?,
                        links: [link(0), link(1), link(2)],
                    });
                }
                _ => {}
            }
        }
        let v: Fields = Fields::read(json)?;
        match v.get("life")? {
            Val::Str(k) if k == "timer" => match v.get("running")? {
                Val::Bool(running) => Some(LifeAction::Timer { running: *running }),
                _ => None,
            },
            Val::Str(k) if k == "work-log" => {
                let Val::Str(id) = v.get("id")? else {
                    return None;
                };
                if matches!(v.get("delete"), Some(Val::Bool(true))) {
                    return Some(LifeAction::DeleteWorkLog {
                        id: id.as_str().into(),
                    });
                }
                let Val::Str(start) = v.get("start")? else {
                    return None;
                };
                let end = match v.get("end") {
                    Some(Val::Str(e)) => Some(Arc::from(e.as_str())),
                    Some(Val::Null) | None => None,
                    _ => return None,
                };
                Some(LifeAction::WorkLog {
                    id: id.as_str().into(),
                    start: start.as_str().into(),
                    end,
                })
            }
            Val::Str(k) if k == "pause-rule" => {
                let (Some(Val::Str(r)), Some(Val::Bool(paused))) =
                    (v.get("revision"), v.get("paused"))
                else {
                    return None;
                };
                Some(LifeAction::PauseRule {
                    revision: r.parse().ok()?,
                    paused: *paused,
                })
            }
            Val::Str(k) if k == "delete-rule" => Some(LifeAction::DeleteRule),
            _ => None,
        }
    }
}

/// A flat JSON object of strings, booleans and nulls: all these actions need (the crate has no
/// JSON library; the adapter checks the full JSON with its own).
#[derive(Debug, PartialEq)]
enum Val {
    Str(String),
    Bool(bool),
    Null,
}

struct Fields(Vec<(String, Val)>);

impl Fields {
    fn get(&self, k: &str) -> Option<&Val> {
        self.0.iter().find(|(n, _)| n == k).map(|(_, v)| v)
    }

    fn read(s: &str) -> Option<Fields> {
        let mut c = s.trim().chars().peekable();
        let skip = |c: &mut std::iter::Peekable<std::str::Chars<'_>>| {
            while c.peek().is_some_and(|x| x.is_whitespace()) {
                c.next();
            }
        };
        let string = |c: &mut std::iter::Peekable<std::str::Chars<'_>>| -> Option<String> {
            if c.next()? != '"' {
                return None;
            }
            let mut o = String::new();
            loop {
                match c.next()? {
                    '"' => return Some(o),
                    '\\' => match c.next()? {
                        'n' => o.push('\n'),
                        't' => o.push('\t'),
                        'u' => {
                            let h: String = (0..4).filter_map(|_| c.next()).collect();
                            o.push(char::from_u32(u32::from_str_radix(&h, 16).ok()?)?);
                        }
                        x => o.push(x),
                    },
                    x => o.push(x),
                }
            }
        };
        if c.next()? != '{' {
            return None;
        }
        let mut out = Vec::new();
        loop {
            skip(&mut c);
            if c.peek() == Some(&'}') {
                break;
            }
            let k = string(&mut c)?;
            skip(&mut c);
            if c.next()? != ':' {
                return None;
            }
            skip(&mut c);
            let v = match c.peek()? {
                '"' => Val::Str(string(&mut c)?),
                _ => {
                    let w: String =
                        std::iter::from_fn(|| c.next_if(|x| x.is_ascii_alphabetic())).collect();
                    match w.as_str() {
                        "true" => Val::Bool(true),
                        "false" => Val::Bool(false),
                        "null" => Val::Null,
                        _ => return None,
                    }
                }
            };
            out.push((k, v));
            skip(&mut c);
            match c.next()? {
                ',' => continue,
                '}' => break,
                _ => return None,
            }
        }
        Some(Fields(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_round_trips() {
        let all = [
            LifeAction::Timer { running: true },
            LifeAction::Timer { running: false },
            LifeAction::WorkLog {
                id: "work.log:a\"b".into(),
                start: "2026-11-27T10:00:00-03:00".into(),
                end: None,
            },
            LifeAction::WorkLog {
                id: "work.log:1".into(),
                start: "2026-11-27T10:00:00Z".into(),
                end: Some("2026-11-27T11:00:00Z".into()),
            },
            LifeAction::DeleteWorkLog {
                id: "work.log:1".into(),
            },
            LifeAction::SaveRule {
                revision: Some(7),
                name: "Pay".into(),
                slug: "pay".into(),
                condition: "@balance * freq(@weekly)".into(),
                threshold: ">0".into(),
                consequence: "@target: command(\"echo \\\"hi\\\"\")".into(),
                links: [
                    None,
                    Some(Link {
                        uid: "kf_1".into(),
                        revision: 3,
                    }),
                    None,
                ],
            },
            LifeAction::SaveRule {
                revision: None,
                name: "".into(),
                slug: "".into(),
                condition: "1".into(),
                threshold: "always".into(),
                consequence: "@x".into(),
                links: Default::default(),
            },
            LifeAction::change("karma.cancel-schedule", json!({ "revision": 4 })),
            LifeAction::PauseRule {
                revision: 3,
                paused: true,
            },
            LifeAction::DeleteRule,
        ];
        for a in all {
            assert_eq!(
                LifeAction::parse(&a.json()),
                Some(a.clone()),
                "{}",
                a.json()
            );
        }
        assert_eq!(LifeAction::parse(r#"{"action":"assert"}"#), None);
        assert_eq!(LifeAction::parse("not json"), None);
    }
}
