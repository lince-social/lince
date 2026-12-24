//! The daily habit helper "Daily Cleaning Room" (I44–I62), on the reader's "Karma" page: a
//! preview of the daily task, its Frequency and its reset Rule, their import, and the task's
//! completion.
//!
//! Changed from the earlier helper (I58–I60): the task's quantity is followed only while the helper is
//! shown; "Cleaning Room completed" shows "☑" at once and goes back with the reason if the Cell
//! refuses; there is no single-request lock — the form, the toggles and "Open Karma" stay usable,
//! a newer preview drops an older answer, and an answer for an older form is marked out of date
//! (I53). The form outlives the helper's rows (I48).

use crate::import::plain;
use crate::runs::{
    Fold, Gap, HabitForm, HabitImported, HabitPreview, HabitTask, InstinctRun, is_zero,
};
use crate::{OP_HABIT_COMPLETE, OP_HABIT_IMPORT, OP_HABIT_PREVIEW, OPEN_KARMA};
use lince_content::bus::MutationId;
use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::{NodeIdx, Role, Semantics};
use lince_content::runs::RunState;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

pub const TITLE: &str = "Daily Cleaning Room";
pub const ABOUT: &str = "Each day sets one Need (-1). Completing it sets zero. Preview the Record, Frequency and Rule before importing.";
pub const BAD_ZONE: &str = "timezone must be a canonical IANA-style identifier";
pub const OUT_OF_DATE: &str = "The preview is out of date. Preview again before importing.";
pub const PREVIEW_FIRST: &str = "Preview the current settings before importing";
pub const IMPORT_FIRST: &str = "Import the daily task first";

/// Whether a zone's name is written as an IANA name is (I49): parts separated by "/", each
/// non-empty, of letters, digits, "_", "-" and "+", not starting with "-"; at most 255 bytes.
pub fn zone_written_well(zone: &str) -> bool {
    !zone.is_empty()
        && zone.len() <= 255
        && zone.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('-')
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+'))
        })
}

/// What is under way.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Preview,
    Import,
}

/// What a reader keeps of the helper apart from its rows (I48).
pub(crate) struct Kept {
    /// The two fields' texts, kept while the helper is not built.
    time: RefCell<Arc<str>>,
    zone: RefCell<Arc<str>>,
    gap: Signal<Gap>,
    fold: Signal<Fold>,
    /// The last preview, with the form it was asked for.
    preview: Signal<Option<Rc<(HabitForm, HabitPreview)>>>,
    /// The task's quantity changed since the preview (I53).
    stale: Signal<bool>,
    /// The task's Record, by uid, once known.
    record: Signal<Option<Arc<str>>>,
    quantity: Signal<Option<Arc<str>>>,
    /// The preview or import under way.
    run: Signal<Option<(MutationId, Op)>>,
    /// "☑" shown before the Cell confirmed the completion (I59 changed).
    completing: Signal<bool>,
    notice: Signal<Arc<str>>,
}

impl Kept {
    pub(crate) fn new(w: &mut World) -> Kept {
        let form = HabitForm::default();
        Kept {
            time: RefCell::new(form.time),
            zone: RefCell::new(form.zone),
            gap: w.signal(form.gap),
            fold: w.signal(form.fold),
            preview: w.signal(None),
            stale: w.signal(false),
            record: w.signal(None),
            quantity: w.signal(None),
            run: w.signal(None),
            completing: w.signal(false),
            notice: w.signal(Arc::<str>::from("")),
        }
    }
}

