use crate::runs::{ImportPreview, Imported, InstinctRun};
use crate::{OP_CANCEL_PREVIEW, OP_IMPORT, OP_PREVIEW_CLEAN, OP_PREVIEW_CONFLICT, OPEN_RECORD};
use lince_content::bus::MutationId;
use lince_content::list::{ListDef, RowBuilder};
use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::runs::RunState;
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look;
use std::rc::Rc;
use std::sync::Arc;

pub const PREVIEW: &str = "Preview handbook import";
pub const WAITING: &str = "Waiting for the Cell…";
pub const REVIEW: &str = "Review the exact Records below. Cancel makes no changes.";
pub const NO_PREVIEW: &str = "No import preview returned.";
pub const NO_RESULT: &str = "No import result returned.";
pub const SUBMITTED: &str = "The import was submitted to the Cell. Closing this status does not cancel the atomic import. Preview again to inspect the result.";
const LIST_HEIGHT: f32 = 180.0;
const BODY_GAP: f32 = 12.0;
const PANE_GAP: f32 = 10.0;

pub fn plain(reason: &str) -> &str {
    for prefix in [
        "consequence: ",
        "forbidden: ",
        "conflict: ",
        "invalid-input: ",
    ] {
        if let Some(rest) = reason.strip_prefix(prefix) {
            return rest;
        }
    }
    reason
}

pub(crate) struct Kept {
    run: Signal<Option<(MutationId, bool)>>,
    shown: Signal<bool>,
    message: Signal<Arc<str>>,
    preview: Signal<Option<Rc<ImportPreview>>>,
    fresh: Signal<bool>,
    submitted: Signal<bool>,
    imported: Signal<bool>,
    details: Signal<Option<u32>>,
}

impl Kept {
    pub(crate) fn new(w: &mut World) -> Kept {
        Kept {
            run: w.signal(None),
            shown: w.signal(false),
            message: w.signal(Arc::<str>::from("")),
            preview: w.signal(None),
            fresh: w.signal(false),
            submitted: w.signal(false),
            imported: w.signal(false),
            details: w.signal(None),
        }
    }
}

fn request(w: &mut World, item: ItemId, k: &Rc<Kept>, commit: bool) {
    if w.peek(k.run).flatten().is_some() {
        return;
    }
    let run = if commit {
        let Some(p) = w
            .peek(k.preview)
            .flatten()
            .filter(|_| w.peek(k.fresh) == Some(true))
        else {
            return;
        };
        InstinctRun::Import {
            fingerprint: p.fingerprint.clone(),
        }
    } else {
        InstinctRun::PreviewImport
    };
    let id = w.run(Some(item), None, &run.spec());
    w.set(k.run, Some((id, commit)));
    w.set(k.shown, true);
    w.set(k.submitted, commit);
    w.set(k.imported, false);
    w.set(k.message, Arc::from(WAITING));
    let k = k.clone();
    w.on_run_end(id, move |w: &mut World, state: &RunState| {
        w.set(k.run, None);
        match state {
            RunState::Done(reply) if commit => match reply.as_ref().and_then(|r| r.get::<Imported>()) {
                Some(done) => {
                    w.report_operation(item, OP_IMPORT);
                    w.set(k.imported, true);
                    w.set(k.fresh, false);
                    w.set(k.message, Arc::from(format!("Imported {} Records; reused {}. Reading and learning progress are separate.", done.created, done.reused)));
                }
                None => {
                    w.set(k.submitted, false);
                    w.set(k.message, Arc::from(NO_RESULT));
                }
            },
            RunState::Done(reply) => match reply.as_ref().and_then(|r| r.get::<ImportPreview>()) {
                Some(p) => {
                    w.report_operation(item, if p.conflicts.is_empty() { OP_PREVIEW_CLEAN } else { OP_PREVIEW_CONFLICT });
                    w.set(k.preview, Some(Rc::new(p.clone())));
                    w.set(k.details, None);
                    w.set(k.fresh, true);
                    w.set(k.message, Arc::from(REVIEW));
                }
                None => w.set(k.message, Arc::from(NO_PREVIEW)),
            },
            RunState::Failed(reason) => {
                w.set(k.fresh, false);
                w.set(k.submitted, false);
                w.set(k.message, Arc::from(plain(reason)));
            }
            _ => {}
        }
    });
}

fn cancel(w: &mut World, item: ItemId, k: &Rc<Kept>) {
    if w.peek(k.submitted) != Some(true) && w.peek(k.imported) != Some(true) {
        w.report_operation(item, OP_CANCEL_PREVIEW);
    }
    if let Some((id, commit)) = w.peek(k.run).flatten() {
        if commit {
            w.notices.push(Arc::from(SUBMITTED));
        }
        w.forget_run(id);
    }
    w.set(k.run, None);
    w.set(k.shown, false);
    w.set(k.preview, None);
    w.set(k.fresh, false);
    w.set(k.submitted, false);
    w.set(k.imported, false);
    w.set(k.details, None);
    w.set(k.message, Arc::from(""));
}

