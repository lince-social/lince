//! The Record components (`lince-records`) in the program, on the component seam (P-69,
//! `store::COMPONENTS`): installed once in Content; a Record's full view placed at the centre of the
//! view when a component asks for it ("open-record": Boards' assertion view and calendar, the Record
//! view's "Edit Record data…"; RV2–RV3 changed); the Extension Editor added from the store (RX2)
//! or for a Record ("edit-extensions", RX1 changed); the Dropdown Sand from the store (RX2, RX69); the Record Castle from the store ("Find or
//! create a Record", RC1), which shows the Record it opens or creates in place; the Protein Castle
//! from the store (PC83), as another item's query editor ("edit-query", PC72 changed) and, for its
//! "Change presentation…", a Protein Area of its query ("present-protein", PC60 changed); their
//! settings saved with their placements. They have no default elements.
//!
//! **A Record is saved by its uid** (`record.uid`) beside its id (`record.id`). An id is the
//! backend's fixed row key of the uid (`adapter::rows::Interner`): the same in every run, but the
//! adapter can turn it back into the uid only once a result of this run named that Record. So a
//! view or an editor declared from the saved scene interns its saved uid first, and its query
//! finds its Record from the first answer.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use lince_content::reactive::RtExt;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_records::columns;
use lince_records::create::{self, CastleDef};
use lince_records::ext::{self, ExtensionsDef, Scope};
use lince_records::protein::{self, ProteinDef};
use lince_records::rules::{self, RulesDef};
use lince_records::view::{self, ViewDef};
use lince_records::window::{self, WindowDef};
use lince_records::{Kind, Records};
use lince_scene::{Content, Pid, SceneOp, Text, Value};

use crate::adapter::rows::Interner;
use crate::adding::NewItem;
use crate::saving::Settings;

/// The saved scene's kinds of the Record components' items (`Content::Native`).
pub const RECORD_VIEW: &str = "records.record-view";
pub const EXTENSIONS: &str = "records.extensions";
pub const DROPDOWN: &str = "records.dropdown";
pub const CASTLE: &str = "records.record-castle";
pub const PROTEIN: &str = "records.protein-castle";
/// The store's "Relation Castle" (RL1–RL9): no native kind of its own — choosing it places an
/// Area of Influence ([`relation_area`]).
pub const RELATION: &str = "records.relation-castle";
/// The relation colour rules' window (RL55–RL69), opened for an Area by its "Configure color
/// rules".
pub const RULES: &str = "records.relation-rules";
/// The Record of a program's window under its read-only header (RV73–RV77), opened by the
/// command "Window properties" for a selected window.
pub const WINDOW: &str = "records.window-record";
/// The Area the Relation Castle places is this large (RL2).
pub const RELATION_SIZE: [f32; 2] = [1_200.0, 1_200.0];

/// The workspace setting that says its default elements were seeded (it has none).
pub const SEEDED: &str = "records.seeded";

/// The settings: the Record a view or an editor shows (its id, and its uid when known), "Delete
/// this Record" offered, the schema an editor chose (its id: the row key of its uid, compared
/// only with ids the adapter makes from uids, so it needs no uid of its own), and what a Record's
/// views keep per Record (RV27, RV82): only its title shown, its accordion open.
const RECORD: &str = "record.id";
pub(crate) const UID: &str = "record.uid";
/// Another Organ's Record (a card of a Kanban reading that Organ): that Organ, saved with the uid,
/// so a later run shows that Organ's Record again (its Organ connection, not a practice Cell).
const ORGAN: &str = "record.organ";
pub(crate) const DELETE: &str = "record.delete";
const SCHEMA: &str = "extensions.schema";
const FIELD: &str = "extensions.field";
const TITLE_ONLY: &str = "record.title-only";
const OPEN: &str = "record.properties-open";
/// A Protein Castle's name, slug and query as typed (PC79).
pub(crate) const PROTEIN_NAME: &str = "protein.name";
pub(crate) const PROTEIN_SLUG: &str = "protein.slug";
pub(crate) const PROTEIN_QUERY: &str = "protein.query";
/// A Record Castle whose form finds and creates Commands (RC2).
const CASTLE_COMMAND: &str = "castle.command";
/// A Protein Area's query, as the Program saves it (`components::protein_def`).
pub(crate) const AREA_PROTEIN: &str = "area.protein";
/// A relation Area's colour rules (RL70), as `lince_records::relation::to_json` writes them.
pub(crate) const AREA_RULES: &str = "area.relation-rules";
/// A Protein Area's extension columns (RX72), as `lince_records::columns::to_json` writes them.
pub(crate) const AREA_COLUMNS: &str = "area.extension-columns";
/// A Protein Area's own settings — its view, its row template, its date order, whether it runs —
/// as `lince_components::protein::to_json` writes them (`components::protein_def_of` reads them).
pub(crate) const AREA_PRESENTATION: &str = "area.presentation";
/// What a Protein Area saved before it had [`AREA_PRESENTATION`]; removed with its Protein.
const AREA_LAYOUT: &str = "area.layout";
const AREA_CARD: &str = "area.card";
/// A window Record view's title and app id as last seen, and the identity its Record is created
/// with while it does not exist (RV77).
pub(crate) const WINDOW_TITLE: &str = "window.title";
pub(crate) const WINDOW_APP: &str = "window.app-id";
pub(crate) const WINDOW_IDENTITY: &str = "window.identity";
/// A Record view in its Fiote arrangement (the Fiote Castle, RV70).
pub(crate) const FIOTE: &str = "record.fiote";
/// The presentation a Record view shows (RV69), as `present::Presented::to_text` writes it.
const PRESENTED: &str = "record.presentation";

/// The installed Record components, in Content's World.
pub struct Installed {
    pub records: Records,
    /// The adapter's uid ↔ id map, shared with the program.
    uids: Arc<Mutex<Interner>>,
    /// The Record and its uid of each item, read when its settings are saved: a castle's Record
    /// changes (RC47, RC66), and its uid is then looked up once.
    saved: RefCell<HashMap<ItemId, (u64, Text)>>,
    /// The owner of a query editor on its way: the castle's placement, added and not yet declared.
    editors: RefCell<HashMap<Pid, ItemId>>,
    /// The query editors open, each with the item whose query it edits (PC72: one per owner).
    editing: RefCell<HashMap<ItemId, ItemId>>,
    /// The owner of a rules window on its way: the window's placement, added and not yet declared.
    rule_windows: RefCell<HashMap<Pid, ItemId>>,
    /// The Stage window of a window Record view on its way, by the view's placement.
    window_adds: RefCell<HashMap<Pid, lince_content::vocab::WindowId>>,
    /// The identity each program window's Record is created with in this run: a view opened
    /// again for the same window finds the same Record (RC54).
    window_identities: RefCell<HashMap<lince_content::vocab::WindowId, Arc<str>>>,
    /// The window headers follow the Stage's windows (made with the first window view).
    window_feed: std::cell::Cell<bool>,
    /// Each program window's app id, as the glue told it (P-91): a header shows it.
    window_apps: RefCell<HashMap<lince_content::vocab::WindowId, Arc<str>>>,
    /// The Protein Areas whose definition is followed for saving.
    followed: RefCell<std::collections::HashSet<ItemId>>,
    /// The Stage workspace each declared item is placed in: Fiote's "This workspace" filter
    /// lists the Records placed where the person is ([`placed_records`]).
    placed: RefCell<HashMap<ItemId, u8>>,
}

