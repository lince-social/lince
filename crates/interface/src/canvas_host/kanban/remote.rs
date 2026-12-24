//! Remote task identity is (Cell, Organ, signed publication, Record UID). Only
//! the authenticated peer publishes these rows and acknowledges property edits.
use super::*;
use lince_content::{
    place::SpawnMode,
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    style::{LayoutStyle, Sizing},
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use lince_sync::{self as ui, Panel, Request, workspace::Command};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

pub(super) fn organ(config: &Json) -> Result<Option<&str>, String> {
    match &config["source"] {
        Json::Null => Ok(None),
        Json::String(s) if s == "Local" => Ok(None),
        Json::Object(map) if map.len() == 1 => map
            .get("Organ")
            .and_then(Json::as_str)
            .filter(|s| s.len() <= 128)
            .map(Some)
            .ok_or_else(|| "Choose the Organ Record for this Protein.".into()),
        _ => Err("Unknown Kanban Protein source.".into()),
    }
}

fn text_setting<'a>(n: &'a NewItem, key: &str) -> Option<&'a str> {
    n.settings.iter().find_map(|(k, v)| match v {
        Value::Text(s) if k.as_ref() == key => Some(s.as_ref()),
        _ => None,
    })
}
fn blueprint_source(raw: &str) -> Option<String> {
    let b: Blueprint = serde_json::from_str(raw).ok()?;
    let source = b.areas.iter().find(|a| a.id == b.board.source)?;
    let cfg = region::config(source).ok()?;
    organ(&cfg["protein"]).ok()?.map(str::to_owned)
}
pub(super) fn board_source(n: &NewItem) -> Option<String> {
    text_setting(n, REMOTE)
        .map(str::to_owned)
        .or_else(|| text_setting(n, STATE).and_then(blueprint_source))
}
pub(in crate::canvas_host) fn remote_query(fields: &BTreeMap<String, Json>) -> bool {
    fields
        .get("state")
        .and_then(Json::as_str)
        .and_then(blueprint_source)
        .is_some()
}
/// Only the Organ contact itself belongs to the local Cell. UIDs in the
/// Organ's Protein filters name Records on that Organ.
pub(super) fn references(
    cfg: &Json,
    remote: bool,
    ids: &mut BTreeSet<String>,
) -> Result<(), String> {
    let mut local = cfg.clone();
    let Some(map) = local.as_object_mut() else {
        return Err("Expected a Kanban Area configuration".into());
    };
    for name in ["protein", "filter", "change_filter"] {
        if let Some(host) = organ(&cfg[name])? {
            if nucleus::valid_uid(host, "r") {
                ids.insert(host.to_owned());
            }
            map.remove(name);
        }
    }
    for key in ["area.filter", "kanban.query"] {
        if !remote
            && let Some(raw) = map.get(key).and_then(Json::as_str)
            && let Ok(q) = serde_json::from_str::<Json>(raw)
        {
            factories::references(&q, ids);
        }
    }
    factories::references(&local, ids);
    Ok(())
}

/// A selector owned by another Organ can never act on local Stage Record IDs.
pub(crate) fn boundary(n: &NewItem) -> (bool, bool) {
    if text_setting(n, REMOTE).is_some() {
        return (true, true);
    }
    let cfg = text_setting(n, SOURCE)
        .and_then(|raw| serde_json::from_str::<Region>(raw).ok())
        .and_then(|r| region::config(&r).ok());
    cfg.map_or((false, false), |cfg| {
        (
            organ(&cfg["filter"]).ok().flatten().is_some(),
            organ(&cfg["change_filter"]).ok().flatten().is_some(),
        )
    })
}

