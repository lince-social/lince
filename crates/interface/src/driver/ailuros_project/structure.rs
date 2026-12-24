use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::structure;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;

use super::{Castle, NO_PROJECT};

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
