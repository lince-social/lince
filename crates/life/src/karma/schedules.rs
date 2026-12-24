//! Scheduled changes (K70–K85): one change, or a start and an end, at dates — after a duration, at
//! a date with its offset, or at a local date in a time zone. Each saved boundary is also an
//! ordinary rule in the table (K85).
//!
//! The schedules are a live list ([`SCHEDULES`], K71 changed): read while the panel is open,
//! following the Cell's data, never while it is closed. Saving, cancelling and retrying are
//! changes answered by their own receipts (K80 changed): nothing blocks the panel meanwhile.
//! Resolving a local date is a question (K77 changed): a newer one drops the older answer. The
//! editor's draft is kept with the castle and saved with it (K135).

use super::{Kept as Castle, Panels, plain, say};
use crate::actions::LifeAction;
use crate::form::{self, Asked, Latest, Texts};
use crate::runs::Ask;
use lince_content::bus::SubId;
use lince_content::reactive::{Host, RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::look::{self, INK, MUTED};
use serde_json::{Value as J, json};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// The live list of scheduled changes: one row per schedule, whose `life_data` is `{"name",
/// "revision", "cancelled": bool, "boundaries": [{"uid", "purpose" ("once" | "start" | "end"),
/// "at" (the date in UTC, RFC 3339, or null), "status", "reason", "rule" (the boundary's rule as
/// Content's Record id, text, or null), "retry": bool}], "edit": the draft that edits it, or
/// "edit_error": why it cannot be edited}`. One more row, without a name, carries `{"new": a new
/// schedule's draft, "templates": [{"label", "text"}]}`: the Transfer consequences the acting
/// Person may schedule (K78).
///
/// A draft is `{"uid", "revision", "name", "range": bool, "dates": [{"kind": "After" | "Instant" |
/// "Local", "value", "timezone", "tzdb", "gap", "fold"}; 2], "consequences": [text; 2]}`; `tzdb` is
/// the Cell's and is passed back as given.
pub const SCHEDULES: &str = "karma.schedules";
/// Saves the draft sent as the form (K79–K81).
pub const SAVE: &str = "karma.save-schedule";
/// Cancels the future changes of the schedule it is sent on, at `{"revision"}` (K83).
pub const CANCEL: &str = "karma.cancel-schedule";
/// Retries a failed or blocked boundary of the schedule it is sent on: `{"revision", "boundary"}`
/// (the boundary's uid, K84).
pub const RETRY: &str = "karma.retry-schedule";
/// Which installed time-zone rules resolve a local date (K77): the form is `{"date", "timezone",
/// "gap", "fold"}`; the answer is `{"choices": [{"label": "Use {UTC date} · timezone rules
/// {version}", "date": the date as a draft's}]}`.
pub const RESOLVE: &str = "karma.resolve-date";

const KINDS: [&str; 3] = ["After", "Instant", "Local"];
const MODES: [&str; 3] = ["After a duration", "Date with offset", "Local date"];
const DATE_CAPTIONS: [&str; 3] = [
    "Duration from saving (for example 3d)",
    "Date and time with UTC offset",
    "Local date and time",
];
const GAPS: [&str; 2] = ["Missing time: refuse", "Missing time: shift forward"];
const GAP_VALUES: [&str; 2] = ["pause", "shift-forward"];
const FOLDS: [&str; 2] = ["Repeated time: first", "Repeated time: second"];
const FOLD_VALUES: [&str; 2] = ["first", "second"];
const NOTE: &str = "Dates and outcomes stay saved when the forecast cache is rebuilt. Cancelling future work leaves the current quantity as it is.";
/// The most Transfer templates offered per section (K78).
const MAX_TEMPLATES: usize = 24;
/// The form's texts: the name, then per section its date, its time zone and its consequence.
const NAME: usize = 0;
const fn date(i: usize) -> usize {
    1 + 3 * i
}
const fn zone(i: usize) -> usize {
    2 + 3 * i
}
const fn consequence(i: usize) -> usize {
    3 + 3 * i
}

/// The choices of a resolved local date waiting to be picked: the section, what was asked (date,
/// zone, gap, fold) and the Cell's answers.
type Choices = (usize, [Arc<str>; 4], Rc<Vec<J>>);

pub(super) struct Kept {
    pub(super) open: Signal<bool>,
    sub: SubId,
    /// The editor is open.
    editing: Signal<bool>,
    /// What the Cell gave of the draft being edited: its uid, revision, shape and each date's
    /// time-zone rules.
    base: RefCell<J>,
    /// Counts replacements of the draft, for what shows its shape.
    loaded: Signal<u32>,
    texts: Rc<Texts>,
    kinds: [Signal<usize>; 2],
    gaps: [Signal<usize>; 2],
    folds: [Signal<usize>; 2],
    resolve: Latest,
    choices: Signal<Option<Choices>>,
}

impl Kept {
    pub(super) fn new(w: &mut World, saved: Option<&str>) -> Kept {
        let k = Kept {
            open: w.signal(false),
            sub: w.own_sub(),
            editing: w.signal(false),
            base: RefCell::new(J::Null),
            loaded: w.signal(0),
            texts: Texts::new(
                w,
                &[
                    "Scheduled change",
                    "1d",
                    "UTC",
                    "@room = -1",
                    "2d",
                    "UTC",
                    "@room = 0",
                ],
            ),
            kinds: [w.signal(0), w.signal(0)],
            gaps: [w.signal(0), w.signal(0)],
            folds: [w.signal(0), w.signal(0)],
            resolve: Latest::new(w),
            choices: w.signal(None),
        };
        if let Some(draft) = saved
            .and_then(|s| serde_json::from_str::<J>(s).ok())
            .filter(valid)
        {
            k.load(w, &draft);
            w.set(k.editing, true);
        }
        k
    }

    /// The open editor's draft, to save with the castle (K135).
    pub(super) fn saved(&self, w: &World) -> Option<Arc<str>> {
        w.peek(self.editing)
            .unwrap_or(false)
            .then(|| self.draft(w).to_string().into())
    }

    /// Puts `draft` in the editor.
    fn load(&self, w: &mut World, draft: &J) {
        *self.base.borrow_mut() = draft.clone();
        self.texts.set(w, NAME, form::jstr(draft, "name"));
        for i in 0..2 {
            let d = draft
                .get("dates")
                .and_then(|d| d.get(i))
                .cloned()
                .unwrap_or(J::Null);
            self.texts.set(w, date(i), form::jstr(&d, "value"));
            self.texts.set(w, zone(i), form::jstr(&d, "timezone"));
            self.texts.set(
                w,
                consequence(i),
                draft
                    .get("consequences")
                    .and_then(|c| c.get(i))
                    .and_then(J::as_str)
                    .unwrap_or(""),
            );
            w.set(
                self.kinds[i],
                KINDS
                    .iter()
                    .position(|k| *k == form::jstr(&d, "kind"))
                    .unwrap_or(0),
            );
            w.set(
                self.gaps[i],
                usize::from(form::jstr(&d, "gap") == GAP_VALUES[1]),
            );
            w.set(
                self.folds[i],
                usize::from(form::jstr(&d, "fold") == FOLD_VALUES[1]),
            );
        }
        let n = w.peek(self.loaded).unwrap_or(0);
        w.set(self.loaded, n.wrapping_add(1));
    }

    /// Whether the draft is a start and an end.
    fn range(&self) -> bool {
        form::jbool(&self.base.borrow(), "range")
    }

    /// The draft as the editor holds it now.
    fn draft(&self, w: &World) -> J {
        let base = self.base.borrow();
        let dates: Vec<J> = (0..2)
            .map(|i| {
                let given = base
                    .get("dates")
                    .and_then(|d| d.get(i))
                    .cloned()
                    .unwrap_or(J::Null);
                let keep = |key: &str, values: [&str; 2], choice: usize| {
                    let raw = form::jstr(&given, key);
                    if !raw.is_empty() && !values.contains(&raw) && choice == 0 {
                        raw.to_string()
                    } else {
                        values[choice % 2].to_string()
                    }
                };
                json!({
                    "kind": KINDS[w.peek(self.kinds[i]).unwrap_or(0) % 3],
                    "value": &*self.texts.get(date(i)),
                    "timezone": &*self.texts.get(zone(i)),
                    "tzdb": given.get("tzdb").cloned().unwrap_or(J::Null),
                    "gap": keep("gap", GAP_VALUES, w.peek(self.gaps[i]).unwrap_or(0)),
                    "fold": keep("fold", FOLD_VALUES, w.peek(self.folds[i]).unwrap_or(0)),
                })
            })
            .collect();
        json!({
            "uid": base.get("uid").cloned().unwrap_or(J::Null),
            "revision": base.get("revision").cloned().unwrap_or(J::Null),
            "name": &*self.texts.get(NAME),
            "range": self.range(),
            "dates": dates,
            "consequences": [&*self.texts.get(consequence(0)), &*self.texts.get(consequence(1))],
        })
    }
}

/// Whether a saved draft can be put back in the editor (K136): its texts within the editor's limits.
fn valid(draft: &J) -> bool {
    let short = |v: Option<&J>, max: usize| v.and_then(J::as_str).is_some_and(|s| s.len() <= max);
    short(draft.get("name"), 256)
        && (0..2).all(|i| {
            let d = draft.get("dates").and_then(|d| d.get(i));
            short(d.and_then(|d| d.get("value")), 256)
                && short(d.and_then(|d| d.get("timezone")), 255)
                && short(draft.get("consequences").and_then(|c| c.get(i)), 16_384)
        })
}

/// A schedule's line (K72): "{name} · revision {r}", " · cancelled" when it is.
pub fn schedule_line(name: &str, revision: i64, cancelled: bool) -> String {
    format!(
        "{} · revision {revision}{}",
        if name.is_empty() { "Schedule" } else { name },
        if cancelled { " · cancelled" } else { "" }
    )
}

/// A boundary's line (K73): "{once, start or end} · {date in UTC, or Unknown date} · {status}"
/// with " · {reason}".
pub fn boundary_line(b: &J) -> String {
    let purpose = b.get("purpose").and_then(J::as_str).unwrap_or("change");
    let at = b.get("at").and_then(J::as_str).unwrap_or("Unknown date");
    let status = b.get("status").and_then(J::as_str).unwrap_or("unknown");
    let reason = b
        .get("reason")
        .and_then(J::as_str)
        .map_or(String::new(), |r| format!(" · {r}"));
    format!("{purpose} · {at} · {status}{reason}")
}

fn frame(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        super::PANEL_FRAME,
    )
}