#[derive(Clone, Default, PartialEq)]
struct Publication {
    session: String,
    lease: String,
    rows: Vec<Json>,
    ids: Vec<u64>,
}
impl Publication {
    /// The publication in `data`, its rows kept in the store as Records of their own (`ids`).
    fn from(w: &mut World, board: ItemId, host: &str, data: &Json) -> Option<Arc<Self>> {
        let (lease, rows) = (
            data["lease"].as_str()?.to_owned(),
            data["rows"].as_array()?.clone(),
        );
        let ids = super::remote_cards::publish(w, board, host, &lease, &rows);
        Some(Arc::new(Self {
            session: data["session"].as_str()?.to_owned(),
            lease,
            rows,
            ids,
        }))
    }
}
#[derive(Clone, PartialEq)]
enum Selector {
    Properties(bool, Arc<Vec<nucleus::property_rule::PropertyRule>>),
    Unavailable,
    Matches(String, Arc<BTreeSet<String>>),
}
#[derive(Clone, PartialEq)]
struct Column {
    id: String,
    selector: Selector,
}
struct State {
    scope: lince_content::reactive::ScopeId,
    owners: std::cell::Cell<usize>,
    rows: Signal<Option<Arc<Publication>>>,
    columns: [Signal<Option<Column>>; 8],
    enabled: Signal<bool>,
    refresh: Signal<Option<u64>>,
    config: Signal<Json>,
}
type Key = (Option<Arc<str>>, Pid, String);
#[derive(Default)]
struct Boards(RefCell<BTreeMap<Key, Weak<State>>>);
fn shared(w: &mut World, item: ItemId, pid: Pid, host: &str) -> Rc<State> {
    let all = w.ext::<Boards>().unwrap_or_else(|| {
        let a = Rc::new(Boards::default());
        w.set_ext(a.clone());
        a
    });
    let key = (w.cell_source(item).cloned(), pid, host.to_owned());
    let existing = all.0.borrow().get(&key).and_then(Weak::upgrade);
    let state = existing.unwrap_or_else(|| {
        let root = w.rt.root();
        let scope = w.new_scope_in(root);
        let state = w.within(scope, |w| {
            Rc::new(State {
                scope,
                owners: Default::default(),
                rows: w.signal(None),
                columns: std::array::from_fn(|_| w.signal(None)),
                enabled: w.signal(false),
                refresh: w.signal(Some(0)),
                config: w.signal(Json::Null),
            })
        });
        all.0.borrow_mut().retain(|_, weak| weak.strong_count() > 0);
        all.0
            .borrow_mut()
            .insert(key.clone(), Rc::downgrade(&state));
        state
    });
    state.owners.set(state.owners.get() + 1);
    let held = state.clone();
    let kept = w.kept_scope(item);
    w.within(kept, |w| {
        w.on_cleanup(move |w| {
            let left = held.owners.get().saturating_sub(1);
            held.owners.set(left);
            if left == 0 {
                all.0.borrow_mut().remove(&key);
                w.dispose(held.scope);
            }
        })
    });
    state
}
fn columns(w: &mut World, state: &State) -> BTreeMap<usize, Column> {
    state
        .columns
        .iter()
        .enumerate()
        .filter_map(|(slot, &signal)| Some((slot, w.get(signal)?)))
        .collect()
}
fn slot_for(
    columns: &BTreeMap<usize, Column>,
    cfg: &Json,
    session: &str,
    uid: &str,
    row: &Json,
) -> Option<usize> {
    if cfg["placement"] == "Source" {
        return Some(0);
    }
    let targets = cfg["spawn_targets"]
        .as_array()
        .filter(|ids| !ids.is_empty());
    let mut chosen: Option<(usize, &str)> = None;
    for (&slot, col) in columns {
        if targets.is_some_and(|ids| !ids.iter().any(|id| id.as_str() == Some(&*col.id))) {
            continue;
        }
        let matches = match &col.selector {
            Selector::Properties(all, rules) => {
                !rules.is_empty()
                    && if *all {
                        rules.iter().all(|r| r.matches(row))
                    } else {
                        rules.iter().any(|r| r.matches(row))
                    }
            }
            Selector::Matches(origin, ids) if origin == session => ids.contains(uid),
            Selector::Matches(..) | Selector::Unavailable => return None,
        };
        if matches && chosen.is_none_or(|(_, id)| col.id.as_str() < id) {
            chosen = Some((slot, col.id.as_str()));
        }
    }
    Some(chosen.map_or(0, |(slot, _)| slot))
}

