//! The built-in components of the interface, on the content core (`05ah`, `05y`, `05e` §12).
//!
//! A component is rows, bindings, handlers and requests (`05ah` step 2): it never runs every frame,
//! never knows where it is on the canvas, never keeps its own copy of a Record, never calls the
//! backend and waits, and owns nothing that outlives its scope.
//!
//! | Module | Component |
//! | --- | --- |
//! | [`card`] | the Record card: a template from a field list; the Record card's own shape |
//! | [`protein`] | the Protein Area: a live query whose rows become card placements |
//! | [`todo`] | the Todo |
//! | [`kanban`] | the Kanban board |
//! | [`editor`] | the code editor, on Content's code view |
//! | [`terminal`] | the terminal: an emulator per session writing Content's terminal grid |
//! | [`composition`] | user-authored compositions: checked on a worker, compiled, built as rows |
//! | [`castles`] | custom Castles: the library of saved groups of items, carried out by the Program |
//! | [`organ`] | the Organ component library: components saved as Sand Records |
//!
//! The Program installs the components once ([`Components::install`]) and gives each native item the
//! builder of its kind ([`Components::builder`]). It reads what a component saves with the workspace with
//! [`Components::settings`] and closes an item with [`Components::close`].

pub mod card;
pub mod castles;
pub mod composition;
pub mod editor;
pub mod kanban;
pub mod look;
pub mod organ;
pub mod parts;
pub mod protein;
pub mod terminal;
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
    /// The code editor over a document (several editors may share one).
    Editor(editor::EditorDef),
    /// A terminal showing a session (several items may show one).
    Terminal(terminal::TerminalDef),
    /// The Terminal Castle: a terminal in the old Castle's frame, with its buttons.
    TerminalCastle(terminal::TerminalDef),
    /// A user-authored composition, from its saved document.
    Composition(composition::CompositionDef),
    /// The custom Castles library (saved groups of items).
    Castles,
    /// The Organ component library.
    Organ(organ::OrganDef),
}

/// The installed components and the view state they keep apart from their rows (it survives an item
/// being released and rebuilt, and the Program saves it).
#[derive(Clone)]
pub struct Components {
    pub views: Rc<card::ViewStore>,
    pub todos: Rc<todo::TodoStore>,
    pub kanbans: Rc<kanban::KanbanStore>,
    /// The documents open in code editors.
    pub docs: Rc<editor::DocStore>,
    /// The terminal sessions.
    pub sessions: Rc<terminal::SessionStore>,
    /// The compositions' checked documents.
    pub compositions: Rc<composition::CompositionStore>,
    /// The custom Castles: the list the Program keeps and the operations it carries out.
    pub castles: Rc<castles::Castles>,
    /// The Organ library: what the user asked of the Program from it.
    pub organ: Rc<organ::Organ>,
}

impl std::fmt::Debug for Components {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Components").finish_non_exhaustive()
    }
}

impl Components {
    /// Installs the components into Content's state.
    pub fn install(w: &mut World) -> Components {
        let views = Rc::new(card::ViewStore::new(w));
        protein::Areas::set_views(w, views.clone());
        let compositions = Rc::new(composition::CompositionStore::default());
        compositions.parts.set_views(views.clone());
        let castles = castles::Castles::new(w);
        let organ = organ::Organ::new(w);
        Components {
            views,
            todos: Rc::new(todo::TodoStore::default()),
            kanbans: Rc::new(kanban::KanbanStore::default()),
            docs: Rc::new(editor::DocStore::default()),
            sessions: Rc::new(terminal::SessionStore::default()),
            compositions,
            castles,
            organ,
        }
    }

    /// What an item saves with the workspace, as the kind to rebuild it with: a Todo's settings
    /// (`05ah` #34), a Kanban's query. `None` for an item whose kind keeps nothing of its own here.
    pub fn settings(&self, w: &World, item: lince_content::vocab::ItemId) -> Option<Kind> {
        self.todos
            .settings(w, item)
            .map(Kind::Todo)
            .or_else(|| self.kanbans.settings(w, item).map(Kind::Kanban))
            .or_else(|| self.docs.picked(item).map(Kind::Editor))
    }

    /// Closes an item: its rows, its placements and the queries it opened go
    /// ([`World::remove_item`]), and so does the state its component kept for it.
    pub fn close(&self, w: &mut World, item: lince_content::vocab::ItemId) {
        w.remove_item(item);
        self.todos.forget(w, item);
        self.kanbans.forget(w, item);
        self.compositions.forget(w, item);
        self.docs.forget(item);
    }

    /// Declares item `item` of `kind`: a Protein Area's or a Kanban's data binding (its query
    /// and the placements it makes) is made now, so it places its cards even while the item is
    /// shown only as a summary (C-50); other kinds as `w.add_item(item, title, builder(kind))`.
    pub fn declare(
        &self,
        w: &mut World,
        item: lince_content::vocab::ItemId,
        title: &str,
        kind: Kind,
    ) {
        match kind {
            Kind::ProteinArea(def) => {
                let (b, bind) = protein::protein_area_parts(def);
                w.add_bound_item(item, title, b, bind);
            }
            Kind::Kanban(def) => {
                let (b, bind) = kanban::kanban_parts(def, self.kanbans.clone());
                w.add_bound_item(item, title, b, bind);
            }
            other => w.add_item(item, title, self.builder(other)),
        }
    }

    /// The builder of an item of `kind`.
    pub fn builder(&self, kind: Kind) -> Builder {
        match kind {
            Kind::RecordCard => card::record_card(self.views.clone()),
            Kind::ProteinArea(def) => protein::protein_area(def),
            Kind::Todo(def) => todo::todo_in(def, self.todos.clone()),
            Kind::Kanban(def) => kanban::kanban_in(def, self.kanbans.clone()),
            Kind::Editor(def) => editor::editor_in(def, self.docs.clone()),
            Kind::Terminal(def) => terminal::terminal(self.sessions.open(&def), def.face, def.size),
            Kind::TerminalCastle(def) => terminal::terminal_castle(self.sessions.clone(), def),
            Kind::Composition(def) => composition::composition_in(def, self.compositions.clone()),
            Kind::Castles => castles::castles_component(self.castles.clone()),
            Kind::Organ(def) => organ::organ_castle(def, self.organ.clone()),
        }
    }
}