pub fn is_kind(kind: &str) -> bool {
    kind == RECORD_VIEW
        || kind == EXTENSIONS
        || kind == DROPDOWN
        || kind == CASTLE
        || kind == PROTEIN
        || kind == RULES
        || kind == WINDOW
}

pub fn is_default(_kind: &str) -> bool {
    false
}

pub fn seed_ops(_workspace: Pid, _corner: Option<Pid>) -> Vec<SceneOp> {
    Vec::new()
}

/// A new Extension Editor from the store starts with no Record (RX2).
pub fn starting_settings(_kind: &str) -> Settings {
    Vec::new()
}

fn int(settings: &[(Text, Value)], key: &str) -> Option<i64> {
    settings
        .iter()
        .find(|(k, _)| &**k == key)
        .and_then(|(_, v)| {
            if let Value::Int(i) = v {
                Some(*i)
            } else {
                None
            }
        })
}

fn text<'a>(settings: &'a [(Text, Value)], key: &str) -> Option<&'a Text> {
    settings
        .iter()
        .find(|(k, _)| &**k == key)
        .and_then(|(_, v)| {
            if let Value::Text(t) = v {
                Some(t)
            } else {
                None
            }
        })
        .filter(|t| !t.is_empty())
}

fn flag(settings: &[(Text, Value)], key: &str) -> bool {
    settings
        .iter()
        .any(|(k, v)| &**k == key && matches!(v, Value::Bool(true)))
}

/// Installs the Record components in Content and hears the events that open them; `uids` is the
/// adapter's map. The field catalogue must name `lince_records::FIELDS` already
/// (`fields::FIELDS` does).
pub fn install(w: &mut World, uids: Arc<Mutex<Interner>>) -> Rc<Installed> {
    let records = Records::install(w);
    let installed = Rc::new(Installed {
        records,
        uids,
        saved: RefCell::default(),
        editors: RefCell::default(),
        editing: RefCell::default(),
        rule_windows: RefCell::default(),
        window_adds: RefCell::default(),
        window_identities: RefCell::default(),
        window_feed: std::cell::Cell::new(false),
        window_apps: RefCell::default(),
        followed: RefCell::default(),
        placed: RefCell::default(),
    });
    w.set_ext(installed.clone());
    w.set_ext(Rc::new(lince_component_hosts::AreaControls(Rc::new(
        |w: &mut World, parent: lince_content::rows::NodeIdx, area: ItemId, arrows: bool| {
            rules::area_controls(w, parent, area, arrows)
        },
    ))));
    let relations = installed.records.relations();
    w.set_ext(Rc::new(lince_component_hosts::RelationRules(Rc::new(
        move |w: &mut World, section: lince_content::rows::NodeIdx, area: ItemId| {
            area_section(w, section, area);
            rules::section(w, section, &relations, area)
        },
    ))));
    w.set_ext(Rc::new(lince_component_hosts::ProteinControls(Rc::new(
        |w: &mut World, section: lince_content::rows::NodeIdx, area: ItemId| {
            area_section(w, section, area)
        },
    ))));
    w.set_ext(Rc::new(lince_component_hosts::ProteinSelector(Rc::new(
        open_selector,
    ))));
    keep_area_today(w);
    let column_store = installed.records.columns();
    w.set_ext(Rc::new(lince_component_hosts::ExtensionColumn(Rc::new(
        move |w: &mut World,
              cell: lince_content::rows::NodeIdx,
              card: ItemId,
              record: u64,
              binding: &str| columns::column(w, cell, card, record, binding, &column_store),
    ))));
    let root = w.rt.root();
    let open = w.rt.event_name(view::OPEN_RECORD);
    let extensions = w.rt.event_name(view::EDIT_EXTENSIONS);
    w.within(root, |w| {
        w.listen(open, |w, msg| {
            if let Some(r) = msg.payload.downcast_ref::<u64>() {
                add(w, RECORD_VIEW, *r, view::SIZE, "Record");
            }
        });
        w.listen(extensions, |w, msg| {
            if let Some(r) = msg.payload.downcast_ref::<u64>() {
                add(w, EXTENSIONS, *r, ext::SIZE, "Extension Editor");
            }
        });
        let edit = w.rt.event_name(protein::EDIT_QUERY);
        w.listen(edit, |w, msg| {
            if let Some(owner) = msg.payload.downcast_ref::<ItemId>() {
                edit_query(w, *owner);
            }
        });
        let ran = w.rt.event_name(protein::QUERY_RUN);
        w.listen(ran, |w, msg| {
            if let Some(run) = msg.payload.downcast_ref::<protein::QueryRun>() {
                save_owner_query(w, run);
            }
        });
        let edit_rules = w.rt.event_name(rules::EDIT_RULES);
        w.listen(edit_rules, |w, msg| {
            if let Some(owner) = msg.payload.downcast_ref::<ItemId>() {
                edit_rules_of(w, *owner);
            }
        });
        let applied = w.rt.event_name(rules::RULES_APPLIED);
        w.listen(applied, |w, msg| {
            if let Some(a) = msg.payload.downcast_ref::<rules::RulesApplied>() {
                save_area_setting(w, a.owner, AREA_RULES, Text::from(&*a.rules));
            }
        });
        let window_record = w.rt.event_name(window::WINDOW_RECORD);
        w.listen(window_record, |w, msg| {
            if let Some(id) = msg.payload.downcast_ref::<lince_content::vocab::WindowId>() {
                open_window_record(w, *id);
            }
        });
        let fiote = w.rt.event_name(view::OPEN_FIOTE);
        w.listen(fiote, |w, msg| {
            if let Some(r) = msg.payload.downcast_ref::<u64>() {
                add_fiote(w, *r);
            }
        });
        let trust = w.rt.event_name(view::TRUST_SUBJECT);
        w.listen(trust, |w, msg| {
            if let Some(s) = msg.payload.downcast_ref::<view::TrustSubject>() {
                trust_subject(w, s);
            }
        });
        let columns_changed = w.rt.event_name(columns::COLUMNS_CHANGED);
        w.listen(columns_changed, |w, msg| {
            if let Some(c) = msg.payload.downcast_ref::<columns::ColumnsChanged>() {
                save_area_setting(w, c.owner, AREA_COLUMNS, Text::from(&*c.columns));
            }
        });
        let command = w.rt.event_name(create::COMMAND_CHOSEN);
        w.listen(command, |w, msg| {
            if let Some(chosen) = msg.payload.downcast_ref::<create::CommandChosen>() {
                command_chosen(w, chosen);
            }
        });
        let made = w.rt.event_name(lince_components::protein::MADE);
        w.listen(made, |w, msg| {
            if let Some(area) = msg.payload.downcast_ref::<ItemId>() {
                follow_area(w, *area, true);
            }
        });
        let removed = w.rt.event_name(lince_components::protein::REMOVED);
        w.listen(removed, |w, msg| {
            if let Some(area) = msg.payload.downcast_ref::<ItemId>() {
                if let Some(i) = w.ext::<Installed>() {
                    i.followed.borrow_mut().remove(area);
                }
                save_area_values(
                    w,
                    *area,
                    [AREA_PROTEIN, AREA_PRESENTATION, AREA_LAYOUT, AREA_CARD]
                        .into_iter()
                        .map(|key| (key, None))
                        .collect(),
                );
            }
        });
        let present = w.rt.event_name(protein::PRESENT);
        w.listen(present, |w, msg| {
            if let Some(p) = msg.payload.downcast_ref::<protein::Present>() {
                present_protein(w, p);
            }
        });
    });
    installed
}