/// The helper's status text (I51–I53, I57, I58): the preview's lines, the quantity, the notice.
fn status_text(
    form: &HabitForm,
    preview: Option<&(HabitForm, HabitPreview)>,
    stale: bool,
    quantity: Option<&str>,
    notice: &str,
) -> String {
    let mut lines: Vec<String> = Vec::new();
    if let Some((asked, p)) = preview {
        if asked != form || stale {
            lines.push(OUT_OF_DATE.into());
        }
        if p.imported {
            lines.push(
                "Already imported. Existing settings, quantities and pauses are kept.".into(),
            );
        }
        lines.push(format!(
            "{}: {} in {} · {}",
            if p.imported {
                "Initial occurrence"
            } else {
                "First occurrence"
            },
            p.first_local,
            p.zone,
            p.first_utc
        ));
        lines.extend(p.objects.iter().map(|o| {
            format!(
                "{}: {} (@{}){}",
                o.kind,
                o.name,
                o.slug,
                if o.exists {
                    " · exists"
                } else {
                    " · will be created"
                }
            )
        }));
        lines.extend(p.conflicts.iter().map(|c| c.to_string()));
    }
    if let Some(q) = quantity {
        lines.push(format!("Current task quantity: {q}"));
    }
    if !notice.is_empty() {
        lines.push(notice.into());
    }
    lines.join("\n")
}

/// One of the helper's editors (the old helper's: the editor's frame, no padding, the editors'
/// large text, at least 30 high), the width of the helper.
fn editor(w: &mut World, parent: NodeIdx, name: &str, initial: &str, max_chars: usize) -> NodeIdx {
    let l = LayoutStyle {
        min: [0.0, 30.0],
        ..LayoutStyle::default().w(Sizing::Fill(1.0))
    };
    let f = w.field(
        parent,
        l,
        look::field_visual(),
        look::text(22.0, look::INK),
        lince_content::world::FieldBinding::Local,
        false,
    );
    w.semantics(
        f,
        lince_content::rows::Semantics {
            role: lince_content::rows::Role::TextInput,
            name: Some(name.into()),
            ..Default::default()
        },
    );
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.field.max_chars = max_chars;
    }
    if !initial.is_empty() {
        w.set_field_text(f, initial);
    }
    f
}

