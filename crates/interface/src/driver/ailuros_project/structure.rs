//! The **Project structure** status (01): the root sheets, sub-sheets and boards of the open
//! revision, read from its staged sources by `lince_ailuros_project::structure`. A blank sheet
//! project reads "1 root sheet · 0 sub-sheets · no board"; a sheet that does not read, a root its
//! KiCad project does not list and sheets with no project are named after the counts.

use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::structure;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;

use super::{Castle, NO_PROJECT};

/// The `Project structure` status line, under `parent`.
pub(crate) fn status(w: &mut World, parent: NodeIdx, view: &Rc<Castle>) {
    let v = view.clone();
    look::status(w, parent, "Project structure", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from(NO_PROJECT);
        };
        let _ = w.get(shared.turn);
        let read = structure::of(shared.session.borrow().sources());
        Arc::from(read.to_string())
    });
}