/// Sends a change of a schedule and says its refusal; `done` runs when it is accepted.
fn send(
    w: &mut World,
    k: &Rc<Castle>,
    record: Option<u64>,
    action: LifeAction,
    done: impl FnOnce(&mut World, &Rc<Castle>) + 'static,
) {
    let id = w.action(record, &action.json());
    let k = k.clone();
    w.on_receipt(id, move |w, result| {
        if !w.rt_ref().signal_alive(k.status.id) {
            return;
        }
        match result {
            Ok(()) => done(w, &k),
            Err(reason) => say(w, &k, plain(&reason)),
        }
    });
}

/// The panel (K70), built while it is open.
pub(super) fn panel(w: &mut World, parent: NodeIdx, cx: &Rc<Panels>) {
    let k = cx.k.clone();
    let s = &k.schedules;
    form::open_rows(w, cx.item, s.sub, SCHEDULES, "");
    let sub = s.sub;
    w.on_cleanup(move |w| form::close_rows(w, sub));
    let frame = frame(w, parent);
    let row = look::row(w, frame, 8.0);
    look::label(w, row, look::SECTION, INK, "Scheduled changes");
    let rows = {
        let k = k.clone();
        w.memo(move |w| Rc::new(form::rows(w, k.schedules.sub)))
    };
    for (label, range) in [("One change", false), ("Start and end", true)] {
        let k1 = k.clone();
        look::button(w, row, label, move |w| {
            let fresh = w
                .untrack(|w| w.read(rows))
                .iter()
                .find_map(|r| r.data.get("new").cloned());
            let Some(mut draft) = fresh else {
                return say(w, &k1, "Scheduled changes are still loading");
            };
            draft["range"] = J::Bool(range);
            k1.schedules.load(w, &draft);
            w.set(k1.schedules.choices, None);
            w.set(k1.schedules.editing, true);
        });
    }
    let item = cx.item;
    look::button(w, row, "Refresh outcomes", move |w| {
        form::close_rows(w, sub);
        form::open_rows(w, item, sub, SCHEDULES, "");
    });
    let k2 = k.clone();
    look::status(w, frame, "Scheduled changes status", move |w| {
        form::rows_refusal(w, k2.schedules.sub).map_or_else(
            || Arc::from(""),
            |why| format!("Could not read scheduled changes: {}", plain(&why)).into(),
        )
    });
    let c = cx.clone();
    form::part(
        w,
        frame,
        6.0,
        {
            let k = k.clone();
            move |w| {
                w.get(k.schedules.editing)
                    .then(|| w.get(k.schedules.loaded))
            }
        },
        move |w, slot, _| editor(w, slot, &c, rows),
    );
    let list = look::column(w, frame, 4.0);
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("scheduled changes".into()),
            ..Default::default()
        },
    );
    let c = cx.clone();
    w.effect(move |w| {
        let all = w.read(rows);
        let c = c.clone();
        w.untrack(|w| {
            for r in all.iter().filter(|r| r.data.get("new").is_none()) {
                schedule(w, list, &c, r);
            }
        });
    });
}