/// The helper under `parent` (I44–I47).
pub(crate) fn panel(w: &mut World, parent: NodeIdx, item: ItemId, scope: ScopeId, k: Rc<Kept>) {
    let col = look::column(w, parent, 8.0);
    look::label(w, col, look::SECTION, look::INK, TITLE);
    look::paragraph(w, col, look::BODY, look::INK, ABOUT);
    look::label(w, col, look::SMALL, look::INK, "Local time (HH:MM)");
    let time0 = k.time.borrow().clone();
    let time = editor(w, col, "Local time (HH:MM)", &time0, 5);
    look::label(w, col, look::SMALL, look::INK, "Timezone (UTC or an IANA name)");
    let zone0 = k.zone.borrow().clone();
    let zone = editor(w, col, "Timezone (UTC or an IANA name)", &zone0, 255);
    let k0 = k.clone();
    w.on_cleanup(move |w| {
        if let Some(t) = w.field_text(time) {
            *k0.time.borrow_mut() = Arc::from(t);
        }
        if let Some(z) = w.field_text(zone) {
            *k0.zone.borrow_mut() = Arc::from(z);
        }
    });
    let (kf, kh) = (k.clone(), k.clone());
    let tracked = move |w: &mut World| HabitForm {
        time: w
            .field_value(time)
            .map_or_else(|| Arc::from(""), |v| Arc::from(v.0.trim())),
        zone: w
            .field_value(zone)
            .map_or_else(|| Arc::from(""), |v| Arc::from(v.0.trim())),
        gap: w.get(kf.gap),
        fold: w.get(kf.fold),
    };
    let now = move |w: &mut World| HabitForm {
        time: Arc::from(look::field_text(w, time)),
        zone: Arc::from(look::field_text(w, zone)),
        gap: w.peek(kh.gap).unwrap_or(Gap::ShiftForward),
        fold: w.peek(kh.fold).unwrap_or(Fold::First),
    };
    let policies = look::row(w, col, 8.0);
    let (k1, k2) = (k.clone(), k.clone());
    look::bound_button(
        w,
        policies,
        "Clock gap",
        move |w| {
            Arc::from(match w.get(k1.gap) {
                Gap::ShiftForward => "Clock gap: shift forward",
                Gap::Skip => "Clock gap: skip",
                Gap::Pause => "Clock gap: pause",
            })
        },
        move |w| {
            let g = w.peek(k2.gap).unwrap_or(Gap::ShiftForward);
            w.set(k2.gap, g.next());
        },
    );
    let (k1, k2) = (k.clone(), k.clone());
    look::bound_button(
        w,
        policies,
        "Repeated time",
        move |w| {
            Arc::from(if w.get(k1.fold) == Fold::Second {
                "Repeated time: second"
            } else {
                "Repeated time: first"
            })
        },
        move |w| {
            let f = w.peek(k2.fold).unwrap_or(Fold::First);
            w.set(
                k2.fold,
                if f == Fold::First {
                    Fold::Second
                } else {
                    Fold::First
                },
            );
        },
    );
    let buttons = look::row(w, col, 8.0);
    let (k1, now1) = (k.clone(), now.clone());
    look::button(w, buttons, "Preview daily task", move |w| {
        let form = now1(w);
        preview(w, item, &k1, form);
    });
    let (k1, now1) = (k.clone(), now.clone());
    let import_b = look::button(w, buttons, "Import daily task", move |w| {
        let form = now1(w);
        import(w, item, &k1, form);
    });
    let (k1, t1) = (k.clone(), tracked.clone());
    w.effect(move |w| {
        let form = t1(w);
        let ready = w.get(k1.run).is_none()
            && !w.get(k1.stale)
            && w.get(k1.preview)
                .is_some_and(|p| p.0 == form && p.1.conflicts.is_empty());
        w.untrack(|w| {
            w.semantics(
                import_b,
                Semantics {
                    role: Role::Button,
                    name: Some("Import daily task".into()),
                    disabled: !ready,
                    ..Default::default()
                },
            )
        });
    });
    let (k1, k2) = (k.clone(), k.clone());
    let done = move |w: &mut World| {
        w.get(k1.completing) || w.get(k1.quantity).is_some_and(|q| is_zero(&q))
    };
    let done2 = done.clone();
    let complete_b = look::bound_button(
        w,
        buttons,
        "Cleaning Room completed",
        move |w| {
            Arc::from(if done2(w) {
                "☑ Cleaning Room completed"
            } else {
                "☐ Cleaning Room completed"
            })
        },
        move |w| complete(w, item, &k2),
    );
    let k1 = k.clone();
    w.effect(move |w| {
        let checked = done(w);
        let known = w.get(k1.record).is_some() && w.get(k1.quantity).is_some();
        w.untrack(|w| {
            w.semantics(
                complete_b,
                Semantics {
                    role: Role::CheckBox,
                    name: Some("Cleaning Room completed".into()),
                    checked: Some(checked),
                    disabled: !known || checked,
                    ..Default::default()
                },
            )
        });
    });
    let (k1, open_karma) = (k.clone(), w.rt.event_name(OPEN_KARMA));
    look::button(w, buttons, "Open Karma", move |w| {
        let search: Arc<str> = w
            .peek(k1.preview)
            .flatten()
            .and_then(|p| {
                p.1.objects
                    .iter()
                    .find(|o| &*o.kind == "rule")
                    .map(|o| o.slug.clone())
            })
            .unwrap_or_else(|| Arc::from(""));
        w.emit(scope, open_karma, Rc::new(search));
    });
    let k1 = k.clone();
    look::status(w, col, "Daily task status", move |w| {
        let form = tracked(w);
        let (p, stale, q, notice) = (
            w.get(k1.preview),
            w.get(k1.stale),
            w.get(k1.quantity),
            w.get(k1.notice),
        );
        Arc::from(status_text(
            &form,
            p.as_deref(),
            stale,
            q.as_deref(),
            &notice,
        ))
    });
    let k1 = k.clone();
    w.effect(move |w| {
        let Some(record) = w.get(k1.record) else {
            return;
        };
        let id = w.untrack(|w| w.run(Some(item), None, &InstinctRun::HabitTask { record }.spec()));
        w.on_cleanup(move |w| w.forget_run(id));
        let k = k1.clone();
        w.effect(move |w| {
            let task = match w.run_state(id) {
                Some(RunState::Running(p) | RunState::Stopping(p)) => p
                    .partial
                    .as_ref()
                    .and_then(|r| r.get::<HabitTask>().cloned()),
                _ => None,
            };
            let Some(task) = task else { return };
            w.untrack(|w| {
                if w.peek(k.quantity).flatten() != task.quantity {
                    w.set(k.stale, true);
                    w.set(k.quantity, task.quantity.clone());
                }
            });
        });
    });
}

