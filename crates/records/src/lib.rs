pub mod actions;
pub mod assign;
pub mod body;
pub mod columns;
pub mod create;
pub mod date;
pub mod description;
pub mod diagram;
pub mod ext;
pub mod host;
pub mod kit;
pub mod pick;
pub mod present;
pub mod protein;
pub mod queries;
pub mod query;
pub mod relation;
pub mod rules;
pub mod runs;
pub mod schema;
pub mod shader_block;
pub mod view;
pub mod window;

use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use std::rc::Rc;

pub const FIELDS: [&str; 3] = ["assignees", "schema", "schema_values"];

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    RecordView(view::ViewDef),
    Extensions(ext::ExtensionsDef),
    Castle(create::CastleDef),
    Protein(protein::ProteinDef),
    Rules(rules::RulesDef),
    Window(window::WindowDef),
}

struct Shared {
    views: Rc<view::ViewStore>,
    extensions: Rc<ext::ExtStore>,
    castles: Rc<create::CastleStore>,
    proteins: Rc<protein::ProteinStore>,
    relations: Rc<rules::RelationStore>,
    bodies: Rc<body::Body>,
    columns: Rc<columns::ColumnStore>,
    windows: Rc<window::WindowStore>,
    ext_defs: std::cell::RefCell<rustc_hash::FxHashMap<ItemId, ext::ExtensionsDef>>,
}

#[derive(Clone)]
pub struct Records {
    shared: Rc<Shared>,
}

impl std::fmt::Debug for Records {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Records").finish_non_exhaustive()
    }
}

impl Records {
    pub fn install(w: &mut World) -> Records {
        let views = Rc::new(view::ViewStore::new(w));
        let bodies = body::install(w);
        let castles = Rc::new(create::CastleStore::default());
        w.set_ext(castles.clone());
        Records {
            shared: Rc::new(Shared {
                views,
                bodies,
                extensions: Rc::default(),
                castles,
                proteins: Rc::default(),
                relations: Rc::default(),
                columns: Rc::default(),
                windows: Rc::default(),
                ext_defs: Default::default(),
            }),
        }
    }

    pub fn views(&self) -> Rc<view::ViewStore> {
        self.shared.views.clone()
    }

    pub fn castle_state(
        &self,
        w: &mut World,
        item: ItemId,
        def: &create::CastleDef,
    ) -> Rc<create::CastleState> {
        self.shared.castles.state(w, item, def)
    }

    pub fn proteins(&self) -> Rc<protein::ProteinStore> {
        self.shared.proteins.clone()
    }

    pub fn relations(&self) -> Rc<rules::RelationStore> {
        self.shared.relations.clone()
    }

    pub fn columns(&self) -> Rc<columns::ColumnStore> {
        self.shared.columns.clone()
    }

    pub fn windows(&self) -> Rc<window::WindowStore> {
        self.shared.windows.clone()
    }

    pub fn builder(&self, kind: Kind) -> Builder {
        match kind {
            Kind::Protein(def) => protein::castle(def, self.shared.proteins.clone()),
            Kind::Rules(def) => rules::window(def, self.shared.relations.clone()),
            Kind::Window(def) => {
                window::view(def, self.shared.windows.clone(), self.shared.views.clone())
            }
            Kind::RecordView(def) => view::view(def, self.shared.views.clone()),
            Kind::Castle(def) => {
                create::castle(def, self.shared.castles.clone(), self.shared.views.clone())
            }
            Kind::Extensions(def) => {
                let shared = self.shared.clone();
                let b = ext::editor(def.clone(), self.shared.extensions.clone());
                Rc::new(move |w: &mut World, item, root| {
                    shared.ext_defs.borrow_mut().insert(item, def.clone());
                    b(w, item, root);
                })
            }
        }
    }

    pub fn settings(&self, w: &World, item: ItemId) -> Option<Kind> {
        if let Some(d) = self.shared.castles.settings(w, item) {
            return Some(Kind::Castle(d));
        }
        if let Some(d) = self.shared.windows.settings(w, item) {
            return Some(Kind::Window(d));
        }
        if let Some(d) = self.shared.views.def(item) {
            return Some(Kind::RecordView(d));
        }
        if let Some(d) = self.shared.proteins.settings(w, item) {
            return Some(Kind::Protein(d));
        }
        if let Some(d) = self.shared.relations.settings(item) {
            return Some(Kind::Rules(d));
        }
        let def = self.shared.ext_defs.borrow().get(&item).cloned()?;
        Some(Kind::Extensions(
            self.shared.extensions.settings(w, item, &def),
        ))
    }

    pub fn close(&self, w: &mut World, item: ItemId) {
        w.remove_item(item);
        self.forget(w, item);
    }

    pub fn forget(&self, w: &mut World, item: ItemId) {
        self.shared.views.forget(w, item);
        self.shared.extensions.forget(w, item);
        self.shared.castles.forget(w, item);
        self.shared.proteins.forget(w, item);
        self.shared.relations.forget(w, item);
        self.shared.windows.forget(w, item);
        self.shared.bodies.forget(w, item);
        self.shared.ext_defs.borrow_mut().remove(&item);
    }
}
