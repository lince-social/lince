//! The built-in tools of the new interface, on the content core (`05ah`, `05y`, `05e` §12).
//!
//! A tool is rows, bindings, handlers and requests (`05ah` step 2): it never runs every frame,
//! never knows where it is on the canvas, never keeps its own copy of a Record, never calls the
//! backend and waits, and owns nothing that outlives its scope.
//!
//! | Module | Tool |
//! | --- | --- |
//! | [`card`] | the Record card: a template from a field list; the Record card's own shape |
//! | [`protein`] | the Protein Area: a live query whose rows become card placements |
//! | [`todo`] | the Todo |
//! | [`kanban`] | the Kanban board |
//!
//! The Program installs the tools once ([`Tools::install`]) and gives each native item the
//! builder of its kind ([`Tools::builder`]).

pub mod card;
pub mod kanban;
pub mod protein;
pub mod todo;

use lince_content::world::{Builder, World};
use std::rc::Rc;

/// What a native item is.
#[derive(Clone, Debug)]
pub enum Kind {
    /// A Record card showing the item's Record (`World::items[..].record`).
    RecordCard,
    ProteinArea(protein::ProteinDef),
    Todo(todo::TodoDef),
    Kanban(kanban::KanbanDef),
}

/// The installed tools and the view state they keep apart from their rows (it survives an item
/// being released and rebuilt, and the Program saves it).
#[derive(Clone)]
pub struct Tools {
    pub views: Rc<card::ViewStore>,
}

impl std::fmt::Debug for Tools {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tools").finish_non_exhaustive()
    }
}

impl Tools {
    /// Installs the tools into Content's state.
    pub fn install(w: &mut World) -> Tools {
        Tools { views: Rc::new(card::ViewStore::new(w)) }
    }

    /// The builder of an item of `kind`.
    pub fn builder(&self, kind: Kind) -> Builder {
        match kind {
            Kind::RecordCard => card::record_card(self.views.clone()),
            Kind::ProteinArea(def) => protein::protein_area(def),
            Kind::Todo(def) => todo::todo(def),
            Kind::Kanban(def) => kanban::kanban(def),
        }
    }
}