fn cards(
    w: &mut World,
    root: NodeIdx,
    panel: &Rc<Panel>,
    state: &Rc<State>,
    host: &str,
    slot: Option<usize>,
) {
    let selection = w.signal(None::<(String, String)>);
    let shown = state.clone();
    w.effect(move |w| {
        let Some(feed) = w.get(shown.rows) else {
            return;
        };
        let columns = columns(w, &shown);
        let cfg = w.get(shown.config);
        for row in &feed.rows {
            let Some(uid) = row["uid"].as_str() else {
                continue;
            };
            if slot.is_some_and(|s| Some(s) != slot_for(&columns, &cfg, &feed.session, uid, row)) {
                continue;
            }
            let label = row["head"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(uid);
            let choice = (feed.lease.clone(), uid.to_owned());
            ui::button(w, root, &format!("Open {label}"), move |w| {
                w.set(selection, Some(choice.clone()))
            });
        }
    });
    let shown = state.clone();
    let selected = w.memo(move |w| {
        let (lease, uid) = w.get(selection)?;
        let feed = w.get(shown.rows)?;
        if lease != feed.lease {
            return None;
        }
        let columns = columns(w, &shown);
        let cfg = w.get(shown.config);
        let row = feed
            .rows
            .iter()
            .find(|r| r["uid"].as_str() == Some(uid.as_str()))?;
        if slot.is_some_and(|s| Some(s) != slot_for(&columns, &cfg, &feed.session, &uid, row)) {
            return None;
        }
        Some((lease, row.clone(), cfg["bindings"].clone()))
    });
    let panel = panel.clone();
    let host = host.to_owned();
    w.effect(move |w| {
        if let Some((lease, row, bindings)) = w.read(selected) {
            ui::remote::record(w, root, &panel, &host, &lease, &row, &bindings);
            ui::button(w, root, "Close remote Record", move |w| {
                w.set(selection, None)
            });
        }
    });
}

fn projected_query(raw: &str, cfg: &Json) -> Result<Json, String> {
    let value: Json = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    let draft = lince_presentation_models::queries::ProteinDraft {
        query: value.into(),
        ..Default::default()
    };
    let mut query = draft.compile()?;
    if query.source != protein::Source::Record || query.aggregate.is_some() {
        return Err("A Kanban needs individual Record rows".into());
    }
    if let Some(bindings) = cfg["bindings"].as_array() {
        let mut fields = BTreeSet::from(["uid".to_owned(), "kind".to_owned(), "organ".to_owned()]);
        for b in bindings {
            let Some(property) = b["property"].as_str() else {
                continue;
            };
            if nucleus::record_extension::column_binding(property).is_some() {
                continue;
            }
            if property == "work_timer" {
                fields.extend(["work_logs", "spent_seconds", "running_since"].map(str::to_owned));
                continue;
            }
            fields.insert(property.to_owned());
            if b["editable"] == true
                && matches!(
                    property,
                    "work_logs" | "start_date" | "due_date" | "estimate_min"
                )
            {
                fields.insert("extension".to_owned());
                query.include.extension = Some(protein::ExtensionInclude {
                    namespace: "work".into(),
                });
            }
        }
        if cfg["fiote"] == true || fields.contains("threads") {
            fields.insert("threads".to_owned());
            query.include.threads = Some(protein::ThreadsInclude::default());
        }
        if cfg["closest_end_date"] == true {
            fields.insert("due_date".to_owned());
        }
        if cfg["calendar_dates"] == true {
            fields.extend(["head", "start_date", "due_date"].map(str::to_owned));
        }
        if cfg["shader_effects"] == true {
            query.include.shader_effect = true;
            fields.extend(["quantity", "shader_effect"].map(str::to_owned));
        }
        if cfg["relations"] == true {
            fields.insert("links".into());
            query.include.links.get_or_insert(protein::LinksInclude {
                kinds: vec!["*".into()],
                direction: protein::LinkDirection::Both,
                depth: 1,
            });
        }
        query.fields = Some(fields.into_iter().collect());
    }
    serde_json::to_value(query).map_err(|e| e.to_string())
}

/// The source Areas of boards that read another Organ, by item: their board and that Organ (the
/// edit panel's Protein section of a source Area finds its board here).
#[derive(Default)]
struct Sources(RefCell<BTreeMap<ItemId, (Pid, String)>>);

/// The board and Organ of source Area `area`, when its board reads another Organ.
pub(super) fn source_of(w: &World, area: ItemId) -> Option<(Pid, String)> {
    w.ext::<Sources>()?.0.borrow().get(&area).cloned()
}

/// The old Protein login (`protein_area/login.rs` at `51684cbe`, in the Area panel): in its own
/// box (the panel colour, a 1 px accent border, padded 12, rows 8 apart, at most 400 wide) the
/// state as a 20 px heading, "Organ: …", the connection's status, Username and Password with
/// "Log in" and its note while the Organ asks for a login, and "Connect again". One login unlocks
/// every board and Area reading that Organ: their feeds follow again.
pub(super) fn login_form(w: &mut World, parent: NodeIdx, board: Pid, host: &str, name: &str) {
    let Some(state) = w.ext::<Boards>().and_then(|all| {
        all.0
            .borrow()
            .iter()
            .find(|((_, pid, h), _)| *pid == board && h == host)
            .and_then(|(_, s)| s.upgrade())
    }) else {
        return;
    };
    let item = w.rows.item[parent as usize];
    let panel = Panel::new(w, item, ui::Page::Workspace);
    let frame = w.node(
        parent,
        lince_content::rows::NodeKind::Box,
        LayoutStyle {
            max: [400., f32::INFINITY],
            ..LayoutStyle::column().w(Sizing::Fill(1.)).pad(12.).gap(8.)
        },
        lince_content::style::Visual {
            fill: look::SURFACE,
            border: 1.,
            border_colour: look::ACCENT,
            ..lince_content::style::Visual::NONE
        },
    );
    let locked = w.signal(None::<bool>);
    let rows = state.rows;
    w.bound_label(
        frame,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(look::TITLE, look::INK),
        move |w| {
            Arc::from(match (w.get(locked), w.get(rows).is_some()) {
                (_, true) => "Connected to Organ",
                (Some(true), _) => "Protein locked · log in",
                (Some(false), _) => "Loading remote Records…",
                (None, _) => "Connecting to Organ",
            })
        },
    );
    look::label(w, frame, look::BODY, look::INK, &format!("Organ: {name}"));
    let status = panel.status;
    w.bound_label(
        frame,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(look::BODY, look::INK),
        move |w| w.get(status),
    );
    let refresh = state.refresh;
    let connect = {
        let p = panel.clone();
        let host = host.to_owned();
        move |w: &mut World| {
            if p.pending.get().is_some() {
                return;
            }
            let next = w.peek(refresh).flatten().unwrap_or(0).wrapping_add(1);
            w.set(refresh, None);
            p.call(
                w,
                ui::Request::Workspace(Command::Connect {
                    host: host.clone(),
                    catalogue: false,
                }),
                move |w, response| {
                    let login = response["login_required"] == true;
                    w.set(locked, Some(login));
                    if !login {
                        w.set(refresh, Some(next));
                    }
                },
            );
        }
    };
    let fields = w.node(
        frame,
        lince_content::rows::NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.)).gap(6.),
        lince_content::style::Visual::NONE,
    );
    let holder = fields;
    let organ = host.to_owned();
    w.effect(move |w| {
        if w.get(locked) != Some(true) {
            return;
        }
        let (panel, host) = (panel.clone(), organ.clone());
        w.untrack(|w| {
            let user = ui::field(w, holder, "Username", "", 256);
            let password = ui::secret(w, holder, "Password");
            let p = panel.clone();
            login_button(w, holder, "Log in", move |w| {
                if p.pending.get().is_some() {
                    return;
                }
                let credential = ui::value(w, password);
                w.set_field_text(password, "");
                let next = w.peek(refresh).flatten().unwrap_or(0).wrapping_add(1);
                p.call(
                    w,
                    ui::Request::Workspace(Command::Login {
                        host: host.clone(),
                        username: ui::value(w, user),
                        password: credential,
                        catalogue: false,
                    }),
                    move |w, _| {
                        w.set(locked, Some(false));
                        w.set(refresh, Some(next));
                    },
                );
            });
            look::paragraph(
                w,
                holder,
                look::BODY,
                look::INK,
                "One login unlocks all Areas using this Organ. Passwords are not saved.",
            );
        });
    });
    let again = connect.clone();
    login_button(w, frame, "Connect again", move |w| again(w));
    connect(w);
}

