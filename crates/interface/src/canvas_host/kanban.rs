//! An authored board owns eight persistent Area placements. Their world poses
//! are composed on admission and their current relative poses are captured.
use super::*;
use lince_scene::{
    Content, NewPlacement, Placement, PlacementFlags, PlacementValue, WorldPos, ZAt,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;
pub(super) mod arrange;
pub(super) mod gesture;
mod headers;
mod live;
mod region;
mod remote;
mod remote_cards;
pub(crate) use remote::boundary as remote_boundary;
pub(super) use remote::remote_query;
pub(crate) use remote_cards::{
    effect as remote_effect, effect_saved as remote_effect_saved, watch as remote_watch,
};

pub(crate) const OWNER: &str = "kanban.owner";
const SLOT: &str = "kanban.column";
const STATE: &str = "kanban.blueprint";
const QUERY: &str = crate::component_settings::key::KANBAN_QUERY;
const SOURCE: &str = "kanban.source";
const REMOTE: &str = "kanban.remote-organ";
const MATERIALIZED: &str = "kanban.placements";
/// On a header item: the column it heads (2–7; the board's own item heads the first).
const HEADER_SLOT: &str = "kanban.header";
/// On the board's item: its headers are items of their own (the store's board), so it shows only
/// the first column's.
const HEADER_ITEMS: &str = "kanban.header-items";
/// The kind of a header item.
pub(crate) const HEADER_KIND: &str = "kanban.header";
pub(crate) use live::{declare, declare_region, projected, set_query, source_section};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Blueprint {
    board: Board,
    areas: Vec<Region>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Board {
    source: String,
    columns: Vec<Column>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Column {
    area: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Region {
    id: String,
    geometry: api::Geometry,
    spatial: api::Spatial,
    settings: BTreeMap<String, Json>,
    layout: Option<Json>,
}
impl Board {
    fn ids(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.source.as_str()).chain(self.columns.iter().map(|c| c.area.as_str()))
    }
}
fn default_board(pid: Pid) -> Blueprint {
    let mut areas = Vec::new();
    for index in 0usize..8 {
        let (name, quantity, slug) = index
            .checked_sub(1usize)
            .map_or(("Kanban · Task spawning", 0, ""), |i| {
                lince_components::kanban::COLUMNS[i]
            });
        let id = format!("{:032x}", pid.0.wrapping_add(index as u128 + 1));
        let query = crate::component_settings::kanban_query();
        let mut cfg = json!({"shape":"box","area.name":name,"right_edge_outside":index!=7,"area.immunity":if index==0{"containment"}else{"none"}});
        if index > 0 {
            let mut filter: Json = serde_json::from_str(&query).unwrap_or_default();
            if let Some(predicates) = filter["where"].as_array_mut() {
                predicates.push(json!({"quantity_eq":quantity.to_string()}));
            }
            cfg["area.filter"] = json!(filter.to_string());
            cfg["area.force"] = json!("attract simple 100");
            cfg["area.sort"] = json!("vertical forward 100");
            cfg["changes"] = json!({"enter":{"quantity":quantity.to_string(),"assert":[slug],"retract":[]},"leave":{"quantity":"0","assert":[],"retract":[slug]}});
            cfg["change_filter"] =
                json!({"draft":{"query":serde_json::from_str::<Json>(&query).unwrap_or_default()}});
        } else {
            cfg["protein"] = json!({"enabled":true,"source":"Local","draft":{"query":serde_json::from_str::<Json>(&query).unwrap_or_default()}});
        }
        let (position, size) = if index == 0 {
            ([0., 470.], [4760., 720.])
        } else {
            ([(index as f64 - 4.) * 680., 510.], [680., 640.])
        };
        areas.push(Region {
            id,
            geometry: api::Geometry { position, size },
            spatial: Default::default(),
            settings: BTreeMap::from([
                ("activate".into(), json!(false)),
                ("configuration".into(), json!(cfg.to_string())),
            ]),
            layout: (index > 0).then(|| region::default_layout(size)),
        });
    }
    let board = Board {
        source: areas[0].id.clone(),
        columns: areas[1..]
            .iter()
            .map(|r| Column { area: r.id.clone() })
            .collect(),
    };
    Blueprint { board, areas }
}
/// A column Area's size and the headers' height, as the old board had them (`kanban::spawn`).
pub(crate) const COLUMN: [f32; 2] = [680., 640.];
pub(crate) const HEADER: f32 = 80.;

/// A Kanban added from the store, as the old board was: seven header Sands, one above each
/// column (680 × 80, world-pinned, depth 8), the board's own item the first column's; under them
/// seven column Areas side by side, each with its entry and leaving rules, its filter, its pull
/// and its sorting, inside the source Area that spawns the task cards and is seen only in edit
/// mode. One group, centred on the view; positions are offsets from its centre, the Areas' saved
/// positions relative to the board's item.
pub(crate) fn store_board() -> (Vec<NewItem>, lince_scene::Group) {
    let group = lince_scene::Group {
        pid: Pid::generate(),
        parent: None,
        name: Some("Kanban".into()),
        orientation: None,
    };
    let columns = lince_components::kanban::COLUMNS.len();
    let width = COLUMN[0] * columns as f32;
    let header_x =
        |slot: usize| (slot as f64 - 1. - (columns as f64 - 1.) * 0.5) * f64::from(COLUMN[0]);
    let header_y = -f64::from(COLUMN[1] + HEADER) * 0.5;
    let header = |placement: &mut Placement| {
        placement.group = Some(group.pid);
        placement.flags = placement.flags.with(PlacementFlags::WORLD_PINNED, true);
        placement.depth = 8.;
    };
    let header_at = [header_x(1), header_y];
    let mut host = crate::adding::new_placement(
        Content::Native {
            kind: "kanban".into(),
        },
        header_at,
        [COLUMN[0], HEADER],
        "Kanban",
    );
    header(&mut host);
    let query = crate::component_settings::kanban_query();
    let mut items = Vec::new();
    let mut regions = Vec::new();
    for slot in 0..=columns {
        let (name, quantity, concept) = slot
            .checked_sub(1)
            .map_or(("Kanban · Task spawning", 0, ""), |i| {
                lince_components::kanban::COLUMNS[i]
            });
        let mut cfg = json!({"shape":"box","area.name":name,"right_edge_outside":slot!=columns,"area.immunity":if slot==0{"containment"}else{"none"}});
        let (at, size) = if slot == 0 {
            ([0., -f64::from(HEADER) * 0.5], [width, COLUMN[1] + HEADER])
        } else {
            (
                [
                    (slot as f64 - 1. - (columns as f64 - 1.) * 0.5) * f64::from(COLUMN[0]),
                    0.,
                ],
                COLUMN,
            )
        };
        if slot > 0 {
            let mut filter: Json = serde_json::from_str(&query).unwrap_or_default();
            if let Some(predicates) = filter["where"].as_array_mut() {
                predicates.push(json!({"quantity_eq":quantity.to_string()}));
            }
            cfg["area.filter"] = json!(filter.to_string());
            cfg["area.force"] = json!("attract simple 100");
            cfg["area.sort"] = json!("vertical forward 100");
            cfg["reach"] = json!({"mode":"Unlimited"});
            cfg["changes"] = json!({"enter":{"quantity":quantity.to_string(),"assert":[concept],"retract":[]},"leave":{"quantity":"0","assert":[],"retract":[concept]}});
            cfg["change_filter"] =
                json!({"draft":{"query":serde_json::from_str::<Json>(&query).unwrap_or_default()}});
        } else {
            cfg["protein"] = json!({"enabled":true,"source":"Local","draft":{"query":serde_json::from_str::<Json>(&query).unwrap_or_default()}});
        }
        let mut placement = crate::adding::new_placement(Content::Area, at, size, name);
        placement.summary.colour = 0;
        placement.group = Some(group.pid);
        let geometry = api::Geometry {
            position: [at[0] - header_at[0], at[1] - header_at[1]],
            size: size.map(f64::from),
        };
        let region = Region {
            id: format!("{:032x}", placement.pid.0),
            geometry,
            spatial: Default::default(),
            settings: BTreeMap::from([
                ("activate".into(), json!(true)),
                ("configuration".into(), json!(cfg.to_string())),
            ]),
            layout: (slot > 0).then(|| region::default_layout(size.map(f64::from))),
        };
        regions.push((placement, region));
    }
    let blueprint = Blueprint {
        board: Board {
            source: regions[0].1.id.clone(),
            columns: regions[1..]
                .iter()
                .map(|(_, r)| Column { area: r.id.clone() })
                .collect(),
        },
        areas: regions.iter().map(|(_, r)| r.clone()).collect(),
    };
    for (slot, (mut placement, r)) in regions.into_iter().enumerate() {
        let Ok((area, mut settings, name)) = region::decode(&r, placement.pid) else {
            continue;
        };
        placement.summary.title = name.into();
        settings.extend([
            (OWNER.into(), Value::Pid(host.pid)),
            (SLOT.into(), Value::Int(slot as i64)),
            (
                SOURCE.into(),
                Value::Text(serde_json::to_string(&r).unwrap_or_default().into()),
            ),
        ]);
        items.push(NewItem {
            placement,
            area: Some(area),
            settings,
        });
    }
    let mut settings = crate::store::starting_settings("kanban");
    settings.extend([
        (MATERIALIZED.into(), Value::Bool(true)),
        (REMOTE.into(), Value::Bool(false)),
        (QUERY.into(), Value::Text(query.as_ref().into())),
        (
            STATE.into(),
            Value::Text(serde_json::to_string(&blueprint).unwrap_or_default().into()),
        ),
        (HEADER_ITEMS.into(), Value::Bool(true)),
    ]);
    for slot in 2..=columns {
        let (name, _, _) = lince_components::kanban::COLUMNS[slot - 1];
        let mut placement = crate::adding::new_placement(
            Content::Native {
                kind: HEADER_KIND.into(),
            },
            [header_x(slot), header_y],
            [COLUMN[0], HEADER],
            name,
        );
        header(&mut placement);
        items.push(NewItem {
            placement,
            area: None,
            settings: vec![
                (OWNER.into(), Value::Pid(host.pid)),
                (HEADER_SLOT.into(), Value::Int(slot as i64)),
            ],
        });
    }
    items.push(NewItem {
        placement: host,
        area: None,
        settings,
    });
    (items, group)
}

fn read(raw: &str, pid: Pid) -> Result<Blueprint, String> {
    if raw.trim() == "{}" {
        return Ok(default_board(pid));
    }
    if raw.len() > 65536 {
        return Err("Kanban blueprint exceeds 64 KiB.".into());
    }
    let mut bp: Blueprint = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    if bp.board.columns.len() != 7 || bp.areas.len() != 8 {
        return Err("A Kanban needs one source and seven columns.".into());
    }
    let mut regions: BTreeMap<_, _> = bp.areas.drain(..).map(|r| (r.id.clone(), r)).collect();
    for id in bp.board.ids() {
        if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Invalid Kanban region identity.".into());
        }
        let r = regions
            .remove(id)
            .ok_or("Duplicate or missing Kanban region")?;
        r.geometry.validate()?;
        if !api::room::valid_pose(&local_pose(&r))
            || r.spatial
                .depth
                .is_some_and(|d| !d.is_finite() || d <= 0. || d > 100000.)
        {
            return Err("Invalid Kanban region pose or depth.".into());
        }
        region::decode(&r, Pid::NIL)?;
        bp.areas.push(r);
    }
    Ok(bp)
}
pub(super) fn validate(raw: &str, bindings: &[String]) -> Result<(), String> {
    let blueprint = read(raw, Pid::NIL)?;
    for r in &blueprint.areas {
        let cfg = region::config(r)?;
        let mut refs = BTreeSet::new();
        remote::references(
            &cfg,
            remote::organ(&region::config(&blueprint.areas[0])?["protein"])?.is_some(),
            &mut refs,
        )?;
        if refs.iter().any(|id| !bindings.contains(id)) {
            return Err("List the Kanban's referenced Records in bindings.".into());
        }
    }
    Ok(())
}
fn pose(p: &Placement) -> api::Pose {
    api::Pose {
        position: snapshot::axis(p.pos.to_units()),
        rotation: snapshot::rotation(
            p.orientation
                .unwrap_or(lince_scene::IDENTITY)
                .map(f64::from),
        ),
    }
}
fn local_pose(r: &Region) -> api::Pose {
    api::Pose {
        position: [
            r.geometry.position[0],
            r.spatial.elevation,
            r.geometry.position[1],
        ],
        rotation: r.spatial.rotation,
    }
}
pub(super) fn owner(s: &Scene, pid: Pid) -> Option<Pid> {
    match s.settings.get(&(pid, OWNER.into())) {
        Some(Value::Pid(id))
            if s.placements.get(id).is_some_and(
                |p| matches!(&p.content,Content::Native{kind} if kind.as_ref()=="kanban"),
            ) =>
        {
            Some(*id)
        }
        _ => None,
    }
}
fn children(s: &Scene, host: Pid) -> BTreeMap<usize, Pid> {
    s.placements
        .keys()
        .filter_map(|&pid| {
            if owner(s, pid) != Some(host) {
                return None;
            }
            let Value::Int(slot) = s.settings.get(&(pid, SLOT.into()))? else {
                return None;
            };
            Some((usize::try_from(*slot).ok()?, pid))
        })
        .collect()
}
/// The header items of board `host` (a store board's columns 2–7).
fn header_items(s: &Scene, host: Pid) -> Vec<Pid> {
    s.placements
        .keys()
        .copied()
        .filter(|&pid| {
            owner(s, pid) == Some(host) && s.settings.contains_key(&(pid, HEADER_SLOT.into()))
        })
        .collect()
}
fn component(c: &api::Component) -> Option<&BTreeMap<String, Json>> {
    match api::authoring::base(c) {
        api::Component::Native { kind, settings, .. } if kind == "kanban" => Some(settings),
        _ => None,
    }
}
fn remap(cfg: &mut Json, ids: &BTreeMap<String, String>) {
    for key in ["protein", "filter", "change_filter"] {
        for target in cfg[key]
            .get_mut("spawn_targets")
            .and_then(Json::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(new) = target.as_str().and_then(|s| ids.get(s)) {
                *target = json!(new);
            }
        }
    }
}

/// Extend the same compare-and-commit batch as the host. Reuse existing slots on
/// reconfiguration. A copy always gets fresh Area identities and target links.
pub(super) fn expand(
    scene: &Scene,
    index: &snapshot::Index,
    before: &api::Snapshot,
    after: &api::Snapshot,
    ops: &mut Vec<SceneOp>,
    refresh: &mut Vec<Pid>,
) -> Result<(), String> {
    let mut trial = scene.clone();
    for op in ops.iter() {
        trial.apply(op).map_err(|e| e.to_string())?;
    }
    let mut added = BTreeMap::<Pid, usize>::new();
    let mut rooms = BTreeMap::<Pid, usize>::new();
    for old in &before.placements {
        if component(&old.component).is_none()
            || !after.workspaces.iter().any(|w| w.id == old.workspace)
        {
            continue;
        }
        if after
            .placements
            .iter()
            .any(|a| a.id == old.id && component(&a.component).is_some())
        {
            continue;
        }
        let host = index.items[&old.id];
        for id in children(scene, host)
            .into_values()
            .chain(header_items(scene, host))
        {
            ops.push(SceneOp::RemovePlacement(id));
        }
    }
    for a in &after.placements {
        let Some(settings) = component(&a.component) else {
            continue;
        };
        let b = before.placements.iter().find(|old| old.id == a.id);
        if b == Some(a) {
            continue;
        }
        let host = index.items[&a.id];
        let p = trial
            .placements
            .get(&host)
            .ok_or("Missing Kanban placement")?;
        let siblings = children(scene, host);
        *added.entry(p.workspace).or_default() += 8usize.saturating_sub(siblings.len());
        if p.room.is_some() {
            *rooms.entry(p.workspace).or_default() += 8;
        }
        let raw = settings.get("state").and_then(Json::as_str).unwrap_or("{}");
        let blueprint = read(raw, host)?;
        let by_id: BTreeMap<_, _> = siblings
            .values()
            .map(|id| (format!("{:032x}", id.0), *id))
            .collect();
        let incoming: Vec<_> = blueprint.board.ids().collect();
        let named: BTreeSet<_> = incoming
            .iter()
            .filter_map(|id| by_id.get(*id).copied())
            .collect();
        let mut available = siblings.values().copied().filter(|id| !named.contains(id));
        let ids: Vec<_> = incoming
            .iter()
            .map(|id| {
                by_id
                    .get(*id)
                    .copied()
                    .unwrap_or_else(|| available.next().unwrap_or_else(Pid::generate))
            })
            .collect();
        let remapping = blueprint
            .board
            .ids()
            .zip(&ids)
            .map(|(id, pid)| (id.to_owned(), format!("{:032x}", pid.0)))
            .collect();
        let source = region::config(&blueprint.areas[0])?;
        let mut canonical = blueprint.clone();
        let source_query = settings
            .get(QUERY)
            .and_then(Json::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| region::query(&source["protein"]))
            .unwrap_or_else(|| crate::component_settings::kanban_query().to_string());
        let remote = remote::organ(&source["protein"])?;
        if source_query.len() > 65536 {
            return Err("Kanban source query exceeds 64 KiB.".into());
        }
        let group = if let Some(group) = p.group {
            Some(group)
        } else if b.is_none() {
            let group = Pid::generate();
            ops.push(SceneOp::AddGroup {
                group: Box::new(lince_scene::Group {
                    pid: group,
                    parent: None,
                    name: Some("Kanban".into()),
                    orientation: None,
                }),
                settings: vec![],
            });
            ops.push(SceneOp::SetPlacement {
                pid: host,
                value: PlacementValue::Group(Some(group)),
            });
            Some(group)
        } else {
            None
        };
        for (slot, r) in blueprint.areas.iter().enumerate() {
            let pid = ids[slot];
            let mut r = r.clone();
            let mut cfg = region::config(&r)?;
            remap(&mut cfg, &remapping);
            r.id = format!("{:032x}", pid.0);
            r.settings
                .insert("configuration".into(), json!(cfg.to_string()));
            canonical.areas[slot] = r.clone();
            let (area, mut options, name) = region::decode(&r, pid)?;
            if let Some(host) = remote {
                options.push((REMOTE.into(), Value::Text(host.into())));
            }
            let world = api::room::compose(&pose(p), &local_pose(&r));
            let pos = WorldPos::from_units(snapshot::axis(world.position));
            let mut placement = Placement::new(
                pid,
                p.workspace,
                Content::Area,
                pos,
                r.geometry.size.map(|f| f as f32),
            );
            placement.summary.title = name.into();
            placement.summary.colour = 0;
            placement.orientation = Some(snapshot::rotation(world.rotation).map(|f| f as f32));
            placement.depth = r.spatial.depth.unwrap_or(0.) as f32;
            placement.room = p.room;
            placement.group = group;
            placement.flags = placement
                .flags
                .with(PlacementFlags::WORLD_PINNED, r.spatial.world_pinned);
            options.extend([
                (OWNER.into(), Value::Pid(host)),
                (SLOT.into(), Value::Int(slot as i64)),
                (
                    SOURCE.into(),
                    Value::Text(serde_json::to_string(&r).map_err(|e| e.to_string())?.into()),
                ),
            ]);
            let mut item = NewItem {
                placement,
                settings: options,
                area: Some(area),
            };
            if let Some(old) = scene.placements.get(&pid) {
                let was = before.placements.iter().find(|old| old.id == a.id);
                if was.is_some_and(|old| component(&old.component) == Some(settings)) {
                    item.settings = scene
                        .settings_of(pid)
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect();
                    item.area = scene.areas.get(&pid).cloned();
                }
                for (key, value) in scene.settings_of(pid) {
                    if !region::owned_setting(key) && !item.settings.iter().any(|(k, _)| k == key) {
                        item.settings.push((key.clone(), value.clone()));
                    }
                }
                if old.workspace != p.workspace {
                    ops.push(SceneOp::Stack {
                        pid,
                        workspace: p.workspace,
                        at: ZAt::Top,
                    });
                }
                macro_rules! changed {
                    ($f:ident,$v:ident) => {
                        if item.placement.$f != old.$f {
                            ops.push(SceneOp::SetPlacement {
                                pid,
                                value: PlacementValue::$v(item.placement.$f.clone()),
                            });
                        }
                    };
                }
                changed!(pos, Pos);
                changed!(orientation, Orientation);
                changed!(room, Room);
                changed!(depth, Depth);
                changed!(natural, Natural);
                changed!(group, Group);
                changed!(flags, Flags);
                changed!(summary, Summary);
                if let Some(ar) = item.area.filter(|ar| scene.areas.get(&pid) != Some(ar)) {
                    ops.push(SceneOp::SetArea(Box::new(ar)));
                }
                for op in crate::saving::diff(
                    pid,
                    &scene
                        .settings_of(pid)
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect::<Vec<_>>(),
                    &item.settings,
                ) {
                    ops.push(op);
                }
                if old.workspace != item.placement.workspace
                    || b.is_none_or(|old| old.component != a.component)
                    || spatial_region(old, &item.settings)
                        != spatial_region(&item.placement, &item.settings)
                {
                    refresh.push(pid);
                }
            } else {
                ops.push(SceneOp::AddPlacement(Box::new(NewPlacement {
                    placement: item.placement,
                    area: item.area,
                    settings: item.settings,
                    at: ZAt::Top,
                })));
            }
        }
        canonical.board = Board {
            source: canonical.areas[0].id.clone(),
            columns: canonical.areas[1..]
                .iter()
                .map(|r| Column { area: r.id.clone() })
                .collect(),
        };
        let encoded = serde_json::to_string(&canonical).map_err(|e| e.to_string())?;
        if encoded.len() > 65536 {
            return Err("The saved Kanban configuration exceeds 64 KiB.".into());
        }
        for (key, val) in [
            (MATERIALIZED, Value::Bool(true)),
            (
                REMOTE,
                remote.map_or(Value::Bool(false), |organ| Value::Text(organ.into())),
            ),
            (QUERY, Value::Text(source_query.into())),
            (STATE, Value::Text(encoded.into())),
        ] {
            if let Some(new) = ops.iter_mut().find_map(|op| match op {
                SceneOp::AddPlacement(new) if new.placement.pid == host => Some(new),
                _ => None,
            }) {
                new.settings.retain(|(k, _)| k.as_ref() != key);
                new.settings.push((key.into(), val));
            } else if trial.settings.get(&(host, key.into())) != Some(&val) {
                ops.push(SceneOp::Setting {
                    pid: host,
                    key: key.into(),
                    value: Some(val),
                });
            }
        }
        if scene.placements.contains_key(&host) && !refresh.contains(&host) {
            refresh.push(host);
        }
    }
    for (ws, new) in added {
        let current = trial
            .areas
            .keys()
            .filter(|id| trial.placements.get(*id).is_some_and(|p| p.workspace == ws))
            .count();
        if current + new > lince_workspace::areas::MAX_AREAS {
            return Err("No room for the Kanban's source and column Areas.".into());
        }
    }
    for (ws, _) in rooms {
        let public = trial
            .placements
            .values()
            .filter(|p| p.workspace == ws && p.room.is_some() && owner(&trial, p.pid).is_none())
            .count();
        let members = after
            .placements
            .iter()
            .filter(|a| {
                index.spaces.get(&a.workspace) == Some(&ws)
                    && a.metadata.room_member.is_some()
                    && component(&a.component).is_some()
            })
            .count();
        if public + members * 8 > api::room::MAX_MEMBERS {
            return Err("The room cannot hold the Kanban's regions.".into());
        }
    }
    Ok(())
}

pub(super) fn capture(s: &Scene, p: &Placement) -> Result<Option<(String, Vec<String>)>, String> {
    let mut regions = Vec::new();
    let siblings = children(s, p.pid);
    if siblings.is_empty() {
        return Ok(None);
    }
    let fallback = setting(s, p.pid, STATE)
        .map(|raw| read(raw, p.pid))
        .transpose()?;
    for slot in 0..8 {
        let Some(&pid) = siblings.get(&slot) else {
            let mut detached = fallback
                .as_ref()
                .and_then(|b| b.areas.get(slot))
                .cloned()
                .ok_or("A Kanban region is missing")?;
            detached.settings.insert("activate".into(), json!(false));
            regions.push(detached);
            continue;
        };
        let placed = s.placements.get(&pid).ok_or("A Kanban region is missing")?;
        let mut r: Region = serde_json::from_str(
            setting(s, pid, SOURCE).ok_or("Kanban region settings are missing")?,
        )
        .map_err(|e| e.to_string())?;
        let local = api::room::relative(&pose(p), &pose(placed));
        r.geometry = api::Geometry {
            position: [local.position[0], local.position[2]],
            size: placed.natural.map(f64::from),
        };
        r.spatial = api::Spatial {
            elevation: local.position[1],
            rotation: local.rotation,
            depth: (placed.depth > 0.).then(|| placed.depth.into()),
            world_pinned: placed.flags.has(PlacementFlags::WORLD_PINNED),
        };
        region::capture(s, placed, &mut r)?;
        regions.push(r);
    }
    let board = Board {
        source: regions[0].id.clone(),
        columns: regions[1..]
            .iter()
            .map(|r| Column { area: r.id.clone() })
            .collect(),
    };
    let data = json!(Blueprint {
        board,
        areas: regions
    });
    let mut ids = BTreeSet::new();
    for r in data["areas"].as_array().into_iter().flatten() {
        let config: Json =
            serde_json::from_str(r["settings"]["configuration"].as_str().unwrap_or("{}"))
                .map_err(|e| e.to_string())?;
        remote::references(&config, setting(s, p.pid, REMOTE).is_some(), &mut ids)?;
    }
    let raw = data.to_string();
    if raw.len() > 65536 {
        return Err("Captured Kanban exceeds 64 KiB.".into());
    }
    Ok(Some((raw, ids.into_iter().collect())))
}

/// The Stage registers and arranges cards in a world-aligned XY frame. Check
/// the resolved world pose, including a turn about Z and screen pinning.
pub(crate) fn spatial_region(p: &Placement, settings: &[(Text, Value)]) -> bool {
    if !settings.iter().any(|(k, _)| k.as_ref() == OWNER) {
        return false;
    }
    let [x, y, z, _] = p.orientation.unwrap_or(lince_scene::IDENTITY);
    p.pin.is_some() || p.pos.to_units()[2] != 0.0 || [x, y, z] != [0.0; 3]
}
