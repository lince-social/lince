//! The file components on the content core (`05q` package E; the design's `05ae`): the file explorer,
//! saved Commands and their runs, operations, the document viewer, and what a drop from outside
//! becomes. Each component depends on `lince-content` (and the shared controls of `lince-controls`)
//! only (`05x`).
//!
//! How each component works follows the design: a component is rows, bindings, handlers and requests (`05ah` step 2). It never runs every frame, never
//! knows where it is on the canvas, never calls the backend and waits, and owns nothing that
//! outlives its scope.
//!
//! **No component names a path** (`05u` #40): a file is reached through a grant the user made in the
//! interface's picker or by a drop, and a place is that grant's source and a path inside it.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`runs`] | the typed contract with the Program's adapter: runs, their replies, places |
//! | [`explorer`] | the file explorer: tree, grid, path search, changes of files |
//! | [`operation`] | the Operation Sand: `@slug` and `/command` on the canvas |
//! | [`command`] | the Command Castle: a saved Command, its runs and their output |
//! | [`document`] | the document viewer: PDF and EPUB, a page or a chapter at a time |
//! | [`drop`] | what a drop becomes: the chooser of how to show a dropped file, link or text |
//!
//! The Program installs the components once ([`Files::install`]).

pub mod command;
pub mod credits;
pub mod document;
pub mod drop;
pub mod explorer;
pub mod operation;
pub mod runs;

use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use std::cell::RefCell;
use std::rc::Rc;

/// What a native item of the Files components is.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// The file explorer (FE1–FE60).
    Explorer(explorer::ExplorerDef),
    /// The Operation Sand (OS1–OS15).
    Operation(operation::OperationDef),
    /// The Command Castle (CC1–CC40).
    Command(command::CommandDef),
    /// The document viewer (DV1–DV20).
    Document(document::DocumentDef),
}

/// What the components share apart from any item's rows.
struct Shared {
    explorers: Rc<explorer::Store>,
    operations: Rc<operation::Store>,
    /// The Program's commands, for the Operation's `/` (none until it gives them).
    commands: Rc<RefCell<Option<operation::Commands>>>,
    castles: Rc<command::Store>,
    documents: Rc<document::Store>,
    chooser: Rc<drop::Chooser>,
}

/// The installed components and the state they keep apart from their rows.
#[derive(Clone)]
pub struct Files {
    shared: Rc<Shared>,
}

impl std::fmt::Debug for Files {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Files").finish_non_exhaustive()
    }
}

impl Files {
    /// Installs the components into Content's state.
    pub fn install(_w: &mut World) -> Files {
        Files {
            shared: Rc::new(Shared {
                explorers: Rc::default(),
                operations: Rc::default(),
                commands: Rc::default(),
                castles: Rc::default(),
                documents: Rc::default(),
                chooser: Rc::default(),
            }),
        }
    }

    /// The Program's commands, which an Operation Sand lists after `/` and runs by path.
    pub fn set_commands(&self, commands: operation::Commands) {
        *self.shared.commands.borrow_mut() = Some(commands);
    }

    /// How a Command Castle that never showed a Command closes on "Cancel" (the Program removes
    /// it and the Area of influence placed around it). Unset: the castle removes itself.
    pub fn set_command_close(&self, close: command::Close) {
        self.shared.castles.set_close(close);
    }

    /// What follows a Command Castle's resize (the Program gives its Area of influence the
    /// castle's box). Unset: nothing.
    pub fn set_command_resized(&self, resized: command::Close) {
        self.shared.castles.set_resized(resized);
    }

    /// Something was dropped on the canvas Stage workspace `workspace` shows (ED1–ED3): dropped
    /// text is placed at once, a file or a link opens the chooser; refused, with why, while a
    /// choice is open. `at`: where it was dropped, in the world of the canvas, when known: what
    /// is placed goes there.
    pub fn dropped(
        &self,
        w: &mut World,
        workspace: u8,
        what: drop::Dropped,
        at: Option<[f64; 2]>,
    ) -> Result<(), &'static str> {
        drop::dropped(w, &self.shared.chooser, workspace, what, at)
    }

    /// Another program's drag started (`on`) or ended over the canvas `workspace` shows: the
    /// chooser says "Release to choose a Sand" meanwhile ([`drop::hovering`]).
    pub fn drag_over(&self, w: &mut World, workspace: u8, on: bool) {
        drop::hovering(w, &self.shared.chooser, workspace, on);
    }

    /// The builder of an item of `kind`.
    pub fn builder(&self, kind: Kind) -> Builder {
        match kind {
            Kind::Explorer(def) => explorer::explorer(self.shared.explorers.clone(), def),
            Kind::Operation(def) => operation::operation(
                self.shared.operations.clone(),
                self.shared.commands.clone(),
                def,
            ),
            Kind::Command(def) => command::command(self.shared.castles.clone(), def),
            Kind::Document(def) => document::document(self.shared.documents.clone(), def),
        }
    }

    /// What item `item` saves with the workspace, when it is one of the components' with kept state.
    pub fn settings(&self, w: &World, item: ItemId) -> Option<Kind> {
        let s = &self.shared;
        s.explorers
            .settings(w, item)
            .map(Kind::Explorer)
            .or_else(|| s.castles.settings(w, item).map(Kind::Command))
            .or_else(|| s.documents.settings(w, item).map(Kind::Document))
            .or_else(|| s.operations.settings(w, item).map(Kind::Operation))
    }

    /// An item was closed: its kept state goes. The Program then removes the item.
    pub fn close(&self, w: &mut World, item: ItemId) {
        self.shared.explorers.forget(w, item);
        self.shared.operations.forget(w, item);
        self.shared.castles.forget(w, item);
        self.shared.documents.forget(w, item);
    }
}