/// "Preview daily task" (I49–I52). A newer preview drops an older answer (I60 changed).
fn preview(w: &mut World, item: ItemId, k: &Rc<Kept>, form: HabitForm) {
    if !zone_written_well(&form.zone) {
        return w.set(k.notice, Arc::from(BAD_ZONE));
    }
    if let Some((id, _)) = w.peek(k.run).flatten() {
        w.forget_run(id);
    }
    let id = w.run(
        Some(item),
        None,
        &InstinctRun::PreviewHabit(form.clone()).spec(),
    );
    w.set(k.run, Some((id, Op::Preview)));
    w.set(k.notice, Arc::from("Preparing the import preview…"));
    let k = k.clone();
    w.on_run_end(id, move |w: &mut World, state: &RunState| {
        w.set(k.run, None);
        match state {
            RunState::Done(reply) => match reply.as_ref().and_then(|r| r.get::<HabitPreview>()) {
                Some(p) => {
                    if p.conflicts.is_empty() {
                        w.report_operation(item, OP_HABIT_PREVIEW);
                    }
                    w.set(
                        k.record,
                        p.objects
                            .iter()
                            .find(|o| &*o.kind == "record" && o.exists)
                            .map(|o| o.uid.clone()),
                    );
                    w.set(k.quantity, p.quantity.clone());
                    w.set(k.stale, false);
                    w.set(k.preview, Some(Rc::new((form, p.clone()))));
                    w.set(k.notice, Arc::from(""));
                }
                None => w.set(k.notice, Arc::from("No import preview returned")),
            },
            RunState::Failed(reason) => w.set(k.notice, Arc::from(plain(reason))),
            _ => w.set(k.notice, Arc::from("")),
        }
    });
}

/// "Import daily task" (I54–I57): exactly the preview of the form as it stands.
fn import(w: &mut World, item: ItemId, k: &Rc<Kept>, form: HabitForm) {
    if w.peek(k.run).flatten().is_some() {
        return;
    }
    let fingerprint = w
        .peek(k.preview)
        .flatten()
        .filter(|p| p.0 == form && p.1.conflicts.is_empty() && w.peek(k.stale) != Some(true))
        .map(|p| p.1.fingerprint.clone());
    let Some(preview) = fingerprint else {
        return w.set(k.notice, Arc::from(PREVIEW_FIRST));
    };
    let id = w.run(
        Some(item),
        None,
        &InstinctRun::ImportHabit { form, preview }.spec(),
    );
    w.set(k.run, Some((id, Op::Import)));
    w.set(k.notice, Arc::from("Importing the daily task…"));
    let k = k.clone();
    w.on_run_end(id, move |w: &mut World, state: &RunState| {
        w.set(k.run, None);
        match state {
            RunState::Done(reply) => match reply.as_ref().and_then(|r| r.get::<HabitImported>()) {
                Some(done) => {
                    w.report_operation(item, OP_HABIT_IMPORT);
                    w.set(
                        k.record,
                        done.objects
                            .iter()
                            .find(|o| &*o.kind == "record")
                            .map(|o| o.uid.clone()),
                    );
                    w.set(k.quantity, Some(done.quantity.clone()));
                    w.set(k.stale, true);
                    if let Some(p) = w.peek(k.preview).flatten() {
                        let mut shown = (*p).clone();
                        shown.1.imported = true;
                        shown.1.objects = done.objects.clone();
                        w.set(k.preview, Some(Rc::new(shown)));
                    }
                    w.set(
                        k.notice,
                        Arc::from("Daily task imported. Edit its ordinary Rule in Karma."),
                    );
                }
                None => w.set(k.notice, Arc::from("No import result returned")),
            },
            RunState::Failed(reason) => w.set(k.notice, Arc::from(plain(reason))),
            _ => w.set(k.notice, Arc::from("")),
        }
    });
}