/// The old login form's button: the panel colour, a 1 px accent border, padded 8, a 16 px label.
fn login_button(w: &mut World, parent: NodeIdx, label: &str, f: impl Fn(&mut World) + 'static) {
    let b = w.node(
        parent,
        lince_content::rows::NodeKind::Box,
        LayoutStyle::row().pad(8.),
        lince_content::style::Visual {
            fill: look::SURFACE,
            border: 1.,
            border_colour: look::ACCENT,
            ..lince_content::style::Visual::NONE
        },
    );
    look::label(w, b, look::LEAD, look::INK, label);
    look::make_button(w, b, Some(label.into()), f);
}

pub(super) fn declare(w: &mut World, item: ItemId, n: &NewItem, host: String) -> bool {
    let state = shared(w, item, n.placement.pid, &host);
    let scope = w.kept_scope(item);
    let raw = text_setting(n, QUERY)
        .map(Arc::from)
        .unwrap_or_else(crate::component_settings::kanban_query);
    let fallback = text_setting(n, STATE)
        .and_then(|raw| serde_json::from_str::<Blueprint>(raw).ok())
        .and_then(|b| b.areas.into_iter().find(|r| r.id == b.board.source))
        .and_then(|r| region::config(&r).ok());
    let materialized = n
        .settings
        .iter()
        .any(|(k, v)| k.as_ref() == MATERIALIZED && *v == Value::Bool(true));
    let (q, panel) = w.within(scope, |w| {
        let q = w.signal(raw);
        let panel = Panel::new(w, item, ui::Page::Workspace);
        let enabled = fallback
            .as_ref()
            .is_some_and(|c| c["protein"]["enabled"] != false);
        if !materialized {
            w.set(state.enabled, enabled);
        }
        w.set(
            state.config,
            fallback.map(|c| c["protein"].clone()).unwrap_or_default(),
        );
        let s = state.clone();
        let p = panel.clone();
        let origin = host.clone();
        w.effect(move |w| {
            let version = w.get(s.refresh);
            let enabled = w.get(s.enabled);
            let query = w.get(q);
            w.set(s.rows, None);
            if version.is_none() || !enabled || origin.is_empty() {
                return;
            }
            let settings = w.get(s.config);
            let query = match projected_query(&query, &settings) {
                Ok(query) => query,
                Err(e) => {
                    w.set(p.status, e.into());
                    return;
                }
            };
            let rows = s.rows;
            let from = origin.clone();
            p.follow(
                w,
                Request::Workspace(Command::BoardFeed {
                    host: origin.clone(),
                    query,
                }),
                move |w, data| {
                    let feed = Publication::from(w, item, &from, data);
                    w.set(rows, feed)
                },
            );
        });
        let rows = state.rows;
        w.on_cleanup(move |w| w.set(rows, None));
        (q, panel)
    });
    crate::saving::watch(
        w,
        item,
        n.placement.pid,
        &n.settings,
        Rc::new(move |w, _| vec![(QUERY.into(), Value::Text(w.peek(q).unwrap_or_default()))]),
    );
    if n.settings
        .iter()
        .any(|(k, v)| k.as_ref() == HEADER_ITEMS && *v == Value::Bool(true))
    {
        let live = super::live::shared(w, n.placement.pid);
        w.add_item(
            item,
            &n.placement.summary.title,
            super::headers::builder(live, true),
        );
        return true;
    }
    w.add_item(
        item,
        &n.placement.summary.title,
        Rc::new(move |w, _, root| {
            ui::title(w, root, "Kanban");
            ui::remote::connection(w, root, &panel, &host, state.refresh);
            let current = w.peek(q).unwrap_or_default();
            let input = look::input(
                w,
                root,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                "Board Protein",
                &current,
                65536,
            );
            let p = panel.clone();
            let state_config = state.config;
            ui::button(w, root, "Apply board Protein", move |w| {
                let raw = ui::value(w, input);
                if raw.len() <= 65536
                    && projected_query(&raw, &w.peek(state_config).unwrap_or_default()).is_ok()
                {
                    w.set(q, raw.into());
                } else {
                    w.set(p.status, "Enter a valid board Protein".into());
                }
            });
            if !materialized {
                cards(w, root, &panel, &state, &host, None);
            }
        }),
    );
    true
}