/// One schedule with its boundaries.
fn schedule(w: &mut World, list: NodeIdx, cx: &Rc<Panels>, r: &form::Row) {
    let k = &cx.k;
    let (id, revision, cancelled) = (r.id, r.revision, form::jbool(&r.data, "cancelled"));
    let col = look::column(w, list, 2.0);
    w.semantics(
        col,
        Semantics {
            role: Role::ListItem,
            ..Default::default()
        },
    );
    let row = look::row(w, col, 8.0);
    look::label(
        w,
        row,
        look::BODY,
        INK,
        &schedule_line(&r.name, revision, cancelled),
    );
    if !cancelled {
        let (k1, data) = (k.clone(), r.data.clone());
        look::button(w, row, "Edit dates and changes", move |w| {
            match data.get("edit").filter(|e| e.is_object()) {
                Some(draft) => {
                    k1.schedules.load(w, draft);
                    w.set(k1.schedules.choices, None);
                    w.set(k1.schedules.editing, true);
                }
                None => say(
                    w,
                    &k1,
                    data.get("edit_error")
                        .and_then(J::as_str)
                        .unwrap_or("Schedule boundaries are unavailable"),
                ),
            }
        });
        let k2 = k.clone();
        look::button(w, row, "Cancel future changes", move |w| {
            send(
                w,
                &k2,
                Some(id),
                LifeAction::change(CANCEL, json!({ "revision": revision })),
                |_, _| {},
            )
        });
    }
    for b in form::jlist(&r.data, "boundaries") {
        let line = look::row(w, col, 8.0);
        look::label(w, line, look::SMALL, MUTED, &boundary_line(b));
        if let Some(rule) = b
            .get("rule")
            .and_then(J::as_str)
            .and_then(|t| t.parse::<u64>().ok())
        {
            let c = cx.clone();
            look::button(w, line, "Open Rule", move |w| {
                let found = w
                    .untrack(|w| w.read(c.all))
                    .iter()
                    .find(|r| r.id == rule)
                    .cloned();
                match found {
                    Some(r) => super::open_edit(w, &c.k, &r, 4),
                    None => say(w, &c.k, "Rule not found"),
                }
            });
        }
        if form::jbool(b, "retry") {
            let (k3, boundary) = (k.clone(), form::jstr(b, "uid").to_string());
            look::button(w, line, "Retry original occurrence", move |w| {
                send(
                    w,
                    &k3,
                    Some(id),
                    LifeAction::change(
                        RETRY,
                        json!({ "revision": revision, "boundary": boundary }),
                    ),
                    |_, _| {},
                )
            });
        }
    }
}

