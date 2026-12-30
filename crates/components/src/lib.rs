pub mod card;
pub mod castles;
mod catwalk;
pub mod composition;
pub mod editor;
pub mod kanban;
pub mod look;
pub mod lynx;
pub mod organ;
pub mod parts;
pub mod protein;
pub mod terminal;
pub mod todo;

use lince_content::world::{Builder, World};
use std::rc::Rc;

#[derive(Clone, Debug)]
pub enum Kind {
    RecordCard,
    ProteinArea(protein::ProteinDef),
    Todo(todo::TodoDef),
    Kanban(kanban::KanbanDef),
    Editor(editor::EditorDef),
    Terminal(terminal::TerminalDef),
    TerminalCastle(terminal::TerminalDef),
    Composition(composition::CompositionDef),
    Castles,
    Catwalk,
    Organ(organ::OrganDef),
}

#[derive(Clone)]
pub struct Components {
    pub views: Rc<card::ViewStore>,
    pub todos: Rc<todo::TodoStore>,
    pub kanbans: Rc<kanban::KanbanStore>,
    pub docs: Rc<editor::DocStore>,
    pub sessions: Rc<terminal::SessionStore>,
    pub compositions: Rc<composition::CompositionStore>,
    pub castles: Rc<castles::Castles>,
    pub organ: Rc<organ::Organ>,
}

impl std::fmt::Debug for Components {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Components").finish_non_exhaustive()
    }
}

impl Components {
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

    pub fn settings(&self, w: &World, item: lince_content::vocab::ItemId) -> Option<Kind> {
        self.todos
            .settings(w, item)
            .map(Kind::Todo)
            .or_else(|| self.kanbans.settings(w, item).map(Kind::Kanban))
            .or_else(|| self.docs.picked(item).map(Kind::Editor))
    }

    pub fn close(&self, w: &mut World, item: lince_content::vocab::ItemId) {
        w.remove_item(item);
        self.todos.forget(w, item);
        self.kanbans.forget(w, item);
        self.compositions.forget(w, item);
        self.docs.forget(item);
    }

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
            Kind::Catwalk => catwalk::castle(),
            Kind::Organ(def) => organ::organ_castle(def, self.organ.clone()),
        }
    }
}
