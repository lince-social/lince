use super::super::{api, authoring, factories, native_parts};
use super::*;
use api::authoring::{Change, TokenValue};
use lince_content::{rows::NodeIdx, style::Dir, vocab::ItemId, world::World};
use lince_controls::theme;
use lince_scene::{Placement, PlacementFlags, Visibility};
use nucleus::component::{ComponentState, Composition};
use serde::Serialize;

const UNAVAILABLE: &str =
    "The shared parts changed or are unavailable. Inspect the component again.";
const LIMIT: usize = 256;

#[derive(Clone, PartialEq)]
pub(super) struct Scope {
    pid: Pid,
    owner: String,
    portable: bool,
}

fn local_action(action: &Value) -> bool {
    matches!(
        action["action"].as_str(),
        Some("composition.set" | "composition.emit")
    )
}

fn local_parts(doc: &Composition) -> bool {
    doc.origin.is_none()
        && doc.parts.iter().all(|part| {
            part.events.iter().all(|event| local_action(&event.action))
                && match &part.component {
                    ComponentState::Text { .. } => true,
                    ComponentState::Button { action, .. } => local_action(action),
                    ComponentState::Composition { composition } => local_parts(composition),
                    _ => false,
                }
        })
}

fn geometry(p: &Placement) -> api::Geometry {
    let [x, y, _] = p.pos.to_units();
    api::Geometry {
        position: [x, y],
        size: p.natural.map(f64::from),
    }
}

pub(super) fn shareable(p: &Placement) -> bool {
    p.pin.is_none()
        && p.room.is_none()
        && p.visibility == Visibility::Always
        && p.flags.0
            & (PlacementFlags::WORLD_PINNED
                | PlacementFlags::MINIMISED
                | PlacementFlags::NON_INTERACTIVE
                | PlacementFlags::CAMERA_BOUND)
            == 0
}

pub(super) fn portable(p: &Placement) -> bool {
    matches!(kind(p), Some("composition" | super::super::balloon::KIND))
}

impl Scope {
    pub(super) fn subject(scene: &Scene, p: &Placement) -> Option<Self> {
        if !shareable(p)
            || snapshot::protected(scene, p)
            || super::super::setting(scene, p.pid, "backend.slot").is_some()
            || (!portable(p)
                && super::super::setting(scene, p.pid, super::super::COMPONENT).is_none())
        {
            return None;
        }
        let c = factories::capture(scene, p).ok()?;
        if !c.records().is_empty() || c.origin().is_some() {
            return None;
        }
        let edits = api::authoring::edits(&c);
        let base = api::authoring::base(&c);
        let portable = portable(p);
        if portable {
            if !matches!(
                base,
                api::Component::Composition { .. }
                    | api::Component::Builtin {
                        state: ComponentState::Composition { .. }
                    }
            ) || edits
                .parts
                .values()
                .any(|e| e.parent.is_some() || e.removed)
                || !edits.added.is_empty()
            {
                return None;
            }
            let doc = authoring::composition(&c, &geometry(p)).ok()?;
            let body = super::super::setting(scene, p.pid, crate::store::COMPOSITION_BODY)?;
            if !local_parts(&doc)
                || nucleus::component::Document::decode(body).ok()?.composition != doc
                || authoring::portable_parts(&doc)
                    .iter()
                    .any(|(key, _, _)| api::authoring::part_id(key).is_err())
            {
                return None;
            }
        } else {
            if !matches!(base, api::Component::Native { kind,.. } if kind == &api::declaration::fields::slug(super::kind(p)?))
                || edits.added.is_empty()
                || edits.added.len() > LIMIT
                || edits.added.iter().any(|(key, part)| {
                    let edit = edits.parts.get(key);
                    let parent = edit.and_then(|e| e.parent.as_ref()).unwrap_or(&part.parent);
                    (parent != "root" && !edits.added.contains_key(parent))
                        || edit.is_some_and(|e| {
                            e.removed
                                || e.layout_parent.is_some()
                                || e.layout_detached
                                || e.style.choices.get("display").is_some_and(|d| d == "none")
                        })
                        || part.component.as_ref().is_some_and(|c| {
                            !authoring::composition(c, &geometry(p))
                                .is_ok_and(|doc| local_parts(&doc))
                        })
                })
                || edits
                    .behaviors
                    .values()
                    .any(|b| b.enabled && !local_action(&b.action))
                || edits
                    .links
                    .values()
                    .any(|l| !edits.added.contains_key(&l.from) || !edits.added.contains_key(&l.to))
            {
                return None;
            }
        }
        let owner = api::authoring::hash(&(base, native_parts::structure(&c))).ok()?;
        Some(Self {
            pid: p.pid,
            owner,
            portable,
        })
    }

