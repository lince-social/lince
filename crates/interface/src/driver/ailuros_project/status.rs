//! What every attached view of a project shows beside `Project revision`: `Selected source` and
//! `Save state` (01-project, the native authoring route).
//!
//! Both are read from the one shared session and from what the destination's write grant said
//! ([`lince_ailuros_project::session::Published`]), and both follow the session's `turn`, so a
//! selection made in one view, an edit in another and a write the Program accepts are shown at
//! once by every view attached to the session. No view keeps an answer of its own.
//!
//! The answers themselves are typed in the session (`Session::selected_source`,
//! `Session::save_state`); this module only renders them, so a test of the session is a test of
//! what every view reads.

use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::session::{Head, Published};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;

use super::{Castle, NO_PROJECT};

/// `Selected source` and `Save state`, one labelled status each, under `Project revision`.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    {
        let v = view.clone();
        look::status(w, body, "Selected source", move |w| source_text(w, &v));
    }
    {
        let v = view.clone();
        look::status(w, body, "Save state", move |w| save_text(w, &v));
    }
    {
        let v = view.clone();
        look::status(w, body, "Draft head", move |w| head_text(w, &v));
    }
}

/// Where the working draft stands beside the last exported revision (`Session::head`): what a
/// recovered draft holds beyond its archive.
fn head_text(w: &mut World, view: &Rc<Castle>) -> Arc<str> {
    let Some(shared) = view.shared(w) else {
        return Arc::from(NO_PROJECT);
    };
    let _ = w.get(shared.turn);
    Arc::from(head_line(&shared.session.borrow().head()))
}

/// `head` in words: the exported revision, the edits since it and the sources they changed.
fn head_line(head: &Head) -> String {
    let edits = head.journal.saturating_sub(head.exported_at.unwrap_or(0));
    let sources = if head.unsaved.is_empty() {
        "no source changed".to_owned()
    } else {
        format!("{} source(s) changed: {}", head.unsaved.len(), head.unsaved.join(", "))
    };
    match &head.exported {
        Some(revision) => format!("Revision {revision} · {edits} edit(s) since · {sources}"),
        None => format!("No revision exported yet · {edits} edit(s) · {sources}"),
    }
}

/// The source that holds the shared selection, or the entry when nothing is selected, with the
/// project's display name. Never a path of the machine and never a grant handle.
fn source_text(w: &mut World, view: &Rc<Castle>) -> Arc<str> {
    let Some(shared) = view.shared(w) else {
        return Arc::from(NO_PROJECT);
    };
    let _ = w.get(shared.turn);
    let selection = shared.selected();
    let session = shared.session.borrow();
    Arc::from(format!(
        "{} · project {}",
        session.selected_source(selection.as_ref()),
        session.display()
    ))
}

/// Whether the draft is safely written, judged against what the Program said of the last write
/// through the destination's grant.
fn save_text(w: &mut World, view: &Rc<Castle>) -> Arc<str> {
    let Some(shared) = view.shared(w) else {
        return Arc::from(NO_PROJECT);
    };
    let _ = w.get(shared.turn);
    let accepted = shared.accepted.borrow();
    let pending = shared.pending.borrow();
    let said = shared.work.receipt.borrow();
    let state = shared.session.borrow().save_state(Published {
        accepted: accepted.as_ref(),
        pending: pending.as_ref(),
        said: said.as_deref(),
    });
    Arc::from(state.to_string())
}

#[cfg(test)]
mod head_tests {
    use super::*;
    use lince_ailuros_project::RevisionId;

    #[test]
    fn the_draft_head_counts_the_edits_since_the_exported_revision() {
        let head = Head {
            journal: 7,
            exported: Some(RevisionId("r2".to_owned())),
            exported_at: Some(4),
            unsaved: vec!["bench/contacts.csv".to_owned()],
        };
        assert_eq!(
            head_line(&head),
            "Revision r2 · 3 edit(s) since · 1 source(s) changed: bench/contacts.csv"
        );
        let fresh = Head {
            journal: 0,
            exported: None,
            exported_at: None,
            unsaved: Vec::new(),
        };
        assert_eq!(head_line(&fresh), "No revision exported yet · 0 edit(s) · no source changed");
    }
}
