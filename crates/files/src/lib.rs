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

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Explorer(explorer::ExplorerDef),
    Operation(operation::OperationDef),
    Command(command::CommandDef),
    Document(document::DocumentDef),
}

struct Shared {
    explorers: Rc<explorer::Store>,
    operations: Rc<operation::Store>,
    commands: Rc<RefCell<Option<operation::Commands>>>,
    castles: Rc<command::Store>,
    documents: Rc<document::Store>,
    chooser: Rc<drop::Chooser>,
}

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

    pub fn set_commands(&self, commands: operation::Commands) {
        *self.shared.commands.borrow_mut() = Some(commands);
    }

    pub fn set_command_close(&self, close: command::Close) {
        self.shared.castles.set_close(close);
    }

    pub fn set_command_resized(&self, resized: command::Close) {
        self.shared.castles.set_resized(resized);
    }

    pub fn dropped(
        &self,
        w: &mut World,
        workspace: u8,
        what: drop::Dropped,
        at: Option<[f64; 2]>,
    ) -> Result<(), &'static str> {
        drop::dropped(w, &self.shared.chooser, workspace, what, at)
    }

    pub fn drag_over(&self, w: &mut World, workspace: u8, on: bool) {
        drop::hovering(w, &self.shared.chooser, workspace, on);
    }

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

    pub fn settings(&self, w: &World, item: ItemId) -> Option<Kind> {
        let s = &self.shared;
        s.explorers
            .settings(w, item)
            .map(Kind::Explorer)
            .or_else(|| s.castles.settings(w, item).map(Kind::Command))
            .or_else(|| s.documents.settings(w, item).map(Kind::Document))
            .or_else(|| s.operations.settings(w, item).map(Kind::Operation))
    }

    pub fn close(&self, w: &mut World, item: ItemId) {
        self.shared.explorers.forget(w, item);
        self.shared.operations.forget(w, item);
        self.shared.castles.forget(w, item);
        self.shared.documents.forget(w, item);
    }
}
