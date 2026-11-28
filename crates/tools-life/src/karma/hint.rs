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
use crate::runs::{LifeRun, Reading};
use lince_content::bus::{MutationId, RecordId};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::runs::RunState;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::{ItemId, PopupSide, layer};
use lince_content::world::{BodyHit, Builder, TimerId, World};
use lince_controls::look::{self, INK};
use lince_controls::popup::{self, PopupDef};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// How long the pointer rests on a cell before its readings are asked for.
pub const DWELL_NS: u64 = 350_000_000;
/// The most readings one hint shows.
pub const MAX_READINGS: usize = 8;
const WIDTH: f32 = 340.0;
const LINE: f32 = 18.0;
const PAD: f32 = 8.0;

/// The hint being waited for or shown.
struct Shown {
    cell: NodeIdx,
    timer: Option<TimerId>,
    popup: Option<ItemId>,
    runs: Vec<MutationId>,
}

/// The castle's hint state: at most one hint at a time.
#[derive(Default)]
pub(super) struct Kept {
    shown: RefCell<Option<Shown>>,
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
    let name = text[..paren].rfind(|c: char| !c.is_ascii_alphanumeric() && c != '_').map_or(0, |at| at + text[at..].chars().next().map_or(1, char::len_utf8));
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
        Some(RunState::Running(p) | RunState::Stopping(p)) => match p.partial.as_ref().and_then(|r| r.get::<Reading>()) {
            Some(Reading { value: Some(v) }) => format!("{source}: {v}"),
            Some(Reading { value: None }) => format!("{source}: No reading"),
            None => "Loading reading…".to_string(),
        },
        Some(RunState::Done(_) | RunState::Stopped(_)) => format!("{source}: No reading"),
    }
}

/// Gives a field's cell its hint: `label` is the cell's text, `rule` the rule it belongs to.
pub(super) fn attach(w: &mut World, cell: NodeIdx, label: NodeIdx, k: &Rc<Castle>, rule: RecordId) {
    let k = k.clone();
    w.on_hover(cell, move |w, _, on| {
        if on {
            arm(w, &k, cell, label, rule);
        } else {
            hide(w, &k, Some(cell));
        }
    });
}

/// The pointer came to rest on `cell`: its hint shows after the dwell.
fn arm(w: &mut World, k: &Rc<Castle>, cell: NodeIdx, label: NodeIdx, rule: RecordId) {
    hide(w, k, None);
    let k2 = k.clone();
    let timer = w.after(DWELL_NS, move |w| show(w, &k2, cell, label, rule));
    *k.hint.shown.borrow_mut() = Some(Shown { cell, timer: Some(timer), popup: None, runs: Vec::new() });
}

/// The dwell passed: the cell's readings are asked for and shown below it.
fn show(w: &mut World, k: &Rc<Castle>, cell: NodeIdx, label: NodeIdx, rule: RecordId) {
    let waiting = k.hint.shown.borrow().as_ref().is_some_and(|s| s.cell == cell && s.popup.is_none());
    // Not while a menu is open (a hint would close it), nor for a cell whose text went.
    if !waiting || !w.rows.is_live(label) || !popup::open_popups().is_empty() {
        return;
    }
    let sources = w.text_of(label).map(|t| readings(&t)).unwrap_or_default();
    if sources.is_empty() {
        *k.hint.shown.borrow_mut() = None;
        return;
    }
    let item = w.rows.item[cell as usize];
    let runs: Vec<(Arc<str>, MutationId)> = sources.into_iter().map(|s| (s.clone(), w.run(Some(item), Some(rule), &LifeRun::Reading { source: s }.spec()))).collect();
    let ids: Vec<MutationId> = runs.iter().map(|r| r.1).collect();
    let size = [WIDTH, PAD * 2.0 + LINE * runs.len() as f32];
    let build: Builder = Rc::new(move |w: &mut World, hint, root| {
        // The hint never takes the pointer.
        if let Some(it) = w.items.get_mut(&hint) {
            it.body = BodyHit::None;
        }
        let col = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(PAD), look::floating_visual());
        for (source, id) in &runs {
            let (source, id) = (source.clone(), *id);
            let name: Arc<str> = format!("Reading of {source}").into();
            // Its own text: re-encoded when this reading's value changes, by nothing else.
            let l = w.bound_label(col, LayoutStyle::default().w(Sizing::Fill(1.0)).h(Sizing::Fixed(LINE)), look::text(look::SMALL, INK), move |w| line(&source, w.run_state(id).as_ref()).into());
            w.semantics(l, Semantics { role: Role::Label, name: Some(name), live: Some(Live::Polite), ..Default::default() });
        }
    });
    let k2 = k.clone();
    let on_close: popup::OnClose = Rc::new(move |w: &mut World| {
        // Dismissed, or its cell went: its readings stop.
        if let Some(s) = k2.hint.shown.borrow_mut().take() {
            for id in s.runs {
                w.forget_run(id);
            }
        }
    });
    match popup::open(w, cell, PopupDef { title: "Readings".into(), size, side: PopupSide::Below, layer: layer::TOOLTIP }, build, Some(on_close)) {
        Some(p) => *k.hint.shown.borrow_mut() = Some(Shown { cell, timer: None, popup: Some(p), runs: ids }),
        None => {
            *k.hint.shown.borrow_mut() = None;
            for id in ids {
                w.forget_run(id);
            }
        }
    }
}