pub(crate) fn previewing(w: &mut World, k: &Kept) -> bool {
    w.get(k.preview).is_some()
}

pub(crate) fn column_layout(taken: bool) -> LayoutStyle {
    let l = look::column_layout().gap(BODY_GAP);
    if taken { l.h(Sizing::Fill(1.0)) } else { l }
}

fn list_layout() -> LayoutStyle {
    let mut l = LayoutStyle::column()
        .w(Sizing::Fill(1.0))
        .h(Sizing::Fill(1.0));
    l.max[1] = LIST_HEIGHT;
    l
}

pub(crate) fn controls(
    w: &mut World,
    parent: NodeIdx,
    item: ItemId,
    scope: ScopeId,
    k: Rc<Kept>,
) -> NodeIdx {
    let col = w.node(parent, NodeKind::Box, column_layout(false), Visual::NONE);
    let k1 = k.clone();
    look::button(w, col, PREVIEW, move |w| request(w, item, &k1, false));
    let k2 = k.clone();
    w.effect(move |w| {
        if !w.get(k2.shown) {
            return;
        }
        let k = k2.clone();
        w.untrack(|w| status(w, col, item, scope, k));
    });
    col
}

fn status(w: &mut World, col: NodeIdx, item: ItemId, scope: ScopeId, k: Rc<Kept>) {
    let k1 = k.clone();
    let message = w.bound_label(
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(look::BODY, look::INK),
        move |w| w.get(k1.message),
    );
    w.semantics(
        message,
        Semantics {
            role: Role::Label,
            name: Some("Handbook import status".into()),
            live: Some(lince_content::rows::Live::Polite),
            ..Default::default()
        },
    );
    let (k1, k2) = (k.clone(), k.clone());
    look::bound_button(
        w,
        col,
        "Cancel import",
        move |w| {
            Arc::from(if w.get(k1.submitted) || w.get(k1.imported) {
                "Close import status"
            } else {
                "Cancel import"
            })
        },
        move |w| cancel(w, item, &k2),
    );
    let k1 = k.clone();
    w.effect(move |w| {
        let Some(p) = w.get(k1.preview) else { return };
        let k = k1.clone();
        w.untrack(|w| {
            let group = preview(w, col, scope, k.clone(), p);
            let commit = w.node(
                group,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)).align(
                    lince_content::style::Align::Stretch,
                    lince_content::style::Align::Start,
                ),
                Visual::NONE,
            );
            w.effect(move |w| {
                let ready = w.get(k.fresh)
                    && w.get(k.run).is_none()
                    && w.get(k.preview).is_some_and(|p| p.conflicts.is_empty());
                if ready {
                    let k = k.clone();
                    w.untrack(|w| {
                        let at = w.node(
                            commit,
                            NodeKind::Box,
                            LayoutStyle {
                                padding: [0.0, BODY_GAP, 0.0, 0.0],
                                ..LayoutStyle::column().w(Sizing::Fill(1.0)).align(
                                    lince_content::style::Align::Stretch,
                                    lince_content::style::Align::Start,
                                )
                            },
                            Visual::NONE,
                        );
                        look::button(w, at, "Import these Records", move |w| {
                            request(w, item, &k, true)
                        });
                    });
                }
            });
        });
    });
}

#[derive(Clone, Copy)]
enum Row {
    Conflict(usize),
    Record(usize),
    Vocabulary,
}

fn row_of(p: &ImportPreview, i: usize) -> Row {
    if i < p.conflicts.len() {
        Row::Conflict(i)
    } else if i - p.conflicts.len() < p.records.len() {
        Row::Record(i - p.conflicts.len())
    } else {
        Row::Vocabulary
    }
}