    fn component(&self, scene: &Scene) -> Result<api::Component, String> {
        let p = scene.placements.get(&self.pid).ok_or(UNAVAILABLE)?;
        if Self::subject(scene, p).as_ref() != Some(self) {
            return Err(UNAVAILABLE.into());
        }
        factories::capture(scene, p).map_err(|_| UNAVAILABLE.into())
    }
}

#[derive(Clone, PartialEq, Serialize)]
pub(super) struct Inspection {
    item: ItemId,
    generation: u64,
    rows: BTreeMap<String, Row>,
}

#[derive(Clone, PartialEq, Serialize)]
struct Row {
    node: NodeIdx,
    version: u32,
    parent: Option<String>,
    geometry: api::Geometry,
    origin: [f64; 2],
    inset: [f64; 2],
    order: Option<usize>,
    free: bool,
    container: bool,
}

impl Inspection {
    pub(super) fn read(
        host: &mut Host,
        poster: &Poster,
        work: &Work,
    ) -> Result<Option<Self>, String> {
        let Some(scope) = work.grant.parts.clone() else {
            return Ok(None);
        };
        let generation = work.generation;
        let ws = work.grant.ws;
        let live = work.guard();
        let (tx, rx) = std::sync::mpsc::channel();
        poster.post(move |w| {
            let found = if live() && !w.gated() && crate::workspace::active(w) == Some(ws) {
                w.ext::<crate::areas::Placed>()
                    .and_then(|map| {
                        map.item_of(scope.pid)
                            .filter(|&item| map.pid_of(item) == Some(scope.pid))
                    })
                    .and_then(|item| Self::mounted(w, item, &scope, generation))
            } else {
                None
            };
            let _ = tx.send(found);
        });
        host.await_reply(rx)?
            .map(Some)
            .ok_or_else(|| UNAVAILABLE.into())
    }

    pub(super) fn mounted(w: &World, item: ItemId, scope: &Scope, generation: u64) -> Option<Self> {
        let nodes = native_parts::public_rows(w, item)?;
        if nodes.len() > LIMIT {
            return None;
        }
        let keys: BTreeMap<_, _> = nodes.iter().map(|(k, n)| (*n, k)).collect();
        let mut rows = BTreeMap::new();
        for (key, &node) in &nodes {
            let i = node as usize;
            let parent = w.rows.parent[i];
            let parent_style = w.layout_of(parent);
            let style = w.layout_of(node);
            let (bounds, _) = w.layout_bounds(node)?;
            let [x, y, width, height] = bounds;
            if !bounds.iter().all(|v| v.is_finite()) || width <= 0. || height <= 0. {
                return None;
            }
            let free = matches!(parent_style.dir, Dir::Free);
            let order = w
                .rows
                .children(parent)
                .all(|n| keys.contains_key(&n))
                .then(|| w.rows.children(parent).position(|n| n == node))
                .flatten();
            rows.insert(
                key.clone(),
                Row {
                    node,
                    version: w.rows.ver[i],
                    parent: keys.get(&parent).map(|k| (*k).clone()),
                    geometry: api::Geometry {
                        position: if free {
                            style.free_pos.map(f64::from)
                        } else {
                            let b = w.rows.lbox[i];
                            [b.x.into(), b.y.into()]
                        },
                        size: [width.into(), height.into()],
                    },
                    origin: [x.into(), y.into()],
                    inset: [style.padding[0].into(), style.padding[1].into()],
                    order,
                    free,
                    container: !scope.portable
                        && matches!(style.dir, Dir::Free)
                        && w.rows.children(node).all(|n| keys.contains_key(&n)),
                },
            );
        }
        Some(Self {
            item,
            generation,
            rows,
        })
    }

    pub(super) fn same_mount(&self, other: &Self) -> bool {
        self.item == other.item
            && self.generation == other.generation
            && self.rows.len() == other.rows.len()
            && self.rows.iter().all(|(key, row)| {
                other
                    .rows
                    .get(key)
                    .is_some_and(|n| (n.node, n.version) == (row.node, row.version))
            })
    }