/// What the store's "Relation Castle" places (RL2, RL5, RL7–RL10): a circular Area named "Relation
/// Castle" whose Protein, every Record of the Cell (at most 100) with its links of every kind in
/// both directions, shows as a relation view: the graph layout on, an arrow per link between two
/// members.
pub fn relation_area() -> NewItem {
    let placement =
        crate::adding::new_placement(Content::Area, [0.0, 0.0], RELATION_SIZE, "Relation Castle");
    let mut area = lince_scene::Area::new(placement.pid);
    area.shape = lince_scene::Shape::Ellipse;
    let query = serde_json::json!({
        "source": "record",
        "where": [{ "all": [] }],
        "fields": ["head", "quantity", "kind", "links"],
        "include": { "links": { "kinds": ["*"], "direction": "both", "depth": 1 } },
        "limit": 100
    });
    let settings = vec![
        (
            Text::from(AREA_PROTEIN),
            Value::Text(Text::from(query.to_string().as_str())),
        ),
        (
            Text::from("area.layout"),
            Value::Text(Text::from("relation")),
        ),
    ];
    NewItem {
        placement,
        area: Some(area),
        settings,
    }
}

/// The castles on their way that were opened on a component's selector, by placement, each with its
/// control.
#[derive(Default)]
struct Selectors(RefCell<HashMap<Pid, protein::Accept>>);

/// Where a Protein Castle opened on a component's selector stands from the centre of the element
/// that asked (the old Access Control's `open_selector`: its position plus 80 × 40).
const SELECTOR_OFFSET: [f64; 2] = [80.0, 40.0];

/// The offset of a selector's Protein Castle from where it is placed: [`SELECTOR_OFFSET`] from the
/// element that asked, none from the view's centre.
fn selector_offset(near: Option<ItemId>) -> [f64; 2] {
    if near.is_some() {
        SELECTOR_OFFSET
    } else {
        [0.0, 0.0]
    }
}

/// Opens a Protein Castle named `name` on `query` with the control `label` under it, handing
/// `chosen` the castle's draft compiled as a Record query (the old Access Control's "Edit selector
/// with Protein" and "Use this selector in the policy"). Asked from element `near`, it stands
/// [`SELECTOR_OFFSET`] from that element's centre, as the old; else at the view's centre.
fn open_selector(
    w: &mut World,
    near: Option<ItemId>,
    name: &str,
    query: &serde_json::Value,
    label: &str,
    chosen: Rc<lince_component_hosts::SelectorChosen>,
) {
    let selectors = match w.ext::<Selectors>() {
        Some(s) => s,
        None => {
            let s = Rc::new(Selectors::default());
            w.set_ext(s.clone());
            s
        }
    };
    let placement = crate::adding::new_placement(
        Content::Native {
            kind: Text::from(PROTEIN),
        },
        selector_offset(near),
        protein::SIZE,
        "Protein Castle",
    );
    let settings = vec![
        (Text::from(PROTEIN_NAME), Value::Text(Text::from(name))),
        (
            Text::from(PROTEIN_QUERY),
            Value::Text(Text::from(query.to_string().as_str())),
        ),
    ];
    selectors.0.borrow_mut().insert(
        placement.pid,
        protein::Accept {
            label: Arc::from(label),
            apply: chosen,
        },
    );
    let items = vec![NewItem {
        placement,
        area: None,
        settings,
    }];
    let added = match near {
        Some(near) => crate::store::add_near(w, items, near),
        None => crate::store::add(w, items),
    };
    if !added {
        selectors.0.borrow_mut().clear();
    }
}

/// Opens a Protein Castle as the query editor of item `owner` (PC72 changed), holding the
/// Protein its subscription runs; one editor per owner: a second request changes nothing.
fn edit_query(w: &mut World, owner: ItemId) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    if i.editing.borrow().values().any(|o| *o == owner)
        || i.editors.borrow().values().any(|o| *o == owner)
    {
        return;
    }
    let title = w
        .items
        .get(&owner)
        .map(|it| it.title.clone())
        .filter(|t| !t.trim().is_empty());
    let placement = crate::adding::new_placement(
        Content::Native {
            kind: Text::from(PROTEIN),
        },
        [0.0, 0.0],
        protein::SIZE,
        "Protein Castle",
    );
    let mut settings = Vec::new();
    if let Some(title) = title {
        settings.push((Text::from(PROTEIN_NAME), Value::Text(Text::from(&*title))));
    }
    let viewed = w
        .ext::<crate::boards::Installed>()
        .and_then(|b| b.boards.assertion_query(w, owner))
        .filter(|q| !q.trim().is_empty());
    if let Some(query) = viewed {
        settings.push((Text::from(PROTEIN_QUERY), Value::Text(Text::from(&*query))));
    } else if let Some((_, query, _)) = protein::owner_query(w, owner) {
        settings.push((
            Text::from(PROTEIN_QUERY),
            Value::Text(Text::from(query.to_string().as_str())),
        ));
    } else if let Some(query) = crate::life::source::query_of(w, owner) {
        settings.push((Text::from(PROTEIN_QUERY), Value::Text(Text::from(&*query))));
    }
    i.editors.borrow_mut().insert(placement.pid, owner);
    if !crate::store::add(
        w,
        vec![NewItem {
            placement,
            area: None,
            settings,
        }],
    ) {
        i.editors.borrow_mut().clear();
    }
}

/// The command "Window properties" (the product's "inspect window Record"): the Record of the
/// first selected program window, in a view under its read-only header (RV73); with no program
/// window selected, the Record the first selected item shows, in its full view (the product's
/// command for an item bound to a Record). False when neither is selected.
pub fn window_properties(w: &mut World) -> bool {
    let Some(placing) = w.ext::<crate::store::Placing>() else {
        return false;
    };
    let selected = w
        .peek(placing.workspace.model().selection_windows)
        .unwrap_or_default();
    match selected.first() {
        Some(id) => {
            open_window_record(w, *id);
            true
        }
        None => {
            let items = w
                .peek(placing.workspace.model().selection)
                .unwrap_or_default();
            match items
                .iter()
                .find_map(|item| w.items.get(item).and_then(|it| it.record))
            {
                Some(record) => {
                    add(w, RECORD_VIEW, record, view::SIZE, "Record");
                    true
                }
                None => false,
            }
        }
    }
}

/// A Record identity that is the same in every run for the saved placement `pid` (P-91): `r_`
/// and the id's 128 bits as 26 Crockford digits, the form the backend's creation takes (RC54).
fn identity_of(pid: Pid) -> Arc<str> {
    const DIGITS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let mut text = String::with_capacity(28);
    text.push_str("r_");
    for index in (0..26u32).rev() {
        text.push(char::from(DIGITS[((pid.0 >> (index * 5)) & 31) as usize]));
    }
    Arc::from(text)
}

/// What the glue knows of the program windows shown (P-91): each one's app id, for its Record's
/// header, and its saved placement, which names its Record — the same Record in every run, where
/// a window without one keeps the identity made for it in this run.
pub fn window_profiles(w: &mut World, profiles: Vec<crate::programs::profile::Profile>) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    {
        let mut identities = i.window_identities.borrow_mut();
        identities.retain(|id, _| profiles.iter().any(|p| p.window == *id));
        for p in &profiles {
            if let Some(pid) = p.pid {
                identities.insert(p.window, identity_of(pid));
            }
        }
    }
    let apps: HashMap<lince_content::vocab::WindowId, Arc<str>> = profiles
        .iter()
        .filter_map(|p| p.app_id.clone().map(|app| (p.window, app)))
        .collect();
    for (window, app) in &apps {
        window::Windows::set_app(w, *window, app.clone());
    }
    *i.window_apps.borrow_mut() = apps;
}

