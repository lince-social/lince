//! The handbook import (I31–I43), under every page of a reader: a preview of exactly what an
//! import would create, reuse or refuse, then the import of that preview, all or nothing.
//!
//! Both are runs (`World::run`, I38–I39 changed): the status shows at once, "Cancel import" stops
//! a preview immediately and its answer is dropped, and nothing guesses at a time-out. An import
//! that was sent is not cancelled by closing its status (the Cell's import is atomic): the notice
//! says so. The preview's Records are a virtual list (I34 changed). The Cell's refusals are shown
//! as plain reasons (I40 changed) in a polite status line (I42 changed). The status belongs to its
//! reader and outlives its rows (I41).

use crate::runs::{ImportPreview, Imported, InstinctRun};
use crate::{OPEN_RECORD, OP_CANCEL_PREVIEW, OP_IMPORT, OP_PREVIEW_CLEAN, OP_PREVIEW_CONFLICT};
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
/// I38: closing the status of an import that was sent.
pub const SUBMITTED: &str = "The import was submitted to the Cell. Closing this status does not cancel the atomic import. Preview again to inspect the result.";
/// The preview list's height (I34).
const LIST_HEIGHT: f32 = 180.0;

/// A reason as the user reads it (I40 changed): without the backend's kind before it.
pub fn plain(reason: &str) -> &str {
    for prefix in ["consequence: ", "forbidden: ", "conflict: ", "invalid-input: "] {
        if let Some(rest) = reason.strip_prefix(prefix) {
            return rest;
        }
    }
    reason
}

/// What a reader keeps of its import apart from its rows (I41).
pub(crate) struct Kept {
    /// The request under way: its run, and whether it is the import (else a preview).
    run: Signal<Option<(MutationId, bool)>>,
    /// The status is shown (from the first request until it is cancelled or closed).
    shown: Signal<bool>,
    message: Signal<Arc<str>>,
    preview: Signal<Option<Rc<ImportPreview>>>,
    /// The shown preview may be imported: no refusal and no import since it came.
    fresh: Signal<bool>,
    /// "Import these Records" was pressed, or the import is done: the button reads "Close import
    /// status".
    submitted: Signal<bool>,
    imported: Signal<bool>,
    /// The Record whose text is shown ("Review text"), one at a time.
    details: Signal<Option<u32>>,
}

impl Kept {
    pub(crate) fn new(w: &mut World) -> Kept {
        Kept { run: w.signal(None), shown: w.signal(false), message: w.signal(Arc::<str>::from("")), preview: w.signal(None), fresh: w.signal(false), submitted: w.signal(false), imported: w.signal(false), details: w.signal(None) }
    }
}

/// Starts the preview, or the import of the shown preview (I32, I36). Nothing while a request is
/// under way (I31).
fn request(w: &mut World, item: ItemId, k: &Rc<Kept>, commit: bool) {
    if w.peek(k.run).flatten().is_some() {
        return;
    }
    let run = if commit {
        let Some(p) = w.peek(k.preview).flatten().filter(|_| w.peek(k.fresh) == Some(true)) else { return };
        InstinctRun::Import { fingerprint: p.fingerprint.clone() }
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
            // I40: after a refusal a shown preview stays but cannot be imported.
            RunState::Failed(reason) => {
                w.set(k.fresh, false);
                w.set(k.submitted, false);
                w.set(k.message, Arc::from(plain(reason)));
            }
            _ => {}
        }
    });
}

/// "Cancel import" / "Close import status" (I38): the status, list and buttons go at once. A
/// preview under way is stopped and its answer dropped; an import that was sent is not cancelled,
/// and the notice says so.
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

/// The import's controls under a reader's page (I31, I5).
pub(crate) fn controls(w: &mut World, parent: NodeIdx, item: ItemId, scope: ScopeId, k: Rc<Kept>) {
    let col = look::column(w, parent, 6.0);
    let top = look::row(w, col, 8.0);
    let k1 = k.clone();
    look::button(w, top, PREVIEW, move |w| request(w, item, &k1, false));
    // The status and what follows it exist only while the status is shown.
    let k2 = k.clone();
    w.effect(move |w| {
        if !w.get(k2.shown) {
            return;
        }
        let k = k2.clone();
        w.untrack(|w| status(w, col, top, item, scope, k));
    });
}