/// "Cleaning Room completed" (I59 changed): "☑" at once; back to "☐" with the reason if refused.
fn complete(w: &mut World, item: ItemId, k: &Rc<Kept>) {
    let Some(record) = w.peek(k.record).flatten() else {
        return w.set(k.notice, Arc::from(IMPORT_FIRST));
    };
    let quantity = w.peek(k.quantity).flatten();
    if quantity.as_deref().is_none_or(is_zero) || w.peek(k.completing) == Some(true) {
        return;
    }
    w.set(k.completing, true);
    let id = w.run(
        Some(item),
        None,
        &InstinctRun::CompleteHabit { record }.spec(),
    );
    let k = k.clone();
    w.on_run_end(id, move |w: &mut World, state: &RunState| {
        w.set(k.completing, false);
        match state {
            RunState::Done(_) => {
                w.report_operation(item, OP_HABIT_COMPLETE);
                w.set(k.quantity, Some(Arc::from("0")));
                w.set(k.stale, true);
                w.set(k.notice, Arc::from("Cleaning Room completed."));
            }
            RunState::Failed(reason) => w.set(k.notice, Arc::from(plain(reason))),
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::HabitObject;

    fn a_preview() -> HabitPreview {
        HabitPreview {
            fingerprint: "p".into(),
            first_local: "2026-11-27T18:00:00.000".into(),
            zone: "UTC".into(),
            first_utc: "2026-11-27T18:00:00+00:00".into(),
            objects: vec![HabitObject {
                kind: "record".into(),
                uid: "r_room".into(),
                name: "Cleaning Room".into(),
                slug: "cleaning-room".into(),
                exists: false,
            }],
            imported: false,
            quantity: None,
            conflicts: Vec::new(),
        }
    }

    #[test]
    fn a_zone_is_refused_before_sending_unless_written_as_an_iana_name() {
        assert!(
            zone_written_well("UTC")
                && zone_written_well("America/Sao_Paulo")
                && zone_written_well("Etc/GMT+3")
        );
        assert!(
            !zone_written_well("")
                && !zone_written_well("America//X")
                && !zone_written_well("-x")
                && !zone_written_well("a b")
        );
        assert!(!zone_written_well(&"x".repeat(256)));
    }

    #[test]
    fn the_status_says_what_the_preview_found_and_when_it_is_out_of_date() {
        let form = HabitForm::default();
        let shown = (form.clone(), a_preview());
        let text = status_text(&form, Some(&shown), false, Some("-1"), "");
        assert_eq!(
            text,
            "First occurrence: 2026-11-27T18:00:00.000 in UTC · 2026-11-27T18:00:00+00:00\nrecord: Cleaning Room (@cleaning-room) · will be created\nCurrent task quantity: -1"
        );
        let edited = HabitForm {
            time: "09:00".into(),
            ..form.clone()
        };
        assert!(status_text(&edited, Some(&shown), false, None, "").starts_with(OUT_OF_DATE));
        assert!(status_text(&form, Some(&shown), true, None, "").starts_with(OUT_OF_DATE));
        let mut imported = shown.clone();
        imported.1.imported = true;
        imported.1.objects[0].exists = true;
        let text = status_text(
            &form,
            Some(&imported),
            false,
            None,
            "Daily task imported. Edit its ordinary Rule in Karma.",
        );
        assert!(
            text.contains("Already imported.")
                && text.contains("Initial occurrence:")
                && text.contains(" · exists")
                && text.ends_with("Karma.")
        );
        assert_eq!(status_text(&form, None, false, None, ""), "");
    }
}