/// Places the Record view of program window `id` (RV73–RV77); one per window: a second request
/// changes nothing. Its Record is made by the view, under an identity kept for the window while
/// it stays open.
fn open_window_record(w: &mut World, id: lince_content::vocab::WindowId) {
    let (Some(i), Some(placing)) = (w.ext::<Installed>(), w.ext::<crate::store::Placing>()) else {
        return;
    };
    let listed = placing.workspace.model().windows;
    if !i.window_feed.replace(true) {
        let (root, feed) = (w.rt.root(), i.clone());
        w.within(root, |w| {
            w.effect(move |w| {
                let list = w.get(listed);
                w.untrack(|w| window::Windows::set(w, &list));
                let apps: Vec<(lince_content::vocab::WindowId, Arc<str>)> = feed
                    .window_apps
                    .borrow()
                    .iter()
                    .map(|(id, app)| (*id, app.clone()))
                    .collect();
                w.untrack(|w| {
                    apps.into_iter()
                        .for_each(|(id, app)| window::Windows::set_app(w, id, app))
                });
                feed.window_identities
                    .borrow_mut()
                    .retain(|id, _| list.iter().any(|(shown, _)| shown == id));
            });
        });
    }
    let Some(title) = w
        .peek(listed)
        .unwrap_or_default()
        .into_iter()
        .find(|(shown, _)| *shown == id)
        .map(|(_, title)| title)
    else {
        return;
    };
    let windows = i.records.windows();
    if w.items.keys().any(|item| windows.window(*item) == Some(id))
        || i.window_adds.borrow().values().any(|added| *added == id)
    {
        return;
    }
    let identity = i
        .window_identities
        .borrow_mut()
        .entry(id)
        .or_insert_with(lince_records::create::identity)
        .clone();
    let placement = crate::adding::new_placement(
        Content::Native {
            kind: Text::from(WINDOW),
        },
        [0.0, 0.0],
        view::SIZE,
        "Window Record",
    );
    let settings = vec![
        (Text::from(WINDOW_TITLE), Value::Text(Text::from(&*title))),
        (
            Text::from(WINDOW_IDENTITY),
            Value::Text(Text::from(&*identity)),
        ),
    ];
    i.window_adds.borrow_mut().insert(placement.pid, id);
    if !crate::store::add(
        w,
        vec![NewItem {
            placement,
            area: None,
            settings,
        }],
    ) {
        i.window_adds.borrow_mut().clear();
    }
}

/// Places the Fiote Castle of the Fiote whose Record is `record` (RV70, RV72): its Record view in
/// the Fiote arrangement, unless one of that Fiote is open.
fn add_fiote(w: &mut World, record: u64) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    let views = i.records.views();
    if w.items.keys().any(|item| {
        views
            .def(*item)
            .is_some_and(|d| d.record == record && d.arrangement == view::Arrangement::Fiote)
    }) {
        return;
    }
    let uid = i
        .uids
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .uid(record)
        .cloned();
    let placement = crate::adding::new_placement(
        Content::Native {
            kind: Text::from(RECORD_VIEW),
        },
        [0.0, 0.0],
        view::FIOTE_SIZE,
        "Fiote Castle",
    );
    let mut settings = vec![
        (Text::from(RECORD), Value::Int(record as i64)),
        (Text::from(FIOTE), Value::Bool(true)),
    ];
    if let Some(uid) = uid {
        settings.push((Text::from(UID), Value::Text(uid)));
    }
    crate::store::add(
        w,
        vec![NewItem {
            placement,
            area: None,
            settings,
        }],
    );
}

/// Asks the Trust Castle for a castle on a Person's or an Organ's permitted Transfer experience:
/// they take the Record by its identity ("trust-open").
fn trust_subject(w: &mut World, subject: &view::TrustSubject) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    let Some(uid) = i
        .uids
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .uid(subject.record)
        .cloned()
    else {
        return;
    };
    let opening: Arc<str> = lince_trust::Opening::Subject {
        organ: subject.organ,
        uid: Arc::from(&*uid),
    }
    .to_text()
    .into();
    let (name, root) = (w.rt.event_name(lince_trust::OPEN), w.rt.root());
    w.emit(root, name, Rc::new(opening));
}

/// The Command form found or made the Command `chosen.record` (RC47, RC71): a Command Castle
/// showing it is placed at the centre of the view, and the form's castle goes.
fn command_chosen(w: &mut World, chosen: &create::CommandChosen) {
    let uid = w.ext::<Installed>().and_then(|i| {
        i.uids
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .uid(chosen.record)
            .cloned()
    });
    let mut settings = vec![(
        Text::from(crate::files::key::RECORD),
        Value::Int(chosen.record as i64),
    )];
    if let Some(uid) = uid {
        settings.push((Text::from(crate::files::key::UID), Value::Text(uid)));
    }
    if crate::files::add_command(w, "Command Castle", settings) {
        w.remove(&[chosen.castle]);
    }
}

/// Opens the colour rules' window of Area `owner` (RL56 changed: a window of its own until the
/// edit panel's Areas page exists); one per Area: a second request changes nothing.
fn edit_rules_of(w: &mut World, owner: ItemId) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    let open = w
        .items
        .keys()
        .any(|item| i.records.relations().owner(*item) == Some(owner));
    if open || i.rule_windows.borrow().values().any(|o| *o == owner) {
        return;
    }
    let placement = crate::adding::new_placement(
        Content::Native {
            kind: Text::from(RULES),
        },
        [0.0, 0.0],
        rules::SIZE,
        "Relation Castle",
    );
    i.rule_windows.borrow_mut().insert(placement.pid, owner);
    if !crate::store::add(
        w,
        vec![NewItem {
            placement,
            area: None,
            settings: Vec::new(),
        }],
    ) {
        i.rule_windows.borrow_mut().clear();
    }
}

/// Saves `value` under `key` with the placement of item `owner` (an Area's rules).
fn save_area_setting(w: &mut World, owner: ItemId, key: &'static str, value: Text) {
    let Some(placing) = w.ext::<crate::store::Placing>() else {
        return;
    };
    let Some(adder) = placing.adder.clone() else {
        return;
    };
    let saver = adder.clone();
    adder.pids(
        vec![owner],
        Box::new(move |pids| {
            if let Some(Some(pid)) = pids.first() {
                saver.save(vec![SceneOp::Setting {
                    pid: *pid,
                    key: Text::from(key),
                    value: Some(Value::Text(value)),
                }]);
            }
        }),
    );
}

/// A Protein Area was declared as item `item` with `settings`: its saved colour rules colour
/// its cards and arrows again (RL70), and its saved extension columns show under its cards
/// (RX72).
pub fn area_declared(w: &mut World, item: ItemId, settings: &[(Text, Value)]) {
    match text(settings, AREA_RULES) {
        Some(saved) => restore_rules(w, item, saved),
        None if text(settings, AREA_LAYOUT).is_some_and(|layout| &**layout == "relation") => {
            restore_rules(w, item, &Text::from(""))
        }
        None => {}
    }
    if let Some(saved) = text(settings, AREA_COLUMNS) {
        columns::restore(w, item, saved);
    }
    follow_area(w, item, false);
}