fn preview(
    w: &mut World,
    col: NodeIdx,
    scope: ScopeId,
    k: Rc<Kept>,
    p: Rc<ImportPreview>,
) -> NodeIdx {
    look::label(
        w,
        col,
        look::BODY,
        look::INK,
        &format!(
            "{} new · {} reusable · {} conflicts",
            p.created,
            p.reused,
            p.conflicts.len()
        ),
    );
    let group = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let line = (look::SMALL * look::LINE_HEIGHT).ceil();
    let count = p.conflicts.len() + p.records.len() + 1;
    let p2 = p.clone();
    let estimate = move |i: u32| match row_of(&p2, i as usize) {
        Row::Conflict(_) => (look::BODY * look::LINE_HEIGHT).ceil() + PANE_GAP,
        Row::Record(_) => line * 3.0 + look::BUTTON_MIN_H + 2.0 * PANE_GAP,
        Row::Vocabulary => line * (2.0 + p2.concepts.len() as f32) + PANE_GAP,
    };
    let open_record = w.rt.event_name(OPEN_RECORD);
    let p3 = p.clone();
    let build: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index: Signal<u32>| {
        let row = w.owner_node(
            list,
            NodeKind::Box,
            LayoutStyle {
                padding: [0.0, 0.0, 0.0, PANE_GAP],
                ..LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fit)
                    .gap(PANE_GAP)
                    .align(
                        lince_content::style::Align::Stretch,
                        lince_content::style::Align::Start,
                    )
            },
            Visual::NONE,
        );
        let (k, p) = (k.clone(), p3.clone());
        w.effect(move |w| {
            let i = w.get(index);
            let (open, imported) = (w.get(k.details) == Some(i), w.get(k.imported));
            let (k, p) = (k.clone(), p.clone());
            w.untrack(|w| match row_of(&p, i as usize) {
                Row::Conflict(c) => {
                    look::paragraph(w, row, look::BODY, look::INK, &p.conflicts[c]);
                }
                Row::Record(r) => {
                    let rec = &p.records[r];
                    look::paragraph(
                        w,
                        row,
                        look::SMALL,
                        look::INK,
                        &format!(
                            "{} · @{} · {}\nQuantity: {}\nAssertions and identity: {}",
                            rec.head, rec.slug, rec.uid, rec.quantity, rec.assertions
                        ),
                    );
                    look::button(
                        w,
                        row,
                        if open { "Hide text" } else { "Review text" },
                        move |w| w.set(k.details, (!open).then_some(i)),
                    );
                    if open {
                        look::paragraph(w, row, look::SMALL, look::MUTED, &rec.body);
                    }
                    if imported {
                        let uid = rec.uid.clone();
                        look::button(w, row, "Inspect Record", move |w| {
                            w.emit(scope, open_record, Rc::new(uid.clone()))
                        });
                    }
                }
                Row::Vocabulary => {
                    let concepts: Vec<String> = p
                        .concepts
                        .iter()
                        .map(|(name, uid)| format!("#{name} · {uid}"))
                        .collect();
                    look::paragraph(
                        w,
                        row,
                        look::SMALL,
                        look::INK,
                        &format!(
                            "Lince Instinct Vocabulary: {}\nConcepts and units:\n{}",
                            p.vocabulary,
                            concepts.join("\n")
                        ),
                    );
                }
            });
        });
        row
    });
    let list = w.list(
        group,
        list_layout(),
        Visual::NONE,
        ListDef {
            count: count as u32,
            row_h: line * 3.0 + look::BUTTON_MIN_H + 2.0 * PANE_GAP,
            estimate: Some(&estimate),
        },
        build,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("Handbook import Records".into()),
            ..Default::default()
        },
    );
    group
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_is_shown_without_the_backends_kind() {
        assert_eq!(
            plain("forbidden: Handbook import requires the local owner session."),
            "Handbook import requires the local owner session."
        );
        assert_eq!(
            plain("consequence: The local Organ is unavailable."),
            "The local Organ is unavailable."
        );
        assert_eq!(
            plain("The Cell is disconnected."),
            "The Cell is disconnected."
        );
    }

    #[test]
    fn a_preview_takes_the_body_and_its_list_gives_way() {
        assert_eq!(column_layout(false).size[1], Sizing::Fit);
        assert_eq!(column_layout(true).size[1], Sizing::Fill(1.0));
        assert_eq!(column_layout(true).gap, column_layout(false).gap);
        let list = list_layout();
        assert_eq!(
            (list.size[1], list.max[1], list.min[1]),
            (Sizing::Fill(1.0), LIST_HEIGHT, 0.0)
        );
    }

    #[test]
    fn the_list_shows_conflicts_then_records_then_the_vocabulary() {
        let rec = crate::runs::ImportRecord {
            head: "A".into(),
            slug: "a".into(),
            uid: "r_a".into(),
            quantity: "No quantity".into(),
            assertions: "".into(),
            body: "".into(),
        };
        let p = ImportPreview {
            fingerprint: "f".into(),
            created: 1,
            reused: 0,
            conflicts: vec!["x".into()],
            records: vec![rec],
            vocabulary: "v".into(),
            concepts: Vec::new(),
        };
        assert!(matches!(row_of(&p, 0), Row::Conflict(0)));
        assert!(matches!(row_of(&p, 1), Row::Record(0)));
        assert!(matches!(row_of(&p, 2), Row::Vocabulary));
    }
}
