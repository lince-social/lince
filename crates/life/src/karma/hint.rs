//! The readings of a rule's field (K45, K48, K50 changed): pointing at a field's cell for a moment
//! shows, below it, the reading of each "@name" token — the reading call around the token
//! (`sum(@balance, 30d)`), or the token alone (its Record's quantity) — evaluated on the Cell.
//!
//! Each reading is a run (`LifeRun::Reading`, Content's C-122) that stays under way while the hint
//! shows: the Cell sends a value when it has one and again when its data changes, so an open hint
//! follows the data with no request from here, and a text is re-encoded only when its value
//! changes. The runs are forgotten — stopped — when the pointer leaves, when the hint is dismissed,
//! and with the castle. A pointer passing over a cell starts nothing: the hint waits a moment
//! first.
//!
//! The hint is the cell's, not the token's: a token has no node and no hit region of its own (a
//! press on it must still open the cell's editor; DECISIONS LF-24), so one hint lists the
//! readings of every token of the field.

use super::{Kept as Castle, plain, tokens};
use crate::civil;
use crate::form::{self, Asked, Latest};
use crate::runs::{Ask, LifeRun, Reading};
use lince_content::bus::{MutationId, RecordId};
use lince_content::reactive::RtExt;
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::runs::RunState;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::{ItemId, PopupSide, layer};
use lince_content::world::{BodyHit, Builder, TimerId, World};
use lince_controls::look::{self, INK};
use lince_controls::popup::{self, PopupDef};
use serde_json::{Value as J, json};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// How long the pointer rests on a cell before its readings are asked for.
pub const DWELL_NS: u64 = 350_000_000;
/// The most readings one hint shows.
pub const MAX_READINGS: usize = 8;
/// What the tokens of a rule's field name (K46, K47, K49), asked on the rule and following the
/// Cell's data: the form is `{"field": 0 | 1 | 2, "tokens": ["@a", …]}`; the answer is `{"names":
/// […]}`, one per token in order: `{"kind": "record", "head", "quantity"}` (the head, else the
/// slug; no quantity: unavailable), `{"kind": "frequency", "next_at_ms", "next", "status"}`
/// (`next`: the beat written in the device's time, "2026-09-20 09:00:00 -03:00"; none: no
/// scheduled beat) or `{"kind": "unavailable"}`. A token is read from the Record the rule bound it
/// to, and a consequence's from the rule's target Record (K49).
pub const NAMES: &str = "karma.names";
const WIDTH: f32 = 420.0;
const LINE: f32 = 18.0;
const PAD: f32 = 8.0;

/// The hint being waited for or shown.
struct Shown {
    cell: NodeIdx,
    /// Shown for the keyboard's focus, not for the pointer.
    by_key: bool,
    timer: Option<TimerId>,
    popup: Option<ItemId>,
    runs: Vec<MutationId>,
}

/// The castle's hint state: at most one hint at a time.
pub(super) struct Kept {
    shown: RefCell<Option<Shown>>,
    /// What the shown hint's tokens name.
    names: Latest,
}

impl Kept {
    pub(super) fn new(w: &mut World) -> Kept {
        Kept {
            shown: RefCell::new(None),
            names: Latest::new(w),
        }
    }
}

/// A Frequency's time left (K46): "In {d}d {hh}h {mm}m {ss}s", rounded up to the second, or "Due
/// now · waiting for the scheduler".
pub fn time_left(next_at_ms: i64, now_ms: i64) -> String {
    let s = (next_at_ms.saturating_sub(now_ms).max(0) as u64).div_ceil(1000);
    if s == 0 {
        "Due now · waiting for the scheduler".into()
    } else {
        format!(
            "In {}d {:02}h {:02}m {:02}s",
            s / 86_400,
            s / 3_600 % 24,
            s / 60 % 60,
            s % 60
        )
    }
}