/// The Protein controls of Area `area` under `section` (`lince_component_hosts::ProteinControls`): the
/// Protein Area's own; for an Area the user drew, also what makes it a Protein Area in place and
/// the editor of the filter of the Records it moves.
fn area_section(w: &mut World, section: lince_content::rows::NodeIdx, area: ItemId) {
    if crate::canvas_host::kanban::source_section(w, section, area) {
        return;
    }
    let drawn = w
        .ext::<lince_workspace::areas::Areas>()
        .is_some_and(|a| a.entry(area).is_some());
    lince_components::protein::panel::section(w, section, area, drawn);
    if drawn {
        lince_controls::look::button(w, section, FILTER_EDITOR, move |w| {
            let (name, root) = (w.rt.event_name(protein::EDIT_QUERY), w.rt.root());
            w.emit(root, name, Rc::new(area));
        });
    }
}

/// On an Area the user drew: opens the Protein Castle on the filter of the Records it moves.
pub const FILTER_EDITOR: &str = "Configure the Protein filter of the Records moved";

/// Follows the Protein definition of Area `item` for saving: its query ([`AREA_PROTEIN`]) and its
/// own settings ([`AREA_PRESENTATION`]) are saved with its placement whenever they change, for
/// as long as it is a Protein Area. `fresh`: made one just now, so saved at once.
fn follow_area(w: &mut World, item: ItemId, fresh: bool) {
    use lince_components::protein as area;
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    let Some(def) = area::Areas::def(w, item) else {
        return;
    };
    if !i.followed.borrow_mut().insert(item) {
        return;
    }
    let mut saved = if fresh {
        None
    } else {
        w.peek(def).map(|d| (d.query.clone(), area::to_json(&d)))
    };
    area::Areas::within(w, item, |w| {
        w.effect(move |w| {
            let d = w.get(def);
            let now = (d.query.clone(), area::to_json(&d));
            if saved.as_ref() == Some(&now) {
                return;
            }
            let mut values = Vec::new();
            if saved.as_ref().map(|s| &s.0) != Some(&now.0) {
                values.push((AREA_PROTEIN, Some(Value::Text(Text::from(&*now.0)))));
            }
            if saved.as_ref().map(|s| &s.1) != Some(&now.1) {
                values.push((
                    AREA_PRESENTATION,
                    Some(Value::Text(Text::from(now.1.as_str()))),
                ));
            }
            w.untrack(|w| save_area_values(w, item, values));
            saved = Some(now);
        });
    });
}