/// The cards of one Area of a board reading another Organ: that Organ's published Records the
/// Area holds, as the same Record cards a local board shows (`remote_cards`).
pub(super) struct Cards(Option<(Rc<State>, usize)>);
impl Cards {
    pub(super) fn place(self, w: &mut World, item: ItemId, width: f32) {
        let Some((state, slot)) = self.0 else { return };
        let config = state.config;
        super::remote_cards::place(
            w,
            item,
            width,
            move |w| {
                let cfg = w.get(config);
                if cfg["placement"] != "Physics" {
                    return SpawnMode::AtSource;
                }
                SpawnMode::AfterPhysics {
                    ticks: cfg["settling_ticks"]
                        .as_u64()
                        .map_or(SpawnMode::DEFAULT_TICKS, |t| {
                            t.min(u64::from(SpawnMode::MAX_TICKS)) as u32
                        }),
                }
            },
            move |w| {
                let Some(feed) = w.get(state.rows) else {
                    return Vec::new();
                };
                let (columns, cfg) = (columns(w, &state), w.get(state.config));
                feed.rows
                    .iter()
                    .zip(&feed.ids)
                    .filter_map(|(row, &record)| {
                        let uid = row["uid"].as_str()?;
                        (slot_for(&columns, &cfg, &feed.session, uid, row) == Some(slot)).then(
                            || {
                                (
                                    record,
                                    Arc::from(
                                        row["head"]
                                            .as_str()
                                            .filter(|s| !s.trim().is_empty())
                                            .unwrap_or(uid),
                                    ),
                                )
                            },
                        )
                    })
                    .collect()
            },
        );
    }
}

