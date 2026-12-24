//! Column placements own their cards. The board's live Protein provides row
//! order; a column's active Area filter supplies membership at its own pose.
use super::*;
use lince_components::card;
use lince_content::{
    bus::SubId,
    place::{SpawnMode, SpawnRow},
    reactive::{RtExt, Signal},
    style::{LayoutStyle, Sizing},
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

type Records = BTreeSet<u64>;
#[derive(Clone, PartialEq)]
struct Column {
    id: String,
    records: Option<Arc<Records>>,
    placed: bool,
}
#[derive(Clone, Default, PartialEq)]
pub(super) struct Members {
    source: bool,
    at_source: bool,
    targets: Option<Vec<String>>,
    /// "After physics steps": the steps a new card settles for before it shows.
    physics: Option<u32>,
    /// The spawn placement is the board's own (saved with its item, or chosen in its Protein
    /// section): the source Area's saved configuration no longer sets it.
    spawn_own: bool,
    pub(super) placements: BTreeMap<usize, ItemId>,
    columns: BTreeMap<usize, Column>,
}
/// Each version has its own subscription ID. Late replies from a replaced
/// source query or removed filter cannot become this column's membership.
#[derive(Default)]
struct ColumnFeed(Option<(Arc<str>, SubId)>);

impl ColumnFeed {
    fn records(
        &mut self,
        w: &mut World,
        item: ItemId,
        query: Option<Arc<str>>,
    ) -> Option<Arc<Records>> {
        if self.0.as_ref().map(|(text, _)| text) != query.as_ref() {
            if let Some((_, id)) = self.0.take() {
                w.unsubscribe(id);
            }
            if let Some(text) = query {
                let id = w.own_sub();
                w.untrack(|w| w.hold_query(item, id, text.clone(), crate::bus::everything()));
                self.0 = Some((text, id));
            }
        }
        let (query, sub) = self.0.as_ref()?;
        let keys = w.sub_keys(*sub);
        let feed = w.store.subs.get(sub)?;
        if feed.rev == 0
            || feed.query != *query
            || feed.owner != Some(item)
            || feed.closed.is_some()
            || feed.paused
            || feed.catching_up
            || feed.reissued
        {
            return None;
        }
        Some(Arc::new(
            keys.iter()
                .filter_map(|k| feed.records.get(k).copied())
                .collect(),
        ))
    }
}

pub(super) struct Live {
    pub(super) feed: Signal<Option<(ItemId, SubId)>>,
    pub(super) members: Signal<Members>,
    /// What `members` is made from. Its writers (the regions' registrations, the source's switch,
    /// each column's membership) run as effects of the same turn, whose writes are deferred: a
    /// copy read from the signal and written back would drop the others' changes (a column then
    /// never knew its Records, so a card stayed at the source). They change this, then write it.
    master: RefCell<Members>,
    /// The board's Protein, as its item saves it (the source Area's Protein of the old board).
    query: RefCell<Option<Signal<Arc<str>>>>,
    /// The board's item's persistent id.
    pid: Pid,
}
#[derive(Default)]
struct Boards(RefCell<BTreeMap<Pid, Weak<Live>>>);
fn live(w: &mut World, owner: Pid) -> Rc<Live> {
    let boards = w.ext::<Boards>().unwrap_or_else(|| {
        let all = Rc::new(Boards::default());
        w.set_ext(all.clone());
        all
    });
    if let Some(shared) = boards.0.borrow().get(&owner).and_then(Weak::upgrade) {
        return shared;
    }
    let root = w.rt.root();
    let state = w.within(root, |w| {
        Rc::new(Live {
            feed: w.signal(None),
            members: w.signal(Members::default()),
            master: RefCell::default(),
            query: RefCell::new(None),
            pid: owner,
        })
    });
    boards
        .0
        .borrow_mut()
        .retain(|_, old| old.strong_count() != 0);
    boards.0.borrow_mut().insert(owner, Rc::downgrade(&state));
    state
}
/// The shared state of board `owner` (its header Sands read it).
pub(super) fn shared(w: &mut World, owner: Pid) -> Rc<Live> {
    live(w, owner)
}
/// Changes the board's membership with `f` and publishes it whole.
fn edit_members(w: &mut World, live: &Live, f: impl FnOnce(&mut Members)) {
    let now = {
        let mut m = live.master.borrow_mut();
        f(&mut m);
        m.clone()
    };
    w.set(live.members, now);
}
pub(super) fn board_item(w: &World, pid: Pid) -> Option<ItemId> {
    let boards = w.ext::<Boards>()?;
    let board = boards.0.borrow().get(&pid)?.upgrade()?;
    w.peek(board.feed).flatten().map(|(item, _)| item)
}
pub(super) fn source_rows(w: &mut World, owner: ItemId, sub: SubId) -> Vec<(u64, u64)> {
    let keys = w.sub_keys(sub);
    let Some(rows) = w.store.subs.get(&sub) else {
        return vec![];
    };
    if rows.owner != Some(owner)
        || rows.closed.is_some()
        || rows.paused
        || rows.catching_up
        || rows.reissued
    {
        return vec![];
    }
    keys.into_iter()
        .filter_map(|key| Some((key, *rows.records.get(&key)?)))
        .collect()
}

pub(super) fn selected(m: &Members, record: u64) -> Option<usize> {
    if !m.source {
        return None;
    }
    if m.at_source {
        return Some(0);
    }
    let mut chosen: Option<(usize, &str)> = None;
    let mut waiting = false;
    for (&slot, col) in &m.columns {
        if m.targets.as_ref().is_some_and(|ids| !ids.contains(&col.id)) {
            continue;
        }
        let Some(records) = col.records.as_ref() else {
            waiting = true;
            continue;
        };
        if records.contains(&record) && chosen.is_none_or(|(_, id)| col.id.as_str() < id) {
            chosen = Some((slot, col.id.as_str()));
        }
    }
    match chosen {
        Some((slot, _)) => Some(slot),
        None if waiting => None,
        None => Some(0),
    }
}
fn saved<'a>(n: &'a NewItem, key: &str) -> Option<&'a Value> {
    n.settings
        .iter()
        .find(|(k, _)| k.as_ref() == key)
        .map(|(_, v)| v)
}
pub(crate) fn declare(w: &mut World, item: ItemId, n: &NewItem) -> bool {
    if matches!(&n.placement.content,Content::Native{kind} if kind.as_ref()==HEADER_KIND) {
        let (Some(Value::Pid(owner)), Some(Value::Int(slot))) =
            (saved(n, OWNER), saved(n, HEADER_SLOT))
        else {
            return false;
        };
        let Ok(slot) = usize::try_from(*slot) else {
            return false;
        };
        let shared = live(w, *owner);
        w.add_item(
            item,
            &n.placement.summary.title,
            super::headers::single(shared, slot),
        );
        return true;
    }
    if !matches!(&n.placement.content,Content::Native{kind} if kind.as_ref()=="kanban") {
        return false;
    }
    if let Some(host) = remote::board_source(n) {
        return remote::declare(w, item, n, host);
    }
    if saved(n, MATERIALIZED) != Some(&Value::Bool(true)) {
        if saved(n, "kanban.authored") != Some(&Value::Bool(true)) && saved(n, STATE).is_none() {
            return false;
        }
        let Some(placing) = w.ext::<crate::store::Placing>() else {
            return false;
        };
        let def = crate::component_settings::kanban_def(&n.settings, w.own_sub());
        let regions = match saved(n, STATE) {
            Some(Value::Text(raw)) => read(raw, n.placement.pid)
                .ok()
                .map(|b| {
                    b.areas
                        .iter()
                        .enumerate()
                        .filter_map(|(key, r)| {
                            let size = r.geometry.size.map(|n| n as f32);
                            let (a, settings, name) = region::decode(r, Pid::NIL).ok()?;
                            if r.spatial.elevation != 0.
                                || r.spatial.rotation != [0., 0., 0., 1.]
                                || r.layout.is_some()
                            {
                                return None;
                            }
                            let mut def = crate::areas::def(
                                &crate::areas::from_saved(&name, size, Some(&a), &settings),
                                size,
                                None,
                            );
                            def.key = key as u32;
                            def.rect = [
                                (n.placement.natural[0] - size[0]) * 0.5
                                    + r.geometry.position[0] as f32,
                                (n.placement.natural[1] - size[1]) * 0.5
                                    + r.geometry.position[1] as f32,
                                size[0],
                                size[1],
                            ];
                            Some(def)
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
            _ => vec![],
        };
        let (build, bind) = lince_components::kanban::blueprint_parts(
            def,
            placing.components.kanbans.clone(),
            Some(regions.into()),
        );
        w.add_bound_item(item, &n.placement.summary.title, build, bind);
        let components = placing.components.clone();
        crate::saving::watch(
            w,
            item,
            n.placement.pid,
            &n.settings,
            Rc::new(move |w, item| {
                components.settings(w, item).map_or_else(Vec::new, |k| {
                    crate::component_settings::settings_of(&k, crate::store::EDITOR_SOURCE)
                })
            }),
        );
        return true;
    }
    let shared = live(w, n.placement.pid);
    if let Some(Value::Text(placement)) = saved(n, SPAWN) {
        let ticks = match saved(n, SPAWN_TICKS) {
            Some(Value::Int(t)) => (*t).clamp(1, i64::from(SpawnMode::MAX_TICKS)) as u32,
            _ => SpawnMode::DEFAULT_TICKS,
        };
        let targets = match saved(n, SPAWN_TARGETS) {
            Some(Value::Text(raw)) => serde_json::from_str::<Vec<String>>(raw)
                .ok()
                .filter(|t| !t.is_empty()),
            _ => None,
        };
        let placement = placement.clone();
        edit_members(w, &shared, |m| {
            m.spawn_own = true;
            m.at_source = &*placement == "Source";
            m.physics = (&*placement == "Physics").then_some(ticks);
            m.targets = targets;
        });
    }
    let scope = w.kept_scope(item);
    let start = match saved(n, QUERY) {
        Some(Value::Text(t)) => t.clone(),
        _ => crate::component_settings::kanban_query(),
    };
    let q = w.within(scope, |w| w.signal(start));
    let sub = w.own_sub();
    let bind = shared.clone();
    *shared.query.borrow_mut() = Some(q);
    w.within(scope, |w| {
        w.set(bind.feed, Some((item, sub)));
        let bind = bind.clone();
        w.on_cleanup(move |w| {
            if w.peek(bind.feed) == Some(Some((item, sub))) {
                w.set(bind.feed, None);
            }
        });
        w.effect(move |w| {
            let q = w.get(q);
            w.untrack(|w| w.hold_query(item, sub, q, crate::bus::everything()));
        });
    });
    w.add_item(
        item,
        &n.placement.summary.title,
        super::headers::builder(
            shared.clone(),
            saved(n, HEADER_ITEMS) == Some(&Value::Bool(true)),
        ),
    );
    if saved(n, HEADER_ITEMS) == Some(&Value::Bool(true)) {
        w.within(scope, |w| follow_columns(w, &shared, n.placement.pid));
    }
    let spawn = shared.clone();
    crate::saving::watch(
        w,
        item,
        n.placement.pid,
        &n.settings,
        Rc::new(move |w, _| {
            let mut out = vec![(QUERY.into(), Value::Text(w.peek(q).unwrap_or_default()))];
            let m = spawn.master.borrow();
            if m.spawn_own {
                out.push((SPAWN.into(), Value::Text(placement_of(&m).into())));
                if let Some(ticks) = m.physics {
                    out.push((SPAWN_TICKS.into(), Value::Int(i64::from(ticks))));
                }
                if let Some(t) = &m.targets {
                    out.push((
                        SPAWN_TARGETS.into(),
                        Value::Text(serde_json::to_string(t).unwrap_or_default().into()),
                    ));
                }
            }
            out
        }),
    );
    true
}

/// The old board laid its columns side by side, its headers centred over them and its source Area
/// around them, whenever a column changed: once a column's size has changed (a resize from either
/// edge, a size typed in the Layout panel) and stayed so for a moment, the scene worker lays board
/// `board` out again as one undo step.
fn follow_columns(w: &mut World, shared: &Rc<Live>, board: Pid) {
    const SETTLE_NS: u64 = 400_000_000;
    let members = shared.members;
    let columns = w.memo(move |w| {
        w.with(members, |m| {
            (1..8)
                .filter_map(|slot| m.placements.get(&slot).copied())
                .collect::<Vec<_>>()
        })
    });
    let mut last: Option<Vec<[f32; 2]>> = None;
    let pending: Rc<std::cell::Cell<Option<lince_content::world::TimerId>>> = Rc::default();
    w.effect(move |w| {
        let sizes: Vec<[f32; 2]> = w
            .read(columns)
            .into_iter()
            .map(|i| w.item_size(i))
            .collect();
        if sizes.len() < 7 || sizes.iter().any(|s| s[0] <= 0. || s[1] <= 0.) {
            return;
        }
        let changed = last.as_ref().is_some_and(|l| *l != sizes);
        last = Some(sizes);
        if !changed {
            return;
        }
        let pending = pending.clone();
        w.untrack(move |w| {
            if let Some(t) = pending.take() {
                w.cancel_timer(t);
            }
            let p = pending.clone();
            pending.set(Some(w.after(SETTLE_NS, move |w| {
                p.set(None);
                super::arrange::send(w, board, super::arrange::Op::Arrange, None);
            })));
        });
    });
}

/// The board's own spawn placement, saved with its item: "Source", "MatchingAreas" or
/// "Physics" (the old Protein's names), the steps for "Physics", the destination Areas' ids.
const SPAWN: &str = "kanban.spawn-placement";
const SPAWN_TICKS: &str = "kanban.spawn-ticks";
const SPAWN_TARGETS: &str = "kanban.spawn-targets";

fn placement_of(m: &Members) -> &'static str {
    if m.at_source {
        "Source"
    } else if m.physics.is_some() {
        "Physics"
    } else {
        "MatchingAreas"
    }
}

/// As the old board showed its Areas: the source Area only in edit mode, and a column's name,
/// effects and summary only in edit mode — out of it, the column is its outline and its tint.
fn in_edit_mode(w: &mut World, item: ItemId, slot: usize, entry: &lince_workspace::areas::Entry) {
    let Some(full) = w.items.get(&item).and_then(|p| p.builder.clone()) else {
        return;
    };
    let (edit, spec) = (crate::areas::install(w).edit, entry.spec);
    w.set_builder(
        item,
        Rc::new(move |w, i, root| {
            let full = full.clone();
            w.effect(move |w| {
                let editing = w.get(edit);
                let full = full.clone();
                w.untrack(move |w| {
                    w.hit_dirty.insert(i);
                    if editing {
                        return full(w, i, root);
                    }
                    if let Some(it) = w.items.get_mut(&i) {
                        it.body = if slot == 0 {
                            lince_content::world::BodyHit::None
                        } else {
                            lince_content::world::BodyHit::Band(lince_workspace::areas::view::BAND)
                        };
                    }
                    if slot == 0 {
                        return;
                    }
                    let frame = w.node(
                        root,
                        lince_content::rows::NodeKind::Box,
                        LayoutStyle::default()
                            .w(Sizing::Fill(1.))
                            .h(Sizing::Fill(1.)),
                        lince_content::style::Visual::NONE,
                    );
                    w.effect(move |w| {
                        let spec = w.get(spec);
                        let size = w.item_size(i);
                        let (fill, radius) =
                            lince_workspace::areas::view::fill_on_canvas(w, &spec, size);
                        w.untrack(|w| {
                            w.set_visual(
                                frame,
                                lince_content::style::Visual {
                                    fill,
                                    radius,
                                    ..lince_content::style::Visual::NONE
                                },
                            )
                        });
                    });
                });
            });
        }),
    );
}

pub(crate) fn declare_region(w: &mut World, item: ItemId, n: &NewItem, ws: u8) -> bool {
    let (Some(Value::Pid(owner)), Some(Value::Int(slot)), Some(Value::Text(raw))) =
        (saved(n, OWNER), saved(n, SLOT), saved(n, SOURCE))
    else {
        return false;
    };
    let Ok(r) = serde_json::from_str::<Region>(raw) else {
        return false;
    };
    let Ok(slot) = usize::try_from(*slot) else {
        return false;
    };
    let shared = live(w, *owner);
    let layout = region::declare_layout(w, item, n, &r);
    crate::areas::declare(w, item, n, ws);
    let Some(entry) = crate::areas::install(w).entry(item) else {
        return true;
    };
    let remote = remote::area(w, item, n, *owner, slot, &r, &entry);
    let spatial = super::spatial_region(&n.placement, &n.settings);
    let screen_pinned = n.placement.pin.is_some();
    in_edit_mode(w, item, slot, &entry);
    if let Some(remote) = remote {
        let (scope, cfg) = (w.kept_scope(item), region::config(&r).unwrap_or_default());
        let width = cfg["protein"]["width"]
            .as_f64()
            .unwrap_or(320.)
            .clamp(80., 8000.) as f32;
        let authored = r.layout.is_some() || saved(n, crate::containers::RULES_KEY).is_some();
        w.within(scope, |w| {
            region::arrange_cards(
                w,
                item,
                width,
                layout,
                slot != 0 && !spatial,
                spatial && !screen_pinned,
                authored,
            );
            remote.place(w, item, width);
        });
        return true;
    }
    if screen_pinned && let Some(builder) = w.items.get(&item).and_then(|p| p.builder.clone()) {
        w.set_builder(
            item,
            Rc::new(move |w, i, root| {
                builder(w, i, root);
                look::paragraph(
                    w,
                    root,
                    look::SMALL,
                    look::MUTED,
                    "Screen-pinned regions cannot place Kanban cards.",
                );
            }),
        );
    }
    let scope = w.kept_scope(item);
    let id = r.id.clone();
    let cfg = region::config(&r).unwrap_or_default();
    let remote_filter = remote::boundary(n).0;
    if slot > 0
        && !screen_pinned
        && remote::boundary(n) == (false, false)
        && !n
            .settings
            .iter()
            .any(|(k, _)| k.as_ref() == crate::practice::KEY)
    {
        w.within(scope, |w| {
            super::gesture::attach(w, item, *owner, n.placement.pid, ws)
        });
    }
    w.within(scope, |w| {
        let s = shared.clone();
        edit_members(w, &s, |m| {
            m.placements.insert(slot, item);
        });
        if slot == 0 {
            let targets = cfg["protein"]["spawn_targets"]
                .as_array()
                .filter(|ids| !ids.is_empty())
                .map(|ids| {
                    ids.iter()
                        .filter_map(Json::as_str)
                        .map(str::to_owned)
                        .collect::<Vec<_>>()
                });
            let at_source = cfg["protein"]["placement"] == "Source";
            let physics = (cfg["protein"]["placement"] == "Physics").then(|| {
                cfg["protein"]["settling_ticks"]
                    .as_u64()
                    .map_or(SpawnMode::DEFAULT_TICKS, |t| {
                        t.min(u64::from(SpawnMode::MAX_TICKS)) as u32
                    })
            });
            let enabled = cfg["protein"]["enabled"] != false;
            edit_members(w, &s, |m| {
                if !m.spawn_own {
                    m.at_source = at_source;
                    m.targets = targets;
                    m.physics = physics;
                }
            });
            w.effect(move |w| {
                let active = w.with(entry.spec, |s| s.enabled) && enabled;
                edit_members(w, &s, |m| m.source = active);
            });
        } else {
            let rules = serde_json::from_value::<Vec<nucleus::property_rule::PropertyRule>>(
                cfg["rules"].clone(),
            )
            .unwrap_or_default();
            let all = cfg["match_all"] == true;
            let filter_enabled = cfg.get("filter").is_none_or(|f| f["enabled"] != false);
            let mut feed = ColumnFeed::default();
            w.effect(move |w| {
                let spec = w.get(entry.spec);
                let active = spec.enabled && !remote_filter && filter_enabled;
                let uses_rules = active && spec.filter.trim().is_empty() && !rules.is_empty();
                let query = if uses_rules {
                    w.get(s.feed).and_then(|(_, sub)| {
                        let _ = w.sub_keys(sub);
                        let source = &w.store.subs.get(&sub)?.query;
                        Some(crate::adapter::kanban::spec(source, all, &rules).into())
                    })
                } else {
                    (active && !spec.filter.trim().is_empty()).then(|| spec.filter.clone())
                };
                let waiting = uses_rules || query.is_some();
                let records = feed
                    .records(w, item, query)
                    .or_else(|| (!waiting).then(|| Arc::new(Records::new())));
                edit_members(w, &s, |m| {
                    if spec.enabled && !remote_filter {
                        m.columns.insert(
                            slot,
                            Column {
                                id: id.clone(),
                                records,
                                placed: !screen_pinned,
                            },
                        );
                    } else {
                        m.columns.remove(&slot);
                    }
                });
            });
        }
        let s = shared.clone();
        w.on_cleanup(move |w| {
            if s.master.borrow().placements.get(&slot) != Some(&item) {
                return;
            }
            edit_members(w, &s, |m| {
                m.placements.remove(&slot);
                if slot == 0 {
                    m.source = false;
                } else {
                    m.columns.remove(&slot);
                }
            });
        });
        let width = cfg["protein"]["width"]
            .as_f64()
            .unwrap_or(320.)
            .clamp(80., 8000.) as f32;
        region::arrange_cards(
            w,
            item,
            width,
            layout,
            slot != 0 && !spatial,
            spatial && !screen_pinned,
            r.layout.is_some() || saved(n, crate::containers::RULES_KEY).is_some(),
        );
        let views = Rc::new(card::ViewStore::new(w));
        let builder = lince_components::protein::record_card_builder(views);
        let mut prior = BTreeMap::new();
        let head = w.schema.id("head");
        let shared = shared.clone();
        let listener = shared.clone();
        w.on_shell(Rc::new(move |w, event| {
            if let lince_content::world::ShellEvent::AreaCrossing { item: card, change } = event
                && !spatial
                && !change.held
                && !change.entered.is_empty()
                && !change.left.is_empty()
                && w.items.get(card).is_some_and(|p| p.owner == Some(item))
                && let Some(Some((board, _))) = w.peek(listener.feed)
            {
                w.report_operation(board, "move a task");
            }
        }));
        w.effect(move |w| {
            let feed = w.get(shared.feed);
            let m = w.get(shared.members);
            let mut now = BTreeMap::new();
            let mut spawned = Vec::new();
            let mut moved = Vec::new();
            if !screen_pinned
                && m.source
                && let Some((source, sub)) = feed
            {
                for (key, record) in source_rows(w, source, sub) {
                    if selected(&m, record) != Some(slot) {
                        continue;
                    }
                    let order = now.len() as u32;
                    now.insert(key, order);
                    if let Some(old) = prior.get(&key) {
                        if *old != order {
                            moved.push((key, order, [u32::MAX; 2]));
                        }
                    } else {
                        spawned.push(SpawnRow {
                            key,
                            record,
                            order,
                            group: [u32::MAX; 2],
                            size: [width, 220.],
                            title: head.map_or_else(
                                || "Task".into(),
                                |h| w.store.peek(record, h).display(),
                            ),
                            colour: w.theme().colour(look::PANEL),
                        });
                    }
                }
            }
            w.despawn(
                item,
                prior
                    .keys()
                    .filter(|k| !now.contains_key(*k))
                    .copied()
                    .collect(),
            );
            w.reorder(item, moved);
            let mode = m
                .physics
                .map_or(SpawnMode::AtSource, |ticks| SpawnMode::AfterPhysics {
                    ticks,
                });
            w.spawn(item, spawned, mode, builder.clone());
            prior = now;
        });
    });
    true
}

/// The board whose Live `pick` chooses.
fn find_board(w: &World, pick: impl Fn(&World, &Live) -> bool) -> Option<Rc<Live>> {
    let boards = w.ext::<Boards>()?;
    let found = boards
        .0
        .borrow()
        .values()
        .filter_map(Weak::upgrade)
        .find(|b| pick(w, b));
    found
}

/// The old Area panel's "Protein" section of a Kanban's source Area (the board's Protein), in the
/// old order: its 18 px heading, "Configure Protein" (the Protein Castle on the board's query,
/// whose run the board saves), "Spawn placement" ("At the source", "In matching areas", "After
/// physics steps", then "Initial physics steps"), the destination Areas (each column, "✓" or
/// "○"; none chosen is all of them), its status, and "Data" with the data source. False when
/// `area` is not a board's source Area.
pub(crate) fn source_section(
    w: &mut World,
    parent: lince_content::rows::NodeIdx,
    area: ItemId,
) -> bool {
    if let Some((board, organ)) = super::remote::source_of(w, area) {
        let col = look::column(w, parent, look::CASTLE_GAP);
        look::label(w, col, look::SECTION, look::INK, "Protein");
        data_source(w, col, board, Some(organ));
        return true;
    }
    let Some(board) = find_board(w, |w, b| {
        w.peek(b.members)
            .is_some_and(|m| m.placements.get(&0) == Some(&area))
    }) else {
        return false;
    };
    let col = look::column(w, parent, look::CASTLE_GAP);
    look::label(w, col, look::SECTION, look::INK, "Protein");
    let b = board.clone();
    look::button(w, col, lince_records::rules::CONFIGURE_PROTEIN, move |w| {
        let Some(Some((host, _))) = w.peek(b.feed) else {
            return;
        };
        let (name, root) = (
            w.rt.event_name(lince_records::protein::EDIT_QUERY),
            w.rt.root(),
        );
        w.emit(root, name, Rc::new(host));
    });
    spawn_controls(w, col, &board);
    let pid = board.pid;
    let status = w.bound_label(
        col,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(look::BODY, look::INK),
        move |w| {
            let running = w.get(board.members).source;
            let Some((host, sub)) = w.get(board.feed) else {
                return Arc::from("Stopped");
            };
            if !running {
                return Arc::from("Stopped");
            }
            let keys = w.sub_keys(sub);
            match w.store.subs.get(&sub) {
                Some(s) if s.owner == Some(host) && s.closed.is_some() => Arc::from(format!(
                    "Closed: {}",
                    s.closed.as_deref().unwrap_or_default()
                )),
                Some(s) if s.owner == Some(host) && s.rev > 0 && !s.catching_up => {
                    Arc::from(format!(
                        "Live · {} records · 1 / {}",
                        keys.len(),
                        keys.len().div_ceil(200).max(1)
                    ))
                }
                _ => Arc::from("Loading…"),
            }
        },
    );
    w.semantics(
        status,
        lince_content::rows::Semantics {
            role: lince_content::rows::Role::Label,
            name: Some("Protein status".into()),
            ..Default::default()
        },
    );
    data_source(w, col, pid, None);
    true
}

/// The old Area panel's "Data" (`protein_area/ui.rs` at `51684cbe`): the "Data source" choice,
/// Local or Organ; with an Organ, its captioned UID, the Organ contacts (each a choice, its UID as
/// its tip) and, once one is chosen, its login. A choice declares the board's Areas again for
/// that source (`arrange::Op::Source`); what fails shows under it.
fn data_source(
    w: &mut World,
    col: lince_content::rows::NodeIdx,
    board: Pid,
    organ: Option<String>,
) {
    const CONTACTS: &str = r#"{"source":"record","where":[{"kind_eq":"organ"}],"fields":["head"],"order":[{"asc":"head"}],"limit":32}"#;
    look::label(w, col, look::BODY, look::INK, "Data");
    let status = w.signal(Arc::<str>::from(""));
    let remote = organ.is_some();
    let choice = lince_controls::dropdown::dropdown(
        w,
        col,
        lince_controls::dropdown::DropdownDef {
            name: "Data source",
            placeholder: "",
        },
        |_| vec![Arc::from("Local"), Arc::from("Organ")],
        move |_| Some(usize::from(remote)),
        move |w, i| {
            if (i == 1) != remote {
                super::arrange::send(
                    w,
                    board,
                    super::arrange::Op::Source((i == 1).then(String::new)),
                    Some(status),
                );
            }
        },
    );
    look::tip(
        w,
        choice,
        "Read local data or live data from another Organ using its login and permissions",
        false,
    );
    if let Some(organ) = organ {
        let field = look::field(w, col, "Organ", &organ, 128);
        w.rows.handlers.entry(field).or_default().tooltip = Some(Arc::from("Known Organ UID"));
        look::on_submit(w, field, move |w| {
            let uid = look::field_text(w, field);
            super::arrange::send(
                w,
                board,
                super::arrange::Op::Source(Some(uid)),
                Some(status),
            );
        });
        let item = w.rows.item[col as usize];
        let sub = w.own_sub();
        let head = w.schema.id("head");
        w.open_query(
            item,
            sub,
            Arc::from(CONTACTS),
            lince_content::bus::SubDemand {
                live: true,
                window: 0..32,
                fields: head.into_iter().collect::<Vec<_>>().into(),
                keys_only: false,
            },
        );
        w.on_cleanup(move |w| w.unsubscribe(sub));
        let list = look::column(w, col, look::CASTLE_GAP);
        let ids = w.ext::<super::super::balloon::LocalIds>();
        w.effect(move |w| {
            let keys = w.sub_keys(sub);
            for key in keys {
                let Some(record) = w.sub_record(sub, key) else {
                    continue;
                };
                let Some(uid) = ids
                    .as_ref()
                    .and_then(|ids| ids.0.lock().ok()?.uid(record).cloned())
                else {
                    continue;
                };
                let title = head
                    .map(|f| w.store.peek(record, f).display())
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| Arc::from(&*uid));
                let pick = uid.to_string();
                let b = look::text_button(w, list, &title, move |w| {
                    super::arrange::send(
                        w,
                        board,
                        super::arrange::Op::Source(Some(pick.clone())),
                        Some(status),
                    )
                });
                look::tip(w, b, &uid, false);
            }
        });
        if !organ.is_empty() {
            super::remote::login_form(w, col, board, &organ, &organ);
        }
    }
    let shown = w.memo(move |w| !w.get(status).is_empty());
    w.effect(move |w| {
        if !w.read(shown) {
            return;
        }
        w.untrack(|w| {
            look::status(w, col, "Data source status", move |w| w.get(status));
        });
    });
}

/// The spawn placement of `board` and its destination Areas, built again when they change.
fn spawn_controls(w: &mut World, parent: lince_content::rows::NodeIdx, board: &Rc<Live>) {
    const PLACEMENTS: [&str; 3] = ["At the source", "In matching areas", "After physics steps"];
    const TICKS: [u32; 4] = [30, 120, 300, 600];
    let holder = look::column(w, parent, look::CASTLE_GAP);
    let members = board.members;
    let shown = w.memo(move |w| {
        let m = w.get(members);
        let columns: Vec<(String, Arc<str>)> = m
            .columns
            .iter()
            .filter_map(|(slot, c)| {
                let item = m.placements.get(slot)?;
                Some((
                    c.id.clone(),
                    w.items
                        .get(item)
                        .map_or_else(|| Arc::from(c.id.as_str()), |i| i.title.clone()),
                ))
            })
            .collect();
        (placement_of(&m), m.physics, m.targets.clone(), columns)
    });
    let board = board.clone();
    w.effect(move |w| {
        let (placement, physics, targets, columns) = w.read(shown);
        let board = board.clone();
        w.untrack(move |w| {
            let at = match placement {
                "Source" => 0,
                "Physics" => 2,
                _ => 1,
            };
            let b = board.clone();
            lince_controls::dropdown::dropdown(
                w,
                holder,
                lince_controls::dropdown::DropdownDef {
                    name: "Spawn placement",
                    placeholder: "",
                },
                |_| PLACEMENTS.iter().map(|&s| Arc::from(s)).collect(),
                move |_| Some(at),
                move |w, i| {
                    edit_members(w, &b, |m| {
                        m.spawn_own = true;
                        m.at_source = i == 0;
                        m.physics = (i == 2).then(|| m.physics.unwrap_or(SpawnMode::DEFAULT_TICKS));
                    })
                },
            );
            if let Some(ticks) = physics {
                let b = board.clone();
                lince_controls::dropdown::dropdown(
                    w,
                    holder,
                    lince_controls::dropdown::DropdownDef {
                        name: "Initial physics steps",
                        placeholder: "",
                    },
                    |_| TICKS.iter().map(|t| Arc::from(t.to_string())).collect(),
                    move |_| TICKS.iter().position(|&t| t == ticks),
                    move |w, i| {
                        edit_members(w, &b, |m| {
                            m.spawn_own = true;
                            m.physics = Some(TICKS[i]);
                        })
                    },
                );
            }
            if placement == "Source" {
                return;
            }
            look::label(
                w,
                holder,
                look::BODY,
                look::INK,
                "Destination areas · empty selects all",
            );
            for (id, name) in columns {
                let chosen = targets.as_ref().is_some_and(|t| t.contains(&id));
                let b = board.clone();
                let n = w.node(
                    holder,
                    lince_content::rows::NodeKind::Box,
                    LayoutStyle::row().pad(6.),
                    lince_content::style::Visual {
                        fill: look::SURFACE,
                        ..lince_content::style::Visual::NONE
                    },
                );
                look::label(
                    w,
                    n,
                    look::BODY,
                    look::INK,
                    &format!("{} {name}", if chosen { "✓" } else { "○" }),
                );
                look::make_button(
                    w,
                    n,
                    Some(format!("{name}: destination area").into()),
                    move |w| {
                        edit_members(w, &b, |m| {
                            m.spawn_own = true;
                            let mut t = m.targets.take().unwrap_or_default();
                            if let Some(k) = t.iter().position(|x| *x == id) {
                                t.remove(k);
                            } else {
                                t.push(id.clone());
                            }
                            m.targets = (!t.is_empty()).then_some(t);
                        })
                    },
                );
                look::tip(w, n, "Choose this destination area", false);
            }
        });
    });
}

/// Board `board` takes `query`, run in its Protein Castle, as its Protein: saved with its item.
/// False when `board` is not a board.
pub(crate) fn set_query(w: &mut World, board: ItemId, query: &Arc<str>) -> bool {
    let Some(live) = find_board(w, |w, b| {
        w.peek(b.feed)
            .flatten()
            .is_some_and(|(item, _)| item == board)
    }) else {
        return false;
    };
    let Some(q) = *live.query.borrow() else {
        return false;
    };
    if w.peek(q).as_deref() != Some(&**query) {
        w.set(q, query.clone());
    }
    true
}

pub(crate) struct ProjectedColumn {
    pub item: ItemId,
    pub active: bool,
    /// Source row keys of this column's current members, in source order.
    pub records: Vec<u64>,
}
pub(crate) struct ProjectedBoard {
    pub source: ItemId,
    pub sub: SubId,
    pub query: Arc<str>,
    pub columns: Vec<ProjectedColumn>,
}
pub(crate) fn projected(w: &World, board: ItemId) -> Option<ProjectedBoard> {
    let boards = w.ext::<Boards>()?;
    let live = boards
        .0
        .borrow()
        .values()
        .filter_map(Weak::upgrade)
        .find(|board_state| {
            w.peek(board_state.feed)
                .flatten()
                .is_some_and(|(item, _)| item == board)
        })?;
    let (source, sub) = w.peek(live.feed).flatten()?;
    let members = w.peek(live.members)?;
    let rows = w.store.subs.get(&sub)?;
    if rows.owner != Some(source)
        || rows.closed.is_some()
        || rows.paused
        || rows.catching_up
        || rows.reissued
    {
        return None;
    }
    let mut columns = Vec::with_capacity(7);
    for slot in 1..8 {
        let item = *members.placements.get(&slot)?;
        let active = members.source && members.columns.get(&slot).is_some_and(|c| c.placed);
        columns.push(ProjectedColumn {
            item,
            active,
            records: Vec::new(),
        });
    }
    for key in &rows.keys {
        let record = rows.records.get(key).copied().unwrap_or(*key);
        if let Some(slot) = selected(&members, record).and_then(|slot| slot.checked_sub(1)) {
            columns[slot].records.push(*key);
        }
    }
    Some(ProjectedBoard {
        source,
        sub,
        query: rows.query.clone(),
        columns,
    })
}