/// Saves `values` with the placement of item `owner`, as one user action: a value that is none
/// removes its setting.
fn save_area_values(w: &mut World, owner: ItemId, values: Vec<(&'static str, Option<Value>)>) {
    if values.is_empty() {
        return;
    }
    let Some(placing) = w.ext::<crate::store::Placing>() else {
        return;
    };
    let Some(adder) = placing.adder.clone() else {
        return;
    };
    let saver = adder.clone();
    adder.pids(
        vec![owner],
        Box::new(move |pids| {
            if let Some(Some(pid)) = pids.first() {
                saver.save(
                    values
                        .into_iter()
                        .map(|(key, value)| SceneOp::Setting {
                            pid: *pid,
                            key: Text::from(key),
                            value,
                        })
                        .collect(),
                );
            }
        }),
    );
}

/// Sets the Protein Areas' local date and looks again at the next local midnight: an Area ordered
/// by the nearest date is ordered again then.
fn keep_area_today(w: &mut World) {
    let (today, wait) = crate::boards::local_today();
    lince_components::protein::Areas::set_today(w, today);
    w.after(wait, keep_area_today);
}

/// Declares item `item` when it is an Area the user drew that was made a Protein Area in place
/// (`n` holds both the drawing's mark and a Protein): its own element as drawn (`areas`), and the
/// Protein's binding on the same item, with what it saved. False for any other item: nothing is
/// declared.
pub fn declare_drawn_protein(
    w: &mut World,
    item: ItemId,
    n: &NewItem,
    ws: u8,
    sub: lince_content::bus::SubId,
) -> bool {
    if !crate::areas::is_drawn(&n.settings) {
        return false;
    }
    let title = n.placement.summary.title.to_string();
    let Some(def) = crate::components::protein_def_of(
        &title,
        |key| n.settings.iter().find(|(k, _)| &**k == key).map(|(_, v)| v),
        sub,
        crate::fixtures::CARD,
    ) else {
        return false;
    };
    crate::areas::declare(w, item, n, ws);
    lince_components::protein::Areas::bind(w, item, &def);
    area_declared(w, item, &n.settings);
    true
}

/// The saved colour rules of the Area placed as `area` in `scene`, for an Area the Program
/// declares itself (the workspace's relation Area, at start). A relation view with none saved
/// answers with empty rules, which colour nothing: restoring them starts the run that asks for
/// its links' names, written on its arrows (`AreaTints::names`).
pub fn area_rules(scene: &lince_scene::Scene, area: Pid) -> Option<Text> {
    match scene.settings.get(&(area, Text::from(AREA_RULES))) {
        Some(Value::Text(rules)) if !rules.is_empty() => Some(rules.clone()),
        _ if matches!(scene.settings.get(&(area, Text::from(AREA_LAYOUT))), Some(Value::Text(layout)) if &**layout == "relation") => {
            Some(Text::from(""))
        }
        _ => None,
    }
}

/// Gives the declared Area `item` its saved colour rules.
pub fn restore_rules(w: &mut World, item: ItemId, rules: &Text) {
    if let Some(i) = w.ext::<Installed>() {
        i.records.relations().restore(w, item, rules);
    }
}

/// An editor ran its query on `run.owner`, whose subscription now holds it (PC74 changed): a
/// Protein Area keeps it as its saved query. A component that saves its own query (a Todo, a Kanban)
/// is not an Area.
fn save_owner_query(w: &mut World, run: &protein::QueryRun) {
    if crate::canvas_host::kanban::set_query(w, run.owner, &run.query) {
        return;
    }
    let ran = protein::owner_query(w, run.owner).map(|(sub, _, _)| sub);
    let area_sub = lince_components::protein::Areas::sub(w, run.owner);
    if let Some(areas) = w
        .ext::<lince_workspace::areas::Areas>()
        .filter(|a| a.entry(run.owner).is_some())
        && (area_sub.is_none() || ran != area_sub)
    {
        areas.edit(w, run.owner, |s| s.filter = run.query.clone());
        return;
    }
    if ran.is_some() && ran == area_sub {
        lince_components::protein::Areas::edit(w, run.owner, |d| d.query = run.query.clone());
    }
    let Some(placing) = w.ext::<crate::store::Placing>() else {
        return;
    };
    let Some(adder) = placing.adder.clone() else {
        return;
    };
    if placing.components.settings(w, run.owner).is_some()
        || protein::owner_query(w, run.owner).is_none()
    {
        return;
    }
    let (saver, query) = (adder.clone(), Text::from(&*run.query));
    adder.pids(
        vec![run.owner],
        Box::new(move |pids| {
            if let Some(Some(pid)) = pids.first() {
                saver.save(vec![SceneOp::Setting {
                    pid: *pid,
                    key: Text::from(AREA_PROTEIN),
                    value: Some(Value::Text(query)),
                }]);
            }
        }),
    );
}

/// Places a Protein Area showing a castle's query as cards (PC60 changed): 640 × 640, 600 units
/// to the right of the view's centre, named after the Protein; the castle becomes its editor.
fn present_protein(w: &mut World, p: &protein::Present) {
    let Some(placing) = w.ext::<crate::store::Placing>() else {
        return;
    };
    let Some(adder) = placing.adder.clone() else {
        return;
    };
    let placement =
        crate::adding::new_placement(Content::Area, [600.0, 0.0], [640.0, 640.0], &p.name);
    let area = lince_scene::Area::new(placement.pid);
    let item = NewItem {
        placement,
        area: Some(area),
        settings: vec![(Text::from(AREA_PROTEIN), Value::Text(Text::from(&*p.query)))],
    };
    let (kept, castle) = (item.clone(), p.castle);
    adder.send(crate::adding::Request {
        items: vec![item],
        groups: Vec::new(),
        world: Default::default(),
        view: placing.view,
        poster: w.poster(),
        done: Box::new(move |w: &mut World, ids: &[Option<ItemId>]| {
            let Some(Some(area)) = ids.first() else {
                return;
            };
            crate::store::declare(w, *area, &kept);
            if let Some(i) = w.ext::<Installed>() {
                i.records.proteins().presented(w, castle, *area);
                i.editing.borrow_mut().insert(castle, *area);
            }
        }),
    });
}

/// Adds an item of `kind` for `record` at the centre of the view, as one user action.
fn add(w: &mut World, kind: &str, record: u64, size: [f32; 2], title: &str) {
    let uid = w.ext::<Installed>().and_then(|i| {
        i.uids
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .uid(record)
            .cloned()
    });
    let placement = crate::adding::new_placement(
        Content::Native {
            kind: Text::from(kind),
        },
        [0.0, 0.0],
        size,
        title,
    );
    let mut settings = vec![(Text::from(RECORD), Value::Int(record as i64))];
    if let Some(source) = w.ext::<Installed>().and_then(|i| {
        i.uids
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .source(record)
            .cloned()
    }) {
        match source.strip_prefix("organ/") {
            Some(organ) => settings.push((Text::from(ORGAN), Value::Text(Text::from(organ)))),
            None => settings.push((crate::practice::KEY.into(), Value::Text(source))),
        }
    }
    if let Some(uid) = uid {
        settings.push((Text::from(UID), Value::Text(uid)));
    }
    crate::store::add(
        w,
        vec![NewItem {
            placement,
            area: None,
            settings,
        }],
    );
}

/// The Record a Record component's item shows, if any.
fn record_in(kind: &Kind) -> Option<u64> {
    match kind {
        Kind::RecordView(d) => Some(d.record),
        Kind::Extensions(d) => d.record,
        Kind::Castle(d) => d.record,
        Kind::Window(d) => d.record,
        Kind::Protein(_) | Kind::Rules(_) => None,
    }
}

/// The settings to save of a Record component's item whose Record has uid `uid`; `state` is what the
/// Record's views keep (only its title shown, its accordion open), saved by the items that show
/// the Record in full.
fn settings_of(kind: &Kind, uid: Option<&Text>, state: (bool, bool)) -> Settings {
    let record = record_in(kind);
    let mut s = Vec::new();
    if let Some(r) = record {
        s.push((Text::from(RECORD), Value::Int(r as i64)));
        if let Some(uid) = uid {
            s.push((Text::from(UID), Value::Text(uid.clone())));
        }
        if !matches!(kind, Kind::Extensions(_)) {
            for (key, on) in [(TITLE_ONLY, state.0), (OPEN, state.1)] {
                if on {
                    s.push((Text::from(key), Value::Bool(true)));
                }
            }
        }
    }
    if matches!(kind, Kind::RecordView(d) if d.arrangement == view::Arrangement::Fiote) {
        s.push((Text::from(FIOTE), Value::Bool(true)));
    }
    match kind {
        Kind::Window(d) => {
            s.push((Text::from(WINDOW_TITLE), Value::Text(Text::from(&*d.title))));
            if !d.app_id.is_empty() {
                s.push((Text::from(WINDOW_APP), Value::Text(Text::from(&*d.app_id))));
            }
            if d.record.is_none() {
                s.push((
                    Text::from(WINDOW_IDENTITY),
                    Value::Text(Text::from(&*d.identity)),
                ));
            }
        }
        Kind::RecordView(d) if d.delete || d.presentation.is_some() => {
            if d.delete {
                s.push((Text::from(DELETE), Value::Bool(true)));
            }
            if let Some(p) = &d.presentation {
                s.push((
                    Text::from(PRESENTED),
                    Value::Text(Text::from(p.to_text().as_str())),
                ));
            }
        }
        Kind::Castle(d) if d.mode == create::Mode::Command => {
            s.push((Text::from(CASTLE_COMMAND), Value::Bool(true)))
        }
        Kind::Extensions(ExtensionsDef { schema, scope, .. }) => {
            if let Some(id) = schema {
                s.push((Text::from(SCHEMA), Value::Int(*id as i64)));
            }
            if let Scope::Dropdown { field: Some(field) } = scope {
                s.push((Text::from(FIELD), Value::Text(Text::from(&**field))));
            }
        }
        Kind::Protein(d) => {
            for (key, value) in [
                (PROTEIN_NAME, &d.name),
                (PROTEIN_SLUG, &d.slug),
                (PROTEIN_QUERY, &d.query),
            ] {
                s.push((Text::from(key), Value::Text(Text::from(&**value))));
            }
        }
        _ => {}
    }
    s
}

/// The source of another Organ's Record that saved `settings` name ("organ/…"): its Organ, or a
/// save that named it as a practice Cell.
fn organ_source(settings: &[(Text, Value)]) -> Option<Arc<str>> {
    text(settings, ORGAN)
        .map(|organ| Arc::from(format!("organ/{organ}")))
        .or_else(|| {
            text(settings, crate::practice::KEY)
                .filter(|s| s.starts_with("organ/"))
                .map(|s| Arc::from(&**s))
        })
}

/// The Record of saved `settings`, as this run's id: its uid interned when saved, else its id.
fn record_of(uids: &Mutex<Interner>, settings: &[(Text, Value)]) -> Option<(u64, Option<Text>)> {
    match text(settings, UID) {
        Some(uid) => Some((
            uids.lock().unwrap_or_else(PoisonError::into_inner).id(uid),
            Some(uid.clone()),
        )),
        None => int(settings, RECORD).map(|r| (r as u64, None)),
    }
}

/// The uid of `record`, shown by `item`: the one kept for it, else looked up once and kept.
fn uid_of(i: &Installed, item: ItemId, record: u64) -> Option<Text> {
    if let Some((r, uid)) = i.saved.borrow().get(&item)
        && *r == record
    {
        return Some(uid.clone());
    }
    let uid = i
        .uids
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .uid(record)
        .cloned()?;
    i.saved.borrow_mut().insert(item, (record, uid.clone()));
    Some(uid)
}

/// Declares item `item` of a Record component's kind, the placement `pid` with `settings`: its builder
/// from its kind and settings, its settings watched for saving; false for another kind (or before
/// the components are installed). A Record view without a Record is not declared.
pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    ws: u8,
) -> bool {
    let Some(i) = w.ext::<Installed>() else {
        return false;
    };
    let record = if let Some(source) = w
        .cell_source(item)
        .cloned()
        .or_else(|| organ_source(settings))
    {
        text(settings, UID).map(|uid| {
            (
                i.uids
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .scoped_id(&source, uid),
                Some(uid.clone()),
            )
        })
    } else {
        record_of(&i.uids, settings)
    };
    if organ_source(settings).is_some() {
        crate::canvas_host::kanban::remote_watch(w);
    }
    let kind = match kind {
        RECORD_VIEW => {
            let Some((record, _)) = record else {
                return false;
            };
            let arrangement = if flag(settings, FIOTE) {
                view::Arrangement::Fiote
            } else {
                view::Arrangement::Full
            };
            let presentation = text(settings, PRESENTED)
                .and_then(|t| lince_records::present::Presented::from_text(t));
            Kind::RecordView(ViewDef {
                delete: flag(settings, DELETE),
                arrangement,
                presentation,
                ..ViewDef::new(record, w.own_sub())
            })
        }
        EXTENSIONS | DROPDOWN => {
            let scope = if kind == DROPDOWN {
                Scope::Dropdown {
                    field: text(settings, FIELD).map(|t| Arc::from(&**t)),
                }
            } else {
                Scope::Editor
            };
            Kind::Extensions(ExtensionsDef {
                record: record.as_ref().map(|(r, _)| *r),
                sub: w.own_sub(),
                schema: int(settings, SCHEMA).map(|s| s as u64),
                scope,
            })
        }
        CASTLE => Kind::Castle(CastleDef {
            record: record.as_ref().map(|(r, _)| *r),
            sub: w.own_sub(),
            find: w.own_sub(),
            mode: if flag(settings, CASTLE_COMMAND) {
                create::Mode::Command
            } else {
                create::Mode::Record
            },
        }),
        PROTEIN => {
            let typed = |key: &str| {
                settings
                    .iter()
                    .find(|(k, _)| &**k == key)
                    .and_then(|(_, v)| {
                        if let Value::Text(t) = v {
                            Some(Arc::<str>::from(&**t))
                        } else {
                            None
                        }
                    })
            };
            let mut def = ProteinDef::new(w.own_sub());
            def.name = typed(PROTEIN_NAME).unwrap_or(def.name);
            def.slug = typed(PROTEIN_SLUG).unwrap_or(def.slug);
            def.query = typed(PROTEIN_QUERY).unwrap_or(def.query);
            def.owner = i.editors.borrow_mut().remove(&pid);
            if let Some(accept) = w
                .ext::<Selectors>()
                .and_then(|s| s.0.borrow_mut().remove(&pid))
            {
                i.records.proteins().accept(item, accept);
            }
            if let Some(owner) = def.owner {
                i.editing.borrow_mut().insert(item, owner);
                if crate::life::source::is_clock(w, owner) {
                    def.scope = protein::Scope::Clock;
                }
            }
            i.records.proteins().declared(item, &def);
            Kind::Protein(def)
        }
        RULES => Kind::Rules(RulesDef {
            owner: i.rule_windows.borrow_mut().remove(&pid),
        }),
        WINDOW => {
            let saved = |key: &str| text(settings, key).map(|t| Arc::<str>::from(&**t));
            let window = i.window_adds.borrow_mut().remove(&pid);
            if let Some(adder) = w
                .ext::<crate::store::Placing>()
                .and_then(|p| p.adder.clone())
            {
                adder.capture_source(item, window);
            }
            Kind::Window(WindowDef {
                record: record.as_ref().map(|(r, _)| *r),
                sub: w.own_sub(),
                window,
                title: saved(WINDOW_TITLE).unwrap_or_else(|| Arc::from("")),
                app_id: saved(WINDOW_APP).unwrap_or_else(|| Arc::from("")),
                identity: saved(WINDOW_IDENTITY).unwrap_or_else(lince_records::create::identity),
            })
        }
        _ => return false,
    };
    if let Some(r) = record_in(&kind) {
        w.item_record(item, Some(r));
    }
    let state = (flag(settings, TITLE_ONLY), flag(settings, OPEN));
    if let Some(r) =
        record_in(&kind).filter(|_| !matches!(kind, Kind::Extensions(_)) && (state.0 || state.1))
    {
        i.records.views().restore(w, &[(r, state.0, state.1)]);
    }
    if let Some((r, Some(uid))) = record {
        i.saved.borrow_mut().insert(item, (r, uid));
    }
    let (installed, declared) = (i.clone(), kind.clone());
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |w: &mut World, item| {
            let kind = installed
                .records
                .settings(w, item)
                .unwrap_or_else(|| declared.clone());
            let record = record_in(&kind);
            let uid = record.and_then(|r| uid_of(&installed, item, r));
            let state = record.map_or((false, false), |r| installed.records.views().saved(w, r));
            let mut s = settings_of(&kind, uid.as_ref(), state);
            let organ = record.and_then(|r| {
                installed
                    .uids
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .source(r)
                    .and_then(|s| s.strip_prefix("organ/"))
                    .map(Text::from)
            });
            if let (Some(organ), Some(_)) = (organ, uid) {
                s.push((Text::from(ORGAN), Value::Text(organ)));
            }
            s
        }),
    );
    i.placed.borrow_mut().insert(item, ws);
    w.add_item(item, title, i.records.builder(kind));
    true
}

