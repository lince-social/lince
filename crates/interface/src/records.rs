pub(crate) mod drawer;
mod selection;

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

pub const RECORD_VIEW: &str = "records.record-view";
pub const EXTENSIONS: &str = "records.extensions";
pub const DROPDOWN: &str = "records.dropdown";
pub const CASTLE: &str = "records.record-castle";
pub const PROTEIN: &str = "records.protein-castle";
pub const RELATION: &str = "records.relation-sand";
pub const RULES: &str = "records.relation-rules";
pub const WINDOW: &str = "records.window-record";
pub const RELATION_SIZE: [f32; 2] = [1_200.0, 1_200.0];

pub const SEEDED: &str = "records.seeded";

const RECORD: &str = "record.id";
pub(crate) const UID: &str = "record.uid";
const ORGAN: &str = "record.organ";
pub(crate) const DELETE: &str = "record.delete";
const SCHEMA: &str = "extensions.schema";
const FIELD: &str = "extensions.field";
const TITLE_ONLY: &str = "record.title-only";
const OPEN: &str = "record.properties-open";
pub(crate) const PROTEIN_NAME: &str = "protein.name";
pub(crate) const PROTEIN_SLUG: &str = "protein.slug";
pub(crate) const PROTEIN_QUERY: &str = "protein.query";
const CASTLE_COMMAND: &str = "castle.command";
pub(crate) const AREA_PROTEIN: &str = "area.protein";
pub(crate) const AREA_RULES: &str = "area.relation-rules";
pub(crate) const AREA_COLUMNS: &str = "area.extension-columns";
pub(crate) const AREA_PRESENTATION: &str = "area.presentation";
const AREA_LAYOUT: &str = "area.layout";
const AREA_CARD: &str = "area.card";
pub(crate) const WINDOW_TITLE: &str = "window.title";
pub(crate) const WINDOW_APP: &str = "window.app-id";
pub(crate) const WINDOW_IDENTITY: &str = "window.identity";
pub(crate) const FIOTE: &str = "record.fiote";
const PRESENTED: &str = "record.presentation";

pub struct Installed {
    pub records: Records,
    uids: Arc<Mutex<Interner>>,
    saved: RefCell<HashMap<ItemId, (u64, Text)>>,
    drawers: RefCell<HashMap<u8, drawer::Drawer>>,
    editors: RefCell<HashMap<Pid, ItemId>>,
    editing: RefCell<HashMap<ItemId, ItemId>>,
    rule_windows: RefCell<HashMap<Pid, ItemId>>,
    window_adds: RefCell<HashMap<Pid, lince_content::vocab::WindowId>>,
    window_identities: RefCell<HashMap<lince_content::vocab::WindowId, Arc<str>>>,
    window_feed: std::cell::Cell<bool>,
    window_apps: RefCell<HashMap<lince_content::vocab::WindowId, Arc<str>>>,
    followed: RefCell<std::collections::HashSet<ItemId>>,
    placed: RefCell<HashMap<ItemId, u8>>,
}

pub fn is_kind(kind: &str) -> bool {
    is_default(kind)
        || kind == RECORD_VIEW
        || kind == EXTENSIONS
        || kind == DROPDOWN
        || kind == CASTLE
        || kind == PROTEIN
        || kind == RULES
        || kind == WINDOW
}

pub fn is_default(kind: &str) -> bool {
    matches!(kind, drawer::PANEL | drawer::HANDLE)
}

pub fn seed_ops(workspace: Pid, _corner: Option<Pid>) -> Vec<SceneOp> {
    drawer::seed(workspace)
}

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