/// What a token names, as its line (K46, K47): a Record's head and quantity, a Frequency's next
/// beat and the time left, or that nothing readable has that name.
pub fn names_line(token: &str, named: Option<&J>, now_ms: i64) -> String {
    let Some(n) = named else {
        return format!("{token}: Loading reading…");
    };
    match form::jstr(n, "kind") {
        "record" => format!(
            "{token}: {} · Current quantity: {}",
            form::jstr(n, "head"),
            n.get("quantity")
                .and_then(J::as_str)
                .unwrap_or("unavailable")
        ),
        "frequency" => match form::jint(n, "next_at_ms") {
            Some(at) => format!(
                "{token}: Next: {} · {}",
                n.get("next")
                    .and_then(J::as_str)
                    .map_or_else(|| at.to_string(), str::to_string),
                time_left(at, now_ms)
            ),
            None => format!(
                "{token}: Frequency: {} · no scheduled beat",
                n.get("status").and_then(J::as_str).unwrap_or("inactive")
            ),
        },
        _ => format!("{token}: Record unavailable or not readable"),
    }
}

/// The reading call around the token at `token` in `text`: the innermost call still open where
/// the token starts, from its name to its closing parenthesis; `None` when the token stands
/// alone or inside plain parentheses.
pub fn call_around(text: &str, token: &std::ops::Range<usize>) -> Option<std::ops::Range<usize>> {
    let (mut open, mut quoted, mut escaped) = (Vec::new(), false, false);
    for (at, ch) in text[..token.start].char_indices() {
        if quoted {
            if ch == '"' && !escaped {
                quoted = false;
            }
            escaped = ch == '\\' && !escaped;
            continue;
        }
        match ch {
            '"' => quoted = true,
            '(' => open.push(at),
            ')' => {
                open.pop();
            }
            _ => {}
        }
    }
    let paren = open.pop()?;
    let name = text[..paren]
        .rfind(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .map_or(0, |at| {
            at + text[at..].chars().next().map_or(1, char::len_utf8)
        });
    if name == paren {
        return None;
    }
    let (mut depth, mut quoted, mut escaped) = (1u32, false, false);
    for (at, ch) in text[token.end..].char_indices() {
        if quoted {
            if ch == '"' && !escaped {
                quoted = false;
            }
            escaped = ch == '\\' && !escaped;
            continue;
        }
        match ch {
            '"' => quoted = true,
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(name..token.end + at + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// The readings of a field's text (K48): for each token the call around it, else the token; each
/// once, in the order written, at most [`MAX_READINGS`].
pub fn readings(text: &str) -> Vec<Arc<str>> {
    let mut out: Vec<Arc<str>> = Vec::new();
    for token in tokens(text) {
        let source = &text[call_around(text, &token).unwrap_or(token)];
        if !out.iter().any(|s| &**s == source) {
            out.push(Arc::from(source));
        }
        if out.len() == MAX_READINGS {
            break;
        }
    }
    out
}

/// A reading's line (K45, K48): "{reading}: {value}", "No reading" without a value, the Cell's
/// refusal, and "Loading reading…" before the first answer.
pub fn line(source: &str, state: Option<&RunState>) -> String {
    match state {
        None => String::new(),
        Some(RunState::Failed(why)) => format!("{source}: {}", plain(why)),
        Some(RunState::Running(p) | RunState::Stopping(p)) => {
            match p.partial.as_ref().and_then(|r| r.get::<Reading>()) {
                Some(Reading { value: Some(v) }) => format!("{source}: {v}"),
                Some(Reading { value: None }) => format!("{source}: No reading"),
                None => "Loading reading…".to_string(),
            }
        }
        Some(RunState::Done(_) | RunState::Stopped(_)) => format!("{source}: No reading"),
    }
}

/// The calls among a field's readings (K48): what is evaluated on the Cell; a token alone is
/// named, not evaluated.
pub fn calls(text: &str) -> Vec<Arc<str>> {
    readings(text)
        .into_iter()
        .filter(|r| !r.starts_with('@'))
        .collect()
}

/// The distinct tokens of a field's text, in the order written, at most [`MAX_READINGS`].
pub fn names(text: &str) -> Vec<Arc<str>> {
    let mut out: Vec<Arc<str>> = Vec::new();
    for t in tokens(text) {
        if !out.iter().any(|x| **x == text[t.clone()]) {
            out.push(Arc::from(&text[t]));
        }
        if out.len() == MAX_READINGS {
            break;
        }
    }
    out
}

/// Gives a field's cell its hint: `label` is the cell's text, `rule` the rule it belongs to and
/// `field` which of its fields it is (0 condition, 1 threshold, 2 consequence). The hint shows
/// when the pointer rests on the cell, and when the keyboard comes to it (X3).
pub(super) fn attach(
    w: &mut World,
    cell: NodeIdx,
    label: NodeIdx,
    k: &Rc<Castle>,
    rule: RecordId,
    field: usize,
) {
    let k1 = k.clone();
    w.on_hover(cell, move |w, _, on| {
        super::hovered(w, &k1, rule, on);
        if on {
            arm(w, &k1, cell, label, rule, field, false);
        } else {
            hide(w, &k1, Some(cell), Some(false));
        }
    });
    let k2 = k.clone();
    w.effect(move |w| {
        let focused = w.focus_tracked() == Some(cell);
        let k = k2.clone();
        w.untrack(|w| {
            if focused {
                arm(w, &k, cell, label, rule, field, true);
            } else {
                hide(w, &k, Some(cell), Some(true));
            }
        });
    });
}

/// The pointer came to rest on `cell`, or the keyboard came to it: its hint shows after the dwell.
fn arm(
    w: &mut World,
    k: &Rc<Castle>,
    cell: NodeIdx,
    label: NodeIdx,
    rule: RecordId,
    field: usize,
    by_key: bool,
) {
    if k.hint
        .shown
        .borrow()
        .as_ref()
        .is_some_and(|s| s.cell == cell)
    {
        return;
    }
    hide(w, k, None, None);
    let k2 = k.clone();
    let timer = w.after(DWELL_NS, move |w| show(w, &k2, cell, label, rule, field));
    *k.hint.shown.borrow_mut() = Some(Shown {
        cell,
        by_key,
        timer: Some(timer),
        popup: None,
        runs: Vec::new(),
    });
}

/// The dwell passed: the cell's tokens are named and its readings asked for, and shown below it.
fn show(
    w: &mut World,
    k: &Rc<Castle>,
    cell: NodeIdx,
    label: NodeIdx,
    rule: RecordId,
    field: usize,
) {
    let (waiting, by_key) = k.hint.shown.borrow().as_ref().map_or((false, false), |s| {
        (s.cell == cell && s.popup.is_none(), s.by_key)
    });
    if !waiting || !w.rows.is_live(label) || !popup::open_popups().is_empty() {
        return;
    }
    let text = w.text_of(label).unwrap_or_default();
    let named = names(&text);
    if named.is_empty() {
        *k.hint.shown.borrow_mut() = None;
        return;
    }
    let sources = if field < 2 { calls(&text) } else { Vec::new() };
    let item = w.rows.item[cell as usize];
    let tokens_json: Vec<&str> = named.iter().map(|t| &**t).collect();
    k.hint.names.ask(
        w,
        item,
        Some(rule),
        Ask::following(NAMES, json!({ "field": field, "tokens": tokens_json })),
    );
    let runs: Vec<(Arc<str>, MutationId)> = sources
        .into_iter()
        .map(|s| {
            (
                s.clone(),
                w.run(
                    Some(item),
                    Some(rule),
                    &LifeRun::Reading { source: s }.spec(),
                ),
            )
        })
        .collect();
    let ids: Vec<MutationId> = runs.iter().map(|r| r.1).collect();
    let size = [WIDTH, PAD * 2.0 + LINE * (named.len() + runs.len()) as f32];
    let k1 = k.clone();
    let build: Builder = Rc::new(move |w: &mut World, hint, root| {
        if let Some(it) = w.items.get_mut(&hint) {
            it.body = BodyHit::None;
        }
        let col = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(PAD),
            look::floating_visual(),
        );
        for (i, token) in named.iter().enumerate() {
            let (token, k) = (token.clone(), k1.clone());
            let name: Arc<str> = format!("What {token} names").into();
            let l = w.bound_label(
                col,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(LINE)),
                look::text(look::SMALL, INK),
                move |w| {
                    let line = k.hint.names.read(w, |a| match a {
                        Asked::Answer(v) => Ok(form::jlist(v, "names").get(i).cloned()),
                        Asked::Failed(why) => Err(format!("{token}: {}", plain(why))),
                        _ => Ok(None),
                    });
                    match line {
                        Err(refusal) => refusal.into(),
                        Ok(named) => {
                            let ticking = named
                                .as_ref()
                                .is_some_and(|n| form::jint(n, "next_at_ms").is_some());
                            let now = if ticking {
                                k.clock.second(w) * civil::SECOND
                            } else {
                                0
                            };
                            names_line(&token, named.as_ref(), now).into()
                        }
                    }
                },
            );
            w.semantics(
                l,
                Semantics {
                    role: Role::Label,
                    name: Some(name),
                    live: Some(Live::Polite),
                    ..Default::default()
                },
            );
        }
        for (source, id) in &runs {
            let (source, id) = (source.clone(), *id);
            let name: Arc<str> = format!("Reading of {source}").into();
            let l = w.bound_label(
                col,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(LINE)),
                look::text(look::SMALL, INK),
                move |w| line(&source, w.run_state(id).as_ref()).into(),
            );
            w.semantics(
                l,
                Semantics {
                    role: Role::Label,
                    name: Some(name),
                    live: Some(Live::Polite),
                    ..Default::default()
                },
            );
        }
    });
    let k2 = k.clone();
    let on_close: popup::OnClose = Rc::new(move |w: &mut World| {
        if let Some(s) = k2.hint.shown.borrow_mut().take() {
            for id in s.runs {
                w.forget_run(id);
            }
            if k2.hint.names.alive(w) {
                k2.hint.names.clear(w);
            }
        }
    });
    match popup::open(
        w,
        cell,
        PopupDef {
            title: "Readings".into(),
            size,
            side: PopupSide::Below,
            layer: layer::TOOLTIP,
        },
        build,
        Some(on_close),
    ) {
        Some(p) => {
            *k.hint.shown.borrow_mut() = Some(Shown {
                cell,
                by_key,
                timer: None,
                popup: Some(p),
                runs: ids,
            })
        }
        None => {
            *k.hint.shown.borrow_mut() = None;
            for id in ids {
                w.forget_run(id);
            }
            k.hint.names.clear(w);
        }
    }
}

/// The pointer left `cell` (`None`: whatever is shown goes), or — `key` — the keyboard did
/// (`None`: whichever showed it): the wait is cancelled, the hint closes and its readings stop. A
/// hint the pointer shows stays when only the keyboard moves, and the other way round.
pub(super) fn hide(w: &mut World, k: &Rc<Castle>, cell: Option<NodeIdx>, key: Option<bool>) {
    let ours =
        k.hint.shown.borrow().as_ref().is_some_and(|s| {
            cell.is_none_or(|c| c == s.cell) && key.is_none_or(|key| s.by_key == key)
        });
    if !ours {
        return;
    }
    let Some(s) = k.hint.shown.borrow_mut().take() else {
        return;
    };
    if let Some(t) = s.timer {
        w.cancel_timer(t);
    }
    for id in s.runs {
        w.forget_run(id);
    }
    if k.hint.names.alive(w) {
        k.hint.names.clear(w);
    }
    if let Some(p) = s.popup {
        popup::close(w, p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::bus::{Progress, Reply};

    #[test]
    fn a_tokens_reading_is_the_call_around_it() {
        assert_eq!(
            readings("@balance * freq(@weekly) + sum(@balance, 30d)")
                .iter()
                .map(|s| &**s)
                .collect::<Vec<_>>(),
            ["@balance", "freq(@weekly)", "sum(@balance, 30d)"]
        );
        assert_eq!(
            readings("(@a + @b) * 2")
                .iter()
                .map(|s| &**s)
                .collect::<Vec<_>>(),
            ["@a", "@b"]
        );
        assert_eq!(
            readings("max(sum(@a, 30d), @b) + @a + @a")
                .iter()
                .map(|s| &**s)
                .collect::<Vec<_>>(),
            ["sum(@a, 30d)", "max(sum(@a, 30d), @b)", "@a"]
        );
        assert_eq!(
            readings(r#"extension(@x, "ns)", "p") + 1"#)
                .iter()
                .map(|s| &**s)
                .collect::<Vec<_>>(),
            [r#"extension(@x, "ns)", "p")"#],
            "a parenthesis inside quotes closes nothing"
        );
        assert!(
            readings("always").is_empty() && readings("sum(@a, 30d").len() == 1,
            "an unclosed call: the token alone"
        );
        assert_eq!(&*readings("sum(@a, 30d")[0], "@a");
        assert_eq!(
            readings(
                &(0..20)
                    .map(|i| format!("@r{i}"))
                    .collect::<Vec<_>>()
                    .join(" + ")
            )
            .len(),
            MAX_READINGS
        );
    }

    #[test]
    fn a_reading_reads_loading_its_value_no_reading_or_the_refusal() {
        let with = |r: Option<Reading>| {
            RunState::Running(Progress {
                partial: r.map(Reply::new),
                ..Progress::default()
            })
        };
        assert_eq!(
            line("sum(@a, 30d)", Some(&with(None))),
            "Loading reading…",
            "K45"
        );
        assert_eq!(
            line(
                "sum(@a, 30d)",
                Some(&with(Some(Reading {
                    value: Some("12.5".into())
                })))
            ),
            "sum(@a, 30d): 12.5",
            "K48"
        );
        assert_eq!(
            line("@a", Some(&with(Some(Reading { value: None })))),
            "@a: No reading"
        );
        assert_eq!(
            line(
                "@a",
                Some(&RunState::Failed(
                    "forbidden: nothing here is called a".into()
                ))
            ),
            "@a: nothing here is called a"
        );
        assert_eq!(line("@a", None), "");
    }

    #[test]
    fn a_token_is_named_as_a_record_or_a_frequency() {
        assert_eq!(
            calls("@balance * freq(@weekly) + sum(@balance, 30d)")
                .iter()
                .map(|s| &**s)
                .collect::<Vec<_>>(),
            ["freq(@weekly)", "sum(@balance, 30d)"],
            "a token alone is named, not evaluated"
        );
        assert_eq!(
            names("@a + @b * @a")
                .iter()
                .map(|s| &**s)
                .collect::<Vec<_>>(),
            ["@a", "@b"]
        );
        assert_eq!(names_line("@a", None, 0), "@a: Loading reading…", "K45");
        assert_eq!(
            names_line(
                "@balance",
                Some(&json!({"kind": "record", "head": "Balance", "quantity": "12.5"})),
                0
            ),
            "@balance: Balance · Current quantity: 12.5",
            "K47"
        );
        assert_eq!(
            names_line("@x", Some(&json!({"kind": "record", "head": "x"})), 0),
            "@x: x · Current quantity: unavailable"
        );
        assert_eq!(
            names_line("@x", Some(&json!({"kind": "unavailable"})), 0),
            "@x: Record unavailable or not readable"
        );
        let beat = json!({"kind": "frequency", "next_at_ms": 93_784_000, "next": "1970-01-02 02:03:04 +00:00", "status": "active"});
        assert_eq!(
            names_line("@weekly", Some(&beat), 0),
            "@weekly: Next: 1970-01-02 02:03:04 +00:00 · In 1d 02h 03m 04s",
            "K46"
        );
        assert_eq!(
            names_line("@weekly", Some(&beat), 93_784_000),
            "@weekly: Next: 1970-01-02 02:03:04 +00:00 · Due now · waiting for the scheduler"
        );
        assert_eq!(
            names_line(
                "@weekly",
                Some(&json!({"kind": "frequency", "status": "paused"})),
                0
            ),
            "@weekly: Frequency: paused · no scheduled beat"
        );
    }
}