fn status(w: &mut World, col: NodeIdx, top: NodeIdx, item: ItemId, scope: ScopeId, k: Rc<Kept>) {
    let k1 = k.clone();
    look::status(w, col, "Handbook import status", move |w| w.get(k1.message));
    let (k1, k2) = (k.clone(), k.clone());
    look::bound_button(w, top, "Cancel import", move |w| Arc::from(if w.get(k1.submitted) || w.get(k1.imported) { "Close import status" } else { "Cancel import" }), move |w| cancel(w, item, &k2));
    // I36: only with a fresh preview that has no conflicts and nothing under way.
    let k1 = k.clone();
    w.effect(move |w| {
        let ready = w.get(k1.fresh) && w.get(k1.run).is_none() && w.get(k1.preview).is_some_and(|p| p.conflicts.is_empty());
        if ready {
            let k = k1.clone();
            w.untrack(|w| {
                look::button(w, top, "Import these Records", move |w| request(w, item, &k, true));
            });
        }
    });
    // I34: the counts, then the Records.
    let k1 = k.clone();
    w.effect(move |w| {
        let Some(p) = w.get(k1.preview) else { return };
        let k = k1.clone();
        w.untrack(|w| preview(w, col, scope, k, p));
    });
}

/// What a row of the preview list is.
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

fn preview(w: &mut World, col: NodeIdx, scope: ScopeId, k: Rc<Kept>, p: Rc<ImportPreview>) {
    look::label(w, col, look::BODY, look::INK, &format!("{} new · {} reusable · {} conflicts", p.created, p.reused, p.conflicts.len()));
    let line = (look::SMALL * 1.3).ceil();
    let count = p.conflicts.len() + p.records.len() + 1;
    let p2 = p.clone();
    // Before a row is laid out: a conflict one line, a Record three lines and its button, the
    // Vocabulary two lines and one per concept.
    let estimate = move |i: u32| match row_of(&p2, i as usize) {
        Row::Conflict(_) => line * 2.0,
        Row::Record(_) => line * 5.0,
        Row::Vocabulary => line * (2.0 + p2.concepts.len() as f32),
    };
    let open_record = w.rt.event_name(OPEN_RECORD);
    let p3 = p.clone();
    let build: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index: Signal<u32>| {
        let row = w.owner_node(list, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit).pad(3.0).gap(2.0), Visual::NONE);
        let (k, p) = (k.clone(), p3.clone());
        w.effect(move |w| {
            let i = w.get(index);
            let (open, imported) = (w.get(k.details) == Some(i), w.get(k.imported));
            let (k, p) = (k.clone(), p.clone());
            w.untrack(|w| match row_of(&p, i as usize) {
                Row::Conflict(c) => {
                    look::paragraph(w, row, look::SMALL, look::DANGER, &p.conflicts[c]);
                }
                Row::Record(r) => {
                    let rec = &p.records[r];
                    look::paragraph(w, row, look::SMALL, look::INK, &format!("{} · @{} · {}\nQuantity: {}\nAssertions and identity: {}", rec.head, rec.slug, rec.uid, rec.quantity, rec.assertions));
                    let buttons = look::row(w, row, 8.0);
                    look::button(w, buttons, if open { "Hide text" } else { "Review text" }, move |w| w.set(k.details, (!open).then_some(i)));
                    // I37: after the import every listed Record can be inspected.
                    if imported {
                        let uid = rec.uid.clone();
                        look::button(w, buttons, "Inspect Record", move |w| w.emit(scope, open_record, Rc::new(uid.clone())));
                    }
                    if open {
                        look::paragraph(w, row, look::SMALL, look::MUTED, &rec.body);
                    }
                }
                Row::Vocabulary => {
                    let concepts: Vec<String> = p.concepts.iter().map(|(name, uid)| format!("#{name} · {uid}")).collect();
                    look::paragraph(w, row, look::SMALL, look::INK, &format!("Lince Instinct Vocabulary: {}\nConcepts and units:\n{}", p.vocabulary, concepts.join("\n")));
                }
            });
        });
        row
    });
    let list = w.list(col, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fixed(LIST_HEIGHT)), look::field_visual(), ListDef { count: count as u32, row_h: line * 5.0, estimate: Some(&estimate) }, build);
    w.semantics(list, Semantics { role: Role::List, name: Some("Handbook import Records".into()), ..Default::default() });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_is_shown_without_the_backends_kind() {
        assert_eq!(plain("forbidden: Handbook import requires the local owner session."), "Handbook import requires the local owner session.");
        assert_eq!(plain("consequence: The local Organ is unavailable."), "The local Organ is unavailable.");
        assert_eq!(plain("The Cell is disconnected."), "The Cell is disconnected.");
    }

    #[test]
    fn the_list_shows_conflicts_then_records_then_the_vocabulary() {
        let rec = crate::runs::ImportRecord { head: "A".into(), slug: "a".into(), uid: "r_a".into(), quantity: "No quantity".into(), assertions: "".into(), body: "".into() };
        let p = ImportPreview { fingerprint: "f".into(), created: 1, reused: 0, conflicts: vec!["x".into()], records: vec![rec], vocabulary: "v".into(), concepts: Vec::new() };
        assert!(matches!(row_of(&p, 0), Row::Conflict(0)));
        assert!(matches!(row_of(&p, 1), Row::Record(0)));
        assert!(matches!(row_of(&p, 2), Row::Vocabulary));
    }
}
