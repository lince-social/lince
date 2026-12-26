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

pub const HISTORY: &str = "karma.history";
pub const LIMIT: u32 = 20;

pub(super) struct Kept {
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

pub(super) fn show(w: &mut World, k: &Rc<Castle>, rule: RecordId) {
    if w.peek(k.history.rule).flatten() != Some(rule) {
        k.history.ask.clear(w);
        w.set(k.history.rule, Some(rule));
    }
}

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
    let row = look::wrap_row(w, frame);
    w.reveal_after_layout(row);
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
