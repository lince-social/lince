//! A rule's history (K68–K69, K68 changed): the applications of a rule, newest first, below the
//! rules, opened by a lesson's "pause a rule" step (as the old) or a double press on the rule's
//! line. It is a question that follows the Cell's data ([`HISTORY`]): a
//! new application shows by itself while the panel is open, and nothing is asked once it closes.

use super::{Kept as Castle, Panels, plain};
use crate::form::{self, Asked, Latest};
use crate::runs::Ask;
use lince_content::bus::RecordId;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::look::{self, INK};
use serde_json::{Value as J, json};
use std::rc::Rc;

/// The question, asked on the rule and following the Cell's data: the form is `{"limit": n}` (1 to
/// 100 applications); the answer is `{"applications": [[line, …], …]}`, newest first, each
/// application as the lines the Cell's record of it gives: "{at} · revision {r} · {status}",
/// "Condition: {source}", one "{function}(@{reference}) = {value or error}" per reading, "Computed
/// {x} · Threshold passed (or blocked) · carried {y}", the reason, and per consequence "Consequence
/// {position} · attempt {n} · {status}" with its reason. No data: `null`.
pub const HISTORY: &str = "karma.history";
/// How many applications are asked for.
pub const LIMIT: u32 = 20;

pub(super) struct Kept {
    /// The rule whose history shows; none: the panel is closed.
    pub(super) rule: Signal<Option<RecordId>>,
    ask: Latest,
}

impl Kept {
    pub(super) fn new(w: &mut World) -> Kept {
        Kept {
            rule: w.signal(None),
            ask: Latest::new(w),
        }
    }
}

/// What the panel says for an answer (K68–K69): the applications' lines, a blank line between two.
pub fn lines(asked: Asked<'_>) -> Vec<String> {
    match asked {
        Asked::No | Asked::Stopped => Vec::new(),
        Asked::Waiting => vec!["Reading Rule history…".into()],
        Asked::Failed(why) => vec![plain(why).to_string()],
        Asked::Answer(J::Null) => vec!["No Rule history returned".into()],
        Asked::Answer(v) => {
            let apps = form::jlist(v, "applications");
            if apps.is_empty() {
                return vec!["This Rule has no recorded applications".into()];
            }
            let mut out = Vec::new();
            for (i, app) in apps.iter().enumerate() {
                if i > 0 {
                    out.push(String::new());
                }
                out.extend(
                    app.as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(J::as_str)
                        .map(str::to_string),
                );
            }
            out
        }
    }
}

/// Opens the panel on `rule`; asked again for the rule it shows, it closes. A double press on the
/// rule's line does this: the old castle's lines drew no "History" and still draw none.
pub(super) fn open(w: &mut World, k: &Rc<Castle>, rule: RecordId) {
    let shown = w.peek(k.history.rule).flatten();
    k.history.ask.clear(w);
    w.set(
        k.history.rule,
        if shown == Some(rule) {
            None
        } else {
            Some(rule)
        },
    );
}

/// Opens the panel on `rule`, and leaves it open if it shows that rule already: a lesson's "pause
/// a rule" step opens the paused rule's history (the old lesson's, the only way the old castle
/// opened it).
pub(super) fn show(w: &mut World, k: &Rc<Castle>, rule: RecordId) {
    if w.peek(k.history.rule).flatten() != Some(rule) {
        k.history.ask.clear(w);
        w.set(k.history.rule, Some(rule));
    }
}

/// The panel, built while a rule's history is open.
pub(super) fn panel(w: &mut World, parent: NodeIdx, cx: &Rc<Panels>, rule: RecordId) {
    let k = cx.k.clone();
    let frame = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        super::PANEL_FRAME,
    );
    let label = w
        .untrack(|w| w.read(cx.all))
        .iter()
        .find(|r| r.id == rule)
        .map_or_else(|| "rule".into(), super::Rule::label);
    let row = look::row(w, frame, 8.0);
    crate::form::title(w, row, &format!("Rule history · {label}"));
    let k1 = k.clone();
    look::button(w, row, "Close history", move |w| {
        k1.history.ask.clear(w);
        w.set(k1.history.rule, None);
    });
    k.history.ask.ask(
        w,
        cx.item,
        Some(rule),
        Ask::following(HISTORY, json!({ "limit": LIMIT })),
    );
    let k2 = k.clone();
    w.on_cleanup(move |w| {
        if k2.history.ask.alive(w) {
            k2.history.ask.clear(w);
        }
    });
    let out = look::column(w, frame, 1.0);
    w.semantics(
        out,
        Semantics {
            role: Role::Group,
            name: Some("Rule history".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    let k3 = k.clone();
    let shown = w.memo(move |w| Rc::new(k3.history.ask.read(w, lines)));
    w.effect(move |w| {
        let list = w.read(shown);
        w.untrack(|w| {
            for line in list.iter() {
                if line.is_empty() {
                    w.node(
                        out,
                        NodeKind::Box,
                        LayoutStyle::default().fixed(1.0, 8.0),
                        Visual::NONE,
                    );
                } else {
                    look::paragraph(w, out, look::SMALL, INK, line);
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_history_reads_its_applications_or_says_there_are_none() {
        assert_eq!(lines(Asked::Waiting), ["Reading Rule history…"]);
        assert_eq!(
            lines(Asked::Answer(&json!({"applications": []}))),
            ["This Rule has no recorded applications"]
        );
        assert_eq!(lines(Asked::Answer(&J::Null)), ["No Rule history returned"]);
        assert_eq!(
            lines(Asked::Failed("conflict: Choose 1–100 Rule applications")),
            ["Choose 1–100 Rule applications"]
        );
        let v = json!({"applications": [["2030-01-02 · revision 4 · failed", "price is unavailable"], ["2030-01-01 · revision 3 · blocked", "Condition: @stock * 2"]]});
        assert_eq!(
            lines(Asked::Answer(&v)),
            [
                "2030-01-02 · revision 4 · failed",
                "price is unavailable",
                "",
                "2030-01-01 · revision 3 · blocked",
                "Condition: @stock * 2"
            ]
        );
    }
}
