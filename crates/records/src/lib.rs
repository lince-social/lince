//! The Record components built on the content core (`05q`, package E, orders 1–2): the full Record view
//! with its extensions, Record creation, the relation and Protein castles, the description editor,
//! the source view, information, inspection and the influence report. Each component depends on
//! `lince-content` only (`05x`); parts built by other component crates (Boards' assertion editor,
//! threads and date picker, Life's work timer and work logs) are hosted through the keys of
//! `lince-component-hosts` the Program installs with `World::set_ext` ([`host`], `DECISIONS.md` RE-4);
//! the shared controls (`lince-controls`) are composed directly.
//!
//! What each component can do is its parity list (`PARITY.md`); how it does it follows the design: a
//! component is rows, bindings, handlers and requests (`05ah` step 2). It never runs every frame, never
//! knows where it is on the canvas, never keeps its own copy of a Record, never calls the backend
//! and waits, and owns nothing that outlives its scope.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`kit`] | the shared look and controls; keyed children |
//! | [`date`] | civil dates as day counts |
//! | [`queries`] | the queries the Record components subscribe to: the typed contract with the Program |
//! | [`actions`] | the actions they send that are not field writes: the typed contract with the Program |
//! | [`runs`] | the runs they start and what those answer with: the typed contract with the Program |
//! | [`query`] | the Protein a Protein Castle edits: the draft's model, edits and checks (PC6–PC38) |
//! | [`assign`] | a Record's assignees and their picker (RV39–RV43) |
//! | [`host`] | parts of other component crates, installed by the Program |
//! | [`description`] | a Record's body: Raw, Pretty, Side by side (DE) |
//! | [`diagram`] | a Mermaid diagram rendered to a picture, off the Content thread (DE53–DE56) |
//! | [`body`] | what a rendered body holds beyond text: links, embedded Records, pictures, "Transclude…" (DE30–DE71) |
//! | [`view`] | the full Record view (RV) |
//! | [`window`] | the Record of a program's window: its creation and its read-only header (RV73–RV77) |
//! | [`ext`] | Record extensions: the Extension Editor (RX) |
//! | [`schema`] | editing an extension schema: the editor's schema form (RX55–RX65) |
//! | [`pick`] | the picker of Records and concepts (RX66–RX68) |
//! | [`columns`] | extension columns under an Area's cards, "Add extension column…" (RX3, RX4, RX70–RX72) |
//! | [`create`] | Record creation and search: the Record Castle (RC) |
//! | [`protein`] | the Protein Castle: a query's form, its live results, saved Proteins (PC) |
//! | [`relation`] | the relation Castle's colour rules: their model, checks and evaluation (RL35–RL53) |
//! | [`rules`] | the colour rules' editor, the colours they give an Area's cards and arrows, the Area's own buttons (RL11–RL14, RL49–RL69) |
//!
//! The Program installs the components once ([`Records::install`]) and gives each native item the
//! builder of its kind ([`Records::builder`]); it reads what to save with [`Records::settings`]
//! and closes an item with [`Records::close`].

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
pub mod shader_block;
pub mod rules;
pub mod runs;
pub mod schema;
pub mod view;
pub mod window;

use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use std::rc::Rc;

/// Fields the Record components read beyond the Program's Record fields, by name: the Program's
/// catalogue must name them (`05x`: Content never hard-codes an id). The Record query returns them
/// under these names (`protein-authority`'s `record_schema::FIELDS`). The work fields
/// (`estimate_min`, `spent_seconds`, `running_since`, `work_logs`) are read too; Life lists them,
/// since it owns the work timer (agreed through `main`, 27 November): one name, one id.
pub const FIELDS: [&str; 3] = ["assignees", "schema", "schema_values"];

/// What a native item of the Record components is.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// The full Record view of one Record (RV1–RV89).
    RecordView(view::ViewDef),
    /// The Extension Editor (RX1–RX78).
    Extensions(ext::ExtensionsDef),
    /// The Record Castle: "Find or create a Record", then the Record in place (RC1–RC79).
    Castle(create::CastleDef),
    /// The Protein Castle: a query's form and its live results (PC1–PC90).
    Protein(protein::ProteinDef),
    /// The relation colour rules' window: the rules of one Area (RL55–RL69).
    Rules(rules::RulesDef),
    /// The Record of a program's window under its read-only header (RV73–RV77).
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
    /// The Extension Editors' settings, as declared (the chosen schema is read at save time).
    ext_defs: std::cell::RefCell<rustc_hash::FxHashMap<ItemId, ext::ExtensionsDef>>,
}

/// The installed Record components and the view state they keep apart from their rows.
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
    /// Installs the Record components into Content's state. The Program's field catalogue
    /// (`World::schema`) should name [`FIELDS`] before the first component is built.
    pub fn install(w: &mut World) -> Records {
        let views = Rc::new(view::ViewStore::new(w));
        // Rendered bodies everywhere open their links and embed Records through these components.
        let bodies = body::install(w);
        Records { shared: Rc::new(Shared { views, bodies, extensions: Rc::default(), castles: Rc::default(), proteins: Rc::default(), relations: Rc::default(), columns: Rc::default(), windows: Rc::default(), ext_defs: Default::default() }) }
    }

    /// The Record views' state: per Record, what to save ([`view::ViewStore::snapshot`]).
    pub fn views(&self) -> Rc<view::ViewStore> {
        self.shared.views.clone()
    }

    /// The Protein Castles' state: an editor's owner, a presentation's Area
    /// ([`protein::ProteinStore::presented`]).
    pub fn proteins(&self) -> Rc<protein::ProteinStore> {
        self.shared.proteins.clone()
    }

    /// The relation colour rules of every Area: an Area's saved rules given back
    /// ([`rules::RelationStore::restore`]), a window's Area, the hosted editor.
    pub fn relations(&self) -> Rc<rules::RelationStore> {
        self.shared.relations.clone()
    }

    /// The extension columns' state, per card: what [`columns::column`] is built with.
    pub fn columns(&self) -> Rc<columns::ColumnStore> {
        self.shared.columns.clone()
    }

    /// The window views' state: the window a view was opened for ([`window::WindowStore::window`]).
    pub fn windows(&self) -> Rc<window::WindowStore> {
        self.shared.windows.clone()
    }

    /// The builder of an item of `kind`.
    pub fn builder(&self, kind: Kind) -> Builder {
        match kind {
            Kind::Protein(def) => protein::castle(def, self.shared.proteins.clone()),
            Kind::Rules(def) => rules::window(def, self.shared.relations.clone()),
            Kind::Window(def) => window::view(def, self.shared.windows.clone(), self.shared.views.clone()),
            Kind::RecordView(def) => view::view(def, self.shared.views.clone()),
            Kind::Castle(def) => create::castle(def, self.shared.castles.clone(), self.shared.views.clone()),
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

    /// What an item saves with the workspace, as the kind to rebuild it with; `None` for an item
    /// these components did not build.
    pub fn settings(&self, w: &World, item: ItemId) -> Option<Kind> {
        // A castle first: once it shows a Record, its view's settings are kept under the same item.
        // A window's view likewise.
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
        Some(Kind::Extensions(self.shared.extensions.settings(w, item, &def)))
    }

    /// Closes an item: its rows, its placements and the queries it opened go
    /// ([`World::remove_item`]), and so does the state its component kept for it.
    pub fn close(&self, w: &mut World, item: ItemId) {
        w.remove_item(item);
        self.forget(w, item);
    }

    /// An item the Program removed itself: the state these components kept for it goes.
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