/// The pointer left `cell` (`None`: whatever is shown goes): the wait is cancelled, the hint
/// closes and its readings stop.
pub(super) fn hide(w: &mut World, k: &Rc<Castle>, cell: Option<NodeIdx>) {
    let ours = k.hint.shown.borrow().as_ref().is_some_and(|s| cell.is_none_or(|c| c == s.cell));
    if !ours {
        return;
    }
    let Some(s) = k.hint.shown.borrow_mut().take() else { return };
    if let Some(t) = s.timer {
        w.cancel_timer(t);
    }
    for id in s.runs {
        w.forget_run(id);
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
        assert_eq!(readings("@balance * freq(@weekly) + sum(@balance, 30d)").iter().map(|s| &**s).collect::<Vec<_>>(), ["@balance", "freq(@weekly)", "sum(@balance, 30d)"]);
        // Plain parentheses are not a call; a call inside a call is read whole; each reading once.
        assert_eq!(readings("(@a + @b) * 2").iter().map(|s| &**s).collect::<Vec<_>>(), ["@a", "@b"]);
        assert_eq!(readings("max(sum(@a, 30d), @b) + @a + @a").iter().map(|s| &**s).collect::<Vec<_>>(), ["sum(@a, 30d)", "max(sum(@a, 30d), @b)", "@a"]);
        assert_eq!(readings(r#"extension(@x, "ns)", "p") + 1"#).iter().map(|s| &**s).collect::<Vec<_>>(), [r#"extension(@x, "ns)", "p")"#], "a parenthesis inside quotes closes nothing");
        assert!(readings("always").is_empty() && readings("sum(@a, 30d").len() == 1, "an unclosed call: the token alone");
        assert_eq!(&*readings("sum(@a, 30d")[0], "@a");
        assert_eq!(readings(&(0..20).map(|i| format!("@r{i}")).collect::<Vec<_>>().join(" + ")).len(), MAX_READINGS);
    }

    #[test]
    fn a_reading_reads_loading_its_value_no_reading_or_the_refusal() {
        let with = |r: Option<Reading>| RunState::Running(Progress { partial: r.map(Reply::new), ..Progress::default() });
        assert_eq!(line("sum(@a, 30d)", Some(&with(None))), "Loading reading…", "K45");
        assert_eq!(line("sum(@a, 30d)", Some(&with(Some(Reading { value: Some("12.5".into()) })))), "sum(@a, 30d): 12.5", "K48");
        assert_eq!(line("@a", Some(&with(Some(Reading { value: None })))), "@a: No reading");
        assert_eq!(line("@a", Some(&RunState::Failed("forbidden: nothing here is called a".into()))), "@a: nothing here is called a");
        assert_eq!(line("@a", None), "");
    }
}