/// The uids of the Records shown by the items placed in the Stage workspace the canvas shows,
/// sorted and once each: what Fiote's "This workspace" filter sends.
pub fn placed_records(w: &mut World) -> Vec<String> {
    let (Some(placing), Some(i)) = (w.ext::<crate::store::Placing>(), w.ext::<Installed>()) else {
        return Vec::new();
    };
    let ws = placing.canvas.get();
    let items: Vec<ItemId> = i
        .placed
        .borrow()
        .iter()
        .filter(|(_, at)| **at == ws)
        .map(|(item, _)| *item)
        .collect();
    let mut out: Vec<String> = items
        .into_iter()
        .filter_map(|item| {
            let record = record_in(&i.records.settings(w, item)?)?;
            uid_of(&i, item, record).map(|uid| uid.to_string())
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Items removed: what the Record components kept for them goes.
pub fn forget(w: &mut World, items: &[ItemId]) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    for item in items {
        i.records.forget(w, *item);
        i.saved.borrow_mut().remove(item);
        i.followed.borrow_mut().remove(item);
        i.placed.borrow_mut().remove(item);
        i.editing
            .borrow_mut()
            .retain(|castle, owner| castle != item && owner != item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selector_castle_stands_80_by_40_from_the_castle_that_asked() {
        let placement = crate::adding::new_placement(
            Content::Native {
                kind: Text::from(PROTEIN),
            },
            selector_offset(Some(3)),
            protein::SIZE,
            "Protein Castle",
        );
        let at = placement.pos.to_units();
        assert_eq!([at[0], at[1]], [80.0, 40.0]);
        assert_eq!(
            selector_offset(None),
            [0.0, 0.0],
            "asked from nowhere: the view's centre"
        );
    }

    #[test]
    fn another_organs_record_comes_back_by_its_organ_never_as_a_practice_cell() {
        let t = |k: &str, v: &str| (Text::from(k), Value::Text(Text::from(v)));
        assert_eq!(
            organ_source(&[t(ORGAN, "organ-b"), t(UID, "r_A")]).as_deref(),
            Some("organ/organ-b")
        );
        assert_eq!(
            organ_source(&[t(crate::practice::KEY, "organ/organ-b")]).as_deref(),
            Some("organ/organ-b")
        );
        assert_eq!(
            organ_source(&[t(crate::practice::KEY, "g_practice")]),
            None,
            "a practice Cell is not an Organ"
        );
        assert_eq!(organ_source(&[t(UID, "r_A")]), None);
        assert_eq!(
            crate::practice::item_source_of(&[t(crate::practice::KEY, "organ/organ-b")]),
            None,
            "no practice Cell of an Organ"
        );
        assert_eq!(
            crate::practice::item_source_of(&[t(crate::practice::KEY, "g_practice")]).as_deref(),
            Some("g_practice")
        );
    }

    #[test]
    fn a_record_comes_back_by_its_uid() {
        let uids = Mutex::new(Interner::default());
        let id = uids.lock().expect("interner").id("r_A");
        let view = Kind::RecordView(ViewDef {
            delete: true,
            ..ViewDef::new(id, 1)
        });
        let saved = settings_of(&view, Some(&Text::from("r_A")), (true, false));
        assert_eq!(int(&saved, RECORD), Some(id as i64));
        assert_eq!(text(&saved, UID).map(|t| &**t), Some("r_A"));
        assert!(flag(&saved, DELETE));
        assert!(
            flag(&saved, TITLE_ONLY) && !flag(&saved, OPEN),
            "RV82: what the Record's views keep, only when set"
        );
        assert!(!flag(&settings_of(&view, None, (false, false)), TITLE_ONLY));
        let later = Mutex::new(Interner::default());
        assert_eq!(later.lock().expect("interner").uid(id), None);
        assert_eq!(
            record_of(&later, &saved),
            Some((id, Some(Text::from("r_A"))))
        );
        assert_eq!(
            later.lock().expect("interner").uid(id).map(|u| &**u),
            Some("r_A"),
            "the adapter can now answer its query"
        );
        assert_eq!(
            record_of(&later, &[(Text::from(RECORD), Value::Int(7))]),
            Some((7, None))
        );
        assert_eq!(record_of(&later, &[]), None);
    }

    #[test]
    fn an_editor_saves_its_record_and_chosen_schema() {
        let editor = Kind::Extensions(ExtensionsDef::editor(Some(9), 1, Some(42)));
        let saved = settings_of(&editor, Some(&Text::from("r_B")), (true, true));
        assert_eq!(
            (int(&saved, RECORD), int(&saved, SCHEMA)),
            (Some(9), Some(42))
        );
        assert_eq!(text(&saved, UID).map(|t| &**t), Some("r_B"));
        assert!(
            !flag(&saved, TITLE_ONLY) && !flag(&saved, OPEN),
            "an editor shows no Record card"
        );
        let empty = Kind::Extensions(ExtensionsDef::editor(None, 1, None));
        assert!(
            settings_of(&empty, None, (false, false)).is_empty(),
            "a new editor from the store saves nothing (RX2)"
        );
        assert!(
            is_kind(RECORD_VIEW)
                && is_kind(EXTENSIONS)
                && is_kind(DROPDOWN)
                && is_kind(CASTLE)
                && is_kind(PROTEIN)
                && !is_kind("boards.calendar")
        );
        let castle = Kind::Protein(ProteinDef {
            name: "Open tasks".into(),
            slug: "".into(),
            query: r#"{"source":"record","where":[{"all":[{"kind_eq":""}]}]}"#.into(),
            saved: 3,
            owner: Some(9),
            scope: Default::default(),
        });
        let saved = settings_of(&castle, None, (false, false));
        assert_eq!(saved.len(), 3, "never the item it edits for");
        assert_eq!(
            saved[0],
            (
                Text::from(PROTEIN_NAME),
                Value::Text(Text::from("Open tasks"))
            )
        );
        assert_eq!(
            saved[1],
            (Text::from(PROTEIN_SLUG), Value::Text(Text::from("")))
        );
        assert!(
            matches!(&saved[2], (k, Value::Text(q)) if &**k == PROTEIN_QUERY && q.contains("kind_eq"))
        );
        assert!(!is_kind(RELATION));
        let relation = relation_area();
        assert!(
            matches!(relation.placement.content, Content::Area)
                && relation.placement.natural == RELATION_SIZE
        );
        assert!(matches!(
            relation.area.as_ref().map(|a| &a.shape),
            Some(lince_scene::Shape::Ellipse)
        ));
        let def = crate::components::protein_def_of(
            "Relation Castle",
            |key| {
                relation
                    .settings
                    .iter()
                    .find(|(k, _)| &**k == key)
                    .map(|(_, v)| v)
            },
            1,
            crate::fixtures::CARD,
        )
        .expect("a Protein Area");
        assert_eq!(def.view, lince_components::protein::View::Relation);
        assert!(def.arrows && def.query.contains(r#""kinds":["*"]"#));
        let dropdown = Kind::Extensions(ExtensionsDef {
            record: Some(9),
            sub: 1,
            schema: Some(42),
            scope: Scope::Dropdown {
                field: Some("f_aisle".into()),
            },
        });
        let saved = settings_of(&dropdown, None, (false, false));
        assert_eq!(
            (int(&saved, SCHEMA), text(&saved, FIELD).map(|t| &**t)),
            (Some(42), Some("f_aisle"))
        );
        let waiting = Kind::Window(WindowDef {
            record: None,
            sub: 1,
            window: Some(4),
            title: "Inbox".into(),
            app_id: "".into(),
            identity: "r_01JABCDEFGHJKMNPQRSTVWXYZ0".into(),
        });
        let saved = settings_of(&waiting, None, (false, false));
        assert_eq!(
            (
                text(&saved, WINDOW_TITLE).map(|t| &**t),
                text(&saved, WINDOW_IDENTITY).map(|t| &**t),
                text(&saved, WINDOW_APP)
            ),
            (Some("Inbox"), Some("r_01JABCDEFGHJKMNPQRSTVWXYZ0"), None)
        );
        let made = Kind::Window(WindowDef {
            record: Some(9),
            sub: 1,
            window: None,
            title: "Inbox".into(),
            app_id: "mail".into(),
            identity: "r_01JABCDEFGHJKMNPQRSTVWXYZ0".into(),
        });
        let saved = settings_of(&made, Some(&Text::from("r_W")), (false, false));
        assert_eq!(
            (
                int(&saved, RECORD),
                text(&saved, UID).map(|t| &**t),
                text(&saved, WINDOW_APP).map(|t| &**t),
                text(&saved, WINDOW_IDENTITY)
            ),
            (Some(9), Some("r_W"), Some("mail"), None)
        );
        let fiote = Kind::RecordView(ViewDef {
            arrangement: view::Arrangement::Fiote,
            ..ViewDef::new(9, 1)
        });
        assert!(
            flag(&settings_of(&fiote, None, (false, false)), FIOTE)
                && !flag(
                    &settings_of(&Kind::RecordView(ViewDef::new(9, 1)), None, (false, false)),
                    FIOTE
                )
        );
        assert!(is_kind(WINDOW));
        let form = Kind::Castle(CastleDef {
            record: None,
            sub: 1,
            find: 2,
            mode: Default::default(),
        });
        assert!(settings_of(&form, None, (false, false)).is_empty());
        let shown = Kind::Castle(CastleDef {
            record: Some(9),
            sub: 1,
            find: 2,
            mode: Default::default(),
        });
        let saved = settings_of(&shown, Some(&Text::from("r_C")), (false, true));
        assert_eq!(text(&saved, UID).map(|t| &**t), Some("r_C"));
        assert!(
            flag(&saved, OPEN),
            "a castle showing a Record saves its card's state too"
        );
    }
}