/// The editor (K74): the name, a section per date, "Save schedule" and "Close editor".
fn editor(
    w: &mut World,
    parent: NodeIdx,
    cx: &Rc<Panels>,
    rows: lince_content::reactive::Memo<Rc<Vec<form::Row>>>,
) {
    let k = cx.k.clone();
    let s = &k.schedules;
    let col = form::section(w, parent, "Schedule editor");
    s.texts.input(w, col, NAME, "Schedule name", 256);
    let templates: Rc<Vec<(Arc<str>, Arc<str>)>> = Rc::new(
        w.untrack(|w| w.read(rows))
            .iter()
            .flat_map(|r| {
                form::jlist(&r.data, "templates")
                    .iter()
                    .map(|t| {
                        (
                            Arc::from(form::jstr(t, "label")),
                            Arc::from(form::jstr(t, "text")),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .take(MAX_TEMPLATES)
            .collect(),
    );
    section(w, col, &k, 0, "Change / start", &templates);
    if s.range() {
        section(
            w,
            col,
            &k,
            1,
            "End (the example sets the current quantity to zero)",
            &templates,
        );
    }
    let row = look::row(w, col, 8.0);
    let k1 = k.clone();
    look::button(w, row, "Save schedule", move |w| {
        let draft = k1.schedules.draft(w);
        say(w, &k1, "Saving the schedule…");
        send(w, &k1, None, LifeAction::change(SAVE, draft), |w, k| {
            w.set(k.schedules.editing, false);
            say(w, k, "Schedule saved; outcomes will update here");
        });
    });
    let k2 = k.clone();
    look::button(w, row, "Close editor", move |w| {
        k2.schedules.resolve.clear(w);
        w.set(k2.schedules.choices, None);
        w.set(k2.schedules.editing, false);
    });
    form::note(w, col, NOTE);
}

/// One date's section (K75–K78): how its date is given, the date, a local date's zone and
/// choices, the consequence, and the Transfer templates.
fn section(
    w: &mut World,
    parent: NodeIdx,
    k: &Rc<Castle>,
    i: usize,
    title: &str,
    templates: &Rc<Vec<(Arc<str>, Arc<str>)>>,
) {
    let s = &k.schedules;
    let col = form::section(w, parent, title);
    let kind = s.kinds[i];
    let modes = look::row(w, col, 6.0);
    for (m, label) in MODES.into_iter().enumerate() {
        let b = look::button(w, modes, label, move |w| w.set(kind, m));
        w.effect(move |w| {
            let on = w.get(kind) == m;
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    name: Some(label.into()),
                    selected: Some(on),
                    ..Default::default()
                },
            );
        });
    }
    let k1 = k.clone();
    form::part(
        w,
        col,
        4.0,
        move |w| Some(w.get(kind)),
        move |w, slot, mode| {
            let s = &k1.schedules;
            s.texts
                .input(w, slot, date(i), DATE_CAPTIONS[mode % 3], 256);
            if mode != 2 {
                return;
            }
            s.texts.input(w, slot, zone(i), "Timezone", 255);
            let row = look::row(w, slot, 8.0);
            form::cycle(w, row, s.gaps[i], &GAPS, |_| {});
            form::cycle(w, row, s.folds[i], &FOLDS, |_| {});
            let k2 = k1.clone();
            look::button(w, row, "Resolve local date", move |w| resolve(w, &k2, i));
            let k3 = k1.clone();
            form::part(
                w,
                slot,
                2.0,
                {
                    let k = k1.clone();
                    move |w| w.get(k.schedules.choices).filter(|c| c.0 == i).map(|c| c.2)
                },
                move |w, slot, found| {
                    for (n, choice) in found.iter().enumerate() {
                        let k = k3.clone();
                        look::button(w, slot, form::jstr(choice, "label"), move |w| {
                            pick(w, &k, i, n)
                        });
                    }
                },
            );
        },
    );
    s.texts.input(
        w,
        col,
        consequence(i),
        "Consequence (for example @room = -1)",
        16_384,
    );
    if !templates.is_empty() {
        let row = w.node(
            col,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.0)).gap(1.0),
            Visual::NONE,
        );
        for (label, text) in templates.iter() {
            let (k4, text) = (k.clone(), text.clone());
            look::button(w, row, label, move |w| {
                k4.schedules.texts.set(w, consequence(i), &text)
            });
        }
    }
}

/// What a resolve asks: the section's date, zone, gap and fold as they are now.
fn asked(w: &World, k: &Castle, i: usize) -> [Arc<str>; 4] {
    let s = &k.schedules;
    [
        Arc::from(s.texts.trimmed(date(i)).as_str()),
        Arc::from(s.texts.trimmed(zone(i)).as_str()),
        Arc::from(GAP_VALUES[w.peek(s.gaps[i]).unwrap_or(0) % 2]),
        Arc::from(FOLD_VALUES[w.peek(s.folds[i]).unwrap_or(0) % 2]),
    ]
}

/// "Resolve local date" (K77 changed): a question; one answer is applied, several are offered.
fn resolve(w: &mut World, k: &Rc<Castle>, i: usize) {
    let what = asked(w, k, i);
    w.set(k.schedules.choices, None);
    let item = k.item.get();
    let id = k.schedules.resolve.ask(w, item, None, Ask::new(RESOLVE, json!({ "date": &*what[0], "timezone": &*what[1], "gap": &*what[2], "fold": &*what[3] })));
    let k = k.clone();
    w.on_run_end(id, move |w, state| {
        if !k.schedules.resolve.alive(w) || k.schedules.resolve.id(w) != Some(id) {
            return;
        }
        let found: Result<Vec<J>, String> = form::with_asked(Some(state), |a| match a {
            Asked::Answer(v) => Ok(form::jlist(v, "choices").to_vec()),
            Asked::Failed(why) => Err(plain(why).to_string()),
            _ => Err(String::new()),
        });
        match found {
            Err(why) if why.is_empty() => {}
            Err(why) => say(w, &k, why),
            Ok(found) if found.is_empty() => say(
                w,
                &k,
                "No installed timezone rules resolve this date with the selected gap/fold choices",
            ),
            Ok(found) => {
                let one = found.len() == 1;
                w.set(k.schedules.choices, Some((i, what, Rc::new(found))));
                if one {
                    pick(w, &k, i, 0);
                } else {
                    say(w, &k, "Choose the resolved date and timezone rules");
                }
            }
        }
    });
}

/// Takes choice `n` of section `i`'s resolved dates (K77): refused when the date was edited since.
fn pick(w: &mut World, k: &Rc<Castle>, i: usize, n: usize) {
    let s = &k.schedules;
    let Some((section, what, found)) = w.peek(s.choices).flatten() else {
        return;
    };
    let Some(choice) = found
        .get(n)
        .and_then(|c| c.get("date"))
        .filter(|_| section == i)
    else {
        return;
    };
    if asked(w, k, i) != what {
        return say(w, k, "The date changed; resolve it again");
    }
    {
        let mut base = s.base.borrow_mut();
        if let Some(dates) = base.get_mut("dates").and_then(J::as_array_mut)
            && let Some(slot) = dates.get_mut(i)
        {
            *slot = choice.clone();
        }
    }
    s.texts.set(w, date(i), form::jstr(choice, "value"));
    s.texts.set(w, zone(i), form::jstr(choice, "timezone"));
    w.set(
        s.gaps[i],
        usize::from(form::jstr(choice, "gap") == GAP_VALUES[1]),
    );
    w.set(
        s.folds[i],
        usize::from(form::jstr(choice, "fold") == FOLD_VALUES[1]),
    );
    w.set(s.kinds[i], 2);
    w.set(s.choices, None);
    say(
        w,
        k,
        "Local date resolved with the installed timezone rules",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedules_and_boundaries_read_as_the_product_writes_them() {
        assert_eq!(schedule_line("Winter", 3, false), "Winter · revision 3");
        assert_eq!(
            schedule_line("Winter", 4, true),
            "Winter · revision 4 · cancelled"
        );
        assert_eq!(
            boundary_line(
                &json!({"purpose": "start", "at": "2030-01-01T09:00:00+00:00", "status": "pending"})
            ),
            "start · 2030-01-01T09:00:00+00:00 · pending"
        );
        assert_eq!(
            boundary_line(
                &json!({"purpose": "end", "at": null, "status": "failed", "reason": "price is unavailable"})
            ),
            "end · Unknown date · failed · price is unavailable"
        );
    }

    #[test]
    fn a_saved_draft_over_its_limits_is_not_restored() {
        let ok = json!({"name": "Winter", "range": false, "dates": [{"kind": "After", "value": "1d", "timezone": "UTC"}, {"kind": "After", "value": "2d", "timezone": "UTC"}], "consequences": ["@room = -1", "@room = 0"]});
        assert!(valid(&ok));
        let mut long = ok.clone();
        long["name"] = J::String("x".repeat(257));
        assert!(!valid(&long), "K136");
        assert!(!valid(&json!({"name": "Winter"})));
    }
}