/// `None` when `n`'s board reads this Cell.
pub(super) fn area(
    w: &mut World,
    item: ItemId,
    n: &NewItem,
    owner: Pid,
    slot: usize,
    r: &Region,
    entry: &lince_workspace::areas::Entry,
) -> Option<Cards> {
    let Some(host) = text_setting(n, REMOTE) else {
        return None;
    };
    if slot > 7 {
        return Some(Cards(None));
    }
    let state = shared(w, item, owner, host);
    let cfg = region::config(r).unwrap_or_default();
    let host = host.to_owned();
    let id = r.id.clone();
    let spec = entry.spec;
    let scope = w.kept_scope(item);
    let panel = w.within(scope, |w| {
        let panel = Panel::new(w, item, ui::Page::Workspace);
        if slot == 0 {
            let sources = w.ext::<Sources>().unwrap_or_else(|| {
                let s = Rc::new(Sources::default());
                w.set_ext(s.clone());
                s
            });
            sources.0.borrow_mut().insert(item, (owner, host.clone()));
            w.on_cleanup(move |_| {
                sources.0.borrow_mut().remove(&item);
            });
            let enabled = cfg["protein"]["enabled"] != false;
            let flag = state.enabled;
            w.effect(move |w| {
                let active = w.with(spec, |s| s.enabled);
                w.set(flag, active && enabled);
            });
            w.on_cleanup(move |w| w.set(flag, false));
        } else {
            let p = panel.clone();
            let origin = host.clone();
            let model = state.clone();
            let rules = Arc::new(
                serde_json::from_value::<Vec<nucleus::property_rule::PropertyRule>>(
                    cfg["rules"].clone(),
                )
                .unwrap_or_default(),
            );
            let match_all = cfg["match_all"] == true;
            let filter = cfg.get("filter").filter(|v| !v.is_null()).cloned();
            let selector = w.memo(move |w| w.with(spec, |s| (s.enabled, s.filter.clone())));
            w.effect(move |w| {
                let (enabled, filter_text) = w.read(selector);
                let version = w.get(model.refresh);
                let column = model.columns[slot];
                let update = {
                    let id = id.clone();
                    move |w: &mut World, selector| {
                        w.set(
                            column,
                            Some(Column {
                                id: id.clone(),
                                selector,
                            }),
                        );
                    }
                };
                if !enabled
                    || origin.is_empty()
                    || filter.as_ref().is_some_and(|f| {
                        f["enabled"] == false || organ(f).ok().flatten() != Some(origin.as_str())
                    })
                {
                    w.set(column, None);
                    return;
                }
                update(w, Selector::Unavailable);
                if version.is_none() {
                    return;
                }
                if filter_text.trim().is_empty() {
                    if filter.is_none() {
                        update(w, Selector::Properties(match_all, rules.clone()));
                    }
                    return;
                }
                let Ok(mut query) = serde_json::from_str::<Json>(&filter_text) else {
                    return;
                };
                if query["source"] != "record" {
                    return;
                }
                query["fields"] = json!(["uid"]);
                query["include"] = json!({});
                query["aggregate"] = Json::Null;
                query["limit"] = Json::Null;
                p.follow(
                    w,
                    Request::Workspace(Command::BoardFeed {
                        host: origin.clone(),
                        query,
                    }),
                    move |w, data| {
                        let selector = match (data["session"].as_str(), data["rows"].as_array()) {
                            (Some(session), Some(rows)) => Selector::Matches(
                                session.to_owned(),
                                Arc::new(
                                    rows.iter()
                                        .filter_map(|row| row["uid"].as_str().map(str::to_owned))
                                        .collect(),
                                ),
                            ),
                            _ => Selector::Unavailable,
                        };
                        update(w, selector);
                    },
                );
            });
            let column = state.columns[slot];
            w.on_cleanup(move |w| w.set(column, None));
        }
        panel
    });
    if let Some(build) = w.items.get(&item).and_then(|it| it.builder.clone()) {
        let status = panel.status;
        w.set_builder(
            item,
            Rc::new(move |w, i, root| {
                build(w, i, root);
                look::status(w, root, "Source Organ", move |w| w.get(status));
            }),
        );
    }
    Some(Cards(Some((state, slot))))
}