    pub(super) fn digest(&self) -> String {
        api::authoring::hash(self).unwrap_or_default()
    }
}

fn alias(pid: Pid, key: &str) -> String {
    let mut hash = blake3::Hasher::new();
    hash.update(&pid.0.to_le_bytes());
    hash.update(key.as_bytes());
    format!("part_{}", &hash.finalize().to_hex()[..24])
}

fn group_id(pid: Pid, name: &str) -> String {
    let mut hash = blake3::Hasher::new();
    hash.update(&pid.0.to_le_bytes());
    hash.update(name.as_bytes());
    hash.finalize().to_hex()[..32].to_string()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Piece {
    id: String,
    parts: Vec<Edit>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    id: String,
    x: Option<f64>,
    y: Option<f64>,
    width: Option<f64>,
    height: Option<f64>,
    order: Option<usize>,
    group: Option<String>,
    parent: Option<String>,
    #[serde(default)]
    tokens: BTreeMap<String, Option<String>>,
}

fn paint(raw: &str) -> Result<TokenValue, String> {
    match theme::Token::SandBackground.parse(raw) {
        Some(theme::TokenValue::Color(color)) if color[3] == 255 => Ok(TokenValue::Color(color)),
        _ => Err("Choose an opaque color for a shared part.".into()),
    }
}

impl Session {
    fn inspected(&self, scene: &Scene) -> Result<(&Scope, &Inspection, api::Component), String> {
        let scope = self
            .grant
            .parts
            .as_ref()
            .ok_or("Choose a component with shared parts first.")?;
        let inspection = self
            .inspection
            .as_ref()
            .filter(|data| data.generation == self.grant.generation.load(Ordering::Acquire))
            .ok_or(UNAVAILABLE)?;
        if self.grant.subject != Some(scope.pid)
            || !self.grant.live.load(Ordering::Acquire)
            || self.pieces.ids.get("subject") != Some(&scope.pid)
            || !scene
                .placements
                .get(&scope.pid)
                .is_some_and(|p| p.workspace == self.grant.ws)
        {
            return Err(UNAVAILABLE.into());
        }
        let component = scope.component(scene)?;
        let expected: BTreeSet<String> = if scope.portable {
            let doc = authoring::composition(&component, &geometry(&scene.placements[&scope.pid]))
                .map_err(|_| UNAVAILABLE)?;
            authoring::portable_parts(&doc)
                .into_iter()
                .map(|(id, _, _)| id)
                .collect()
        } else {
            api::authoring::edits(&component)
                .added
                .into_keys()
                .collect()
        };
        if !expected.iter().eq(inspection.rows.keys()) {
            return Err(UNAVAILABLE.into());
        }
        Ok((scope, inspection, component))
    }

    pub(super) fn inspect_parts(&self, scene: &Scene, piece: &mut Value) -> Result<(), String> {
        let (scope, inspection, component) = self.inspected(scene)?;
        let edits = api::authoring::edits(&component);
        let mut types = BTreeMap::new();
        if scope.portable {
            let doc = authoring::composition(&component, &geometry(&scene.placements[&scope.pid]))
                .map_err(|_| UNAVAILABLE)?;
            for (key, _, part) in authoring::portable_parts(&doc) {
                types.insert(key, part.component.kind().to_owned());
            }
        }
        let id = |key: &str| alias(scope.pid, key);
        let mut parts = Vec::new();
        for (key, row) in &inspection.rows {
            let group = edits
                .groups
                .iter()
                .find(|(_, members)| members.contains(key))
                .map(|(name, _)| id(name));
            let paint: BTreeMap<_, _> = edits
                .parts
                .get(key)
                .into_iter()
                .flat_map(|e| &e.tokens)
                .filter_map(|(property, value)| match value {
                    TokenValue::Color([r, g, b, 255])
                        if matches!(property.as_str(), "background" | "border") =>
                    {
                        Some((property, format!("#{r:02X}{g:02X}{b:02X}")))
                    }
                    _ => None,
                })
                .collect();
            let role = types
                .get(key)
                .map(String::as_str)
                .unwrap_or(if row.container { "group" } else { "part" });
            parts.push(
                json!({"id":id(key),"kind":role,"parent":row.parent.as_deref().map(id),
                "x":row.geometry.position[0],"y":row.geometry.position[1],
                "width":row.geometry.size[0],"height":row.geometry.size[1],"order":row.order,
                "group":group,"can_move":row.free,"can_contain":row.container,"tokens":paint}),
            );
        }
        piece["parts"] = json!(parts);
        piece["part_coordinates"] = json!(
            "Top left in parent units, y increases down. Change order only for numbered siblings. No extraction or wiring."
        );
        Ok(())
    }
}

impl Session {
    pub(super) fn patch_parts(
        &self,
        scene: &Scene,
        pieces: &Value,
    ) -> Result<Option<api::Mutation>, String> {
        let Some(list) = pieces
            .as_array()
            .filter(|list| list.iter().any(|p| p.get("parts").is_some()))
        else {
            return Ok(None);
        };
        let [piece] = list.as_slice() else {
            return Err("Edit one shared component's parts per request.".into());
        };
        let request: Piece = serde_json::from_value(piece.clone())
            .map_err(|_| "Send the subject id and supported part layout or color fields only.")?;
        if request.id != "subject" || request.parts.is_empty() || request.parts.len() > 48 {
            return Err("Choose 1–48 shared parts of the subject.".into());
        }
        let (scope, inspection, component) = self.inspected(scene)?;
        let rows = &inspection.rows;
        let aliases: BTreeMap<_, _> = rows
            .keys()
            .map(|key| (alias(scope.pid, key), key))
            .collect();
        if aliases.len() != rows.len() {
            return Err(UNAVAILABLE.into());
        }
        let resolve = |id: &str| aliases.get(id).copied().ok_or(UNAVAILABLE);
        let mut changes = Vec::new();
        let mut seen = BTreeSet::new();
        let edits = api::authoring::edits(&component);
        let mut groups = edits.groups.clone();
        let mut parents: BTreeMap<_, _> = rows
            .iter()
            .map(|(key, row)| (key.clone(), row.parent.clone()))
            .collect();
        let mut reorder: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for update in request.parts {
            let part = resolve(&update.id)?;
            if !seen.insert(part) {
                return Err("Choose each part once.".into());
            }
            let row = &rows[part];
            let old = edits.parts.get(part);
            let parent = update.parent.as_deref().map(resolve).transpose()?;
            let parent = parent.filter(|p| row.parent.as_ref() != Some(*p));
            let mut g = row.geometry.clone();
            if let Some(to) = parent {
                let dest = &rows[to];
                if scope.portable || to == part || !dest.container || row.order.is_none() {
                    return Err(
                        "Keep each part with its owner or choose a shared free-layout group."
                            .into(),
                    );
                }
                for i in 0..2 {
                    g.position[i] = row.origin[i] - dest.origin[i] - dest.inset[i];
                }
                parents.insert(part.clone(), Some(to.clone()));
            }
            if parent.is_none() && !row.free && (update.x.is_some() || update.y.is_some()) {
                return Err("Use sibling order for a part in a flow layout.".into());
            }
            for (i, value) in [update.x, update.y].into_iter().enumerate() {
                if let Some(v) = value {
                    if !v.is_finite() || v.abs() > 32768. || (scope.portable && v.fract() != 0.) {
                        return Err(
                            "Choose nearby coordinates and whole units for portable parts.".into(),
                        );
                    }
                    g.position[i] = v;
                }
            }
            for (i, value) in [update.width, update.height].into_iter().enumerate() {
                if let Some(v) = value {
                    if !(1.0..=4096.).contains(&v) || (scope.portable && v.fract() != 0.) {
                        return Err(
                            "Choose part sizes from 1 to 4096, in whole units for portable parts."
                                .into(),
                        );
                    }
                    g.size[i] = v;
                }
            }
            let moved = g != row.geometry || parent.is_some();
            if moved
                && old.is_some_and(|edit| {
                    !edit.style.dimensions.is_empty()
                        || !edit.style.numbers.is_empty()
                        || edit
                            .tokens
                            .keys()
                            .any(|k| matches!(native_parts::token_usage(k), "width" | "height"))
                })
            {
                return Err("This part's dimensions are controlled by its layout.".into());
            }
            if moved {
                changes.push(Change::ArrangePart {
                    part: part.clone(),
                    geometry: Some(g),
                    parent: parent.cloned(),
                    order: None,
                });
            }
            if let Some(order) = update.order {
                if row.order.is_none() {
                    return Err("Only reorder numbered siblings.".into());
                }
                reorder
                    .entry(parents[part].clone())
                    .or_default()
                    .push((order, part.clone()));
            }
            if let Some(name) = update.group {
                for members in groups.values_mut() {
                    members.retain(|id| id != part);
                }
                if !name.is_empty() {
                    edits::alias(&name)?;
                    let group = edits
                        .groups
                        .keys()
                        .find(|key| alias(scope.pid, key) == name)
                        .cloned()
                        .unwrap_or_else(|| group_id(scope.pid, &name));
                    groups.entry(group).or_default().push(part.clone());
                }
            }
            for (token, raw) in update.tokens {
                if !matches!(token.as_str(), "background" | "border")
                    || old.is_some_and(|e| {
                        e.token_uses.contains_key(&token)
                            || e.token_uses.values().any(|value| value == &token)
                            || e.tokens
                                .keys()
                                .any(|key| key != &token && native_parts::token_usage(key) == token)
                    })
                {
                    return Err("Only unbound background and border colors can be changed.".into());
                }
                let value = raw.as_deref().map(paint).transpose()?;
                if old.and_then(|e| e.tokens.get(&token)).copied() != value {
                    changes.push(Change::SetToken {
                        part: part.clone(),
                        token,
                        value,
                    });
                }
            }
        }
        for (owner, mut moves) in reorder {
            let mut children: Vec<_> = parents
                .iter()
                .filter(|(_, parent)| **parent == owner)
                .map(|(id, _)| id.clone())
                .collect();
            if children.iter().any(|id| rows[id].order.is_none()) {
                return Err("Share the entire set of siblings before reordering.".into());
            }
            children.sort_by_key(|id| rows[id].order);
            moves.sort_by_key(|(order, _)| *order);
            if moves.windows(2).any(|pair| pair[0].0 == pair[1].0)
                || moves
                    .last()
                    .is_some_and(|(order, _)| *order >= children.len())
            {
                return Err("Use distinct sibling positions starting at zero.".into());
            }
            children.retain(|key| !moves.iter().any(|(_, id)| id == key));
            for (order, key) in moves {
                children.insert(order, key);
            }
            if children
                .iter()
                .enumerate()
                .all(|(i, key)| rows[key].order == Some(i) && rows[key].parent == owner)
            {
                continue;
            }
            for (order, part) in children.into_iter().enumerate() {
                if edits.parts.get(&part).and_then(|e| e.order) != Some(order) {
                    changes.push(Change::ArrangePart {
                        part,
                        geometry: None,
                        parent: None,
                        order: Some(order),
                    });
                }
            }
        }
        groups.retain(|_, members| !members.is_empty());
        for (id, members) in &groups {
            let Some(first) = members.first().and_then(|key| parents.get(key)) else {
                return Err(UNAVAILABLE.into());
            };
            if !members.iter().all(|key| parents.get(key) == Some(first)) {
                return Err(
                    "Group only siblings and detach a part before changing its parent.".into(),
                );
            }
            if edits.groups.get(id) != Some(members) {
                changes.push(Change::SetGroup {
                    id: id.clone(),
                    members: members.clone(),
                });
            }
        }
        for id in edits.groups.keys().filter(|id| !groups.contains_key(*id)) {
            changes.push(Change::RemoveGroup { id: id.clone() });
        }
        if changes.is_empty() {
            return Err("The shared parts already match.".into());
        }
        let mut after = edits;
        for change in &changes {
            after.apply(change).map_err(|_| UNAVAILABLE)?;
        }
        after
            .validate(&[])
            .map_err(|_| "Choose a bounded arrangement without cycles.")?;
        let candidate = api::Component::Authored {
            base: Box::new(api::authoring::base(&component).clone()),
            edits: after,
        };
        if native_parts::structure(&component) != native_parts::structure(&candidate) {
            return Err("Keep the component's behavior and state owner intact.".into());
        }
        if scope.portable {
            let g = geometry(&scene.placements[&scope.pid]);
            let doc = authoring::composition(&candidate, &g).map_err(|_| UNAVAILABLE)?;
            let body = nucleus::component::Document::encode(doc).map_err(|_| UNAVAILABLE)?;
            lince_components::composition::decode(&body).map_err(|_| UNAVAILABLE)?;
        }
        Ok(Some(api::Mutation::Patch {
            placement: placement_id(scene, scope.pid),
            changes,
        }))
    }
}