pub fn install(w: &mut World, uids: Arc<Mutex<Interner>>) -> Rc<Installed> {
    let records = Records::install(w);
    let ids = uids.clone();
    use nucleus::RecordKind::*;
    let kinds = [
        Plain,
        Command,
        Rule,
        Signal,
        Transfer,
        Decision,
        Device,
        Organ,
        Person,
        Protein,
        Sand,
        Conversation,
        Thread,
        Message,
        MessageDraft,
        ThreadInvite,
        Program,
        Frequency,
        CallSession,
    ];
    w.set_ext(Rc::new(protein::FilterChoices {
        kinds: kinds.into_iter().map(nucleus::RecordKind::as_str).collect(),
        identity: Rc::new(move |record| {
            ids.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .uid(record)
                .cloned()
        }),
    }));
    let installed = Rc::new(Installed {
        records,
        uids,
        saved: RefCell::default(),
        drawers: RefCell::default(),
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
    selection::install(w);
    w.set_ext(Rc::new(lince_component_hosts::AreaControls(Rc::new(
        |w: &mut World, parent: lince_content::rows::NodeIdx, area: ItemId, arrows: bool| {
            let relation = lince_components::protein::Areas::def(w, area)
                .and_then(|sig| w.peek(sig))
                .filter(|def| def.view == lince_components::protein::View::Relation);
            if let Some(def) = relation {
                relation_controls(w, parent, area, def.orbit);
            } else {
                rules::area_controls(w, parent, area, arrows);
            }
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
        let pick = w.rt.event_name(lince_components::protein::PICK_RECORD);
        w.listen(pick, |w, msg| {
            if let Some(&(area, record)) = msg.payload.downcast_ref::<(ItemId, u64)>() {
                drawer::pick(w, area, record);
            }
        });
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

pub fn relation_area() -> NewItem {
    let name = "Relation Sand";
    let placement = crate::adding::new_placement(Content::Area, [0.0, 0.0], RELATION_SIZE, name);
    let mut area = lince_scene::Area::new(placement.pid);
    area.shape = lince_scene::Shape::Ellipse;
    NewItem {
        placement,
        area: Some(area),
        settings: vec![
            (Text::from(AREA_PROTEIN), Value::Text(Text::from(""))),
            (Text::from(AREA_LAYOUT), Value::Text(Text::from("relation"))),
            crate::areas::orbit_setting(Default::default()),
        ],
    }
}

fn relation_draft() -> Text {
    serde_json::json!({
        "source": "record",
        "where": [{ "all": [] }],
        "fields": ["head", "quantity", "kind", "links"],
        "include": { "links": { "kinds": ["*"], "direction": "both", "depth": 1 } },
        "limit": 100
    })
    .to_string()
    .into()
}

#[derive(Default)]
struct Selectors(RefCell<HashMap<Pid, protein::Accept>>);

const SELECTOR_OFFSET: [f64; 2] = [80.0, 40.0];

fn selector_offset(near: Option<ItemId>) -> [f64; 2] {
    if near.is_some() {
        SELECTOR_OFFSET
    } else {
        [0.0, 0.0]
    }
}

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

fn edit_query(w: &mut World, owner: ItemId) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    let existing = i.editing.borrow().iter().find_map(|(&editor, &target)| {
        (target == owner && w.items.contains_key(&editor)).then_some(editor)
    });
    if let Some(editor) = existing {
        w.activate(lince_wire::Placed::Item(editor));
        return;
    }
    if i.editors.borrow().values().any(|o| *o == owner) {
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
    } else if let Some(def) = lince_components::protein::Areas::def(w, owner)
        .and_then(|sig| w.peek(sig))
        .filter(|def| def.view == lince_components::protein::View::Relation)
    {
        let query = if def.query.trim().is_empty() {
            relation_draft()
        } else {
            Text::from(&*def.query)
        };
        settings.push((Text::from(PROTEIN_QUERY), Value::Text(query)));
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

#[cfg(target_os = "linux")]
fn identity_of(pid: Pid) -> Arc<str> {
    const DIGITS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let mut text = String::with_capacity(28);
    text.push_str("r_");
    for index in (0..26u32).rev() {
        text.push(char::from(DIGITS[((pid.0 >> (index * 5)) & 31) as usize]));
    }
    Arc::from(text)
}

#[cfg(target_os = "linux")]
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

fn edit_rules_of(w: &mut World, owner: ItemId) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    if let Some(&editor) = w
        .items
        .keys()
        .find(|item| i.records.relations().owner(**item) == Some(owner))
    {
        w.activate(lince_wire::Placed::Item(editor));
        return;
    }
    if i.rule_windows.borrow().values().any(|o| *o == owner) {
        return;
    }
    let placement = crate::adding::new_placement(
        Content::Native {
            kind: Text::from(RULES),
        },
        [0.0, 0.0],
        rules::SIZE,
        "Relation appearance",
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
    selection::restore(w, item, settings);
    follow_area(w, item, false);
}

fn relation_controls(
    w: &mut World,
    parent: lince_content::rows::NodeIdx,
    area: ItemId,
    orbit: bool,
) {
    use lince_controls::{
        icon::{self, Icon},
        look, popup,
    };
    let controls = if orbit {
        parent
    } else {
        look::wrap_row(w, parent)
    };
    let protein = icon::light_button(
        w,
        controls,
        Icon::Search,
        rules::CONFIGURE_PROTEIN,
        move |w| edit_query(w, area),
    );
    look::flat_button(w, protein, look::SUBTLE);
    if orbit {
        let physics = popup::side_panel_icon(
            w,
            controls,
            Icon::Attract,
            "Physics",
            lince_workspace::areas::page::ORBIT_PANEL_SIZE,
            Rc::new(move |w, _, parent| {
                if let Some(a) = w.ext::<lince_workspace::areas::Areas>() {
                    lince_workspace::areas::page::graph_controls(w, parent, &a, area);
                }
            }),
        );
        look::tip(
            w,
            physics,
            "Physics · Forces, cooling and page transitions",
            false,
        );
        look::flat_button(w, physics, look::TINT);
    }
    let style = icon::light_button(w, controls, Icon::Palette, rules::AREA_SETTINGS, move |w| {
        edit_rules_of(w, area)
    });
    look::tip(
        w,
        style,
        "Appearance · Titles, colors and link labels",
        false,
    );
    look::flat_button(w, style, look::SUBTLE);
}

fn area_section(w: &mut World, section: lince_content::rows::NodeIdx, area: ItemId) {
    if crate::canvas_host::kanban::source_section(w, section, area) {
        return;
    }
    let drawn = w
        .ext::<lince_workspace::areas::Areas>()
        .is_some_and(|a| a.entry(area).is_some());
    let relation = lince_components::protein::Areas::def(w, area)
        .and_then(|sig| w.peek(sig))
        .is_some_and(|def| def.view == lince_components::protein::View::Relation);

    lince_components::protein::panel::section(w, section, area, drawn && !relation);
    if drawn && !relation {
        lince_controls::look::button(w, section, FILTER_EDITOR, move |w| {
            let (name, root) = (w.rt.event_name(protein::EDIT_QUERY), w.rt.root());
            w.emit(root, name, Rc::new(area));
        });
    }
}

pub const FILTER_EDITOR: &str = "Configure the Protein filter of the Records moved";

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
        let relations = i.records.relations();
        w.effect(move |w| {
            let names = w.with(def, |d| {
                (d.view == area::View::Relation).then_some(d.link_names)
            });
            if let Some(show) = names {
                w.untrack(|w| relations.link_names(w, item, show));
            }
        });
        let selected = w.rt.event_name(area::RECORD_SELECTED);
        w.listen(selected, move |w, msg| {
            if let Some(&record) = msg.payload.downcast_ref::<u64>()
                && w.peek(def)
                    .is_some_and(|d| d.view == area::View::Relation && d.listen_record_selection)
            {
                drawer::travel(w, item, record);
            }
        });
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

fn keep_area_today(w: &mut World) {
    let (today, wait) = crate::boards::local_today();
    lince_components::protein::Areas::set_today(w, today);
    w.after(wait, keep_area_today);
}

pub fn declare_drawn_protein(
    w: &mut World,
    item: ItemId,
    n: &NewItem,
    ws: u8,
    sub: lince_content::bus::SubId,
) -> bool {
    let relation = text(&n.settings, AREA_LAYOUT).is_some_and(|layout| &**layout == "relation");
    if !relation && !crate::areas::is_drawn(&n.settings) {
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
    if relation {
        crate::boards::note_area(w, ws, item, n.placement.pid, &title, &def.query);
        let areas = lince_workspace::areas::Areas::of(w);
        w.set_builder(
            item,
            lince_components::protein::relation_area(def.clone(), areas.edit),
        );
        if !def.link_names
            && let Some(i) = w.ext::<Installed>()
        {
            i.records.relations().link_names(w, item, false);
        }
    }
    lince_components::protein::Areas::bind(w, item, &def);
    area_declared(w, item, &n.settings);
    true
}

pub fn restore_rules(w: &mut World, item: ItemId, rules: &Text) {
    if let Some(i) = w.ext::<Installed>() {
        i.records.relations().restore(w, item, rules);
    }
}

fn save_owner_query(w: &mut World, run: &protein::QueryRun) {
    if crate::canvas_host::kanban::set_query(w, run.owner, &run.query) {
        return;
    }
    use lince_components::protein::{Areas, View};
    let relation = Areas::def(w, run.owner)
        .and_then(|def| w.peek(def))
        .is_some_and(|d| d.view == View::Relation);
    let ran = protein::owner_query(w, run.owner).map(|(sub, _, _)| sub);
    if relation || (ran.is_some() && ran == Areas::sub(w, run.owner)) {
        Areas::edit(w, run.owner, |d| d.query = run.query.clone());
        if let Some(i) = w.ext::<Installed>() {
            i.records.relations().refresh(w, run.owner, &run.query);
        }
        return;
    }
    if let Some(areas) = w
        .ext::<lince_workspace::areas::Areas>()
        .filter(|a| a.entry(run.owner).is_some())
    {
        areas.edit(w, run.owner, |s| s.filter = run.query.clone());
        return;
    }
    let Some(placing) = w.ext::<crate::store::Placing>() else {
        return;
    };
    let Some(adder) = placing.adder.clone() else {
        return;
    };
    if placing.components.settings(w, run.owner).is_some() || ran.is_none() {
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
        poster: w.poster(),
        done: Box::new(move |w: &mut World, actual, ids: &[Option<ItemId>]| {
            let Some(Some(area)) = ids.first() else {
                return;
            };
            crate::store::declare_in(w, *area, &kept, actual);
            if let Some(i) = w.ext::<Installed>() {
                i.records.proteins().presented(w, castle, *area);
                i.editing.borrow_mut().insert(castle, *area);
            }
        }),
    });
}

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

fn record_in(kind: &Kind) -> Option<u64> {
    match kind {
        Kind::RecordView(d) => Some(d.record),
        Kind::Extensions(d) => d.record,
        Kind::Castle(d) => d.record,
        Kind::Window(d) => d.record,
        Kind::Protein(_) | Kind::Rules(_) => None,
    }
}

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

fn organ_source(settings: &[(Text, Value)]) -> Option<Arc<str>> {
    text(settings, ORGAN)
        .map(|organ| Arc::from(format!("organ/{organ}")))
        .or_else(|| {
            text(settings, crate::practice::KEY)
                .filter(|s| s.starts_with("organ/"))
                .map(|s| Arc::from(&**s))
        })
}

fn record_of(uids: &Mutex<Interner>, settings: &[(Text, Value)]) -> Option<(u64, Option<Text>)> {
    match text(settings, UID) {
        Some(uid) => Some((
            uids.lock().unwrap_or_else(PoisonError::into_inner).id(uid),
            Some(uid.clone()),
        )),
        None => int(settings, RECORD).map(|r| (r as u64, None)),
    }
}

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
    if is_default(kind) {
        drawer::declare(w, &i, ws, item, kind, title);
        return true;
    }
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

pub fn placed_records(w: &mut World) -> Vec<String> {
    let Some(i) = w.ext::<Installed>() else {
        return Vec::new();
    };
    let ws = w.location.workspace;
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

pub fn forget(w: &mut World, items: &[ItemId]) {
    selection::forget(w, items);
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    for item in items {
        i.editors.borrow_mut().retain(|_, owner| owner != item);
        i.drawers
            .borrow_mut()
            .retain(|_, drawer| drawer.forget(*item));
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
    fn a_fresh_relation_sand_requests_link_names_on_its_first_protein_run() {
        use lince_content::bus::{FieldCatalogue, Request};
        use lince_content::harness::{StageDouble, headless_content};
        use lince_content::vocab::Lod;
        use lince_records::runs::RecordsRun;

        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut d = StageDouble::new(c, block, [1600., 900.]);
        let fields = crate::fields::FIELDS
            .iter()
            .map(|(id, name)| (*name, *id))
            .collect::<Vec<_>>();
        d.w().schema = FieldCatalogue::new(&fields);
        let _records = install(d.w(), Arc::new(Mutex::new(Interner::default())));
        let _components = lince_components::Components::install(d.w());
        let sub = d.w().own_sub();
        assert!(declare_drawn_protein(d.w(), 1, &relation_area(), 0, sub));
        d.place(1, [0., 0.], [1000., 800.], Lod::Live);
        d.pump();
        assert!(protein::owner_query(&d.c.w, 1).is_none());
        let run = protein::QueryRun {
            owner: 1,
            query: Arc::from(&*relation_draft()),
        };
        save_owner_query(d.w(), &run);
        d.pump();
        let labels = d.c.w.store.out.iter().filter_map(|request| {
            let Request::Run { spec, .. } = request else {
                return None;
            };
            let RecordsRun::Relation { query } = RecordsRun::parse(spec)? else {
                return None;
            };
            Some(serde_json::from_str::<serde_json::Value>(&query).unwrap())
        });
        let source: serde_json::Value = serde_json::from_str(&run.query).unwrap();
        assert_eq!(
            labels.collect::<Vec<_>>(),
            [rules::colour_query(&source, &[]).unwrap()]
        );
    }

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
            "Relation Sand",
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
        assert!(def.orbit && def.arrows && def.query.is_empty());
        assert!(relation_draft().contains(r#""kinds":["*"]"#));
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
